//! Desktop icons on every output (`desks` has the rules): one scene buffer per entry of the
//! desktop directory and each system icon, click and marquee selection, double-click
//! opening, the desktop's and icons' right-click menus, the drop menu, and an
//! inotify watch that rescans on change. Dragging icons is `dragview`'s, other
//! programs' drops are `dnddrop`'s; rename, the file clipboard and icon keys are
//! `iconedit`'s; Delete, Properties, Open With and Empty Recycle Bin are
//! `desktopfiles`'. Send To lists its destinations as the submenu opens,
//! from what the desktop read and the drive stats found (`sendto::Drives::send_to_rows`), then
//! the phones KDE Connect reaches (`sendto::phone_rows`).

mod commands;
mod desks;
mod drives;
mod layout;
mod menus;
mod pictures;
mod scan;
mod select;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::os::fd::BorrowedFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reprisefs::{apps, places, sendto};
use reprisekit::pointer::DoubleClick;
use reprisekit::selection::{Selection, TypeAhead};
use reprisescene::{BufferId, Input, TreeId};
use smithay::{
    output::Output,
    reexports::calloop::{Interest, Mode, PostAction, RegistrationToken, generic::Generic},
};

use crate::{
    compositor::{SceneOwner, State},
    desktop::{self, DesktopEntry},
    dirwatch::DirWatch,
    raster::Rect,
    textedit::TextEdit,
    theme::Theme,
};

#[cfg(test)]
pub(crate) use commands::entry_gone;
pub use desks::DeskCell;
pub(crate) use desks::desk_of;
pub(crate) use drives::DriveBins;
use layout::CellKey;
pub use menus::{
    IconMenu, Pastable, arrange_menu, desktop_menu, drop_menu, icon_menu, new_menu, open_with_menu,
    send_to_menu,
};
#[cfg(test)]
pub use menus::{bin_menu, place_menu};
pub(crate) use menus::{entry, is_background};
pub use select::aimed_in;

pub struct DesktopView {
    pub dir: PathBuf,
    pub entries: Vec<DesktopEntry>,
    /// Each entry's cell, in layout px, on whichever output it stands.
    pub cells: Vec<Rect>,
    /// Lives in `layers.background`, above the wallpaper's buffers.
    tree: TreeId,
    nodes: Vec<BufferId>,
    /// Which entries are selected, with the focus ring's index; the model Explorer's
    /// view holds.
    pub selection: Selection,
    /// The letters typed on the icons in a row ([`State::type_ahead_icon`]).
    pub(crate) typed: TypeAhead,
    /// What the left button, held since `desktop_press`, is doing: a press lands
    /// either on an icon or on the desktop.
    pub press: Option<Press>,
    band_nodes: [BufferId; 4],
    /// The marquee under a look with a selection box (Glass): its fill and four
    /// lines as rects, made on the first band that needs them.
    band_box: Option<[reprisescene::RectId; 5]>,
    /// What the band nodes' strips were drawn for: scale, ink, and the across and
    /// down lengths in logical px; `draw_band` redraws only when this changes.
    band_strip: Option<(i32, reprisekit::theme::Color, i32, i32)>,
    pub drop_hilite: Option<usize>,
    /// Whether the selection shows its dotted focus ring: hidden until the keyboard
    /// is used on the desktop.
    pub(crate) focus_ring: bool,
    /// Pairs presses on one icon, or on empty desktop (None).
    last_click: DoubleClick<Option<usize>>,
    /// A plain press on this icon under `[folders] single_click`: the release opens it unless a
    /// drag started (`settle_click`).
    pub(crate) click_open: Option<usize>,
    /// The icon the pointer rests on under `[folders] single_click`, and the timer that selects
    /// it ([`State::desktop_point`]) until it fires.
    point: Option<usize>,
    point_timer: Option<RegistrationToken>,
    /// The icon under the pointer.
    pub(crate) hot: Option<usize>,
    /// Whether the desktop had the keyboard when the icons were last drawn, under a look with
    /// its own desktop box (None under any other).
    pub(crate) keyed: Option<bool>,
    /// An in-progress inline rename: the icon index and the edit.
    pub rename: Option<(usize, TextEdit)>,
    /// Which rename `rename` is, unique for the run (`PasteTarget::Rename`).
    pub rename_serial: u64,
    /// The extension the rename box left off when it opened: a rescan under a flipped
    /// `[folders] hide_extensions` relabels the entry, not what the user is typing.
    pub rename_ext: String,
    /// Whether the rename box was last drawn with the keyboard (`rename_has_keyboard`).
    pub(crate) rename_keyed: bool,
    /// Left presses in the rename box, paired into the double click that selects a word.
    pub(crate) rename_clicks: DoubleClick<()>,
    /// Where a drag resting on the rename box would drop its text (`dialogdrop`): the box
    /// shows its caret there, without the selection, until the drag goes.
    pub rename_drop: Option<usize>,
    watch: Option<DirWatch>,
    /// Re-armed on every inotify wakeup; the rescan runs when it fires, so an unpack
    /// costs one scan, not one per file.
    settle: Option<RegistrationToken>,
    /// What each node was last drawn from, so `relayout_desktop` redraws only changed
    /// cells.
    drawn: Vec<Option<CellKey<'static>>>,
    /// The config theme the cells were drawn from and its copies at each draw scale; a change
    /// to the theme clears `drawn`.
    drawn_theme: Option<(Theme, BTreeMap<i32, Theme>)>,
    /// The icons' saved cells (column, row) on their output, by name.
    pub positions: BTreeMap<String, (i32, i32)>,
    /// The output each icon stands on, by name; one absent stands on the primary.
    pub screens: BTreeMap<String, crate::outputset::MonitorId>,
    /// The primary output the icons were last laid out under; None before the first layout.
    pub(crate) laid_under: Option<desks::LaidUnder>,
    /// The usable areas the icons were last laid out in ([`DesktopView::area_settling`]).
    laid_area: Option<Vec<Rect>>,
    /// When `laid_area` last took a new area, the first one included.
    pub(crate) area_changed: Option<Instant>,
    /// Lays the icons out again once a changed area has settled.
    area_timer: Option<RegistrationToken>,
    /// The notice about icons past the edge was shown and not all fit since.
    told_full: bool,
    /// `positions` and `parked` still hold an older build's 100% cells: the first layout with an
    /// output after the first read converts them, and nothing is saved before it.
    pub(crate) unconverted: bool,
    /// The stamp of the older build's cells `positions` came from ([`crate::state::positions_stamp`]).
    cells_from: String,
    /// Saved cells of files gone from the folder this session, by name, never written
    /// ([`scan::keep_cells`]).
    pub(crate) parked: HashMap<String, (i32, i32)>,
    /// The outputs of those files, as `parked` keeps their cells.
    pub(crate) parked_screens: HashMap<String, crate::outputset::MonitorId>,
    /// The first read with a whole listing checked the cells loaded at start for an older
    /// build's system-icon name keys ([`scan::migrate_system_keys`]); a name key saved since is a
    /// file's.
    system_keys_checked: bool,
    pub auto_arrange: bool,
    /// The order the icons flow in, as Arrange Icons By last set it.
    pub(crate) sort: desktop::ArrangeBy,
    pub(crate) system_names: BTreeMap<String, String>,
    pub(crate) mime: std::sync::Arc<apps::MimeDb>,
    /// A rescan is reading the folder off the loop; `rescan_again` asks for one more after it.
    scanning: bool,
    rescan_again: bool,
    /// The desktop's own renames running, and whether the read running when one began is to be
    /// dropped ([`State::desktop_rename_started`]). An Undo asked meanwhile waits in
    /// `queued_undo`.
    pub(crate) renaming: usize,
    stale: bool,
    /// The icon sizes the last read decoded the icon files at, one per draw scale of the outputs,
    /// and the icon cache's `file_drops` after it put them in: a change in either means a read
    /// again.
    icons_read: (Vec<i32>, u64),
    /// Cells answers pinned since the last read finished, which `cells` does not show yet.
    landed: Vec<DeskCell>,
    pub(crate) send_to: Vec<reprisefs::sendto::SendToRow>,
    pub(crate) send_dirs: sendto::Dirs,
    pub(crate) drives: sendto::Drives,
    pub(crate) bins: DriveBins,
    /// The session's undo history, which Explorer's windows and file jobs share: a desktop New or
    /// inline rename pushes to it, and a file action from the desktop that records no entry
    /// clears it ([`State::desktop_history`]). The loop only reads it; every edit runs on a file
    /// action's thread through a clone, since an edit may wait on another process's lock.
    pub(crate) undos: reprisefs::undo::SharedUndo,
    /// A desktop Undo runs on a file action; Ctrl+Z waits for it.
    pub(crate) undoing: bool,
    /// The entry an Undo asked for while a rename had not landed, and whether it erases: its thread
    /// pushes the entry before the icon's cell follows the name ([`State::run_queued_undo`]).
    pub(crate) queued_undo: Option<(reprisefs::undo::EntryId, bool)>,
    /// The item New just made: once a scan lists it, it is selected and its rename begins.
    made: Option<String>,
    /// New's template rows: the Templates folder's files as the last scan read them.
    pub(crate) templates: Vec<reprisefs::templates::Template>,
    /// The folders' pictures the icons wear.
    pictures: pictures::Pictures,
}

/// How long the icons' area holds still before an icon new to it pins its cell.
const AREA_SETTLE: Duration = Duration::from_secs(2);

impl DesktopView {
    /// Queue a write of the icons' cells and Auto Arrange; none before the old cells are converted
    /// ([`DesktopView::convert_old_cells`]).
    pub(crate) fn save(&self) {
        if !self.unconverted {
            let arrange = (self.auto_arrange, self.sort);
            crate::state::save_desktop(arrange, &self.positions, &self.screens, &self.cells_from);
        }
    }

    /// Turn an older build's saved 100% cells into the cells the icons `names` showed in at grid
    /// `grid` over `area` round `blocked`, at the text size this session has
    /// ([`desktop::convert_saved`]), and save them under the new key. Once per view.
    pub(crate) fn convert_old_cells(
        &mut self,
        grid: desktop::Cell,
        area: Rect,
        names: &[&str],
        blocked: &std::collections::HashSet<(i32, i32)>,
    ) {
        if !std::mem::take(&mut self.unconverted) {
            return;
        }
        desktop::convert_saved(grid, area, names, &mut self.positions, blocked);
        for c in self.parked.values_mut() {
            *c = desktop::from_saved(grid, *c);
        }
        self.save();
    }

    /// Notes the `areas` the icons are laid out in at `now`; how long until they have held for
    /// [`AREA_SETTLE`]. A grid shrunk for a moment (a hotplug, a scale step) must not pin icons.
    pub(crate) fn area_settling(&mut self, areas: &[Rect], now: Instant) -> Option<Duration> {
        if self.laid_area.as_deref() != Some(areas) {
            self.laid_area = Some(areas.to_vec());
            self.area_changed = Some(now);
        }
        let since = now.saturating_duration_since(self.area_changed?);
        AREA_SETTLE
            .checked_sub(since)
            .filter(|left| !left.is_zero())
    }

    /// The icon the desktop's keys act on: the focused icon when it is selected, else the
    /// selection's first icon (its focus was Ctrl+clicked off); none with nothing selected.
    pub(crate) fn key_icon(&self) -> Option<usize> {
        (self.selection.picked()).or_else(|| self.selection.set.iter().next().copied())
    }
}

/// A rubber-band selection in progress: the press point, the selection as it
/// stood then (what a Ctrl-drag toggles against) and the band once the pointer
/// has travelled `desktop::DRAG_PX`, in layout px.
#[derive(Clone, Debug)]
pub struct Marquee {
    pub origin: (i32, i32),
    pub base: BTreeSet<usize>,
    pub ctrl: bool,
    pub band: Option<Rect>,
}

#[derive(Clone, Debug)]
pub enum Press {
    /// A plain press on an icon of a multi-selection: the set stays for a drag of
    /// all of them, and collapses to this icon only if the button comes up without
    /// one (`settle_click`).
    Icon(usize),
    Marquee(Marquee),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesktopCommand {
    Refresh,
    NextBackground,
    NewFolder,
    NewShortcut,
    NewTextDocument,
    /// New > Compressed (zipped) Folder: an empty zip.
    NewCompressedFolder,
    /// New > a template: a copy of this file from the Templates folder.
    NewFrom(PathBuf),
    /// The desktop menu's Properties: Settings at its Background page.
    DesktopProperties,
    Open,
    /// Open on a lone disk image: its program, past the Mount default.
    OpenInProgram,
    /// Mount on a lone disk image.
    Mount,
    /// Disk Usage on the folder under the menu.
    DiskUsage,
    /// Compress to: the icons aimed at into a new zip beside them.
    Compress,
    /// Rotate Clockwise (true) or Counterclockwise on the pictures aimed at.
    Rotate(bool),
    /// Play on the songs or videos aimed at.
    Play,
    /// Add to Playlist on the songs or videos aimed at.
    Enqueue,
    /// The paths of the icons aimed at as text.
    CopyAsPath,
    /// Run or Run in terminal on a script, standing in for Open.
    Run(reprisefs::program::ScriptOpen),
    Trash,
    Rename,
    AllowLaunching,
    CreateShortcut,
    Explore,
    /// The terminal in the folder under the menu, or in the desktop's own folder.
    OpenTerminal,
    /// Pin to Places (true) or Unpin from Places on the folder under the menu.
    Pin(bool),
    OpenFileLocation,
    OpenWith,
    /// An archive's Extract All..., Extract Here or Extract to.
    Extract(reprisefs::extract::ExtractAt),
    /// A zip's Add a Password..., Remove Password... or Change Password....
    ZipPassword(reprisefs::zipwrite::Rekey),
    SendTo,
    SendToDest(usize),
    IconProperties,
    RepriseSettings,
    AboutReprise,
    Print,
    EmptyBin,
    BinProperties,
    Edit,
    EditText,
    /// Add to Start Menu (true) or Remove from Start Menu.
    StartMenu(bool),
    /// Set as Desktop Background on a lone picture.
    SetBackground,
    OpenWithApp(reprisefs::apps::DesktopId),
    ChooseProgram,
    Cut,
    Copy,
    Paste,
    PasteShortcut,
    /// Undo of the entry the row names.
    Undo(reprisefs::undo::EntryId),
    PasteInto,
    /// Paste on a launcher: the clipboard's files open in its program.
    PasteOpen,
    ArrangeIcons,
    New,
    ArrangeBy(desktop::ArrangeBy),
    AutoArrange,
    DropCopy,
    DropMove,
    DropShortcut,
    DropCancel,
    /// The Widgets submenu, and its check box rows.
    Widgets,
    ToggleWidget(reprisekit::controls::deskwidget::Kind),
    /// A widget's menu: the clock's face and seconds, the meter's look, and Remove.
    ClockFace(reprisekit::controls::deskwidget::Face),
    ClockSeconds,
    MeterLook(reprisekit::controls::deskwidget::MeterStyle),
    RemoveWidget(reprisekit::controls::deskwidget::Kind),
}

impl DesktopCommand {
    pub fn opens_submenu(&self) -> bool {
        matches!(
            self,
            DesktopCommand::ArrangeIcons
                | DesktopCommand::Widgets
                | DesktopCommand::New
                | DesktopCommand::OpenWith
                | DesktopCommand::SendTo
        )
    }
}

/// Create the desktop's tree and watch, then list the icons; does nothing
/// without a home directory. Runs once at startup. The desktop folder's name,
/// the type globs and the saved positions are read on a file job, since home
/// can sit on a mount that stopped answering, so the outputs and the desk
/// widgets may come first.
pub fn setup(state: &mut State) {
    state.spawn_fs_job(|| {
        let read = (
            desktop::desktop_dir(),
            apps::mime_globs(),
            crate::state::load(),
        );
        Box::new(move |state: &mut State| {
            let (dir, mime, persisted) = read;
            set_up(state, dir, mime, persisted);
        })
    });
}

fn set_up(
    state: &mut State,
    dir: Option<PathBuf>,
    mime: apps::MimeDb,
    persisted: crate::state::Persisted,
) {
    let Some(dir) = dir else {
        log::info!("desktop icons: no home directory; disabled");
        return;
    };
    // The watches themselves are added by the rescan, and again whenever a
    // watched folder is deleted and made anew.
    let watch = match DirWatch::new() {
        Ok(w) => {
            watch_on_loop(state, &w);
            mounts_on_loop(state);
            gvfs_on_loop(state);
            Some(w)
        }
        Err(e) => {
            log::warn!("desktop icons: inotify unavailable: {e}");
            None
        }
    };
    reprisefs::sendto::follow_phones();
    create_with(state, dir, persisted, watch, mime);
    state.rescan_desktop();
    state.scan_drives();
}

/// [`create_with`] the type globs read here.
#[cfg(test)]
pub(crate) fn create(
    state: &mut State,
    dir: PathBuf,
    persisted: crate::state::Persisted,
    watch: Option<DirWatch>,
) {
    create_with(state, dir, persisted, watch, apps::mime_globs());
}

/// The desktop's tree and view of `dir`, with no icons listed yet.
fn create_with(
    state: &mut State,
    dir: PathBuf,
    mut persisted: crate::state::Persisted,
    watch: Option<DirWatch>,
    mime: apps::MimeDb,
) {
    let (positions, unconverted) = persisted.desktop_cells_or_old();
    let tree = state.scene.tree_create(state.layers.background);
    state.scene.set_data(tree, Some(SceneOwner::Desktop));
    let widget = (state
        .scene
        .children(state.layers.background)
        .iter()
        .copied())
    .find(|&n| matches!(state.scene.data(n), Some(SceneOwner::DeskWidget(_))));
    if let Some(widget) = widget {
        state.scene.place_below(tree, widget);
    }
    let band_nodes = std::array::from_fn(|_| {
        let n = state.scene.buffer_create(tree);
        state.scene.set_input(n, Input::Passthrough);
        state.scene.set_enabled(n, false);
        n
    });
    state.desktop = Some(DesktopView {
        dir,
        entries: Vec::new(),
        cells: Vec::new(),
        tree,
        nodes: Vec::new(),
        selection: Selection::default(),
        typed: TypeAhead::default(),
        press: None,
        band_nodes,
        band_box: None,
        band_strip: None,
        drop_hilite: None,
        focus_ring: false,
        hot: None,
        keyed: None,
        last_click: DoubleClick::default(),
        click_open: None,
        point: None,
        point_timer: None,
        rename: None,
        rename_serial: 0,
        rename_ext: String::new(),
        rename_keyed: false,
        rename_clicks: DoubleClick::default(),
        rename_drop: None,
        watch,
        settle: None,
        laid_under: None,
        laid_area: None,
        area_changed: None,
        area_timer: None,
        told_full: false,
        drawn: Vec::new(),
        drawn_theme: None,
        unconverted,
        positions,
        // Cells an older build saved all stand on the primary output.
        screens: match unconverted {
            true => BTreeMap::new(),
            false => std::mem::take(&mut persisted.desktop_screens),
        },
        cells_from: crate::state::positions_stamp(&persisted.desktop_positions),
        parked: HashMap::new(),
        parked_screens: HashMap::new(),
        system_keys_checked: false,
        auto_arrange: persisted.auto_arrange,
        sort: persisted.desktop_sort,
        system_names: persisted.system_icon_names,
        mime: std::sync::Arc::new(mime),
        scanning: false,
        rescan_again: false,
        renaming: 0,
        stale: false,
        icons_read: (Vec::new(), 0),
        landed: Vec::new(),
        send_to: Vec::new(),
        send_dirs: sendto::Dirs::default(),
        drives: sendto::Drives::new(places::MountedDrives::new()),
        bins: DriveBins::default(),
        undos: match cfg!(test) {
            true => Default::default(),
            false => reprisefs::undo::SharedUndo::session(),
        },
        undoing: false,
        queued_undo: None,
        made: None,
        templates: Vec::new(),
        pictures: pictures::Pictures::default(),
    });
}

/// Poll `watch`'s fd on the loop through a copy of it, which shares the queue.
fn watch_on_loop(state: &mut State, watch: &DirWatch) {
    // SAFETY: the fd is the watch's inotify fd, open for this call.
    let fd = match unsafe { BorrowedFd::borrow_raw(watch.fd()) }.try_clone_to_owned() {
        Ok(fd) => fd,
        Err(e) => return log::warn!("desktop icons: no watch fd: {e}"),
    };
    let source = Generic::new(fd, Interest::READ, Mode::Level);
    let added = state.handle.insert_source(source, |_, _, state| {
        state.desktop_watch_ready();
        Ok(PostAction::Continue)
    });
    if let Err(e) = added {
        log::warn!("desktop icons: {}", e.error);
    }
}

/// Rescan the desktop when gvfs metadata changes for a file in its folder: a folder icon Nautilus
/// or `gio set` sets.
fn gvfs_on_loop(state: &mut State) {
    let (ping, source) = match smithay::reexports::calloop::ping::make_ping() {
        Ok(p) => p,
        Err(e) => return log::warn!("desktop icons: no gvfs ping: {e}"),
    };
    let changes = reprisefs::gvfsmeta::Changes::new(move || ping.ping());
    let added = state.handle.insert_source(source, move |_, _, state| {
        let folders: BTreeSet<PathBuf> = (changes.take().iter())
            .filter_map(|f| f.parent().map(Path::to_path_buf))
            .collect();
        if (state.desktop.as_ref()).is_some_and(|v| folders.contains(&v.dir)) {
            state.settle_rescan();
        }
    });
    if let Err(e) = added {
        log::warn!("desktop icons: {}", e.error);
    }
}

/// Rescan on each mount or unmount, so a drive mounted later has its trash
/// watched. `/proc/self/mounts` wakes its pollers on every mount change and is
/// always readable, so only edge mode tells the changes apart.
fn mounts_on_loop(state: &mut State) {
    let file = match std::fs::File::open("/proc/self/mounts") {
        Ok(f) => f,
        Err(e) => return log::warn!("desktop icons: no mount table: {e}"),
    };
    let source = Generic::new(file, Interest::READ, Mode::Edge);
    let added = state.handle.insert_source(source, |_, _, state| {
        state.scan_drives();
        state.settle_rescan();
        Ok(PostAction::Continue)
    });
    if let Err(e) = added {
        log::warn!("desktop icons: {}", e.error);
    }
}

/// Lists the desktop again when its folder listed a link unfollowed whose target has since answered.
pub fn relist_on_loop(state: &mut State) {
    let (ping, source) = match smithay::reexports::calloop::ping::make_ping() {
        Ok(p) => p,
        Err(e) => return log::warn!("desktop icons: no relist ping: {e}"),
    };
    let relist = reprisefs::listing::Relist::new(move || ping.ping());
    let added = state.handle.insert_source(source, move |_, _, state| {
        let due = relist.take();
        if (state.desktop.as_ref()).is_some_and(|v| due.contains(&v.dir)) {
            state.settle_rescan();
        }
    });
    if let Err(e) = added {
        log::warn!("desktop icons: {}", e.error);
    }
}

impl State {
    /// The primary output: the remote primary in lock mode, else [`State::console_primary`].
    /// Icons with no output on record stand on it; balloons and the media panel show there.
    pub(crate) fn first_output(&self) -> Option<Output> {
        if crate::console::remote_side(self) {
            return self.remote_primary();
        }
        self.console_primary()
    }

    /// The remote side's primary output: its first with a non-empty layout box.
    pub(crate) fn remote_primary(&self) -> Option<Output> {
        (crate::virtualout::remote_outputs(self).into_iter())
            .find(|o| self.layout_box(Some(o)).width > 0)
    }

    /// The computer's own primary output: the one [`State::primary_name`] names while in the
    /// layout, else the first with a non-empty layout box.
    pub(crate) fn console_primary(&self) -> Option<Output> {
        let shown =
            |o: &&Output| !crate::virtualout::is_remote(o) && self.layout_box(Some(o)).width > 0;
        let outputs = self.scene.outputs();
        let primary = self.primary_name();
        outputs
            .iter()
            .filter(shown)
            .find(|o| primary == Some(o.name().as_str()))
            .or_else(|| outputs.iter().find(shown))
            .cloned()
    }

    /// Whether the desktop shows icons on an output, so a reader has a list to walk.
    pub(crate) fn desktop_access_shown(&self) -> bool {
        let shows = |v: &DesktopView| !v.entries.is_empty() && !v.cells.is_empty();
        self.desktop.as_ref().is_some_and(shows) && self.first_output().is_some()
    }

    /// The desktop's icons as a reader hears them (`desktop::access`), while they show
    /// ([`State::desktop_access_shown`]), placed over the usable areas of every output. A reader's
    /// Click on an icon opens it ([`crate::access`]).
    pub(crate) fn desktop_access(&self) -> Option<reprisekit::access::Tree> {
        if !self.desktop_access_shown() {
            return None;
        }
        let view = self.desktop.as_ref()?;
        let desks = self.desks();
        let first = desks.first().map(|d| d.area).unwrap_or_default();
        let area = (desks.iter()).fold(first, |a, d| a.union(&d.area));
        let name = reprisekit::tr!("desk-pane");
        let mut tree = crate::access::root(reprisekit::access::accesskit::Role::Pane, &name, area);
        let kinds: Vec<String> = (view.entries.iter()).map(desktop::kind_text).collect();
        let icons: Vec<desktop::AccessIcon<desktop::IconId>> = (view.entries.iter())
            .zip(&view.cells)
            .zip(&kinds)
            .map(|((e, c), kind)| desktop::AccessIcon {
                key: e.id(),
                label: &e.label,
                kind,
                cell: Rect::new(c.x - area.x, c.y - area.y, c.width, c.height),
            })
            .collect();
        let preedit = self.ime_field_preedit(crate::caret::Editor::Rename);
        let caret = crate::textedit::Caret::new(self.rename_has_keyboard(), true);
        let shown = (view.rename.as_ref())
            .map(|(i, edit)| (*i, desktop::rename_shown(edit, preedit.as_ref(), caret).0));
        let rename = (shown.as_ref())
            .zip(self.rename_box())
            .map(|((i, edit), b)| {
                let r = b.rect();
                (
                    *i,
                    &**edit,
                    Rect::new(r.x - area.x, r.y - area.y, r.width, r.height),
                )
            });
        let focus = desktop::access(
            &mut tree,
            reprisekit::access::ROOT,
            Rect::new(0, 0, area.width, area.height),
            &reprisekit::tr!("desk-icons"),
            &icons,
            &view.selection,
            rename,
            self.text.for_output(1),
            self.config.theme.fonts.size_px,
        );
        tree.set_focus(focus);
        Some(tree)
    }
}
