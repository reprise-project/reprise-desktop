//! Every input (menu bar, context menus, toolbar, task pane, keys) resolves to a [`Command`]; [`Explorer::run`] is the only place that acts on one.

use crate::fileops::New;
use crate::place::Place;
use crate::{Explorer, Focus};
use repriseapp::{Ctx, Reply};
use reprisefs::itemmenu::Verb;
use reprisefs::pins::Target;
use reprisekit::controls::accel::Accel;
use reprisekit::controls::hotkey::Mods;
use reprisekit::controls::menu::{MenuItem, MenuTree};
use reprisekit::controls::shellview::{Field, Mode};
use reprisekit::raster::Canvas;
use reprisekit::textedit::keysym::{self, F2, F5, MENU};

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Open,
    /// Run or Run in terminal on a script, standing in for Open.
    Run(reprisefs::program::ScriptOpen),
    OpenWith(usize),
    ChooseProgram,
    /// The selected files printed ([`Explorer::print_selected`]).
    Print,
    /// The selected files in their editor: Paint for a picture it saves, else the text editor.
    Edit,
    /// The selected shortcuts' own text in Notepad.
    EditText,
    /// Rotate Clockwise (true) or Counterclockwise on the selected pictures.
    Rotate(bool),
    /// Sort into Folders by Date Taken on the photos or the folder picked.
    SortPhotos,
    /// Sort into Folders by Date Taken on the photos picked in the folder shown, else on all of
    /// its own.
    SortPhotosHere,
    /// Set as Desktop Background on the selected picture.
    SetBackground,
    /// Add to Start Menu (true) or Remove from Start Menu.
    StartMenu(bool),
    /// The Image Viewer's slideshow of the place's pictures, from the first shown.
    SlideShow,
    /// A music or videos folder's files in the default player, by name ([`Explorer::play_all`]).
    PlayAll,
    /// The picked songs or videos in the default player ([`Explorer::play_selection`]).
    PlaySelection,
    /// The picked songs or videos added to the default player's playlist
    /// ([`Explorer::add_to_playlist`]).
    AddToPlaylist,
    Explore,
    /// The terminal in the selected folder, or in the place shown (`OpenTerminalHere`).
    OpenTerminal,
    OpenTerminalHere,
    /// Pin to Places (true) or Unpin from Places on the selected folder.
    Pin(bool),
    /// Disk Usage on the selected folder or drive.
    DiskUsage,
    Eject,
    MountImage,
    /// File > Connect to Server...
    ConnectToServer,
    /// Favorites > Add to Favorites...: the place shown, under a name asked for.
    AddFavorite,
    OrganizeFavorites,
    Cut,
    Copy,
    /// Ctrl+Shift+C: the selected items' full paths as text ([`reprisefs::ops::shell_paths`]).
    CopyAsPath,
    Paste,
    PasteShortcut,
    /// Paste on the item menu's entry: into a folder, or a launcher opens the clipboard's files.
    PasteOnItem,
    Delete {
        erase: bool,
    },
    Rename,
    NewFolder,
    EmptyRecycleBin,
    Restore,
    NewTextDocument,
    NewCompressedFolder,
    NewShortcut,
    /// New > a template: a copy of this file from the Templates folder.
    NewFrom(std::path::PathBuf),
    CreateShortcut,
    SendTo(usize),
    /// Send To > Mail Recipient on the selection, the task pane's E-mail row.
    Mail,
    /// Extract Here (`here`) or Extract to on the selected archives.
    Extract {
        here: bool,
    },
    /// Extract All...: the selected archives, or the compressed folder shown, into a folder picked.
    ExtractAll,
    /// Extract in a compressed folder: the selected entries into the folder holding the archive.
    ExtractEntries,
    /// Add a Password..., Remove Password... or Change Password...: the one selected zip written
    /// again with its new password or none.
    Password(reprisefs::zipwrite::Rekey),
    /// Into a new zip beside the selected items.
    Compress,
    MoveTo,
    CopyTo,
    Drop(reprisefs::ops::DropOp),
    DropCancel,
    Properties,
    /// The shown folder's sheet, opened on its Customize page.
    Customize,
    Undo,
    Redo,
    SelectAll,
    InvertSelection,
    Close,
    Back,
    Forward,
    Up,
    Go(usize),
    GoForward(usize),
    Mode(Mode),
    /// Sort by a Details column, flipping the direction when it is
    /// already the sort column.
    Sort(usize),
    /// A Details column, or every one, as wide as its title and cells need.
    FitColumn(usize),
    FitAllColumns,
    /// Shows or hides a folder's Details column.
    ToggleColumn(Field),
    /// View > Choose Details... and the header menu's More...
    ChooseDetails,
    /// Arrange Icons By > Show in Groups.
    ShowInGroups,
    ToggleFolders,
    ToggleStatusBar,
    /// Organize > Layout under Glass: the menu bar kept shown, the details pane, the navigation
    /// pane.
    ToggleLayout(LayoutPart),
    /// View > Hidden Items and Ctrl+H.
    ToggleHidden,
    FolderOptions,
    /// 0 Standard Buttons, 1 Address Bar, 2 Links.
    ToggleToolbar(usize),
    ToggleNode,
    /// Go to the selected node of the Folders tree: the tree menu's
    /// Open, which acts on the node, not the view's selection.
    OpenNode,
    /// The tree menu's Cut, Copy, Delete and Properties: the node's own
    /// folder, never the view's selection.
    NodeCut,
    NodeCopy,
    /// `erase`: Shift+Delete, which deletes the folder for good.
    NodeDelete {
        erase: bool,
    },
    NodeProperties,
    /// The tree menu's Pin to Places (true) or Unpin from Places on the node's folder.
    NodePin(bool),
    /// The tree menu's Rename, and F2 with the tree focused: the node's rename box.
    NodeRename,
    /// A row of the tree menu of a plain folder on the node's folder: Open in New Tab, Disk
    /// Usage, Compress to, Paste, Copy as Path or Create Shortcut.
    Node(Verb),
    /// The tree menu's Send To row `i` on the node's folder.
    NodeSendTo(usize),
    Refresh,
    GoTo(Place),
    Navigate(String),
    AddressFocus,
    /// F4: the keyboard goes to the Address field with its list open.
    AddressDrop,
    /// Ctrl+F and F3: the keyboard goes to the toolbar's Search field.
    SearchFocus,
    ContextMenu,
    CloseBar,
    About,
    SystemInformation,
    Settings,
    /// Ctrl+T: the folder shown in a new tab.
    NewTab,
    /// File > New Window and Ctrl+N: the place shown in a window of its own.
    NewWindow,
    /// Ctrl+W: the open tab closes, the window with the last one.
    CloseTab,
    /// Ctrl+Tab, or Ctrl+Shift+Tab with `back`.
    NextTab {
        back: bool,
    },
    /// The selected folder in a tab behind the open one.
    OpenInNewTab,
    OpenInNewWindow,
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutPart {
    MenuBar,
    DetailsPane,
    PreviewPane,
    NavPane,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Menu {
    items: Vec<MenuItem>,
    cmds: Vec<Command>,
    subs: Vec<Option<Menu>>,
}

impl Menu {
    pub fn row(&mut self, item: MenuItem, cmd: Command) {
        self.items.push(item);
        self.cmds.push(cmd);
        self.subs.push(None);
    }

    pub fn sep(&mut self) {
        self.row(MenuItem::Separator, Command::Nothing);
    }

    pub fn sub(&mut self, item: MenuItem, child: Menu) {
        self.items.push(item);
        self.cmds.push(Command::Nothing);
        self.subs.push(Some(child));
    }

    pub fn tree(&self) -> MenuTree {
        let mut t = MenuTree::new();
        for (item, sub) in self.items.iter().zip(&self.subs) {
            match sub {
                Some(child) => t.push_sub(item.clone(), child.tree()),
                None => t.push(item.clone()),
            }
        }
        t
    }

    /// Each row `icon` answers for by its command wears the icon it gives.
    pub fn wear_icons(&mut self, icon: &mut dyn FnMut(&Command) -> Option<Option<Canvas>>) {
        for ((item, cmd), sub) in self.items.iter_mut().zip(&self.cmds).zip(&mut self.subs) {
            if let Some(sub) = sub {
                sub.wear_icons(icon);
            } else if let MenuItem::Entry { icon: worn, .. } = item
                && let Some(new) = icon(cmd)
            {
                *worn = new;
            }
        }
    }

    /// What the row at `path` does; `Nothing` for a separator, a submenu
    /// row or a path this menu does not have.
    pub fn command(&self, path: &[usize]) -> Command {
        match path.split_first() {
            Some((&row, [])) => self.cmds.get(row).cloned().unwrap_or(Command::Nothing),
            Some((&row, rest)) => match self.subs.get(row).and_then(|s| s.as_ref()) {
                Some(child) => child.command(rest),
                None => Command::Nothing,
            },
            None => Command::Nothing,
        }
    }

    pub fn items_mut(&mut self) -> &mut [MenuItem] {
        &mut self.items
    }

    pub fn items(&self) -> &[MenuItem] {
        &self.items
    }

    #[cfg(test)]
    pub fn at(&self, path: &[usize]) -> Option<&Menu> {
        match path.split_first() {
            None => Some(self),
            Some((&row, rest)) => self.subs.get(row)?.as_ref()?.at(rest),
        }
    }
}

const ALT_D: Accel = Accel {
    mods: Mods {
        logo: false,
        ctrl: false,
        alt: true,
        shift: false,
    },
    sym: 0x64,
};

/// The letter keys that run a command from anywhere in the window, and the shortcut text of
/// the menu rows they run.
pub const KEYS: &[(Accel, Command)] = &[
    (Accel::ctrl(0x78), Command::Cut),
    (Accel::ctrl(0x63), Command::Copy),
    (Accel::ctrl_shift(0x63), Command::CopyAsPath),
    (Accel::ctrl(0x76), Command::Paste),
    (Accel::ctrl(0x7a), Command::Undo),
    (Accel::ctrl(0x79), Command::Redo),
    (Accel::ctrl_shift(0x7a), Command::Redo),
    (Accel::ctrl(0x61), Command::SelectAll),
    // Shift is free on the other edit keys, as in a text box.
    (Accel::ctrl_shift(0x78), Command::Cut),
    (Accel::ctrl_shift(0x76), Command::Paste),
    (Accel::ctrl_shift(0x61), Command::SelectAll),
    (Accel::ctrl(0x66), Command::SearchFocus),
    (Accel::ctrl(0x65), Command::SearchFocus),
    (Accel::ctrl(0x6c), Command::AddressFocus),
    // No menu title answers to D, so the bar never wants Alt+D.
    (ALT_D, Command::AddressFocus),
    (Accel::ctrl(0x74), Command::NewTab),
    (Accel::ctrl(0x6e), Command::NewWindow),
    (Accel::ctrl_shift(0x6e), Command::NewFolder),
    (Accel::ctrl(0x77), Command::CloseTab),
    (Accel::ctrl(0x68), Command::ToggleHidden),
];

/// The command a key press means once the menu bar has passed on it and
/// no editable field has focus. `Nothing` leaves the key to the focused
/// control (the tree's arrows, the view's type-ahead).
pub fn command_for_key(sym: u32, ctrl: bool, shift: bool, alt: bool) -> Command {
    match sym {
        keysym::LEFT if alt => Command::Back,
        keysym::RIGHT if alt => Command::Forward,
        keysym::UP | keysym::KP_UP if alt => Command::Up,
        keysym::RETURN | keysym::KP_ENTER if alt => Command::Properties,
        // The Menu key is Shift+F10; a bare F10 activates the menu
        // bar instead and never reaches here.
        MENU => Command::ContextMenu,
        keysym::F10 if shift => Command::ContextMenu,
        keysym::BACKSPACE => Command::Up,
        F5 => Command::Refresh,
        F2 => Command::Rename,
        keysym::F3 => Command::SearchFocus,
        keysym::F4 if !alt && !ctrl => Command::AddressDrop,
        keysym::DELETE | keysym::KP_DELETE if !ctrl && !alt => Command::Delete { erase: shift },
        keysym::TAB | keysym::ISO_LEFT_TAB if ctrl && !alt => Command::NextTab {
            back: shift || sym == keysym::ISO_LEFT_TAB,
        },
        _ => {
            let held = Mods {
                logo: false,
                ctrl,
                alt,
                shift,
            };
            KEYS.iter()
                .find(|(a, _)| a.matches(held, sym))
                .map_or(Command::Nothing, |(_, cmd)| cmd.clone())
        }
    }
}

/// [`command_for_key`] with the focus taken into account: an editable
/// field owns the keys that edit text, so they must not also act on the
/// folder. The rename box owns *every* key: it swallows F2, Delete and
/// the rest until Enter or Escape closes it.
pub fn command_for_key_in(
    sym: u32,
    ctrl: bool,
    shift: bool,
    alt: bool,
    focus: Focus,
    renaming: bool,
) -> Command {
    if renaming {
        return Command::Nothing;
    }
    let cmd = command_for_key(sym, ctrl, shift, alt);
    // Alt+Up edits nothing, so it leaves a field for the parent as Alt+Left does for Back.
    let alt_up = alt && matches!(sym, keysym::UP | keysym::KP_UP);
    if matches!(focus, Focus::Address | Focus::Search) && !alt_up && !address_allows(&cmd) {
        return Command::Nothing;
    }
    cmd
}

/// A file command with the Folders tree focused: it acts on the focused node, never on the view's
/// selection. One with no node counterpart does nothing. Paste reaches the view only when the node
/// is the view's folder (`on_view`).
pub fn on_node(cmd: Command, on_view: bool) -> Command {
    match cmd {
        Command::Cut => Command::NodeCut,
        Command::Copy => Command::NodeCopy,
        Command::Delete { erase } => Command::NodeDelete { erase },
        Command::Properties => Command::NodeProperties,
        Command::Rename => Command::NodeRename,
        Command::CopyAsPath => Command::Node(Verb::CopyAsPath),
        Command::CreateShortcut => Command::Node(Verb::CreateShortcut),
        Command::CopyTo | Command::MoveTo => Command::Nothing,
        Command::Paste | Command::PasteShortcut if !on_view => Command::Nothing,
        cmd => cmd,
    }
}

/// What the Address and Search fields let past them. Everything else it either types
/// (a letter), edits with (Backspace, Delete, Ctrl+A/X/C/V/Z/Y) or has no
/// business with while the caret is in it (F2's rename).
fn address_allows(cmd: &Command) -> bool {
    matches!(
        cmd,
        Command::Back
            | Command::Forward
            | Command::Refresh
            | Command::AddressFocus
            | Command::AddressDrop
            | Command::SearchFocus
            | Command::Properties
            | Command::NewTab
            | Command::NewWindow
            | Command::CloseTab
            | Command::NextTab { .. }
            | Command::Nothing
    )
}

/// Disk Usage on folder `dir`.
pub(crate) fn disk_usage(dir: std::path::PathBuf) -> Reply {
    Reply {
        spawn: vec![vec!["reprise-diskusage".into(), dir.into()]],
        ..Reply::none()
    }
}

impl Explorer {
    /// Opens the picked folders `to` the tab or window asked for, a lone one with no folder yet in
    /// this tab ([`Explorer::open_unmounted`]).
    fn open_picked_folder(&mut self, to: crate::Follow, ctx: &mut Ctx) -> Reply {
        if self.sv.selection.len() > 1 {
            // One tab cannot show several.
            let to = match to {
                crate::Follow::Here => self.apart(),
                to => to,
            };
            return self.open_picked(to, true, ctx);
        }
        if let Some(reply) = self.open_unmounted(ctx) {
            return reply;
        }
        match self.selected_folder().cloned() {
            Some(it) => self.open_beside(&it, to, ctx),
            None => Reply::none(),
        }
    }

    /// Act on `cmd`. Everything that changes the model goes through here
    /// so the menus, the toolbar and the keys cannot drift apart.
    pub fn run(&mut self, cmd: Command, ctx: &mut Ctx) -> Reply {
        match cmd {
            Command::Nothing => Reply::none(),
            Command::Close => self.close(ctx),
            Command::NewTab => self.new_tab(ctx),
            Command::NewWindow => self.new_window(),
            Command::FitColumn(col) => match self.fit_column(col, ctx) {
                true => Reply::redraw(),
                false => Reply::none(),
            },
            Command::ToggleColumn(field) => match self.toggle_column(field) {
                true => {
                    self.read_song_cells(ctx);
                    Reply::redraw()
                }
                false => Reply::none(),
            },
            Command::ChooseDetails => self.choose_details(ctx),
            Command::FitAllColumns => {
                let fitted =
                    (0..self.sv.columns.len()).fold(false, |f, c| self.fit_column(c, ctx) | f);
                match fitted {
                    true => Reply::redraw(),
                    false => Reply::none(),
                }
            }
            Command::CloseTab => self.close_tab(self.tabs.strip.open, ctx),
            Command::NextTab { back } => self.cycle_tab(back, ctx),
            Command::OpenInNewTab => self.open_picked_folder(crate::Follow::NewTab, ctx),
            Command::OpenInNewWindow => self.open_picked_folder(crate::Follow::NewWindow, ctx),
            Command::About => self.about_box(ctx),
            Command::SystemInformation => Reply {
                spawn: vec![vec!["reprise-about".into()]],
                ..Default::default()
            },
            Command::Settings => {
                crate::spawn_in(&["reprise-settings".as_ref()], "reprise-settings")
            }
            Command::Eject => self.eject_selected(ctx),
            Command::ConnectToServer => self.open_connect(ctx),
            Command::AddFavorite => self.open_add_favorite(),
            Command::OrganizeFavorites => self.open_organize(),
            Command::MountImage => self.mount_image(ctx),
            Command::AddressFocus => {
                self.focus = Focus::Address;
                if let Some(edit) = self.address.combo.edit.as_mut() {
                    edit.select_all();
                }
                Reply::redraw()
            }
            Command::AddressDrop => {
                let reply = self.run(Command::AddressFocus, ctx);
                match self
                    .address
                    .list_key(&reprisekit::controls::form::Key::Drop)
                {
                    Some(ev) => reply.and(self.address_event(ev, ctx)),
                    None => reply,
                }
            }
            Command::SearchFocus => self.search_focus(),
            Command::ContextMenu => self.context_menu_key(ctx),

            Command::Back if self.search.shown().is_some() => {
                self.cancel_search(ctx).unwrap_or_default()
            }
            Command::Back => match self.history.back().cloned() {
                Some(p) => self.return_to(p, ctx, Self::show),
                None => Reply::none(),
            },
            Command::Forward => match self.history.forward().cloned() {
                Some(p) => self.show(p, ctx),
                None => Reply::none(),
            },
            Command::Go(n) => match self.history.go(n).cloned() {
                Some(p) => self.show(p, ctx),
                None => Reply::none(),
            },
            Command::GoForward(n) => match self.history.go_forward(n).cloned() {
                Some(p) => self.show(p, ctx),
                None => Reply::none(),
            },
            Command::Up => match self.place.up_in(&self.drive_mounts) {
                Some(p) => self.return_to(p, ctx, Self::go),
                None => Reply::none(),
            },
            Command::GoTo(p) => self.go(p, ctx),
            Command::Navigate(text) if reprisefs::netshare::Address::parse(&text).is_some() => {
                self.connect_to(&text, ctx)
            }
            Command::Navigate(text) => self.navigate(&text, |d| d.is_dir(), ctx),
            Command::Refresh => {
                // A relist the user asked for puts the place back in the field.
                if self.focus == Focus::Address {
                    self.reset_address_here(ctx);
                }
                if let Some(pins) = &self.pins {
                    pins.refresh();
                }
                self.refresh_asked(ctx)
            }
            Command::Open => self.open_in_program(ctx),
            Command::Run(open) => self.open_selected_as(open, ctx),
            Command::Explore => self.open_picked_folder(crate::Follow::Here, ctx),

            Command::OpenTerminal => match self.selected_folder().map(|it| it.path.clone()) {
                Some(dir) => self.open_terminal(&dir),
                None => Reply::none(),
            },
            Command::Pin(pin) => {
                if let Some(dir) = self.selected_target() {
                    self.set_pinned(dir, pin);
                }
                Reply::none()
            }
            Command::NodePin(pin) => {
                if let Some(dir) = self.subject_pin_dir() {
                    self.set_pinned(&dir, pin);
                }
                Reply::none()
            }
            Command::DiskUsage => match (self.selected_folder(), self.selected_target()) {
                (Some(it), Some(_)) if crate::place::on_disk(it) => disk_usage(it.path.clone()),
                (_, Some(Target::Uri(uri))) => self.share_usage(&uri, ctx),
                _ => Reply::none(),
            },
            Command::OpenTerminalHere => match self.place.path() {
                Some(dir) if !self.place.read_only() => self.open_terminal(&dir),
                _ => Reply::none(),
            },
            Command::Mode(m) => {
                self.show_mode(m, ctx);
                // A view picked over search results lasts until the search ends, one picked in a
                // zip's folder while that folder is on view; one picked in another place that
                // keeps none of its own is the general view.
                if self.folder_mode.is_none() {
                    match self.place.sort_key() {
                        Some(_) => {
                            self.settings.view = Some(mode_name(m).to_string());
                            self.keep_folder_sort();
                        }
                        None if matches!(self.place, Place::Archive(..)) => {}
                        None => {
                            self.settings.mode = mode_name(m).to_string();
                            self.settings_dirty = true;
                        }
                    }
                }
                Reply::redraw()
            }
            Command::Sort(col) => {
                let asc = match self.sv.sort {
                    Some((c, asc)) if c == col => !asc,
                    _ => true,
                };
                self.sv.sort = Some((col, asc));
                // The Recycle Bin's columns are its own; the folder sort
                // the user saved stays as it was.
                if self.folder_columns() {
                    self.settings.keep_sort(&self.sv.fields, (col, asc));
                    self.keep_folder_sort();
                }
                self.resort();
                self.read_song_cells(ctx);
                Reply::redraw()
            }
            Command::ShowInGroups => {
                self.settings.groups = !self.settings.groups;
                self.keep_folder_sort();
                self.resort();
                self.sv.top = 0;
                Reply::redraw()
            }
            Command::ToggleFolders => {
                self.settings.folders = !self.settings.folders;
                self.settings_dirty = true;
                self.sync_bar();
                self.refresh_chrome(ctx);
                self.tree_into_view(ctx);
                Reply::redraw()
            }
            Command::CloseBar => {
                self.settings.folders = false;
                self.settings_dirty = true;
                self.sync_bar();
                self.refresh_chrome(ctx);
                Reply::redraw()
            }
            Command::ToggleStatusBar => {
                self.settings.status_bar = !self.settings.status_bar;
                self.settings_dirty = true;
                self.refresh_chrome(ctx);
                Reply::redraw()
            }
            Command::ToggleLayout(part) => {
                let s = &mut self.settings;
                let on = match part {
                    LayoutPart::MenuBar => &mut s.menu_bar,
                    LayoutPart::DetailsPane => &mut s.details_pane,
                    LayoutPart::PreviewPane => &mut s.preview_pane,
                    LayoutPart::NavPane => &mut s.nav_pane,
                };
                *on = !*on;
                self.settings_dirty = true;
                self.sync_bar();
                self.refresh_chrome(ctx);
                if part == LayoutPart::NavPane {
                    self.tree_into_view(ctx);
                }
                Reply::redraw()
            }
            Command::ToggleHidden => self.toggle_hidden(ctx),
            Command::FolderOptions => self.open_folder_opts(ctx),
            Command::ToggleToolbar(i) => {
                match i {
                    0 => self.settings.toolbars = !self.settings.toolbars,
                    1 => self.settings.address_bar = !self.settings.address_bar,
                    // Links is drawn greyed: nothing is behind it.
                    _ => return Reply::none(),
                }
                self.settings_dirty = true;
                self.refresh_chrome(ctx);
                Reply::redraw()
            }
            Command::ToggleNode => {
                let Some(path) = self.tree.selected.clone() else {
                    return Reply::none();
                };
                let Some(node) = self.tree.node_mut(&path) else {
                    return Reply::none();
                };
                if !node.has_children {
                    return Reply::none();
                }
                node.expanded = !node.expanded;
                if node.expanded && node.children.is_empty() {
                    self.fill_node(path, ctx);
                }
                Reply::redraw()
            }
            // The view's own node is already open: going there again would re-list it and end a
            // search.
            Command::OpenNode => match self.tree.selected.clone().and_then(|p| self.place_of(&p)) {
                Some(place) if place != self.place => self.go(place, ctx),
                _ => Reply::none(),
            },
            Command::Node(verb) => self.node_verb(verb, ctx),
            Command::NodeRename => self.begin_node_rename(ctx),
            Command::NodeSendTo(i) => self.node_send_to(i, ctx),
            Command::NodeCut | Command::NodeCopy => match self.subject_folder() {
                Some((path, _)) => self.clipboard_paths(cmd == Command::NodeCut, vec![path], ctx),
                None => Reply::none(),
            },
            Command::NodeDelete { erase } => match self.subject_folder() {
                Some((path, name)) => self.confirm_node_delete(path, name, erase, ctx),
                None => Reply::none(),
            },
            Command::NodeProperties => match self.subject_folder() {
                Some((path, name)) => self.open_properties(&path, &name, &name, ctx),
                None if self
                    .node_subject
                    .as_ref()
                    .is_some_and(|(p, _)| *p == Place::RecycleBin) =>
                {
                    self.open_bin_props(ctx)
                }
                None => match (self.node_drive_properties(ctx), self.node_subject.clone()) {
                    (Some(reply), _) => reply,
                    (None, Some((place, _))) => self.place_properties(place, false, ctx),
                    (None, None) => Reply::none(),
                },
            },
            // The keyboard goes where the selection is, so a Delete from the Folders tree next
            // takes the files and not the node.
            cmd @ (Command::SelectAll | Command::InvertSelection) => {
                let n = self.sv.entries.len();
                match cmd {
                    Command::SelectAll => self.sv.selection.select_all(n),
                    _ => self.sv.selection.invert(n),
                }
                self.focus = Focus::View;
                self.refresh_chrome(ctx);
                Reply::redraw()
            }
            Command::Rename => self.begin_rename(ctx),

            Command::Cut => self.clipboard(true, ctx),
            Command::Copy => self.clipboard(false, ctx),
            Command::CopyAsPath => self.copy_as_path(),
            Command::Paste => self.begin_paste(false),
            Command::PasteShortcut => self.begin_paste(true),
            Command::PasteOnItem => self.begin_paste_on_item(),
            Command::Delete { erase } => self.confirm_delete(erase, ctx),
            cmd @ (Command::NewFolder
            | Command::NewTextDocument
            | Command::NewCompressedFolder
            | Command::NewFrom(_))
                if self.new_waits() =>
            {
                self.new_out_of_search(cmd, ctx)
            }
            Command::NewFolder => self.new_item(New::Folder, ctx),
            Command::EmptyRecycleBin => self.confirm_empty_bin(ctx),
            Command::Restore => self.restore(ctx),
            Command::NewTextDocument => self.new_item(New::TextDocument, ctx),
            Command::NewCompressedFolder => self.new_item(New::CompressedFolder, ctx),
            Command::NewShortcut => self.new_shortcut(ctx),
            Command::NewFrom(template) => self.new_from_template(template, ctx),
            Command::CreateShortcut => self.create_shortcut(ctx),
            Command::SendTo(i) => self.send_to(i, ctx),
            Command::Mail => self.mail(self.selected_paths(), ctx),
            Command::Extract { here } => self.extract(here, ctx),
            Command::Compress => self.compress(ctx),
            Command::MoveTo => self.open_browse(crate::browse::Pick::Move, ctx),
            Command::CopyTo => self.open_browse(crate::browse::Pick::Copy, ctx),
            Command::ExtractAll => self.extract_all(ctx),
            Command::Password(rekey) => self.zip_password(rekey, ctx),
            Command::ExtractEntries => self.extract_entries(ctx),
            Command::Drop(op) => self.drop_pending(op, ctx),
            Command::DropCancel => self.cancel_pending_drop(),
            Command::OpenWith(i) => self.open_with(i, ctx),
            Command::ChooseProgram => self.choose_program(ctx),
            Command::Print => self.print_selected(ctx),
            Command::Edit => self.edit_selected(ctx),
            Command::EditText => self.edit_shortcuts(),
            Command::Rotate(cw) => self.rotate(cw, ctx),
            Command::SortPhotos => self.begin_sort_photos(self.photos_picked(), ctx),
            Command::SortPhotosHere => self.begin_sort_photos(self.photos_here(), ctx),
            Command::SetBackground => self.set_background(ctx),
            Command::StartMenu(add) => self.put_in_start_menu(add, ctx),
            Command::SlideShow => self.slide_show(),
            Command::PlayAll => self.play_all(ctx),
            Command::PlaySelection => self.play_selection(ctx),
            Command::AddToPlaylist => self.add_to_playlist(ctx),
            Command::Undo => self.undo_last(ctx),
            Command::Redo => self.redo_last(ctx),
            Command::Properties => self.properties(ctx),
            Command::Customize => self.place_properties(self.place.clone(), true, ctx),
        }
    }
}

/// The View menu's modes, largest first.
const SIZES: [Mode; 6] = [
    Mode::LargeThumbnails,
    Mode::Thumbnails,
    Mode::Tiles,
    Mode::Icons,
    Mode::List,
    Mode::Details,
];

fn size_index(m: Mode) -> usize {
    SIZES.iter().position(|&s| s == m).unwrap_or(0)
}

/// The Views button: the next of the View menu's modes, Details back to the first.
pub fn next_mode(m: Mode) -> Mode {
    SIZES[(size_index(m) + 1) % SIZES.len()]
}

/// `m` moved `by` places along the View menu's modes (positive toward Details), stopping at
/// either end.
pub fn step_mode(m: Mode, by: i32) -> Mode {
    SIZES[(size_index(m) as i32 + by).clamp(0, SIZES.len() as i32 - 1) as usize]
}

pub fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::LargeThumbnails => "large-thumbnails",
        Mode::Thumbnails => "thumbnails",
        Mode::Tiles => "tiles",
        Mode::Icons => "icons",
        Mode::List => "list",
        Mode::Details => "details",
    }
}

pub fn mode_from_name(s: &str) -> Mode {
    match s {
        "large-thumbnails" => Mode::LargeThumbnails,
        "thumbnails" => Mode::Thumbnails,
        "icons" => Mode::Icons,
        "list" => Mode::List,
        "details" => Mode::Details,
        _ => Mode::Tiles,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_views_button_cycles_the_modes() {
        let mut m = Mode::LargeThumbnails;
        let mut seen = vec![m];
        for _ in 0..5 {
            m = next_mode(m);
            seen.push(m);
        }
        assert_eq!(
            seen,
            [
                Mode::LargeThumbnails,
                Mode::Thumbnails,
                Mode::Tiles,
                Mode::Icons,
                Mode::List,
                Mode::Details
            ]
        );
        assert_eq!(next_mode(Mode::Details), Mode::LargeThumbnails);
    }

    #[test]
    fn step_mode_walks_the_view_menu_and_stops_at_its_ends() {
        assert_eq!(step_mode(Mode::Details, -1), Mode::List);
        assert_eq!(step_mode(Mode::Thumbnails, 2), Mode::Icons);
        assert_eq!(step_mode(Mode::Details, 1), Mode::Details);
        assert_eq!(step_mode(Mode::Tiles, -1), Mode::Thumbnails);
        assert_eq!(step_mode(Mode::Tiles, -9), Mode::LargeThumbnails);
        assert_eq!(step_mode(Mode::Icons, 0), Mode::Icons);
    }

    #[test]
    fn mode_names_round_trip() {
        for m in [
            Mode::LargeThumbnails,
            Mode::Thumbnails,
            Mode::Tiles,
            Mode::Icons,
            Mode::List,
            Mode::Details,
        ] {
            assert_eq!(mode_from_name(mode_name(m)), m);
        }
        assert_eq!(mode_from_name("nonsense"), Mode::Tiles);
    }

    #[test]
    fn the_whole_accelerator_table() {
        let k = |sym, ctrl, shift, alt| command_for_key(sym, ctrl, shift, alt);
        assert_eq!(k(keysym::LEFT, false, false, true), Command::Back);
        assert_eq!(k(keysym::RIGHT, false, false, true), Command::Forward);
        assert_eq!(k(keysym::BACKSPACE, false, false, false), Command::Up);
        assert_eq!(k(keysym::UP, false, false, true), Command::Up);
        assert_eq!(k(keysym::KP_UP, false, false, true), Command::Up);
        assert_eq!(k(F5, false, false, false), Command::Refresh);
        assert_eq!(k(F2, false, false, false), Command::Rename);
        assert_eq!(
            k(keysym::DELETE, false, false, false),
            Command::Delete { erase: false }
        );
        assert_eq!(
            k(keysym::DELETE, false, true, false),
            Command::Delete { erase: true }
        );
        assert_eq!(
            k(keysym::RETURN, false, false, true),
            Command::Properties,
            "Alt+Enter is Properties, a bare Enter opens"
        );
        assert_eq!(k(keysym::RETURN, false, false, false), Command::Nothing);
        assert_eq!(k(u32::from(b't'), true, false, false), Command::NewTab);
        assert_eq!(k(u32::from(b'w'), true, false, false), Command::CloseTab);
        assert_eq!(
            k(keysym::TAB, true, false, false),
            Command::NextTab { back: false }
        );
        assert_eq!(
            k(keysym::ISO_LEFT_TAB, true, true, false),
            Command::NextTab { back: true }
        );
        assert_eq!(k(keysym::TAB, false, false, false), Command::Nothing);
        assert_eq!(
            command_for_key_in(keysym::TAB, true, false, false, Focus::Address, false),
            Command::NextTab { back: false },
            "Ctrl+Tab leaves the Address field for the next tab"
        );
        assert_eq!(k('x' as u32, true, false, false), Command::Cut);
        assert_eq!(k('c' as u32, true, false, false), Command::Copy);
        assert_eq!(k('v' as u32, true, false, false), Command::Paste);
        assert_eq!(k('z' as u32, true, false, false), Command::Undo);
        assert_eq!(k('y' as u32, true, false, false), Command::Redo);
        assert_eq!(k('a' as u32, true, false, false), Command::SelectAll);
        for c in ['x', 'c', 'v', 'z', 'y', 'a'] {
            assert_eq!(k(c as u32, false, false, false), Command::Nothing);
        }
        assert_eq!(k('X' as u32, true, true, false), Command::Cut);
        assert_eq!(k('C' as u32, true, true, false), Command::CopyAsPath);
        assert_eq!(k('[' as u32, true, false, false), Command::Nothing);
        assert_eq!(k('e' as u32, true, false, false), Command::SearchFocus);
        assert_eq!(k(keysym::F4, false, false, false), Command::AddressDrop);
        assert_eq!(k('f' as u32, true, false, false), Command::SearchFocus);
        assert_eq!(k(keysym::F3, false, false, false), Command::SearchFocus);
        assert_eq!(k('f' as u32, false, false, false), Command::Nothing);
        assert_eq!(k('d' as u32, false, false, true), Command::AddressFocus);
        assert_eq!(k('D' as u32, false, false, true), Command::AddressFocus);
        assert_eq!(k('d' as u32, false, false, false), Command::Nothing);
        assert_eq!(k('l' as u32, true, false, false), Command::AddressFocus);
        assert_eq!(k('l' as u32, false, false, false), Command::Nothing);
        // The context menu: the Menu key, and Shift+F10. A bare F10
        // belongs to the menu bar and never reaches the table.
        assert_eq!(k(MENU, false, false, false), Command::ContextMenu);
        assert_eq!(k(keysym::F10, false, true, false), Command::ContextMenu);
        assert_eq!(k(keysym::F10, false, false, false), Command::Nothing);
        for sym in [keysym::LEFT, keysym::UP, keysym::TAB, keysym::ESCAPE] {
            assert_eq!(k(sym, false, false, false), Command::Nothing);
        }
    }

    #[test]
    fn delete_with_ctrl_or_alt_held_deletes_nothing() {
        for sym in [keysym::DELETE, keysym::KP_DELETE] {
            assert_eq!(
                command_for_key(sym, false, false, false),
                Command::Delete { erase: false }
            );
            assert_eq!(
                command_for_key(sym, false, true, false),
                Command::Delete { erase: true }
            );
            for (ctrl, shift, alt, chord) in [
                (true, false, true, "Ctrl+Alt+Delete"),
                (true, false, false, "Ctrl+Delete"),
                (false, false, true, "Alt+Delete"),
                (true, true, false, "Ctrl+Shift+Delete"),
                (false, true, true, "Shift+Alt+Delete"),
            ] {
                for focus in [Focus::View, Focus::Tree] {
                    assert_eq!(
                        command_for_key_in(sym, ctrl, shift, alt, focus, false),
                        Command::Nothing,
                        "{chord}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_letter_key_runs_its_command_only_with_its_own_modifiers() {
        let k = |c: char, ctrl, shift, alt| command_for_key(c as u32, ctrl, shift, alt);
        for (a, cmd) in KEYS {
            let m = a.mods;
            assert_eq!(command_for_key(a.sym, m.ctrl, m.shift, m.alt), *cmd);
        }
        assert_eq!(k('Z', true, true, false), Command::Redo);
        assert_eq!(k('A', true, true, false), Command::SelectAll);
        assert_eq!(k('V', true, true, false), Command::Paste);
        for c in ['x', 'c', 'v', 'z', 'a', 'h', 'n', 't', 'w', 'l', 'e', 'f'] {
            assert_eq!(k(c, true, false, true), Command::Nothing, "Ctrl+Alt+{c}");
        }
        assert_eq!(k('N', true, true, false), Command::NewFolder);
        for c in ['h', 't', 'w', 'l', 'e', 'f', 'y'] {
            assert_eq!(k(c, true, true, false), Command::Nothing, "Ctrl+Shift+{c}");
        }
        assert_eq!(k('d', false, true, true), Command::Nothing, "Shift+Alt+D");
        assert_eq!(k('d', true, false, true), Command::Nothing, "Ctrl+Alt+D");
    }

    #[test]
    fn an_editable_field_keeps_the_keys_that_are_its_own() {
        let in_view =
            |sym, ctrl, shift, alt| command_for_key_in(sym, ctrl, shift, alt, Focus::View, false);
        let in_tree =
            |sym, ctrl, shift, alt| command_for_key_in(sym, ctrl, shift, alt, Focus::Tree, false);
        let in_address = |sym, ctrl, shift, alt| {
            command_for_key_in(sym, ctrl, shift, alt, Focus::Address, false)
        };
        let renaming =
            |sym, ctrl, shift, alt| command_for_key_in(sym, ctrl, shift, alt, Focus::View, true);

        for f in [in_view, in_tree] {
            assert_eq!(f(F2, false, false, false), Command::Rename);
            assert_eq!(f(keysym::BACKSPACE, false, false, false), Command::Up);
            assert_eq!(
                f(keysym::DELETE, false, false, false),
                Command::Delete { erase: false }
            );
            assert_eq!(f('a' as u32, true, false, false), Command::SelectAll);
        }

        for (sym, ctrl) in [
            (keysym::BACKSPACE, false),
            (keysym::DELETE, false),
            (F2, false),
            ('a' as u32, true),
            ('x' as u32, true),
            ('c' as u32, true),
            ('v' as u32, true),
            ('z' as u32, true),
            ('y' as u32, true),
        ] {
            assert_eq!(in_address(sym, ctrl, false, false), Command::Nothing);
        }
        assert_eq!(in_address(keysym::LEFT, false, false, true), Command::Back);
        assert_eq!(
            in_address(keysym::UP, false, false, true),
            Command::Up,
            "Alt+Up goes up from the Address field, where Backspace edits"
        );
        assert_eq!(
            in_address(keysym::RIGHT, false, false, true),
            Command::Forward
        );
        assert_eq!(in_address(F5, false, false, false), Command::Refresh);
        assert_eq!(
            in_address('d' as u32, false, false, true),
            Command::AddressFocus
        );
        assert_eq!(
            in_address('l' as u32, true, false, false),
            Command::AddressFocus
        );

        for (sym, ctrl, alt) in [
            (F2, false, false),
            (F5, false, false),
            (keysym::DELETE, false, false),
            (keysym::BACKSPACE, false, false),
            ('a' as u32, true, false),
            ('d' as u32, false, true),
            (MENU, false, false),
        ] {
            assert_eq!(renaming(sym, ctrl, false, alt), Command::Nothing);
        }
    }
}
