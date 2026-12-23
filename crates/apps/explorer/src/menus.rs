//! The menus: the six on the menu bar, the item, background and tree context
//! menus, their submenus and the Views button's drop. Rows with no Linux
//! counterpart are drawn greyed.
//!
//! Every menu is a [`Menu`]: the rows and each row's [`Command`], built together
//! so they cannot drift. A row's address is an index path: `[9]` for a row of
//! the menu, `[9, 2]` for the third row of its submenu.

use crate::commands::{Command, KEYS, LayoutPart, Menu};
use crate::favorites::RowIcon;
use crate::place::Place;
use repriseapp::headermenu::{self, HeaderAct, HeaderRow};
use reprisefs::itemmenu::{self, Verb};
use reprisefs::ops::DropOp;
use reprisefs::program::ScriptOpen;
use reprisefs::undo::Label;
use reprisekit::art::cmdglyph::CmdGlyph;
use reprisekit::controls::accel;
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::menubar::Bar;
use reprisekit::controls::shellview::{Field, Mode};
use reprisekit::raster::Canvas;
use reprisekit::text::escape_mnemonic;
use reprisekit::tr;

#[derive(Clone, Debug, PartialEq)]
pub struct MenuState {
    pub mode: Mode,
    /// The Details sort column and direction; Arrange Icons By bullets the column.
    pub sort: (usize, bool),
    /// The column each of Arrange Icons By's rows sorts, None for a hidden one, which greys; a
    /// row past its end sorts the column at its own index.
    pub sort_cols: Vec<Option<usize>>,
    /// The song columns of a Music or Videos folder: Arrange Icons By offers them after Modified.
    pub songs: Vec<Field>,
    /// A picture folder: Arrange Icons By offers Date Taken and Dimensions at its end.
    pub pictures: bool,
    /// Arrange Icons By's Show in Groups: whether the view shows groups, and whether the row
    /// turns them on and off (greyed where the place brings its own groups).
    pub groups: (bool, bool),
    pub selection: usize,
    /// How many of the selected are the Desktop's rows for the shell places, which the file rows
    /// leave out.
    pub shell_rows: usize,
    /// Properties has no sheet for the selection: Desktop rows, a share by its address.
    pub sheetless: bool,
    /// A picked row is no file or folder on disk ([`crate::place::on_disk`]): nothing to copy.
    pub no_copy: bool,
    /// The folder picked has no files for Disk Usage to count: a server, an unmounted drive.
    pub no_usage: bool,
    /// The clipboard holds files.
    pub can_paste: bool,
    /// It holds a picture alone, which Paste saves as a file and Paste Shortcut cannot link.
    pub can_paste_image: bool,
    /// What Edit's first row undoes; `None` greys it.
    pub can_undo: Option<Label>,
    /// What Redo would redo; `None` greys Edit's and Organize's Redo row and leaves the
    /// background menu's out.
    pub can_redo: Option<Label>,
    pub folders: bool,
    pub status_bar: bool,
    /// Organize > Layout's checks under Glass: menu bar, details pane, navigation pane.
    pub layout: [bool; 4],
    /// The window takes the shell layout: View offers Layout's panes in place of the toolbars,
    /// status bar and Explorer bar.
    pub shell: bool,
    /// View > Hidden Items: dot names and those a folder's `.hidden` lists are shown.
    pub hidden: bool,
    pub toolbars: [bool; 3],
    pub read_only: bool,
    /// The Recycle Bin is up, holding this many items: File and the item menu
    /// trade their file rows for its own.
    pub bin: Option<usize>,
    pub can_back: bool,
    pub can_forward: bool,
    /// The selection is archives: the item menu's Extract to row names this folder.
    pub extract: Option<String>,
    /// The place is a compressed folder: the item menu holds only Open, Copy, Extract and
    /// Extract All, and Delete and Rename with `into_zip`.
    pub archive: bool,
    /// The folder a compressed folder's item menu names, where its Extract puts the selection:
    /// the one holding the archive, when it is known and takes writes.
    pub extract_entries: Option<String>,
    /// The place is a folder whose sheet has a Customize page: not a drive's top.
    pub customize: bool,
    /// Every selected item has a local path, for Copy as Path.
    pub local_paths: bool,
    /// The zip the item menu's Compress to row makes; `None` hides the row.
    pub compress: Option<String>,
    /// `bsdtar` is not installed: the item menu's Compress to greys.
    pub no_bsdtar: bool,
    /// A program that extracts the selection is not installed: the item menu's Extract rows grey.
    pub cannot_extract: bool,
    /// The selection is one disk image: the item menu's default row mounts it.
    pub disk_image: bool,
    /// The selection plays ([`Explorer::picked_plays`]), or is a folder in Music: the menu has Play.
    pub play: bool,
    /// And their default player adds files to its playlist: the menu has Add to Playlist.
    pub enqueue: bool,
    /// The item a menu is opened on is a local text, image or PDF file and CUPS is installed
    /// (`lp`, as the desktop asks): the menu has Print.
    pub print: bool,
    /// The item is a local file with an editor ([`reprisefs::props::editor`]): the menu has Edit.
    pub edit: bool,
    /// Every item picked is a local picture, a JPEG or PNG among them: the menu has Rotate Clockwise and
    /// Rotate Counterclockwise.
    pub rotate: bool,
    /// The selection holds photos, or is a folder of them, to sort by date
    /// ([`Explorer::offers_sort_photos`]).
    pub sort_photos: bool,
    /// The folder shown holds a photo to sort, which its own menu offers.
    pub sort_photos_here: bool,
    /// The folder shown holds any file to sort, by the date it was changed, which Tools and Organize
    /// offer.
    pub sort_files_here: bool,
    /// The item is a lone local picture the desktop shows: the menu has Set as Desktop
    /// Background.
    pub background: bool,
    /// The item is an application launcher not allowed to launch yet: the menu has Allow
    /// Launching.
    pub allow_launching: bool,
    /// The item is a lone AppImage, and whether it is in the Start menu.
    pub start_menu: Option<bool>,
    /// The item is a zip that pasted files go into: its menu has Paste.
    pub paste_into_zip: bool,
    /// The selection is one zip that takes writes, and whether it has a password: its menu has
    /// Add a Password..., or Remove Password... and Change Password...
    pub zip_password: Option<bool>,
    /// The listing is a folder's, whose Details columns View > Choose Details... picks.
    pub choose_details: bool,
    /// The compressed folder shown is a zip that takes files: Paste and New put them into it,
    /// and Delete and Rename change its entries.
    pub into_zip: bool,
    /// The selection is one drive whose label Rename sets.
    pub relabel: bool,
    /// A lone folder under the item menu: whether it is pinned (Unpin from Places) or not (Pin
    /// to Places).
    pub pinned: Option<bool>,
    /// The selection is one removable drive, disk image, phone or network share: File and the
    /// item menu show Eject.
    pub eject: bool,
    /// The selection is a network share: its Eject row reads Disconnect.
    pub share: bool,
    /// gio is there to connect with: File's Connect to Server... is live.
    pub can_connect: bool,
    /// The Templates folder's files, New's rows under Text Document.
    pub templates: Vec<reprisefs::templates::Template>,
    /// The place shown is a folder: Add to Favorites... is live.
    pub can_add_favorite: bool,
    /// The Favorites menu's rows under its separator.
    pub favorites: Vec<crate::favorites::MenuRow>,
    /// The icons of a folder favorite and a server one.
    pub favorite_icons: [Option<Canvas>; 2],
    /// The special folders' own icons by name ([`crate::favorites::RowIcon::Special`]).
    pub special_icons: Vec<(&'static str, Option<Canvas>)>,
    /// New's rows' icons, row by row ([`reprisefs::templates::new_menu_icons`]).
    pub new_icons: Vec<Option<Canvas>>,
    /// The selection's own rows File starts with, read as the menu bar opens.
    pub item: Option<ItemRows>,
    /// The Folders tree has the keyboard: the menu bar's and Organize's file rows are its focused
    /// node's, and the selection is left out.
    pub node: Option<NodeRows>,
}

/// Which file rows act on a Folders tree node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeRows {
    /// It is a plain folder ([`crate::Explorer::folder_at`]).
    pub folder: bool,
    pub renames: bool,
    /// Properties has a sheet for it.
    pub sheet: bool,
    /// It is the view's folder.
    pub on_view: bool,
}

/// The file rows the menu bar and Organize share: which are live, and what each runs.
struct FileRows {
    cut: bool,
    copy: bool,
    delete: bool,
    /// Delete erases: an item in the Recycle Bin can only be deleted for good.
    erase: bool,
    rename: bool,
    properties: bool,
    shortcut: bool,
    copy_to: bool,
    move_to: bool,
    node: Option<NodeRows>,
}

impl FileRows {
    fn of(state: &MenuState) -> FileRows {
        if let Some(node) = state.node {
            return FileRows {
                cut: node.folder,
                copy: node.folder,
                delete: node.folder,
                erase: false,
                rename: node.renames,
                properties: node.sheet,
                shortcut: node.folder,
                copy_to: false,
                move_to: false,
                node: Some(node),
            };
        }
        let sel = state.selection > 0;
        let files = state.selection > state.shell_rows;
        let writable = files && !state.read_only;
        let changes = writable || files && state.into_zip;
        // An item in the Recycle Bin is not copied out; Restore or a Cut and
        // Paste brings it back.
        let copy = files && state.bin.is_none() && !state.no_copy;
        FileRows {
            cut: writable || files && state.bin.is_some(),
            copy,
            delete: match state.bin {
                Some(_) => sel,
                None => changes,
            },
            erase: state.bin.is_some(),
            rename: changes || state.relabel,
            // With nothing selected, Properties is the place's own sheet, which
            // Computer does not have (`props_host::place_sheet`); the Recycle Bin's
            // is Recycle Bin Properties.
            properties: !state.sheetless && (sel || !state.read_only || state.bin.is_some()),
            shortcut: writable,
            copy_to: copy,
            move_to: writable,
            node: None,
        }
    }

    /// `cmd` on the selection, or on the focused node.
    fn run(&self, cmd: Command) -> Command {
        match self.node {
            Some(node) => crate::commands::on_node(cmd, node.on_view),
            None => cmd,
        }
    }
}

/// What the item menu's rows need beyond [`MenuState`]: the item's kind and its Open With and
/// Send To submenus.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemRows {
    pub kind: ItemKind,
    pub open_with: Vec<(String, Option<Canvas>)>,
    pub send_to: Vec<(String, bool, Option<Canvas>)>,
}

impl Default for MenuState {
    fn default() -> MenuState {
        MenuState {
            mode: Mode::Tiles,
            sort: (0, true),
            sort_cols: Vec::new(),
            songs: Vec::new(),
            pictures: false,
            groups: (false, true),
            selection: 0,
            shell_rows: 0,
            sheetless: false,
            no_copy: false,
            no_usage: false,
            can_paste: false,
            can_paste_image: false,
            can_undo: None,
            can_redo: None,
            folders: true,
            status_bar: true,
            layout: [false, true, false, true],
            shell: false,
            hidden: false,
            toolbars: [true, true, false],
            read_only: false,
            bin: None,
            can_back: false,
            can_forward: false,
            extract: None,
            archive: false,
            extract_entries: None,
            customize: false,
            local_paths: false,
            compress: None,
            no_bsdtar: false,
            cannot_extract: false,
            disk_image: false,
            play: false,
            enqueue: false,
            print: false,
            edit: false,
            rotate: false,
            sort_photos: false,
            sort_photos_here: false,
            sort_files_here: false,
            background: false,
            allow_launching: false,
            start_menu: None,
            paste_into_zip: false,
            zip_password: None,
            choose_details: false,
            into_zip: false,
            relabel: false,
            pinned: None,
            eject: false,
            share: false,
            can_connect: true,
            templates: Vec::new(),
            can_add_favorite: false,
            favorites: Vec::new(),
            favorite_icons: [None, None],
            special_icons: Vec::new(),
            new_icons: Vec::new(),
            item: None,
            node: None,
        }
    }
}

impl MenuState {
    /// The shown folder's Paste: into a writable folder, or files into a zip that takes them.
    fn pasteable(&self) -> bool {
        (self.can_paste || self.can_paste_image) && !self.read_only
            || self.can_paste && self.into_zip
    }
}

/// Shown on a folder and on the background of a place with a folder on disk, which Computer and
/// the Recycle Bin are not.
fn terminal() -> String {
    reprisefs::itemmenu::open_in_terminal()
}

fn row(label: impl AsRef<str>, enabled: bool) -> MenuItem {
    MenuItem::item(label.as_ref()).enabled(enabled)
}

/// A row showing the first key in [`KEYS`] that runs `cmd`.
fn keyed(label: impl AsRef<str>, enabled: bool, cmd: Command) -> MenuItem {
    row(label, enabled).shortcut(accel::shortcut(KEYS, cmd))
}

/// A row showing a key that is not a letter chord.
fn spelled(label: impl AsRef<str>, enabled: bool, shortcut: &str) -> MenuItem {
    row(label, enabled).shortcut(Some(shortcut.to_string()))
}

fn check(label: impl AsRef<str>, enabled: bool, on: bool) -> MenuItem {
    row(label, enabled).checked(on)
}

fn bullet(label: impl AsRef<str>, on: bool) -> MenuItem {
    row(label, true).radio(true).checked(on)
}

fn bold(label: impl AsRef<str>, enabled: bool) -> MenuItem {
    with(row(label, enabled), |e| {
        if let MenuItem::Entry { bold, .. } = e {
            *bold = true;
        }
    })
}

fn with_icon(item: MenuItem, icon: Option<Canvas>) -> MenuItem {
    with(item, |e| {
        if let MenuItem::Entry { icon: i, .. } = e {
            *i = icon;
        }
    })
}

fn with(mut item: MenuItem, f: impl FnOnce(&mut MenuItem)) -> MenuItem {
    f(&mut item);
    item
}

/// Edit's and the background menu's first row: "Undo Delete" when there
/// is something to undo, a greyed "Undo" when there is not.
fn undo_row(state: &MenuState) -> MenuItem {
    match state.can_undo {
        Some(kind) => keyed(
            tr!("menu-undo-row-undo-kind", kind = kind.key()),
            true,
            Command::Undo,
        ),
        None => keyed(tr!("menu-undo-row-undo"), false, Command::Undo),
    }
}

fn redo_row(state: &MenuState) -> MenuItem {
    match state.can_redo {
        Some(kind) => keyed(
            tr!("menu-redo-row-redo-kind", kind = kind.key()),
            true,
            Command::Redo,
        ),
        None => keyed(tr!("menu-redo-row-redo"), false, Command::Redo),
    }
}

/// The view modes in order, with their access keys.
fn modes() -> [(String, Mode); 6] {
    [
        (tr!("menu-modes-large-thumbnails"), Mode::LargeThumbnails),
        (tr!("menu-modes-thumbnails"), Mode::Thumbnails),
        (tr!("menu-modes-tiles"), Mode::Tiles),
        (tr!("menu-modes-icons"), Mode::Icons),
        (tr!("menu-modes-list"), Mode::List),
        (tr!("menu-modes-details"), Mode::Details),
    ]
}

/// The Details columns the Arrange Icons By submenu sorts on, and the
/// Recycle Bin's.
fn sort_columns() -> Vec<String> {
    vec![
        tr!("menu-sort-columns-name"),
        tr!("menu-sort-columns-size"),
        tr!("menu-sort-columns-type"),
        tr!("menu-sort-columns-modified"),
    ]
}

fn song_sort_column(field: Field) -> String {
    match field {
        Field::Track => tr!("menu-sort-columns-track"),
        Field::Title => tr!("menu-sort-columns-title"),
        Field::Artist => tr!("menu-sort-columns-artist"),
        Field::Album => tr!("menu-sort-columns-album"),
        _ => tr!("menu-sort-columns-length"),
    }
}

fn picture_sort_columns() -> [String; 2] {
    [
        tr!("menu-sort-columns-taken"),
        tr!("menu-sort-columns-dimensions"),
    ]
}

fn bin_sort_columns() -> Vec<String> {
    vec![
        tr!("menu-bin-sort-columns-name"),
        tr!("menu-bin-sort-columns-original-location"),
        tr!("menu-bin-sort-columns-date-deleted"),
        tr!("menu-bin-sort-columns-size"),
        tr!("menu-bin-sort-columns-type"),
        tr!("menu-bin-sort-columns-modified"),
    ]
}

/// New: a folder, a text document and a compressed folder go into a zip shown too (`into_zip`);
/// a shortcut and the templates only into a folder that takes writes.
fn new_menu(state: &MenuState) -> Menu {
    let writable = !state.read_only;
    let makes = writable || state.into_zip;
    let mut m = Menu::default();
    m.row(
        keyed(tr!("menu-new-folder"), makes, Command::NewFolder),
        Command::NewFolder,
    );
    m.row(
        row(tr!("menu-new-shortcut"), writable),
        Command::NewShortcut,
    );
    m.sep();
    m.row(
        row(tr!("menu-new-text-document"), makes),
        Command::NewTextDocument,
    );
    for t in &state.templates {
        let label = escape_mnemonic(&t.label);
        m.row(row(&label, writable), Command::NewFrom(t.path.clone()));
    }
    m.row(
        row(tr!("menu-new-compressed-folder"), makes),
        Command::NewCompressedFolder,
    );
    for (item, icon) in m.items_mut().iter_mut().zip(&state.new_icons) {
        if let (MenuItem::Entry { icon: worn, .. }, Some(icon)) = (item, icon) {
            *worn = Some(icon.clone());
        }
    }
    m
}

/// View > Toolbars. Links has nothing behind it and stays greyed, as do
/// the two rows below the separator.
fn toolbars_menu(state: &MenuState) -> Menu {
    let mut m = Menu::default();
    m.row(
        check(
            tr!("menu-toolbars-standard-buttons"),
            true,
            state.toolbars[0],
        ),
        Command::ToggleToolbar(0),
    );
    m.row(
        check(tr!("menu-toolbars-address-bar"), true, state.toolbars[1]),
        Command::ToggleToolbar(1),
    );
    m.row(
        check(tr!("menu-toolbars-links"), false, state.toolbars[2]),
        Command::Nothing,
    );
    m.sep();
    m.row(
        check(tr!("menu-toolbars-lock-the-toolbars"), false, false),
        Command::Nothing,
    );
    m.row(row(tr!("menu-toolbars-customize"), false), Command::Nothing);
    m
}

/// The glyph a row wears for a command no theme icon stands for, at the menu's icon size; none
/// where the menu draws without them.
pub type Glyphs<'a> = &'a dyn Fn(CmdGlyph) -> Option<Canvas>;

pub fn no_glyphs(_: CmdGlyph) -> Option<Canvas> {
    None
}

/// Layout's panes under Glass, View's and Organize's. A pane's row wears its glyph while
/// the pane is hidden and the check while it shows.
fn layout_menu(state: &MenuState, glyph: Glyphs) -> Menu {
    let mut layout = Menu::default();
    for (label, part, on, g) in [
        (
            tr!("organize-menu-bar"),
            LayoutPart::MenuBar,
            state.layout[0],
            None,
        ),
        (
            tr!("organize-details-pane"),
            LayoutPart::DetailsPane,
            state.layout[1],
            Some(CmdGlyph::DetailsPane),
        ),
        (
            tr!("organize-preview-pane"),
            LayoutPart::PreviewPane,
            state.layout[2],
            Some(CmdGlyph::PreviewPane),
        ),
        (
            tr!("organize-navigation-pane"),
            LayoutPart::NavPane,
            state.layout[3],
            Some(CmdGlyph::NavPane),
        ),
    ] {
        let icon = g.filter(|_| !on).and_then(glyph);
        layout.row(
            with_icon(check(label, true, on), icon),
            Command::ToggleLayout(part),
        );
    }
    layout
}

/// View > Explorer Bar: Folders. Favorites, History and the Tip of the
/// Day have no counterpart.
fn explorer_bar_menu(state: &MenuState) -> Menu {
    let mut m = Menu::default();
    m.row(
        spelled(tr!("menu-explorer-bar-favorites"), false, "Ctrl+I"),
        Command::Nothing,
    );
    m.row(
        row(tr!("menu-explorer-bar-history"), false),
        Command::Nothing,
    );
    m.row(
        check(tr!("menu-explorer-bar-folders"), true, state.folders),
        Command::ToggleFolders,
    );
    m.sep();
    m.row(
        row(tr!("menu-explorer-bar-tip-of-the-day"), false),
        Command::Nothing,
    );
    m
}

/// View's and the background menu's Arrange Icons By: the sort columns
/// as one radio group, then Show in Groups and the two grid rows, drawn greyed.
fn arrange_menu(state: &MenuState) -> Menu {
    let mut m = Menu::default();
    let mut labels = if state.bin.is_some() {
        bin_sort_columns()
    } else {
        let songs = state.songs.iter().map(|&f| song_sort_column(f));
        sort_columns().into_iter().chain(songs).collect()
    };
    if state.pictures {
        labels.extend(picture_sort_columns());
    }
    for (i, label) in labels.iter().enumerate() {
        match state.sort_cols.get(i).copied().unwrap_or(Some(i)) {
            Some(col) => m.row(bullet(label, state.sort.0 == col), Command::Sort(col)),
            None => m.row(bullet(label, false).enabled(false), Command::Nothing),
        }
    }
    m.sep();
    let (on, live) = state.groups;
    m.row(
        check(tr!("menu-arrange-show-in-groups"), live, on),
        Command::ShowInGroups,
    );
    m.row(
        check(tr!("menu-arrange-auto-arrange"), false, false),
        Command::Nothing,
    );
    m.row(
        row(tr!("menu-arrange-align-to-grid"), false),
        Command::Nothing,
    );
    m
}

fn go_to_menu(state: &MenuState) -> Menu {
    let mut m = Menu::default();
    m.row(
        spelled(tr!("menu-go-to-back"), state.can_back, "Alt+Left"),
        Command::Back,
    );
    m.row(
        spelled(tr!("menu-go-to-forward"), state.can_forward, "Alt+Right"),
        Command::Forward,
    );
    m.row(row(tr!("menu-go-to-up-one-level"), true), Command::Up);
    m.sep();
    m.row(row(tr!("menu-go-to-home-page"), false), Command::Nothing);
    m.sep();
    m.row(
        row(tr!("menu-go-to-documents"), true),
        Command::GoTo(Place::Documents),
    );
    m.row(
        row(tr!("menu-go-to-home"), true),
        Command::GoTo(Place::Home),
    );
    m.row(
        row(tr!("menu-go-to-computer"), true),
        Command::GoTo(Place::Computer),
    );
    m.row(
        row(tr!("menu-go-to-network"), true),
        Command::GoTo(Place::network()),
    );
    m
}

/// The modes as one radio group: the View menu's own rows are flat,
/// the background menu's View submenu and the Views drop are this.
fn modes_menu(mode: Mode) -> Menu {
    let mut m = Menu::default();
    for (label, want) in modes() {
        m.row(bullet(label, mode == want), Command::Mode(want));
    }
    m
}

/// The item menu's Open With: the programs registered for the file, then
/// the chooser.
fn open_with_menu(open_with: &[(String, Option<Canvas>)]) -> Menu {
    let mut m = Menu::default();
    for (i, (name, icon)) in open_with.iter().enumerate() {
        m.row(
            with_icon(MenuItem::entry(name.as_str()), icon.clone()),
            Command::OpenWith(i),
        );
    }
    if !open_with.is_empty() {
        m.sep();
    }
    m.row(
        row(tr!("menu-open-with-choose-program"), true),
        Command::ChooseProgram,
    );
    m
}

/// Send To: one row per target with its icon, greyed where nothing is
/// behind it (Desktop without a desktop folder), row `i` running `cmd(i)`.
fn send_to_menu(send_to: &[(String, bool, Option<Canvas>)], cmd: fn(usize) -> Command) -> Menu {
    let mut m = Menu::default();
    for (i, (name, enabled, icon)) in send_to.iter().enumerate() {
        m.row(
            with_icon(
                MenuItem::entry(name.as_str()).enabled(*enabled),
                icon.clone(),
            ),
            cmd(i),
        );
    }
    m
}

fn eject_row(m: &mut Menu, state: &MenuState) {
    let label = reprisefs::itemmenu::eject_label(state.share);
    m.row(row(label, true), Command::Eject);
}

/// Sort into Folders in a menu of the folder shown, on several picked files, else on all of them.
fn sort_photos_row(m: &mut Menu, state: &MenuState) {
    m.row(
        row(tr!("menu-sort-files"), !state.read_only),
        Command::SortPhotosHere,
    );
}

/// The six menus of the bar with their commands, greyed and checked for
/// `state`. [`menu_bar`] draws them and [`command_for`] resolves a row.
pub(crate) fn bar_menus(state: &MenuState) -> Vec<(String, Menu)> {
    let sel = state.selection > 0;
    let files = state.selection > state.shell_rows;
    let rows = FileRows::of(state);

    let mut file = Menu::default();
    let head = (state.item.as_ref()).filter(|_| files && state.bin.is_none() && !state.archive);
    if let Some(item) = head {
        item_head(&mut file, state, item);
        file.sep();
    }
    match state.bin {
        Some(_) if sel => file.row(row(tr!("menu-bar-restore"), true), Command::Restore),
        Some(n) => file.row(
            row(tr!("menu-bar-empty-recycle-bin"), n > 0),
            Command::EmptyRecycleBin,
        ),
        None => file.sub(
            row(tr!("menu-bar-new"), !state.read_only || state.into_zip),
            new_menu(state),
        ),
    }
    file.sep();
    if state.archive {
        file.row(row(tr!("menu-bar-extract-all"), true), Command::ExtractAll);
        file.sep();
    }
    if state.eject && head.is_none() {
        eject_row(&mut file, state);
        file.sep();
    }
    file.row(
        row(tr!("menu-bar-create-shortcut"), rows.shortcut),
        rows.run(Command::CreateShortcut),
    );
    file.row(
        row(tr!("menu-bar-delete"), rows.delete),
        rows.run(Command::Delete { erase: rows.erase }),
    );
    file.row(
        row(tr!("menu-bar-rename"), rows.rename),
        rows.run(Command::Rename),
    );
    file.row(
        row(tr!("menu-bar-properties"), rows.properties),
        rows.run(Command::Properties),
    );
    file.sep();
    file.row(
        row(tr!("menu-bar-connect-to-server"), state.can_connect),
        Command::ConnectToServer,
    );
    file.sep();
    file.row(
        keyed(tr!("menu-bar-new-window"), true, Command::NewWindow),
        Command::NewWindow,
    );
    file.row(row(tr!("menu-bar-close"), true), Command::Close);

    let mut edit = Menu::default();
    edit.row(undo_row(state), Command::Undo);
    edit.row(redo_row(state), Command::Redo);
    edit.sep();
    edit.row(
        keyed(tr!("menu-bar-cut"), rows.cut, Command::Cut),
        rows.run(Command::Cut),
    );
    edit.row(
        keyed(tr!("menu-bar-copy"), rows.copy, Command::Copy),
        rows.run(Command::Copy),
    );
    let pasteable = state.pasteable();
    edit.row(
        keyed(tr!("menu-bar-paste"), pasteable, Command::Paste),
        Command::Paste,
    );
    edit.row(
        row(
            tr!("menu-bar-paste-shortcut"),
            state.can_paste && !state.read_only,
        ),
        Command::PasteShortcut,
    );
    edit.sep();
    edit.row(
        row(tr!("menu-bar-copy-to-folder"), rows.copy_to),
        Command::CopyTo,
    );
    edit.row(
        row(tr!("menu-bar-move-to-folder"), rows.move_to),
        Command::MoveTo,
    );
    edit.sep();
    edit.row(
        keyed(tr!("menu-bar-select-all"), true, Command::SelectAll),
        Command::SelectAll,
    );
    edit.row(
        row(tr!("menu-bar-invert-selection"), true),
        Command::InvertSelection,
    );

    let mut view = Menu::default();
    if state.shell {
        view.sub(
            row(tr!("organize-layout"), true),
            layout_menu(state, &no_glyphs),
        );
    } else {
        view.sub(row(tr!("menu-bar-toolbars"), true), toolbars_menu(state));
        view.row(
            check(tr!("menu-bar-status-bar"), true, state.status_bar),
            Command::ToggleStatusBar,
        );
        view.sub(
            row(tr!("menu-bar-explorer-bar"), true),
            explorer_bar_menu(state),
        );
    }
    view.sep();
    for (label, mode) in modes() {
        view.row(bullet(label, state.mode == mode), Command::Mode(mode));
    }
    view.sep();
    view.sub(
        row(tr!("menu-bar-arrange-icons-by"), true),
        arrange_menu(state),
    );
    view.row(
        keyed(tr!("menu-bar-hidden-items"), true, Command::ToggleHidden).checked(state.hidden),
        Command::ToggleHidden,
    );
    view.sep();
    view.row(
        row(tr!("menu-bar-choose-details"), state.choose_details),
        Command::ChooseDetails,
    );
    view.sub(row(tr!("menu-bar-go-to"), true), go_to_menu(state));
    view.row(row(tr!("menu-bar-refresh"), true), Command::Refresh);

    let mut favorites = Menu::default();
    favorites.row(
        row(tr!("menu-bar-add-to-favorites"), state.can_add_favorite),
        Command::AddFavorite,
    );
    favorites.row(
        row(tr!("menu-bar-organize-favorites"), true),
        Command::OrganizeFavorites,
    );
    if !state.favorites.is_empty() {
        favorites.sep();
    }
    for f in &state.favorites {
        let item = MenuItem::entry(f.label.as_str()).enabled(f.go.is_some());
        let [folder, server] = &state.favorite_icons;
        let icon = match f.icon {
            RowIcon::Folder => folder.clone(),
            RowIcon::Server => server.clone(),
            RowIcon::Special(name) => (state.special_icons.iter())
                .find(|(n, _)| *n == name)
                .map_or_else(|| folder.clone(), |(_, c)| c.clone()),
        };
        favorites.row(
            with_icon(item, icon),
            f.go.clone().unwrap_or(Command::Nothing),
        );
    }

    let mut tools = Menu::default();
    tools.row(row(tr!("menu-bar-synchronize"), false), Command::Nothing);
    tools.sep();
    if state.sort_files_here {
        sort_photos_row(&mut tools, state);
        tools.sep();
    }
    tools.row(
        row(tr!("menu-bar-folder-options"), true),
        Command::FolderOptions,
    );

    let mut help = Menu::default();
    // There is no help viewer: the row is drawn and does nothing.
    help.row(
        row(tr!("menu-bar-help-and-support"), true),
        Command::Nothing,
    );
    help.sep();
    help.row(row(tr!("menu-bar-about-explorer"), true), Command::About);

    vec![
        (tr!("menu-bar-file"), file),
        (tr!("menu-bar-edit"), edit),
        (tr!("menu-bar-view"), view),
        (tr!("menu-bar-favorites"), favorites),
        (tr!("menu-bar-tools"), tools),
        (tr!("menu-bar-help"), help),
    ]
}

pub fn menu_bar(state: &MenuState) -> Bar {
    let mut bar = Bar::with_trees(
        bar_menus(state)
            .iter()
            .map(|(title, menu)| (title.as_str(), menu.tree()))
            .collect(),
    );
    bar.banded = true;
    bar
}

pub fn command_for(title: usize, path: &[usize], state: &MenuState) -> Command {
    match bar_menus(state).get(title) {
        Some((_, menu)) => menu.command(path),
        None => Command::Nothing,
    }
}

/// The command bar's Organize: the Edit and File rows a selection takes, Layout's three panes and
/// the folder options, greyed for `state` as the menu bar's are. Cut, Copy, Paste, Layout and
/// Delete wear their glyphs.
pub fn organize_menu(state: &MenuState, glyph: Glyphs) -> Menu {
    let rows = FileRows::of(state);
    let pasteable = state.pasteable();
    let worn = |item: MenuItem, g: CmdGlyph| with_icon(item, glyph(g));
    let mut m = Menu::default();
    m.row(
        worn(
            keyed(tr!("menu-bar-cut"), rows.cut, Command::Cut),
            CmdGlyph::Cut,
        ),
        rows.run(Command::Cut),
    );
    m.row(
        worn(
            keyed(tr!("menu-bar-copy"), rows.copy, Command::Copy),
            CmdGlyph::Copy,
        ),
        rows.run(Command::Copy),
    );
    m.row(
        worn(
            keyed(tr!("menu-bar-paste"), pasteable, Command::Paste),
            CmdGlyph::Paste,
        ),
        Command::Paste,
    );
    m.row(undo_row(state), Command::Undo);
    m.row(redo_row(state), Command::Redo);
    m.sep();
    m.row(
        keyed(tr!("menu-bar-select-all"), true, Command::SelectAll),
        Command::SelectAll,
    );
    m.sep();
    m.sub(
        worn(row(tr!("organize-layout"), true), CmdGlyph::Layout),
        layout_menu(state, glyph),
    );
    if state.sort_files_here {
        sort_photos_row(&mut m, state);
    }
    m.row(
        row(tr!("organize-folder-and-search-options"), true),
        Command::FolderOptions,
    );
    m.sep();
    m.row(
        worn(row(tr!("menu-bar-delete"), rows.delete), CmdGlyph::Delete),
        rows.run(Command::Delete { erase: rows.erase }),
    );
    m.row(
        row(tr!("menu-bar-rename"), rows.rename),
        rows.run(Command::Rename),
    );
    m.row(
        row(tr!("menu-bar-properties"), rows.properties),
        rows.run(Command::Properties),
    );
    m.sep();
    m.row(row(tr!("organize-close"), true), Command::Close);
    m
}

/// The command bar's Open drop: the item menu's Open With rows.
pub fn open_with_items(open_with: &[(String, Option<Canvas>)]) -> Menu {
    open_with_menu(open_with)
}

/// The Views drop: the modes as one radio group, each row wearing its mode's glyph, the current
/// one's in the check's box.
pub fn views_menu(mode: Mode, glyph: Glyphs) -> Menu {
    let mut m = modes_menu(mode);
    m.wear_icons(&mut |cmd| match cmd {
        Command::Mode(want) => Some(glyph(mode_glyph(*want))),
        _ => None,
    });
    m
}

fn mode_glyph(mode: Mode) -> CmdGlyph {
    match mode {
        Mode::LargeThumbnails => CmdGlyph::LargeThumbnails,
        Mode::Thumbnails => CmdGlyph::Thumbnails,
        Mode::Tiles => CmdGlyph::Tiles,
        Mode::Icons => CmdGlyph::Icons,
        Mode::List => CmdGlyph::List,
        Mode::Details => CmdGlyph::Details,
    }
}

/// What an entry in the view is, for its right-click menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ItemKind {
    Folder,
    File,
    /// An executable script, whose menu runs it as its default ([`ScriptOpen`]) says.
    Script(ScriptOpen),
    /// A trusted program launcher (`reprisefs::apps::Shortcut::App`), and whether its command
    /// takes files.
    Launcher {
        takes_files: bool,
    },
}

impl ItemKind {
    pub(crate) fn is_file(self) -> bool {
        matches!(self, ItemKind::File | ItemKind::Script(_))
    }
}

/// The right-click menu of an entry in the view: the shared rows of [`itemmenu`], from what
/// `state` and `kind` say of the item, each row's verb turned into its [`Command`].
pub fn item_menu(
    state: &MenuState,
    kind: ItemKind,
    open_with: &[(String, Option<Canvas>)],
    send_to: &[(String, bool, Option<Canvas>)],
) -> Menu {
    if state.bin.is_some() {
        return bin_item_menu(!state.sheetless);
    }
    if state.archive {
        return archive_item_menu(state.extract_entries.as_deref(), state.into_zip);
    }
    let mut m = Menu::default();
    let facts = itemmenu::Facts {
        send_to: !send_to.is_empty(),
        ..item_facts(state, kind)
    };
    push_item_rows(&mut m, itemmenu::rows(&facts), open_with, send_to);
    m
}

/// File's head for a selection: the item menu's rows down to Copy as Path, less Cut, Copy and
/// Paste, which Edit holds. The rows below them are File's own.
fn item_head(m: &mut Menu, state: &MenuState, item: &ItemRows) {
    let facts = itemmenu::Facts {
        send_to: !item.send_to.is_empty(),
        ..item_facts(state, item.kind)
    };
    let mut rows: Vec<_> = (itemmenu::rows(&facts).into_iter())
        .take_while(|(_, verb)| *verb != Some(Verb::CreateShortcut))
        .filter(|(_, verb)| !matches!(verb, Some(Verb::Cut | Verb::Copy | Verb::Paste)))
        .collect();
    rows.dedup_by(|a, b| a.1.is_none() && b.1.is_none());
    while rows.last().is_some_and(|(_, verb)| verb.is_none()) {
        rows.pop();
    }
    push_item_rows(m, rows, &item.open_with, &item.send_to);
}

fn push_item_rows(
    m: &mut Menu,
    rows: Vec<(MenuItem, Option<Verb>)>,
    open_with: &[(String, Option<Canvas>)],
    send_to: &[(String, bool, Option<Canvas>)],
) {
    for (item, verb) in rows {
        let Some(verb) = verb else {
            m.sep();
            continue;
        };
        match verb {
            Verb::OpenWith => m.sub(item, open_with_menu(open_with)),
            Verb::SendTo => m.sub(item, send_to_menu(send_to, Command::SendTo)),
            verb => m.row(item, item_command(verb)),
        }
    }
}

/// What the item menu needs of `state` for an item of `kind`.
fn item_facts(state: &MenuState, kind: ItemKind) -> itemmenu::Facts {
    let writable = !state.read_only;
    let paste = match kind {
        ItemKind::Folder => Some((state.can_paste || state.can_paste_image) && writable),
        ItemKind::Launcher { takes_files } => Some(state.can_paste && takes_files),
        ItemKind::File if state.paste_into_zip => Some(state.can_paste && writable),
        ItemKind::File | ItemKind::Script(_) => None,
    };
    itemmenu::Facts {
        kind: match kind {
            ItemKind::Folder => itemmenu::Kind::Folder,
            ItemKind::File => itemmenu::Kind::File,
            ItemKind::Script(open) => itemmenu::Kind::Script(open),
            ItemKind::Launcher { .. } => itemmenu::Kind::Launcher,
        },
        in_set: state.selection > 1,
        writable,
        tabs: true,
        terminal: writable,
        disk_usage: !state.no_usage,
        pinned: state.pinned,
        disk_image: state.disk_image,
        play: state.play,
        enqueue: state.enqueue,
        print: state.print,
        edit: state.edit,
        rotate: state.rotate && kind == ItemKind::File,
        sort_photos: state.sort_photos,
        background: state.background,
        extract: state.extract.clone().filter(|_| kind == ItemKind::File),
        zip_password: state.zip_password.filter(|_| kind == ItemKind::File),
        allow_launching: state.allow_launching,
        start_menu: state.start_menu,
        compress: state.compress.clone(),
        no_bsdtar: state.no_bsdtar,
        cannot_extract: state.cannot_extract,
        send_to: true,
        eject: state.eject.then_some(state.share),
        paste,
        copy_as_path: state.local_paths,
        copy: !state.no_copy,
        relabel: state.relabel,
        properties: !state.sheetless,
    }
}

/// The Explorer command an item menu row's `verb` runs.
fn item_command(verb: Verb) -> Command {
    use reprisefs::extract::ExtractAt;
    match verb {
        Verb::Open => Command::Open,
        Verb::Run(open) => Command::Run(open),
        Verb::Mount => Command::MountImage,
        Verb::OpenInNewTab => Command::OpenInNewTab,
        Verb::OpenInNewWindow => Command::OpenInNewWindow,
        Verb::Explore => Command::Explore,
        Verb::OpenTerminal => Command::OpenTerminal,
        Verb::Pin(pin) => Command::Pin(pin),
        Verb::DiskUsage => Command::DiskUsage,
        Verb::Sharing | Verb::RunAs | Verb::OpenWith | Verb::SendTo => Command::Nothing,
        Verb::Play => Command::PlaySelection,
        Verb::Enqueue => Command::AddToPlaylist,
        Verb::Print => Command::Print,
        Verb::Edit => Command::Edit,
        Verb::EditText => Command::EditText,
        Verb::Rotate(cw) => Command::Rotate(cw),
        Verb::SortPhotos => Command::SortPhotos,
        Verb::Background => Command::SetBackground,
        Verb::Extract(ExtractAt::All) => Command::ExtractAll,
        Verb::Extract(ExtractAt::Here) => Command::Extract { here: true },
        Verb::Extract(ExtractAt::Folder) => Command::Extract { here: false },
        Verb::ZipPassword(rekey) => Command::Password(rekey),
        Verb::AllowLaunching => Command::Open,
        Verb::StartMenu(add) => Command::StartMenu(add),
        Verb::Compress => Command::Compress,
        Verb::Eject => Command::Eject,
        Verb::Cut => Command::Cut,
        Verb::Copy => Command::Copy,
        Verb::Paste => Command::PasteOnItem,
        Verb::CopyAsPath => Command::CopyAsPath,
        Verb::CreateShortcut => Command::CreateShortcut,
        Verb::Delete => Command::Delete { erase: false },
        Verb::Rename => Command::Rename,
        Verb::Properties => Command::Properties,
    }
}

/// Whether Properties on a Desktop row for `place` shows a sheet: Computer and Network have none.
pub fn row_has_sheet(place: &Place) -> bool {
    matches!(place, Place::Documents | Place::Home | Place::RecycleBin)
}

/// The right-click menu of a Desktop row standing for `place`: it opens, and Properties shows the
/// place's own sheet where it has one, as the Folders tree's menu does.
pub fn shell_row_menu(place: &Place) -> Menu {
    let sheet = row_has_sheet(place);
    let mut m = Menu::default();
    m.row(bold(tr!("menu-shell-row-open"), true), Command::Open);
    m.row(
        row(tr!("menu-shell-row-open-in-new-tab"), true),
        Command::OpenInNewTab,
    );
    m.row(
        row(tr!("menu-shell-row-open-in-new-window"), true),
        Command::OpenInNewWindow,
    );
    m.row(row(tr!("menu-shell-row-explore"), true), Command::Explore);
    m.sep();
    m.row(
        row(tr!("menu-shell-row-properties"), sheet),
        Command::Properties,
    );
    m
}

/// An entry of a compressed folder opens (a file as a read-only copy) or copies out, the
/// selection extracts to the folder `extracts` names (greyed without one), or the whole archive
/// extracts; in a zip that takes files (`writes`) it is also deleted or renamed.
fn archive_item_menu(extracts: Option<&str>, writes: bool) -> Menu {
    let mut m = Menu::default();
    m.row(bold(tr!("menu-item-open"), true), Command::Open);
    m.sep();
    m.row(row(tr!("menu-item-copy"), true), Command::Copy);
    m.sep();
    let extract = match extracts {
        Some(to) => tr!("menu-item-extract-to", folder = escape_mnemonic(to)),
        None => tr!("menu-item-extract"),
    };
    m.row(row(extract, extracts.is_some()), Command::ExtractEntries);
    m.row(row(tr!("menu-item-extract-all"), true), Command::ExtractAll);
    if writes {
        m.sep();
        m.row(
            row(tr!("menu-item-delete"), true),
            Command::Delete { erase: false },
        );
        m.row(row(tr!("menu-item-rename"), true), Command::Rename);
    }
    m
}

/// The right-click menu of an item in the Recycle Bin: Restore, Cut, Copy as Path (greyed),
/// Delete for good, then Properties as the default row, greyed without a `sheet`.
fn bin_item_menu(sheet: bool) -> Menu {
    let mut m = Menu::default();
    m.row(row(tr!("menu-bin-item-restore"), true), Command::Restore);
    m.sep();
    m.row(row(tr!("menu-bin-item-cut"), true), Command::Cut);
    m.row(
        row(tr!("menu-bin-item-copy-as-path"), false),
        Command::Nothing,
    );
    m.sep();
    m.row(
        row(tr!("menu-bin-item-delete"), true),
        Command::Delete { erase: true },
    );
    m.sep();
    m.row(
        bold(tr!("menu-bin-item-properties"), sheet),
        Command::Properties,
    );
    m
}

/// A Details column title's menu ([`headermenu::header_menu`]), More... live with `choose` (a
/// folder's columns).
pub fn header_menu(rows: &[HeaderRow<Field>], col: usize, choose: bool) -> Menu {
    let mut m = Menu::default();
    for (item, act) in headermenu::header_menu(rows, col, choose) {
        let cmd = match act {
            Some(HeaderAct::Toggle(f)) => Command::ToggleColumn(f),
            Some(HeaderAct::Fit(c)) => Command::FitColumn(c),
            Some(HeaderAct::FitAll) => Command::FitAllColumns,
            Some(HeaderAct::More) => Command::ChooseDetails,
            None => Command::Nothing,
        };
        m.row(item, cmd);
    }
    m
}

pub fn background_menu(state: &MenuState) -> Menu {
    let writable = !state.read_only;
    let pasteable = state.pasteable();
    let mut m = Menu::default();
    if state.archive {
        m.row(
            row(tr!("menu-background-extract-all"), true),
            Command::ExtractAll,
        );
        m.sep();
    }
    m.sub(
        row(tr!("menu-background-view"), true),
        modes_menu(state.mode),
    );
    m.sep();
    m.sub(
        row(tr!("menu-background-arrange-icons-by"), true),
        arrange_menu(state),
    );
    m.row(row(tr!("menu-background-refresh"), true), Command::Refresh);
    if writable {
        m.row(row(terminal(), true), Command::OpenTerminalHere);
    }
    if state.sort_photos_here {
        sort_photos_row(&mut m, state);
    }
    m.sep();
    m.row(
        row(
            tr!("menu-background-customize-this-folder"),
            state.customize,
        ),
        Command::Customize,
    );
    m.sep();
    m.row(row(tr!("menu-background-paste"), pasteable), Command::Paste);
    m.row(
        row(
            tr!("menu-background-paste-shortcut"),
            state.can_paste && writable,
        ),
        Command::PasteShortcut,
    );
    m.row(undo_row(state), Command::Undo);
    if state.can_redo.is_some() {
        m.row(redo_row(state), Command::Redo);
    }
    m.sep();
    m.sub(
        row(tr!("menu-background-new"), writable || state.into_zip),
        new_menu(state),
    );
    m.sep();
    // The background's Properties is the place's own sheet; the places with
    // no folder behind them have none, but for the Recycle Bin's.
    m.row(
        row(
            tr!("menu-background-properties"),
            !state.sheetless && (writable || state.bin.is_some()),
        ),
        Command::Properties,
    );
    m
}

/// Pin to Places, or Unpin from Places when `pinned`, each running `cmd` with whether it pins;
/// no row with `pinned` None.
fn pin_row(m: &mut Menu, pinned: Option<bool>, cmd: fn(bool) -> Command) {
    if let Some(pinned) = pinned {
        let label = reprisefs::itemmenu::pin_label(!pinned);
        m.row(row(label, true), cmd(!pinned));
    }
}

/// The rows a drive's tree node has beyond a place's.
#[derive(Clone, Copy, Debug, Default)]
pub struct DriveRows {
    pub disk_usage: bool,
    /// Eject, or with `true` a network share's Disconnect.
    pub eject: Option<bool>,
}

/// The right-click menu of a Folders tree node that is not a plain folder ([`tree_folder_menu`]):
/// its file rows are greyed, and Properties is live with `sheet`, for a place with one of its own.
pub fn tree_menu(
    expanded: bool,
    has_children: bool,
    sheet: bool,
    pinned: Option<bool>,
    drive: DriveRows,
) -> Menu {
    let mut m = Menu::default();
    m.row(
        bold(expand_label(expanded), has_children),
        Command::ToggleNode,
    );
    m.row(row(tr!("menu-tree-open"), true), Command::OpenNode);
    pin_row(&mut m, pinned, Command::NodePin);
    if drive.disk_usage {
        let label = reprisefs::itemmenu::disk_usage_label();
        m.row(row(label, true), Command::Node(Verb::DiskUsage));
    }
    m.sep();
    m.row(
        row(tr!("menu-tree-sharing-and-security"), false),
        Command::Nothing,
    );
    m.sub(
        row(tr!("menu-tree-send-to"), false),
        send_to_menu(&[], Command::NodeSendTo),
    );
    if let Some(share) = drive.eject {
        m.sep();
        let label = reprisefs::itemmenu::eject_label(share);
        m.row(row(label, true), Command::Node(Verb::Eject));
    }
    m.sep();
    m.row(row(tr!("menu-tree-cut"), false), Command::NodeCut);
    m.row(row(tr!("menu-tree-copy"), false), Command::NodeCopy);
    m.sep();
    m.row(
        row(tr!("menu-tree-delete"), false),
        Command::NodeDelete { erase: false },
    );
    m.row(row(tr!("menu-tree-rename"), false), Command::Nothing);
    m.sep();
    m.row(
        row(tr!("menu-tree-properties"), sheet),
        Command::NodeProperties,
    );
    m
}

/// A plain folder's tree menu: Expand or Collapse, then the file list's rows for it acting on the
/// node. Rename greys unless the node `renames`.
pub fn tree_folder_menu(
    expanded: bool,
    has_children: bool,
    renames: bool,
    state: &MenuState,
    send_to: &[(String, bool, Option<Canvas>)],
) -> Menu {
    let mut m = Menu::default();
    m.row(
        bold(expand_label(expanded), has_children),
        Command::ToggleNode,
    );
    let facts = itemmenu::Facts {
        send_to: !send_to.is_empty(),
        // A drive's node has [`tree_menu`].
        eject: None,
        play: false,
        enqueue: false,
        ..item_facts(state, ItemKind::Folder)
    };
    for (item, verb) in itemmenu::rows(&facts) {
        match verb {
            None => m.sep(),
            // The tree's Open already explores the node.
            Some(Verb::Explore) => {}
            Some(Verb::Open) => m.row(item.bold(false), Command::OpenNode),
            Some(Verb::OpenTerminal) => {
                let label = tr!("menu-tree-open-in-terminal");
                m.row(row(label, true), Command::Node(Verb::OpenTerminal));
            }
            Some(Verb::SendTo) => m.sub(item, send_to_menu(send_to, Command::NodeSendTo)),
            Some(Verb::Rename) => m.row(item.enabled(renames), Command::NodeRename),
            Some(verb) => m.row(item, node_command(verb)),
        }
    }
    m
}

fn expand_label(expanded: bool) -> String {
    match expanded {
        true => tr!("menu-tree-collapse"),
        false => tr!("menu-tree-expand"),
    }
}

/// The command a tree folder menu row's `verb` runs on the node.
fn node_command(verb: Verb) -> Command {
    match verb {
        Verb::Open | Verb::Explore => Command::OpenNode,
        Verb::Pin(pin) => Command::NodePin(pin),
        Verb::Cut => Command::NodeCut,
        Verb::Copy => Command::NodeCopy,
        Verb::Delete => Command::NodeDelete { erase: false },
        Verb::Properties => Command::NodeProperties,
        Verb::OpenInNewTab
        | Verb::OpenInNewWindow
        | Verb::OpenTerminal
        | Verb::DiskUsage
        | Verb::SortPhotos
        | Verb::Compress
        | Verb::Paste
        | Verb::CopyAsPath
        | Verb::CreateShortcut => Command::Node(verb),
        _ => Command::Nothing,
    }
}

/// The menu a drop that asks opens (the right button, or a shortcut drag) over
/// the folder it landed on: Copy Here, Move Here, Create Shortcuts Here, a
/// separator and Cancel. `default` is drawn bold; a row the dragging program's
/// `source` actions cannot settle is greyed.
pub fn drop_menu(default: DropOp, source: repriseapp::Actions) -> Menu {
    let item = |label: &str, op: DropOp, enabled: bool| {
        if op == default {
            bold(label, enabled)
        } else {
            row(label, enabled)
        }
    };
    let mut m = Menu::default();
    m.row(
        item(&tr!("menu-drop-copy-here"), DropOp::Copy, source.copy),
        Command::Drop(DropOp::Copy),
    );
    m.row(
        item(&tr!("menu-drop-move-here"), DropOp::Move, source.move_),
        Command::Drop(DropOp::Move),
    );
    m.row(
        item(
            &tr!("menu-drop-create-shortcuts-here"),
            DropOp::Shortcut,
            source.copy || source.move_,
        ),
        Command::Drop(DropOp::Shortcut),
    );
    m.sep();
    m.row(row(tr!("menu-drop-cancel"), true), Command::DropCancel);
    m
}

#[cfg(test)]
#[path = "menus_tests.rs"]
mod tests;
