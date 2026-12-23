//! The menu stack on the scene: Start menu and submenus, window, taskbar, Quick
//! Launch and desktop menus, jump lists, window lists and tray DBusMenus. Layout
//! and drawing come from `startmenu` (reprisekit); this module opens, places,
//! drives and closes them. Each open menu is a tree in `layers.menu` (a reply
//! field's edit menu in `layers.overlay`), tagged `SceneOwner::Menu(depth)`,
//! holding its shadow (no input) under its buffer.
//! Menus carry no glass, so the glass below never blurs a menu.

mod activate;
pub use activate::{Arranged, ShownDesktops};
mod context;
mod input;
pub use input::StartWord;
mod jump;
pub use jump::JumpListAt;
mod stack;
mod startedit;
pub use startedit::{StartDrag, StartLit};
mod submenu;
mod window_list;

#[cfg(test)]
pub(crate) mod tests;

use reprisekit::tr;
use std::{path::PathBuf, rc::Rc, time::Instant};

use reprisefs::apps::AppEntry;
use reprisekit::anim::UnrollFrom;
use reprisekit::taskbar::{Edge, StartMenuDock};
use reprisescene::{BufferId, TreeId};
use smithay::output::Output;

use crate::{
    barplace::BarPlacement,
    config::{Action, MenuEntry, MenuTarget},
    desktop::IconId,
    desktopview::DesktopCommand,
    raster::{Canvas, Rect},
    startmenu::{MenuItem, MenuLayout, StartRow, relist},
    taskbar::{JumpRow, QuickCommand, TaskKey, TaskbarCommand, WindowListRow},
    window::WindowId,
    winmenu::WindowMenuRow,
};

#[cfg(test)]
use crate::startmenu::MenuStyle;

/// A program menu's rows: indices into the app index as it stood when the menu
/// opened, so a rescan while open does not shift them.
pub struct AppRows {
    apps: Rc<[AppEntry]>,
    rows: Vec<usize>,
    /// The name each row shows ([`reprisefs::apps::shown_names`]).
    names: Vec<String>,
    /// How many of `apps` are the index's programs; the rest are Settings pages Control Panel
    /// lists, which have no program menu and no file to drag.
    programs: usize,
    /// The row id of each Settings page after the programs in `apps`.
    pages: Vec<String>,
}

impl AppRows {
    pub fn get(&self, row: usize) -> Option<&AppEntry> {
        self.apps.get(*self.rows.get(row)?)
    }

    /// Row `row`'s entry when it is a program of the index.
    pub fn program(&self, row: usize) -> Option<&AppEntry> {
        let &i = self.rows.get(row)?;
        (i < self.programs).then(|| &self.apps[i])
    }

    /// Row `row`'s Control Panel row id when it is a Settings page.
    pub fn page(&self, row: usize) -> Option<&str> {
        let &i = self.rows.get(row)?;
        self.pages
            .get(i.checked_sub(self.programs)?)
            .map(String::as_str)
    }

    /// Each row's entry with the name it shows.
    fn iter(&self) -> impl Iterator<Item = (&AppEntry, &str)> {
        (self.rows.iter().zip(&self.names))
            .filter_map(|(&i, n)| Some((self.apps.get(i)?, n.as_str())))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct JumpTarget {
    pub name: String,
    pub launch: Option<Action>,
    pub entry: Option<AppEntry>,
    pub pin_file: Option<String>,
    pub source: Option<PathBuf>,
    pub windows: Vec<WindowId>,
}

pub enum MenuKind {
    Entries(Vec<MenuEntry>),
    Groups {
        apps: Rc<[AppEntry]>,
        groups: Vec<reprisefs::apps::Group>,
    },
    Programs(AppRows),
    Documents {
        paths: Vec<Option<PathBuf>>,
        tips: Vec<Option<String>>,
        /// The document folders head the list (the Start menu's Documents, not Recent Items).
        dirs: bool,
        icon_px: i32,
        /// The widest the menu grows when narrower than the screen: the room beside the row or
        /// parent menu it opened from, past which a long name is cut with an ellipsis.
        widest: Option<i32>,
        /// Stands left of the row or parent menu it opened from: a relist keeps its right edge.
        grows_left: bool,
        /// The last row is Clear Recent Items.
        clears: bool,
    },
    Tray {
        id: String,
        node_ids: Vec<Option<i32>>,
    },
    Window {
        window: WindowId,
        rows: Vec<Option<WindowMenuRow>>,
    },
    Taskbar {
        commands: Vec<Option<TaskbarCommand>>,
    },
    Quick {
        file: String,
        commands: Vec<Option<QuickCommand>>,
    },
    Desktop {
        commands: Vec<Option<DesktopCommand>>,
        target: Option<IconId>,
    },
    /// A file or folder search found (`filemenu`).
    File {
        commands: Vec<Option<DesktopCommand>>,
        path: PathBuf,
        facts: Box<crate::desktop::FileFacts>,
    },
    /// A grouped taskbar button's popup (`taskbar::window_list`): `button` is the
    /// taskbar button index it hangs off, so clicking it again toggles the list shut.
    WindowList {
        windows: Vec<WindowId>,
        rows: Vec<Option<WindowListRow>>,
        button: usize,
    },
    JumpList {
        rows: Vec<Option<JumpRow>>,
        target: Box<JumpTarget>,
        button: usize,
    },
    NotifyActions {
        id: u32,
        keys: Vec<String>,
    },
    /// A program's group in the notification history: its key.
    NotifyProgram(String),
    Layouts(Vec<Option<crate::kblayout::Row>>),
    NightLight(Vec<Option<crate::nightlight::Row>>),
    /// The sharing indicator's menu: a row per share, as `Captures::sharers` listed them.
    Sharing(Vec<crate::capture::Share>),
    /// The login screen's power menu: what each row asks of reprise-login.
    GreeterPower(Vec<repriselogin::greeter::PowerAction>),
    /// The lock screen's power menu, in `layers.lock`.
    LockPower(Vec<crate::lockpower::LockPower>),
    /// The security page's power button: the lock's rows, run from the session.
    SecurityPower(Vec<crate::lockpower::LockPower>),
    /// Where Restart Into... or the Shut down options' Restart into restart to
    /// ([`crate::restartinto::menu_items`]).
    RestartInto(Vec<crate::restartinto::BootTarget>),
    Dnd(Vec<Option<crate::notifydnd::Row>>),
    StartPanel {
        rows: Vec<Option<StartRow>>,
    },
    TaskOverflow {
        bar: TreeId,
        keys: Vec<TaskKey<WindowId>>,
    },
    /// The Quick Launch band's » menu: per row, the hidden launcher's file.
    QuickOverflow {
        bar: TreeId,
        files: Vec<String>,
    },
    /// A field's edit menu (`editmenuview`), its rows `editmenu::items`.
    Edit {
        editor: crate::caret::Editor,
    },
}

impl MenuKind {
    /// The variant's name, for [`crate::inputdump`].
    pub fn name(&self) -> &'static str {
        match self {
            MenuKind::Entries(_) => "Entries",
            MenuKind::Groups { .. } => "Groups",
            MenuKind::Programs(_) => "Programs",
            MenuKind::Documents { .. } => "Documents",
            MenuKind::Tray { .. } => "Tray",
            MenuKind::Window { .. } => "Window",
            MenuKind::Taskbar { .. } => "Taskbar",
            MenuKind::Quick { .. } => "Quick",
            MenuKind::Desktop { .. } => "Desktop",
            MenuKind::File { .. } => "File",
            MenuKind::WindowList { .. } => "WindowList",
            MenuKind::JumpList { .. } => "JumpList",
            MenuKind::NotifyActions { .. } => "NotifyActions",
            MenuKind::NotifyProgram(_) => "NotifyProgram",
            MenuKind::Layouts(_) => "Layouts",
            MenuKind::NightLight(_) => "NightLight",
            MenuKind::Sharing(_) => "Sharing",
            MenuKind::GreeterPower(_) => "GreeterPower",
            MenuKind::LockPower(_) => "LockPower",
            MenuKind::SecurityPower(_) => "SecurityPower",
            MenuKind::RestartInto(_) => "RestartInto",
            MenuKind::Dnd(_) => "Dnd",
            MenuKind::StartPanel { .. } => "StartPanel",
            MenuKind::TaskOverflow { .. } => "TaskOverflow",
            MenuKind::QuickOverflow { .. } => "QuickOverflow",
            MenuKind::Edit { .. } => "Edit",
        }
    }
}

/// What row `idx` of a menu stands for, resolved through the kind's own parallel
/// vector; `State::menu_activate` is a match over this.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuPick {
    Nothing,
    Run(Action),
    App(AppEntry),
    Document(PathBuf),
    ClearRecent,
    Window {
        window: WindowId,
        row: WindowMenuRow,
    },
    Taskbar(TaskbarCommand),
    Quick {
        file: String,
        command: QuickCommand,
    },
    Desktop {
        command: DesktopCommand,
        target: Option<IconId>,
    },
    File {
        command: DesktopCommand,
        path: PathBuf,
        facts: crate::desktop::FileFacts,
    },
    WindowList {
        windows: Vec<WindowId>,
        row: WindowListRow,
    },
    Jump {
        row: JumpRow,
        target: JumpTarget,
    },
    NotifyAction {
        id: u32,
        key: String,
    },
    NotifyProgram {
        key: String,
        row: crate::notifycenter::ProgramRow,
    },
    Layout(crate::kblayout::Row),
    NightLight(crate::nightlight::Row),
    Sharing(crate::capture::Sharer),
    GreeterPower(repriselogin::greeter::PowerAction),
    LockPower(crate::lockpower::LockPower),
    SecurityPower(crate::lockpower::LockPower),
    RestartInto(crate::restartinto::BootTarget),
    Dnd(crate::notifydnd::Row),
    StartPanel(StartRow),
    TaskOverflow {
        bar: TreeId,
        key: TaskKey<WindowId>,
    },
    QuickOverflow(String),
    Edit {
        editor: crate::caret::Editor,
        command: reprisekit::controls::editmenu::Command,
    },
}

impl MenuKind {
    /// How wide the menu may grow on `usable`: its width, or a recent files menu's room beside
    /// the row or parent menu it opened from.
    pub(crate) fn widest(&self, usable: Rect) -> i32 {
        match self {
            MenuKind::Documents {
                widest: Some(w), ..
            } => (*w).min(usable.width),
            _ => usable.width,
        }
    }

    pub fn pick(&self, idx: usize) -> MenuPick {
        match self {
            MenuKind::Entries(entries) => match entries.get(idx) {
                Some(MenuEntry::Item {
                    target: MenuTarget::Action(a),
                    ..
                }) => MenuPick::Run(a.clone()),
                _ => MenuPick::Nothing,
            },
            MenuKind::Groups { .. } | MenuKind::Tray { .. } => MenuPick::Nothing,
            MenuKind::Programs(apps) => apps
                .get(idx)
                .cloned()
                .map_or(MenuPick::Nothing, MenuPick::App),
            MenuKind::Documents { paths, clears, .. } if *clears && idx + 1 == paths.len() => {
                MenuPick::ClearRecent
            }
            MenuKind::Documents { paths, .. } => paths
                .get(idx)
                .cloned()
                .flatten()
                .map_or(MenuPick::Nothing, MenuPick::Document),
            MenuKind::Window { window, rows } => match rows.get(idx).copied().flatten() {
                Some(row) => MenuPick::Window {
                    window: *window,
                    row,
                },
                None => MenuPick::Nothing,
            },
            MenuKind::Taskbar { commands } => commands
                .get(idx)
                .copied()
                .flatten()
                .map_or(MenuPick::Nothing, MenuPick::Taskbar),
            MenuKind::Quick { file, commands } => match commands.get(idx).copied().flatten() {
                Some(command) => MenuPick::Quick {
                    file: file.clone(),
                    command,
                },
                None => MenuPick::Nothing,
            },
            MenuKind::Desktop { commands, target } => match commands.get(idx).cloned().flatten() {
                Some(command) => MenuPick::Desktop {
                    command,
                    target: target.clone(),
                },
                None => MenuPick::Nothing,
            },
            MenuKind::File {
                commands,
                path,
                facts,
            } => match commands.get(idx).cloned().flatten() {
                Some(command) => MenuPick::File {
                    command,
                    path: path.clone(),
                    facts: (**facts).clone(),
                },
                None => MenuPick::Nothing,
            },
            MenuKind::WindowList { windows, rows, .. } => match rows.get(idx).copied().flatten() {
                Some(row) => MenuPick::WindowList {
                    windows: windows.clone(),
                    row,
                },
                None => MenuPick::Nothing,
            },
            MenuKind::JumpList { rows, target, .. } => match rows.get(idx).cloned().flatten() {
                Some(row) => MenuPick::Jump {
                    row,
                    target: (**target).clone(),
                },
                None => MenuPick::Nothing,
            },
            MenuKind::NotifyActions { id, keys } => match keys.get(idx) {
                Some(key) => MenuPick::NotifyAction {
                    id: *id,
                    key: key.clone(),
                },
                None => MenuPick::Nothing,
            },
            MenuKind::NotifyProgram(key) => match crate::notifycenter::program_row(idx) {
                Some(row) => MenuPick::NotifyProgram {
                    key: key.clone(),
                    row,
                },
                None => MenuPick::Nothing,
            },
            MenuKind::Layouts(rows) => rows
                .get(idx)
                .copied()
                .flatten()
                .map_or(MenuPick::Nothing, MenuPick::Layout),
            MenuKind::NightLight(rows) => rows
                .get(idx)
                .copied()
                .flatten()
                .map_or(MenuPick::Nothing, MenuPick::NightLight),
            MenuKind::Sharing(shares) => shares
                .get(idx)
                .map_or(MenuPick::Nothing, |s| MenuPick::Sharing(s.sharer.clone())),
            MenuKind::GreeterPower(rows) => rows
                .get(idx)
                .copied()
                .map_or(MenuPick::Nothing, MenuPick::GreeterPower),
            MenuKind::LockPower(rows) => rows
                .get(idx)
                .copied()
                .map_or(MenuPick::Nothing, MenuPick::LockPower),
            MenuKind::SecurityPower(rows) => rows
                .get(idx)
                .copied()
                .map_or(MenuPick::Nothing, MenuPick::SecurityPower),
            MenuKind::RestartInto(targets) => crate::restartinto::target_at(targets, idx)
                .map_or(MenuPick::Nothing, MenuPick::RestartInto),
            MenuKind::Dnd(rows) => rows
                .get(idx)
                .copied()
                .flatten()
                .map_or(MenuPick::Nothing, MenuPick::Dnd),
            MenuKind::StartPanel { rows } => rows
                .get(idx)
                .cloned()
                .flatten()
                .map_or(MenuPick::Nothing, MenuPick::StartPanel),
            MenuKind::TaskOverflow { bar, keys } => {
                keys.get(idx)
                    .map_or(MenuPick::Nothing, |&key| MenuPick::TaskOverflow {
                        bar: *bar,
                        key,
                    })
            }
            MenuKind::QuickOverflow { files, .. } => files
                .get(idx)
                .cloned()
                .map_or(MenuPick::Nothing, MenuPick::QuickOverflow),
            MenuKind::Edit { editor } => reprisekit::controls::editmenu::command(&[idx]).map_or(
                MenuPick::Nothing,
                |command| MenuPick::Edit {
                    editor: *editor,
                    command,
                },
            ),
        }
    }

    pub fn tip(&self, idx: usize) -> Option<String> {
        match self {
            MenuKind::Entries(entries) => entries.get(idx)?.tip().map(String::from),
            MenuKind::Documents { tips, .. } => tips.get(idx).cloned().flatten(),
            MenuKind::StartPanel { rows } => match rows.get(idx) {
                Some(Some(StartRow::CannotUninstall)) => {
                    Some(crate::startmenu::no_packagekit_tip())
                }
                Some(Some(StartRow::OnDesktop)) => Some(crate::startmenu::on_desktop_tip()),
                _ => None,
            },
            _ => None,
        }
    }
}

/// The look a menu is laid out and drawn in ([`State::menu_theme`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Skin {
    Theme,
    /// The Start panel's Shut down options, in the [`Skin::StartPopup`] look.
    Options,
    /// The style's Start panel popup look ([`reprisekit::theme::Theme::for_start_popup`]): a
    /// program's context menu, Recent Items and the submenus of either.
    StartPopup,
    /// The Blue Start menu's, for the menus it opens and their folders
    /// ([`reprisekit::interfaces::blue_start_menus`]).
    BlueStart,
}

pub struct Menu {
    pub tree: TreeId,
    buffer: BufferId,
    shadow: BufferId,
    /// How far down from the menu's top its shadow may reach; None lets all of it
    /// show. Under a look that stands the Start menu on the bar it casts none (0).
    shadow_floor: Option<i32>,
    /// (width, height, shadow size, floor, scale) the shadow was last uploaded
    /// for, the floor in device px: a hover redraw leaves it, a rescale redraws it.
    shadow_drawn: Option<(i32, i32, i32, i32, i32)>,
    pub layout: MenuLayout,
    pub items: Vec<MenuItem>,
    pub x: i32,
    pub y: i32,
    pub hovered: Option<usize>,
    pub output: Output,
    pub kind: MenuKind,
    pub from: MenuFrom,
    /// What a reader calls the menu in place of its kind's name.
    pub name: Option<String>,
    pub parent_row: Option<usize>,
    pub(crate) skin: Skin,
    opened: Instant,
    /// The animation still running since `opened`.
    opening: Option<Opening>,
    /// Where an unrolling menu draws from `x`, `y` this frame.
    shift: (i32, i32),
    icons: RowIcons,
    /// A Start menu row renamed in place: its index and its rename box (`startedit`).
    pub(crate) rename: Option<(usize, reprisekit::textedit::TextEdit)>,
    /// Where a Start menu row dragged over this menu would land (`startedit`).
    pub(crate) drop_mark: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opening {
    Fade,
    Unroll(UnrollFrom),
}

/// The side a menu opened from a bar on `edge` unrolls from.
pub(crate) fn unroll_from_bar(edge: Edge) -> UnrollFrom {
    match edge {
        Edge::Bottom => UnrollFrom::Bottom,
        Edge::Top => UnrollFrom::Top,
        Edge::Left => UnrollFrom::Left,
        Edge::Right => UnrollFrom::Right,
    }
}

/// Where a menu was opened. One opened from the taskbar, or over the Start panel, keeps an
/// auto-hidden bar shown while it is up; one opened elsewhere does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuFrom {
    Bar,
    /// Over the Start panel: unrolls facing the press, as a context menu elsewhere does.
    StartPanel,
    Elsewhere,
}

impl MenuFrom {
    pub fn holds_bar(self) -> bool {
        matches!(self, MenuFrom::Bar | MenuFrom::StartPanel)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuRoot {
    Window(WindowId),
    WindowList(usize),
    JumpList(usize),
    TaskOverflow(TreeId),
    QuickOverflow(TreeId),
    Other,
}

impl Menu {
    /// Relists a Documents menu or a jump list as `items` and `kind`, built afresh by
    /// `documents_rows` or `jump_menu` (with its `icons`), in place. Returns whether a row
    /// changed. `fit` gives the column width the new rows need (`MenuLayout::fit_column`).
    pub(crate) fn relist_to(
        &mut self,
        items: Vec<MenuItem>,
        kind: MenuKind,
        icons: RowIcons,
        fit: impl Fn(&MenuLayout, &[MenuItem]) -> i32,
    ) -> bool {
        match (&mut self.kind, kind) {
            (
                MenuKind::Documents {
                    paths,
                    tips,
                    clears,
                    ..
                },
                MenuKind::Documents {
                    paths: new_paths,
                    tips: new_tips,
                    clears: new_clears,
                    ..
                },
            ) => {
                let keys = |paths: &[Option<PathBuf>],
                            items: &[MenuItem]|
                 -> Vec<(Option<PathBuf>, bool)> {
                    paths
                        .iter()
                        .zip(items)
                        .map(|(p, it)| (p.clone(), matches!(it, MenuItem::Separator)))
                        .collect()
                };
                let (old, new) = (keys(paths, &self.items), keys(&new_paths, &items));
                if old == new {
                    return false;
                }
                // A kept row takes its new folder hint, which comes and goes with a same-named file.
                for (k, item) in old.iter().zip(self.items.iter_mut()) {
                    if let Some(n) = new.iter().position(|nk| nk == k)
                        && let (MenuItem::Entry { detail, .. }, MenuItem::Entry { detail: d, .. }) =
                            (item, &items[n])
                    {
                        *detail = d.clone();
                    }
                }
                let column = fit(&self.layout, &items);
                relist(
                    &mut self.items,
                    &mut self.layout,
                    &mut self.hovered,
                    &old,
                    &new,
                    items,
                    column,
                );
                *paths = new_paths;
                *tips = new_tips;
                *clears = new_clears;
                self.icons = icons;
            }
            (MenuKind::JumpList { rows, .. }, MenuKind::JumpList { rows: new_rows, .. }) => {
                let keys = |rows: &[Option<JumpRow>],
                            items: &[MenuItem]|
                 -> Vec<(Option<JumpRow>, Option<String>)> {
                    let heading = |it: &MenuItem| match it {
                        MenuItem::Heading(t) => Some(t.clone()),
                        _ => None,
                    };
                    (rows.iter().zip(items))
                        .map(|(r, it)| (r.clone(), heading(it)))
                        .collect()
                };
                let (old, new) = (keys(rows, &self.items), keys(&new_rows, &items));
                if old == new {
                    return false;
                }
                let column = fit(&self.layout, &items);
                relist(
                    &mut self.items,
                    &mut self.layout,
                    &mut self.hovered,
                    &old,
                    &new,
                    items,
                    column,
                );
                *rows = new_rows;
                self.icons = icons;
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
impl Menu {
    /// An empty menu of `kind` on `output`, with buffers in `scene`.
    pub(crate) fn for_test(
        scene: &mut crate::compositor::DeskScene,
        output: Output,
        kind: MenuKind,
        from: MenuFrom,
    ) -> Menu {
        let tree = scene.tree_create(scene.root());
        let theme = repriseconf::config::Config::default().theme;
        Menu {
            tree,
            buffer: scene.buffer_create(tree),
            shadow: scene.buffer_create(tree),
            shadow_floor: None,
            shadow_drawn: None,
            layout: MenuLayout::compute_styled(&MenuStyle::root(&theme), &[], usize::MAX),
            items: Vec::new(),
            x: 0,
            y: 0,
            hovered: None,
            output,
            kind,
            from,
            name: None,
            parent_row: None,
            skin: Skin::Theme,
            opened: Instant::now(),
            opening: None,
            shift: (0, 0),
            icons: RowIcons::default(),
            rename: None,
            drop_mark: None,
        }
    }
}

pub(crate) const RECENT_DOCUMENTS: usize = 15;
/// The narrowest a recent files menu gets to stand beside its row or parent menu, at 100% text:
/// an icon and about 20 characters.
pub(crate) const RECENT_LEAST: i32 = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuPending {
    Open { depth: usize, row: usize },
    CloseAbove { depth: usize },
}

/// The top-left of a Start menu `size` big hung off Start at `start` on bar `p`
/// the way `dock` says. Along the bottom or top it is flush with Start's left
/// edge and kept inside `area`; beside a side bar its near edge is where `dock`
/// puts it, level with Start's top (`barplace::beside_on_output`). A hidden
/// auto-hidden bar's menu stands on its reveal line (`BarPlacement::start_dock`).
fn start_menu_at(
    dock: StartMenuDock,
    p: &BarPlacement,
    start: Rect,
    (w, h): (i32, i32),
    area: Rect,
) -> (i32, i32) {
    let (dock, bar) = p.start_dock(dock);
    match p.edge {
        Edge::Bottom => {
            let y = dock.menu_at(p.edge, (bar.y, bar.bottom()), h);
            (start.x, y.max(area.y))
        }
        Edge::Top => {
            let y = dock.menu_at(p.edge, (bar.y, bar.bottom()), h);
            (start.x, y.min(area.bottom() - h).max(bar.y))
        }
        Edge::Left | Edge::Right => (
            crate::barplace::beside_on_output(
                dock.menu_at(p.edge, (bar.x, bar.right()), w),
                w,
                bar,
                area,
            ),
            start.y.min(area.bottom() - h).max(area.y),
        ),
    }
}

fn start_menu_shadow_floor(dock: StartMenuDock, p: &BarPlacement) -> Option<i32> {
    p.start_dock(dock).0.shadow_floor(p.edge)
}

fn start_submenu_shadow_floor(dock: StartMenuDock, p: &BarPlacement, menu_top: i32) -> Option<i32> {
    let (dock, bar) = p.start_dock(dock);
    dock.submenu_shadow_floor(p.edge, bar.y, menu_top)
}

fn list_anchor(layout: &reprisekit::taskbar::TaskbarLayout, i: usize) -> Rect {
    layout
        .tasks
        .get(i)
        .copied()
        .or(layout.more)
        .unwrap_or_default()
}

/// Where a menu row's icon comes from, so an icon theme change can look it up again.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RowIcon {
    /// Icon files or theme names; the row wears the first that draws.
    Names(Vec<String>),
    Window(WindowId),
}

/// The icons a menu's rows wear.
#[derive(Debug, Default)]
pub(crate) struct RowIcons {
    /// (row, source, px) for every row with a looked-up icon.
    from: Vec<(usize, RowIcon, i32)>,
    /// (row, icon file or theme name, px) for the rows showing a stand-in until a job decodes it.
    waits: Vec<(usize, String, i32)>,
}

/// Puts `art`, icon file or theme name `key` decoded at `px`, on the rows of `items` that `waits`
/// holds for it, and returns those rows. A row's own icon ends its wait on the stand-in shown
/// meanwhile.
fn land_icon(
    items: &mut [MenuItem],
    waits: &mut Vec<(usize, String, i32)>,
    key: &str,
    px: i32,
    art: &Option<Canvas>,
) -> Vec<usize> {
    let mut took = Vec::new();
    waits.retain(|(row, k, p)| {
        if k != key || *p != px {
            return true;
        }
        if let Some(MenuItem::Entry { icon, .. }) = items.get_mut(*row) {
            icon.clone_from(art);
        }
        took.push(*row);
        false
    });
    if key != crate::icon::STAND_IN {
        waits.retain(|(row, k, p)| !(took.contains(row) && k == crate::icon::STAND_IN && *p == px));
    }
    took
}

/// Whether picking `pick` closes the Glass Start menu as well. A menu open
/// with the panel is one of its popups: a pick closes the panel too, but
/// for the panel's own rows, which decide (`start_row`). A menu key never
/// reaches the panel otherwise: Escape (`KeyAct::CloseTopmost`) and Left
/// close menus only.
fn pick_closes_start_panel(pick: &MenuPick) -> bool {
    !matches!(pick, MenuPick::StartPanel(_))
}

/// What a reader calls a menu stack opened with menu `m`.
fn stack_name(m: &Menu) -> String {
    if m.skin == Skin::Options {
        return tr!("start-menu-shut-down-options");
    }
    match &m.kind {
        MenuKind::Entries(_) => tr!("start-menu-start"),
        MenuKind::Documents { dirs: false, .. } => tr!("start-recent-items"),
        MenuKind::Window { .. } => tr!("start-menu-window"),
        MenuKind::Groups { .. } | MenuKind::Programs(_) => tr!("start-menu-all-programs"),
        _ => tr!("start-menu-context"),
    }
}
