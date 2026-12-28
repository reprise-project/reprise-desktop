//! The Network Connections folder: a task pane beside a Details list, or under Glass the shell
//! layout ([`shell`]).

use repriseapp::ctxmenu::{Popup, Step};
use repriseapp::detailslist::{List, Press};
use repriseapp::{BTN_LEFT, BTN_RIGHT, Ctx, KeyInput, PointerInput};
use reprisekit::access::{ROOT, Tree};
use reprisekit::controls::listview::{self, Column, IconRows};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::taskpane::{self, Body, Section, TaskPane};
use reprisekit::interface::Interface;
use reprisekit::pointer::Click;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::keysym;
use reprisekit::tr;
use reprisekit::trayart::NetIcon;
use std::ffi::OsString;
use std::time::Instant;

use crate::nm;
use crate::status;

mod shell;
pub use shell::{ME, Part};

pub const CLIENT: (i32, i32) = (840, 470);

pub const PLACE_ICON: &str = "preferences-system-network";

const PANE_W: i32 = 200;
/// The list is borderless.
const LIST_X: i32 = 210;
const LIST_Y: i32 = 1;

/// Before [`Folder::fit_columns`].
const NAME_W: i32 = 240;
const TYPE_W: i32 = 144;
const STATUS_W: i32 = 144;
const DEVICE_W: i32 = CLIENT.0 - LIST_X - (NAME_W + TYPE_W + STATUS_W);

const NAME: usize = 0;
const TYPE: usize = 1;
const STATUS: usize = 2;
const DEVICE: usize = 3;

fn type_lan() -> String {
    tr!("folder-type-lan")
}

fn type_vpn() -> String {
    tr!("folder-type-vpn")
}

const TASKS: usize = 0;
const OTHER: usize = 1;
const DETAILS: usize = 2;

/// In order, each with its icon.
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

/// A device or a saved VPN, by its object path, so a refresh can find it again.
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
    /// The TCP/IP sheet of the device's profile.
    DeviceProperties(String),
    Disable(String),
    Enable(String),
    Repair(String),
    ViewWireless(String),
    VpnUp(String),
    VpnDown(String),
    /// Ask to turn IPv6 on in the tunnel.
    KeepIp6(String),
    VpnProperties(String),
    VpnDelete(String),
    NewWireGuard,
    Import,
    CreateHotspot(String),
    StopHotspot(String),
    SavedKeys,
    Spawn(Vec<OsString>),
    /// Text typed into the address that names nothing.
    NotFound(String),
    Refresh,
    /// The folder opens the name's edit itself and never hands this to the host.
    Rename(String),
    /// Set the `connection.id` of the profile `uuid` that names `device`'s row.
    RenameProfile {
        device: String,
        uuid: String,
        name: String,
    },
}

/// The 16 px art grows to 32 once the row has room for it.
pub fn art_px(icon_px: i32) -> i32 {
    if icon_px >= 32 { 32 } else { 16 }
}

/// Without icons, which [`Folder::refresh`] sets from the icon theme.
pub fn rows_for(s: &nm::Snapshot) -> (Vec<Row>, Vec<listview::Row>) {
    let mut rows = Vec::new();
    let mut cells = Vec::new();
    if !s.nm_running {
        return (rows, cells);
    }
    for d in &s.devices {
        rows.push(Row::Device(d.path.clone()));
        cells.push(listview::Row::new(
            None,
            vec![d.name().to_string(), type_lan(), device_status(d), d.product.clone()],
        ));
    }
    for v in &s.vpns {
        rows.push(Row::Vpn(v.conn_path.clone()));
        cells.push(listview::Row::new(
            None,
            vec![v.name.clone(), type_vpn(), vpn_status(v), nm::vpn_kind_label(&v.kind)],
        ));
    }
    (rows, cells)
}

fn device_status(d: &nm::Device) -> String {
    match d.hotspot_line() {
        Some(line) if d.state == nm::State::Connected => line,
        Some(_) => tr!("folder-starting-hotspot"),
        None => status::status_word(d),
    }
}

fn vpn_status(v: &nm::Vpn) -> String {
    let state = match v.state {
        nm::VpnState::Up => tr!("folder-connected"),
        nm::VpnState::Connecting => tr!("folder-connecting"),
        nm::VpnState::Down => tr!("folder-disconnected"),
    };
    match v.ip6_outside {
        Some(_) => tr!("folder-ip6-outside", state = state),
        None => state,
    }
}

/// A disabled device offers Enable and greys the rest.
pub fn context_menu(row: &Row, s: &nm::Snapshot) -> (Vec<MenuItem>, Vec<Option<Outcome>>) {
    match row {
        Row::Device(path) => {
            let Some(d) = s.devices.iter().find(|d| &d.path == path) else {
                return (Vec::new(), Vec::new());
            };
            let live = d.managed;
            let (verb, power): (_, fn(String) -> Outcome) = match live {
                true => (tr!("folder-disable"), Outcome::Disable),
                false => (tr!("folder-enable"), Outcome::Enable),
            };
            let mut items = vec![
                item(&verb, true),
                item(&tr!("folder-status"), live),
                item(&tr!("folder-repair"), live),
                MenuItem::Separator,
                item(&tr!("folder-rename"), d.renamable().is_some()),
                item(&tr!("folder-properties"), live),
            ];
            let mut actions = vec![
                Some(power(path.clone())),
                live.then(|| Outcome::OpenStatus(path.clone())),
                live.then(|| Outcome::Repair(path.clone())),
                None,
                d.renamable().map(|_| Outcome::Rename(path.clone())),
                live.then(|| Outcome::DeviceProperties(path.clone())),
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
            let vpn = s.vpns.iter().find(|v| &v.conn_path == conn);
            let (label, out) = if vpn.is_some_and(nm::Vpn::live) {
                (tr!("folder-disconnect"), Outcome::VpnDown(conn.clone()))
            } else {
                (tr!("folder-connect"), Outcome::VpnUp(conn.clone()))
            };
            let (mut items, mut actions) = (vec![item(&label, true)], vec![Some(out)]);
            if vpn.is_some_and(nm::Vpn::ip6_off) {
                items.push(item(&tr!("folder-keep-ip6"), true));
                actions.push(Some(Outcome::KeepIp6(conn.clone())));
            }
            items.extend([
                MenuItem::Separator,
                item(&tr!("folder-delete"), true),
                item(&tr!("folder-properties"), true),
            ]);
            actions.extend([
                None,
                Some(Outcome::VpnDelete(conn.clone())),
                Some(Outcome::VpnProperties(conn.clone())),
            ]);
            (items, actions)
        }
    }
}

fn item(label: &str, enabled: bool) -> MenuItem {
    MenuItem::item(label).enabled(enabled)
}

/// The folder's own tasks, then the selected row's. One without an outcome greys.
fn tasks(row: Option<&Row>, s: &nm::Snapshot) -> Vec<(String, Option<Outcome>)> {
    let on = |live: bool, o: Outcome| live.then_some(o);
    let selected = |d: &&nm::Device| {
        d.kind == nm::Kind::Wifi && matches!(row, Some(Row::Device(path)) if *path == d.path)
    };
    let radio = (s.devices.iter().find(selected))
        .or_else(|| s.devices.iter().find(|d| d.hotspot.is_some()))
        .or_else(|| crate::tray::wifi_device(s));
    let mut t = vec![
        (tr!("folder-task-wireguard"), on(s.nm_running, Outcome::NewWireGuard)),
        (tr!("folder-task-import"), on(s.nm_running, Outcome::Import)),
        match radio {
            Some(d) if d.hotspot.is_some() => {
                (tr!("folder-task-stop-hotspot"), Some(Outcome::StopHotspot(d.path.clone())))
            }
            _ => (
                tr!("folder-task-hotspot"),
                radio.filter(|d| d.managed).map(|d| Outcome::CreateHotspot(d.path.clone())),
            ),
        },
        (tr!("folder-task-keys"), Some(Outcome::SavedKeys)),
    ];
    match row {
        Some(Row::Device(path)) => {
            let Some(d) = s.devices.iter().find(|d| &d.path == path) else {
                return t;
            };
            let (live, p) = (d.managed, || path.clone());
            t.push(match live {
                true => (tr!("folder-task-disable"), Some(Outcome::Disable(p()))),
                false => (tr!("folder-task-enable"), Some(Outcome::Enable(p()))),
            });
            t.push((tr!("folder-task-repair"), on(live, Outcome::Repair(p()))));
            if d.kind == nm::Kind::Wifi {
                t.push((tr!("folder-task-wireless"), on(live, Outcome::ViewWireless(p()))));
            }
            t.push((tr!("folder-task-rename"), d.renamable().map(|_| Outcome::Rename(p()))));
            t.push((tr!("folder-task-status"), on(live, Outcome::OpenStatus(p()))));
            t.push((tr!("folder-task-properties"), on(live, Outcome::DeviceProperties(p()))));
        }
        Some(Row::Vpn(conn)) => {
            let vpn = s.vpns.iter().find(|v| &v.conn_path == conn);
            t.push(match vpn.is_some_and(nm::Vpn::live) {
                true => (tr!("folder-task-disconnect"), Some(Outcome::VpnDown(conn.clone()))),
                false => (tr!("folder-task-connect"), Some(Outcome::VpnUp(conn.clone()))),
            });
            if vpn.is_some_and(nm::Vpn::ip6_off) {
                t.push((tr!("folder-task-keep-ip6"), Some(Outcome::KeepIp6(conn.clone()))));
            }
            t.push((tr!("folder-task-delete"), Some(Outcome::VpnDelete(conn.clone()))));
            t.push((tr!("folder-task-properties"), Some(Outcome::VpnProperties(conn.clone()))));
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

/// Other Places' rows get their icons from [`Folder::wear_icons`].
fn pane_sections() -> Vec<Section> {
    let other = (OTHER_PLACES.iter()).map(|(_, o)| taskpane::Row::new(o.label(), None)).collect();
    vec![
        Section::links(tr!("folder-tasks"), task_links(None, &nm::Snapshot::default())),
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
    vec![(tr!("network-title"), true), (tr!("folder-system-folder"), false)]
}

/// Nothing here reads the bus: the host owns the snapshot and acts on the [`Outcome`]s.
pub struct Folder {
    pub pane: TaskPane,
    pub list: List<IconRows>,
    /// [`listview::icon_px`] at the text size, which picks the rows' art.
    pub icon_px: i32,
    pub icon_scale: i32,
    pub interface: Interface,
    /// The rows shown: under the shell layout, those the search keeps of `all_rows`.
    rows: Vec<Row>,
    all_rows: Vec<Row>,
    all_cells: Vec<listview::Row>,
    pub popup: Option<Popup<Outcome>>,
    /// The row an open menu acts on, by key: a refresh that drops the row closes the menu.
    popup_for: Option<String>,
    pub shell: shell::Shell,
    folder_icon: Option<Canvas>,
    /// [`shell::BIG_ICONS`] at 48 px.
    big_icons: [Option<Canvas>; 3],
    /// The device, the profile and the name, as they were when an open name edit opened.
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
            pane: TaskPane { sections: pane_sections(), ..Default::default() },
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

    /// `pane_px` is [`taskpane::icon_px`] at the text size.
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

    /// The selection follows its row's path. `vpn_icon` is the theme's "network-vpn" at [`art_px`];
    /// without it a VPN row gets the wired icon's VPN badge.
    pub fn refresh(&mut self, s: &nm::Snapshot, vpn_icon: Option<Canvas>) {
        let (rows, mut cells) = rows_for(s);
        let slot = art_px(self.icon_px);
        let px = slot * self.icon_scale;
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
                Row::Vpn(_) => vpn_icon.clone().unwrap_or_else(|| art(NetIcon::Wired, true)),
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

    /// Type and Status widen to their cells. Device Name takes the rest of the body, so no
    /// horizontal bar comes, and Name gives it what its title and cells lack.
    pub fn fit_columns(&mut self, ctx: &Ctx) {
        let (_, list_r) = self.layout(ctx);
        let (p, px, u) = (ctx.theme.paint(), ctx.theme.fonts.size_px, ctx.theme.text);
        let v = &mut self.list.view;
        for i in [TYPE, STATUS] {
            v.fit_cells(i, &ctx.text, px, u, i32::MAX);
        }
        let need = |i: usize| {
            let title = listview::title_width(&v.columns[i].title, &ctx.text, &p, px, u);
            listview::cells_width(&v.rows, i, &ctx.text, px, u).max(title)
        };
        let (name, device) = (need(NAME).min(NAME_W), need(DEVICE));
        v.columns[NAME].least = NAME_W;
        self.list.fit_last(list_r, ctx);
        let lacks = device - self.list.view.columns[DEVICE].width;
        if lacks > 0 {
            self.list.view.columns[NAME].least = (NAME_W - lacks).max(name);
            self.list.fit_last(list_r, ctx);
        }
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

    /// The pane widens with the text.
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

    pub fn tick(&mut self, ctx: &Ctx) -> Outcome {
        let (_, list_r) = self.layout(ctx);
        let lay = self.pane_layout(ctx);
        redraw(self.list.tick(list_r, ctx) | self.pane.tick(Instant::now(), &lay))
    }

    pub fn wheel(&mut self, rows: i32, ctx: &Ctx) -> Outcome {
        let (_, list_r) = self.layout(ctx);
        redraw(self.list.wheel(rows, list_r, ctx).draws())
    }

    pub fn wheel_across(&mut self, cols: i32, ctx: &Ctx) -> Outcome {
        let (_, list_r) = self.layout(ctx);
        redraw(self.list.wheel_across(cols, list_r, ctx))
    }

    /// An open menu takes every press; one outside closes it and is eaten.
    pub fn press(&mut self, at: Click, button: u32, s: &nm::Snapshot, ctx: &Ctx) -> Outcome {
        let (x, y) = (at.x, at.y);
        if let Some(p) = self.popup.as_mut() {
            let step = p.press(x, y, ctx);
            return self.popup_step(step, s);
        }
        let (pane_r, list_r) = self.layout(ctx);
        if self.editing() {
            let out = self.commit_rename();
            if out != Outcome::Redraw {
                return out;
            }
        }
        if list_r.contains(x, y) {
            self.pane.focus = None;
            let press = self.list.press(at, button, list_r, ctx);
            if matches!(press, Press::Row(_) | Press::Activate(_) | Press::Background) {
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
        if pane_r.contains(x, y) && button == BTN_LEFT {
            let lay = self.pane_layout(ctx);
            let hit = taskpane::hit(&lay, x, y);
            let ev = self.pane.click(hit, &lay);
            return self.pane_event(ev, s);
        }
        Outcome::None
    }

    fn pane_event(&mut self, ev: taskpane::Event, s: &nm::Snapshot) -> Outcome {
        match ev {
            taskpane::Event::Row(OTHER, i) => {
                OTHER_PLACES.get(i).map_or(Outcome::None, |(_, o)| Outcome::Spawn(o.argv()))
            }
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

    fn pane_layout(&self, ctx: &Ctx) -> taskpane::Layout {
        let (r, _) = self.layout(ctx);
        let px = ctx.theme.fonts.size_px;
        taskpane::layout(&self.pane, &ctx.text, px, r, &ctx.theme.controls())
    }

    /// A reader asked to see `node` in the task pane; true when the pane moved.
    pub fn reveal_task(&mut self, node: Rect, ctx: &Ctx) -> bool {
        let lay = self.pane_layout(ctx);
        self.pane.show(node, &lay)
    }

    /// `None` for the list's keys.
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
            let lay = self.pane_layout(ctx);
            self.pane.reveal(&lay);
        }
        Some(self.pane_event(ev, s))
    }

    /// Device Name keeps filling the body as a divider moves.
    pub fn motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> Outcome {
        if let Some(p) = self.popup.as_mut() {
            return redraw(p.motion(x, y, ctx));
        }
        let (pane_r, list_r) = self.layout(ctx);
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        let lit = self.pane.motion(pane_r, (x, y), &ctx.text, px, &cm);
        if self.pane.bar.holding() {
            return redraw(lit);
        }
        let moved = self.list.motion(x, y, list_r, ctx);
        if moved {
            self.fit_columns(ctx);
        }
        redraw(moved || lit)
    }

    /// Ahead of the window's other parts: what the open name box takes.
    pub fn rename_pointer(&mut self, p: &PointerInput, ctx: &Ctx) -> Option<Outcome> {
        let (_, list_r) = self.layout(ctx);
        self.list.rename_pointer(p, list_r, ctx).map(redraw)
    }

    pub fn leave(&mut self, ctx: &Ctx) -> Outcome {
        redraw(self.list.leave(ctx) | self.pane.leave())
    }

    pub fn release(&mut self, ctx: &Ctx) -> Outcome {
        redraw(self.list.release(ctx).redraw | self.pane.release())
    }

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
        if k.sym == keysym::F5 {
            return Outcome::Refresh;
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

    fn keyboard_menu(&mut self, list_r: Rect, s: &nm::Snapshot, ctx: &Ctx) -> Outcome {
        let Some(i) = self.list.selected() else {
            return Outcome::None;
        };
        let lay = self.list.layout(list_r, ctx);
        let r = self.list.view.name_rect(&lay, i, &ctx.text, ctx.theme.fonts.size_px);
        self.open_popup(i, r.x, self.list.menu_anchor(&lay).1, s, ctx, true);
        redraw(self.popup.is_some())
    }

    pub fn draw(&mut self, c: &mut Canvas, ctx: &Ctx) {
        let (pane_r, list_r) = self.layout(ctx);
        self.list.settle(list_r, ctx);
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
        let cs = &ctx.theme.colors;
        let px = ctx.theme.fonts.size_px;
        // The band behind both is `window`: white either side of the
        // pane's sections and up to the list's first column.
        c.fill_rect(c.bounds(), cs.window);
        let pl = taskpane::layout(&self.pane, &ctx.text, px, pane_r, &ctx.theme.controls());
        let paint = ctx.theme.paint();
        taskpane::draw(c, &ctx.text, &paint, &self.pane, &pl, px);
        taskpane::draw_gap(
            c,
            &paint,
            &pl,
            Rect::new(pane_r.right(), pane_r.y, list_r.x - pane_r.right(), pane_r.height),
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

    /// A row with no profile has nothing to rename.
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

    /// A changed, non-blank name goes to the host for the profile the edit opened on.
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
        Outcome::RenameProfile { device, uuid: profile.uuid, name: name.to_string() }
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
            Some(Row::Device(path)) if s.devices.iter().any(|d| &d.path == path && !d.managed) => {
                Outcome::Enable(path.clone())
            }
            Some(Row::Device(path)) => Outcome::OpenStatus(path.clone()),
            Some(Row::Vpn(conn)) => {
                let active =
                    s.vpns.iter().find(|v| &v.conn_path == conn).is_some_and(nm::Vpn::live);
                if active { Outcome::VpnDown(conn.clone()) } else { Outcome::VpnUp(conn.clone()) }
            }
            None => Outcome::None,
        }
    }

    fn properties(&self, i: usize, s: &nm::Snapshot) -> Outcome {
        match self.rows.get(i) {
            Some(Row::Device(path)) => match s.devices.iter().any(|d| &d.path == path && d.managed)
            {
                true => Outcome::DeviceProperties(path.clone()),
                false => Outcome::None,
            },
            Some(Row::Vpn(conn)) => Outcome::VpnProperties(conn.clone()),
            None => Outcome::None,
        }
    }
}

fn redraw(changed: bool) -> Outcome {
    if changed { Outcome::Redraw } else { Outcome::None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use repriseapp::BTN_MIDDLE;
    use repriseapp::Mods;
    use reprisekit::classic::widgets::scrollbar_parts;
    use reprisekit::controls::hosted::Chain;
    use reprisekit::textedit::TextEdit;

    const TASK_WIREGUARD: usize = 0;
    const TASK_IMPORT: usize = 1;
    const TASK_HOTSPOT: usize = 2;
    const TASK_KEYS: usize = 3;
    const OWN: usize = 4;

    fn one(x: i32, y: i32) -> Click {
        Click { x, y, time: 0, double_ms: 0 }
    }

    /// A press that completes a double click after a press on the same row.
    fn two(x: i32, y: i32) -> Click {
        Click { x, y, time: 1, double_ms: 500 }
    }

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
            uuid: "uuid-7".into(),
            name: "Work VPN".into(),
            kind: "openvpn".into(),
            ..nm::Vpn::default()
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
    fn the_thumb_drags_the_rows_until_the_release_and_the_track_pages() {
        let mut ctx = crate::tests::test_ctx((420, 200));
        let vpns = (0..30).map(|i| nm::Vpn { conn_path: format!("/settings/{i}"), ..vpn() });
        let s = nm::Snapshot { vpns: vpns.collect(), ..snapshot() };
        let mut f = Folder::new();
        f.refresh(&s, None);
        let (_, list_r) = f.layout(&ctx);
        let lay = listview::layout(&f.list.view, list_r, &ctx.theme.controls());
        let sb = lay.scrollbar.expect("the VPNs overflow the list");
        let p = scrollbar_parts(sb, 1, 0, lay.rows, f.list.view.slots(), false, lay.thumb_min);
        let thumb = p.thumb.expect("a thumb");
        let (x, y) = (thumb.x + 2, thumb.y + 3);

        assert_eq!(f.wheel(1, &ctx), Outcome::Redraw);
        assert_eq!(f.list.view.top, 1);
        assert_eq!(f.wheel(-1, &ctx), Outcome::Redraw);
        assert_eq!(f.wheel(-1, &ctx), Outcome::None, "already at the top");

        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(
            f.motion(x - 60, sb.bottom(), &ctx),
            Outcome::Redraw,
            "off the bar's side it still steers"
        );
        let end = f.list.view.top;
        assert!(end > lay.rows);
        assert_eq!(f.wheel(1, &ctx), Outcome::None, "nothing lies past the end");
        f.release(&ctx);
        assert_eq!(f.motion(x, sb.y, &ctx), Outcome::None);
        assert_eq!(f.list.view.top, end);

        // Scrolled past its group titles, the body fits one more row.
        let page = listview::layout(&f.list.view, list_r, &ctx.theme.controls()).rows;
        let back = sb.y + ctx.theme.controls().scroll + 2;
        f.press(one(x, back), BTN_LEFT, &s, &ctx);
        assert_eq!(f.list.view.top, end - page, "the track pages back");
        f.press(one(x, back), BTN_RIGHT, &s, &ctx);
        assert_eq!(f.list.view.top, end - page, "only the left button works the bar");
        f.release(&ctx);
        ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
        f.motion(sb.x + 8, sb.y + 3, &ctx);
        assert!(f.list.view.bars.lit().is_some());
        f.leave(&ctx);
        assert_eq!(f.list.view.bars.lit(), None);
    }

    #[test]
    fn devices_come_first_then_vpns_each_under_its_heading() {
        let mut f = folder();
        let rows = [
            Row::Device("/dev/1".into()),
            Row::Device("/dev/2".into()),
            Row::Vpn("/settings/7".into()),
        ];
        assert_eq!(f.rows, rows);
        assert_eq!(f.list.view.rows.len(), 3);
        let [lan, vpn] = [type_lan(), type_vpn()]
            .map(|t| move |first| listview::Group { title: t.clone(), first });
        assert_eq!(f.list.view.groups, [lan(0), vpn(2)]);
        for (s, groups) in [
            (nm::Snapshot { vpns: vec![], ..snapshot() }, vec![lan(0)]),
            (nm::Snapshot { devices: vec![], ..snapshot() }, vec![vpn(0)]),
            (nm::Snapshot::default(), vec![]),
            (nm::Snapshot { nm_running: false, ..snapshot() }, vec![]),
        ] {
            f.refresh(&s, None);
            assert_eq!(f.list.view.groups, groups);
            assert_eq!(f.rows.is_empty(), groups.is_empty());
        }
    }

    #[test]
    fn rows_show_the_status_strings() {
        let (_, cells) = rows_for(&snapshot());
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
            vec!["Work VPN", "Virtual Private Network", "Disconnected", "OpenVPN"]
        );
        let mut s = snapshot();
        s.vpns[0].state = nm::VpnState::Up;
        s.devices[0].managed = false;
        let (_, cells) = rows_for(&s);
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
        assert_eq!(labels(&items), ["Disable", "Status", "Repair", "-", "Rename", "Properties"]);
        assert_eq!(
            actions,
            vec![
                Some(Outcome::Disable("/dev/1".into())),
                Some(Outcome::OpenStatus("/dev/1".into())),
                Some(Outcome::Repair("/dev/1".into())),
                None,
                None,
                Some(Outcome::DeviceProperties("/dev/1".into())),
            ],
            "Rename is grey without a profile"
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
        assert_eq!(labels(&items), ["Enable", "Status", "Repair", "-", "Rename", "Properties"]);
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
    fn the_columns_fill_the_list_and_all_but_name_show_whole_in_every_interface() {
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for (percent, wider) in [(100, 0), (100, 300), (200, 0)] {
                let theme = reprisekit::interfaces::theme_for(i).with_text_size(percent);
                let size = theme.text.size((CLIENT.0 + wider, CLIENT.1));
                let mut ctx = ctx_sized(size);
                ctx.text = reprisekit::text::TextRenderer::load(&theme.fonts).into();
                (ctx.theme, ctx.text_size) = (theme, percent);
                let mut f = folder();
                f.fit_columns(&ctx);
                let (p, px, u) = (ctx.theme.paint(), ctx.theme.fonts.size_px, ctx.theme.text);
                let v = &f.list.view;
                for (k, col) in v.columns.iter().enumerate().skip(1) {
                    let title = listview::title_width(&col.title, &ctx.text, &p, px, u);
                    let need = listview::cells_width(&v.rows, k, &ctx.text, px, u).max(title);
                    let (at, width) = (format!("{i:?} {percent}% +{wider}"), col.width);
                    assert!(width >= need, "{at}: {} is {width} wide, needs {need}", col.title);
                }
                let (_, list_r) = f.layout(&ctx);
                let ll = listview::layout(v, list_r, &ctx.theme.controls());
                assert_eq!(ll.total_w, ll.body.width, "{i:?} {percent}% +{wider}");
                assert!(ll.hscroll.is_none());
            }
        }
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
            vec![("Network Connections".to_string(), true), ("System Folder".to_string(), false)]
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
        assert_eq!(lines(&f), vec![("NetworkManager is not running".to_string(), true)]);
    }

    #[test]
    fn press_right_selects_and_opens_popup() {
        let ctx = ctx();
        let s = snapshot();
        let mut f = folder();
        let (x, y) = row_point(&f, &ctx, 1);
        assert_eq!(f.press(one(x, y), BTN_RIGHT, &s, &ctx), Outcome::Redraw);
        assert_eq!(f.list.view.selection.single(), Some(1));
        assert!(f.popup.is_some());
        let key = |sym| KeyInput { sym, utf8: None, mods: Mods::default(), edit: None };
        assert_eq!(f.key(&key(keysym::DOWN), &s, &ctx), Outcome::Redraw);
        assert_eq!(f.key(&key(keysym::RETURN), &s, &ctx), Outcome::Disable("/dev/2".into()));
        assert!(f.popup.is_none(), "picking a row closes the menu");
        f.press(one(x, y), BTN_RIGHT, &s, &ctx);
        assert_eq!(f.key(&key(keysym::ESCAPE), &s, &ctx), Outcome::Redraw);
        assert!(f.popup.is_none());
        f.press(one(x, y), BTN_RIGHT, &s, &ctx);
        assert_eq!(f.press(one(4, 4), BTN_LEFT, &s, &ctx), Outcome::Redraw);
        assert!(f.popup.is_none());
        assert_eq!(f.list.view.selection.single(), Some(1), "the click did not land");
    }

    #[test]
    fn shift_f10_and_the_menu_key_open_the_selected_rows_menu_from_the_keyboard() {
        let ctx = ctx();
        let s = snapshot();
        let mut f = folder();
        let key = |sym, shift| KeyInput {
            sym,
            utf8: None,
            mods: Mods { shift, ..Default::default() },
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
        assert_eq!(f.key(&key(keysym::RETURN, false), &s, &ctx), Outcome::Disable("/dev/2".into()));
        assert_eq!(f.key(&key(keysym::MENU, false), &s, &ctx), Outcome::Redraw);
        assert_eq!(picked(&f), Some(Some(0)), "the Menu key picks the first row");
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
        assert_eq!(f.press(two(x, y), BTN_LEFT, &s, &ctx), Outcome::OpenStatus("/dev/1".into()));
        let (x, y) = row_point(&f, &ctx, 2);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(f.press(two(x, y), BTN_LEFT, &s, &ctx), Outcome::VpnUp("/settings/7".into()));
        s.vpns[0].state = nm::VpnState::Up;
        f.refresh(&s, None);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(f.press(two(x, y), BTN_LEFT, &s, &ctx), Outcome::VpnDown("/settings/7".into()));
        let key = |sym| KeyInput { sym, utf8: None, mods: Mods::default(), edit: None };
        f.list.view.selection.set_only(None);
        f.list.view.selection.focus = None;
        assert_eq!(f.key(&key(keysym::DOWN), &s, &ctx), Outcome::Redraw);
        assert_eq!(f.list.view.selection.single(), Some(0));
        assert_eq!(f.key(&key(keysym::RETURN), &s, &ctx), Outcome::OpenStatus("/dev/1".into()));
        assert_eq!(f.key(&key(keysym::DELETE), &s, &ctx), Outcome::None);
        s.devices[0].managed = false;
        assert_eq!(f.key(&key(keysym::RETURN), &s, &ctx), Outcome::Enable("/dev/1".into()));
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
            mods: Mods { ctrl, shift, alt },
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
        let alt_enter = KeyInput { sym: keysym::RETURN, utf8: None, mods: Mods::ALT, edit: None };
        select(&mut f, &s, 2);
        assert_eq!(f.key(&alt_enter, &s, &ctx), Outcome::VpnProperties("/settings/7".into()));
        select(&mut f, &s, 0);
        assert_eq!(f.key(&alt_enter, &s, &ctx), Outcome::DeviceProperties("/dev/1".into()));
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
        let wireguard = lay.sections[TASKS].links[TASK_WIREGUARD].row;
        for button in [BTN_RIGHT, BTN_MIDDLE] {
            let at = one(wireguard.x + 2, wireguard.y + 2);
            assert_eq!(f.press(at, button, &s, &ctx), Outcome::None);
        }
        let mut click = |r: Rect| f.press(one(r.x + 2, r.y + 2), BTN_LEFT, &s, &ctx);
        assert_eq!(click(wireguard), Outcome::NewWireGuard);
        assert_eq!(click(lay.sections[TASKS].links[TASK_IMPORT].row), Outcome::Import);
        assert_eq!(
            click(lay.sections[TASKS].links[TASK_HOTSPOT].row),
            Outcome::CreateHotspot("/dev/2".into()),
            "the radio"
        );
        assert_eq!(click(lay.sections[TASKS].links[TASK_KEYS].row), Outcome::SavedKeys);
        assert_eq!(
            click(lay.sections[OTHER].links[0].row),
            Outcome::Spawn(vec!["reprise-settings".into()]),
            "Control Panel opens Settings"
        );
        assert_eq!(
            click(lay.sections[OTHER].links[3].row),
            Outcome::Spawn(vec!["reprise-explorer".into(), "Computer".into()])
        );
        let mut on = s.clone();
        on.devices[1].hotspot = Some("Desk".into());
        on.devices[1].state = nm::State::Connected;
        f.refresh(&on, None);
        let row = lay.sections[TASKS].links[TASK_HOTSPOT].row;
        assert_eq!(
            f.press(one(row.x + 2, row.y + 2), BTN_LEFT, &on, &ctx),
            Outcome::StopHotspot("/dev/2".into())
        );
        on.devices.push(nm::Device {
            path: "/dev/9".into(),
            hotspot: None,
            ..on.devices[1].clone()
        });
        let hotspot =
            |row: &str| tasks(Some(&Row::Device(row.into())), &on)[TASK_HOTSPOT].1.clone();
        assert_eq!(hotspot("/dev/9"), Some(Outcome::CreateHotspot("/dev/9".into())));
        assert_eq!(hotspot("/dev/1"), Some(Outcome::StopHotspot("/dev/2".into())), "a wired one");
        on.devices.pop();
        assert_eq!(f.list.view.rows[1].cells[2], "Hotspot: Desk", "the radio's Status cell");
        on.devices[1].hotspot_clients = Some(2);
        f.refresh(&on, None);
        assert_eq!(f.list.view.rows[1].cells[2], "Hotspot: Desk (2 devices)");
        let head = lay.sections[0].header;
        assert_eq!(f.press(one(head.x + 2, head.y + 2), BTN_LEFT, &s, &ctx), Outcome::Redraw);
        assert!(!f.pane.sections[0].open);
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
                mods: Mods { shift, ..Default::default() },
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
        assert!(greyed(&mut f), "the list greys while the pane holds the keyboard");
        let title = f.pane.sections[TASKS].title.clone();
        let shown = format!("Collapse {title}");
        assert_eq!(focused(&f), (Role::DisclosureTriangle, Some(shown)));
        press(&mut f, keysym::DOWN, false);
        assert_eq!(f.pane.focus, Some(Stop::Row(TASKS, TASK_WIREGUARD)));
        let link = task_texts(&f)[TASK_WIREGUARD].0.clone();
        assert_eq!(focused(&f), (Role::Link, Some(link)));
        assert_eq!(f.list.selected(), None, "Down in the pane leaves the list unselected");
        assert_eq!(press(&mut f, keysym::RETURN, false), Outcome::NewWireGuard);
        press(&mut f, keysym::TAB, true);
        assert_eq!(f.pane.focus, Some(Stop::Header(TASKS)));
        press(&mut f, keysym::TAB, true);
        assert_eq!(f.pane.focus, None, "Shift+Tab past the first stop gives the list back");
        assert!(!greyed(&mut f));
        press(&mut f, keysym::DOWN, false);
        assert_eq!(f.list.selected(), Some(0));
        assert_eq!(press(&mut f, keysym::F6, false), Outcome::Redraw);
        assert_eq!(f.pane.focus, Some(Stop::Header(TASKS)));
        assert_eq!(press(&mut f, keysym::DELETE, false), Outcome::None);
        assert_eq!(press(&mut f, keysym::F5, false), Outcome::Refresh);
        press(&mut f, keysym::F6, false);
        assert_eq!(f.pane.focus, None);
        assert_eq!(press(&mut f, keysym::F5, false), Outcome::Refresh);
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
            ("Disconnect this VPN".to_string(), Some(Outcome::VpnDown("/settings/7".into())))
        );
        let (_, actions) = context_menu(&row, &s);
        assert_eq!(actions[0], Some(Outcome::VpnDown("/settings/7".into())));
    }

    #[test]
    fn a_tunnel_with_ipv6_outside_says_so_and_each_menu_offers_to_keep_it_in() {
        let mut s = snapshot();
        s.vpns[0].ip6_outside = Some(crate::wg::Ip6Outside::Off);
        let (rows, cells) = rows_for(&s);
        assert_eq!(cells[2].cells[2], "Disconnected, IPv6 not in the tunnel");
        let keep = Some(Outcome::KeepIp6("/settings/7".into()));
        assert_eq!(context_menu(&rows[2], &s).1[1], keep);
        assert_eq!(tasks(Some(&rows[2]), &s)[OWN + 1].1, keep);
        assert_eq!(shell::commands(Some(&rows[2]), &s)[1].2, keep);

        s.vpns[0].ip6_outside = Some(crate::wg::Ip6Outside::NotRouted);
        let (rows, cells) = rows_for(&s);
        assert_eq!(cells[2].cells[2], "Disconnected, IPv6 not in the tunnel");
        assert!(!context_menu(&rows[2], &s).1.contains(&keep), "it would change nothing");
        assert!(!tasks(Some(&rows[2]), &s).iter().any(|(_, out)| *out == keep));
        assert!(!shell::commands(Some(&rows[2]), &s).iter().any(|c| c.2 == keep));
    }

    #[test]
    fn a_short_windows_task_pane_scrolls_by_its_thumb_and_its_links_light() {
        let (mut ctx, s) = (ctx(), snapshot());
        ctx.size.1 = 160;
        let mut f = folder();
        f.refresh(&s, None);
        let lay = f.pane_layout(&ctx);
        let link = lay.sections[TASKS].links[0].target;
        assert_eq!(f.motion(link.x + 2, link.y + 2, &ctx), Outcome::Redraw);
        assert_eq!(f.pane.hot, Some((TASKS, 0)));
        assert_eq!(f.leave(&ctx), Outcome::Redraw);
        let sb = lay.scrollbar.expect("the tasks do not fit");
        f.press(one(sb.x + 2, sb.y + sb.width + 4), BTN_LEFT, &s, &ctx);
        assert_eq!(f.motion(0, 900, &ctx), Outcome::Redraw);
        let end = f.pane.top;
        assert!(end > 0);
        f.release(&ctx);
        f.motion(0, 0, &ctx);
        assert_eq!(f.pane.top, end, "let go");
        let first = f.pane_layout(&ctx).sections[TASKS].links[0].target;
        assert!(f.reveal_task(first, &ctx));
    }

    #[test]
    fn the_selected_connection_adds_its_tasks_and_each_does_what_its_menu_does() {
        let ctx = ctx();
        let mut s = snapshot();
        s.devices[0] = named(wired(), "Office");
        let mut f = folder();
        f.refresh(&s, None);
        assert_eq!(task_texts(&f).len(), OWN, "nothing selected: the folder's own");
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
        let lay = taskpane::layout(&f.pane, &ctx.text, ctx.theme.fonts.size_px, pane_r, &controls);
        let click = |f: &mut Folder, j: usize| {
            let r = lay.sections[TASKS].links[j].row;
            f.press(one(r.x + 2, r.y + 2), BTN_LEFT, &s, &ctx)
        };
        let dev = || "/dev/1".to_string();
        assert_eq!(click(&mut f, OWN), Outcome::Disable(dev()));
        assert_eq!(click(&mut f, OWN + 1), Outcome::Repair(dev()));
        assert_eq!(click(&mut f, OWN + 3), Outcome::OpenStatus(dev()));
        assert_eq!(click(&mut f, OWN + 4), Outcome::DeviceProperties(dev()));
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
        let lay = taskpane::layout(&f.pane, &ctx.text, ctx.theme.fonts.size_px, pane_r, &controls);
        let r = lay.sections[TASKS].links[OWN + 2].row;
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
                    got.push((format!("{} {name} @{d}", i.name()), reprisekit::pins::fnv(&c)));
                }
            }
        }
        reprisekit::check_pins!("folder", &got);
    }

    #[test]
    fn at_200_percent_the_classic_and_blue_folders_pin_their_grown_icons() {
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
            assert_eq!(asked[..OTHER_PLACES.len()], [32; 4], "Other Places' icons are 32 px");
            f.icon_px = listview::icon_px(ctx.theme.text);
            f.refresh(&s, None);
            for d in [1, 2] {
                let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, d);
                ctx.at_scale(d, |ctx| f.draw(&mut c, ctx));
                got.push((format!("{} @{d}", i.name()), reprisekit::pins::fnv(&c)));
            }
        }
        reprisekit::check_pins!("folder_200", &got);
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_folder() {
        let ctx = ctx();
        let mut f = folder();
        f.fit_columns(&ctx);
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
        let before: Vec<i32> = f.list.view.columns.iter().map(|c| c.width).collect();
        let (x, y) = (lay.header.x + before[NAME], lay.header.y + 4);
        f.press(one(x, y), BTN_LEFT, &s, &ctx);
        assert_eq!(f.motion(x + 30, y, &ctx), Outcome::Redraw);
        f.release(&ctx);
        let widths: Vec<i32> = f.list.view.columns.iter().map(|c| c.width).collect();
        let moved = [before[NAME] + 30, before[TYPE], before[STATUS], before[DEVICE] - 30];
        assert_eq!(widths, moved);
        let ll = listview::layout(&f.list.view, list_r, &ctx.theme.controls());
        assert_eq!(ll.total_w, ll.body.width);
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
        let key = |sym| KeyInput { sym, utf8: None, mods: Mods::default(), edit: None };
        assert_eq!(f.key(&key(keysym::PAGE_DOWN), &s, &ctx), Outcome::Redraw);
        let at = f.list.view.selection.single().expect("a row stays selected");
        assert!(at > 1, "PageDown moves past the next row, to row {at}");
        let Body::Lines(lines) = &f.pane.sections[DETAILS].body else {
            panic!("Details shows lines");
        };
        assert_eq!(lines[0].0, s.devices[at].shell_name);
    }

    fn named(mut d: nm::Device, id: &str) -> nm::Device {
        d.profile = Some(nm::Profile {
            uuid: "uuid-3".into(),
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
        let k = KeyInput { sym, utf8: None, mods: Mods::default(), edit };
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
        assert_eq!(key_in(&mut f, &s, &ctx, keysym::RETURN, None), Outcome::Redraw);
        let (_, ed) = f.list.view.edit.as_ref().expect("the name opens for editing");
        assert_eq!(ed.text(), "Wired connection 1");
        let typed = reprisekit::textedit::EditKey::Insert("Office".into());
        key_in(&mut f, &s, &ctx, 0, Some(typed));
        assert_eq!(
            key_in(&mut f, &s, &ctx, keysym::RETURN, None),
            Outcome::RenameProfile {
                device: "/dev/1".into(),
                uuid: "uuid-3".into(),
                name: "Office".into(),
            }
        );
        assert!(!f.editing());
    }

    #[test]
    fn the_window_hands_a_press_in_the_name_box_to_the_box() {
        use repriseapp::{App, Event, MAIN};
        let (folder, snapshot, mut ctx) = renaming();
        let mut app = crate::NetApp { folder, snapshot, ..Default::default() };
        app.folder.list.begin_rename(0, "Name");
        let (_, list_r) = app.folder.layout(&ctx);
        let lay = app.folder.list.layout(list_r, &ctx);
        let view = &app.folder.list.view;
        let b = view.edit_rect(&lay, 0, &ctx.text, ctx.theme.fonts.size_px);
        let (x, y) = (b.x + 2, b.y + b.height / 2);
        let mods = Default::default();
        let press = PointerInput::Press { x, y, button: BTN_LEFT, time: 0, mods };
        assert!(app.event(MAIN, Event::Pointer(press), &mut ctx).redraw);
        let ed = app.folder.list.view.edit.as_ref().map(|(_, ed)| ed.selection());
        assert_eq!(ed, Some(0..0));
    }

    #[test]
    fn the_name_edit_takes_ctrl_c_x_v_offers_a_pick_and_pastes_a_middle_press_at_the_press() {
        use reprisekit::textedit::EditKey;
        let (mut f, s, ctx) = renaming();
        key_in(&mut f, &s, &ctx, keysym::F2, None);
        let ctrl = |edit| KeyInput { sym: 0, utf8: None, mods: Mods::CTRL, edit: Some(edit) };
        fn edit(f: &mut Folder) -> &mut TextEdit {
            &mut f.list.view.edit.as_mut().unwrap().1
        }
        edit(&mut f).set_selection(0, 5);
        assert_eq!(f.clipboard(&ctrl(EditKey::Copy), &ctx).copy.as_deref(), Some("Wired"));
        assert_eq!(f.clipboard(&ctrl(EditKey::Cut), &ctx).copy.as_deref(), Some("Wired"));
        assert!(f.clipboard(&ctrl(EditKey::Paste), &ctx).paste);
        assert_eq!(f.paste("Office\nmore", &s), Outcome::Redraw);
        assert_eq!(edit(&mut f).text(), "Office connection 1");

        edit(&mut f).key(EditKey::Home { select: false });
        edit(&mut f).key(EditKey::Right { select: true, word: false });
        f.key_up(&KeyInput::pressed(keysym::SHIFT_L, None, Mods::default()));
        let offered = repriseapp::keys::take_clipboard_for_tests().copy_primary;
        assert_eq!(offered.as_deref(), Some("O"));
        f.key_up(&KeyInput::pressed(keysym::SHIFT_L, None, Mods::default()));
        assert_eq!(
            repriseapp::keys::take_clipboard_for_tests().copy_primary,
            None,
            "a pick is offered once"
        );

        let (_, list_r) = f.layout(&ctx);
        let lay = f.list.layout(list_r, &ctx);
        let box_r = f.list.view.edit_rect(&lay, 0, &ctx.text, ctx.theme.fonts.size_px);
        let middle = PointerInput::Press {
            x: box_r.x + 2,
            y: box_r.y + box_r.height / 2,
            button: BTN_MIDDLE,
            time: 0,
            mods: Default::default(),
        };
        assert_eq!(f.rename_pointer(&middle, &ctx), Some(Outcome::Redraw));
        assert!(repriseapp::keys::take_clipboard_for_tests().paste_primary);
        assert_eq!(f.paste("Big ", &s), Outcome::Redraw);
        assert_eq!(edit(&mut f).text(), "Big Office connection 1");

        f.rename_pointer(&middle, &ctx);
        f.commit_rename();
        assert_eq!(f.paste("late", &s), Outcome::None, "the box closed");
    }

    #[test]
    fn a_profile_that_starts_while_the_name_is_open_is_not_the_one_renamed() {
        let (mut f, s, ctx) = renaming();
        key_in(&mut f, &s, &ctx, keysym::F2, None);
        let mut other = s.clone();
        other.devices[0].profile = Some(nm::Profile {
            uuid: "uuid-9".into(),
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
                uuid: "uuid-3".into(),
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
                uuid: "uuid-3".into(),
                name: "Office".into(),
            }
        );
    }

    #[test]
    fn an_external_or_volatile_profile_greys_rename_and_f2_opens_nothing() {
        assert!(nm::transient(0x8) && nm::transient(0x4 | 0x2));
        assert!(!nm::transient(0x2), "NetworkManager's own generated profile renames");
        let (mut f, mut s, ctx) = renaming();
        s.devices[0].profile.as_mut().unwrap().transient = true;
        f.refresh(&s, None);
        let (items, actions) = context_menu(&Row::Device("/dev/1".into()), &s);
        assert!(matches!(&items[4], MenuItem::Entry { enabled: false, .. }));
        assert_eq!(actions[4], None);
        assert_eq!(key_in(&mut f, &s, &ctx, keysym::F2, None), Outcome::None);
        assert!(!f.editing());
        assert_eq!(f.list.view.rows[0].cells[0], "Wired connection 1");
    }

    #[test]
    fn f2_opens_the_name_and_esc_or_the_same_name_renames_nothing() {
        let (mut f, s, ctx) = renaming();
        key_in(&mut f, &s, &ctx, keysym::F2, None);
        assert!(f.editing());
        assert_eq!(key_in(&mut f, &s, &ctx, keysym::ESCAPE, None), Outcome::Redraw);
        assert!(!f.editing());
        key_in(&mut f, &s, &ctx, keysym::F2, None);
        assert_eq!(key_in(&mut f, &s, &ctx, keysym::RETURN, None), Outcome::Redraw);
        let mut bare = s.clone();
        bare.devices[0] = wired();
        f.refresh(&bare, None);
        assert_eq!(f.list.view.rows[0].cells[0], "Local Area Connection");
        assert_eq!(key_in(&mut f, &bare, &ctx, keysym::F2, None), Outcome::None);
        assert!(!f.editing(), "a row with no profile has nothing to rename");
    }
}
