//! System tray: StatusNotifierItem icons on the taskbar with DBusMenu popups. The D-Bus side lives on its own thread (`dbus.rs`).

pub mod builtin;
mod customize;
pub mod dbus;
pub mod drag;
mod icons;
mod menu;
pub mod notify;
mod place;
mod pointer;
pub mod restore;
pub mod screensaver;
pub mod settings;
#[cfg(test)]
mod tests;
pub mod view;
mod x11;

pub(crate) use customize::customize_refresh;
pub use customize::{Remembered, apply_choices, customize, system_icons};
pub use icons::{
    ACTION_ICON_SIZES, IconFiles, NOTIFY_SIZES, bar_icons, closest, decode_item_icons,
    decode_named_at, drawn_from, invalidate_icons, item_icon, item_pixmaps, sync_icon_sizes,
};
pub use menu::{
    DEFAULT_PROP, MenuNode, Submenus, forget_output, menu_activate, menu_hover, menus_closed,
    menus_closed_above,
};
pub use place::{Order, behaviour_of, chevron_shown, mutes, overflow_enabled, place, replace_all};
#[cfg(test)]
pub use pointer::recording_cell;
pub use pointer::{Clicked, bell_cell, click_item, has_menu, is_displays_cell, press, scroll_item};

pub(crate) use dbus::{MAX_REGISTRATIONS, MAX_REGISTRATIONS_PER_APP};
pub(crate) use x11::{draws_x11, drop_all_x11, show_x11};

use icons::drawn_sizes;
use menu::{menu_open_for, open_layout};
use place::{Change, merge_item};

use crate::compositor::State;
use crate::input::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};
use crate::lockview::Origin;
use crate::spawn::SessionEnv;
use builtin::Builtin;
use dbus::Events;
use reprisekit::controls::endsession::Goal;
use reprisekit::icon::IconSource;
use reprisekit::trayart::TrayArt;
use reprisescene::TreeId;
use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::ping::{Ping, PingSource};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::thread::JoinHandle;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayItem {
    pub id: String,
    /// Keys its kept tray choice: a sandboxed app's id, else `Id`, else the program, else the bus
    /// name.
    pub key: String,
    pub service: String,
    pub path: String,
    /// `Title`, else the desktop entry name its `Id` or program names; a sandboxed app's own
    /// desktop entry name, else its app id.
    pub title: String,
    /// The `ToolTip` title, or `Title` when the item has none. Empty means no tip.
    pub tooltip: String,
    pub icon: ItemIcon,
    pub icon_theme_path: Option<PathBuf>,
    /// The icon a Customize choice keeps: `icon`'s name outside a sandbox, else that of the app's
    /// desktop entry, so no path a sandbox named is read in a later session.
    pub saved_icon: Option<String>,
    pub menu_path: Option<String>,
    /// `ItemIsMenu`: a click opens its menu, as it has nothing to activate.
    pub is_menu: bool,
    /// `Status` is `Passive`: it waits in `Tray::hidden`, shown only in the ^ flyout, with tray
    /// overflow on.
    pub passive: bool,
    /// The process owning `service`, whose next window a click on the item
    /// lets take focus; `None` when the bus would not say.
    pub pid: Option<i32>,
    /// The app `service` runs as: a sandboxed app's id, else the Reprise app scope's desktop id.
    pub app_id: Option<String>,
    /// `service` runs sandboxed: its windows take a raise by `app_id` only, never by `pid`.
    pub sandboxed: bool,
    /// `Status` is `NeedsAttention`: the cell shows `attention` when it has one.
    pub needs_attention: bool,
    /// `AttentionIconName` and `AttentionIconPixmap`.
    pub attention: ItemIcon,
    /// `OverlayIconName`, drawn over the icon's bottom-right quarter.
    pub overlay: ItemIcon,
    /// A Reprise program's `org.reprise.TrayItem.Art`: the interface may draw it in place of
    /// the item's own icon.
    pub art: Option<TrayArt>,
    /// Its key is one of [`place::REPRISE_ITEMS`] and the installed program of that name serves it.
    pub ours: bool,
    /// The X window of an icon of the old X11 kind, which no bus serves.
    pub x11: Option<u32>,
}

/// One of the icons an item names, decoded at the drawn sizes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemIcon {
    pub name: Option<String>,
    pub pixmaps: Arc<[IconSource]>,
    /// `name` from the theme, when there are no pixmaps.
    pub named: Arc<[IconSource]>,
}

impl ItemIcon {
    /// The name to decode; None when pixmaps stand in for it.
    fn wanted(&self) -> Option<&str> {
        self.name.as_deref().filter(|_| self.pixmaps.is_empty())
    }

    fn closest(&self, px: i32) -> Option<crate::raster::Canvas> {
        closest(&self.pixmaps, px).or_else(|| closest(&self.named, px))
    }
}

impl TrayItem {
    fn icons(&self) -> [&ItemIcon; 3] {
        [&self.icon, &self.attention, &self.overlay]
    }

    fn icons_mut(&mut self) -> [&mut ItemIcon; 3] {
        [&mut self.icon, &mut self.attention, &mut self.overlay]
    }

    pub fn name(&self) -> String {
        [&self.tooltip, &self.title, &self.key]
            .into_iter()
            .find(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or_default()
    }
}

/// reprise-netagent's `reprise.View` calls on the keyring prompt's grants, Disarm and Close
/// naming the serial their Arm answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyringCall {
    Arm,
    Disarm(u64),
    Close(u64),
}

pub enum TrayEvent {
    Added(TrayItem),
    Updated(TrayItem),
    Removed(String),
    MenuLayout {
        id: String,
        parent: i32,
        /// None when the menu could not be read.
        items: Option<Vec<MenuNode>>,
    },
    /// This item, which has a menu, has no `Activate` method for the click it was sent.
    NoActivate(String),
    Unavailable(String),
    Notify(Notification),
    CloseRequest(u32),
    /// The connection `sender` closes notification `id`, which is not open or not its own.
    TakeBack {
        id: u32,
        sender: String,
    },
    /// The sender with this unique name left the bus: nobody can run its actions.
    NotifySenderGone(String),
    /// What a method of the desktop's own interfaces asks for.
    Order(crate::fsjobs::OnLoop),
    /// An `org.freedesktop.ScreenSaver` cookie is held, which pauses the idle timer.
    ScreenSaverInhibited(bool),
    /// The Remote Desktop server took its name on the session bus or let it go.
    RemoteServer(bool),
    Launcher(crate::launcherentry::Msg),
    /// A bus name whose End Task closed windows without End Program left the bus.
    EndTaskCallerLeft(String),
}

/// Past the three lines a balloon shows, so the drawing decides what is cut.
pub const SUMMARY_CHARS: usize = 255;
/// Keeps the wrap bounded.
pub const BODY_CHARS: usize = 255;
pub const APP_CHARS: usize = 63;

pub fn clip(mut s: String, max: usize) -> String {
    if let Some((i, _)) = s.char_indices().nth(max) {
        s.truncate(i);
        s.shrink_to_fit();
    }
    s
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub id: u32,
    /// The `desktop-entry` hint's application name, else `app_name`; a sandboxed app's id stands in
    /// for both. May be empty.
    pub app: String,
    /// What `[notifications] no_balloons` and `no_sounds` name and the history groups by: see
    /// [`notify::program_key`].
    pub key: String,
    pub summary: String,
    /// Plain text: any markup was reduced by `notify::plain_text`.
    pub body: String,
    /// The `app_icon` name, else the desktop entry's icon; empty when neither resolves.
    pub app_icon: Vec<IconSource>,
    /// The `image-data` hint, else `image-path`; empty when neither resolves.
    pub image: Vec<IconSource>,
    /// That picture with its own shape, for a balloon's picture area: an `image-data` hint, an
    /// `image-path` raster file or the compositor's own picture, never an icon name.
    pub picture: Option<std::sync::Arc<IconSource>>,
    /// Milliseconds to stay up; -1 is the server default, 0 never expires.
    pub expire_timeout: i32,
    /// (key, label) pairs in the sender's order; `default` is a click on the body.
    pub actions: Vec<(String, String)>,
    /// Under `action-icons`, each button action's key decoded as an icon at
    /// [`ACTION_ICON_SIZES`], for those that resolve.
    pub action_icons: HashMap<String, Vec<IconSource>>,
    pub urgency: notify::Urgency,
    /// Shows through the automatic Do Not Disturb, with its normal timeout; Do Not Disturb turned
    /// on by hand still holds it. Only the compositor's own notices set it.
    pub passes_auto_dnd: bool,
    /// Not kept in the history once its balloon goes.
    pub transient: bool,
    /// Invoking an action leaves it open.
    pub resident: bool,
    pub sender: String,
    pub pid: Option<i32>,
    /// The app `sender` runs as, as [`TrayItem::app_id`] tells it.
    pub app_id: Option<String>,
    pub reply: Option<Box<Reply>>,
    pub sound: Option<repriseaudio::sounds::Sound>,
    /// The tray picture a Reprise program's balloon is about, shown in place of the app icon; see
    /// [`NoticeIcon::at`].
    pub art: Option<TrayArt>,
    /// A button gives a permission, says the sender: [`State::consent_refuses_answer`] checks who.
    pub consent: bool,
}

/// An icon as a notice sent it, with the tray picture it is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoticeIcon<'a> {
    pub sent: &'a [IconSource],
    pub art: Option<TrayArt>,
}

impl NoticeIcon<'_> {
    /// Interface `i`'s picture for the art drawn at `px`, else the sent icon closest to `px`.
    pub fn at(self, i: reprisekit::interface::Interface, px: i32) -> Option<crate::raster::Canvas> {
        (self.art)
            .map(|a| reprisekit::interfaces::tray_art(i, a, px))
            .or_else(|| closest(self.sent, px))
    }

    pub fn is_empty(self) -> bool {
        self.sent.is_empty() && self.art.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub placeholder: String,
    pub send: String,
}

/// The reply button's label where a notification names none.
pub fn reply_send() -> String {
    reprisekit::tr!("notify-reply-send")
}

impl Notification {
    pub fn new(id: u32, summary: String, body: String) -> Notification {
        Notification {
            id,
            app: String::new(),
            key: String::new(),
            summary,
            body,
            app_icon: Vec::new(),
            image: Vec::new(),
            picture: None,
            expire_timeout: -1,
            actions: Vec::new(),
            action_icons: Default::default(),
            urgency: notify::Urgency::Normal,
            passes_auto_dnd: false,
            transient: false,
            resident: false,
            sender: String::new(),
            pid: None,
            app_id: None,
            reply: None,
            sound: None,
            art: None,
            consent: false,
        }
    }

    pub fn app_icon(&self) -> NoticeIcon<'_> {
        NoticeIcon { sent: &self.app_icon, art: self.art }
    }

    pub fn balloon_icon(&self) -> NoticeIcon<'_> {
        if self.image.is_empty() {
            self.app_icon()
        } else {
            NoticeIcon { sent: &self.image, art: None }
        }
    }

    pub fn has_action(&self, key: &str) -> bool {
        self.actions.iter().any(|(k, _)| k == key)
    }

    pub fn button_actions(&self) -> impl Iterator<Item = &(String, String)> {
        self.actions.iter().filter(|(k, _)| k != notify::DEFAULT_ACTION)
    }
}

#[derive(Debug)]
pub enum TrayCommand {
    /// `x`, `y` is in layout coordinates, on the bar's or flyout's edge facing the screen. `token`
    /// goes out through `ProvideXdgActivationToken` first; a click `by_key` also through a Reprise
    /// item's `org.reprise.TrayItem.ProvidePlatformData`.
    Click {
        id: String,
        x: i32,
        y: i32,
        kind: ClickKind,
        token: Option<String>,
        by_key: bool,
    },
    /// `delta` is in wheel steps, positive away from the user (up, or left).
    Scroll {
        id: String,
        delta: i32,
        horizontal: bool,
    },
    GetLayout {
        id: String,
        parent: i32,
    },
    /// `token` goes out as for `Click`.
    MenuEvent {
        id: String,
        item: i32,
        token: String,
    },
    /// Emits `NotificationClosed`; `reason` is its code (1 expired, 2 dismissed, 3 by call).
    NotificationClosed {
        id: u32,
        reason: u32,
    },
    Replied {
        id: u32,
        text: String,
    },
    ActionInvoked {
        id: u32,
        key: String,
        token: Option<String>,
    },
    Appearance(Box<settings::Appearance>),
    IconTheme(std::sync::Arc<crate::icontheme::IconTheme>),
    Apps(std::sync::Arc<[reprisefs::apps::AppEntry]>),
    /// The px item icons are drawn at ([`icons::icon_sizes`]): every icon is decoded again at them.
    IconSizes(Vec<i32>),
    /// Who sees the desktop or whether that view is locked changed ([`State::view`]):
    /// `reprise.View`'s properties and the ScreenSaver's `GetActive` follow it.
    View(reprisebus::view::View),
    /// The session this one gave way to ended: ask again for the names nobody holds now.
    RetakeNames,
    Shutdown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickKind {
    Activate,
    SecondaryActivate,
    ContextMenu,
}

impl ClickKind {
    pub fn method(self) -> &'static str {
        match self {
            ClickKind::Activate => "Activate",
            ClickKind::SecondaryActivate => "SecondaryActivate",
            ClickKind::ContextMenu => "ContextMenu",
        }
    }

    fn button(self) -> u32 {
        match self {
            ClickKind::Activate => BTN_LEFT,
            ClickKind::SecondaryActivate => BTN_MIDDLE,
            ClickKind::ContextMenu => BTN_RIGHT,
        }
    }
}

pub struct Tray {
    pub items: Vec<TrayItem>,
    /// The items behind the ^ cell: Passive ones and those set to hide. Empty while overflow is
    /// off.
    pub hidden: Vec<TrayItem>,
    /// The items whose system icon is turned off (`[taskbar] icons_off`): listed in
    /// Customize, drawn nowhere.
    pub off: Vec<TrayItem>,
    pub choices: BTreeMap<String, Remembered>,
    order: Order,
    pub flyout: Option<crate::trayflyout::FlyoutView>,
    pub commands: async_channel::Sender<TrayCommand>,
    source: RegistrationToken,
    thread: Option<JoinHandle<()>>,
    /// The click whose root menu was requested, waiting for its layout.
    pub pending_menu: Option<Clicked>,
    /// The last `Activate` sent, as `pending_menu` holds a menu's request: an item without the
    /// method opens its menu there ([`pointer::no_activate`]).
    activated: Option<Clicked>,
    pub submenus: Submenus,
    held: Option<drag::Held>,
    /// Wheel motion short of a whole notch: (cell index, [vertical, horizontal]).
    wheel: Option<(usize, [reprisekit::pointer::WheelCarry; 2])>,
    /// `item_icon`'s answers by (item id, px, needs attention), dropped when an item's icons
    /// change: a redraw must not rescale every pixmap.
    icon_cache: HashMap<(String, i32, bool), Option<Arc<reprisekit::icon::TrayIcon>>>,
    /// The [`icons::icon_sizes`] the D-Bus thread decodes item icons at.
    icon_sizes: Vec<i32>,
    /// The session's view as last sent, `None` before the first.
    view: Option<reprisebus::view::View>,
    restore: Option<restore::Pending>,
}

impl Tray {
    pub fn shown(&self) -> &[TrayItem] {
        &self.items
    }

    fn send(&mut self, cmd: TrayCommand) {
        if self.commands.try_send(cmd).is_err() {
            log::debug!("tray: D-Bus thread is gone; dropping a command");
        }
    }

    fn all(&self) -> impl Iterator<Item = &TrayItem> {
        self.items.iter().chain(&self.hidden).chain(&self.off)
    }

    pub fn item(&self, id: &str) -> Option<&TrayItem> {
        self.all().find(|i| i.id == id)
    }

    pub fn item_at(&self, row: &Row, index: usize) -> Option<&TrayItem> {
        match row.at(index)? {
            Cell::Item(i) => self.items.get(i),
            Cell::Hidden(i) => self.hidden.get(hidden_index(self.hidden.len(), row.revealed, i)?),
            Cell::Builtin(_) => None,
        }
    }

    pub(crate) fn calling(&self) -> Vec<bool> {
        (self.shown().iter()).map(|i| place::calls(i, behaviour_of(&self.choices, i))).collect()
    }

    /// The items a bar with `folded` of its own keeps behind its ^ cell or arrow.
    fn behind(&self, folded: usize) -> impl Iterator<Item = &TrayItem> {
        let kept = kept_items(&self.calling(), folded);
        let folded = (self.shown().iter().enumerate())
            .filter_map(move |(i, item)| (!kept.contains(&i)).then_some(item));
        self.hidden.iter().chain(folded)
    }
}

/// Which shown items stay on a bar that folds `folded` of them, in order: the first ones fold
/// first, those `calling` for attention after all others.
fn kept_items(calling: &[bool], folded: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..calling.len()).collect();
    order.sort_by_key(|&i| calling[i]);
    let mut kept = order.split_off(folded.min(order.len()));
    kept.sort_unstable();
    kept
}

/// How a bar's tray cells run: the open run's hidden items, the leading built-in cells, the items
/// and the other built-in cells, without those the bar has no room for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    revealed: usize,
    leading: usize,
    /// Indices into the shown items.
    items: Vec<usize>,
    /// The `leading` ones first.
    own: Vec<Builtin>,
}

/// `Item` counts the shown items, folded ones too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    Hidden(usize),
    Item(usize),
    Builtin(Builtin),
}

impl Row {
    /// The row of a bar that folds `folded` of the shown items and leaves `dropped` of the built-in
    /// cells `own` out; `calling` as [`Tray::calling`] has it.
    fn new(
        revealed: usize,
        calling: &[bool],
        own: &[Builtin],
        (folded, dropped): (usize, usize),
    ) -> Row {
        let gone: Vec<_> = own.iter().rev().filter(|b| !b.live()).take(dropped).collect();
        let own: Vec<_> = own.iter().filter(|b| !gone.contains(b)).copied().collect();
        Row {
            revealed,
            leading: own.iter().filter(|b| b.leads()).count(),
            items: kept_items(calling, folded),
            own,
        }
    }

    pub fn at(&self, index: usize) -> Option<Cell> {
        let Some(i) = index.checked_sub(self.revealed) else {
            return Some(Cell::Hidden(index));
        };
        if i < self.leading {
            return self.own.get(i).copied().map(Cell::Builtin);
        }
        match self.items.get(i - self.leading) {
            Some(&k) => Some(Cell::Item(k)),
            None => self.own.get(i - self.items.len()).copied().map(Cell::Builtin),
        }
    }

    fn item_cells(&self) -> std::ops::Range<usize> {
        let start = self.revealed + self.leading;
        start..start + self.items.len()
    }
}

/// Where revealed cell `i` lies in `Tray::hidden`: the run shows its last items, nearest the shown
/// icons. `None` when the run shrank under the draw.
fn hidden_index(len: usize, revealed: usize, i: usize) -> Option<usize> {
    (len + i).checked_sub(revealed).filter(|&k| k < len && i < revealed)
}

pub fn keep_run<T>(icons: &mut Vec<T>, run: usize, kept: usize) {
    icons.drain(..run.saturating_sub(kept));
}

/// Leaves in `icons`, one for each cell of a bar with room for all, those of the cells `layout`
/// has room for. `calling` and `own` as [`Row::new`] takes them.
pub fn keep_cells<T>(
    icons: &mut Vec<T>,
    calling: &[bool],
    own: &[Builtin],
    layout: &reprisekit::taskbar::TaskbarLayout,
) {
    let row = |left_out| Row::new(layout.tray_hidden, calling, own, left_out);
    let (whole, kept) = (row((0, 0)), row((layout.tray_folded, layout.tray_dropped)));
    let cells: Vec<Cell> = (0..icons.len()).map_while(|i| kept.at(i)).collect();
    let mut index = 0;
    icons.retain(|_| {
        index += 1;
        whole.at(index - 1).is_some_and(|c| cells.contains(&c))
    });
}

pub fn item_pid(state: &State, bar: TreeId, index: usize) -> Option<i32> {
    let tray = state.tray.as_ref()?;
    tray.item_at(&row(state, bar), index)?.pid
}

pub(crate) fn row(state: &State, bar: TreeId) -> Row {
    state.bar(bar).map_or_else(Row::default, |b| row_of(state, &b.layout))
}

fn row_of(state: &State, layout: &reprisekit::taskbar::TaskbarLayout) -> Row {
    let calling = state.tray.as_ref().map_or_else(Vec::new, Tray::calling);
    Row::new(
        layout.tray_hidden,
        &calling,
        &builtin::shown(state),
        (layout.tray_folded, layout.tray_dropped),
    )
}

pub(crate) fn behind(state: &State, output: &Output) -> Vec<TrayItem> {
    let bar = state.bars.iter().find(|b| b.output == *output);
    let folded = bar.map_or(0, |b| b.layout.tray_folded);
    (state.tray.iter()).flat_map(|t| t.behind(folded).cloned()).collect()
}

pub fn cell_at(state: &State, bar: TreeId, index: usize) -> Option<Cell> {
    row(state, bar).at(index)
}

fn take_events(state: &mut State, ping: &Ping, events: &Receiver<TrayEvent>) {
    let pending: Vec<TrayEvent> = events.try_iter().take(EVENTS_PER_WAKE).collect();
    if pending.len() == EVENTS_PER_WAKE {
        ping.ping();
    }
    crate::notifyview::hold(state, |state| {
        for ev in pending {
            handle_event(state, ev);
        }
    });
}

/// Events one wake handles; the rest wait for the next pass of the loop, so a flood from the bus
/// shares the loop with input and frames.
const EVENTS_PER_WAKE: usize = 64;

pub fn setup(state: &mut State) {
    let (events, source, arrived) = match Events::new() {
        Ok(new) => new,
        Err(e) => return log::warn!("no way to wake the loop: {e}; tray disabled"),
    };
    let appearance = settings::Appearance::live(state);
    state.toolkits.told_order = Some(appearance.rgba_order);
    let icon_theme = state.icons.theme();
    let pads = state.devices.pads.shared();
    let sizes = drawn_sizes(state);
    let names = names(&state.env);
    let ping = events.ping.clone();
    let started = dbus::start(events, appearance, icon_theme, pads, sizes, names);
    let Some((commands, thread)) = started else {
        log::warn!("tray: could not start the D-Bus thread; tray disabled");
        return;
    };
    install(state, ping, source, arrived, commands, Some(thread));
    send_apps(state);
}

fn names(env: &SessionEnv) -> dbus::Names {
    dbus::Names {
        defers: env.defers_user_units,
        keeps_tray: env.is_text_login(),
        view: reprisebus::view::name(&own_session(env)),
    }
}

pub(crate) fn send_apps(state: &mut State) {
    let apps = state.app_index.as_slice().into();
    send(state, TrayCommand::Apps(apps));
}

/// A tray with no D-Bus thread; the receiver hears the commands.
#[cfg(test)]
pub fn headless(state: &mut State) -> (Events, async_channel::Receiver<TrayCommand>) {
    let (events, source, arrived) = Events::new().expect("ping");
    let (commands, heard) = async_channel::unbounded();
    install(state, events.ping.clone(), source, arrived, commands, None);
    (events, heard)
}

fn install(
    state: &mut State,
    ping: Ping,
    source: PingSource,
    events: Receiver<TrayEvent>,
    commands: async_channel::Sender<TrayCommand>,
    thread: Option<JoinHandle<()>>,
) {
    restore::cancel(state);
    let token = state
        .handle
        .insert_source(source, move |(), &mut (), state| take_events(state, &ping, &events));
    let source = match token {
        Ok(t) => t,
        Err(e) => {
            // Nothing would drain the event queue, so the thread must not fill it.
            log::warn!("could not wait for events ({}); tray disabled", e.error);
            let _ = commands.try_send(TrayCommand::Shutdown);
            return;
        }
    };
    let saved = state.persisted.clone().unwrap_or_default();
    state.tray = Some(Tray {
        items: Vec::new(),
        hidden: Vec::new(),
        off: Vec::new(),
        choices: customize::trusted_icons(saved.tray_icons),
        order: Order::new(saved.tray_row),
        flyout: None,
        commands,
        source,
        thread,
        pending_menu: None,
        activated: None,
        submenus: Submenus::default(),
        held: None,
        wheel: None,
        icon_cache: HashMap::new(),
        icon_sizes: drawn_sizes(state),
        view: None,
        restore: None,
    });
}

/// The Customize choices and the cell order from a state file read after the start, with the
/// items registered since noted in it.
pub(crate) fn take_saved(state: &mut State, p: &crate::state::Persisted) {
    let Some(tray) = state.tray.as_mut() else {
        return;
    };
    tray.choices = customize::trusted_icons(p.tray_icons.clone());
    let (mut order, mut noted) = (Order::new(p.tray_row.clone()), false);
    let keys: Vec<(String, bool)> = tray.all().map(|i| (i.key.clone(), i.ours)).collect();
    for (key, ours) in &keys {
        noted |= order.note(key, *ours, |k| keys.iter().any(|(r, _)| r == k));
    }
    if let Some(read) = crate::state::Read::of(state.persisted.as_ref()).filter(|_| noted) {
        crate::state::save_tray_order(read, &order);
    }
    tray.order = order;
    place::replace_all(state);
}

pub fn shutdown(state: &mut State) {
    crate::trayflyout::close(state);
    restore::cancel(state);
    let Some(mut tray) = state.tray.take() else {
        return;
    };
    let _ = tray.commands.try_send(TrayCommand::Shutdown);
    state.handle.remove(tray.source);
    // No join: the thread ends after Shutdown or with the process.
    drop(tray.thread.take());
}

pub fn notification_closed(state: &mut State, id: u32, reason: u32) {
    send(state, TrayCommand::NotificationClosed { id, reason });
}

/// Sends [`TrayCommand::View`] when the session's view changed.
pub(crate) fn publish_view(state: &mut State) {
    let view = state.view();
    let Some(tray) = state.tray.as_mut() else {
        return;
    };
    if tray.view.replace(view) != Some(view) {
        tray.send(TrayCommand::View(view));
    }
}

/// Tells programs the look: X11 ones by XSETTINGS, the others by the settings portal.
pub(crate) fn send_look(state: &mut State, appearance: settings::Appearance) {
    state.toolkits.told_order = Some(appearance.rgba_order);
    state.sync_x11_look(&appearance);
    send(state, TrayCommand::Appearance(Box::new(appearance)));
}

/// Queue a command for the D-Bus thread, if the tray is up. A click or a menu row is the user
/// acting on the item, so the window it opens takes focus until the user turns (`mapfocus::grant`),
/// and its process may raise a window it has though it answers with a token of its own
/// ([`crate::activation::Raises`]); for a sandboxed item its app may, since a sandboxed window
/// takes no raise by process. A primary click also starts [`restore`]'s grace.
pub(crate) fn send(state: &mut State, cmd: TrayCommand) {
    let Some(tray) = state.tray.as_ref() else {
        return;
    };
    if let TrayCommand::Click { id, .. } | TrayCommand::MenuEvent { id, .. } = &cmd
        && let Some(item) = tray.item(id)
    {
        let (mut pid, mut app) = (item.pid, item.app_id.clone().filter(|_| item.sandboxed));
        let x11 = item.x11.is_some();
        let primary = matches!(&cmd, TrayCommand::Click { kind: ClickKind::Activate, .. });
        let owner = primary.then(|| restore::owner(state, item)).flatten();
        let wine = x11 && pid.is_some_and(|p| state.note_wine_click(p));
        if wine {
            (pid, app) = (None, None);
        }
        // Ahead of the click: the program hides a window that it takes for shown.
        if let Some(owner) = owner.as_ref().filter(|_| x11) {
            state.tell_minimized(|state, w| {
                let its = restore::claims(state, owner, w) || wine && state.runs_in_wine(w.id);
                its && state.on_current_desktop(w.id)
            });
        }
        if let Some(pid) = pid {
            crate::mapfocus::grant(pid, state.turns.at_act());
            state.turns.picked_for(pid);
        }
        let app = app.and_then(|a| state.desktop_id_of(&a));
        state.grant_raise(app, pid);
        if let Some(owner) = owner {
            restore::clicked(state, owner);
        }
    }
    let Some(tray) = state.tray.as_mut() else {
        return;
    };
    match &cmd {
        TrayCommand::Click { id, x, y, kind, .. }
            if let Some(window) = tray.item(id).and_then(|i| i.x11) =>
        {
            state.x11_icon_clicked(window, kind.button(), (*x, *y));
        }
        _ => tray.send(cmd),
    }
}

/// The logind session this compositor runs in, empty outside one: its cgroup's, else the
/// `XDG_SESSION_ID` it started with.
fn own_session(env: &SessionEnv) -> String {
    let xdg = env.session_id.as_deref().unwrap_or_default();
    reprisebus::netagent::served_session(&reprisebus::logind::own_cgroup(), xdg)
}

/// Whether `asked` is [`own_session`]: another Reprise desktop of the user may own the Tray name.
/// A refusal is logged with `what` was asked for.
fn ours(state: &State, asked: &str, what: &str) -> bool {
    let own = own_session(&state.env);
    let ours = !own.is_empty() && own == asked;
    if !ours {
        log::info!("{what} asked for in session {asked:?}, not this one ({own:?}); refused");
    }
    ours
}

/// Logs an order for `what` that comes from behind the lock.
fn unlocked(state: &State, what: &str) -> bool {
    let locked = state.desktop_locked();
    if locked {
        log::info!("{what} asked for while locked; ignored");
    }
    !locked
}

fn restart(state: &mut State) {
    if unlocked(state, "restart") {
        let cmd = state.config.power.reboot.clone();
        crate::sessionend::begin(state, Goal::Restart, Some(cmd), Origin::Desktop);
    }
}

fn log_off(state: &mut State, session: &str) -> bool {
    let may = ours(state, session, "log off") && unlocked(state, "log off");
    if may {
        crate::sessionend::begin(state, Goal::LogOff, None, Origin::Desktop);
    }
    may
}

fn disconnect(state: &mut State, session: &str) -> bool {
    if !ours(state, session, "disconnect") || !unlocked(state, "disconnect") {
        return false;
    }
    if crate::console::disconnect_offered(state) {
        crate::console::disconnect(state);
    } else if crate::loginlink::desk_offers(state) {
        crate::loginlink::switch_user(state, Origin::Desktop);
    } else {
        log::info!("disconnect asked for with no login screen to show; ignored");
        return false;
    }
    true
}

fn toggle_recording(state: &mut State, session: &str) -> bool {
    if !ours(state, session, "screen recording toggle") {
        return false;
    }
    let was = state.recording.is_some();
    state.toggle_screen_recording();
    was || state.recording.is_some()
}

fn toggle_magnifier(state: &mut State, session: &str) -> bool {
    let may = ours(state, session, "magnifier toggle") && unlocked(state, "magnifier toggle");
    if may {
        state.toggle_magnifier();
    }
    may
}

fn show_picker(state: &mut State, session: &str) -> bool {
    let may = ours(state, session, "screenshot picker") && unlocked(state, "screenshot picker");
    if may {
        state.open_region_for_program();
    }
    may
}

/// `caller` is a pid.
pub(crate) fn show_run(state: &mut State, caller: Option<i32>) {
    if !unlocked(state, "Run") {
        return;
    }
    match caller.and_then(|pid| state.task_manager_frame_of(pid)) {
        Some(frame) => {
            let d = crate::dialog::Dialog::new_task(&state.dialogs.run_history, frame);
            state.open_run_box(d);
        }
        None => state.run_action(&crate::config::Action::Run, 0),
    }
}

fn handle_event(state: &mut State, ev: TrayEvent) {
    match ev {
        TrayEvent::Added(item) | TrayEvent::Updated(item) => {
            let overflow = overflow_enabled(&state.config);
            let off = &state.config.taskbar.icons_off;
            let Some(tray) = state.tray.as_mut() else {
                return;
            };
            let id = item.id.clone();
            let items = (tray.items.iter()).chain(&tray.hidden).chain(&tray.off);
            let registered = |k: &str| items.clone().any(|i| i.key == k);
            let noted = tray.order.note(&item.key, item.ours, registered);
            if let Some(read) = crate::state::Read::of(state.persisted.as_ref()).filter(|_| noted) {
                crate::state::save_tray_order(read, &tray.order);
            }
            let at = place(&item, behaviour_of(&tray.choices, &item), overflow, off);
            let lists = [&mut tray.items, &mut tray.hidden, &mut tray.off];
            let change = merge_item(lists, &tray.order, item, at);
            match change {
                Change::Icon => tray.icon_cache.retain(|(cached, ..), _| *cached != id),
                Change::Status => {}
                Change::None => crate::access::touch(state),
            }
            if change != Change::None {
                state.redraw_taskbars();
            }
        }
        TrayEvent::Removed(id) => {
            let Some(tray) = state.tray.as_mut() else {
                return;
            };
            tray.icon_cache.retain(|(cached, ..), _| *cached != id);
            for l in [&mut tray.items, &mut tray.hidden, &mut tray.off] {
                l.retain(|i| i.id != id);
            }
            // Also each item's end when the bus connection drops, which takes its menu request.
            let dropped = (tray.pending_menu).take_if(|c| c.id == id).is_some();
            tray.submenus.forget_item(&id);
            if dropped {
                crate::autohideview::poke(state);
            }
            if menu_open_for(state, &id) {
                state.close_menu();
            }
            state.redraw_taskbars();
        }
        TrayEvent::MenuLayout { id, parent, items } => open_layout(state, id, parent, items),
        TrayEvent::NoActivate(id) => pointer::no_activate(state, &id),
        TrayEvent::Unavailable(reason) => log::warn!("tray unavailable: {reason}"),
        TrayEvent::Notify(n) => {
            if mutes(state, &n) {
                notification_closed(state, n.id, crate::notifyview::REASON_DISMISSED);
            } else {
                crate::notifyview::show(state, n);
            }
        }
        TrayEvent::Order(order) => order(state),
        TrayEvent::RemoteServer(on) => {
            if state.backend.is_some() {
                crate::standby::rdp_changed(state, on);
            }
        }
        TrayEvent::Launcher(msg) => {
            let applied = state.launcher_entries.apply(msg);
            if let Some(app) = applied.urgent {
                state.launcher_urgent(&app);
            }
            if applied.redraw {
                state.redraw_taskbars();
            }
        }
        TrayEvent::CloseRequest(id) => {
            crate::notifyview::close(state, id, crate::notifyview::REASON_CLOSED)
        }
        TrayEvent::TakeBack { id, sender } => crate::notifyview::take_back(state, id, &sender),
        TrayEvent::NotifySenderGone(name) => crate::notifyview::sender_gone(state, &name),
        TrayEvent::ScreenSaverInhibited(on) => {
            state.idle.bus_inhibited = on;
            crate::idle::inhibition_changed(state);
        }
        TrayEvent::EndTaskCallerLeft(name) => state.end_task_caller_left(&name),
    }
}
