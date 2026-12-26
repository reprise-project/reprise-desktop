//! The menu stack on the scene. Layout and drawing come from `startmenu` (reprisekit); this module
//! opens, places, drives and closes menus. Each open menu is a tree in `layers.menu` (a reply
//! field's edit menu in `layers.overlay`), tagged `SceneOwner::Menu(depth)`, holding its shadow (no
//! input) under its buffer. Menus carry no glass, so the glass below never blurs one.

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

/// `rows` index `apps`, the app index as it stood when the menu opened, so a rescan while open does
/// not shift them.
pub struct AppRows {
    apps: Rc<[AppEntry]>,
    rows: Vec<usize>,
    /// What each row shows ([`reprisefs::apps::shown_names`]).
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

    /// None for a Settings page.
    pub fn program(&self, row: usize) -> Option<&AppEntry> {
        let &i = self.rows.get(row)?;
        (i < self.programs).then(|| &self.apps[i])
    }

    /// Its Control Panel row id; None for a program.
    pub fn page(&self, row: usize) -> Option<&str> {
        let &i = self.rows.get(row)?;
        self.pages.get(i.checked_sub(self.programs)?).map(String::as_str)
    }

    /// With the name each row shows.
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
        /// The document folders head the list (Documents, not Recent Items).
        dirs: bool,
        icon_px: i32,
        /// The room beside the row or parent menu it opened from; a longer name is cut with an
        /// ellipsis.
        widest: Option<i32>,
        /// A relist keeps the right edge.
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
    /// From a file search (`filemenu`).
    File {
        commands: Vec<Option<DesktopCommand>>,
        path: PathBuf,
        facts: Box<crate::desktop::FileFacts>,
    },
    /// `button` is the taskbar and the index of its button the list hangs off, so clicking it again
    /// toggles it shut.
    WindowList {
        windows: Vec<WindowId>,
        rows: Vec<Option<WindowListRow>>,
        button: (TreeId, usize),
    },
    JumpList {
        rows: Vec<Option<JumpRow>>,
        target: Box<JumpTarget>,
        button: (TreeId, usize),
    },
    NotifyActions {
        id: u32,
        keys: Vec<String>,
    },
    /// A group's key in the notification history.
    NotifyProgram(String),
    Layouts(Vec<Option<crate::kblayout::Row>>),
    NightLight(Vec<Option<crate::nightlight::Row>>),
    /// A row per share, as `Captures::sharers` listed them.
    Sharing(Vec<crate::capture::Share>),
    /// What each row asks of reprise-login.
    GreeterPower(Vec<repriselogin::greeter::PowerAction>),
    /// In `layers.lock`. `asked`: since when it is the question over unsaved work.
    LockPower {
        rows: Vec<Option<crate::lockpower::LockPower>>,
        asked: Option<Instant>,
    },
    /// The lock's rows, run from the session.
    SecurityPower(Vec<crate::lockpower::LockPower>),
    /// Also for the Shut down options' Restart into ([`crate::restartinto::menu_items`]).
    RestartInto(Vec<crate::restartinto::BootTarget>),
    Dnd(Vec<Option<crate::notifydnd::Row>>),
    StartPanel {
        rows: Vec<Option<StartRow>>,
    },
    TaskOverflow {
        bar: TreeId,
        keys: Vec<TaskKey<WindowId>>,
    },
    /// The Quick Launch band's » menu: each row's launcher file.
    QuickOverflow {
        bar: TreeId,
        files: Vec<String>,
    },
    /// `editmenuview`'s, its rows `editmenu::items`.
    Edit {
        editor: crate::caret::Editor,
    },
}

impl MenuKind {
    /// For [`crate::inputdump`].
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
            MenuKind::LockPower { .. } => "LockPower",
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

/// A menu's rows, each with what it does; None for a separator, a heading and a row that does nothing.
pub type Rows<T> = Vec<(MenuItem, Option<T>)>;

pub fn split<T>(rows: Rows<T>) -> (Vec<MenuItem>, Vec<Option<T>>) {
    rows.into_iter().unzip()
}

/// `State::menu_activate` is a match over this.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuPick {
    Run(Action),
    App(AppEntry),
    Document(PathBuf),
    ClearRecent,
    Window { window: WindowId, row: WindowMenuRow },
    Taskbar(TaskbarCommand),
    Quick { file: String, command: QuickCommand },
    Desktop { command: DesktopCommand, target: Option<IconId> },
    File { command: DesktopCommand, path: PathBuf, facts: crate::desktop::FileFacts },
    WindowList { windows: Vec<WindowId>, row: WindowListRow },
    Jump { row: JumpRow, target: JumpTarget },
    NotifyAction { id: u32, key: String },
    NotifyProgram { key: String, row: crate::notifycenter::ProgramRow },
    Layout(crate::kblayout::Row),
    NightLight(crate::nightlight::Row),
    Sharing(crate::capture::Sharer),
    GreeterPower(repriselogin::greeter::PowerAction),
    LockPower { power: crate::lockpower::LockPower, asked: Option<Instant> },
    SecurityPower(crate::lockpower::LockPower),
    RestartInto(crate::restartinto::BootTarget),
    Dnd(crate::notifydnd::Row),
    StartPanel(StartRow),
    TaskOverflow { bar: TreeId, key: TaskKey<WindowId> },
    Edit { editor: crate::caret::Editor, command: reprisekit::controls::editmenu::Command },
}

impl MenuKind {
    /// The width of `usable`, or a recent files menu's room beside what it opened from.
    pub(crate) fn widest(&self, usable: Rect) -> i32 {
        match self {
            MenuKind::Documents { widest: Some(w), .. } => (*w).min(usable.width),
            _ => usable.width,
        }
    }

    /// None for a row that only opens a menu or does nothing.
    pub fn pick(&self, idx: usize) -> Option<MenuPick> {
        fn at<T: Clone>(rows: &[Option<T>], idx: usize) -> Option<T> {
            rows.get(idx).cloned().flatten()
        }
        Some(match self {
            MenuKind::Entries(entries) => match entries.get(idx)? {
                MenuEntry::Item { target: MenuTarget::Action(a), .. } => MenuPick::Run(a.clone()),
                _ => return None,
            },
            MenuKind::Groups { .. } | MenuKind::Tray { .. } => return None,
            MenuKind::Programs(apps) => MenuPick::App(apps.get(idx)?.clone()),
            MenuKind::Documents { paths, clears: true, .. } if idx + 1 == paths.len() => {
                MenuPick::ClearRecent
            }
            MenuKind::Documents { paths, .. } => MenuPick::Document(at(paths, idx)?),
            MenuKind::Window { window, rows } => {
                MenuPick::Window { window: *window, row: at(rows, idx)? }
            }
            MenuKind::Taskbar { commands } => MenuPick::Taskbar(at(commands, idx)?),
            MenuKind::Quick { file, commands } => {
                MenuPick::Quick { file: file.clone(), command: at(commands, idx)? }
            }
            MenuKind::Desktop { commands, target } => {
                MenuPick::Desktop { command: at(commands, idx)?, target: target.clone() }
            }
            MenuKind::File { commands, path, facts } => MenuPick::File {
                command: at(commands, idx)?,
                path: path.clone(),
                facts: (**facts).clone(),
            },
            MenuKind::WindowList { windows, rows, .. } => {
                MenuPick::WindowList { windows: windows.clone(), row: at(rows, idx)? }
            }
            MenuKind::JumpList { rows, target, .. } => {
                MenuPick::Jump { row: at(rows, idx)?, target: (**target).clone() }
            }
            MenuKind::NotifyActions { id, keys } => {
                MenuPick::NotifyAction { id: *id, key: keys.get(idx)?.clone() }
            }
            MenuKind::NotifyProgram(key) => MenuPick::NotifyProgram {
                key: key.clone(),
                row: crate::notifycenter::program_row(idx)?,
            },
            MenuKind::Layouts(rows) => MenuPick::Layout(at(rows, idx)?),
            MenuKind::NightLight(rows) => MenuPick::NightLight(at(rows, idx)?),
            MenuKind::Sharing(shares) => MenuPick::Sharing(shares.get(idx)?.sharer.clone()),
            MenuKind::GreeterPower(rows) => MenuPick::GreeterPower(*rows.get(idx)?),
            MenuKind::LockPower { rows, asked } => {
                MenuPick::LockPower { power: at(rows, idx)?, asked: *asked }
            }
            MenuKind::SecurityPower(rows) => MenuPick::SecurityPower(*rows.get(idx)?),
            MenuKind::RestartInto(targets) => {
                MenuPick::RestartInto(crate::restartinto::target_at(targets, idx)?)
            }
            MenuKind::Dnd(rows) => MenuPick::Dnd(at(rows, idx)?),
            MenuKind::StartPanel { rows } => MenuPick::StartPanel(at(rows, idx)?),
            MenuKind::TaskOverflow { bar, keys } => {
                MenuPick::TaskOverflow { bar: *bar, key: *keys.get(idx)? }
            }
            MenuKind::QuickOverflow { files, .. } => {
                MenuPick::Quick { file: files.get(idx)?.clone(), command: QuickCommand::Open }
            }
            MenuKind::Edit { editor } => MenuPick::Edit {
                editor: *editor,
                command: reprisekit::controls::editmenu::command(&[idx])?,
            },
        })
    }

    pub fn tip(&self, idx: usize) -> Option<String> {
        match self {
            MenuKind::Entries(entries) => entries.get(idx)?.tip().map(String::from),
            MenuKind::Documents { tips, .. } => tips.get(idx).cloned().flatten(),
            MenuKind::StartPanel { rows } => match rows.get(idx) {
                Some(Some(StartRow::CannotUninstall)) => Some(tr!("start-tip-no-packagekit")),
                Some(Some(StartRow::OnDesktop)) => Some(crate::startmenu::on_desktop_tip()),
                _ => None,
            },
            _ => None,
        }
    }
}

/// See [`State::menu_theme`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Skin {
    Theme,
    /// The Start panel's Shut down options, in the [`Skin::StartPopup`] look.
    Options,
    /// For a program's context menu, Recent Items and the submenus of either
    /// ([`reprisekit::theme::Theme::for_start_popup`]).
    StartPopup,
    /// For the menus the Blue Start menu opens and their folders
    /// ([`reprisekit::interfaces::blue_start_menus`]).
    BlueStart,
}

pub struct Menu {
    pub tree: TreeId,
    buffer: BufferId,
    shadow: BufferId,
    /// How far down from the menu's top its shadow may reach; None shows all of it, 0 none (a Start
    /// menu standing on the bar).
    shadow_floor: Option<i32>,
    /// (width, height, shadow size, floor, scale) of the last upload, the floor in device px: a
    /// hover redraw leaves it, a rescale redraws it.
    shadow_drawn: Option<(i32, i32, i32, i32, i32)>,
    pub layout: MenuLayout,
    pub items: Vec<MenuItem>,
    pub x: i32,
    pub y: i32,
    pub hovered: Option<usize>,
    pub output: Output,
    pub kind: MenuKind,
    pub from: MenuFrom,
    /// For a reader, in place of its kind's name.
    pub name: Option<String>,
    pub parent_row: Option<usize>,
    pub(crate) skin: Skin,
    opened: Instant,
    /// Still running since `opened`.
    opening: Option<Opening>,
    /// Where an unrolling menu draws from `x`, `y` this frame.
    shift: (i32, i32),
    icons: RowIcons,
    /// The row's index and its rename box (`startedit`).
    pub(crate) rename: Option<(usize, reprisekit::textedit::TextEdit)>,
    /// For a Start menu row dragged over this menu (`startedit`).
    pub(crate) drop_mark: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opening {
    Fade,
    Unroll(Edge),
}

/// For a bar on `edge`.
/// A menu from the taskbar, or over the Start panel, keeps an auto-hidden bar shown while it is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuFrom {
    Bar,
    /// Unrolls facing the press, as a context menu elsewhere does.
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
    WindowList(TreeId, usize),
    JumpList(TreeId, usize),
    TaskOverflow(TreeId),
    QuickOverflow(TreeId),
    Other,
}

/// What a relisted menu knows a row by: what it opens, else the row itself.
fn row_keys<T: Clone>(
    rows: &[Option<T>],
    items: &[MenuItem],
) -> Vec<(Option<T>, Option<MenuItem>)> {
    let key = |(r, it): (&Option<T>, &MenuItem)| (r.clone(), r.is_none().then(|| it.clone()));
    rows.iter().zip(items).map(key).collect()
}

/// Puts `new_rows` and their `new_items` in place of `rows` in a `shown` menu; false when they are
/// the same.
fn relist_rows<T: Clone + PartialEq>(
    rows: &mut Vec<Option<T>>,
    new_rows: Vec<Option<T>>,
    (items, layout, hovered): (&mut Vec<MenuItem>, &mut MenuLayout, &mut Option<usize>),
    new_items: Vec<MenuItem>,
    fit: impl Fn(&MenuLayout, &[MenuItem]) -> i32,
) -> bool {
    let (old, new) = (row_keys(rows, items), row_keys(&new_rows, &new_items));
    if old == new {
        return false;
    }
    let column = fit(layout, &new_items);
    relist(items, layout, hovered, &old, &new, new_items, column);
    *rows = new_rows;
    true
}

impl Menu {
    pub(crate) fn rect(&self) -> Rect {
        Rect::new(self.x, self.y, self.layout.width, self.layout.height)
    }

    /// Without the `shift` of a menu that still opens.
    pub(crate) fn row_rect(&self, row: usize) -> Option<Rect> {
        let r = self.layout.rows.get(row)?;
        Some(Rect::new(self.x + r.x, self.y + r.y, r.width, r.height))
    }

    /// Returns whether a row changed. `fit` gives the column width the new rows need
    /// (`MenuLayout::fit_column`).
    pub(crate) fn relist_to(
        &mut self,
        items: Vec<MenuItem>,
        kind: MenuKind,
        icons: RowIcons,
        fit: impl Fn(&MenuLayout, &[MenuItem]) -> i32,
    ) -> bool {
        match (&mut self.kind, kind) {
            (
                MenuKind::Documents { paths, tips, clears, .. },
                MenuKind::Documents {
                    paths: new_paths, tips: new_tips, clears: new_clears, ..
                },
            ) => {
                let (old, new) = (row_keys(paths, &self.items), row_keys(&new_paths, &items));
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
            (
                MenuKind::JumpList { rows, target, .. },
                MenuKind::JumpList { rows: new_rows, target: new_target, .. },
            ) => {
                *target = new_target;
                let shown = (&mut self.items, &mut self.layout, &mut self.hovered);
                if !relist_rows(rows, new_rows, shown, items, fit) {
                    return false;
                }
                self.icons = icons;
            }
            (
                MenuKind::WindowList { rows, windows, .. },
                MenuKind::WindowList { rows: new_rows, windows: new_windows, .. },
            ) => {
                *windows = new_windows;
                let shown = (&mut self.items, &mut self.layout, &mut self.hovered);
                if !relist_rows(rows, new_rows, shown, items, fit) {
                    return false;
                }
                self.icons = icons;
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
impl Menu {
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
/// At 100% text: an icon and about 20 characters. A narrower menu does not stand beside its row or
/// parent menu.
pub(crate) const RECENT_LEAST: i32 = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuPending {
    Open { depth: usize, row: usize },
    CloseAbove { depth: usize },
}

/// A menu `size` big, hung off Start at `start` on bar `p`. Along the bottom or top it is flush
/// with Start's left edge and kept inside `area`; beside a side bar it is level with Start's top
/// (`barplace::beside_on_output`). A hidden auto-hidden bar's menu stands on its reveal line.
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
    layout.tasks.get(i).copied().or(layout.more).unwrap_or_default()
}

/// Kept so an icon theme change can look the icon up again.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RowIcon {
    /// The row wears the first that draws.
    Names(Vec<String>),
    Window(WindowId),
}

#[derive(Debug, Default)]
pub(crate) struct RowIcons {
    /// (row, source, px).
    from: Vec<(usize, RowIcon, i32)>,
    /// (row, icon file or theme name, px) of a row showing a stand-in until a job decodes it.
    waits: Vec<(usize, String, i32)>,
}

/// `key`, an icon file or theme name, was decoded at `px`. Returns the rows it went on. A row's own
/// icon ends its wait on the stand-in.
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

/// A menu open with the Glass Start menu is one of its popups: a pick closes the panel too, but for
/// the panel's own rows, which decide (`start_row`).
fn pick_closes_start_panel(pick: &MenuPick) -> bool {
    !matches!(pick, MenuPick::StartPanel(_))
}

/// For a reader; `m` is the menu that opened the stack.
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
