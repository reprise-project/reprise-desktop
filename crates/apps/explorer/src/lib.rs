//! Explorer: the file manager. The window is glue: the chrome is
//! reprisekit's controls, the file system is reprisefs, and every input
//! resolves to a [`commands::Command`] before anything changes.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("explorer");
use reprisekit::tr;

mod acting;
mod appimage;
mod bin_props;
mod browse;
mod checksums;
mod choosedetails;
mod chrome;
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
mod gio_mount;
mod groups;
#[cfg(test)]
mod i18n_tests;
mod icons;
mod intozip;
mod keys;
mod live;
mod mediaprobe;
mod menus;
mod navrow;
mod newshortcut;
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

#[cfg(test)]
use dialogs::DIALOG;
use dialogs::{Dialog, PROGRAM_BROWSE, is_dialog};
use menus::MenuState;
use place::{Found, Listed, Place, archive_place, list, sort_order_grouped};
use props_dialog::{PROPS, Props};
use repriseapp::decode::Decoders;
use repriseapp::keys::AltArm;
use repriseapp::listicons::{ListIcons, ReadIcons};
use repriseapp::listjob::Job;
use repriseapp::print::Printing;
use repriseapp::thumbs::{self, Thumbs};
use repriseapp::{
    App, BTN_LEFT, BTN_RIGHT, Child, Ctx, DropForm, Event, FileDrop, MAIN, PointerInput, Reply,
    WinId,
};
use reprisebus::instance::Handoff;
use reprisefs::folderwatch::Watch;
use reprisefs::history::History;
use reprisefs::listing::Item;
use reprisefs::netshare::Address;
use reprisefs::ops::DropOp;
use reprisefs::program::{Confirm, ScriptOpen};
use reprisekit::controls::addressbar::AddressBar;
use reprisekit::controls::combo::{self, ListItem};
use reprisekit::controls::explorerbar::ExplorerBar;
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::menubar::{self, Bar, Key};
use reprisekit::controls::pathcomplete;
use reprisekit::controls::scrollbar::ThumbDrag;
use reprisekit::controls::shellview::{self, Entry, Field, Group, LayoutCache, ShellView};
use reprisekit::controls::statusbar::{self, StatusBar};
use reprisekit::controls::taskpane::TaskPane;
use reprisekit::controls::toolbar::ToolBar;
use reprisekit::controls::treeview::{Style, TreeView};
use reprisekit::icontheme::ListingIcons;
use reprisekit::pointer::DoubleClick;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::textedit::keysym;
use reprisekit::theme::{TextUnits, Theme};
use settings::Settings;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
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
    Terminal(
        Vec<std::ffi::OsString>,
        PathBuf,
        Option<reprisefs::apps::AppId>,
        String,
    ),
    /// The program file at this path, run as this command line in its folder and app scope, while
    /// the [`Confirm`] holds.
    Run(
        PathBuf,
        Vec<std::ffi::OsString>,
        Option<reprisefs::apps::AppId>,
        Confirm,
    ),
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
    Run(
        Vec<std::ffi::OsString>,
        Option<reprisefs::apps::AppId>,
        Confirm,
    ),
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
pub(crate) const LIST_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_secs(60)
} else {
    repriseapp::listjob::WAIT
};

/// How long a listing waits for each Folders node on its way once the folder is read
/// ([`Explorer::reader`]). Tests wait as long as it takes.
pub(crate) const TREE_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_secs(60)
} else {
    repriseapp::listjob::STUCK
};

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
}

/// Work that waits on a place's listing ([`Explorer::once_listed`]).
#[derive(Debug)]
pub(crate) enum AfterRead {
    /// The `--select` entries, a rename's or a put's result, or the folder Up and Back leave.
    Select(Vec<PathBuf>),
    /// The no-match note's search in another place ([`Explorer::search_again_in`]).
    Search(String),
    /// A New over search results ([`Explorer::new_out_of_search`]); a listing that failed drops it.
    New(crate::commands::Command),
    /// The keyboard goes from the Address to the list, for a server's address typed there; a key
    /// or press in the window meanwhile drops it.
    LeaveAddress,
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
}

/// A place as a listing's thread read it ([`Explorer::show`]), with the children of the
/// Folders nodes the walk to it fills.
pub(crate) struct Read {
    place: Place,
    listed: Listed,
    icons: ReadIcons,
    /// The sizes the icon files were decoded at ([`shellview::listing_px`]).
    sizes: [i32; 4],
    tree: Vec<(Place, foldertree::Kids)>,
    /// The first node on the way the listing did not wait for, still read on its thread: the
    /// tree's fill of that node ([`Explorer::tree_follow_with`]).
    late: Option<(Place, Job<foldertree::Kids>)>,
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
    /// mount blocks it), so it runs on a listing thread in [`Explorer::sync_drives`].
    pub drives: Vec<reprisefs::places::Drive>,
    /// Tells a drive's root apart from a plain folder in the tree.
    pub drive_mounts: Vec<PathBuf>,
    /// Where gvfs mounts shares and phones ([`reprisefs::netshare::mounts_dir`]).
    pub(crate) gvfs_dir: PathBuf,
    mounts_seen: String,
    /// Computer's drives' space, read at each listing ([`space`]).
    pub(crate) spaces: space::Spaces,
    pub(crate) statvfs: space::Statvfs,
    pub(crate) folder_free: space::FolderFree,
    /// What Play all plays in a Music or Videos folder that holds only subfolders
    /// ([`Explorer::read_playable_below`]).
    pub(crate) playable_below: fileops::PlayableBelow,
    /// A drive scan still being read, with the `/proc/mounts` it was started for.
    pub(crate) scanning: Option<(String, Job<Vec<reprisefs::places::Drive>>)>,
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
    /// The look took the shell layout when the window last looked ([`Explorer::follow_look`]).
    shell_on: bool,
    /// The narrowest client the shell layout keeps its nav row whole in, at the last look.
    shell_min_w: i32,
    /// The narrowest client the rebar layout's menu bar shows every title in, at the last look.
    menu_min_w: window::MenuMinW,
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
    /// What the terms list's width was last measured for: its rows, row height and fonts.
    pub(crate) terms_measured: Option<(Vec<String>, i32, reprisekit::theme::FontConfig)>,
    /// The whole listing of the place shown while the Search field narrows it in memory
    /// ([`Explorer::renarrow`]); None otherwise, when `items` is the whole listing.
    pub(crate) whole: Option<Read>,
    /// Why the last read of the place shown did not list.
    unread: Option<place::Unread>,
    /// The icons read for `items`, row by row, kept in step by [`Explorer::resort`].
    looks: ReadIcons,
    /// A search still running after [`LIST_WAIT`] ([`Explorer::take_search`]).
    pub(crate) search_job: Option<Job<search::Found>>,
    /// An item renamed over search results, to select once they are searched again, and the
    /// selection until then: one picked meanwhile stays.
    pub(crate) renamed: Option<(PathBuf, Vec<PathBuf>)>,
    /// The tool behind a search: [`reprisefs::search::try_run`], or a test's own.
    pub(crate) search_run: search::Runner,
    /// The number of the last search's listing ([`departures::Departures::begin`]).
    search_begun: u64,
    pub explorer_bar: ExplorerBar,
    pub taskpane: TaskPane,
    pub pane_cmds: Vec<Vec<commands::Command>>,
    pub pane_tips: Vec<Vec<Option<String>>>,
    /// What the task sections were built for, so a selection change that keeps
    /// them only rewrites Details instead of refetching every row's icon.
    pane_key: Option<pane::PaneKey>,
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
    /// `settings` as this process last read or wrote the file; a write takes only the keys that
    /// differ from it, so other folder windows keep theirs.
    settings_saved: Settings,
    settings_unsaved: settings::Unsaved,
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
    undo_edits: Option<std::sync::mpsc::Sender<fileops::UndoEdit>>,
    pub(crate) undo_edits_pending: usize,
    /// New's template rows, as the last folder listing read them.
    templates: Vec<reprisefs::templates::Template>,
    /// Where an asked-for paste goes, captured then: the answer arrives an
    /// event later, when the window may have moved somewhere that takes no writes.
    pub paste: Option<fileops::PasteTo>,
    /// The folder or launcher the item menu was opened on, for its Paste.
    pub menu_paste: Option<fileops::PasteTo>,
    /// The place and path of the Folders tree node the tree menu opened on, or a file key was
    /// pressed on: a refill can move the selection to its parent before the row is picked
    /// ([`Explorer::subject_node`]).
    pub node_subject: Option<(Place, Vec<usize>)>,
    /// The volume at that node as it was noted, which Eject there takes off and no other.
    pub(crate) node_volume: Option<reprisefs::udisks::Volume>,
    /// What the Folders tree menu up waits on ([`Explorer::take_node_menu_reads`]).
    node_reads: Option<tree::NodeMenuReads>,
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
    /// Indices into `app_index`, parallel to the Open With and Send To rows.
    pub open_with_apps: Vec<usize>,
    pub open_with_path: Option<PathBuf>,
    /// The mime-apps lists and type tree as last read ([`Explorer::defaults`]), whether a read
    /// landed, and a read of them that has not answered.
    defaults: Arc<reprisefs::props::Defaults>,
    defaults_landed: bool,
    defaults_read: Option<repriseapp::listjob::Job<reprisefs::props::Defaults>>,
    /// The read of a type's description for the sheet's blank Type or the listing's generic one
    /// ([`Explorer::land_type_reads`]).
    type_read: Option<repriseapp::listjob::Job<(String, Option<String>)>>,
    pub send_to: Vec<reprisefs::sendto::SendToRow>,
    /// What the Send To rows are read from, off the loop.
    pub(crate) send: sendreads::SendReads,
    /// The boxes: the one up and those waiting for it ([`Explorer::raise`]).
    pub(crate) dialogs: repriseapp::asks::Queue<Dialog>,
    /// The form the text box up drew last, and that box's number ([`Explorer::box_shown`]).
    box_shown: std::cell::RefCell<(Option<u64>, repriseapp::oneshot::Shown)>,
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
    pub(crate) folders: settings::Folders,
    config_watch: Option<repriseconf::ConfigWatch>,
    /// The `config.toml` Folder Options and Hidden Items write; None writes nothing (tests).
    pub(crate) config_file: Option<PathBuf>,
    /// A single-click press on this item opens it once the button comes up without a drag.
    pub(crate) click_open: Option<PathBuf>,
    /// The `ScrollAcross` and `Scroll` still due from a Ctrl+wheel turn over the view, which
    /// are dropped.
    wheel_eats: (bool, bool),
    /// Ctrl+wheel turned short of a whole notch; a pointer event other than the wheel's drops it.
    wheel_size: reprisekit::pointer::WheelCarry,
    /// A sheet read and waiting for its icons to land before it goes up; for the open sheet read
    /// again after its Apply, that sheet's [`dialogs::SheetId::opened`].
    props_due: Option<(
        props_host::SheetRead,
        repriseapp::iconjobs::IconWaits,
        Option<u64>,
    )>,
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
    /// The dialog font's px at 100%; the folder picker and the Open With chooser stay at it.
    dialog_px: u32,
    /// The forms theme with the dialog font at the text size, which the boxes draw with and
    /// size their windows by ([`Explorer::follow_forms`]).
    forms: Theme,
    /// For the double click that opens an item, by its path: a listing that lands between the
    /// presses gives the rows other numbers.
    clicks: DoubleClick<PathBuf>,
    /// For the double click in the rename box that selects a word.
    rename_clicks: DoubleClick<()>,
    /// A left press in the rename box holds the pointer: motion extends its selection.
    rename_drag: bool,
    /// For the double click that takes a list row as the default button, keyed by the form item.
    dialog_clicks: DoubleClick<Option<usize>>,
    /// For the double click on a Details column divider that fits the column.
    divider_clicks: DoubleClick<usize>,
    alt_arm: AltArm,
    /// The Enter that opened several items is still down: its repeats open nothing.
    enter_held: bool,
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
    pub(crate) removing: Option<removing::Removing>,
    pub(crate) remove_queue: std::collections::VecDeque<removing::PendingRemoval>,
    /// An Undo, or a Redo when true, asked for while a Rotate runs, which reverses what that left
    /// on top once it ends.
    pub(crate) after_rotate: Option<bool>,
    pub(crate) extracting: Option<extracting::Extracting>,
    /// Extractions and compressions asked for while one runs, oldest first.
    pub(crate) extract_queue: std::collections::VecDeque<extracting::Batch>,
    /// The whole percent and paused state last put on the task button.
    pub(crate) task_progress: Option<(u32, bool)>,
    /// The reason the process last held off log off with ([`Explorer::hold_logout`]).
    pub(crate) logout_held: Option<String>,
    /// Finished background jobs (deletes, the bin's Empty) waiting for a wake.
    jobs_tx: std::sync::mpsc::Sender<fileops::JobDone>,
    jobs_rx: std::sync::mpsc::Receiver<fileops::JobDone>,
    pub(crate) jobs_pending: usize,
    /// The disk images being mounted.
    pub(crate) mounting: Vec<PathBuf>,
    /// What the status bar says of the AppImage last added to the Start menu, until another item
    /// is selected.
    pub(crate) start_menu_said: Option<(PathBuf, String)>,
    /// [`Explorer::spawn_read_job`]'s reads still out.
    reads: Vec<Job<fileops::JobDone>>,
    /// Actions still out after the listing wait ([`Explorer::act`]).
    pub(crate) acting: Vec<acting::Acting>,
    /// How long an action waits on the file system: [`acting::ACTION_DEADLINE`], shorter in tests.
    pub(crate) action_deadline: std::time::Duration,
    /// Set by a change that landed past its deadline; the next wake re-lists.
    pub(crate) landed_late: Arc<std::sync::atomic::AtomicBool>,
    /// Close came while a put or job was out: the program quits at the wake that finds them all done.
    pub(crate) closing: bool,
    /// Started for one job or box from the command line ([`Start::alone`]): the folder window never shows.
    pub(crate) alone: bool,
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
    /// ([`Explorer::release_put_holds`]).
    pub(crate) put_holds: Vec<reprisefs::archive::Scratch>,
    /// The copies a compressed folder's Copy put on the clipboard, held while they are on it and
    /// handed over when the window closes, as the clipboard history may paste them later.
    pub(crate) clip_scratch: extracting::ClipCopies,
    /// Set by the thread of [`Explorer::follow_volumes`] as the mount table changes.
    pub(crate) mounts_moved: Arc<std::sync::atomic::AtomicBool>,
    /// The bin records of the Recycle Bin items this window cut and has not restored, as they
    /// were listed: a paste of its own cut restores only an item still holding its record.
    pub(crate) bin_cut: Vec<(PathBuf, reprisefs::trash::Trashed)>,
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
    /// A place still being read after [`LIST_WAIT`]; the listing before stays until it lands
    /// ([`Explorer::take_read`]).
    reading: Option<Reading>,
    /// Reads of places left before they landed, one per key: a visit back joins its read
    /// instead of starting another, so visits to a dead folder hold one listing thread.
    left: Vec<Reading>,
    /// Folders nodes still being read after [`LIST_WAIT`] ([`Explorer::fill_node`]).
    filling: Vec<foldertree::Fill>,
    /// Picker writes still on disk when the picker closed, landed for their undo entries.
    browse_left: Vec<crate::browse::Making>,
    /// Holds every [`Explorer::read_job`] read until the test drops its write lock; while set, no
    /// read is waited for ([`Explorer::list_wait`]).
    #[cfg(test)]
    pub(crate) held: Option<Arc<std::sync::RwLock<()>>>,
    /// [`Explorer::held`] for the listing reads of the place shown ([`Explorer::spawn_listing`]).
    #[cfg(test)]
    pub(crate) held_listings: Option<Arc<std::sync::RwLock<()>>>,
    /// [`Explorer::held`] for the Folders nodes a listing reads on its way ([`Explorer::reader`]);
    /// while set, the listing waits for none of them.
    #[cfg(test)]
    pub(crate) held_trees: Option<Arc<std::sync::RwLock<()>>>,
    /// How often the window waited on a read ([`Explorer::list_wait`]), for a test of an action
    /// that waits on none.
    #[cfg(test)]
    pub(crate) waits: std::cell::Cell<usize>,
    /// Image sizes by path, from the thumbnail worker or a header read
    /// ([`Explorer::read_dims`]). They survive a sort and a refresh and feed the
    /// Tiles detail line, the infotip and the Details pane.
    image_dims: HashMap<PathBuf, (u32, u32)>,
    /// The listed folders' pictures ([`reprisefs::meta::folder_picture`]), by folder: Thumbnails
    /// view draws each one's thumbnail on its folder.
    pub(crate) pictures: HashMap<PathBuf, PathBuf>,
    /// [`Explorer::pictures`] the other way: the folders that wear each picture.
    picture_folders: HashMap<PathBuf, Vec<PathBuf>>,
    /// Files sent to [`Explorer::read_dims`]'s job in this listing, so each is read once.
    dims_asked: HashSet<PathBuf>,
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
    /// The place shown when a symlinked folder was opened, and its target's resolve
    /// ([`Explorer::open_folder`]), still unanswered.
    following: Option<(Place, Follow, Job<PathBuf>)>,
    /// Opened files whose opening ([`Explorer::open_file`]) has not answered.
    opening: Vec<(PathBuf, Job<Opened>)>,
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
    /// Lists the place again once a link it listed unfollowed answers.
    relist: reprisefs::listing::Relist,
    /// Told of another person's home folder that answers after Computer was listed.
    late_homes: Arc<reprisefs::opened::Late>,
    /// Lists the folder again when gvfs metadata (a folder icon Nautilus sets) changes in it.
    gvfs: reprisefs::gvfsmeta::Changes,
    pub hover: Option<Hover>,
    pub tip: Option<Tip>,
    pub folder_tip: Option<(PathBuf, Vec<String>)>,
    pub tip_walk: Option<live::TipWalk>,
    /// The window's tabs; the open one's state is the window's own.
    pub(crate) tabs: reprisekit::controls::doctabs::Tabs<tabs::TabState>,
    pub(crate) tab_press: Option<tabs::TabPress>,
    /// The closed tab a drag rests on, by its [`tabs::TabState::id`], and since when
    /// ([`drag::TAB_OPENS_AFTER`]).
    pub(crate) drop_tab: Option<(u64, std::time::Instant)>,
    /// The collapsed Folders node a drag rests on, by its tree path, and since when.
    pub(crate) drop_node: Option<(reprisekit::controls::treeview::Path, std::time::Instant)>,
    /// The selection and scroll a tab that opened gets back once its folder is listed.
    tab_view: Option<(Place, Vec<PathBuf>, (usize, i32))>,
}

/// The installed programs, scanned on a listing thread from the window's start, since the scan
/// reads the applications folder under home. A read that needs them calls [`AppIndex::ready`].
pub struct AppIndex {
    apps: Vec<reprisefs::apps::AppEntry>,
    scan: Option<Job<Vec<reprisefs::apps::AppEntry>>>,
    waited: bool,
    /// The process's watch on the applications folders, and the last of its scans taken in.
    rescan: Option<(std::sync::Arc<AppsWatch>, u64)>,
    /// Ids taken in from a scan that lacked a folder, which a later scan may override or mask.
    provisional: std::collections::HashSet<reprisefs::apps::DesktopId>,
}

/// One inotify watch on the applications folders for all of a process's windows. Each folder is
/// walked, watched and scanned on its own thread, so one on a dead mount holds only itself.
pub(crate) struct AppsWatch {
    dirs: Vec<PathBuf>,
    scan: fn(&Path) -> reprisefs::apps::DirApps,
    wine: WineLookup,
    watch: std::sync::Mutex<Option<Watch>>,
    /// What the watch was last pointed at ([`apps_watched`]).
    armed: std::sync::Mutex<Vec<(PathBuf, Option<std::ffi::OsString>)>>,
    /// Per folder of `dirs`.
    each: std::sync::Mutex<Vec<AppsDir>>,
    started: std::sync::Once,
    /// The count of scans, the programs of all folders' last scans, and whether every folder had one.
    found: std::sync::Mutex<(u64, std::sync::Arc<Vec<reprisefs::apps::AppEntry>>, bool)>,
    scanned: std::sync::Condvar,
    /// Whether a window's first wait for every folder ran out, so later windows skip it.
    waited_out: std::sync::atomic::AtomicBool,
}

/// Where [`AppsWatch`] finds a Wine that brings no entry.
pub(crate) struct WineLookup {
    /// The program folders it is watched for in.
    pub(crate) folders: Box<dyn Fn() -> Vec<PathBuf> + Send + Sync>,
    /// The entry that stands for it.
    pub(crate) entry: Box<dyn Fn() -> Option<reprisefs::apps::AppEntry> + Send + Sync>,
}

#[derive(Default)]
struct AppsDir {
    /// The folders it is watched through, `None` while its walk runs.
    watched: Option<Vec<(PathBuf, Option<std::ffi::OsString>)>>,
    last: Option<reprisefs::apps::DirApps>,
    /// While its thread runs: whether a change came in since the scan began.
    running: Option<bool>,
}

impl AppsWatch {
    /// The watch on `dirs`, each scanned by `scan`. It watches nothing until the first
    /// [`AppIndex::watching`].
    pub(crate) fn new(
        dirs: Vec<PathBuf>,
        scan: fn(&Path) -> reprisefs::apps::DirApps,
        wine: WineLookup,
    ) -> std::io::Result<std::sync::Arc<AppsWatch>> {
        let apps = std::sync::Arc::new(AppsWatch {
            each: std::sync::Mutex::new(dirs.iter().map(|_| AppsDir::default()).collect()),
            dirs,
            scan,
            wine,
            watch: Default::default(),
            armed: Default::default(),
            started: std::sync::Once::new(),
            found: Default::default(),
            scanned: Default::default(),
            waited_out: Default::default(),
        });
        let weak = std::sync::Arc::downgrade(&apps);
        reprisefs::apps::when_linked_folder_answers(move |_| {
            if let Some(apps) = weak.upgrade()
                && apps.started.is_completed()
            {
                apps.rescan();
            }
        });
        let weak = std::sync::Arc::downgrade(&apps);
        let watch = Watch::new(move || {
            if let Some(apps) = weak.upgrade() {
                apps.rescan();
            }
        })?;
        *reprisebus::mutex::lock(&apps.watch) = Some(watch);
        Ok(apps)
    }

    /// The process's watch on [`reprisefs::apps::default_dirs`], started by the first call.
    fn shared() -> Option<std::sync::Arc<AppsWatch>> {
        static WATCH: std::sync::OnceLock<Option<std::sync::Arc<AppsWatch>>> =
            std::sync::OnceLock::new();
        let watch = WATCH.get_or_init(|| {
            let dirs = reprisefs::apps::default_dirs();
            let wine = WineLookup {
                folders: Box::new(reprisefs::wine::watched_folders),
                entry: Box::new(reprisefs::wine::entry),
            };
            match AppsWatch::new(dirs, reprisefs::apps::scan_dir, wine) {
                Ok(watch) => Some(watch),
                Err(e) => {
                    log::warn!("explorer: no watch on the applications folders: {e}");
                    None
                }
            }
        });
        watch.clone()
    }

    /// Starts a scan of each folder whose thread is not running, and has each running one scan
    /// once more after its current scan.
    fn rescan(self: &std::sync::Arc<Self>) {
        let mut each = reprisebus::mutex::lock(&self.each);
        for (i, dir) in each.iter_mut().enumerate() {
            if let Some(again) = dir.running.as_mut() {
                *again = true;
                continue;
            }
            dir.running = Some(false);
            dir.watched = None;
            let apps = self.clone();
            let spawned = std::thread::Builder::new()
                .name("apps-scan".into())
                .spawn(move || apps.scan_dir(i));
            if let Err(e) = spawned {
                log::warn!("explorer: no thread to scan the applications folders: {e}");
                dir.running = None;
            }
        }
    }

    /// Folder `i`'s thread: walks it and watches what it found, again while a folder appeared
    /// during the adds, so one made since is watched before the scan reads it.
    fn scan_dir(&self, i: usize) {
        let dir = std::slice::from_ref(&self.dirs[i]);
        loop {
            for _ in 0..4 {
                let want = Some(apps_watched(dir));
                let mut each = reprisebus::mutex::lock(&self.each);
                if each[i].watched == want {
                    break;
                }
                each[i].watched = want;
                drop(each);
                self.arm();
            }
            let last = (self.scan)(&self.dirs[i]);
            if !self.publish(i, last) {
                return;
            }
        }
    }

    /// Points the watch at every folder whose walk has returned, and at the program folders for a
    /// Wine that brings no entry.
    fn arm(&self) {
        let bins = (self.wine.folders)()
            .into_iter()
            .flat_map(|dir| reprisefs::wine::NAMES.map(|n| (dir.clone(), Some(n.into()))));
        let mut armed = reprisebus::mutex::lock(&self.armed);
        let mut want: Vec<_> = (reprisebus::mutex::lock(&self.each).iter())
            .flat_map(|d| d.watched.iter().flatten().cloned())
            .collect();
        want.extend(bins);
        if *armed == want {
            return;
        }
        let Some(add) = reprisebus::mutex::lock(&self.watch)
            .as_mut()
            .map(Watch::watch_all_later)
        else {
            return;
        };
        add.run(&want);
        *armed = want;
    }

    /// Takes folder `i`'s scan and merges every folder's last into [`AppsWatch::found`], in one
    /// hold of both locks so the merge is never older than a scan taken. Whether to scan again.
    fn publish(&self, i: usize, last: reprisefs::apps::DirApps) -> bool {
        // Read before the locks, as a folder of `PATH` may not answer.
        let wine = (self.wine.entry)();
        let mut found = reprisebus::mutex::lock(&self.found);
        let mut each = reprisebus::mutex::lock(&self.each);
        let again = each[i].running == Some(true);
        each[i].last = Some(last);
        each[i].running = again.then_some(false);
        if again {
            each[i].watched = None;
        }
        let mut apps = reprisefs::apps::merge_dirs(each.iter().filter_map(|d| d.last.as_ref())).0;
        reprisefs::wine::add(&mut apps, wine);
        let complete = each.iter().all(|d| d.last.is_some());
        *found = (found.0 + 1, apps.into(), complete);
        self.scanned.notify_all();
        again
    }

    /// The programs once every folder was scanned, starting the scans on the first call.
    fn all_scanned(self: &std::sync::Arc<Self>) -> Vec<reprisefs::apps::AppEntry> {
        self.started.call_once(|| self.rescan());
        let mut found = reprisebus::mutex::lock(&self.found);
        while !found.2 {
            found = self.scanned.wait(found).unwrap_or_else(|e| e.into_inner());
        }
        found.1.as_ref().clone()
    }

    /// The programs of the last scan and whether it had every folder, when it is newer than scan
    /// `seen`.
    fn found_since(
        &self,
        seen: &mut u64,
    ) -> Option<(std::sync::Arc<Vec<reprisefs::apps::AppEntry>>, bool)> {
        let found = reprisebus::mutex::lock(&self.found);
        (found.0 != *seen).then(|| {
            *seen = found.0;
            (found.1.clone(), found.2)
        })
    }
}

/// The folders [`AppsWatch`] watches for `dirs`: each existing one and the folders below it that
/// the scan reads, as inotify is not recursive, and for a missing one its nearest existing
/// ancestor, counting only the entry on the way down.
fn apps_watched(dirs: &[PathBuf]) -> Vec<(PathBuf, Option<std::ffi::OsString>)> {
    let mut out = Vec::new();
    for dir in dirs {
        if dir.is_dir() {
            out.extend(
                (reprisefs::apps::entry_folders(dir).into_iter()).map(|folder| (folder, None)),
            );
            continue;
        }
        let mut child = dir.as_path();
        while let Some(up) = child.parent() {
            if up.is_dir() {
                out.push((up.to_path_buf(), child.file_name().map(Into::into)));
                break;
            }
            child = up;
        }
    }
    out
}

impl AppIndex {
    /// The programs `scan` finds, run on a listing thread that fires `wake` once it lands.
    pub(crate) fn scanning(
        wake: &repriseapp::Waker,
        scan: impl FnOnce() -> Vec<reprisefs::apps::AppEntry> + Send + 'static,
    ) -> AppIndex {
        let scan = Job::spawn(Some(wake), scan);
        AppIndex {
            apps: Vec::new(),
            scan: Some(scan),
            waited: false,
            rescan: None,
            provisional: Default::default(),
        }
    }

    /// The programs in [`reprisefs::apps::default_dirs`], with those installed since taken in by
    /// [`AppIndex::ready`].
    fn installed(wake: &repriseapp::Waker) -> AppIndex {
        use reprisefs::apps::{default_dirs, scan};
        match AppsWatch::shared() {
            Some(watch) => AppIndex::watching(wake, watch),
            None => AppIndex::scanning(wake, || scan(&default_dirs())),
        }
    }

    /// The programs in `watch`'s folders once each was scanned (not waited for while a window's
    /// wait ran out on one), then the watch's scans after each change.
    pub(crate) fn watching(wake: &repriseapp::Waker, watch: std::sync::Arc<AppsWatch>) -> AppIndex {
        let stalled = watch.waited_out.load(std::sync::atomic::Ordering::Relaxed)
            && !reprisebus::mutex::lock(&watch.found).2;
        let first = watch.clone();
        let index = if stalled {
            AppIndex::from(Vec::new())
        } else {
            AppIndex::scanning(wake, move || first.all_scanned())
        };
        AppIndex {
            rescan: Some((watch, 0)),
            ..index
        }
    }

    /// [`AppIndex::land`], waiting [`repriseapp::listjob::WAIT`] for the scan the first time unless
    /// a window's wait already ran out, then the watch's latest scan when it is newer.
    pub(crate) fn ready(&mut self) {
        let landed = self.land();
        let watch = self.rescan.as_ref().map(|(w, _)| w.clone());
        let waited_out = |w: &AppsWatch| w.waited_out.load(std::sync::atomic::Ordering::Relaxed);
        if !landed
            && !std::mem::replace(&mut self.waited, true)
            && !watch.as_deref().is_some_and(waited_out)
            && let Some(scan) = &self.scan
        {
            match scan.wait(repriseapp::listjob::WAIT) {
                Some(found) => self.merge(found, true),
                None => {
                    if let Some(w) = &watch {
                        w.waited_out
                            .store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            }
        }
        if let Some((watch, seen)) = &mut self.rescan
            && let Some((found, complete)) = watch.found_since(seen)
        {
            self.merge(found.as_ref().clone(), complete);
        }
    }

    /// Takes the scan if it came; whether it did.
    pub(crate) fn land(&mut self) -> bool {
        let Some(scan) = &self.scan else {
            return false;
        };
        let found = match scan.try_take() {
            Ok(found) => found,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                log::warn!("explorer: the scan of the installed programs panicked");
                Vec::new()
            }
        };
        self.merge(found, true);
        true
    }

    /// Listed programs keep their places (an open menu's rows index them) and stand over the scan's;
    /// a [`AppIndex::provisional`] one, and a Wine's without an entry of its own, takes the scan's
    /// entry, or is withdrawn once gone from it.
    fn merge(&mut self, found: Vec<reprisefs::apps::AppEntry>, complete: bool) {
        self.scan = None;
        let at: std::collections::HashMap<_, _> = (found.iter().enumerate())
            .map(|(i, a)| (a.id.clone(), i))
            .collect();
        let mut held_ids = vec![false; found.len()];
        for held in &mut self.apps {
            let provisional =
                self.provisional.contains(&held.id) || reprisefs::wine::is_own_entry(held);
            match at.get(&held.id) {
                Some(&i) => {
                    held_ids[i] = true;
                    if provisional {
                        *held = found[i].clone();
                    }
                }
                None if provisional => {
                    held.id = held.id.withdrawn();
                    held.shown = false;
                    held.mime_types.clear();
                    held.exec_line.clear();
                    held.actions.clear();
                }
                None => {}
            }
        }
        let added: Vec<_> = (found.into_iter().zip(held_ids))
            .filter_map(|(a, held)| (!held).then_some(a))
            .collect();
        if complete {
            self.provisional.clear();
        } else {
            self.provisional.extend(added.iter().map(|a| a.id.clone()));
        }
        self.apps.extend(added);
    }

    /// Whether the scan has not landed.
    pub(crate) fn is_scanning(&self) -> bool {
        self.scan.is_some()
    }
}

impl From<Vec<reprisefs::apps::AppEntry>> for AppIndex {
    fn from(apps: Vec<reprisefs::apps::AppEntry>) -> AppIndex {
        AppIndex {
            apps,
            scan: None,
            waited: true,
            rescan: None,
            provisional: Default::default(),
        }
    }
}

impl std::ops::Deref for AppIndex {
    type Target = Vec<reprisefs::apps::AppEntry>;

    fn deref(&self) -> &Self::Target {
        &self.apps
    }
}

impl std::ops::DerefMut for AppIndex {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.apps
    }
}

impl Explorer {
    fn new(start: Place, ctx: &mut Ctx) -> Explorer {
        let settings = Settings::load();
        let udisks = reprisefs::udisks::Udisks::system();
        let apps = AppIndex::installed(&ctx.wake);
        let mut ex = Explorer::unopened(start.clone(), settings, apps, udisks, ctx);
        ex.follow_volumes(ctx.wake.clone());
        ex.follow_shares(ctx.wake.clone());
        ex.follow_portable(ctx.wake.clone());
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
        if self.closing || self.search.asked().is_some() {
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

    /// Fills what waits on a description, the open sheet first, then the listed rows
    /// ([`Item::describing`]); one read at a time. True when something filled.
    pub(crate) fn land_type_reads(&mut self, ctx: &mut Ctx) -> bool {
        let mut filled = false;
        match self.type_read.as_ref().map(|j| j.try_take()) {
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) | None => {}
            Some(landed) => {
                self.type_read = None;
                if let Ok((mime, d)) = landed {
                    filled |= self.fill_described(&mime, d, ctx);
                }
            }
        }
        while let Some(mime) = self.next_to_describe() {
            match self.globs.memoised(&mime) {
                Some(d) => filled |= self.fill_described(&mime, d, ctx),
                None if self.type_read.is_some() => break,
                None => {
                    let globs = self.globs.clone();
                    let read = move || {
                        let d = globs.description(&mime);
                        (mime, d)
                    };
                    self.type_read = Some(self.spawn_read(ctx, read));
                    break;
                }
            }
        }
        filled
    }

    fn next_to_describe(&self) -> Option<String> {
        let sheet = self.props.as_ref().filter(|p| p.set.is_none());
        (sheet.and_then(|p| p.info.describing.clone()))
            .or_else(|| self.items.iter().find_map(|it| it.describing.clone()))
    }

    /// Puts `mime`'s description (None: the generic type, which a listed item already shows)
    /// wherever it waits, and sorts again by a Type column. Clears every wait on `mime`.
    fn fill_described(&mut self, mime: &str, described: Option<String>, ctx: &mut Ctx) -> bool {
        let waits = |describing: &Option<String>| describing.as_deref() == Some(mime);
        let sheet = (self.props.as_mut()).filter(|p| p.set.is_none() && waits(&p.info.describing));
        let filled = sheet.is_some_and(|p| props_host::fill_type(p, described.clone()));
        let whole = self.whole.as_mut().map(|w| &mut w.listed.items);
        for it in whole
            .into_iter()
            .flatten()
            .filter(|it| waits(&it.describing))
        {
            it.describing = None;
            if let Some(d) = &described {
                it.kind = d.clone();
            }
        }
        let mut listed = false;
        for (i, it) in self.items.iter_mut().enumerate() {
            if !waits(&it.describing) {
                continue;
            }
            it.describing = None;
            listed = true;
            let Some(d) = &described else {
                continue;
            };
            it.kind = d.clone();
            let Some(e) = self.sv.entries.get_mut(i) else {
                continue;
            };
            e.kind = d.clone();
            e.detail = match self.image_dims.get(&it.path) {
                Some(&dims) => shellview::image_detail(dims, d),
                None => shellview::tile_detail(e),
            };
        }
        if listed {
            let by_type = (self.sv.sort)
                .is_some_and(|(col, _)| self.sv.fields.get(col) == Some(&Field::Kind));
            if by_type {
                self.resort();
            }
            self.refresh_chrome(ctx);
        }
        filled || listed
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
            mounts_seen: String::new(),
            spaces: Default::default(),
            // A test's numbers are its own: the host's disks would land at any moment.
            statvfs: if cfg!(test) {
                |_| None
            } else {
                reprisefs::places::statvfs_totals
            },
            folder_free: Default::default(),
            playable_below: Default::default(),
            scanning: None,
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
            toolbar: ToolBar {
                items: Vec::new(),
                hot: None,
                pressed: None,
                latched: None,
                big: true,
                more_hot: false,
                more_held: false,
            },
            cmdbar: chrome::command_bar(),
            cmdbar_acts: Vec::new(),
            address: AddressBar::new(vec![ListItem::new("")], 0, None),
            navrow: Default::default(),
            crumb_drop: None,
            crumb_places: Vec::new(),
            search_crumb: None,
            details: Default::default(),
            shell_on: false,
            shell_min_w: 0,
            menu_min_w: Default::default(),
            address_job: Default::default(),
            address_places: Vec::new(),
            address_rows_for: None,
            crumb_menu: None,
            search: search::Search::default(),
            opened_to_search: false,
            folder_mode: None,
            narrow: search::Narrow::default(),
            terms: reprisekit::controls::searchterms::SearchTerms::new(search::term_keys()),
            terms_measured: None,
            whole: None,
            unread: None,
            looks: ReadIcons::default(),
            search_job: None,
            renamed: None,
            search_run: reprisefs::search::try_run,
            search_begun: 0,
            explorer_bar: ExplorerBar {
                title: tr!("explorer-unopened-folders"),
                width: settings.bar_width,
                hot_close: false,
                greyed: false,
            },
            taskpane: TaskPane::default(),
            pane_cmds: Vec::new(),
            pane_tips: Vec::new(),
            pane_key: None,
            bar_state: None,
            chrome_waits: Default::default(),
            place_icon: Place::Computer.icon_name(),
            favorite_icons: [None, None],
            special_icons: Vec::new(),
            new_icons: Vec::new(),
            status: StatusBar {
                panels: Vec::new(),
                grip: true,
                slider: None,
            },
            settings_saved: settings.clone(),
            settings_unsaved: Default::default(),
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
            undo_edits: None,
            undo_edits_pending: 0,
            templates: Vec::new(),
            paste: None,
            menu_paste: None,
            node_subject: None,
            node_volume: None,
            node_reads: None,
            paste_field: None,
            renames: 0,
            address_resets: 0,
            address_placed: String::new(),
            app_index,
            open_with_apps: Vec::new(),
            open_with_path: None,
            defaults: Default::default(),
            defaults_landed: false,
            defaults_read: None,
            type_read: None,
            send_to: Vec::new(),
            send: sendreads::SendReads::default(),
            dialogs: Default::default(),
            box_shown: Default::default(),
            answered: false,
            answered_in: None,
            flip: false,
            props: None,
            bin_props: None,
            bin_saves: Default::default(),
            folder_opts: None,
            folder_saves: Default::default(),
            folders: settings::Folders::current(),
            config_watch: (!cfg!(test))
                .then(|| {
                    let wake = ctx.wake.clone();
                    repriseconf::watch(move || wake.wake())
                })
                .flatten(),
            click_open: None,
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
            dialog_px: ctx.base_px(),
            forms: Theme::default(),
            clicks: DoubleClick::default(),
            rename_clicks: DoubleClick::default(),
            rename_drag: false,
            dialog_clicks: DoubleClick::default(),
            divider_clicks: DoubleClick::default(),
            alt_arm: AltArm::default(),
            enter_held: false,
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
            put_queue: std::collections::VecDeque::new(),
            clashing: std::collections::VecDeque::new(),
            removing: None,
            remove_queue: std::collections::VecDeque::new(),
            after_rotate: None,
            extracting: None,
            extract_queue: std::collections::VecDeque::new(),
            task_progress: None,
            logout_held: None,
            jobs_tx,
            jobs_rx,
            jobs_pending: 0,
            mounting: Vec::new(),
            start_menu_said: None,
            reads: Vec::new(),
            acting: Vec::new(),
            action_deadline: acting::ACTION_DEADLINE,
            landed_late: Arc::default(),
            closing: false,
            alone: false,
            for_desktop: false,
            thumbs: Thumbs::new(
                Arc::new(Decoders::default_set()),
                thumbs::cache_for(thumb_setting),
                thumb_setting.external_thumbnailers,
                ctx.wake.clone(),
            ),
            look_thumbs: None,
            look_generation: 0,
            generation: 0,
            selected_thumb: None,
            archives: {
                let wake = ctx.wake.clone();
                reprisefs::archive::Listings::waking(move || wake.wake())
            },
            zip_writes: false,
            extract_to: None,
            hidden_count: 0,
            drag_copies: Vec::new(),
            drag_most: drag::DRAG_MOST,
            put_holds: Vec::new(),
            clip_scratch: Default::default(),
            mounts_moved: Default::default(),
            bin_cut: Vec::new(),
            looked_through: HashSet::new(),
            departures: Default::default(),
            drawn_scale: 0,
            toolbar_px: 0,
            drawn_theme: None,
            list_icons: ListIcons::default(),
            reading: None,
            left: Vec::new(),
            filling: Vec::new(),
            browse_left: Vec::new(),
            #[cfg(test)]
            held: None,
            #[cfg(test)]
            held_listings: None,
            #[cfg(test)]
            held_trees: None,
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
            following: None,
            opening: Vec::new(),
            picks: Vec::new(),
            launches: Default::default(),
            printing: Printing::new(&tr!("print-errors-title")),
            pins: (!cfg!(test)).then(|| {
                let wake = ctx.wake.clone();
                reprisefs::pins::Pins::start(move || wake.wake())
            }),
            watch: match Watch::new({
                let wake = ctx.wake.clone();
                move || wake.wake()
            }) {
                Ok(w) => Some(w),
                Err(e) => {
                    log::warn!("no folder watch: {e}");
                    None
                }
            },
            tree_watch: None,
            tree_watched: Vec::new(),
            relist: {
                let wake = ctx.wake.clone();
                reprisefs::listing::Relist::new(move || wake.wake())
            },
            late_homes: {
                let wake = ctx.wake.clone();
                reprisefs::opened::Late::new(move || wake.wake())
            },
            gvfs: {
                let wake = ctx.wake.clone();
                reprisefs::gvfsmeta::Changes::new(move || wake.wake())
            },
            hover: None,
            tip: None,
            folder_tip: None,
            tip_walk: None,
            tabs: {
                let mut tabs = reprisekit::controls::doctabs::Tabs::new();
                tabs.strip.adder_menu = false;
                let label = start.title();
                tabs.open(
                    tabs::TabState::at(start, shellview::Mode::Details, None),
                    label,
                );
                tabs
            },
            tab_press: None,
            drop_tab: None,
            drop_node: None,
            tab_view: None,
        }
    }

    /// Builds the chrome and lists `start`. The drives are scanned first, on a listing thread
    /// ([`Explorer::sync_drives`]): the address drop and a start under a drive need them.
    fn first_show(&mut self, start: Place, ctx: &mut Ctx) {
        self.follow_forms(ctx);
        self.follow_look(ctx);
        self.sync_drives(ctx);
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
            let active = self.bar.is_active();
            let strip = self.strip_h(ctx);
            window::shell_layout(ctx.size, &self.settings, active, strip, &cm)
        })
    }

    /// The menu bar shows: always under the rebar layout, under the shell layout while Alt or
    /// the Layout setting shows it.
    pub fn bar_shown(&self, ctx: &Ctx) -> bool {
        self.shell_layout(ctx).is_none_or(|sl| sl.menu.is_some())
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
            self.menu_min_w
                .follow(&self.settings, &self.bar, &ctx.text, px, &cm);
        }
        if shell == self.shell_on {
            return;
        }
        self.shell_on = shell;
        self.popup = None;
        self.bar.close();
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
            return window::Layout::of_shell(&sl, ctx.size, &ctx.theme.controls());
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

    /// How many rows of the window's top the frame's glass shows through: the rebar, under a
    /// look whose frame runs down under the client.
    pub fn glass_top(&self, ctx: &Ctx) -> i32 {
        if reprisekit::look::client_glass(&ctx.theme, true).is_none() {
            return 0;
        }
        let lay = self.layout(ctx);
        match lay.rebar.y == lay.client.y {
            true => lay.etch_y - lay.client.y,
            false => 0,
        }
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
            .layout(
                &ctx.text,
                ctx.theme.fonts.size_px,
                menu,
                &ctx.theme.controls(),
            )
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
            false => [
                &shellview::details_fields()[..],
                &self.settings.sort_songs(),
            ]
            .concat(),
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
            sort_photos: false,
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
            can_paste: repriseapp::clipboard_has_files(),
            can_paste_image: repriseapp::clipboard_has_image(),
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
            extract: None,
            archive: matches!(self.place, Place::Archive(..)),
            extract_entries: self.extract_entries_label(),
            customize: !self.place.read_only()
                && (self.place.path()).is_some_and(|p| !self.drive_mounts.contains(&p)),
            local_paths: self.selected_local().is_some(),
            compress: None,
            no_bsdtar: false,
            cannot_extract: false,
            disk_image: false,
            play: false,
            enqueue: false,
            print: false,
            edit: false,
            rotate: false,
            background: false,
            allow_launching: false,
            start_menu: None,
            paste_into_zip: false,
            zip_password: None,
            choose_details: self.folder_columns(),
            into_zip: self.zip_view().is_some(),
            relabel: (self.sv.selection.single()).is_some_and(|i| self.relabel_target(i).is_some()),
            pinned: None,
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
                let wake = ctx.wake.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(SETTINGS_SAVE_AFTER);
                    wake.wake();
                });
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
            let written = self
                .settings
                .save(&self.settings_saved, &self.settings_unsaved);
            let base = std::mem::replace(&mut self.settings_saved, self.settings.clone());
            let unsaved = self.settings_unsaved.clone();
            let wait = match settings::writes_stuck() {
                true => std::time::Duration::ZERO,
                false => repriseapp::CLOSE_WAIT,
            };
            self.spawn_job(ctx, move || {
                if written.wait(wait).is_none() {
                    use std::sync::mpsc::TryRecvError::Disconnected;
                    if matches!(written.try_take(), Err(Disconnected)) {
                        log::warn!("explorer: the settings write did not run");
                        settings::unwritten(base, &unsaved);
                    }
                }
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
            Place::Device { uri, .. } => (self.device(uri))
                .filter(|d| d.mount.is_none())
                .map(Unmounted::Device),
            _ => None,
        }
    }

    /// The phone or camera at gio address `uri`, mounted or not.
    fn device(&self, uri: &str) -> Option<reprisefs::portable::Device> {
        (reprisefs::portable::with_mounts(&self.portable, &self.shares.shares).into_iter())
            .find(|d| d.uri == uri)
    }

    /// Go somewhere new, recorded in the history. Going where we already are
    /// is a refresh: Enter on unchanged address text re-lists the folder. A search under way
    /// or shown there ends instead, back to the folder's listing. An unmounted drive's device
    /// or phone's address (its Folders node) mounts, then shows.
    pub fn go(&mut self, place: Place, ctx: &mut Ctx) -> Reply {
        match self.unmounted_at(&place) {
            Some(Unmounted::Volume(v)) => return self.mount_and_open(*v, ctx),
            Some(Unmounted::Device(d)) => return self.mount_device_and_open(d, ctx),
            None => {}
        }
        if let Place::Device { uri, .. } = &place {
            // Mounted since its node was listed, or unplugged: then its node goes, and the tree
            // picks the place the view shows again.
            return match self.device(uri).and_then(|d| d.mount) {
                Some(at) => self.go(Place::Folder(at), ctx),
                None => {
                    let here = self.place.clone();
                    self.tree_follow(&here, ctx);
                    self.refill_tree_node(&Place::Computer, ctx);
                    Reply::redraw()
                }
            };
        }
        if let Place::Network(uri) = &place
            && self.awaits_server(&place)
        {
            // A share or server pinned or among the Favorites.
            return match reprisefs::netshare::folder_of(uri, &self.shares.shares) {
                Some(at) => self.go(Place::Folder(at), ctx),
                None => self.connect_to(uri, ctx),
            };
        }
        self.arrive(place, ctx)
    }

    /// Whether going to `place` connects first: a share by its address, or a server whose shares
    /// the window neither shows nor reads.
    pub(crate) fn awaits_server(&self, place: &Place) -> bool {
        let shown = *place == self.place && self.unread.is_none();
        let read = self.reading.as_ref().is_some_and(|r| r.key.0 == *place);
        place.connects() || place.is_server() && !shown && !read
    }

    /// [`Explorer::go`] to a place that can be listed, as a server just connected.
    pub(crate) fn arrive(&mut self, place: Place, ctx: &mut Ctx) -> Reply {
        if place == self.place {
            // Going where the window already is drops another place still being read.
            if let Some(r) = self.reading.take_if(|r| r.key.0 != place) {
                self.leave(r);
            }
            let ended = self.end_search(ctx).unwrap_or_default();
            return ended.and(self.refresh_asked(ctx));
        }
        self.history.visit(place.clone());
        self.show(place, ctx)
    }

    /// Goes to typed address text. Whether a typed folder exists is asked on a listing thread
    /// through `is_dir`, so one on a dead mount never hangs the loop; an answer later than
    /// [`repriseapp::listjob::WAIT`] lands on a wake ([`Explorer::take_checked`]).
    pub(crate) fn navigate(
        &mut self,
        text: &str,
        is_dir: impl FnOnce(&Path) -> bool + Send + 'static,
        ctx: &mut Ctx,
    ) -> Reply {
        let typed = text.trim();
        self.checking = None;
        let Some((place, dir)) = Place::read_address(typed, Some(&self.place), &self.shares.shares)
        else {
            return self.not_found(typed, ctx);
        };
        let Some(dir) = dir else {
            return self.go(place, ctx);
        };
        let job = self.check_place(place.clone(), dir, is_dir, ctx);
        match job.wait(repriseapp::listjob::WAIT) {
            Some(found) => self.checked(Some(typed), place, found, ctx),
            None => {
                self.checking = Some(Checking {
                    typed: Some(typed.to_string()),
                    place,
                    from: self.place.clone(),
                    job,
                });
                Reply::none()
            }
        }
    }

    /// Goes to a typed folder whose check ([`Explorer::navigate`]) answered late, unless the
    /// window has moved on since.
    pub(crate) fn take_checked(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let found = self.checking.as_ref()?.job.take()?;
        let c = self.checking.take()?;
        (c.from == self.place).then(|| self.checked(c.typed.as_deref(), c.place, found, ctx))
    }

    fn checked(&mut self, typed: Option<&str>, place: Place, found: Found, ctx: &mut Ctx) -> Reply {
        match (typed, found) {
            (Some(_), Found::Place(found)) => self.go(found, ctx),
            (Some(typed), Found::File(it)) => self.open_typed(typed, *it, ctx),
            (Some(typed), _) => self.not_found(typed, ctx),
            (None, Found::Place(found)) if found == place => Reply::none(),
            (None, Found::Place(found)) => {
                self.history = History::new(found.clone());
                self.show(found, ctx)
            }
            (None, found) => {
                self.history = History::new(Place::Home);
                let shown = self.show(Place::Home, ctx);
                // A start folder inside an archive says it is not there, as typing it would.
                match found {
                    Found::NotHeld(path) => shown.and(self.not_found(&path.to_string_lossy(), ctx)),
                    _ => shown,
                }
            }
        }
    }

    /// Checks on a listing thread that the folder `dir` typed for `place` is there, through
    /// `is_dir`, or else that it names a folder of a compressed folder ([`archive_place`]) or a
    /// file.
    fn check_place(
        &mut self,
        place: Place,
        dir: PathBuf,
        is_dir: impl FnOnce(&Path) -> bool + Send + 'static,
        ctx: &Ctx,
    ) -> Job<Found> {
        // Only an archive on the path asks the programs, whether one opens it instead.
        let archived = (dir.ancestors().filter_map(|p| p.file_name())).any(|n| {
            (self.globs.mime_of_name(&n.to_string_lossy()))
                .is_some_and(|m| reprisefs::extract::is_archive(&m))
        });
        if archived {
            self.app_index.ready();
        }
        let (globs, apps) = (self.globs.clone(), self.app_index.clone());
        let archives = self.archives.clone();
        Job::spawn(Some(&ctx.wake), move || match is_dir(&dir) {
            true => Found::Place(place),
            false => match archive_place(&dir, &globs, &apps, &archives) {
                Found::Missing if dir.is_file() => {
                    Found::File(Box::new(reprisefs::listing::item_at(&dir, &globs)))
                }
                found => found,
            },
        })
    }

    /// The file `it` typed into the Address as `typed` opens as a double click opens it, and the
    /// field names the place shown again unless it has been typed in since.
    fn open_typed(&mut self, typed: &str, it: Item, ctx: &mut Ctx) -> Reply {
        if self.address.text().trim() == typed {
            self.reset_address_here(ctx);
        }
        let how = Confirm::on_open(repriseconf::current().confirm_scripts);
        self.open_item(
            it,
            repriseconf::current().script_open,
            how,
            Follow::Here,
            ctx,
        )
    }

    /// Opens the window built by `build` on the command line's [`Start`]. Its folder is checked
    /// on a listing thread beside the first listing, as typed text is ([`Explorer::navigate`]),
    /// so the window maps even when the folder sits on a dead mount; a missing folder opens Home.
    fn open(
        start: Start,
        is_dir: impl FnOnce(&Path) -> bool + Send + 'static,
        build: impl FnOnce(Place, &mut Ctx) -> Explorer,
        ctx: &mut Ctx,
    ) -> Explorer {
        let Start {
            place,
            dir,
            select,
            connect,
            alone,
            search,
            tabs,
        } = start;
        let mut ex = build(place.clone(), ctx);
        let check = dir.map(|d| ex.check_place(place.clone(), d, is_dir, ctx));
        if let Some(tabs) = tabs {
            ex.restore_tabs(tabs, ctx);
        }
        ex.alone = alone.is_some();
        ex.for_desktop = matches!(alone, Some(Alone::Delete { .. } | Alone::EmptyBin));
        if !select.is_empty() {
            ex.select_once_listed(place.clone(), select, ctx);
        }
        if let Some(job) = check {
            // A listing still being read means the mount is slow: the check would be too.
            let found = match ex.reading {
                None => job.wait(repriseapp::listjob::WAIT),
                Some(_) => job.take(),
            };
            match found {
                Some(found) => {
                    let _ = ex.checked(None, place, found, ctx);
                }
                None => {
                    ex.checking = Some(Checking {
                        typed: None,
                        place: place.clone(),
                        from: place,
                        job,
                    })
                }
            }
        }
        if let Some(uri) = connect {
            let _ = ex.connect_to(&uri, ctx);
        }
        if let Some(text) = search {
            ex.opened_to_search = true;
            let _ = ex.search_focus();
            if !text.is_empty() {
                let _ = ex
                    .navrow
                    .search
                    .key(reprisekit::textedit::EditKey::Insert(text));
                let _ = ex.run_search(ctx);
            }
        }
        ex
    }

    /// Up and Back: `place` shown by `show`, with the folder the window leaves selected there.
    pub(crate) fn return_to(
        &mut self,
        place: Place,
        ctx: &mut Ctx,
        show: impl FnOnce(&mut Self, Place, &mut Ctx) -> Reply,
    ) -> Reply {
        let left = match (&place, &self.place) {
            (Place::Desktop, _) => self.place.row_path().or_else(|| self.place.path()),
            (Place::Archive(up, _), Place::Archive(file, inner)) if up != file => {
                reprisefs::archivecopy::holder(file).map(|(outer, entry)| outer.join(entry))
            }
            (_, Place::Archive(file, inner)) => Some(place::in_archive(file, inner)),
            _ => self.place.path(),
        };
        let reply = show(self, place.clone(), ctx);
        if let Some(left) = left {
            self.select_once_listed(place, vec![left], ctx);
        }
        reply
    }

    /// The place the window is reading to show, else the one it shows.
    pub(crate) fn heading(&self) -> &Place {
        self.reading.as_ref().map_or(&self.place, |r| &r.key.0)
    }

    /// Selects `paths` in `place`, the first scrolled into view ([`Explorer::once_listed`]).
    pub(crate) fn select_once_listed(&mut self, place: Place, paths: Vec<PathBuf>, ctx: &mut Ctx) {
        let _ = self.once_listed(place, AfterRead::Select(paths), ctx);
    }

    /// Runs `after` on `place`'s listing: now when it is the listing shown, else once the read
    /// of `place` under way lands. Dropped when the window is reading or showing another place.
    pub(crate) fn once_listed(&mut self, place: Place, after: AfterRead, ctx: &mut Ctx) -> Reply {
        match &mut self.reading {
            Some(r) if r.key.0 == place => {
                r.after.push(after);
                Reply::none()
            }
            None if place == self.place => self.run_after(vec![after], ctx),
            _ => Reply::none(),
        }
    }

    /// Runs what waited on the listing now shown ([`Reading::after`]).
    fn run_after(&mut self, after: Vec<AfterRead>, ctx: &mut Ctx) -> Reply {
        let mut reply = Reply::none();
        for a in after {
            reply = reply.and(match a {
                AfterRead::Select(paths) => {
                    self.select_shown(&paths, ctx);
                    Reply::none()
                }
                AfterRead::Search(text) => self.search_in_place(text, ctx),
                AfterRead::New(_) if self.unread.is_some() => Reply::none(),
                AfterRead::New(cmd) => self.run(cmd, ctx),
                AfterRead::LeaveAddress if self.focus == Focus::Address => {
                    self.focus = Focus::View;
                    self.sync_nav_row();
                    Reply::redraw()
                }
                AfterRead::LeaveAddress => Reply::none(),
            });
        }
        reply
    }

    /// Re-list the current place, keeping the selection by path and leaving the
    /// history alone. The Folders tree reads the place's node again. A closed window lists
    /// nothing.
    pub fn refresh(&mut self, ctx: &mut Ctx) -> Reply {
        self.relist(false, ctx)
    }

    /// [`Explorer::refresh`] the user asked for: F5, View > Refresh, and Enter on the address
    /// already shown. Its listing also reads the shown songs' tags and walks what plays
    /// below a Music or Videos folder again.
    pub(crate) fn refresh_asked(&mut self, ctx: &mut Ctx) -> Reply {
        self.media.stale(&self.items);
        self.relist(true, ctx)
    }

    fn relist(&mut self, asked: bool, ctx: &mut Ctx) -> Reply {
        if self.closing {
            return Reply::none();
        }
        let here = self.place.clone();
        self.refill_tree_node(&here, ctx);
        if let Some(reply) = self.search_again(ctx) {
            return reply;
        }
        if self.reading.as_ref().is_some_and(|r| r.key.0 != self.place) {
            // The place being read is newer than the listing shown.
            return Reply::none();
        }
        let here = self.place.clone();
        if here == Place::Computer {
            self.mounts_seen.clear();
        }
        if asked {
            self.playable_below.rewalk();
        }
        if let Some(reply) = self.leave_drive(ctx) {
            return reply;
        }
        self.keeping_view(ctx, |ex, ctx| ex.show(here, ctx))
    }

    /// Runs `list`, a listing of the place shown, keeping the selection, a rename in progress
    /// and the scroll position. A selection that left whole goes by [`Explorer::hand_on`].
    fn keeping_view(
        &mut self,
        ctx: &mut Ctx,
        list: impl FnOnce(&mut Self, &mut Ctx) -> Reply,
    ) -> Reply {
        self.note_renames();
        let (chosen, focused) = (self.selection_paths(), self.kept_focus());
        let listed: Vec<PathBuf> = match chosen.is_empty() {
            true => Vec::new(),
            false => self.items.iter().map(|it| it.path.clone()).collect(),
        };
        // The folder watch fires refreshes unasked; they keep the scroll position.
        let (top, left) = (self.sv_layout.shown_top(&self.sv), self.sv.left);
        // A rename in progress survives the re-listing, by path: the folder watch
        // fires one the instant New > Folder writes its folder.
        let editing = self
            .sv
            .edit
            .as_ref()
            .and_then(|(i, ed)| self.items.get(*i).map(|it| (it.path.clone(), ed.clone())));
        // The listing drops the selection for a moment, and the note with it.
        let said = self.start_menu_said.take();
        let reply = list(self, ctx);
        let kept: Vec<PathBuf> = chosen.iter().map(|p| self.now_at(p)).collect();
        let focused = focused.map(|(p, placed)| (self.now_at(&p), placed));
        self.reselect(&kept, focused);
        self.start_menu_said = said;
        if let Some((path, ed)) = editing
            && let Some(j) = self.index_of(&self.now_at(&path))
        {
            self.sv.edit = Some((j, ed));
        }
        self.restore_scroll(top, left, ctx);
        self.hand_on(chosen, listed, ctx);
        self.departures.spend();
        self.refresh_chrome(ctx);
        reply
    }

    /// Takes in the renames the folder watch saw since the last call.
    fn note_renames(&mut self) {
        if let Some(watch) = &mut self.watch {
            self.departures.renamed(watch.take_renames());
        }
    }

    /// The path the entry once listed at `path` has now: the one it was renamed to, once `path`
    /// is listed no more.
    fn now_at(&self, path: &Path) -> PathBuf {
        let to = match self.index_of(path) {
            Some(_) => None,
            None => self.departures.new_name(path),
        };
        to.unwrap_or(path).to_path_buf()
    }

    /// After a re-listing that dropped every entry of the selection `chosen` of the listing
    /// `listed`, selects what takes its place ([`departures::Heir`]), now or, for an empty `chosen`
    /// after an earlier one, once its report is in. An entry the Search field only narrows out of
    /// view leaves the selection empty, as does one a drag took away.
    fn hand_on(&mut self, chosen: Vec<PathBuf>, listed: Vec<PathBuf>, ctx: &Ctx) {
        if !self.sv.selection.set.is_empty() {
            return self.departures.settle();
        }
        let mut departures = std::mem::take(&mut self.departures);
        let narrowed: HashSet<&Path> = match self.narrow.applied.is_empty() {
            true => HashSet::new(),
            false => (self.all_items().iter()).map(|it| &*it.path).collect(),
        };
        if chosen.is_empty() {
            departures.relisted(|p| self.index_of(p).is_some() || narrowed.contains(p));
        } else {
            let left: Vec<&PathBuf> = (chosen.iter())
                .filter(|p| !narrowed.contains(p.as_path()))
                .collect();
            departures.lose(&left, &self.dragged.iter().collect(), listed);
        }
        self.departures = departures;
        match self.departures.heir(|p| self.index_of(p)) {
            None => {}
            Some(departures::Heir::Next(i)) => {
                self.sv.selection.set_only(Some(i));
                self.departures.settle();
                let lay = self.layout(ctx);
                let sl = self.view_layout(lay.view, ctx);
                shellview::follow(&mut self.sv, &sl);
            }
            Some(departures::Heir::Focus(i)) => {
                self.sv.selection.focus.get_or_insert(i);
                self.sv.selection.placed = true;
            }
        }
    }

    /// Lists `place`. Its folder is read on a thread; one that takes longer than [`LIST_WAIT`]
    /// lands later through [`Explorer::take_read`], the window showing the listing before
    /// until then. A search under way or shown ends here, and the Search field empties, as it does
    /// for another place. A closed window lists nothing.
    pub fn show(&mut self, place: Place, ctx: &mut Ctx) -> Reply {
        if self.closing {
            return Reply::none();
        }
        let ended = self.search.cancel();
        if ended || place != self.place {
            self.navrow.search.clear();
            self.narrow = search::Narrow::default();
        }
        if ended {
            self.refresh_chrome(ctx);
        }
        self.opened_to_search &= place == self.place;
        self.search_job = None;
        self.sync_drives(ctx);
        let archive = |p: &Place| match p {
            Place::Archive(file, _) => Some(file.clone()),
            _ => None,
        };
        if archive(&place) != archive(&self.place) {
            // A listing of the archive left is stopped, and a read of it is not joined later.
            if archive(&self.place).is_some() {
                self.archives.cancel();
            }
            self.left.retain(|r| archive(&r.key.0).is_none());
        }
        let key = (place, self.folders.show_hidden, ctx.icons.scale());
        // A read of the same place under another hidden-files setting or scale hands its work on.
        let mut carried = Vec::new();
        if let Some(mut r) = self.reading.take_if(|r| r.key != key) {
            if r.key.0 == key.0 {
                carried = std::mem::take(&mut r.after);
            }
            self.leave(r);
        }
        let mut joined = self.reading.take().or_else(|| {
            let i = self.left.iter().position(|r| r.key == key)?;
            Some(self.left.swap_remove(i))
        });
        // What waits on the read runs from `take_read`, once the listing is shown and outside any
        // `keeping_view` of this relist.
        if let Some(mut r) = joined.take_if(|r| !r.after.is_empty()) {
            r.again = true;
            self.reading = Some(r);
            return Reply::none();
        }
        let (begun, job, again) = match joined {
            Some(r) => (r.begun, r.job, true),
            None => {
                let (begun, job) = self.spawn_listing(key.0.clone(), ctx);
                (begun, job, false)
            }
        };
        if !carried.is_empty() {
            self.reading = Some(Reading {
                key,
                job,
                begun,
                again,
                after: carried,
                fresh: !again,
            });
            return Reply::none();
        }
        match job.wait(self.list_wait()) {
            Some(read) => {
                let reply = self.show_read(read, ctx);
                self.departures.landed(begun);
                if again {
                    self.read_again(ctx);
                }
                reply
            }
            None => {
                self.reading = Some(Reading {
                    key,
                    job,
                    begun,
                    again,
                    after: Vec::new(),
                    fresh: false,
                });
                Reply::none()
            }
        }
    }

    /// Keeps `r`, a read of a place navigated away from, for a visit back to join, dropping the
    /// left reads that have landed.
    fn leave(&mut self, mut r: Reading) {
        r.after.clear();
        self.left.retain(|l| l.job.take().is_none());
        if r.job.take().is_none() {
            self.left.push(r);
        }
    }

    /// Starts another read of the place shown without waiting for it: what a relist that joined
    /// an older read asked for.
    fn read_again(&mut self, ctx: &Ctx) {
        let place = self.place.clone();
        let (begun, job) = self.spawn_listing(place.clone(), ctx);
        self.reading = Some(Reading {
            key: (place, self.folders.show_hidden, ctx.icons.scale()),
            job,
            begun,
            again: false,
            after: Vec::new(),
            fresh: false,
        });
    }

    /// Starts the read of `place` on a listing thread that wakes the window once it answers, with
    /// the listing's number ([`departures::Departures::begin`]).
    /// While a test holds listings, it waits for the test's write lock to drop first.
    fn spawn_listing(&mut self, place: Place, ctx: &Ctx) -> (u64, Job<Read>) {
        let begun = self.departures.begin();
        let (read, fill) = self.reader(place, ctx);
        self.filling.extend(fill);
        #[cfg(test)]
        if let Some(gate) = self.held_listings.clone() {
            let job = Job::spawn(Some(&ctx.wake), move || {
                drop(gate.read());
                read()
            });
            return (begun, job);
        }
        (begun, Job::spawn(Some(&ctx.wake), read))
    }

    /// The read of `place` for a listing's thread. The Folders nodes on the way are read beside
    /// it on a thread of their own and taken while each comes within [`Explorer::tree_wait`]: a
    /// node that does not answer (a Desktop on a home that stopped answering) and those after it
    /// are left to [`Explorer::tree_follow_with`]. A node whose fill is out ([`Explorer::fill_node`])
    /// and those after it are not read again, so relists on a dead home hold one thread. The first
    /// node read is that node's fill from the start, returned for `filling`: a listing left before
    /// it lands, or overtaken by another, holds no read of its own.
    pub(crate) fn reader(
        &self,
        place: Place,
        ctx: &Ctx,
    ) -> (
        impl FnOnce() -> Read + Send + 'static,
        Option<foldertree::Fill>,
    ) {
        let (globs, show_hidden) = (self.globs.clone(), self.folders.show_hidden);
        let (drives, volumes) = (self.drives.clone(), self.volumes.clone());
        let shares = self.shares.shares.clone();
        let portable = self.portable.clone();
        let late = self.late_homes.clone();
        let mounts = self.drive_mounts.clone();
        let mut to_fill = foldertree::to_fill(&self.tree, &self.tree_places, &place, &mounts);
        let out = |p: &Place| self.filling.iter().any(|f| f.place == *p);
        if let Some(k) = to_fill.iter().position(out) {
            to_fill.truncate(k);
        }
        let first = to_fill
            .first()
            .and_then(|p| Some((p.clone(), self.tree_path_of(p)?)));
        let (mut fill_tx, fill) = match first {
            Some((p, at)) => {
                let (tx, job) = Job::pair();
                let fill = foldertree::Fill {
                    listing: true,
                    ..foldertree::Fill::new(p, at, job)
                };
                (Some(tx), Some(fill))
            }
            None => (None, None),
        };
        let scale = ctx.icons.scale();
        let sizes = shellview::listing_px(self.sv.mode, ctx.theme.text);
        let archives = self.archives.clone();
        let world = foldertree::World {
            scale,
            ..self.tree_world()
        };
        let tree_wait = self.tree_wait();
        let wake = ctx.wake.clone();
        #[cfg(test)]
        let held_trees = self.held_trees.clone();
        let read = move || {
            let (sends, jobs): (Vec<_>, Vec<_>) = (to_fill.into_iter())
                .map(|p| {
                    let (tx, job) = Job::pair();
                    ((p.clone(), tx), (p, job))
                })
                .unzip();
            if !sends.is_empty() {
                drop(Job::spawn(None, move || {
                    #[cfg(test)]
                    let _held = held_trees.as_ref().map(|gate| gate.read());
                    let inp = world.inputs();
                    for (p, tx) in sends {
                        let at = (world.px, world.scale);
                        let read = foldertree::read_kids(&p, &inp, &[], at, &world.specials);
                        if let Some(fill) = fill_tx.take() {
                            let _ = fill.send(read.clone());
                        }
                        let listed = tx.send(read).is_ok();
                        wake.wake();
                        if !listed {
                            break;
                        }
                    }
                }));
            }
            let opened = match place {
                // A test's Computer does not depend on who has an account on the machine.
                Place::Computer if !cfg!(test) => reprisefs::opened::by_others(&late),
                _ => Vec::new(),
            };
            let devices = place::Devices {
                drives: &drives,
                volumes: &volumes,
                shares: &shares,
                portable: &portable,
                opened: &opened,
            };
            let listed = match &place {
                Place::Archive(file, inner) => {
                    place::archive_listing(&archives, (file, inner), &globs, show_hidden)
                }
                _ => list(&place, &globs, show_hidden, devices),
            };
            let icons = place::read_icons(&listed.items, &opened, sizes, scale);
            let (mut tree, mut late) = (Vec::new(), None);
            for (p, job) in jobs {
                match job.wait(tree_wait) {
                    Some(kids) => tree.push((p, kids)),
                    None => {
                        late = Some((p, job));
                        break;
                    }
                }
            }
            Read {
                place,
                listed,
                icons,
                sizes,
                tree,
                late,
                templates: Some(place::templates()),
            }
        };
        (read, fill)
    }

    /// Shows a place read late ([`Explorer::show`]), keeping the view when it is the one shown.
    pub(crate) fn take_read(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let read = self.reading.as_ref()?.job.take()?;
        let Reading {
            begun,
            again,
            after,
            fresh,
            ..
        } = self.reading.take()?;
        self.departures.landed(begun);
        let reply = if read.place == self.place {
            self.keeping_view(ctx, |ex, ctx| ex.show_read(read, ctx))
        } else {
            self.show_read(read, ctx)
        };
        // A relist joined this read after it started, so what waits on the listing waits on the
        // read it asked for, once.
        let reply = match (again, fresh || after.is_empty()) {
            (true, false) => {
                self.read_again(ctx);
                if let Some(r) = &mut self.reading {
                    (r.after, r.fresh) = (after, true);
                }
                reply
            }
            (true, true) => {
                self.read_again(ctx);
                reply.and(self.run_after(after, ctx))
            }
            (false, _) => reply.and(self.run_after(after, ctx)),
        };
        self.follow_tab_view(ctx);
        Some(reply)
    }

    fn show_read(&mut self, read: Read, ctx: &mut Ctx) -> Reply {
        let seen_empty = match &self.whole {
            Some(whole) => whole.listed.items.is_empty(),
            None => self.items.is_empty(),
        };
        let read = match self.search.shown() {
            Some(_) => {
                self.whole = None;
                read
            }
            None => self.keep_whole(read, ctx),
        };
        let Read {
            place,
            listed:
                Listed {
                    items,
                    groups,
                    error,
                    zip_writes,
                    extract_to,
                    hidden,
                    ..
                },
            icons: read_icons,
            sizes,
            tree,
            late,
            templates,
        } = read;
        if let Some(templates) = templates {
            self.templates = templates;
            self.wear_new_icons(ctx);
        }
        self.search_view();
        // A folder opens on its own sort, Show in Groups and view; search results keep theirs,
        // and a tab put back the view it showed when its folder keeps none.
        let moved = place != self.place;
        if moved {
            self.departures.leave();
            self.settings.follow_folder(place.sort_key().as_deref());
            let tab_put = self.settings.view.is_none()
                && (self.tab_view.as_ref()).is_some_and(|(p, ..)| *p == place);
            if !tab_put {
                let view = self
                    .settings
                    .folder_view(pane::kind_view(&self.roots, &place));
                match &mut self.folder_mode {
                    Some(mode) => *mode = view,
                    None => self.sv.set_mode(view),
                }
            }
        }
        self.settings.plays = pane::Plays::of(&self.roots, &place);
        self.settings.pictures = pane::is_pictures(&self.roots, &place);
        // A place, a kind of listing or a folder seen empty opens afresh; a re-listing keeps Name.
        let fresh = self.set_columns(&place) || moved || seen_empty;
        if moved && self.search.shown().is_none() && self.folder_columns() {
            self.sv.sort = Some(self.settings.folder_sort());
        }
        self.unread = error.clone();
        self.hidden_count = hidden;
        self.put_items(&place, items, groups, read_icons, sizes, ctx);
        if matches!(error, Some(place::Unread::Locked | place::Unread::Why(_))) {
            self.show_note(None, NoteAct::None);
        }
        self.zip_writes = zip_writes;
        self.extract_to = extract_to;
        self.link_status = None;
        // A bin item's sheet goes once its item is no longer listed as it was.
        let stale_sheet =
            self.props
                .as_ref()
                .and_then(|p| p.restore.as_ref())
                .is_some_and(|item| {
                    !self.all_items().iter().any(|it| {
                        it.path == item.path && it.trashed.as_deref() == item.record.as_ref()
                    })
                });
        let closed = match stale_sheet {
            true => self.close_props(ctx),
            false => Reply::none(),
        };
        if fresh {
            self.fit_name(ctx);
        }
        let relisted = place == self.place;
        self.place = place.clone();
        let on_drive = (place.path()).and_then(|p| reprisefs::places::drive_root(&p));
        // A relist that ran into the unmount keeps the drive for the next look to miss.
        if !relisted || on_drive.is_some() {
            self.on_drive = on_drive;
        }
        if !relisted {
            self.refill_address_rows(ctx);
        }
        self.tabs.set_label(self.title_of(&place));
        self.wear_tab_icons(ctx);
        self.resort();
        if place == Place::Computer {
            self.read_space(ctx);
        }
        self.read_folder_free(ctx);
        self.read_playable_below(ctx);

        let icon = self.address_icon(ctx);
        // A relist of the place shown (the folder watch fires them unasked) leaves the field
        // alone while it has the keyboard: its caret, selection and typing stay.
        let text = place.address_in(&self.shares.shares);
        let typing = self.focus == Focus::Address
            && (text == self.address_placed || self.address_edited(&self.address));
        if relisted && typing {
            self.address.combo.icon = icon.clone();
            self.sync_nav_place(&text, icon);
            self.sync_nav_row();
        } else {
            self.reset_address(&text, icon);
        }
        // A folder that did not read unfolds nothing. From one that is gone, as in a tab behind
        // whose drive was ejected, the window goes on ([`Explorer::follow_gone`]); one that is still
        // there stays shown.
        if !matches!(self.unread, Some(place::Unread::Failed)) {
            self.tree_follow_with(&place, tree, late, ctx);
        }
        // The listing is new: every earlier thumbnail request is stale.
        self.generation += 1;
        self.thumbs.cancel_all(self.generation);
        self.refresh_chrome(ctx);
        self.hide_tip();
        self.request_thumbs(ctx);
        self.land_type_reads(ctx);
        if matches!(
            (&place, &error),
            (Place::Archive(..), Some(place::Unread::Locked))
        ) {
            self.show_note(Some(zipkey::locked_note()), NoteAct::Password);
        }
        let failed = match (&place, error) {
            (Place::Archive(file, _), Some(place::Unread::Locked)) => {
                self.ask_zip_key(file.clone(), ctx)
            }
            (Place::Archive(file, _), Some(place::Unread::Why(why))) => {
                self.archive_open_failed(file, why, ctx)
            }
            _ => Reply::none(),
        };
        // The watch set again below forgets them.
        if !moved {
            self.note_renames();
        }
        if let Some(w) = self.watch.as_mut() {
            match place.path() {
                Some(_) if place == Place::RecycleBin => {
                    let add = w.watch_all_later();
                    drop(Job::spawn(None, move || add.run(&place::bin_watches())));
                }
                Some(dir) => {
                    let add = w.watch(&dir);
                    drop(Job::spawn(None, move || add.run()));
                }
                None => w.clear(),
            }
        }
        Reply {
            redraw: true,
            ..closed.and(failed)
        }
    }

    /// While the Search field narrows the view, keeps `read` as the whole listing of its place and
    /// gives back the part of it the view shows, with the folder tree and templates read beside it.
    fn keep_whole(&mut self, mut read: Read, ctx: &mut Ctx) -> Read {
        if self.narrow.applied.is_empty() {
            self.whole = None;
            return read;
        }
        read.icons.put(&mut ctx.icons);
        let editing = self.editing_path();
        let (listed, icons) = self.narrow.view(&read, editing.as_deref());
        let shown = Read {
            place: read.place.clone(),
            listed,
            icons,
            sizes: read.sizes,
            tree: std::mem::take(&mut read.tree),
            late: read.late.take(),
            templates: read.templates.take(),
        };
        self.whole = Some(read);
        shown
    }

    /// The items of the place shown, whatever the Search field narrows the view to.
    pub(crate) fn all_items(&self) -> &[Item] {
        match &self.whole {
            Some(whole) if whole.place == self.place => &whole.listed.items,
            _ => &self.items,
        }
    }

    /// Narrows the place's whole listing to the Search field's text again, in memory: nothing is
    /// read, and a read still out stays the only one. An emptied field gives the view the whole
    /// listing back.
    pub(crate) fn renarrow(&mut self, ctx: &mut Ctx) -> Reply {
        let place = self.place.clone();
        let (listed, icons, sizes) = if self.narrow.applied.is_empty() {
            let Some(whole) = self.whole.take().filter(|w| w.place == place) else {
                return Reply::none();
            };
            (whole.listed, whole.icons, whole.sizes)
        } else {
            if self.whole.as_ref().is_none_or(|w| w.place != place) {
                self.whole = Some(self.shown_read(ctx));
            }
            let editing = self.editing_path();
            let Some(whole) = self.whole.as_ref() else {
                return Reply::none();
            };
            let (listed, icons) = self.narrow.view(whole, editing.as_deref());
            (listed, icons, whole.sizes)
        };
        self.keeping_view(ctx, |ex, ctx| {
            ex.put_items(&place, listed.items, listed.groups, icons, sizes, ctx);
            ex.resort();
            ex.generation += 1;
            ex.thumbs.cancel_all(ex.generation);
            ex.request_thumbs(ctx);
            ex.land_type_reads(ctx);
            Reply::redraw()
        })
    }

    /// The whole listing the view shows, as a read of it: where a narrowing starts from.
    fn shown_read(&self, ctx: &Ctx) -> Read {
        Read {
            place: self.place.clone(),
            listed: Listed {
                items: self.items.clone(),
                groups: (self.sv.groups.iter())
                    .filter(|_| self.listed_groups)
                    .map(|g| (g.title.clone(), g.first))
                    .collect(),
                drives: Vec::new(),
                error: None,
                zip_writes: self.zip_writes,
                extract_to: self.extract_to.clone(),
                hidden: self.hidden_count,
            },
            icons: self.looks.keeping(&vec![true; self.items.len()]),
            sizes: shellview::listing_px(self.sv.mode, ctx.theme.text),
            tree: Vec::new(),
            late: None,
            templates: None,
        }
    }

    /// The path of the item whose name is being edited.
    fn editing_path(&self) -> Option<PathBuf> {
        let (i, _) = self.sv.edit.as_ref()?;
        Some(self.items.get(*i)?.path.clone())
    }

    /// Fills the view with `items` of `place` in their `groups`, their icons read as `read_icons`
    /// at `sizes`, keeping the thumbnails of unchanged images when the place stays.
    fn put_items(
        &mut self,
        place: &Place,
        items: Vec<Item>,
        groups: Vec<(String, usize)>,
        read_icons: ReadIcons,
        sizes: [i32; 4],
        ctx: &mut Ctx,
    ) {
        let is_12h = reprisefs::locale::is_12h();
        let searched = self.search.shown().is_some();
        read_icons.put(&mut ctx.icons);
        let drawn = self.drawn_sizes();
        let first = drawn.iter().position(|&d| d).unwrap_or(0);
        let probe = ctx.icons.probe_px();
        // `has_unread` decodes each small PNG at the size the view draws, which the fetch below
        // then reuses.
        ctx.icons.set_probe_px(sizes[first] * ctx.icons.scale());
        // Resolved up front: `item_icon_with` asks what the theme carries, and the icons below want the cache mutable.
        let names: Vec<String> = items
            .iter()
            .zip(&read_icons.own)
            .map(|(it, own)| match Place::of_row(&it.path) {
                Some(p) => p.icon_name().to_string(),
                None => {
                    reprisefs::icons::item_icon_with(it, own.as_deref(), &self.specials, &|n| {
                        ctx.icons.has_unread(n)
                    })
                }
            })
            .collect();
        // A re-listing of the same place keeps the thumbnails and sizes of unchanged images,
        // so a download finishing in a picture folder doesn't redecode the rest.
        let mut kept = HashMap::new();
        self.media.relisted(&items, *place == self.place);
        if *place == self.place {
            for (it, e) in self.items.iter().zip(self.sv.entries.iter_mut()) {
                let thumb = (e.thumb.take(), e.tile.take());
                if thumb.0.is_some() || self.image_dims.contains_key(&it.path) {
                    let stamp = (it.size, it.modified, it.changed);
                    kept.insert(it.path.clone(), (stamp, thumb));
                }
            }
        }
        let pictures: HashMap<PathBuf, PathBuf> = (items.iter().zip(&read_icons.pictures))
            .filter_map(|(it, p)| Some((it.path.clone(), p.clone()?)))
            .collect();
        let shown: Vec<String> = items.iter().map(|it| self.shown_name(it)).collect();
        let mut icons = (ListingIcons::default().with_sizes(sizes))
            .drawing(drawn)
            .unread();
        self.sv.hot = None;
        // Thousands of hits share a few folders.
        let mut folders: HashMap<&Path, String> = HashMap::new();
        let entries = items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let [icon, icon32, icon48, thumb_icon] = icons.get(&mut ctx.icons, &names[i]);
                let mut e = Entry {
                    id: i as u64,
                    name: shown[i].clone(),
                    icon,
                    icon32,
                    icon48,
                    thumb_icon,
                    // Thumbnails arrive later from the `thumbs` worker, or are carried over below.
                    thumb: None,
                    tile: None,
                    is_dir: it.is_dir,
                    link: it.is_link || it.shortcut.is_some(),
                    broken: it.broken_link,
                    cut: self.looked_through.contains(&it.path),
                    hidden: it.hidden,
                    size: it.size,
                    sized: it.is_folder() && place::sized(it),
                    kind: it.kind.clone(),
                    modified: it
                        .modified
                        .map(|s| reprisefs::listing::date_text(s, is_12h))
                        .unwrap_or_default(),
                    mtime: it.modified,
                    detail: Vec::new(),
                    folder: match &it.trashed {
                        Some(t) => t.original.parent(),
                        None => it.path.parent().filter(|_| searched),
                    }
                    .map(|d| {
                        let shown = folders.entry(d).or_insert_with(|| place::shown(d));
                        shown.clone()
                    })
                    .unwrap_or_default(),
                    deleted: it
                        .trashed
                        .as_ref()
                        .and_then(|t| t.deleted)
                        .map(|s| reprisefs::listing::date_text(s, is_12h))
                        .unwrap_or_default(),
                    track: String::new(),
                    title: String::new(),
                    artist: String::new(),
                    album: String::new(),
                    length: String::new(),
                    taken: String::new(),
                    dimensions: String::new(),
                    space: None,
                };
                mediaprobe::song_cells(&mut e, self.media.of(it));
                mediaprobe::picture_cells(&mut e, self.media.of(it), is_12h);
                e.detail = shellview::tile_detail(&e);
                e
            })
            .collect();
        self.sv.set_entries(entries);
        self.list_icons.listed(icons, ctx.icons.scale());
        ctx.icons.set_probe_px(probe);
        let mut dims = HashMap::new();
        for (it, e) in items.iter().zip(self.sv.entries.iter_mut()) {
            let Some((stamp, (thumb, tile))) = kept.remove(&it.path) else {
                continue;
            };
            if it.is_dir {
                let picture = pictures.get(&it.path);
                if picture.is_some() && picture == self.pictures.get(&it.path) {
                    e.thumb = thumb;
                }
                continue;
            }
            let Some(&d) = self.image_dims.get(&it.path) else {
                continue;
            };
            if stamp == (it.size, it.modified, it.changed) {
                (e.thumb, e.tile) = (thumb, tile);
                e.detail = shellview::image_detail(d, &it.kind);
                dims.insert(it.path.clone(), d);
            }
        }
        self.image_dims = dims;
        self.picture_folders = HashMap::new();
        for (folder, picture) in &pictures {
            let folders = self.picture_folders.entry(picture.clone()).or_default();
            folders.push(folder.clone());
        }
        self.pictures = pictures;
        self.dims_asked.clear();
        if !self.titles.is_empty() {
            let listed: HashSet<&PathBuf> = items.iter().map(|it| &it.path).collect();
            self.titles.retain(|path, _| listed.contains(path));
        }
        self.no_size.clear();
        self.selected_thumb = None;
        self.listed_groups = !groups.is_empty();
        self.sv.groups = groups
            .into_iter()
            .map(|(title, first)| Group { title, first })
            .collect();
        self.sv.selection.clear();
        self.sv.edit = None;
        self.sv.marquee = None;
        self.sv.top = 0;
        self.sv.left = 0;
        let note = |text| shellview::Note {
            text,
            ..Default::default()
        };
        let unread = match &self.unread {
            Some(place::Unread::Failed) => Some(tr!("folder-unreadable")),
            Some(place::Unread::Denied) => Some(tr!("folder-denied")),
            Some(place::Unread::Silent(why)) => Some(tr!("folder-silent", why = why.as_str())),
            Some(why) => why.missing_text(),
            None => None,
        };
        let (shown, act) = match (items.is_empty(), self.narrow.applied.is_empty()) {
            (false, _) => (None, NoteAct::None),
            (true, false) => (
                Some(shellview::Note {
                    labels: search::again_labels(),
                    ..note(match search::Search::searches(place) {
                        true => tr!("search-no-match-here"),
                        false => shellview::no_match(),
                    })
                }),
                NoteAct::SearchAgain,
            ),
            (true, true) if searched => (Some(note(tr!("search-no-results"))), NoteAct::None),
            (true, true) => {
                let text = unread.unwrap_or_else(|| match self.hidden_count {
                    0 => tr!("folder-empty"),
                    n => tr!("folder-only-hidden", count = n),
                });
                (Some(note(text)), NoteAct::None)
            }
        };
        self.show_note(shown, act);
        self.marquee_from = self.marquee_from.take().filter(|_| *place == self.place);
        if self.marquee_from.is_some() || self.drag.is_some() {
            let now: HashMap<&Path, usize> = (items.iter().enumerate())
                .map(|(i, it)| (it.path.as_path(), i))
                .collect();
            let now: Vec<Option<usize>> = (self.items.iter())
                .map(|it| now.get(it.path.as_path()).copied())
                .collect();
            self.renumber_held(&now);
        }
        self.items = items;
        self.looks = read_icons;
    }

    /// Row `i` is row `now[i]` from here on, or gone: what a held button keeps by row follows.
    fn renumber_held(&mut self, now: &[Option<usize>]) {
        let to = |i: usize| now.get(i).copied().flatten();
        if let Some(m) = &mut self.marquee_from {
            m.renumber(to);
        }
        if let Some(d) = &mut self.drag {
            d.items = d.items.iter().filter_map(|&i| to(i)).collect();
        }
    }

    /// Search results open in Details, whose In Folder column tells same-named hits apart, and
    /// keep a view picked over them; the folder's listing brings back the folder's own view.
    fn search_view(&mut self) {
        let searched = self.search.shown().is_some();
        if searched && self.folder_mode.is_none() {
            self.folder_mode = Some(self.sv.mode);
            self.sv.set_mode(shellview::Mode::Details);
        } else if !searched && let Some(mode) = self.folder_mode.take() {
            self.sv.set_mode(mode);
        }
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
            self.sv.columns = shellview::computer_columns();
            self.sv.sort = Some((0, true));
        } else if searched {
            let mut cols = settings::columns_for(&self.settings.folder_fields());
            cols.insert(1, shellview::in_folder_column());
            self.sv.columns = cols;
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
            return (self.sv.columns.iter())
                .map(|c| row(c.title.clone(), true, None))
                .collect();
        }
        let order = self.settings.folder_order();
        (settings::columns_for(&order).into_iter().zip(order))
            .map(|(c, f)| {
                row(
                    c.title,
                    !self.settings.is_hidden(f),
                    (f != Field::Name).then_some(f),
                )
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
        let now: Vec<(Field, i32)> = (self.sv.fields.iter().copied())
            .zip(self.sv.columns.iter().map(|c| c.width))
            .collect();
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
        let default = shellview::details_columns()[0].width;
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
        let (p, px, u) = (
            ctx.theme.paint(),
            ctx.theme.fonts.size_px,
            ctx.theme.controls().text,
        );
        if !shellview::fit_column(&mut self.sv, col, &ctx.text, &p, px, u) {
            return false;
        }
        if self.folder_columns() {
            (self.settings).keep_widths(&self.sv.fields, &self.sv.columns);
            self.settings_dirty = true;
        }
        true
    }

    /// Rescan the drives when `/proc/mounts` changed: the tree, address drop and Recycle Bin
    /// Properties' tabs follow the mounts. Returns whether it rescanned. The scan stats every
    /// mount on a listing thread; one that does not answer (a dead mount) lands through
    /// [`Explorer::take_drives`].
    fn sync_drives(&mut self, ctx: &mut Ctx) -> bool {
        let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
        if mounts == self.mounts_seen {
            self.scanning = None;
            return false;
        }
        if self.scanning.as_ref().is_some_and(|(m, _)| *m == mounts) {
            return false;
        }
        self.bin_drives_changed(ctx);
        match self.read_job(ctx, reprisefs::places::drives) {
            Ok(drives) => {
                self.drives_read(mounts, drives, ctx);
                true
            }
            Err(job) => {
                self.scanning = Some((mounts, job));
                false
            }
        }
    }

    fn drives_read(
        &mut self,
        mounts: String,
        drives: Vec<reprisefs::places::Drive>,
        ctx: &mut Ctx,
    ) {
        self.scanning = None;
        let before = std::mem::take(&mut self.drive_mounts);
        self.drives = drives;
        self.drive_mounts = place::drive_mounts(&self.drives, &self.shares.shares);
        self.mounts_seen = mounts;
        self.mark_volumes();
        if self.drive_mounts != before {
            _ = self.rewalk(&before);
            self.refill_tree_node(&Place::Computer, ctx);
        }
        self.build_address(ctx, true);
        self.wear_tab_icons(ctx);
        self.pane_key = None;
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
            if self
                .tree
                .selected
                .as_ref()
                .is_some_and(|s| s.starts_with(&path))
            {
                self.tree.selected = Some(path);
            }
        }
        self.refollow = true;
        true
    }

    /// Takes a drive scan ([`Explorer::sync_drives`]) that answered late; Computer re-lists on it.
    pub(crate) fn take_drives(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let drives = self.scanning.as_ref()?.1.take()?;
        let (mounts, _) = self.scanning.take()?;
        self.drives_read(mounts, drives, ctx);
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

    /// The name `it` shows under: its [`Item::label`], a file's known extension hidden when
    /// `[folders] hide_extensions` asks ([`reprisefs::names::label_for`]).
    pub(crate) fn shown_name(&self, it: &Item) -> String {
        if it.is_dir || it.shortcut.is_some() {
            return it.label().to_string();
        }
        let shown = reprisefs::names::Extensions::hidden(self.folders.hide_extensions);
        reprisefs::names::label_for(it.label(), &self.globs, shown)
    }

    /// The one selected item, when it opens as a folder.
    pub(crate) fn selected_folder(&self) -> Option<&Item> {
        let i = self.sv.selection.single()?;
        self.items.get(i).filter(|it| it.is_dir)
    }

    /// Where the one selected folder is, a server or share in Network by its address; None for an
    /// unmounted drive or phone, which has no folder yet.
    pub(crate) fn selected_target(&self) -> Option<reprisefs::pins::Target> {
        use reprisefs::pins::Target;
        let it = self.selected_folder()?;
        let target = Target::of(it.path.clone());
        (place::on_disk(it) || matches!(target, Target::Uri(_))).then_some(target)
    }

    /// Opens folder item `it` here or in a new tab. A symlink opens its target, resolved on a
    /// listing thread since the link's mount may be dead; a late answer lands on a wake
    /// ([`Explorer::take_followed`]), dropped if the window has moved on by then.
    pub(crate) fn open_folder(&mut self, it: &Item, to: Follow, ctx: &mut Ctx) -> Reply {
        if let Some((file, inner)) = self.place.archive_entry(&it.path) {
            return self.followed(Place::Archive(file.to_path_buf(), inner), to, ctx);
        }
        if !it.is_link {
            return self.followed(Place::from_path(&it.path), to, ctx);
        }
        let path = it.path.clone();
        match self.read_job(ctx, move || std::fs::canonicalize(&path).unwrap_or(path)) {
            Ok(target) => self.followed(Place::from_path(&target), to, ctx),
            Err(job) => {
                self.following = Some((self.place.clone(), to, job));
                Reply::none()
            }
        }
    }

    pub(crate) fn take_followed(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let target = self.following.as_ref()?.2.take()?;
        let (from, to, _) = self.following.take()?;
        (from == self.place).then(|| self.followed(Place::from_path(&target), to, ctx))
    }

    pub(crate) fn followed(&mut self, place: Place, to: Follow, ctx: &mut Ctx) -> Reply {
        match (to, place.path()) {
            (Follow::OwnWindow, Some(dir)) => spawn_in(
                &[std::ffi::OsStr::new("reprise-explorer"), dir.as_os_str()],
                "reprise-explorer",
            ),
            (Follow::NewWindow, _) => self.window_on(&place),
            (Follow::NewTab, _) => self.open_in_new_tab(place, ctx),
            (Follow::Here | Follow::OwnWindow, _) => self.go(place, ctx),
        }
    }

    /// In the Recycle Bin an item opens its Properties (its menu's default
    /// row): a deleted file is not opened until restored.
    pub fn open_selected(&mut self, ctx: &mut Ctx) -> Reply {
        let how = Confirm::on_open(repriseconf::current().confirm_scripts);
        self.open_selection(repriseconf::current().script_open, how, ctx)
    }

    pub(crate) fn open_selection(
        &mut self,
        open: ScriptOpen,
        how: Confirm,
        ctx: &mut Ctx,
    ) -> Reply {
        if self.sv.selection.len() > 1 && self.place != Place::RecycleBin {
            return self.open_picked(self.apart(), false, ctx);
        }
        self.open_lone(open, how, ctx)
    }

    /// [`Explorer::open_selected`] from a Run row: a script runs as `open` says, unasked, and only
    /// one picked alone.
    pub fn open_selected_as(&mut self, open: ScriptOpen, ctx: &mut Ctx) -> Reply {
        self.open_lone(open, Confirm::Skip, ctx)
    }

    fn open_lone(&mut self, open: ScriptOpen, how: Confirm, ctx: &mut Ctx) -> Reply {
        if self.place == Place::RecycleBin && !self.sv.selection.is_empty() {
            return self.properties(ctx);
        }
        let Some(it) = (self.sv.selection.single()).and_then(|i| self.items.get(i).cloned()) else {
            return Reply::none();
        };
        match self.open_unmounted(ctx) {
            Some(reply) => reply,
            None => self.open_item(it, open, how, Follow::Here, ctx),
        }
    }

    /// Where several folders open beside this one: in windows with `[folders] new_window`.
    pub(crate) fn apart(&self) -> Follow {
        match self.folders.new_window {
            true => Follow::OwnWindow,
            false => Follow::NewTab,
        }
    }

    /// Opens the picked row in this tab when it has no folder yet: a server or share in Network
    /// connects first, an unmounted drive or phone mounts. None for any other row.
    pub(crate) fn open_unmounted(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        if let Some(uri) = self.selected_network() {
            return Some(self.open_network(&uri, ctx));
        }
        if let Some(v) = self.selected_unmounted() {
            return Some(self.mount_and_open(v, ctx));
        }
        let device = self.selected_unmounted_device()?;
        Some(self.mount_device_and_open(device, ctx))
    }

    /// Opens `it` as a double click does: a disk image asks to mount, a folder shows, a
    /// launcher runs and a file opens with its program; an archive that opens as a folder shows `to`
    /// this tab or one of its own.
    fn open_item(
        &mut self,
        it: Item,
        open: ScriptOpen,
        how: Confirm,
        to: Follow,
        ctx: &mut Ctx,
    ) -> Reply {
        if self.place.archive_entry(&it.path).is_none() && volumes::is_disk_image(&it) {
            return self.ask_mount_image(it.path, ctx);
        }
        if it.is_dir {
            let to = match self.folders.new_window {
                true => Follow::OwnWindow,
                false => Follow::Here,
            };
            return self.open_folder(&it, to, ctx);
        }
        if let Some(shortcut) = it.shortcut.as_deref() {
            let (shortcut, terminal) = (shortcut.clone(), repriseconf::current().terminal.clone());
            let by_type = self.opening(true, open, to);
            let open = move || match shortcut.opens(&terminal) {
                Some(doc) => Opened::Target(doc.file.clone(), Box::new(by_type(doc, how))),
                None => Opened::Open(shortcut.opening(&terminal)),
            };
            return self.open_off_loop(it.path, open, ctx);
        }
        if let Some((file, path)) = self.place.archive_entry(&it.path) {
            let entry = reprisefs::archive::Entry {
                path,
                kind: reprisefs::archive::Kind::File,
                size: it.size,
                modified: it.modified,
                mode: 0o644,
                crc: None,
            };
            let (file, by_type) = (file.to_path_buf(), self.opening(false, open, to));
            let key = self.archives.key(&file);
            let (globs, apps) = (self.globs.clone(), self.app_index.clone());
            let copy = move || {
                let store = reprisefs::archive::Store::of(&file);
                let dir = match reprisefs::archive::scratch(&store) {
                    Ok(dir) => dir,
                    Err(e) => return Opened::NotCopied(e.to_string()),
                };
                let copied = reprisefs::archive::copy_out((&file, key.as_ref()), &entry, &dir);
                drop(key);
                let copy = match copied {
                    Ok(copy) => copy,
                    Err(why) => {
                        let _ = std::fs::remove_dir(&dir);
                        return Opened::NotCopied(why);
                    }
                };
                if let Err(e) = reprisefs::archivecopy::set_origin(&copy, &file, &entry.path) {
                    log::debug!(
                        "{} keeps no note of {}: {e}",
                        copy.display(),
                        file.display()
                    );
                }
                let name = entry.path.file_name().unwrap_or_default().to_string_lossy();
                let mime = globs.mime_of_name(&name);
                let runs = reprisefs::archive::runs_as_a_program(&copy, mime.as_deref(), &apps);
                if runs && !reprisefs::program::shows_as_text(&copy) {
                    reprisefs::archive::discard(&dir);
                    return Opened::Runs;
                }
                reprisefs::archive::seal(&dir);
                if runs {
                    let asked = reprisefs::program::Asked::Zipped;
                    let question = reprisefs::program::Question::new(&copy, asked);
                    return Opened::Copied(copy, Box::new(Opened::Ask(open, question)));
                }
                Opened::Copied(copy.clone(), Box::new(by_type(copy.into(), how)))
            };
            return self.open_off_loop(it.path.clone(), copy, ctx);
        }
        self.open_file(&it.path, it.exec, open, how, to, ctx)
    }

    /// Starts the configured terminal in `dir`, in its program's app scope, once its token is in
    /// ([`Explorer::launch`]).
    pub(crate) fn open_terminal(&mut self, dir: &Path) -> Reply {
        self.app_index.ready();
        let terminal = repriseconf::current().terminal.clone();
        let app = reprisefs::apps::terminal_app(&terminal, &self.app_index);
        let argv = reprisefs::apps::terminal_argv(&terminal);
        let entry = (app.as_ref())
            .and_then(|a| reprisefs::apps::entry_for_app_id(&self.app_index, a, |_| true));
        let name = entry.map(|e| e.name.clone()).unwrap_or_else(|| {
            let program = argv.first().map(Path::new).and_then(Path::file_name);
            program.unwrap_or_default().to_string_lossy().into_owned()
        });
        self.launches
            .push_back(Launch::Terminal(argv, dir.to_path_buf(), app, name));
        Reply {
            handoffs: 1,
            ..Reply::none()
        }
    }

    /// Starts the oldest launch waiting with `handoff`, the token its reply asked for, or by
    /// Reprise ([`repriseapp::start_handed`]). The spawn runs on a listing thread: it waits for the
    /// child's chdir, which never returns on a dead mount, and a run's for its app scope on the
    /// session bus.
    pub(crate) fn launch(&mut self, handoff: Handoff, ctx: &mut Ctx) -> Reply {
        match self.launches.pop_front() {
            None => Reply::none(),
            Some(Launch::Print) => {
                self.printing.handoff(handoff);
                Reply::none()
            }
            Some(Launch::Terminal(argv, dir, app, name)) => {
                let at = dir.clone();
                let run = move || match repriseapp::start_handed(
                    &argv,
                    Some(&dir),
                    app.as_ref(),
                    &handoff,
                ) {
                    Ok(()) => Opened::Ran(Ok(())),
                    Err(e) => Opened::NotStarted(name, e),
                };
                self.open_off_loop(at, run, ctx)
            }
            Some(Launch::Run(path, argv, scope, how)) => {
                let at = path.clone();
                let run = move || {
                    let ran = how.holds(&path).and_then(|()| {
                        repriseapp::start_handed(&argv, path.parent(), scope.as_ref(), &handoff)
                    });
                    Opened::Ran(ran)
                };
                self.open_off_loop(at, run, ctx)
            }
            Some(Launch::App {
                argv,
                dir,
                scope,
                name,
                bus,
                answered,
            }) => {
                let at = match &answered {
                    Some((file, _)) => file.clone(),
                    None => argv.first().map(PathBuf::from).unwrap_or_default(),
                };
                let run = move || {
                    if let Some((file, how)) = &answered
                        && let Err(e) = how.holds(file)
                    {
                        return Opened::Ran(Err(e));
                    }
                    let start = reprisebus::tray::Start {
                        argv: argv.clone(),
                        dir: dir.clone(),
                        app: scope.as_ref().map(|a| a.as_str().to_string()),
                        entry: bus.is_some(),
                        by_key: handoff.by_key,
                    };
                    let started = repriseapp::start_by_reprise(&start).unwrap_or_else(|| {
                        let bus = bus.and_then(|b| reprisefs::apps::bus_start(&b.0, &argv, &b.1));
                        if let Some(bus) = bus {
                            use reprisebus::application::{Outcome, activate_blocking};
                            if activate_blocking(&bus.name, &bus.uris, &handoff) == Outcome::Handed
                            {
                                return Ok(());
                            }
                            log::info!("explorer: {} took no start", bus.name);
                        }
                        repriseapp::spawn_handed(&argv, dir.as_deref(), scope.as_ref(), &handoff)
                    });
                    match started {
                        Ok(()) => Opened::Ran(Ok(())),
                        // Its folder may be on the mount that stopped answering.
                        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                            Opened::NotStarted(name, e)
                        }
                        Err(_) if dir.as_ref().is_some_and(|d| !d.is_dir()) => {
                            Opened::Open(Err(reprisefs::apps::ExecRefused {
                                name,
                                why: Box::new(reprisefs::apps::Refusal::Folder(
                                    dir.unwrap_or_default(),
                                )),
                            }))
                        }
                        Err(e) => Opened::NotStarted(name, e),
                    }
                };
                self.open_off_loop(at, run, ctx)
            }
        }
    }

    /// Starts each of `argvs` in `app`'s scope and in `dir`, the folder its entry, named `name`,
    /// starts in. With a folder, or for an entry whose running instance may take the start over
    /// D-Bus ([`reprisefs::apps::bus_entry`]), Explorer starts them itself once their tokens are in
    /// ([`Explorer::launch`]), so a start that fails raises a box. So does Explorer running for one
    /// job, which asks before it quits: a start a quitting program makes has no token, and the
    /// player already running would stay behind.
    pub(crate) fn start_app(
        &mut self,
        argvs: Vec<Vec<std::ffi::OsString>>,
        app: Option<reprisefs::apps::AppId>,
        dir: Option<PathBuf>,
        name: &str,
    ) -> Reply {
        self.start_answered(argvs, app, dir, name, None)
    }

    /// [`Explorer::start_app`], with `answered`, a file and the answer to its question, only while
    /// that holds, checked once the token is in.
    fn start_answered(
        &mut self,
        argvs: Vec<Vec<std::ffi::OsString>>,
        app: Option<reprisefs::apps::AppId>,
        dir: Option<PathBuf>,
        name: &str,
        answered: Option<(PathBuf, Confirm)>,
    ) -> Reply {
        self.app_index.land();
        let terminal = repriseconf::current().terminal.clone();
        let bus = (app.as_ref())
            .and_then(|app| reprisefs::apps::bus_entry(&self.app_index, app))
            .map(|e| std::sync::Arc::new((e.clone(), terminal)));
        if dir.is_none() && bus.is_none() && answered.is_none() && !self.alone {
            return Reply {
                spawn: argvs,
                spawn_app: app,
                ..Reply::none()
            };
        }
        let handoffs = argvs.len();
        for argv in argvs {
            self.launches.push_back(Launch::App {
                argv,
                dir: dir.clone(),
                scope: app.clone(),
                name: name.to_string(),
                bus: bus.clone(),
                answered: answered.clone(),
            });
        }
        Reply {
            handoffs,
            ..Reply::none()
        }
    }

    /// The launcher box `ask`'s Allow Launching on the `.desktop` file at `path`: marked while it
    /// holds the bytes the box showed and the plan the box showed launched (a document shortcut's
    /// file opened as [`Explorer::open_item`] opens it), or asked about again
    /// on a fresh box when the file holds others ([`reprisefs::apps::allow_shown`]). Off the loop,
    /// like an open.
    pub(crate) fn allow_shown(
        &mut self,
        path: &Path,
        ask: reprisefs::program::LauncherAsk,
        ctx: &mut Ctx,
    ) -> Reply {
        use reprisefs::apps::Allowed;
        let Some(plan) = ask.plan else {
            return Reply::none();
        };
        let terminal = repriseconf::current().terminal.clone();
        let how = Confirm::on_open(repriseconf::current().confirm_scripts);
        let by_type = self.opening(true, repriseconf::current().script_open, Follow::Here);
        let at = path.to_path_buf();
        let path = at.clone();
        let allow = move || match reprisefs::apps::allow_shown(&path, &ask.digest) {
            Ok(Allowed::Launches(_)) => match plan.opens().cloned() {
                Some(doc) => Opened::Target(doc.file.clone(), Box::new(by_type(doc, how))),
                None => Opened::Open(Ok(plan.opening())),
            },
            Ok(Allowed::Changed(found)) => Opened::Launcher(Box::new(
                reprisefs::program::LauncherAsk::new(&path, &found, &terminal),
            )),
            Err(e) => Opened::NotAllowed(reprisefs::apps::allow_failed_why(&e)),
        };
        self.open_off_loop(at, allow, ctx)
    }

    /// Runs the program file at `path`, or opens another file in its type's program, unless `how`
    /// asks first ([`Explorer::ask_run`]). Reads the file off the loop ([`Explorer::take_opened`]).
    pub(crate) fn open_file(
        &mut self,
        path: &Path,
        exec: bool,
        open: ScriptOpen,
        how: Confirm,
        to: Follow,
        ctx: &mut Ctx,
    ) -> Reply {
        let (path, open) = (path.to_path_buf(), self.opening(exec, open, to));
        let at = path.clone();
        self.open_off_loop(at, move || open(path.into(), how), ctx)
    }

    /// Allow and Run on the program at `path`, while it is the file `shown`: its execute bit set,
    /// then run, a script as `open` says, on a listing thread
    /// ([`reprisefs::program::allow_running`]).
    pub(crate) fn allow_and_run(
        &mut self,
        path: PathBuf,
        open: ScriptOpen,
        shown: reprisefs::program::Shown,
        ctx: &mut Ctx,
    ) -> Reply {
        let (at, run) = (path.clone(), self.opening(true, open, Follow::Here));
        let allow = move || match reprisefs::program::allow_running(&path, shown) {
            Ok(allowed) => run(path.into(), Confirm::Answered(allowed)),
            Err(e) => Opened::Ran(Err(e)),
        };
        self.open_off_loop(at, allow, ctx)
    }

    /// Opens `docs` in the AppImage `image` ([`reprisefs::appimage::open_in`]), read on a listing
    /// thread.
    pub(crate) fn open_in_image(
        &mut self,
        image: PathBuf,
        docs: Vec<PathBuf>,
        how: Confirm,
        ctx: &mut Ctx,
    ) -> Reply {
        let at = image.clone();
        let record = self.records_in(&image);
        let read = move || {
            let how = reprisefs::appimage::open_in(&image, &docs, how);
            record(&docs, &how);
            Opened::in_image(&image, docs, how)
        };
        self.open_off_loop(at, read, ctx)
    }

    /// Puts a lone document into the recent files once `image` opens it, its question answered; a
    /// list of songs is left out.
    fn records_in(
        &mut self,
        image: &Path,
    ) -> impl FnOnce(&[PathBuf], &std::io::Result<reprisefs::appimage::OpenIn>) + Send + 'static
    {
        let app = (self.app_index.iter())
            .find(|a| reprisefs::appimage::of_entry(a).as_deref() == Some(image))
            .cloned();
        let globs = self.globs.clone();
        move |docs, how| {
            let runs = matches!(how, Ok(reprisefs::appimage::OpenIn::Run(..)));
            let ([doc], true, true) = (docs, runs, repriseconf::current().recent_files) else {
                return;
            };
            let mime = reprisefs::apps::mime_of_in(&globs, doc);
            if let Err(e) = reprisefs::recent::record(&[(doc, app.as_ref(), mime.as_deref())]) {
                log::warn!("recent files: could not record {}: {e}", doc.display());
            }
        }
    }

    /// [`Explorer::open_in_image`] after Allow and Run on `image` as it was `shown`.
    pub(crate) fn allow_and_open_in(
        &mut self,
        image: PathBuf,
        docs: Vec<PathBuf>,
        shown: reprisefs::program::Shown,
        ctx: &mut Ctx,
    ) -> Reply {
        let at = image.clone();
        let record = self.records_in(&image);
        let read = move || {
            let how = reprisefs::appimage::allow_and_open_in(&image, &docs, shown);
            record(&docs, &how);
            Opened::in_image(&image, docs, how)
        };
        self.open_off_loop(at, read, ctx)
    }

    /// What opening a file comes to, for a listing thread: [`Explorer::open_file`]'s reading of it,
    /// and with `exec` a launcher the person allowed launches and a folder a document shortcut
    /// names opens in Explorer. An archive opens `to` a tab.
    fn opening(
        &mut self,
        exec: bool,
        open: ScriptOpen,
        to: Follow,
    ) -> impl FnOnce(reprisefs::apps::Document, Confirm) -> Opened + Send + 'static {
        let by_type = self.by_type(exec, open, to);
        let terminal = repriseconf::current().terminal.clone();
        move |doc: reprisefs::apps::Document, how: Confirm| {
            use reprisefs::apps::{Reached, reached};
            if !exec {
                return by_type(doc, how);
            }
            match reached(doc.clone(), &terminal) {
                Reached::Shortcut(open) => Opened::Open(open),
                Reached::File(to) if to.file != doc.file => {
                    Opened::Target(to.file.clone(), Box::new(by_type(to, how)))
                }
                Reached::File(to) => by_type(to, how),
            }
        }
    }

    fn by_type(
        &mut self,
        exec: bool,
        open: ScriptOpen,
        to: Follow,
    ) -> impl FnOnce(reprisefs::apps::Document, Confirm) -> Opened + Send + 'static {
        self.app_index.ready();
        let (globs, apps) = (self.globs.clone(), self.app_index.clone());
        let (terminal, end) = (
            repriseconf::current().terminal.clone(),
            repriseconf::current().script_terminal,
        );
        use reprisefs::program::{Asked, Question};
        move |doc: reprisefs::apps::Document, how: Confirm| {
            let path = doc.file.clone();
            if exec && path.is_dir() {
                return Opened::Open(Ok(reprisefs::props::Opening {
                    argv: reprisefs::apps::open_folder_argv(&path),
                    app: None,
                    dir: None,
                }));
            }
            if let Err(e) = how.holds(&path) {
                return Opened::Ran(Err(e));
            }
            let program = exec
                .then(|| std::fs::metadata(&path).ok())
                .flatten()
                .and_then(|m| reprisefs::program::program(&path, &m));
            let Some(program) = program else {
                match reprisefs::apps::launchable(&path) {
                    reprisefs::apps::Launchable::Asks(found) => {
                        let ask = reprisefs::program::LauncherAsk::new(&path, &found, &terminal);
                        return Opened::Launcher(Box::new(ask));
                    }
                    reprisefs::apps::Launchable::Refused => return Opened::Refused,
                    reprisefs::apps::Launchable::No => {}
                }
                let mime = reprisefs::apps::mime_of_file(&globs, &path);
                let app = reprisefs::props::opener(&path, mime.as_deref(), &apps);
                if let Some(asked) = Asked::opening(&path, mime.as_deref(), app, how) {
                    return Opened::Ask(open, Question::new(&path, asked));
                }
                if mime
                    .as_deref()
                    .is_some_and(|m| reprisefs::archive::opens_as_folder(m, &apps))
                {
                    return Opened::Browse(to);
                }
                if let Some(image) = app.and_then(reprisefs::appimage::of_entry) {
                    let how = match how {
                        Confirm::Answered(_) => Confirm::Ask,
                        how => how,
                    };
                    return Opened::InImage(image, how);
                }
                let open = app
                    .map(|a| reprisefs::props::open_document(&doc, mime.as_deref(), a, &terminal));
                let Some(open) = open else {
                    return Opened::Choose;
                };
                if let Ok(open) = &open
                    && repriseconf::current().recent_files
                {
                    let app = (open.app.as_ref()).and_then(|id| apps.iter().find(|a| a.id == *id));
                    if let Err(e) = reprisefs::recent::record(&[(&path, app, mime.as_deref())]) {
                        log::warn!("recent files: could not record {}: {e}", path.display());
                    }
                }
                return match (open, how) {
                    (Ok(open), Confirm::Answered(_)) => Opened::OpenAnswered(open, how),
                    (open, _) => Opened::Open(open),
                };
            };
            if reprisefs::program::asks_first(&path, how) {
                return Opened::Ask(open, Question::new(&path, Asked::of(program)));
            }
            let scope =
                (path.file_name()).and_then(|n| reprisefs::apps::AppId::new(&n.to_string_lossy()));
            match reprisefs::program::run_argv(&path, open, &terminal, end) {
                Ok(argv) => Opened::Run(argv, scope, how),
                Err(e) => Opened::Ran(Err(e)),
            }
        }
    }

    /// Runs `read` for the opening of `at` on a listing thread, answered now or, late, by
    /// [`Explorer::take_opened`].
    fn open_off_loop(
        &mut self,
        at: PathBuf,
        read: impl FnOnce() -> Opened + Send + 'static,
        ctx: &mut Ctx,
    ) -> Reply {
        match self.read_job(ctx, read) {
            Ok(opened) => self.opened(&at, opened, ctx),
            Err(job) => {
                self.opening.push((at, job));
                Reply::none()
            }
        }
    }

    /// Takes the openings ([`Explorer::open_file`]) that answered late, their spawns joined as
    /// [`Reply::and`] joins them.
    pub(crate) fn take_opened(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let mut done = Vec::new();
        self.opening.retain(|(path, job)| match job.take() {
            Some(opened) => {
                done.push((path.clone(), opened));
                false
            }
            None => true,
        });
        if done.is_empty() {
            return None;
        }
        let mut reply = Reply::redraw();
        for (path, opened) in done {
            let r = self.opened(&path, opened, ctx);
            reply.redraw_all |= r.redraw_all;
            reply = reply.and(Reply {
                spawn: r.spawn,
                spawn_app: r.spawn_app,
                spawn_dir: r.spawn_dir,
                handoffs: r.handoffs,
                ..Reply::none()
            });
        }
        Some(reply)
    }

    /// The Image Viewer, which walks the opened picture's folder in this window's sort.
    const SORTED_VIEWER: &str = "reprise-imageviewer";

    /// The most bytes of found pictures' paths handed over each side of the one opened: a command
    /// line holds 2 MB.
    const FOUND_BYTES: usize = 256 << 10;

    /// `open`, which opens the file at `path`, with what the Image Viewer steps through when it
    /// starts that program from its own entry: the pictures a search shown here found, else the
    /// folder in this window's sort ([`Field::sort_arg`]) when the window shows that (a grouped
    /// view keeps its own order).
    fn hand_order(&self, path: &Path, open: &mut reprisefs::props::Opening) {
        let entry = (open.app.as_ref()).is_some_and(|a| a.stem() == Self::SORTED_VIEWER);
        let program = (open.argv.first().map(Path::new))
            .and_then(Path::file_name)
            .is_some_and(|n| n == Self::SORTED_VIEWER);
        if !entry || !program {
            return;
        }
        let found = self.found_around(path);
        if !found.is_empty() {
            open.argv.push("--found".into());
            open.argv.extend(found);
        } else if let Some(sort) = self.sort_arg() {
            open.argv.push(sort.into());
        }
    }

    /// The pictures of the search shown, in the list's order, as many round the one at `path` as
    /// [`Explorer::FOUND_BYTES`] holds; empty without a search or that picture.
    fn found_around(&self, path: &Path) -> Vec<std::ffi::OsString> {
        if self.search.shown().is_none() {
            return Vec::new();
        }
        let pictures: Vec<&Path> = (self.items.iter())
            .filter(|it| !it.is_dir && repriseapp::decode::is_viewable(&it.path))
            .map(|it| it.path.as_path())
            .collect();
        let Some(at) = pictures.iter().position(|p| *p == path) else {
            return Vec::new();
        };
        let fits = || {
            let mut room = Self::FOUND_BYTES;
            move |p: &&&Path| {
                let left = room.checked_sub(p.as_os_str().len() + 1);
                room = left.unwrap_or(0);
                left.is_some()
            }
        };
        let before = pictures[..at].iter().rev().take_while(fits()).count();
        let after = pictures[at..].iter().take_while(fits()).count();
        (pictures[at - before..at + after].iter())
            .map(|p| p.as_os_str().to_owned())
            .collect()
    }

    /// The Image Viewer's argument for this window's sort ([`Field::sort_arg`]), when the window
    /// shows one (a listing with its own groups keeps its own order).
    pub(crate) fn sort_arg(&self) -> Option<String> {
        let (col, asc) = self.sv.sort.filter(|_| !self.listed_groups)?;
        let field = self.sv.fields.get(col).copied().unwrap_or(Field::Name);
        Some(field.sort_arg(asc))
    }

    /// Starts what opening the file at `path` came to ([`Explorer::start_answered`]).
    fn start_opening(
        &mut self,
        path: &Path,
        mut open: reprisefs::props::Opening,
        answered: Option<(PathBuf, Confirm)>,
    ) -> Reply {
        self.hand_order(path, &mut open);
        let name = (open.app.as_ref())
            .filter(|_| open.dir.is_some())
            .and_then(|id| self.app_index.iter().find(|e| e.id == *id))
            .map_or_else(
                || {
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                },
                |e| e.name.clone(),
            );
        let app = open.app.map(|a| a.app_id());
        Reply {
            redraw: true,
            ..self.start_answered(vec![open.argv], app, open.dir, &name, answered)
        }
    }

    fn opened(&mut self, path: &Path, opened: Opened, ctx: &mut Ctx) -> Reply {
        if let Some(pick) = self.picks.iter_mut().find(|p| p.paths.contains(path)) {
            match &opened {
                Opened::Open(Ok(_)) | Opened::OpenAnswered(..) | Opened::Run(..) => {
                    pick.ready.push((path.to_path_buf(), opened));
                    return Reply::none();
                }
                Opened::Copied(on, _) | Opened::Target(on, _) | Opened::InImage(on, _) => {
                    pick.paths.insert(on.clone());
                }
                _ => {}
            }
        }
        self.go_on(path, opened, ctx)
    }

    /// [`Explorer::opened`] past the wait for the other items of a [`openmany::Pick`].
    fn go_on(&mut self, path: &Path, opened: Opened, ctx: &mut Ctx) -> Reply {
        match opened {
            Opened::Open(Ok(open)) => self.start_opening(path, open, None),
            Opened::OpenAnswered(open, how) => {
                self.start_opening(path, open, Some((path.to_path_buf(), how)))
            }
            Opened::Open(Err(refused)) => self.exec_refused(&refused, ctx),
            Opened::Browse(to) => {
                self.followed(Place::Archive(path.to_path_buf(), PathBuf::new()), to, ctx)
            }
            Opened::Choose => self.choose_program_for(path, None, ctx),
            Opened::Copied(file, opened) | Opened::Target(file, opened) => {
                self.opened(&file, *opened, ctx)
            }
            Opened::Runs => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let text = tr!("archive-runs", name = &*name);
                self.message_box(&tr!("archive-copy-failed-title"), text, ctx)
            }
            Opened::NotCopied(why) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let text = tr!("archive-copy-failed", name = &*name, why = why);
                self.message_box(&tr!("archive-copy-failed-title"), text, ctx)
            }
            Opened::Run(argv, scope, how) => {
                self.launches
                    .push_back(Launch::Run(path.to_path_buf(), argv, scope, how));
                Reply {
                    handoffs: 1,
                    ..Reply::redraw()
                }
            }
            Opened::Ran(Ok(())) => Reply::redraw(),
            Opened::Ask(open, question) => self.ask_run(path, Vec::new(), open, question, ctx),
            Opened::InImage(image, how) => {
                self.open_in_image(image, vec![path.to_path_buf()], how, ctx)
            }
            Opened::AskIn(docs, question) => {
                self.ask_run(path, docs, ScriptOpen::Run, question, ctx)
            }
            Opened::Launcher(ask) => self.ask_launcher(path, *ask, ctx),
            Opened::Refused => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let text = reprisefs::program::launcher_refused_text(&name);
                self.message_box(&reprisefs::program::ask_title(), text, ctx)
            }
            Opened::NotAllowed(error) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let text = tr!("launcher-allow-failed", name = &*name, error = error);
                self.message_box(&tr!("launcher-allow-failed-title"), text, ctx)
            }
            Opened::Ran(Err(e)) => {
                log::warn!("run {}: {e}", path.display());
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let text = reprisefs::program::run_failed_text(&name, &e);
                self.message_box(&name, text, ctx)
            }
            Opened::NotStarted(name, e) => {
                log::warn!("start {name}: {e}");
                let text = reprisefs::program::run_failed_text(&name, &e);
                self.message_box(&name, text, ctx)
            }
        }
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
        let anchor = (self.sv.selection.anchor)
            .and_then(|i| self.items.get(i))
            .map(|it| it.path.clone());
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
        let mut items: Vec<Option<Item>> = std::mem::take(&mut self.items)
            .into_iter()
            .map(Some)
            .collect();
        let mut entries: Vec<Option<Entry>> = std::mem::take(&mut self.sv.entries)
            .into_iter()
            .map(Some)
            .collect();
        self.items = order
            .iter()
            .map(|&i| items[i].take().expect("each index once"))
            .collect();
        self.sv.hot = None;
        self.sv.set_entries(
            (order.iter())
                .map(|&i| entries[i].take().expect("each index once"))
                .collect(),
        );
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
            self.sv.groups = (heads.into_iter())
                .map(|(title, first)| Group { title, first })
                .collect();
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
        self.item_index = self
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| (it.path.clone(), i))
            .collect();
    }

    pub(crate) fn index_of(&self, path: &Path) -> Option<usize> {
        self.item_index.get(path).copied()
    }

    /// The entries `--select` names, the first focused and scrolled into view. One the listing
    /// doesn't show (a hidden file) stays unselected.
    pub(crate) fn select_shown(&mut self, paths: &[PathBuf], ctx: &mut Ctx) {
        let shown: Vec<PathBuf> = paths
            .iter()
            .filter(|p| self.index_of(p).is_some())
            .cloned()
            .collect();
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

    /// Select exactly `paths`, focusing the first; what a re-listing or sort
    /// keeps selected. Keyed by path, not shown name: two non-UTF-8 names can
    /// show as the same text.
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
        let before = (
            self.sv.selection.focus,
            self.sv.focus_ring,
            self.tree.focus_ring,
        );
        if held {
            self.sv.selection.enter(self.sv.entries.len());
        }
        self.sv.focus_ring = held && self.focus_cue;
        self.tree.focus_ring = self.focus == Focus::Tree && self.keyboard && self.focus_cue;
        before
            != (
                self.sv.selection.focus,
                self.sv.focus_ring,
                self.tree.focus_ring,
            )
    }

    /// An event on window `win`. After every event the preview window follows the selection, a
    /// paste whose turn came asks its clash, and a progress window held still on a box takes a
    /// tick once its job moved.
    pub(crate) fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if win == MAIN
            && matches!(
                ev,
                Event::Key(_) | Event::Pointer(PointerInput::Press { .. })
            )
        {
            self.dragged.clear();
        }
        let blink = ev == Event::Blink;
        let typed = matches!(ev, Event::Key(_));
        let passing = matches!(
            ev,
            Event::Tick | Event::Pointer(PointerInput::Motion { .. })
        );
        let mut reply = route(self, win, ev, ctx);
        if !self.sv.selection.set.is_empty() || !self.sv.selection.placed {
            self.departures.settle();
        }
        reply = reply.and(self.sync_preview(ctx));
        self.sync_tree_watch(ctx);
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
        // A file waits in the preview pane behind a read out, or that read stalled.
        // The Search field's text narrows the folder once it holds still. Ticks time them all: a
        // blink draws the caret alone and would show what they changed late.
        if win == MAIN && !blink {
            let (faded, fading) = self.nav_fade();
            let (stalled, waiting) = self.pane_stall(std::time::Instant::now());
            reply.redraw |= stalled || faded && !passing;
            if faded {
                reply.changed.extend(self.layout(ctx).tree);
            }
            reply.tick |= fading || waiting;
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
    *v = (order.iter())
        .map(|&i| taken[i].take().expect("each index once"))
        .collect();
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
    if win == MAIN
        && matches!(
            ev,
            Event::Key(_) | Event::Pointer(PointerInput::Press { .. })
        )
        && let Some(r) = &mut ex.reading
    {
        r.after.retain(|a| !matches!(a, AfterRead::LeaveAddress));
    }
    ex.focus_cue |= win == MAIN && repriseapp::focus_cues();
    // An Alt held when a child window came up is released over there; that
    // release must not come back as a menu-bar activation.
    if win != MAIN {
        ex.alt_arm.interrupt();
    }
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
    if win == browse::ERROR {
        return ex.browse_error_event(ev);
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
    if [copydlg::COPY, copydlg::REMOVE, copydlg::EXTRACT].contains(&win) {
        return ex.progress_event(win, ev, ctx);
    }
    let reply = match ev {
        Event::Key(k) => ex.key(k, ctx),
        Event::KeyUp(k) => {
            if matches!(k.sym, keysym::RETURN | keysym::KP_ENTER) {
                ex.enter_held = false;
            }
            // A release whose press never arrived is a key the compositor grabbed
            // (Alt+space opens its window menu): this Alt means nothing here.
            if k.sym != keysym::ALT_L && k.sym != keysym::ALT_R {
                ex.alt_arm.interrupt();
                let pick = keysym::is_shift(k.sym).then(|| ex.text_field_mut()?.settle_pick());
                return Reply {
                    copy_primary: pick.flatten(),
                    ..Reply::none()
                };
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
                let m = ctx.theme.clone();
                ex.bar
                    .key(Key::Activate, &lay, &ctx.text, &m, ctx.theme.fonts.size_px);
                return Reply::redraw();
            }
            Reply::none()
        }
        Event::Pointer(p) => ex.pointer(p, ctx),
        Event::PastedFiles(clip, read) => ex.pasted_read(clip, read, ctx),
        Event::PastedImage(bytes) => ex.pasted_image(bytes, ctx),
        Event::Pasted(text) | Event::PastedPrimary(text) => ex.paste_text(&text),
        Event::Wake => {
            let printed = ex.printing.wake();
            let woke = ex.wake(ctx);
            Reply {
                redraw_all: woke.redraw_all || printed,
                ..woke
            }
        }
        Event::Handoff(handoff) => ex.launch(handoff, ctx),
        Event::Blink => {
            // The carets of the Address and Search fields and of a rename box are the only
            // things in the window that blink.
            let field = matches!(ex.focus, Focus::Address | Focus::Search);
            Reply {
                redraw: ex.keyboard && (field || ex.renaming()),
                ..Reply::none()
            }
        }
        Event::Tick => {
            let now = std::time::Instant::now();
            let field = ex.address_tick(ctx);
            let tip = ex.tip_tick(now, ctx);
            let (closed, waits) = ex.drop_left_tick(now);
            let tab = ex.drop_tab_tick(now, ctx);
            let node = ex.drop_node_tick(now, ctx);
            Reply {
                redraw: field.redraw || tip.redraw || closed,
                tick: field.tick || tip.tick || waits,
                ..tip
            }
            .and(tab)
            .and(node)
        }
        Event::Focus(false) => {
            ex.keyboard = false;
            ex.enter_held = false;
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
        Event::DragEnter {
            x, y, offered, own, ..
        } => ex.drag_enter(x, y, offered, own, ctx),
        Event::DragFiles { paths } => ex.drag_files(paths, ctx),
        Event::DragMotion { x, y, .. } => ex.drag_over(x, y, ctx),
        Event::DragLeave { landed } => ex.drag_gone(landed, ctx),
        Event::DragLanded { x, y, drop } => ex.drag_landed(x, y, drop, ctx),
        Event::DragDrop {
            x,
            y,
            data,
            action,
            source,
            drop,
        } => ex.drag_drop((x, y), data, action, source, drop, ctx),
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
            Some(Alone::Put {
                op,
                target,
                sources,
            }) => self.put_paths(*op, sources, target, ctx),
            Some(Alone::AddToZip { zip, sources }) => {
                self.put_in_zip(sources, (zip, Path::new("")), ctx)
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
            Some(Alone::Undo(entry)) => self.start_reverse(*entry, false, ctx),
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
        "reprise.explorer".to_string()
    }

    fn initial_size(&self) -> (i32, i32) {
        match &self.inner {
            Some(ex) => ex.settings.window_at(ex.forms.text),
            None => Settings::load().window_at(self.units),
        }
    }

    fn children(&self) -> Vec<Child> {
        match &self.inner {
            Some(ex) => ex.children(),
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
                    Explorer::new,
                    ctx,
                ));
                opened = ex.open_alone(start.alone.as_ref(), ctx);
                ex
            }
        };
        let wheel = |ev: &Event| matches!(ev, Event::Pointer(PointerInput::Wheel { .. }));
        let says_all = win == MAIN && (matches!(ev, Event::KeyUp(_)) || wheel(&ev));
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
            // What a key let go or a wheel's turn changes, the answers above say. The scroll of
            // the turn comes on its own.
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
        if win == PROGRAM_BROWSE {
            ex.draw_program_browse(c);
            return;
        }
        if win == props_picture::PICTURE_BROWSE {
            ex.draw_picture_browse(c);
            return;
        }
        if win == browse::ERROR {
            ex.draw_browse_error(c, ctx);
            return;
        }
        if win == PROPS {
            ex.draw_props(c, ctx);
            return;
        }
        if win == bin_props::BIN_PROPS {
            ex.draw_bin_props(c, ctx);
            return;
        }
        if win == folder_opts::FOLDER_OPTS {
            ex.draw_folder_opts(c, ctx);
            return;
        }
        if win == preview::PREVIEW {
            ex.draw_preview(c, ctx);
            return;
        }
        if [copydlg::COPY, copydlg::REMOVE, copydlg::EXTRACT].contains(&win) {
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

    fn caption(&self, win: WinId) -> repriseapp::Caption {
        self.inner
            .as_ref()
            .map_or(repriseapp::Caption::Window, |ex| ex.caption(win))
    }

    /// The shell layout's nav row names the place, so its caption shows neither the icon nor
    /// the title.
    fn bare_caption(&self, win: WinId, theme: &reprisekit::theme::Theme) -> bool {
        win == MAIN && window::is_shell(theme)
    }

    fn min_size(&self, win: WinId) -> Option<(i32, i32)> {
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
        Some(Box::new(combo::Popped {
            combo: &mut ex.address.combo,
            field,
            cm,
            px,
        }))
    }

    fn drop_form(&mut self, win: WinId) -> Option<DropForm<'_>> {
        let form = match win {
            PROPS => self.inner.as_mut()?.props.as_mut()?.sheet.open_mut(),
            bin_props::BIN_PROPS => self
                .inner
                .as_mut()?
                .bin_props
                .as_mut()?
                .sheet
                .sheet
                .open_mut(),
            w if is_dialog(w) => match self.inner.as_mut()?.dialogs.up_mut()? {
                Dialog::NewShortcut(w) if w.browse.is_none() => &mut w.wizard.wizard.form,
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
                ex.tall_box_reader(act, ctx) || ex.chooser_reader(act, ctx)
            }
            _ => repriseapp::reader_forms(self, win, act, ctx),
        }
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
        Some(FileDrop {
            dlg: &mut b.dlg,
            host: &mut b.host,
        })
    }

    fn follow_scale(&mut self, win: WinId, scale: i32, ctx: &mut Ctx) {
        if win == MAIN
            && let Some(ex) = &mut self.inner
        {
            ex.follow_scale(scale, ctx);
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
            copydlg::COPY | copydlg::REMOVE | copydlg::EXTRACT => ex.access_progress(win, tree),
            PROGRAM_BROWSE => ex.access_program_browse(tree),
            props_picture::PICTURE_BROWSE => ex.access_picture_browse(tree),
            browse::ERROR => ex.access_browse_error(tree),
            preview::PREVIEW => ex.access_preview(tree, ctx),
            PROPS | bin_props::BIN_PROPS | folder_opts::FOLDER_OPTS => {
                let sheet = match win {
                    PROPS => ex.props.as_ref().map(|p| &p.sheet),
                    bin_props::BIN_PROPS => ex.bin_props.as_ref().map(|b| &b.sheet.sheet),
                    _ => ex.folder_opts.as_ref().map(|f| &f.sheet.sheet),
                };
                if let Some(sheet) = sheet {
                    let px = ctx.forms().fonts.size_px;
                    let (_, focus) = sheet.access(tree, reprisekit::access::ROOT, &ctx.text, px);
                    if let Some(f) = focus {
                        tree.set_focus(f);
                    }
                }
            }
            _ => window::access(ex, tree, ctx),
        }
    }
}

/// What the command line asks for, read without touching the file system: the place, the
/// folder still to be checked to exist, and the entry to select once it is listed.
#[derive(Clone, Debug, PartialEq)]
struct Start {
    place: Place,
    dir: Option<PathBuf>,
    select: Vec<PathBuf>,
    /// A server address to connect to once the window is up.
    connect: Option<String>,
    /// The box that is the only window; the process ends with it.
    alone: Option<Alone>,
    /// `--search [--for TEXT]`: the keyboard starts in the Search field; with TEXT the field
    /// holds it and the folder is searched for it.
    search: Option<String>,
    /// `--tabs=`: the window's tabs at session restore, `place` the shown one's.
    tabs: Option<tabs::Restored>,
}

/// A start that shows one box, or runs one file job, without a folder window.
#[derive(Clone, Debug, PartialEq)]
enum Alone {
    /// `--properties PATH...`: the sheet of one path, or the combined sheet of several.
    Properties(Vec<PathBuf>),
    /// `--open-with PATH`: the Open With chooser.
    OpenWith(PathBuf),
    /// `--new-shortcut DIR`: New > Shortcut's wizard, writing into folder DIR.
    NewShortcut(PathBuf),
    /// `--bin-properties`: Recycle Bin Properties.
    BinProperties,
    /// `--put copy|move|link TARGET -- SOURCES...`: the SOURCES pasted into folder TARGET.
    Put {
        op: DropOp,
        target: PathBuf,
        sources: Vec<PathBuf>,
    },
    /// `--add-to-zip ZIP -- SOURCES...`: copies of the SOURCES dropped onto the zip ZIP.
    AddToZip { zip: PathBuf, sources: Vec<PathBuf> },
    /// `--delete [--erase] PATHS...`: Delete on the PATHS, Shift+Delete with `--erase`.
    Delete { paths: Vec<PathBuf>, erase: bool },
    /// `--empty-bin`: Empty Recycle Bin.
    EmptyBin,
    /// `--rotate cw|ccw PICTURES...`: Rotate Clockwise or Counterclockwise on the PICTURES.
    Rotate { paths: Vec<PathBuf>, cw: bool },
    /// `--play FILES...` and `--enqueue FILES...`: Play and Add to Playlist (`enqueue`) on the
    /// FILES, all songs or all videos.
    Play { paths: Vec<PathBuf>, enqueue: bool },
    /// `--zip PATHS...`: Send To > Compressed (zipped) Folder on the PATHS.
    Zip(Vec<PathBuf>),
    /// `--print FILES...`: Print on the FILES, which are not folders.
    Print(Vec<PathBuf>),
    /// `--extract all|here|to ARCHIVES...`: Extract All..., Extract Here or Extract to on the
    /// ARCHIVES.
    Extract(reprisefs::extract::ExtractAt, Vec<PathBuf>),
    /// `--undo ENTRY`: Undo on the session's history, of that entry while it is the top one.
    Undo(reprisefs::undo::EntryId),
    /// `--zip-password add|remove|change ZIP`: Add a Password..., Remove Password... or Change
    /// Password... on the zip ZIP.
    ZipPassword(reprisefs::zipwrite::Rekey, PathBuf),
    /// [`reprisefs::appimage::RUN_FLAG`].
    RunAppImage(PathBuf),
    /// [`reprisefs::appimage::ADD_FLAG`].
    AddAppImage(PathBuf),
}

/// The rest of the command line as paths: None unless there is one and every one is absolute.
fn absolute_paths(args: impl Iterator<Item = std::ffi::OsString>) -> Option<Vec<PathBuf>> {
    let paths: Vec<PathBuf> = args.map(PathBuf::from).collect();
    (!paths.is_empty() && paths.iter().all(|p| p.is_absolute())).then_some(paths)
}

/// `--put`'s arguments: the op, the absolute TARGET, `--` and the absolute SOURCES.
fn put_args(mut args: impl Iterator<Item = std::ffi::OsString>) -> Option<Alone> {
    let op = DropOp::from_arg(args.next()?.to_str()?)?;
    let target = PathBuf::from(args.next()?);
    if !target.is_absolute() || args.next()? != "--" {
        return None;
    }
    Some(Alone::Put {
        op,
        target,
        sources: absolute_paths(args)?,
    })
}

/// `--add-to-zip`'s arguments: the absolute ZIP, `--` and the absolute SOURCES.
fn add_to_zip_args(mut args: impl Iterator<Item = std::ffi::OsString>) -> Option<Alone> {
    let zip = PathBuf::from(args.next()?);
    if !zip.is_absolute() || args.next()? != "--" {
        return None;
    }
    Some(Alone::AddToZip {
        zip,
        sources: absolute_paths(args)?,
    })
}

/// `reprise-explorer [--search [--for TEXT]] [PLACE]`, `--select PATH...`, `--properties PATH...`,
/// `--open-with PATH`, `--new-shortcut DIR`, `--bin-properties` or one of [`Alone`]'s file jobs. PLACE is a
/// folder's path, a place name or URI ([`Place::read_address`]), or a server address, which opens
/// Computer and connects to it; a missing or unknown one is Home. `--search` puts the keyboard in
/// the Search field and titles the window Search in PLACE; `--for TEXT` searches PLACE for TEXT. `--select` opens the folder the first absolute PATH sits in with it and the
/// others there selected, the first scrolled into view (Find Target's window). `--properties`
/// shows the Properties sheet of the absolute PATHs alone, combined for two or more;
/// `--open-with` shows the Open With chooser for PATH alone, `--new-shortcut` New > Shortcut's
/// wizard writing into the absolute DIR, and `--bin-properties` Recycle Bin Properties. A file job runs with its questions, progress and error boxes, and the process
/// ends with it.
fn parse_args(args: impl IntoIterator<Item = std::ffi::OsString>) -> Start {
    let mut args = args.into_iter();
    let first = args.next();
    if let Some(tabs) = first
        .as_ref()
        .and_then(|a| tabs::Restored::parse(a.to_str()?))
    {
        let place = tabs.list[tabs.open].0.clone();
        return Start {
            dir: place.path(),
            place,
            select: Vec::new(),
            connect: None,
            alone: None,
            search: None,
            tabs: Some(tabs),
        };
    }
    if first.as_deref() == Some("--archive".as_ref()) {
        let file = args.next().map(PathBuf::from).filter(|p| p.is_absolute());
        return Start {
            place: file.map_or(Place::Home, |f| Place::Archive(f, PathBuf::new())),
            ..parse_args(std::iter::empty())
        };
    }
    if first.as_deref() == Some("--search".as_ref()) {
        let mut rest: std::collections::VecDeque<_> = args.collect();
        let mut text = String::new();
        if rest.front().is_some_and(|a| a == "--for") {
            rest.pop_front();
            let t = rest.pop_front().unwrap_or_default();
            text = t.to_string_lossy().into_owned();
        }
        return Start {
            search: Some(text),
            ..parse_args(rest)
        };
    }
    if let Some(addr) = first
        .as_ref()
        .and_then(|a| a.to_str())
        .and_then(Address::parse)
    {
        return Start {
            place: Place::Computer,
            dir: None,
            select: Vec::new(),
            connect: Some(addr.uri()),
            alone: None,
            search: None,
            tabs: None,
        };
    }
    let alone = match first.as_ref().and_then(|a| a.to_str()) {
        Some("--properties") => {
            let paths: Vec<PathBuf> = args.by_ref().map(PathBuf::from).collect();
            (paths.iter().all(|p| p.is_absolute()) && !paths.is_empty())
                .then_some(Alone::Properties(paths))
        }
        Some("--open-with") => args
            .next()
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .map(Alone::OpenWith),
        Some("--new-shortcut") => args
            .next()
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .map(Alone::NewShortcut),
        Some("--bin-properties") => Some(Alone::BinProperties),
        Some("--put") => put_args(args.by_ref()),
        Some("--add-to-zip") => add_to_zip_args(args.by_ref()),
        Some("--delete") => {
            let mut rest = args.by_ref().peekable();
            let erase = rest.next_if(|a| a == "--erase").is_some();
            absolute_paths(rest).map(|paths| Alone::Delete { paths, erase })
        }
        Some("--empty-bin") => Some(Alone::EmptyBin),
        Some("--rotate") => (args.next())
            .and_then(|a| match a.to_str()? {
                "cw" => Some(true),
                "ccw" => Some(false),
                _ => None,
            })
            .zip(absolute_paths(args.by_ref()))
            .map(|(cw, paths)| Alone::Rotate { paths, cw }),
        Some(flag @ ("--play" | "--enqueue")) => {
            let enqueue = flag == "--enqueue";
            absolute_paths(args.by_ref()).map(|paths| Alone::Play { paths, enqueue })
        }
        Some("--zip") => absolute_paths(args.by_ref()).map(Alone::Zip),
        Some("--print") => absolute_paths(args.by_ref()).map(Alone::Print),
        Some("--extract") => (args.next())
            .and_then(|a| reprisefs::extract::ExtractAt::from_arg(a.to_str()?))
            .zip(absolute_paths(args.by_ref()))
            .map(|(at, paths)| Alone::Extract(at, paths)),
        Some("--undo") => (args.next())
            .and_then(|a| a.to_str()?.parse().ok())
            .map(Alone::Undo),
        Some("--zip-password") => (args.next())
            .and_then(|a| reprisefs::zipwrite::Rekey::from_arg(a.to_str()?))
            .zip(absolute_paths(args.by_ref()).filter(|p| p.len() == 1))
            .map(|(rekey, mut zip)| Alone::ZipPassword(rekey, zip.remove(0))),
        Some(flag @ (reprisefs::appimage::RUN_FLAG | reprisefs::appimage::ADD_FLAG)) => {
            (absolute_paths(args.by_ref()).filter(|p| p.len() == 1)).map(|mut file| {
                match flag == reprisefs::appimage::RUN_FLAG {
                    true => Alone::RunAppImage(file.remove(0)),
                    false => Alone::AddAppImage(file.remove(0)),
                }
            })
        }
        _ => None,
    };
    if let Some(alone) = alone {
        let place = match &alone {
            Alone::Properties(paths) => paths[0].parent().map_or(Place::Home, Place::from_path),
            Alone::OpenWith(path) | Alone::RunAppImage(path) | Alone::AddAppImage(path) => {
                path.parent().map_or(Place::Home, Place::from_path)
            }
            Alone::NewShortcut(dir) => Place::from_path(dir),
            Alone::BinProperties | Alone::EmptyBin => Place::RecycleBin,
            Alone::Undo(_) => Place::Home,
            Alone::Put { target, .. } => Place::from_path(target),
            Alone::AddToZip { zip, .. } | Alone::ZipPassword(_, zip) => {
                zip.parent().map_or(Place::Home, Place::from_path)
            }
            Alone::Delete { paths, .. }
            | Alone::Rotate { paths, .. }
            | Alone::Play { paths, .. }
            | Alone::Zip(paths)
            | Alone::Print(paths)
            | Alone::Extract(_, paths) => paths[0].parent().map_or(Place::Home, Place::from_path),
        };
        return Start {
            place,
            dir: None,
            select: Vec::new(),
            connect: None,
            alone: Some(alone),
            search: None,
            tabs: None,
        };
    }
    let (place, dir, select) = if first.as_deref() == Some("--select".as_ref()) {
        let paths: Vec<PathBuf> = args.map(PathBuf::from).collect();
        let first = paths.first().filter(|p| p.is_absolute());
        match first.and_then(|p| p.parent()).map(Path::to_path_buf) {
            Some(dir) => {
                let select = paths
                    .iter()
                    .filter(|p| p.parent() == Some(dir.as_path()))
                    .cloned()
                    .collect();
                (Place::from_path(&dir), Some(dir), select)
            }
            None => (Place::Home, None, Vec::new()),
        }
    } else {
        let read = first.and_then(|arg| match arg.to_str() {
            Some(s) => Place::read_address(s, None, &[]),
            None => {
                let p = PathBuf::from(arg);
                p.is_absolute().then(|| (Place::from_path(&p), Some(p)))
            }
        });
        let (place, dir) = read.unwrap_or((Place::Home, None));
        (place, dir, Vec::new())
    };
    Start {
        place,
        dir,
        select,
        connect: None,
        alone: None,
        search: None,
        tabs: None,
    }
}

/// The PLACE [`parse_args`] opens `p` again from: a network server opens the Network list, as
/// connecting at login could ask for a password. None for a folder whose path is not UTF-8.
pub(crate) fn reopen_arg(p: &Place) -> Option<String> {
    match p {
        Place::Computer => Some("Computer".into()),
        Place::RecycleBin => Some("Recycle Bin".into()),
        Place::Network(_) => Some("Network".into()),
        _ => p.path()?.into_os_string().into_string().ok(),
    }
}

/// Starts a window even when one shows its place already: File > New Window.
pub(crate) const NEW_WINDOW: &str = "--new-window";

/// The start `args` ask for, and whether it names a place to show, so a window showing that
/// place already comes forward instead. A bare start, File > New Window, session restore
/// (`--tabs=`), and one that selects items, searches or connects to a server open a window of
/// their own.
fn read_start(args: Vec<std::ffi::OsString>) -> (Start, bool) {
    let new_window = args.first().is_some_and(|a| a == NEW_WINDOW);
    let mut args = args.into_iter().skip(usize::from(new_window)).peekable();
    let named = !new_window && args.peek().is_some_and(|a| names_place(a));
    let start = parse_args(args);
    let raises = named
        && start.select.is_empty()
        && start.search.is_none()
        && start.tabs.is_none()
        && start.connect.is_none();
    (start, raises)
}

/// Whether [`parse_args`] reads `arg` as the place to show.
fn names_place(arg: &std::ffi::OsStr) -> bool {
    match arg.to_str() {
        Some(s) => !s.starts_with("--") && Place::read_address(s, None, &[]).is_some(),
        None => Path::new(arg).is_absolute(),
    }
}

/// Runs the program; `args` are the command line after the program's name.
pub fn main(args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    if args
        .first()
        .is_some_and(|a| a == reprisefs::thumbpipe::FLAG)
    {
        if let Err(e) = thumbs::serve_stdio() {
            log::warn!("thumbnailer: {e}");
        }
        return;
    }
    if args.first().is_some_and(|a| a == thumbs::DECODE_FLAG) {
        if let Err(e) = thumbs::serve_decode(&args[1..]) {
            log::warn!("JPEG XL or AVIF thumbnail: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.first().is_some_and(|a| {
        a == reprisefs::appimage::ICON_FLAG || a == reprisefs::appimage::ENTRY_FLAG
    }) {
        if let Err(e) = appimage::serve(&args) {
            log::warn!("AppImage: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.first().is_some_and(|a| a == preview::FONT_SAMPLE) {
        if let Err(e) = preview::serve_font_sample(&args[1..]) {
            log::warn!("font sample: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.first().is_some_and(|a| a == filemanager::FLAG) {
        std::process::exit(filemanager::serve());
    }
    let (start, raises) = read_start(args);
    if start.alone.is_none() && !shown::claim(&start.place, raises) {
        return;
    }
    reprisefs::sendto::follow_phones();
    repriseapp::run(Box::new(Lazy {
        start,
        inner: None,
        units: repriseapp::start_forms().text,
    }))
    .unwrap_or_else(|e| e.exit());
    reprisefs::archive::wait_erased(std::time::Duration::from_secs(3));
    // A lone Empty Recycle Bin ends as it empties, before its sound has played.
    repriseaudio::sounds::wait_quiet(std::time::Duration::from_secs(3));
}

/// A folder itself, or the folder a symlink to one points at; None for anything else.
#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
