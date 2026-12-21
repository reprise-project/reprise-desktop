//! The Network Connections folder: a task pane beside a Details list of the adapters and saved VPNs, or under Glass the shell layout ([`shell`]). The client is the folder alone, and all coordinates are in it.

use repriseapp::ctxmenu::{Popup, Step};
use repriseapp::detailslist::{List, Press};
use repriseapp::{BTN_MIDDLE, BTN_RIGHT, Ctx, KeyInput};
use reprisekit::access::{ROOT, Tree};
use reprisekit::controls::listview::{self, Column, IconRows};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::taskpane::{self, Body, Section, TaskPane};
use reprisekit::interface::Interface;
use reprisekit::look::Paint;
use reprisekit::pointer::Click;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::keysym;
use reprisekit::tr;
use reprisekit::trayart::NetIcon;
use std::ffi::OsString;

use crate::nm;
use crate::status;

mod shell;
pub use shell::{ME, Part};

pub const CLIENT: (i32, i32) = (792, 470);

/// The folder's own icon, which the crumbs and the details pane show.
pub const PLACE_ICON: &str = "preferences-system-network";

const PANE_W: i32 = 200;
/// The list is borderless: y 1 puts the header's face on y 2 and the body on y 18.
const LIST_X: i32 = 210;
const LIST_Y: i32 = 1;

/// Device Name takes the rest of the body ([`Folder::fit_columns`]), so the columns never overflow into a horizontal scrollbar.
const NAME_W: i32 = 240;
const TYPE_W: i32 = 144;
const STATUS_W: i32 = 144;
const DEVICE_W: i32 = CLIENT.0 - LIST_X - (NAME_W + TYPE_W + STATUS_W);

fn type_lan() -> String {
    tr!("folder-type-lan")
}

fn type_vpn() -> String {
    tr!("folder-type-vpn")
}

const TASKS: usize = 0;
const OTHER: usize = 1;
const DETAILS: usize = 2;

/// Other Places' links in order: each one's icon, and the program and argument it opens.
const OTHER_PLACES: [(&str, Opens); 4] = [
    ("preferences-system", Opens::Settings),
    ("user-home", Opens::Home),
    ("folder-documents", Opens::Documents),
    ("computer", Opens::Computer),
];

#[derive(Clone, Copy)]
enum Opens {
    Settings,
    Home,
    Documents,
    Computer,
}

impl Opens {
    fn label(self) -> String {
        match self {
            Opens::Settings => tr!("folder-control-panel"),
            Opens::Home => reprisefs::places::home_label(),
            Opens::Documents => tr!("folder-documents"),
            Opens::Computer => tr!("folder-computer"),
        }
    }

    fn argv(self) -> Vec<OsString> {
        let explorer = |at: OsString| vec!["reprise-explorer".into(), at];
        match self {
            Opens::Settings => vec!["reprise-settings".into()],
            Opens::Home => explorer(std::env::var_os("HOME").unwrap_or_else(|| "/".into())),
            Opens::Documents => explorer(
                reprisefs::places::user_dir("DOCUMENTS", "Documents")
                    .map_or_else(|| "~".into(), Into::into),
            ),
            Opens::Computer => explorer("Computer".into()),
        }
    }
}

/// One line of the list: a device or a saved VPN, by the object path it came from so a refresh can find it again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Device(String),
    Vpn(String),
}

impl Row {
    fn key(&self) -> &str {
        match self {
            Row::Device(p) | Row::Vpn(p) => p,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    OpenStatus(String),
    Toggle(String),
    Repair(String),
    ViewWireless(String),
    VpnUp(String),
    VpnDown(String),
    VpnProperties(String),
    VpnDelete(String),
    NewWireGuard,
    Import,
    CreateHotspot(String),
    StopHotspot(String),
    /// Saved Network Keys.
    SavedKeys,
    /// Another program to start, from Other Places or the crumbs.
    Spawn(Vec<OsString>),
    /// Text typed into the address that names nothing ([`panel::unknown`](repriseapp::navrow::panel::unknown)).
    NotFound(String),
    /// Read NetworkManager afresh.
    Refresh,
    /// The menus' Rename on a device row: the folder opens the name's edit and never hands this
    /// to the host.
    Rename(String),
    /// Set the `connection.id` of the profile `conn_path` that names `device`'s row.
    RenameProfile {
        device: String,
        conn_path: String,
        name: String,
    },
}

/// The edge (logical px) of the art a row draws at icon edge `icon_px`: the 16 px art grows to
/// 32 once the row has room for it.
pub fn art_px(icon_px: i32) -> i32 {
    if icon_px >= 32 { 32 } else { 16 }
}

/// The list's rows, cells and groups from a snapshot: adapters first, saved VPNs under their own heading; empty without NetworkManager. Icons are left to [`Folder::refresh`], which has the icon theme.
pub fn rows_for(s: &nm::Snapshot) -> (Vec<Row>, Vec<listview::Row>, Vec<listview::Group>) {
    let mut rows = Vec::new();
    let mut cells = Vec::new();
    let mut groups = Vec::new();
    if !s.nm_running {
        return (rows, cells, groups);
    }
    if !s.devices.is_empty() {
        groups.push(listview::Group {
            title: type_lan(),
            first: 0,
        });
    }
    for d in &s.devices {
        rows.push(Row::Device(d.path.clone()));
        cells.push(listview::Row {
            icon: None,
            cells: vec![
                d.name().to_string(),
                type_lan(),
                device_status(d),
                d.product.clone(),
            ],
        });
    }
    if !s.vpns.is_empty() {
        groups.push(listview::Group {
            title: type_vpn(),
            first: s.devices.len(),
        });
    }
    for v in &s.vpns {
        rows.push(Row::Vpn(v.conn_path.clone()));
        cells.push(listview::Row {
            icon: None,
            cells: vec![
                v.name.clone(),
                type_vpn(),
                vpn_status(v),
                nm::vpn_kind_label(&v.kind),
            ],
        });
    }
    (rows, cells, groups)
}

fn device_status(d: &nm::Device) -> String {
    match d.hotspot_line() {
        Some(line) if d.state == nm::State::Connected => line,
        Some(_) => tr!("folder-starting-hotspot"),
        None => status::status_word(d),
    }
}

fn vpn_status(v: &nm::Vpn) -> String {
    match v.state {
        nm::VpnState::Up => tr!("folder-connected"),
        nm::VpnState::Connecting => tr!("folder-connecting"),
        nm::VpnState::Down => tr!("folder-disconnected"),
    }
}

/// The row's context menu and what each row does. A device carries Disable / Status / Repair, then Rename and Properties (its Status sheet), a radio the wireless chooser under a separator; a disabled device offers Enable and greys the rest.
pub fn context_menu(row: &Row, s: &nm::Snapshot) -> (Vec<MenuItem>, Vec<Option<Outcome>>) {
    match row {
        Row::Device(path) => {
            let Some(d) = s.devices.iter().find(|d| &d.path == path) else {
                return (Vec::new(), Vec::new());
            };
            let live = d.managed;
            let mut items = vec![
                item(
                    &if live {
                        tr!("folder-disable")
                    } else {
                        tr!("folder-enable")
                    },
                    true,
                ),
                item(&tr!("folder-status"), live),
                item(&tr!("folder-repair"), live),
                MenuItem::Separator,
                item(&tr!("folder-rename"), d.renamable().is_some()),
                item(&tr!("folder-properties"), live),
            ];
            let mut actions = vec![
                Some(Outcome::Toggle(path.clone())),
                live.then(|| Outcome::OpenStatus(path.clone())),
                live.then(|| Outcome::Repair(path.clone())),
                None,
                d.renamable().map(|_| Outcome::Rename(path.clone())),
                live.then(|| Outcome::OpenStatus(path.clone())),
            ];
            if d.kind == nm::Kind::Wifi {
                items.push(MenuItem::Separator);
                items.push(item(&tr!("folder-view-wireless"), live));
                actions.push(None);
                actions.push(live.then(|| Outcome::ViewWireless(path.clone())));
                if d.hotspot.is_some() {
                    items.push(item(&tr!("folder-stop-hotspot"), true));
                    actions.push(Some(Outcome::StopHotspot(path.clone())));
                } else {
                    items.push(item(&tr!("folder-create-hotspot"), live));
                    actions.push(live.then(|| Outcome::CreateHotspot(path.clone())));
                }
            }
            (items, actions)
        }
        Row::Vpn(conn) => {
            let active = s
                .vpns
                .iter()
                .find(|v| &v.conn_path == conn)
                .is_some_and(nm::Vpn::live);
            let (label, out) = if active {
                (tr!("folder-disconnect"), Outcome::VpnDown(conn.clone()))
            } else {
                (tr!("folder-connect"), Outcome::VpnUp(conn.clone()))
            };
            (
                vec![
                    item(&label, true),
                    MenuItem::Separator,
                    item(&tr!("folder-delete"), true),
                    item(&tr!("folder-properties"), true),
                ],
                vec![
                    Some(out),
                    None,
                    Some(Outcome::VpnDelete(conn.clone())),
                    Some(Outcome::VpnProperties(conn.clone())),
                ],
            )
        }
    }
}

fn hotspot_radio(s: &nm::Snapshot) -> Option<&nm::Device> {
    crate::tray::wifi_device(s).filter(|d| d.managed && d.hotspot.is_none())
}

fn item(label: &str, enabled: bool) -> MenuItem {
    MenuItem::item(label).enabled(enabled)
}

/// The Tasks section: the folder's own tasks, then the selected row's, each with what it does. A
/// task without an outcome greys.
fn tasks(row: Option<&Row>, s: &nm::Snapshot) -> Vec<(String, Option<Outcome>)> {
    let on = |live: bool, o: Outcome| live.then_some(o);
    let mut t = vec![
        (
            tr!("folder-task-wireguard"),
            on(s.nm_running, Outcome::NewWireGuard),
        ),
        (tr!("folder-task-import"), on(s.nm_running, Outcome::Import)),
        (
            tr!("folder-task-hotspot"),
            hotspot_radio(s).map(|d| Outcome::CreateHotspot(d.path.clone())),
        ),
        (tr!("folder-task-keys"), Some(Outcome::SavedKeys)),
    ];
    match row {
        Some(Row::Device(path)) => {
            let Some(d) = s.devices.iter().find(|d| &d.path == path) else {
                return t;
            };
            let (live, p) = (d.managed, || path.clone());
            let toggle = match live {
                true => tr!("folder-task-disable"),
                false => tr!("folder-task-enable"),
            };
            t.push((toggle, Some(Outcome::Toggle(p()))));
            t.push((tr!("folder-task-repair"), on(live, Outcome::Repair(p()))));
            if d.kind == nm::Kind::Wifi {
                t.push((
                    tr!("folder-task-wireless"),
                    on(live, Outcome::ViewWireless(p())),
                ));
            }
            t.push((
                tr!("folder-task-rename"),
                d.renamable().map(|_| Outcome::Rename(p())),
            ));
            t.push((
                tr!("folder-task-status"),
                on(live, Outcome::OpenStatus(p())),
            ));
            t.push((
                tr!("folder-task-properties"),
                on(live, Outcome::OpenStatus(p())),
            ));
        }
        Some(Row::Vpn(conn)) => {
            let active = (s.vpns.iter()).any(|v| &v.conn_path == conn && v.live());
            t.push(match active {
                true => (
                    tr!("folder-task-disconnect"),
                    Some(Outcome::VpnDown(conn.clone())),
                ),
                false => (
                    tr!("folder-task-connect"),
                    Some(Outcome::VpnUp(conn.clone())),
                ),
            });
            t.push((
                tr!("folder-task-delete"),
                Some(Outcome::VpnDelete(conn.clone())),
            ));
            t.push((
                tr!("folder-task-properties"),
                Some(Outcome::VpnProperties(conn.clone())),
            ));
        }
        None => {}
    }
    t
}

fn task_links(row: Option<&Row>, s: &nm::Snapshot) -> Vec<taskpane::Row> {
    (tasks(row, s).into_iter())
        .map(|(text, out)| taskpane::Row {
            icon: None,
            text,
            enabled: out.is_some(),
            shield: false,
        })
        .collect()
}

/// The pane's three sections. Other Places' rows get their icons from [`Folder::wear_icons`].
fn pane_sections() -> Vec<Section> {
    let other = (OTHER_PLACES.iter())
        .map(|(_, o)| taskpane::Row::new(o.label(), None))
        .collect();
    vec![
        Section::links(
            tr!("folder-tasks"),
            task_links(None, &nm::Snapshot::default()),
        ),
        Section::links(tr!("folder-other-places"), other),
        Section::lines(tr!("folder-details"), folder_lines()),
    ]
}

fn details_lines(row: Option<&Row>, s: &nm::Snapshot) -> Vec<(String, bool)> {
    if !s.nm_running {
        return vec![(tr!("folder-nm-not-running"), true)];
    }
    match row {
        Some(Row::Device(path)) => match s.devices.iter().find(|d| &d.path == path) {
            Some(d) => vec![
                (d.name().to_string(), true),
                (tr!("folder-type-lan"), false),
                (device_status(d), false),
            ],
            None => folder_lines(),
        },
        Some(Row::Vpn(conn)) => match s.vpns.iter().find(|v| &v.conn_path == conn) {
            Some(v) => vec![
                (v.name.clone(), true),
                (tr!("folder-type-vpn"), false),
                (vpn_status(v), false),
            ],
            None => folder_lines(),
        },
        None => folder_lines(),
    }
}

fn folder_lines() -> Vec<(String, bool)> {
    vec![
        (tr!("folder-name"), true),
        (tr!("folder-system-folder"), false),
    ]
}

/// The window's model: task pane and list. Nothing here reads the bus; the host owns the snapshot and acts on the [`Outcome`]s.
pub struct Folder {
    pub pane: TaskPane,
    pub list: List<IconRows>,
    /// The rows' icon edge ([`listview::icon_px`] at the text size), which picks their art.
    pub icon_px: i32,
    /// The output scale, which picks the rows' art.
    pub icon_scale: i32,
    /// The interface the rows' art is drawn for ([`status::net_picture`]).
    pub interface: Interface,
    /// The rows shown: under the shell layout, those the search keeps of `all_rows`.
    rows: Vec<Row>,
    all_rows: Vec<Row>,
    all_cells: Vec<listview::Row>,
    /// The open context menu; it shows on popups of its own ([`repriseapp::Extended::popup`]).
    pub popup: Option<Popup<Outcome>>,
    /// The row an open menu acts on, by key: a refresh that drops the row closes the menu.
    popup_for: Option<String>,
    pub shell: shell::Shell,
    /// The folder's own icon at 48 px, for the details pane with nothing selected.
    folder_icon: Option<Canvas>,
    /// [`shell::BIG_ICONS`] at 48 px, for the details pane's selected row.
    big_icons: [Option<Canvas>; 3],
    /// The device and the profile an open name edit renames, as they were when it opened, and the
    /// name it opened on.
    renaming: Option<(String, nm::Profile, String)>,
}

impl Default for Folder {
    fn default() -> Self {
        Folder::new()
    }
}

impl Folder {
    pub fn new() -> Folder {
        let mut shell = shell::Shell::default();
        repriseapp::navrow::panel::set_place(&mut shell.nav, ME);
        Folder {
            pane: TaskPane {
                sections: pane_sections(),
                ..Default::default()
            },
            list: List::new(vec![
                Column::new(&tr!("folder-column-name"), NAME_W),
                Column::new(&tr!("folder-column-type"), TYPE_W),
                Column::new(&tr!("folder-column-status"), STATUS_W),
                Column::new(&tr!("folder-column-device"), DEVICE_W),
            ]),
            icon_px: listview::ICON_PX,
            icon_scale: 1,
            interface: Interface::Classic,
            rows: Vec::new(),
            all_rows: Vec::new(),
            all_cells: Vec::new(),
            popup: None,
            popup_for: None,
            shell,
            folder_icon: None,
            big_icons: Default::default(),
            renaming: None,
        }
    }

    /// Other Places' icons at `pane_px` ([`taskpane::icon_px`] at the text size) and the
    /// details pane's icons, each the `icon` it names at its size.
    pub fn wear_icons(&mut self, pane_px: i32, mut icon: impl FnMut(&str, i32) -> Option<Canvas>) {
        if let Some(Body::Links(rows)) = self.pane.sections.get_mut(OTHER).map(|s| &mut s.body) {
            for (row, (name, _)) in rows.iter_mut().zip(OTHER_PLACES) {
                row.icon = icon(name, pane_px);
            }
        }
        let big = reprisekit::controls::detailspane::ICON;
        self.folder_icon = icon(PLACE_ICON, big);
        self.big_icons = shell::BIG_ICONS.map(|name| icon(name, big));
    }

    /// A new snapshot: rows, icons and Details lines. The selection follows its row's path. `vpn_icon` is the theme's "network-vpn" at [`art_px`]; without it a VPN row gets the wired icon's VPN badge.
    pub fn refresh(&mut self, s: &nm::Snapshot, vpn_icon: Option<Canvas>) {
        let (rows, mut cells, _) = rows_for(s);
        let slot = art_px(self.icon_px);
        let px = slot * self.icon_scale.max(1);
        let art = |icon, vpn| {
            let c = status::net_picture(self.interface, icon, vpn, px);
            let k = (c.width as i32 / slot).max(1);
            c.at_scale(k)
        };
        for (row, cell) in rows.iter().zip(cells.iter_mut()) {
            cell.icon = Some(std::rc::Rc::new(match row {
                Row::Device(path) => match s.devices.iter().find(|d| &d.path == path) {
                    Some(d) => art(status::device_icon(d), false),
                    None => art(NetIcon::Wired, false),
                },
                Row::Vpn(_) => vpn_icon
                    .clone()
                    .unwrap_or_else(|| art(NetIcon::Wired, true)),
            }));
        }
        if let Some(key) = &self.popup_for
            && !rows.iter().any(|r| r.key() == key)
        {
            self.popup = None;
            self.menus_closed();
        }
        self.all_rows = rows;
        self.all_cells = cells;
        self.filter(s);
    }

    /// Scroll the kept selection into view; the host calls it after [`Folder::refresh`], which has no [`Ctx`].
    pub fn follow(&mut self, ctx: &Ctx) {
        let (_, list_r) = self.layout(ctx);
        self.list.follow(list_r, ctx);
    }

    /// Give Device Name what the body has left, so the last column takes the rest. The host calls it on resize.
    pub fn fit_columns(&mut self, ctx: &Ctx) {
        let (_, list_r) = self.layout(ctx);
        self.list.fit_last(list_r, ctx);
    }

    fn set_details(&mut self, s: &nm::Snapshot) {
        let row = self.list.selected().and_then(|i| self.rows.get(i));
        let (links, lines) = (task_links(row, s), details_lines(row, s));
        if let Some(t) = self.pane.sections.get_mut(TASKS) {
            t.body = Body::Links(links);
        }
        if let Some(d) = self.pane.sections.get_mut(DETAILS) {
            d.body = Body::Lines(lines);
        }
        self.pane.settle_focus();
        self.sync_shell(s);
    }

    /// The task pane and the list, the pane widening with the text.
    pub fn layout(&self, ctx: &Ctx) -> (Rect, Rect) {
        if let Some(sl) = self.shell_layout(ctx) {
            return (Rect::new(0, 0, 0, 0), sl.list);
        }
        let (w, h) = ctx.size;
        let (pane_w, list_x) = (ctx.theme.text.len(PANE_W), ctx.theme.text.len(LIST_X));
        (
            Rect::new(0, 0, pane_w, h),
            Rect::new(list_x, LIST_Y, (w - list_x).max(1), (h - LIST_Y).max(1)),
        )
    }

    #[cfg(test)]
    pub fn row(&self, i: usize) -> Option<&Row> {
        self.rows.get(i)
    }

    pub fn wheel(&mut self, rows: i32, ctx: &Ctx) -> Outcome {
        let (_, list_r) = self.layout(ctx);
        redraw(self.list.wheel(rows, list_r, ctx))
    }

    pub fn wheel_across(&mut self, cols: i32, ctx: &Ctx) -> Outcome {
        let (_, list_r) = self.layout(ctx);
        redraw(self.list.wheel_across(cols, list_r, ctx))
    }

    /// A pointer press. An open menu takes every press; one outside closes it and is eaten. Otherwise the right button selects and opens the row's menu, a double click opens a device's Status window or toggles a VPN, a single click selects.
    pub fn press(&mut self, at: Click, button: u32, s: &nm::Snapshot, ctx: &Ctx) -> Outcome {
        let (x, y) = (at.x, at.y);
        if let Some(p) = self.popup.as_mut() {
            let step = p.press(x, y, ctx);
            return self.popup_step(step, s);
        }
        let (pane_r, list_r) = self.layout(ctx);
        if let Some((i, _)) = &self.list.view.edit {
            let lay = self.list.layout(list_r, ctx);
            let r = (self.list.view).edit_box(&lay, *i, &ctx.text, ctx.theme.fonts.size_px);
            if r.contains(x, y) {
                return match button {
                    BTN_MIDDLE => redraw(self.list.rename_middle_press(x, y, list_r, ctx)),
                    _ => Outcome::None,
                };
            }
            let out = self.commit_rename();
            if out != Outcome::Redraw {
                return out;
            }
        }
        if list_r.contains(x, y) {
            self.pane.focus = None;
            let press = self.list.press(at, button, list_r, ctx);
            if matches!(
                press,
                Press::Row(_) | Press::Activate(_) | Press::Background
            ) {
                self.set_details(s);
            }
            return match press {
                Press::Row(i) if button == BTN_RIGHT => {
                    self.open_popup(i, x, y, s, ctx, false);
                    Outcome::Redraw
                }
                Press::Activate(i) => self.activate(i, s),
                Press::Row(_) | Press::Background | Press::Column(_) | Press::Redraw => {
                    Outcome::Redraw
                }
                Press::None => Outcome::None,
            };
        }
        if pane_r.contains(x, y) {
            let lay = taskpane::layout(
                &self.pane,
                &ctx.text,
                ctx.theme.fonts.size_px,
                pane_r,
                &ctx.theme.controls(),
            );
            let hit = taskpane::hit(&self.pane, &lay, x, y);
            let ev = self.pane.click(hit, &lay);
            return self.pane_event(ev, s);
        }
        Outcome::None
    }

    /// What a task pane link or header does, clicked or pressed.
    fn pane_event(&mut self, ev: taskpane::Event, s: &nm::Snapshot) -> Outcome {
        match ev {
            taskpane::Event::Row(OTHER, i) => OTHER_PLACES
                .get(i)
                .map_or(Outcome::None, |(_, o)| Outcome::Spawn(o.argv())),
            taskpane::Event::None => Outcome::None,
            taskpane::Event::Row(TASKS, i) => {
                let row = self.list.selected().and_then(|i| self.rows.get(i));
                match tasks(row, s).into_iter().nth(i).and_then(|(_, o)| o) {
                    Some(Outcome::Rename(_)) => self.begin_rename(s),
                    out => out.unwrap_or(Outcome::None),
                }
            }
            _ => Outcome::Redraw,
        }
    }

    /// Outside the shell layout, Tab and F6 trade the keyboard between the list and the task
    /// pane ([`TaskPane::tab_key`]), and the pane takes its keys while it holds it. `None` for the
    /// list's keys.
    fn pane_key(&mut self, k: &KeyInput, s: &nm::Snapshot, ctx: &Ctx) -> Option<Outcome> {
        if k.mods.ctrl || k.mods.alt || self.shell_layout(ctx).is_some() {
            return None;
        }
        let ev = match self.pane.tab_key(k.sym, k.mods.shift) {
            true => taskpane::Event::Redraw,
            false if self.pane.focus.is_some() => self.pane.key(k.sym)?,
            false => return None,
        };
        if ev == taskpane::Event::Redraw {
            let (pane_r, _) = self.layout(ctx);
            let px = ctx.theme.fonts.size_px;
            let lay = taskpane::layout(&self.pane, &ctx.text, px, pane_r, &ctx.theme.controls());
            self.pane.reveal(&lay);
        }
        Some(self.pane_event(ev, s))
    }

    /// Pointer motion: an open menu lights its rows; otherwise the list's held thumb or divider drags and its parts light. Device Name keeps filling the body as a divider moves.
    pub fn motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> Outcome {
        if let Some(p) = self.popup.as_mut() {
            return redraw(p.motion(x, y, ctx));
        }
        let (_, list_r) = self.layout(ctx);
        let moved = self.list.motion(x, y, list_r, ctx);
        if moved {
            self.fit_columns(ctx);
        }
        redraw(moved)
    }

    pub fn leave(&mut self, ctx: &Ctx) -> Outcome {
        redraw(self.list.leave(ctx))
    }

    pub fn release(&mut self, button: u32, ctx: &Ctx) -> Outcome {
        self.list.rename_release(button);
        redraw(self.list.release(ctx).redraw)
    }

    /// A key. An open menu takes the menu keys, and Tab and F6 move between the list and the task
    /// pane; on the list the arrows, Home, End and the page keys step it, Enter acts as a double
    /// click, and Shift+F10 or the Menu key opens the row's menu.
    pub fn key(&mut self, k: &KeyInput, s: &nm::Snapshot, ctx: &Ctx) -> Outcome {
        if let Some(p) = self.popup.as_mut() {
            let step = p.key(k, ctx);
            return self.popup_step(step, s);
        }
        if self.list.view.edit.is_some() {
            match k.sym {
                keysym::RETURN | keysym::KP_ENTER | keysym::TAB => return self.commit_rename(),
                keysym::ESCAPE => {
                    self.list.view.edit = None;
                    return Outcome::Redraw;
                }
                _ => {}
            }
            if let (Some(key), Some((_, ed))) = (k.edit.clone(), self.list.view.edit.as_mut()) {
                ed.key(key);
            }
            return Outcome::Redraw;
        }
        if let Some(out) = self.shell_key(k, s, ctx) {
            return out;
        }
        if self.part() != Part::List {
            return Outcome::None;
        }
        if let Some(out) = self.pane_key(k, s, ctx) {
            return out;
        }
        if self.pane.focus.is_some() {
            return Outcome::None;
        }
        let (_, list_r) = self.layout(ctx);
        if let Some(moved) = self.list.key(k, list_r, ctx) {
            self.set_details(s);
            return redraw(moved);
        }
        match k.sym {
            keysym::RETURN | keysym::KP_ENTER if k.mods.alt => match self.list.selected() {
                Some(i) => self.properties(i, s),
                None => Outcome::None,
            },
            keysym::RETURN | keysym::KP_ENTER => match self.list.selected() {
                Some(i) => self.activate(i, s),
                None => Outcome::None,
            },
            keysym::MENU => self.keyboard_menu(list_r, s, ctx),
            keysym::F10 if k.mods.shift => self.keyboard_menu(list_r, s, ctx),
            keysym::F2 => self.begin_rename(s),
            _ if k.is_delete() => match self.list.selected().and_then(|i| self.rows.get(i)) {
                Some(Row::Vpn(conn)) => Outcome::VpnDelete(conn.clone()),
                _ => Outcome::None,
            },
            _ => Outcome::None,
        }
    }

    /// Shift+F10 or the Menu key: the selected row's menu under its name, its first row picked.
    fn keyboard_menu(&mut self, list_r: Rect, s: &nm::Snapshot, ctx: &Ctx) -> Outcome {
        let Some(i) = self.list.selected() else {
            return Outcome::None;
        };
        let lay = self.list.layout(list_r, ctx);
        let r = self
            .list
            .view
            .name_rect(&lay, i, &ctx.text, ctx.theme.fonts.size_px);
        self.open_popup(i, r.x, r.bottom(), s, ctx, true);
        redraw(self.popup.is_some())
    }

    pub fn draw(&mut self, c: &mut Canvas, ctx: &Ctx) {
        let sl = self.shell_layout(ctx);
        // The selection greys while the keyboard is off the list or a command's menu is open.
        self.list.view.inactive = match sl {
            Some(_) => self.part() != shell::Part::List || self.shell.cmdbar.menu_open(),
            None => self.pane.focus.is_some(),
        };
        if let Some(sl) = sl {
            self.draw_shell(c, &sl, ctx);
            if let Some(p) = &self.popup {
                p.draw(c, ctx);
            }
            return;
        }
        let (pane_r, list_r) = self.layout(ctx);
        let cs = &ctx.theme.colors;
        let px = ctx.theme.fonts.size_px;
        // The band behind both is `window`: white either side of the
        // pane's sections and up to the list's first column.
        c.fill_rect(c.bounds(), cs.window);
        let pl = taskpane::layout(&self.pane, &ctx.text, px, pane_r, &ctx.theme.controls());
        let paint = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        taskpane::draw(c, &ctx.text, &paint, &self.pane, &pl, px);
        taskpane::draw_gap(
            c,
            &paint,
            &pl,
            Rect::new(
                pane_r.right(),
                pane_r.y,
                list_r.x - pane_r.right(),
                pane_r.height,
            ),
        );
        self.list.draw(c, list_r, ctx);
        if let Some(p) = &self.popup {
            p.draw(c, ctx);
        }
    }

    pub fn access(&self, tree: &mut Tree, ctx: &Ctx) {
        if let Some(sl) = self.shell_layout(ctx) {
            return self.access_shell(tree, &sl, ctx);
        }
        let (pane_r, list_r) = self.layout(ctx);
        let px = ctx.theme.fonts.size_px;
        let pl = taskpane::layout(&self.pane, &ctx.text, px, pane_r, &ctx.theme.controls());
        let pane = taskpane::access(&self.pane, &pl, tree, ROOT);
        let ll = self.list.layout(list_r, ctx);
        let row = self.list.view.access_editing(
            &ll,
            &ctx.text,
            px,
            tree,
            ROOT,
            "connections",
            &tr!("folder-list"),
        );
        let popup = self.popup.as_ref().map(|p| p.access(tree, ROOT));
        tree.set_focus(popup.or(pane).unwrap_or(row));
    }

    fn open_popup(
        &mut self,
        i: usize,
        x: i32,
        y: i32,
        s: &nm::Snapshot,
        ctx: &Ctx,
        by_keyboard: bool,
    ) {
        let Some(row) = self.rows.get(i) else {
            return;
        };
        let (items, actions) = context_menu(row, s);
        let rows = items.into_iter().zip(actions).collect();
        self.popup_for = Some(row.key().to_string());
        self.popup = Popup::open(rows, x, y, ctx, by_keyboard);
    }

    fn popup_step(&mut self, step: Step<Outcome>, s: &nm::Snapshot) -> Outcome {
        match step {
            Step::Chosen(out) => {
                self.popup = None;
                self.menus_closed();
                match out {
                    Some(Outcome::Rename(_)) => self.begin_rename(s),
                    out => out.unwrap_or(Outcome::Redraw),
                }
            }
            Step::Closed => {
                self.popup = None;
                self.menus_closed();
                Outcome::Redraw
            }
            Step::Redraw => Outcome::Redraw,
            Step::None => Outcome::None,
        }
    }

    /// The selected device's name opens for editing, holding the name the row shows; a row with no
    /// profile has nothing to rename.
    fn begin_rename(&mut self, s: &nm::Snapshot) -> Outcome {
        let Some(i) = self.list.selected() else {
            return Outcome::None;
        };
        let Some((d, profile)) = self.device_at(i, s).and_then(|d| Some((d, d.renamable()?)))
        else {
            return Outcome::None;
        };
        self.shell.focus = Part::List;
        self.shell.cmdbar.blur();
        self.pane.focus = None;
        let shown = d.name().to_string();
        self.list.begin_rename(i, &shown);
        self.renaming = Some((d.path.clone(), profile.clone(), shown));
        Outcome::Redraw
    }

    /// The edit closes; a name typed other than the one it opened on, not blank, goes to the host
    /// for the profile the edit opened on.
    pub(super) fn commit_rename(&mut self) -> Outcome {
        let Some((_, ed)) = self.list.view.edit.take() else {
            return Outcome::None;
        };
        let Some((device, profile, shown)) = self.renaming.take() else {
            return Outcome::Redraw;
        };
        let name = ed.text().trim();
        if name.is_empty() || name == shown {
            return Outcome::Redraw;
        }
        Outcome::RenameProfile {
            device,
            conn_path: profile.path,
            name: name.to_string(),
        }
    }

    pub fn editing(&self) -> bool {
        self.list.view.edit.is_some()
    }

    fn device_at<'a>(&self, i: usize, s: &'a nm::Snapshot) -> Option<&'a nm::Device> {
        match self.rows.get(i)? {
            Row::Device(path) => s.devices.iter().find(|d| &d.path == path),
            Row::Vpn(_) => None,
        }
    }

    fn activate(&self, i: usize, s: &nm::Snapshot) -> Outcome {
        match self.rows.get(i) {
            Some(Row::Device(path)) => Outcome::OpenStatus(path.clone()),
            Some(Row::Vpn(conn)) => {
                let active = s
                    .vpns
                    .iter()
                    .find(|v| &v.conn_path == conn)
                    .is_some_and(nm::Vpn::live);
                if active {
                    Outcome::VpnDown(conn.clone())
                } else {
                    Outcome::VpnUp(conn.clone())
                }
            }
            None => Outcome::None,
        }
    }

    /// Alt+Enter: what the row's menu's Properties does, nothing while it greys.
    fn properties(&self, i: usize, s: &nm::Snapshot) -> Outcome {
        match self.rows.get(i) {
            Some(Row::Device(path)) => match s.devices.iter().any(|d| &d.path == path && d.managed)
            {
                true => Outcome::OpenStatus(path.clone()),
                false => Outcome::None,
            },
            Some(Row::Vpn(conn)) => Outcome::VpnProperties(conn.clone()),
            None => Outcome::None,
        }
    }
}

fn redraw(changed: bool) -> Outcome {
    if changed {
        Outcome::Redraw
    } else {
        Outcome::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use repriseapp::BTN_LEFT;
    use reprisekit::classic::widgets::scrollbar_parts;
    use reprisekit::classic::widgets::{Axis, ScrollHit};
    use reprisekit::controls::hosted::Chain;
    use reprisekit::controls::metrics::ControlMetrics;
    use reprisekit::textedit::TextEdit;

    const TASK_WIREGUARD: usize = 0;
    const TASK_IMPORT: usize = 1;
    const TASK_HOTSPOT: usize = 2;
    const TASK_KEYS: usize = 3;
    /// The folder's own tasks, before the selected row's.
    const OWN: usize = 4;

    /// A press that never completes a double click.
    fn one(x: i32, y: i32) -> Click {
        Click {
            x,
            y,
            time: 0,
            double_ms: 0,
        }
    }

    /// A press that completes a double click after a press on the same row.
    fn two(x: i32, y: i32) -> Click {
        Click {
            x,
            y,
            time: 1,
            double_ms: 500,
        }
    }

    /// In client coordinates: the pane's first section border and header top, the list header's face top, the body's left edge, the column dividers, the group rule and the first row's top.
    const SECTION_X: i32 = 12;
    const SECTION_RIGHT: i32 = 198;
    const PANE_HEADER_Y: i32 = 13;
    const LIST_HEADER_Y: i32 = 2;
    const BODY_X: i32 = 210;
    const DIVIDERS: [i32; 3] = [450, 594, 738];
    const BODY_RIGHT: i32 = 792;
    const GROUP_RULE_Y: i32 = 36;
    const ROW_Y: i32 = 49;

    fn ctx() -> Ctx {
        ctx_sized(CLIENT)
    }

    fn ctx_sized(size: (i32, i32)) -> Ctx {
        crate::tests::test_ctx(size)
    }

    fn wired() -> nm::Device {
        nm::Device {
            path: "/dev/1".into(),
            iface: "enp3s0".into(),
            kind: nm::Kind::Wired,
            shell_name: "Local Area Connection".into(),
            product: "e1000e (enp3s0)".into(),
            state: nm::State::Connected,
            managed: true,
            carrier: true,
            ..Default::default()
        }
    }

    fn wireless() -> nm::Device {
        nm::Device {
            path: "/dev/2".into(),
            iface: "wlan0".into(),
            kind: nm::Kind::Wifi,
            shell_name: "Wireless Network Connection".into(),
            product: "iwlwifi (wlan0)".into(),
            state: nm::State::Disconnected,
            managed: true,
            carrier: true,
            ..Default::default()
        }
    }

    fn vpn() -> nm::Vpn {
        nm::Vpn {
            conn_path: "/settings/7".into(),
            name: "Work VPN".into(),
            kind: "openvpn".into(),
            state: nm::VpnState::Down,
        }
    }

    fn snapshot() -> nm::Snapshot {
        nm::Snapshot {
            devices: vec![wired(), wireless()],
            vpns: vec![vpn()],
            primary: Some("/dev/1".into()),
            nm_running: true,
            ..Default::default()
        }
    }

    fn folder() -> Folder {
        let mut f = Folder::new();
        f.refresh(&snapshot(), None);
        f
    }

    fn row_point(f: &Folder, ctx: &Ctx, i: usize) -> (i32, i32) {
        let (_, list_r) = f.layout(ctx);
        let lay = listview::layout(&f.list.view, list_r, &ctx.theme.look.controls_at_100());
        let mut y = lay.body.y + listview::ROW_H / 2;
        for g in &f.list.view.groups {
            if g.first <= i {
                y += listview::GROUP_H;
            }
        }
        (lay.body.x + 20, y + i as i32 * listview::ROW_H)
    }

    #[test]
    fn the_lists_scrollbar_lights_under_the_pointer_and_a_leave_clears_it() {
        use reprisekit::pointer::Interaction;
        let mut ctx = crate::tests::test_ctx((420, 110));
        ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
        let mut f = folder();
        let (_, list_r) = f.layout(&ctx);
        let lay = listview::layout(&f.list.view, list_r, &ctx.theme.look.controls_at_100());
        let sb = lay.scrollbar.expect("a short window scrolls the list");
        let (x, y) = (sb.x + 8, sb.y + 2);
        let up = (Axis::Vertical, ScrollHit::Back);
        assert_eq!(f.motion(x, y, &ctx), Outcome::Redraw);
        assert_eq!(f.list.view.bars.of(up), Interaction::Hot);
        f.press(one(x, y), BTN_LEFT, &snapshot(), &ctx);
        assert_eq!(f.list.view.bars.of(up), Interaction::Pressed);
        assert_eq!(f.release(BTN_LEFT, &ctx), Outcome::Redraw);
        assert_eq!(f.list.view.bars.of(up), Interaction::Hot);
        assert_eq!(f.leave(&ctx), Outcome::Redraw);
        assert_eq!(f.list.view.bars.lit(), None);
    }

    #[test]
    fn the_thumb_drags_the_rows_until_the_release_and_the_track_pages() {
        let ctx = crate::tests::test_ctx((420, 200));
        let vpns = (0..30).map(|i| nm::Vpn {
            conn_path: format!("/settings/{i}"),
            ..vpn()
        });
        let s = nm::Snapshot {
            vpns: vpns.collect(),
            ..snapshot()
        };
        let mut f = Folder::new();
        f.refresh(&s, None);
        let (_, list_r) = f.layout(&ctx);
        let lay = listview::layout(&f.list.view, list_r, &ctx.theme.controls());
        let sb = lay.scrollbar.expect("the VPNs overflow the list");
        let p = scrollbar_parts(
            sb,
            1,
            0,
            lay.rows,
            f.list.view.slots(),
            false,
            lay.thumb_min,
        );
        let thumb = p.thumb.expect("a thumb");
        let (x, y) = (thumb.x + 2, thumb.y + 3);

        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(
            f.motion(x - 60, sb.bottom(), &ctx),
            Outcome::Redraw,
            "off the bar's side it still steers"
        );
        let end = f.list.view.top;
        assert!(end > lay.rows, "the drag reaches the end");
        assert_eq!(f.wheel(1, &ctx), Outcome::None, "nothing lies past the end");
        f.release(BTN_LEFT, &ctx);
        assert_eq!(
            f.motion(x, sb.y, &ctx),
            Outcome::None,
            "the release lets go"
        );
        assert_eq!(f.list.view.top, end);

        // Scrolled past its group titles, the body fits one more row.
        let page = listview::layout(&f.list.view, list_r, &ctx.theme.controls()).rows;
        let back = sb.y + ctx.theme.controls().scroll + 2;
        f.press(one(x, back), BTN_LEFT, &s, &ctx);
        assert_eq!(f.list.view.top, end - page, "the track pages back");
        f.press(one(x, back), BTN_RIGHT, &s, &ctx);
        assert_eq!(
            f.list.view.top,
            end - page,
            "only the left button works the bar"
        );
    }

    #[test]
    fn rows_for_groups_devices_then_vpns() {
        let (rows, cells, groups) = rows_for(&snapshot());
        assert_eq!(
            rows,
            vec![
                Row::Device("/dev/1".into()),
                Row::Device("/dev/2".into()),
                Row::Vpn("/settings/7".into()),
            ]
        );
        assert_eq!(cells.len(), 3);
        assert_eq!(
            groups,
            vec![
                listview::Group {
                    title: type_lan(),
                    first: 0
                },
                listview::Group {
                    title: type_vpn(),
                    first: 2
                },
            ]
        );
        let s = nm::Snapshot {
            vpns: vec![],
            ..snapshot()
        };
        let (rows, _, groups) = rows_for(&s);
        assert_eq!(rows.len(), 2);
        assert_eq!(groups.len(), 1);
        let (rows, cells, groups) = rows_for(&nm::Snapshot::default());
        assert!(rows.is_empty() && cells.is_empty() && groups.is_empty());
        let gone = nm::Snapshot {
            nm_running: false,
            ..snapshot()
        };
        let (rows, cells, groups) = rows_for(&gone);
        assert!(rows.is_empty() && cells.is_empty() && groups.is_empty());
    }

    #[test]
    fn rows_show_the_status_strings() {
        let (_, cells, _) = rows_for(&snapshot());
        assert_eq!(
            cells[0].cells,
            vec![
                "Local Area Connection",
                "LAN or High-Speed Internet",
                "Connected",
                "e1000e (enp3s0)"
            ]
        );
        assert_eq!(
            cells[1].cells,
            vec![
                "Wireless Network Connection",
                "LAN or High-Speed Internet",
                "Not connected",
                "iwlwifi (wlan0)"
            ]
        );
        assert_eq!(
            cells[2].cells,
            vec![
                "Work VPN",
                "Virtual Private Network",
                "Disconnected",
                "OpenVPN"
            ]
        );
        let mut s = snapshot();
        s.vpns[0].state = nm::VpnState::Up;
        s.devices[0].managed = false;
        let (_, cells, _) = rows_for(&s);
        assert_eq!(cells[0].cells[2], "Disabled");
        assert_eq!(cells[2].cells[2], "Connected");
    }

    #[test]
    fn context_menu_for_wired_wifi_vpn() {
        let s = snapshot();
        let labels = |items: &[MenuItem]| -> Vec<String> {
            items
                .iter()
                .map(|i| match i {
                    MenuItem::Entry { label, .. } => label.clone(),
                    MenuItem::Separator | MenuItem::Heading(_) => "-".into(),
                })
                .collect()
        };
        let (items, actions) = context_menu(&Row::Device("/dev/1".into()), &s);
        assert_eq!(
            labels(&items),
            ["Disable", "Status", "Repair", "-", "Rename", "Properties"]
        );
        assert_eq!(
            actions,
            vec![
                Some(Outcome::Toggle("/dev/1".into())),
                Some(Outcome::OpenStatus("/dev/1".into())),
                Some(Outcome::Repair("/dev/1".into())),
                None,
                None,
                Some(Outcome::OpenStatus("/dev/1".into())),
            ],
            "Rename is grey without a profile; Properties opens the Status sheet"
        );
        let (items, actions) = context_menu(&Row::Device("/dev/2".into()), &s);
        assert_eq!(
            labels(&items),
            [
                "Disable",
                "Status",
                "Repair",
                "-",
                "Rename",
                "Properties",
                "-",
                "View Available Wireless Networks",
                "Create Hotspot..."
            ]
        );
        assert_eq!(actions[6], None);
        assert_eq!(actions[7], Some(Outcome::ViewWireless("/dev/2".into())));
        assert_eq!(actions[8], Some(Outcome::CreateHotspot("/dev/2".into())));
        let mut on = s.clone();
        on.devices[1].hotspot = Some("Desk".into());
        let (items, actions) = context_menu(&Row::Device("/dev/2".into()), &on);
        assert_eq!(labels(&items)[8], "Stop Hotspot");
        assert_eq!(actions[8], Some(Outcome::StopHotspot("/dev/2".into())));
        let mut off = s.clone();
        off.devices[0].managed = false;
        let (items, actions) = context_menu(&Row::Device("/dev/1".into()), &off);
        assert_eq!(
            labels(&items),
            ["Enable", "Status", "Repair", "-", "Rename", "Properties"]
        );
        assert!(matches!(items[1], MenuItem::Entry { enabled: false, .. }));
        assert!(matches!(items[2], MenuItem::Entry { enabled: false, .. }));
        assert!(matches!(items[5], MenuItem::Entry { enabled: false, .. }));
        assert_eq!(actions[1..], [None, None, None, None, None]);
        let (items, actions) = context_menu(&Row::Vpn("/settings/7".into()), &s);
        assert_eq!(labels(&items), ["Connect", "-", "Delete", "Properties"]);
        assert_eq!(
            actions,
            vec![
                Some(Outcome::VpnUp("/settings/7".into())),
                None,
                Some(Outcome::VpnDelete("/settings/7".into())),
                Some(Outcome::VpnProperties("/settings/7".into())),
            ]
        );
        let mut up = s.clone();
        up.vpns[0].state = nm::VpnState::Up;
        let (items, actions) = context_menu(&Row::Vpn("/settings/7".into()), &up);
        assert_eq!(labels(&items)[0], "Disconnect");
        assert_eq!(actions[0], Some(Outcome::VpnDown("/settings/7".into())));
        let (items, _) = context_menu(&Row::Device("/dev/gone".into()), &s);
        assert!(items.is_empty());
    }

    #[test]
    fn the_pane_and_the_list_geometry() {
        let ctx = ctx();
        let f = folder();
        let (pane_r, list_r) = f.layout(&ctx);
        assert_eq!(pane_r, Rect::new(0, 0, PANE_W, CLIENT.1));
        assert_eq!(
            list_r,
            Rect::new(LIST_X, LIST_Y, CLIENT.0 - LIST_X, CLIENT.1 - LIST_Y)
        );
        let pl = taskpane::layout(
            &f.pane,
            &ctx.text,
            ctx.theme.fonts.size_px,
            pane_r,
            &ctx.theme.look.controls_at_100(),
        );
        assert_eq!(pl.headers[0].x, SECTION_X);
        assert_eq!(pl.headers[0].right(), SECTION_RIGHT);
        assert_eq!(pl.headers[0].y, PANE_HEADER_Y);
        assert_eq!(f.pane.sections.len(), 3);
        // The borderless list puts its header's face, body, group rule and the group's first row on their rows. The header's rect leads with a highlight row, so it starts a px above the face.
        let ll = listview::layout(&f.list.view, list_r, &ctx.theme.look.controls_at_100());
        assert_eq!(ll.header.y + 1, LIST_HEADER_Y);
        assert_eq!(ll.body.x, BODY_X);
        assert_eq!(ll.body.y, LIST_HEADER_Y + 16, "body y 18");
        let rule = ll.body.y + listview::GROUP_RULE_Y;
        assert_eq!(rule, GROUP_RULE_Y);
        let first_row = ll.body.y + listview::GROUP_H;
        assert_eq!(first_row, ROW_Y);
        let titles: Vec<&str> = f
            .list
            .view
            .columns
            .iter()
            .map(|c| c.title.as_str())
            .collect();
        assert_eq!(titles, ["Name", "Type", "Status", "Device Name"]);
        let mut edges = Vec::new();
        let mut x = ll.body.x;
        for col in &f.list.view.columns {
            x += col.width;
            edges.push(x);
        }
        assert_eq!(edges[..3], DIVIDERS);
        assert_eq!(edges[3], BODY_RIGHT);
        assert_eq!(ll.total_w, ll.body.width, "the columns fill the body");
        assert!(ll.hscroll.is_none(), "nothing to scroll sideways");
        assert!(ll.scrollbar.is_none(), "three rows fit");
        let wide = ctx_sized((CLIENT.0 + 100, CLIENT.1));
        let mut f = f;
        f.fit_columns(&wide);
        assert_eq!(f.list.view.columns[3].width, DEVICE_W + 100);
        let (_, list_r) = f.layout(&wide);
        let ll = listview::layout(&f.list.view, list_r, &ctx.theme.look.controls_at_100());
        assert_eq!(ll.total_w, ll.body.width);
        assert!(ll.hscroll.is_none());
    }

    #[test]
    fn at_200_percent_the_columns_grow_and_device_name_takes_the_rest() {
        let mut ctx = ctx_sized((2 * CLIENT.0, 2 * CLIENT.1));
        ctx.theme = ctx.theme.with_text_size(200);
        ctx.text_size = 200;
        let mut f = Folder::new();
        f.refresh(&snapshot(), None);
        f.fit_columns(&ctx);
        let widths: Vec<i32> = f.list.view.columns.iter().map(|c| c.width).collect();
        assert_eq!(widths, [NAME_W, TYPE_W, STATUS_W, DEVICE_W], "kept at 100%");
        let (_, list_r) = f.layout(&ctx);
        let ll = listview::layout(&f.list.view, list_r, &ctx.theme.controls());
        assert_eq!(ll.col_w(&f.list.view.columns[0]), 2 * NAME_W);
        assert_eq!(ll.total_w, ll.body.width, "the columns fill the body");
        assert!(ll.hscroll.is_none());
    }

    #[test]
    fn refresh_keeps_the_selection_and_writes_the_details() {
        let mut f = folder();
        let lines = |f: &Folder| match &f.pane.sections[DETAILS].body {
            Body::Lines(l) => l.clone(),
            other => panic!("Details is {other:?}"),
        };
        assert_eq!(
            lines(&f),
            vec![
                ("Network Connections".to_string(), true),
                ("System Folder".to_string(), false)
            ]
        );
        f.list.view.selection.set_only(Some(1));
        f.set_details(&snapshot());
        assert_eq!(
            lines(&f),
            vec![
                ("Wireless Network Connection".to_string(), true),
                (type_lan(), false),
                ("Not connected".to_string(), false)
            ]
        );
        let mut s = snapshot();
        s.devices.swap(0, 1);
        f.refresh(&s, None);
        assert_eq!(f.list.view.selection.single(), Some(0));
        assert_eq!(f.row(0), Some(&Row::Device("/dev/2".into())));
        let badge = Canvas::from_pixels(16, 16, vec![0xFF00_80FF; 16 * 16]);
        f.refresh(&s, Some(badge.clone()));
        assert_eq!(f.list.view.rows[2].icon.as_deref(), Some(&badge));
        let art = reprisekit::trayart::TrayArt::Net {
            icon: status::device_icon(&wireless()),
            vpn: false,
            limited: false,
        };
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            f.interface = i;
            for scale in [1, 2, 3] {
                f.icon_scale = scale;
                f.refresh(&s, None);
                let icon = f.list.view.rows[0].icon.as_deref().expect("a device icon");
                assert_eq!(
                    (icon.width, icon.device_size().0),
                    (16, 16 * scale as u32),
                    "under {i:?} at scale {scale} the {} px art fills the 16 px slot",
                    16 * scale
                );
                let drawn = reprisekit::interfaces::tray_art(i, art, 16 * scale);
                assert_eq!(
                    icon,
                    &drawn.at_scale(scale),
                    "under {i:?} the row wears the notification area's picture at scale {scale}"
                );
            }
        }
        f.interface = Interface::Classic;
        f.icon_scale = 1;
        f.refresh(&nm::Snapshot::default(), None);
        assert_eq!(f.list.view.selection.single(), None);
        assert!(f.list.view.rows.is_empty());
        assert_eq!(
            lines(&f),
            vec![("NetworkManager is not running".to_string(), true)]
        );
    }

    #[test]
    fn press_right_selects_and_opens_popup() {
        let ctx = ctx();
        let s = snapshot();
        let mut f = folder();
        let (x, y) = row_point(&f, &ctx, 1);
        assert_eq!(f.press(one(x, y), BTN_RIGHT, &s, &ctx), Outcome::Redraw);
        assert_eq!(f.list.view.selection.single(), Some(1));
        assert!(f.popup.is_some(), "the menu is open");
        let key = |sym| KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        };
        assert_eq!(f.key(&key(keysym::DOWN), &s, &ctx), Outcome::Redraw);
        assert_eq!(
            f.key(&key(keysym::RETURN), &s, &ctx),
            Outcome::Toggle("/dev/2".into())
        );
        assert!(f.popup.is_none(), "picking a row closes the menu");
        f.press(one(x, y), BTN_RIGHT, &s, &ctx);
        assert_eq!(f.key(&key(keysym::ESCAPE), &s, &ctx), Outcome::Redraw);
        assert!(f.popup.is_none());
        f.press(one(x, y), BTN_RIGHT, &s, &ctx);
        assert_eq!(f.press(one(4, 4), BTN_LEFT, &s, &ctx), Outcome::Redraw);
        assert!(f.popup.is_none());
        assert_eq!(
            f.list.view.selection.single(),
            Some(1),
            "the click did not land"
        );
    }

    #[test]
    fn shift_f10_and_the_menu_key_open_the_selected_rows_menu_from_the_keyboard() {
        let ctx = ctx();
        let s = snapshot();
        let mut f = folder();
        let key = |sym, shift| KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods {
                shift,
                ..Default::default()
            },
            edit: None,
        };
        let picked = |f: &Folder| f.popup.as_ref().map(|p| p.chain().levels()[0].hovered);
        f.list.view.selection.set_only(None);
        assert_eq!(f.key(&key(keysym::MENU, false), &s, &ctx), Outcome::None);
        assert_eq!(picked(&f), None, "no row, no menu");
        let (x, y) = row_point(&f, &ctx, 1);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(f.key(&key(keysym::F10, false), &s, &ctx), Outcome::None);
        assert_eq!(picked(&f), None, "F10 alone opens no menu");
        assert_eq!(f.key(&key(keysym::F10, true), &s, &ctx), Outcome::Redraw);
        assert_eq!(picked(&f), Some(Some(0)), "Shift+F10 picks the first row");
        assert_eq!(
            f.key(&key(keysym::RETURN, false), &s, &ctx),
            Outcome::Toggle("/dev/2".into())
        );
        assert_eq!(f.key(&key(keysym::MENU, false), &s, &ctx), Outcome::Redraw);
        assert_eq!(
            picked(&f),
            Some(Some(0)),
            "the Menu key picks the first row"
        );
        f.key(&key(keysym::ESCAPE, false), &s, &ctx);
        f.press(one(x, y), BTN_RIGHT, &s, &ctx);
        assert_eq!(picked(&f), Some(None), "a right click picks no row");
    }

    #[test]
    fn clicks_and_keys_open_what_the_row_is() {
        let ctx = ctx();
        let mut s = snapshot();
        let mut f = folder();
        let (x, y) = row_point(&f, &ctx, 0);
        assert_eq!(f.press(one(x, y), BTN_LEFT, &s, &ctx), Outcome::Redraw);
        assert_eq!(f.list.view.selection.single(), Some(0));
        assert_eq!(
            f.press(two(x, y), BTN_LEFT, &s, &ctx),
            Outcome::OpenStatus("/dev/1".into())
        );
        let (x, y) = row_point(&f, &ctx, 2);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(
            f.press(two(x, y), BTN_LEFT, &s, &ctx),
            Outcome::VpnUp("/settings/7".into())
        );
        s.vpns[0].state = nm::VpnState::Up;
        f.refresh(&s, None);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(
            f.press(two(x, y), BTN_LEFT, &s, &ctx),
            Outcome::VpnDown("/settings/7".into())
        );
        let key = |sym| KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        };
        f.list.view.selection.set_only(None);
        f.list.view.selection.focus = None;
        assert_eq!(f.key(&key(keysym::DOWN), &s, &ctx), Outcome::Redraw);
        assert_eq!(f.list.view.selection.single(), Some(0));
        assert_eq!(
            f.key(&key(keysym::RETURN), &s, &ctx),
            Outcome::OpenStatus("/dev/1".into())
        );
        assert_eq!(f.key(&key(keysym::DELETE), &s, &ctx), Outcome::None);
    }

    #[test]
    fn delete_with_ctrl_or_alt_held_deletes_no_vpn() {
        let ctx = ctx();
        let s = snapshot();
        let mut f = folder();
        let (x, y) = row_point(&f, &ctx, 2);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        let key = |ctrl, shift, alt| KeyInput {
            sym: keysym::DELETE,
            utf8: None,
            mods: repriseapp::Mods { ctrl, shift, alt },
            edit: None,
        };
        for (ctrl, alt) in [(true, true), (true, false), (false, true)] {
            for shift in [false, true] {
                let k = key(ctrl, shift, alt);
                assert_eq!(f.key(&k, &s, &ctx), Outcome::None, "{:?}", k.mods);
            }
        }
        assert_eq!(
            f.key(&key(false, false, false), &s, &ctx),
            Outcome::VpnDelete("/settings/7".into())
        );
    }

    #[test]
    fn alt_enter_opens_the_rows_properties_and_leaves_a_vpn_as_it_is() {
        let ctx = ctx();
        let mut s = snapshot();
        let mut f = folder();
        let alt_enter = KeyInput {
            sym: keysym::RETURN,
            utf8: None,
            mods: repriseapp::Mods {
                alt: true,
                ..Default::default()
            },
            edit: None,
        };
        select(&mut f, &s, 2);
        assert_eq!(
            f.key(&alt_enter, &s, &ctx),
            Outcome::VpnProperties("/settings/7".into())
        );
        select(&mut f, &s, 0);
        assert_eq!(
            f.key(&alt_enter, &s, &ctx),
            Outcome::OpenStatus("/dev/1".into())
        );
        s.devices[0].managed = false;
        f.refresh(&s, None);
        select(&mut f, &s, 0);
        assert_eq!(
            f.key(&alt_enter, &s, &ctx),
            Outcome::None,
            "a disabled device's Properties greys"
        );
    }

    #[test]
    fn the_network_tasks_and_other_places_are_live_and_headers_fold() {
        let ctx = ctx();
        let s = snapshot();
        let mut f = folder();
        let (pane_r, _) = f.layout(&ctx);
        let lay = taskpane::layout(
            &f.pane,
            &ctx.text,
            ctx.theme.fonts.size_px,
            pane_r,
            &ctx.theme.look.controls_at_100(),
        );
        let mut click = |r: Rect| f.press(one(r.x + 2, r.y + 2), BTN_LEFT, &s, &ctx);
        assert_eq!(
            click(lay.rows[TASKS][TASK_WIREGUARD]),
            Outcome::NewWireGuard
        );
        assert_eq!(click(lay.rows[TASKS][TASK_IMPORT]), Outcome::Import);
        assert_eq!(
            click(lay.rows[TASKS][TASK_HOTSPOT]),
            Outcome::CreateHotspot("/dev/2".into()),
            "the radio"
        );
        assert_eq!(click(lay.rows[TASKS][TASK_KEYS]), Outcome::SavedKeys);
        assert_eq!(
            click(lay.rows[OTHER][0]),
            Outcome::Spawn(vec!["reprise-settings".into()]),
            "Control Panel opens Settings"
        );
        assert_eq!(
            click(lay.rows[OTHER][3]),
            Outcome::Spawn(vec!["reprise-explorer".into(), "Computer".into()])
        );
        let mut on = s.clone();
        on.devices[1].hotspot = Some("Desk".into());
        on.devices[1].state = nm::State::Connected;
        f.refresh(&on, None);
        assert!(matches!(
            &f.pane.sections[TASKS].body,
            Body::Links(rows) if !rows[TASK_HOTSPOT].enabled
        ));
        assert_eq!(
            f.list.view.rows[1].cells[2], "Hotspot: Desk",
            "the radio's Status cell"
        );
        on.devices[1].hotspot_clients = Some(2);
        f.refresh(&on, None);
        assert_eq!(f.list.view.rows[1].cells[2], "Hotspot: Desk (2 devices)");
        let head = lay.headers[0];
        assert_eq!(
            f.press(one(head.x + 2, head.y + 2), BTN_LEFT, &s, &ctx),
            Outcome::Redraw
        );
        assert!(!f.pane.sections[0].open, "the header folded the section");
    }

    #[test]
    fn tab_walks_the_task_pane_from_the_list_and_enter_runs_a_link() {
        use reprisekit::access::accesskit::Role;
        use reprisekit::controls::taskpane::Stop;
        let (ctx, s) = (ctx(), snapshot());
        let mut f = folder();
        let press = |f: &mut Folder, sym: u32, shift: bool| {
            let k = KeyInput {
                sym,
                utf8: None,
                mods: repriseapp::Mods {
                    shift,
                    ..Default::default()
                },
                edit: None,
            };
            f.key(&k, &s, &ctx)
        };
        let greyed = |f: &mut Folder| {
            f.draw(&mut Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32), &ctx);
            f.list.view.inactive
        };
        let focused = |f: &Folder| {
            let mut tree = Tree::window("folder", CLIENT);
            f.access(&mut tree, &ctx);
            let n = tree.get(tree.focus()).expect("a focused node");
            (n.role(), tree.name_of(n))
        };
        assert_eq!(press(&mut f, keysym::TAB, false), Outcome::Redraw);
        assert_eq!(f.pane.focus, Some(Stop::Header(TASKS)));
        assert!(
            greyed(&mut f),
            "the list greys while the pane holds the keyboard"
        );
        let title = f.pane.sections[TASKS].title.clone();
        assert_eq!(focused(&f), (Role::Group, Some(title)));
        press(&mut f, keysym::DOWN, false);
        assert_eq!(f.pane.focus, Some(Stop::Row(TASKS, TASK_WIREGUARD)));
        let link = task_texts(&f)[TASK_WIREGUARD].0.clone();
        assert_eq!(focused(&f), (Role::Link, Some(link)));
        assert_eq!(
            f.list.selected(),
            None,
            "Down in the pane leaves the list unselected"
        );
        assert_eq!(press(&mut f, keysym::RETURN, false), Outcome::NewWireGuard);
        press(&mut f, keysym::TAB, true);
        assert_eq!(f.pane.focus, Some(Stop::Header(TASKS)));
        press(&mut f, keysym::TAB, true);
        assert_eq!(
            f.pane.focus, None,
            "Shift+Tab past the first stop gives the list back"
        );
        assert!(!greyed(&mut f));
        press(&mut f, keysym::DOWN, false);
        assert_eq!(f.list.selected(), Some(0), "the list takes Down again");
        assert_eq!(press(&mut f, keysym::F6, false), Outcome::Redraw);
        assert_eq!(f.pane.focus, Some(Stop::Header(TASKS)));
        assert_eq!(press(&mut f, keysym::DELETE, false), Outcome::None);
        press(&mut f, keysym::F6, false);
        assert_eq!(f.pane.focus, None);
    }

    fn task_texts(f: &Folder) -> Vec<(String, bool)> {
        match &f.pane.sections[TASKS].body {
            Body::Links(rows) => rows.iter().map(|r| (r.text.clone(), r.enabled)).collect(),
            Body::Lines(_) => Vec::new(),
        }
    }

    fn select(f: &mut Folder, s: &nm::Snapshot, i: usize) {
        f.list.view.selection.set_only(Some(i));
        f.set_details(s);
    }

    #[test]
    fn a_vpn_coming_up_reads_connecting_and_offers_disconnect() {
        let mut s = snapshot();
        s.vpns[0].state = nm::VpnState::Connecting;
        let row = Row::Vpn("/settings/7".into());
        assert_eq!(details_lines(Some(&row), &s)[2].0, "Connecting");
        assert_eq!(
            tasks(Some(&row), &s)[OWN],
            (
                "Disconnect this VPN".to_string(),
                Some(Outcome::VpnDown("/settings/7".into()))
            )
        );
        let (_, actions) = context_menu(&row, &s);
        assert_eq!(actions[0], Some(Outcome::VpnDown("/settings/7".into())));
    }

    #[test]
    fn the_selected_connection_adds_its_tasks_and_each_does_what_its_menu_does() {
        let ctx = ctx();
        let mut s = snapshot();
        s.devices[0] = named(wired(), "Office");
        let mut f = folder();
        f.refresh(&s, None);
        assert_eq!(
            task_texts(&f).len(),
            OWN,
            "nothing selected: the folder's own"
        );
        select(&mut f, &s, 0);
        let names: Vec<String> = task_texts(&f)[OWN..].iter().map(|t| t.0.clone()).collect();
        assert_eq!(
            names,
            [
                "Disable this network device",
                "Repair this connection",
                "Rename this connection",
                "View status of this connection",
                "Change settings of this connection"
            ]
        );
        let (pane_r, _) = f.layout(&ctx);
        let controls = ctx.theme.look.controls_at_100();
        let lay = taskpane::layout(
            &f.pane,
            &ctx.text,
            ctx.theme.fonts.size_px,
            pane_r,
            &controls,
        );
        let click = |f: &mut Folder, j: usize| {
            let r = lay.rows[TASKS][j];
            f.press(one(r.x + 2, r.y + 2), BTN_LEFT, &s, &ctx)
        };
        let dev = || "/dev/1".to_string();
        assert_eq!(click(&mut f, OWN), Outcome::Toggle(dev()));
        assert_eq!(click(&mut f, OWN + 1), Outcome::Repair(dev()));
        assert_eq!(click(&mut f, OWN + 3), Outcome::OpenStatus(dev()));
        assert_eq!(
            click(&mut f, OWN + 4),
            Outcome::OpenStatus(dev()),
            "Properties"
        );
        assert_eq!(click(&mut f, OWN + 2), Outcome::Redraw);
        assert!(f.list.view.edit.is_some(), "Rename opens the name's edit");
        f.list.view.edit = None;

        select(&mut f, &s, 1);
        let names: Vec<String> = task_texts(&f)[OWN..].iter().map(|t| t.0.clone()).collect();
        assert_eq!(names[2], "View available wireless networks", "a radio");
        assert!(!task_texts(&f)[OWN + 3].1, "Rename greys without a profile");

        select(&mut f, &s, 2);
        assert_eq!(
            task_texts(&f)[OWN..],
            [
                ("Connect this VPN".to_string(), true),
                ("Delete this connection".to_string(), true),
                ("Change settings of this connection".to_string(), true)
            ]
        );
        let lay = taskpane::layout(
            &f.pane,
            &ctx.text,
            ctx.theme.fonts.size_px,
            pane_r,
            &controls,
        );
        let r = lay.rows[TASKS][OWN + 2];
        assert_eq!(
            f.press(one(r.x + 2, r.y + 2), BTN_LEFT, &s, &ctx),
            Outcome::VpnProperties("/settings/7".into())
        );

        s.devices[0].managed = false;
        f.refresh(&s, None);
        select(&mut f, &s, 0);
        let got: Vec<bool> = task_texts(&f)[OWN..].iter().map(|t| t.1).collect();
        assert_eq!(task_texts(&f)[OWN].0, "Enable this network device");
        assert_eq!(got, [true, false, true, false, false], "a disabled device");
    }

    #[test]
    fn the_classic_and_blue_folders_pin_a_selected_device_and_vpn() {
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let mut s = snapshot();
        s.devices[0] = named(wired(), "Office");
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue] {
            let mut ctx = ctx();
            ctx.theme = reprisekit::interfaces::theme_for(i);
            ctx.text = reprisekit::text::TextRenderer::load(&ctx.theme.fonts).into();
            for (name, row) in [("device", 0), ("vpn", 2)] {
                let mut f = Folder::new();
                f.interface = i;
                // The home link names $USER.
                if let Body::Links(rows) = &mut f.pane.sections[OTHER].body {
                    rows[1].text = "Home".into();
                }
                f.refresh(&s, None);
                select(&mut f, &s, row);
                for d in [1, 2] {
                    let mut c = Canvas::with_scale(CLIENT.0 as u32, CLIENT.1 as u32, d);
                    ctx.at_scale(d, |ctx| f.draw(&mut c, ctx));
                    got.push((
                        format!("{} {name} @{d}", i.as_str()),
                        reprisekit::pins::fnv(&c),
                    ));
                }
            }
        }
        let pins = reprisekit::crate_dir!().join("tests/pins/folder.txt");
        reprisekit::pins::check_file(&pins, &got);
    }

    /// At 200% Classic's and Blue's Other Places wear icons as tall as their grown links, beside
    /// rows that wear the 32 px art.
    #[test]
    fn at_200_percent_the_classic_and_blue_folders_pin_their_grown_icons() {
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let s = snapshot();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue] {
            let mut ctx = ctx_sized((2 * CLIENT.0, 2 * CLIENT.1));
            ctx.theme = reprisekit::interfaces::theme_for(i).with_text_size(200);
            ctx.text = reprisekit::text::TextRenderer::load(&ctx.theme.fonts).into();
            let mut f = Folder::new();
            f.interface = i;
            if let Body::Links(rows) = &mut f.pane.sections[OTHER].body {
                rows[1].text = "Home".into();
            }
            let mut asked = Vec::new();
            f.wear_icons(taskpane::icon_px(ctx.theme.text), |name, px| {
                asked.push(px);
                let mut c = Canvas::new(px as u32, px as u32);
                let shade = 0x40 + 0x18 * asked.len().min(7) as u8;
                c.fill_rect(c.bounds(), reprisekit::theme::Color::rgb(shade, 0x80, 0x40));
                (name != PLACE_ICON).then_some(c)
            });
            assert_eq!(
                asked[..OTHER_PLACES.len()],
                [32; 4],
                "Other Places' icons are 32 px"
            );
            f.icon_px = listview::icon_px(ctx.theme.text);
            f.refresh(&s, None);
            for d in [1, 2] {
                let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, d);
                ctx.at_scale(d, |ctx| f.draw(&mut c, ctx));
                got.push((format!("{} @{d}", i.as_str()), reprisekit::pins::fnv(&c)));
            }
        }
        let pins = reprisekit::crate_dir!().join("tests/pins/folder_200.txt");
        reprisekit::pins::check_file(&pins, &got);
    }

    #[test]
    fn the_wheel_and_the_scrollbar_move_the_list() {
        let ctx = ctx_sized((CLIENT.0, 120));
        let mut f = Folder::new();
        let mut s = snapshot();
        for i in 0..8 {
            s.devices.push(nm::Device {
                path: format!("/dev/x{i}"),
                ..wired()
            });
        }
        f.refresh(&s, None);
        f.fit_columns(&ctx);
        let (_, list_r) = f.layout(&ctx);
        let lay = listview::layout(&f.list.view, list_r, &ctx.theme.look.controls_at_100());
        let sb = lay.scrollbar.expect("a vertical bar");
        assert_eq!(f.wheel(3, &ctx), Outcome::Redraw);
        assert_eq!(f.list.view.top, 3);
        assert_eq!(f.wheel(-3, &ctx), Outcome::Redraw);
        assert_eq!(f.list.view.top, 0);
        assert_eq!(f.wheel(-1, &ctx), Outcome::None, "already at the top");
        assert_eq!(
            f.press(one(sb.x + 2, sb.y + 3), BTN_LEFT, &s, &ctx),
            Outcome::None,
            "the up arrow at the top scrolls nothing"
        );
        assert_eq!(
            f.press(one(sb.x + 2, sb.bottom() - 3), BTN_LEFT, &s, &ctx),
            Outcome::Redraw
        );
        assert_eq!(f.list.view.top, 1);
        let below = f.list.view.top;
        assert_eq!(
            f.press(one(sb.x + 2, sb.bottom() - 30), BTN_LEFT, &s, &ctx),
            Outcome::Redraw
        );
        assert!(f.list.view.top > below + 1, "the trough paged down");
        let paged = f.list.view.top;
        assert_eq!(
            f.press(
                one(sb.x + 2, sb.y + ControlMetrics::CLASSIC.scroll + 1),
                BTN_LEFT,
                &s,
                &ctx
            ),
            Outcome::Redraw
        );
        assert!(f.list.view.top < paged, "and back up above the thumb");
        assert!(lay.hscroll.is_none());
    }

    /// Writes target/netconn-folder.png, for eyeballing the geometry
    /// above: the same three connections, nothing selected.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_folder() {
        let ctx = ctx();
        let mut f = folder();
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        f.draw(&mut c, &ctx);
        reprisekit::raster::write_preview(&c, "netconn-folder.png");
    }

    #[test]
    fn dragging_the_name_divider_widens_name_and_device_name_takes_the_rest() {
        let ctx = ctx();
        let s = snapshot();
        let mut f = folder();
        f.fit_columns(&ctx);
        let (_, list_r) = f.layout(&ctx);
        let lay = listview::layout(&f.list.view, list_r, &ctx.theme.controls());
        let (x, y) = (DIVIDERS[0], lay.header.y + 4);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(f.motion(x + 30, y, &ctx), Outcome::Redraw);
        f.release(BTN_LEFT, &ctx);
        let widths: Vec<i32> = f.list.view.columns.iter().map(|c| c.width).collect();
        assert_eq!(widths, [NAME_W + 30, TYPE_W, STATUS_W, DEVICE_W - 30]);
        let ll = listview::layout(&f.list.view, list_r, &ctx.theme.controls());
        assert_eq!(ll.total_w, ll.body.width, "the columns still fill the body");
    }

    #[test]
    fn page_down_moves_the_selection_a_page_and_writes_its_details() {
        let ctx = ctx_sized((CLIENT.0, 120));
        let mut s = snapshot();
        for i in 0..8 {
            s.devices.push(nm::Device {
                path: format!("/dev/x{i}"),
                shell_name: format!("Connection {i}"),
                ..wired()
            });
        }
        let mut f = Folder::new();
        f.refresh(&s, None);
        f.list.view.selection.set_only(Some(0));
        let key = |sym| KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        };
        assert_eq!(f.key(&key(keysym::PAGE_DOWN), &s, &ctx), Outcome::Redraw);
        let at = f
            .list
            .view
            .selection
            .single()
            .expect("a row stays selected");
        assert!(at > 1, "PageDown moves past the next row, to row {at}");
        let Body::Lines(lines) = &f.pane.sections[DETAILS].body else {
            panic!("Details shows lines");
        };
        assert_eq!(lines[0].0, s.devices[at].shell_name);
    }

    fn named(mut d: nm::Device, id: &str) -> nm::Device {
        d.profile = Some(nm::Profile {
            path: "/settings/3".into(),
            id: id.into(),
            transient: false,
            ..Default::default()
        });
        d
    }

    fn renaming() -> (Folder, nm::Snapshot, Ctx) {
        let ctx = ctx();
        let mut s = snapshot();
        s.devices[0] = named(wired(), "Wired connection 1");
        let mut f = folder();
        f.refresh(&s, None);
        let (x, y) = row_point(&f, &ctx, 0);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        (f, s, ctx)
    }

    fn key_in(
        f: &mut Folder,
        s: &nm::Snapshot,
        ctx: &Ctx,
        sym: u32,
        edit: Option<reprisekit::textedit::EditKey>,
    ) -> Outcome {
        let k = KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit,
        };
        f.key(&k, s, ctx)
    }

    #[test]
    fn a_wired_row_takes_its_profile_s_name_and_renames_it_from_the_row_menu() {
        let (mut f, s, ctx) = renaming();
        assert_eq!(f.list.view.rows[0].cells[0], "Wired connection 1");
        let (items, actions) = context_menu(&Row::Device("/dev/1".into()), &s);
        assert!(matches!(&items[4], MenuItem::Entry { enabled: true, .. }));
        assert_eq!(actions[4], Some(Outcome::Rename("/dev/1".into())));
        let (x, y) = row_point(&f, &ctx, 0);
        f.press(one(x, y), BTN_RIGHT, &s, &ctx);
        let mut out = Outcome::None;
        for _ in 0..4 {
            out = key_in(&mut f, &s, &ctx, keysym::DOWN, None);
        }
        assert_eq!(out, Outcome::Redraw);
        assert_eq!(
            key_in(&mut f, &s, &ctx, keysym::RETURN, None),
            Outcome::Redraw
        );
        let (_, ed) = f
            .list
            .view
            .edit
            .as_ref()
            .expect("the name opens for editing");
        assert_eq!(ed.text(), "Wired connection 1");
        let typed = reprisekit::textedit::EditKey::Insert("Office".into());
        key_in(&mut f, &s, &ctx, 0, Some(typed));
        assert_eq!(
            key_in(&mut f, &s, &ctx, keysym::RETURN, None),
            Outcome::RenameProfile {
                device: "/dev/1".into(),
                conn_path: "/settings/3".into(),
                name: "Office".into(),
            }
        );
        assert!(!f.editing());
    }

    #[test]
    fn the_name_edit_takes_ctrl_c_x_v_offers_a_pick_and_pastes_a_middle_press_at_the_press() {
        use reprisekit::textedit::EditKey;
        let (mut f, s, ctx) = renaming();
        key_in(&mut f, &s, &ctx, keysym::F2, None);
        let ctrl = |edit| KeyInput {
            sym: 0,
            utf8: None,
            mods: repriseapp::Mods {
                ctrl: true,
                ..Default::default()
            },
            edit: Some(edit),
        };
        fn edit(f: &mut Folder) -> &mut TextEdit {
            &mut f.list.view.edit.as_mut().unwrap().1
        }
        edit(&mut f).set_selection(0, 5);
        assert_eq!(
            f.clipboard(&ctrl(EditKey::Copy), &ctx).copy.as_deref(),
            Some("Wired")
        );
        assert_eq!(
            f.clipboard(&ctrl(EditKey::Cut), &ctx).copy.as_deref(),
            Some("Wired")
        );
        assert!(f.clipboard(&ctrl(EditKey::Paste), &ctx).paste);
        assert_eq!(f.paste("Office\nmore", &s), Outcome::Redraw);
        assert_eq!(edit(&mut f).text(), "Office connection 1");

        edit(&mut f).key(EditKey::Home { select: false });
        edit(&mut f).key(EditKey::Right {
            select: true,
            word: false,
        });
        f.key_up(&KeyInput {
            sym: keysym::SHIFT_L,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        });
        let offered = repriseapp::keys::take_clipboard_for_tests().copy_primary;
        assert_eq!(offered.as_deref(), Some("O"));
        f.key_up(&KeyInput {
            sym: keysym::SHIFT_L,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        });
        assert_eq!(
            repriseapp::keys::take_clipboard_for_tests().copy_primary,
            None,
            "a pick is offered once"
        );

        let (_, list_r) = f.layout(&ctx);
        let lay = f.list.layout(list_r, &ctx);
        let box_r = f
            .list
            .view
            .edit_rect(&lay, 0, &ctx.text, ctx.theme.fonts.size_px);
        let at = (box_r.x + 2, box_r.y + box_r.height / 2);
        assert_eq!(
            f.press(one(at.0, at.1), BTN_MIDDLE, &s, &ctx),
            Outcome::Redraw
        );
        assert!(repriseapp::keys::take_clipboard_for_tests().paste_primary);
        assert_eq!(f.paste("Big ", &s), Outcome::Redraw);
        assert_eq!(edit(&mut f).text(), "Big Office connection 1");

        f.press(one(at.0, at.1), BTN_MIDDLE, &s, &ctx);
        f.commit_rename();
        assert_eq!(f.paste("late", &s), Outcome::None, "the box closed");
    }

    #[test]
    fn a_profile_that_starts_while_the_name_is_open_is_not_the_one_renamed() {
        let (mut f, s, ctx) = renaming();
        key_in(&mut f, &s, &ctx, keysym::F2, None);
        let mut other = s.clone();
        other.devices[0].profile = Some(nm::Profile {
            path: "/settings/9".into(),
            id: "Office".into(),
            transient: false,
            ..Default::default()
        });
        f.refresh(&other, None);
        let typed = reprisekit::textedit::EditKey::Insert("Office".into());
        key_in(&mut f, &other, &ctx, 0, Some(typed));
        assert_eq!(
            key_in(&mut f, &other, &ctx, keysym::RETURN, None),
            Outcome::RenameProfile {
                device: "/dev/1".into(),
                conn_path: "/settings/3".into(),
                name: "Office".into(),
            }
        );
    }

    #[test]
    fn a_profile_netplan_generated_renames_from_the_shown_name() {
        let (mut f, mut s, ctx) = renaming();
        let p = s.devices[0].profile.as_mut().unwrap();
        (p.id, p.generated) = ("netplan-ens18".into(), true);
        f.refresh(&s, None);
        assert_eq!(f.list.view.rows[0].cells[0], "Local Area Connection");
        key_in(&mut f, &s, &ctx, keysym::F2, None);
        let (_, ed) = f.list.view.edit.as_ref().expect("F2 opens the name");
        assert_eq!(ed.text(), "Local Area Connection");
        assert_eq!(
            key_in(&mut f, &s, &ctx, keysym::RETURN, None),
            Outcome::Redraw,
            "the name as shown renames nothing"
        );
        key_in(&mut f, &s, &ctx, keysym::F2, None);
        let typed = reprisekit::textedit::EditKey::Insert("Office".into());
        key_in(&mut f, &s, &ctx, 0, Some(typed));
        assert_eq!(
            key_in(&mut f, &s, &ctx, keysym::RETURN, None),
            Outcome::RenameProfile {
                device: "/dev/1".into(),
                conn_path: "/settings/3".into(),
                name: "Office".into(),
            }
        );
    }

    #[test]
    fn an_external_or_volatile_profile_greys_rename_and_f2_opens_nothing() {
        assert!(nm::transient(0x8) && nm::transient(0x4 | 0x2));
        assert!(
            !nm::transient(0x2),
            "NetworkManager's own generated profile renames"
        );
        let (mut f, mut s, ctx) = renaming();
        s.devices[0].profile.as_mut().unwrap().transient = true;
        f.refresh(&s, None);
        let (items, actions) = context_menu(&Row::Device("/dev/1".into()), &s);
        assert!(matches!(&items[4], MenuItem::Entry { enabled: false, .. }));
        assert_eq!(actions[4], None);
        assert_eq!(key_in(&mut f, &s, &ctx, keysym::F2, None), Outcome::None);
        assert!(!f.editing());
        assert_eq!(
            f.list.view.rows[0].cells[0], "Wired connection 1",
            "still named by it"
        );
    }

    #[test]
    fn f2_opens_the_name_and_esc_or_the_same_name_renames_nothing() {
        let (mut f, s, ctx) = renaming();
        key_in(&mut f, &s, &ctx, keysym::F2, None);
        assert!(f.editing());
        assert_eq!(
            key_in(&mut f, &s, &ctx, keysym::ESCAPE, None),
            Outcome::Redraw
        );
        assert!(!f.editing());
        key_in(&mut f, &s, &ctx, keysym::F2, None);
        assert_eq!(
            key_in(&mut f, &s, &ctx, keysym::RETURN, None),
            Outcome::Redraw
        );
        let mut bare = s.clone();
        bare.devices[0] = wired();
        f.refresh(&bare, None);
        assert_eq!(f.list.view.rows[0].cells[0], "Local Area Connection");
        assert_eq!(key_in(&mut f, &bare, &ctx, keysym::F2, None), Outcome::None);
        assert!(!f.editing(), "a row with no profile has nothing to rename");
    }
}
