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

pub use customize::{Remembered, apply_choices, customize, system_icons};
pub(crate) use customize::{customize_icon_landed, customize_interface_changed};
pub use icons::{
    ACTION_ICON_SIZES, IconFiles, NOTIFY_SIZES, bar_icons, closest, decode_item_icons,
    decode_named_at, drawn_from, invalidate_icons, item_icon, item_pixmaps, sync_icon_sizes,
};
pub use menu::{
    DEFAULT_PROP, MenuNode, Submenus, forget_output, menu_activate, menu_hover, menus_closed,
    menus_closed_above,
};
pub use place::{Order, behaviour_of, chevron_shown, mutes, overflow_enabled, place, replace_all};
pub(crate) use pointer::bar_cell;
#[cfg(test)]
pub use pointer::recording_cell;
pub use pointer::{Clicked, bell_cell, click_item, is_displays_cell, press, scroll_item};

use icons::drawn_sizes;
use menu::{menu_open_for, open_layout};
use place::{Change, merge_item};

use crate::compositor::State;
use builtin::Builtin;
use reprisekit::icon::IconSource;
use reprisekit::trayart::TrayArt;
use reprisescene::TreeId;
use smithay::output::Output;
use smithay::reexports::calloop::{
    Interest, Mode, PostAction, RegistrationToken, generic::Generic,
};
use std::collections::{BTreeMap, HashMap};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::thread::JoinHandle;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayItem {
    pub id: String,
    /// What its tray choice is kept under across restarts: a sandboxed
    /// app's own app id, else its `Id` property, else the program serving
    /// it, else its bus name.
    pub key: String,
    pub service: String,
    pub path: String,
    /// `Title`, else the desktop entry name its `Id` or program names; a sandboxed app's own
    /// desktop entry name, else its app id.
    pub title: String,
    /// What the taskbar tooltip shows: the `ToolTip` property's title, or
    /// `Title` when the item has none. Empty means no tip.
    pub tooltip: String,
    pub icon_name: Option<String>,
    pub icon_theme_path: Option<PathBuf>,
    /// What a Customize choice keeps as the item's icon: `icon_name` outside a sandbox, else the
    /// app's desktop entry icon, so no path a sandbox named is read in a later session.
    pub saved_icon: Option<String>,
    pub pixmaps: Arc<[IconSource]>,
    pub named: Arc<[IconSource]>,
    pub menu_path: Option<String>,
    /// `ItemIsMenu`: a click opens its menu, as it has nothing to activate.
    pub is_menu: bool,
    /// `Status` is `Passive`: the item asks not to be shown. It waits in
    /// `Tray::hidden`, shown only in the flyout behind the ^ cell when tray
    /// overflow is on.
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
    /// Its key is one of [`place::REPRISE_ITEMS`] and the installed program of that name serves
    /// it.
    pub ours: bool,
}

/// A second icon an item names besides its own, decoded at the drawn sizes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemIcon {
    pub name: Option<String>,
    pub pixmaps: Arc<[IconSource]>,
    /// `name` from the theme, when there are no pixmaps.
    pub named: Arc<[IconSource]>,
}

impl TrayItem {
    /// What the item is spoken as: its tooltip, else its title, else its key.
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

#[derive(Debug)]
pub enum TrayEvent {
    Added(TrayItem),
    Updated(TrayItem),
    Removed(String),
    MenuLayout {
        id: String,
        parent: i32,
        items: Vec<MenuNode>,
    },
    /// This item, which has a menu, has no `Activate` method for the click it was sent.
    NoActivate(String),
    Unavailable(String),
    Notify(Notification),
    /// Programs whose notifications came before the first app index named them: (key, name).
    NotifyNames(Vec<(String, String)>),
    CloseRequest(u32),
    /// The connection `sender` closes notification `id`, which is not open or not its own.
    TakeBack {
        id: u32,
        sender: String,
    },
    /// A notification's sender left the bus (its unique name): its actions
    /// have nobody to run them.
    NotifySenderGone(String),
    Customize,
    /// `org.reprise.Tray.CriticalTurnOff`: a critical battery turns the
    /// computer off without the session-end prompt.
    CriticalTurnOff,
    /// `org.reprise.Tray.Restart`: Restart, with programs asked to close first as from Start.
    Restart,
    /// `org.reprise.Tray.LogOff` for logind session `session`: Log Off, with programs asked to
    /// close first as from Start, when it is this compositor's; `reply` says whether it began.
    LogOff {
        session: String,
        reply: async_channel::Sender<bool>,
    },
    /// `org.reprise.Tray.Disconnect` for logind session `session`: Disconnect for a remote
    /// viewer, else Switch User, when it is this compositor's; `reply` says whether either began.
    Disconnect {
        session: String,
        reply: async_channel::Sender<bool>,
    },
    /// `org.reprise.Tray.EmptyRecycleBin`: the low disk space warning's button.
    EmptyRecycleBin,
    /// `org.reprise.Tray.DumpInput`, answered with the lines it logged.
    DumpInput(async_channel::Sender<String>),
    /// `org.reprise.Tray.ToggleScreenRecording`, `ToggleMagnifier` or `ShowScreenshotPicker` for
    /// logind session `session`, done when it is this compositor's; `reply` says whether it acted.
    OnScreen {
        act: ScreenAct,
        session: String,
        reply: async_channel::Sender<bool>,
    },
    /// `org.reprise.Tray.ShowRun`, from the caller's pid: Task Manager's Create New Task over a
    /// Task Manager window of that pid, Run for any other caller.
    ShowRun(Option<i32>),
    Identify(Vec<String>),
    /// `org.reprise.Tray.SetPrimary`: Settings' "Use as the primary display", answered on
    /// `reply` once saved.
    SetPrimary {
        output: String,
        reply: async_channel::Sender<bool>,
    },
    /// `org.reprise.Tray.PreviewScreenSaver`: Settings' Preview, with the page's options.
    PreviewScreenSaver(repriseconf::config::ScreensaverConfig),
    /// `org.reprise.Tray.ForgetWindowFrames`: Settings' Forget Positions.
    ForgetWindowFrames,
    /// `org.reprise.Tray.ReloadRemembered`: Settings imported `windows.toml` and `filedialog.toml`.
    ReloadRemembered,
    /// Whether any `org.freedesktop.ScreenSaver` cookie is held: the idle
    /// timer is paused while one is.
    ScreenSaverInhibited(bool),
    /// Whether any caller of `org.reprise.Tray.WatchResponding` is still on the bus.
    WatchResponding(bool),
    /// `org.reprise.Tray.CloseWindows` from the bus name `caller`, answered on `reply`.
    WindowsOf {
        pids: Vec<i32>,
        caller: Option<String>,
        reply: async_channel::Sender<u32>,
    },
    /// `org.reprise.Tray.CloseWindow`, `EndTaskWindow`, `ActivateWindow`, `MinimizeWindow` or
    /// `MaximizeWindow`, answered on `reply`.
    OnWindow {
        id: u64,
        act: reprisebus::tray::WindowAct,
        /// The sender of an `EndTaskWindow`.
        caller: Option<String>,
        reply: async_channel::Sender<bool>,
    },
    /// A bus name whose End Task closed windows without End Program left the bus.
    EndTaskCallerLeft(String),
    /// `org.reprise.Tray.TaskWindows`, answered on `reply`.
    WindowsByApp(async_channel::Sender<Vec<reprisebus::tray::AppWindow>>),
    /// `org.reprise.Tray.ActivationFor` from Explorer's FileManager1 or a single-instance program's
    /// hand-off: a token on `reply` when the caller, by its process `lineage` and `session`, holds
    /// the keyboard; else an empty one.
    ActivationFor {
        lineage: Vec<i32>,
        session: Option<i32>,
        reply: async_channel::Sender<String>,
    },
    /// `org.reprise.Tray.Launch` from Explorer, by its process `lineage` and `session`, answered
    /// on `reply` once started ([`crate::State::start_asked`]).
    Launch {
        start: reprisebus::tray::Start,
        lineage: Vec<i32>,
        session: Option<i32>,
        reply: async_channel::Sender<reprisebus::tray::StartedWire>,
    },
    /// reprise-netagent's `call` on `reprise.View`, answered on `reply`
    /// ([`crate::State::keyring_call`]).
    KeyringGrant {
        call: KeyringCall,
        reply: async_channel::Sender<u64>,
    },
    /// `org.reprise.Tray.WindowIcon`, answered on `reply`.
    WindowIcon {
        lineages: Vec<Vec<crate::streamwindow::Step>>,
        title: String,
        reply: async_channel::Sender<reprisebus::tray::WindowIconWire>,
    },
}

/// The longest title a peer's notification keeps: past the three lines a balloon
/// shows, so the drawing's own wrap and "..." decide what shows.
pub const SUMMARY_CHARS: usize = 255;
/// The longest body a peer's notification keeps, so the wrap stays bounded.
pub const BODY_CHARS: usize = 255;
/// The longest sender name a notification keeps.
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
    /// Who sent it: the `desktop-entry` hint's application name, else the
    /// `app_name` it gave; a sandboxed app's own app id stands in for both.
    /// May be empty.
    pub app: String,
    /// The program as `[notifications] no_balloons` and `no_sounds` name it, and the history
    /// groups it: the `desktop-entry` hint, else the `app_name`, a sandboxed app's own app id in
    /// place of both. See [`notify::program_key`].
    pub key: String,
    pub summary: String,
    /// Plain text: any markup was reduced by `notify::plain_text`.
    pub body: String,
    /// The `app_icon` name, else the desktop entry's icon, decoded by the
    /// D-Bus thread; empty when neither resolves.
    pub app_icon: Vec<IconSource>,
    /// The `image-data` hint, else `image-path`, decoded by the D-Bus
    /// thread; empty when neither resolves.
    pub image: Vec<IconSource>,
    /// That picture with its own shape, for a balloon's picture area: an `image-data` hint, an
    /// `image-path` raster file or the compositor's own picture, never an icon name.
    pub picture: Option<std::sync::Arc<IconSource>>,
    /// Milliseconds to stay up; -1 asks for the server default, 0 never
    /// expires on its own.
    pub expire_timeout: i32,
    /// (key, label) pairs in the sender's order, `default` among them when
    /// a click on the body should run something.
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
    /// What its balloon plays; None is silent.
    pub sound: Option<repriseaudio::sounds::Sound>,
    /// The tray picture a Reprise program's balloon is about, shown in place of the app icon; see
    /// [`NoticeIcon::at`].
    pub art: Option<TrayArt>,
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
        }
    }

    pub fn app_icon(&self) -> NoticeIcon<'_> {
        NoticeIcon {
            sent: &self.app_icon,
            art: self.art,
        }
    }

    /// What a balloon draws as its one icon: the picture, else the app icon.
    pub fn balloon_icon(&self) -> NoticeIcon<'_> {
        if self.image.is_empty() {
            self.app_icon()
        } else {
            NoticeIcon {
                sent: &self.image,
                art: None,
            }
        }
    }

    pub fn has_action(&self, key: &str) -> bool {
        self.actions.iter().any(|(k, _)| k == key)
    }

    pub fn button_actions(&self) -> impl Iterator<Item = &(String, String)> {
        self.actions
            .iter()
            .filter(|(k, _)| k != notify::DEFAULT_ACTION)
    }
}

#[derive(Debug)]
pub enum TrayCommand {
    /// A click on the icon, reported at layout (`x`, `y`): over the
    /// icon's centre, on the bar's or flyout's edge facing the screen.
    /// `token` goes to the item through `ProvideXdgActivationToken` first; a click `by_key` also
    /// tells a Reprise item so through `org.reprise.TrayItem.ProvidePlatformData`.
    Click {
        id: String,
        x: i32,
        y: i32,
        kind: ClickKind,
        token: Option<String>,
        by_key: bool,
    },
    /// A wheel step over the icon. `delta` is in wheel steps in the item's
    /// own convention, positive away from the user (up, or left).
    Scroll {
        id: String,
        delta: i32,
        orientation: Orientation,
    },
    GetLayout {
        id: String,
        parent: i32,
    },
    /// A menu row picked; `token` goes to the item through
    /// `ProvideXdgActivationToken` first, as for `Click`.
    MenuEvent {
        id: String,
        item: i32,
        token: String,
    },
    /// Tell the bus a balloon closed, so `NotificationClosed` fires.
    /// `reason` is the freedesktop code (1 expired, 2 dismissed, 3 by call).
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
    /// The theme the compositor looks names up in now, read once for both.
    IconTheme(std::sync::Arc<crate::icontheme::IconTheme>),
    /// The app index now, where a notification's or item's desktop entry is looked up.
    Apps(std::sync::Arc<[reprisefs::apps::AppEntry]>),
    /// The px item icons are drawn at now ([`icons::icon_sizes`]): every item is read again and its
    /// icon decoded at them.
    IconSizes(Vec<i32>),
    /// The windows not answering pings changed: `NotRespondingChanged` goes out.
    NotResponding(Vec<reprisebus::tray::Hung>),
    /// The desktop locked or unlocked ([`State::desktop_locked`]): `GetActive` answers it and
    /// `ActiveChanged` goes out.
    Locked(bool),
    /// Who sees the desktop or whether that view is locked changed ([`State::view`]):
    /// `reprise.View`'s properties follow it.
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    Vertical,
    Horizontal,
}

impl Orientation {
    pub fn as_str(self) -> &'static str {
        match self {
            Orientation::Vertical => "vertical",
            Orientation::Horizontal => "horizontal",
        }
    }
}

pub struct Tray {
    pub items: Vec<TrayItem>,
    /// The items behind the ^ cell: Passive ones left to their status, and
    /// those set to hide. Empty while overflow is off.
    pub hidden: Vec<TrayItem>,
    /// The items whose system icon is turned off (`[taskbar] icons_off`): listed in
    /// Customize, drawn nowhere.
    pub off: Vec<TrayItem>,
    pub choices: BTreeMap<String, Remembered>,
    /// What `items` and `hidden` are sorted by.
    order: Order,
    pub flyout: Option<crate::trayflyout::FlyoutView>,
    pub events: Receiver<TrayEvent>,
    pub commands: async_channel::Sender<TrayCommand>,
    source: RegistrationToken,
    thread: Option<JoinHandle<()>>,
    /// The click whose root menu was requested, waiting for its layout.
    pub pending_menu: Option<Clicked>,
    /// The last `Activate` sent, as `pending_menu` holds a menu's request: an item without the
    /// method opens its menu there ([`pointer::no_activate`]).
    activated: Option<Clicked>,
    pub submenus: Submenus,
    /// Set once the D-Bus thread is known to be gone, so the warning is
    /// logged once instead of on every command.
    pub gone: bool,
    /// The item a left press holds (`drag`).
    held: Option<drag::Held>,
    /// Wheel motion over a tray icon short of a whole notch: the cell index, whether the axis
    /// was horizontal, and the carry.
    wheel: Option<(usize, bool, reprisekit::pointer::WheelCarry)>,
    /// `item_icon`'s answers by (item id, px, needs attention), dropped when an item's icons
    /// change: a redraw must not rescale every pixmap.
    icon_cache: HashMap<(String, i32, bool), Option<Arc<reprisekit::icon::TrayIcon>>>,
    /// The [`icons::icon_sizes`] the D-Bus thread decodes item icons at.
    icon_sizes: Vec<i32>,
    /// The desktop's lock as last sent, `None` before the first.
    locked: Option<bool>,
    /// The session's view as last sent, `None` before the first.
    view: Option<reprisebus::view::View>,
    /// The last primary click on an icon, waiting to see whether its program shows a window.
    restore: Option<restore::Pending>,
}

impl Tray {
    pub fn shown(&self) -> &[TrayItem] {
        &self.items[..self.items.len().min(MAX_ITEMS)]
    }

    /// Queue a command for the D-Bus thread. Once that thread is gone every
    /// further command is dropped without a word; the first one says so.
    fn send(&mut self, cmd: TrayCommand) {
        if self.gone {
            return;
        }
        if self.commands.try_send(cmd).is_err() {
            log::warn!("tray: D-Bus thread is gone; dropping tray commands");
            self.gone = true;
        }
    }

    /// Every item, those on the bar first.
    fn all(&self) -> impl Iterator<Item = &TrayItem> {
        self.items.iter().chain(&self.hidden).chain(&self.off)
    }

    pub fn item(&self, id: &str) -> Option<&TrayItem> {
        self.all().find(|i| i.id == id)
    }

    pub fn item_at(&self, row: &Row, index: usize) -> Option<&TrayItem> {
        match row.at(index)? {
            Cell::Item(i) => self.items.get(i),
            Cell::Hidden(i) => self
                .hidden
                .get(hidden_index(self.hidden.len(), row.revealed, i)?),
            Cell::Builtin(_) => None,
        }
    }

    /// Which of the shown items call for attention.
    pub(crate) fn calling(&self) -> Vec<bool> {
        (self.shown().iter())
            .map(|i| place::calls(i, behaviour_of(&self.choices, i)))
            .collect()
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

/// How many tray items the taskbar draws. A peer can register any number of
/// items; past this the cells would run into the task buttons.
pub const MAX_ITEMS: usize = 16;

/// How a bar's tray cells run: the open run's hidden items, the leading built-in cells, the items
/// and the other built-in cells, without those the bar has no room for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    revealed: usize,
    leading: usize,
    /// Indices into the shown items.
    items: Vec<usize>,
    /// Indices into [`builtin::shown`], the `leading` ones first.
    own: Vec<usize>,
}

/// `Item` counts the shown items, folded ones too; `Builtin` counts [`builtin::shown`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    Hidden(usize),
    Item(usize),
    Builtin(usize),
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
        let ordinary = (0..own.len()).filter(|&k| !own[k].live());
        let gone: Vec<usize> = ordinary.rev().take(dropped).collect();
        let kept: Vec<usize> = (0..own.len()).filter(|k| !gone.contains(k)).collect();
        Row {
            revealed,
            leading: kept.iter().filter(|&&k| own[k].leads()).count(),
            items: kept_items(calling, folded),
            own: kept,
        }
    }

    pub fn at(&self, index: usize) -> Option<Cell> {
        let Some(i) = index.checked_sub(self.revealed) else {
            return Some(Cell::Hidden(index));
        };
        if i < self.leading {
            return self.own.get(i).map(|&k| Cell::Builtin(k));
        }
        match self.items.get(i - self.leading) {
            Some(&k) => Some(Cell::Item(k)),
            None => (self.own.get(i - self.items.len())).map(|&k| Cell::Builtin(k)),
        }
    }

    /// The cells that show items.
    fn item_cells(&self) -> std::ops::Range<usize> {
        let start = self.revealed + self.leading;
        start..start + self.items.len()
    }
}

/// Position in `Tray::hidden` (of `len` items) of revealed cell `i` when
/// `revealed` are open: the run's last items, nearest the shown icons.
/// `None` when the run shrank under the draw.
fn hidden_index(len: usize, revealed: usize, i: usize) -> Option<usize> {
    (len + i)
        .checked_sub(revealed)
        .filter(|&k| k < len && i < revealed)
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

/// The process owning the StatusNotifier item in bar `bar`'s tray cell `index`.
pub fn item_pid(state: &State, bar: TreeId, index: usize) -> Option<i32> {
    let tray = state.tray.as_ref()?;
    tray.item_at(&row(state, bar), index)?.pid
}

pub(crate) fn row(state: &State, bar: TreeId) -> Row {
    state
        .bar(bar)
        .map_or_else(Row::default, |b| row_of(state, &b.layout))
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

/// The items behind the ^ cell or arrow of the bar on `output`, as its flyout lists them.
pub(crate) fn behind(state: &State, output: &Output) -> Vec<TrayItem> {
    let bar = state.bars.iter().find(|b| b.output == *output);
    let folded = bar.map_or(0, |b| b.layout.tray_folded);
    (state.tray.iter())
        .flat_map(|t| t.behind(folded).cloned())
        .collect()
}

pub fn cell_at(state: &State, bar: TreeId, index: usize) -> Option<Cell> {
    row(state, bar).at(index)
}

fn tray_readable(state: &mut State, fd: BorrowedFd) {
    let mut counter = 0u64;
    // SAFETY: `fd` is the open eventfd and `counter` a live 8-byte local.
    // The result is ignored: EAGAIN only means another wake drained it.
    unsafe {
        libc::read(
            fd.as_raw_fd(),
            &mut counter as *mut u64 as *mut libc::c_void,
            8,
        );
    }
    // Take the events out first: handling one may reach the tray again.
    let mut pending = Vec::new();
    if let Some(tray) = state.tray.as_ref() {
        while pending.len() < EVENTS_PER_WAKE
            && let Ok(ev) = tray.events.try_recv()
        {
            pending.push(ev);
        }
    }
    if pending.len() == EVENTS_PER_WAKE {
        // SAFETY: `fd` is the open eventfd and the buffer a live 8-byte local. A full counter
        // (EAGAIN) is readable already.
        unsafe {
            libc::write(fd.as_raw_fd(), (&1u64 as *const u64).cast(), 8);
        }
    }
    crate::notifyview::hold(state, |state| {
        let mut redraw = false;
        for ev in pending {
            redraw |= handle_event(state, ev);
        }
        if redraw {
            state.redraw_taskbars();
        }
    });
}

/// Events one wake handles; the rest wait for the next pass of the loop, so a flood from the bus
/// shares the loop with input and frames.
const EVENTS_PER_WAKE: usize = 64;

fn new_eventfd() -> Option<OwnedFd> {
    // SAFETY: plain syscall, no pointers.
    let raw = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    // SAFETY: `raw` is a fresh fd nothing else owns.
    (raw >= 0).then(|| unsafe { OwnedFd::from_raw_fd(raw) })
}

pub fn setup(state: &mut State) {
    let Some(eventfd) = new_eventfd() else {
        log::warn!("tray: eventfd failed; tray disabled");
        return;
    };
    // The thread gets a dup of its own: each side closes its own number.
    let Ok(thread_fd) = eventfd.try_clone() else {
        log::warn!("tray: dup failed; tray disabled");
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel::<TrayEvent>();
    let appearance = settings::Appearance::live(state);
    let icon_theme = state.icons.theme();
    let pads = state.devices.pads.shared();
    let sizes = drawn_sizes(state);
    let names = dbus::Names {
        defers: state.env.defers_user_units,
        keeps_tray: state.env.is_text_login(),
        view: (state.env.logind_session.as_deref()).and_then(reprisebus::view::name),
    };
    let started = dbus::start(tx, thread_fd, appearance, icon_theme, pads, sizes, names);
    let Some((commands, thread)) = started else {
        log::warn!("tray: could not start the D-Bus thread; tray disabled");
        return;
    };
    install(state, eventfd, rx, commands, Some(thread));
    send_apps(state);
}

/// Hands the tray thread the app index, after each scan lands.
pub(crate) fn send_apps(state: &mut State) {
    let apps = state.app_index.as_slice().into();
    send(state, TrayCommand::Apps(apps));
}

/// The tray of a test, with no D-Bus thread: what is sent on the returned channel arrives
/// once the returned eventfd is written, as the thread's events do. The receiver hears the
/// commands the thread would.
#[cfg(test)]
pub fn headless(
    state: &mut State,
) -> (
    std::sync::mpsc::Sender<TrayEvent>,
    OwnedFd,
    async_channel::Receiver<TrayCommand>,
) {
    let eventfd = new_eventfd().expect("eventfd");
    let wake = eventfd.try_clone().expect("dup");
    let (tx, rx) = std::sync::mpsc::channel::<TrayEvent>();
    let (commands, heard) = async_channel::unbounded();
    install(state, eventfd, rx, commands, None);
    (tx, wake, heard)
}

/// The tray reading `events` whenever `eventfd` is written.
fn install(
    state: &mut State,
    eventfd: OwnedFd,
    events: std::sync::mpsc::Receiver<TrayEvent>,
    commands: async_channel::Sender<TrayCommand>,
    thread: Option<JoinHandle<()>>,
) {
    restore::cancel(state);
    let source = Generic::new(eventfd, Interest::READ, Mode::Level);
    let token = state.handle.insert_source(source, |_, fd, state| {
        tray_readable(state, fd.as_fd());
        Ok(PostAction::Continue)
    });
    let source = match token {
        Ok(t) => t,
        Err(e) => {
            // Nothing would drain the event queue, so the thread must not
            // fill it.
            log::warn!(
                "tray: could not watch the eventfd ({}); tray disabled",
                e.error
            );
            let _ = commands.try_send(TrayCommand::Shutdown);
            return;
        }
    };
    let saved = state.persisted.clone().unwrap_or_default();
    let (order, normalised) = Order::saved(&saved);
    if let Some(read) = crate::state::Read::of(state.persisted.as_ref()).filter(|_| normalised) {
        crate::state::save_tray_order(read, &order);
    }
    state.tray = Some(Tray {
        items: Vec::new(),
        hidden: Vec::new(),
        off: Vec::new(),
        choices: customize::trusted_icons(saved.tray_icons),
        order,
        flyout: None,
        events,
        commands,
        source,
        thread,
        pending_menu: None,
        activated: None,
        submenus: Submenus::default(),
        gone: false,
        held: None,
        wheel: None,
        icon_cache: HashMap::new(),
        icon_sizes: drawn_sizes(state),
        locked: None,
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
    let (mut order, mut noted) = Order::saved(p);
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
    // No join: the thread has its own eventfd dup and ends after Shutdown
    // or with the process.
    drop(tray.thread.take());
}

pub fn notification_closed(state: &mut State, id: u32, reason: u32) {
    send(state, TrayCommand::NotificationClosed { id, reason });
}

/// Sends [`TrayCommand::Locked`] when the desktop's lock changed, and [`TrayCommand::View`] when
/// the session's view did.
pub(crate) fn publish_lock(state: &mut State) {
    let (locked, view) = (state.desktop_locked(), state.view());
    let Some(tray) = state.tray.as_mut() else {
        return;
    };
    if tray.locked.replace(locked) != Some(locked) {
        tray.send(TrayCommand::Locked(locked));
    }
    if tray.view.replace(view) != Some(view) {
        tray.send(TrayCommand::View(view));
    }
}

/// Queue a command for the D-Bus thread, if the tray is up. A click or a
/// menu row is the user acting on the item, so the window it opens takes
/// focus until the user turns (`mapfocus::grant`), and its process may raise a window it has
/// though it answers with a token of its own ([`crate::activation::Raises`]); for a sandboxed
/// item its app may, since a sandboxed window takes no raise by process. A primary click also
/// starts [`restore`]'s grace.
pub(crate) fn send(state: &mut State, cmd: TrayCommand) {
    let Some(tray) = state.tray.as_ref() else {
        return;
    };
    if let TrayCommand::Click { id, .. } | TrayCommand::MenuEvent { id, .. } = &cmd
        && let Some(item) = tray.item(id)
    {
        let (pid, app) = (item.pid, item.app_id.clone().filter(|_| item.sandboxed));
        let primary = matches!(
            &cmd,
            TrayCommand::Click {
                kind: ClickKind::Activate,
                ..
            }
        );
        let owner = primary.then(|| restore::owner(state, item)).flatten();
        if let Some(pid) = pid {
            crate::mapfocus::grant(pid, state.turns.at_act());
        }
        let app = app.and_then(|a| state.desktop_id_of(&a));
        state.grant_raise(app, pid);
        if let Some(owner) = owner {
            restore::clicked(state, owner);
        }
    }
    if let Some(tray) = state.tray.as_mut() {
        tray.send(cmd);
    }
}

/// Whether logind session `asked` is the one this compositor runs in: its cgroup's, else the
/// `XDG_SESSION_ID` it started with. Another Reprise desktop of the user may own the Tray name.
/// A refusal is logged with `what` was asked for.
fn ours(state: &State, asked: &str, what: &str) -> bool {
    let xdg = state.env.session_id.as_deref().unwrap_or_default();
    let own = reprisebus::netagent::served_session(&reprisebus::logind::own_cgroup(), xdg);
    let ours = !own.is_empty() && own == asked;
    if !ours {
        log::info!("{what} asked for in session {asked:?}, not this one ({own:?}); refused");
    }
    ours
}

/// What a Start entry asks of the screen through `org.reprise.Tray`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenAct {
    /// The Screen Recorder: a recording starts or stops.
    Record,
    /// The Magnifier entry: 2x zoom around the pointer, or off.
    Magnify,
    /// The Screenshot entry: the screenshot picker.
    Screenshot,
}

impl ScreenAct {
    /// What was asked for, for the log.
    fn asked(self) -> &'static str {
        match self {
            ScreenAct::Record => "screen recording toggle",
            ScreenAct::Magnify => "magnifier toggle",
            ScreenAct::Screenshot => "screenshot picker",
        }
    }
}

fn handle_event(state: &mut State, ev: TrayEvent) -> bool {
    match ev {
        TrayEvent::Added(item) | TrayEvent::Updated(item) => {
            let overflow = overflow_enabled(&state.config);
            let off = &state.config.taskbar.icons_off;
            let Some(tray) = state.tray.as_mut() else {
                return false;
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
            change != Change::None
        }
        TrayEvent::Removed(id) => {
            let Some(tray) = state.tray.as_mut() else {
                return false;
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
            true
        }
        TrayEvent::MenuLayout { id, parent, items } => {
            open_layout(state, id, parent, items);
            false
        }
        TrayEvent::NoActivate(id) => {
            pointer::no_activate(state, &id);
            false
        }
        TrayEvent::Unavailable(reason) => {
            if let Some(tray) = state.tray.as_mut()
                && !tray.gone
            {
                log::warn!("tray unavailable: {reason}");
                // The thread stops after this, so commands go nowhere.
                tray.gone = true;
            }
            false
        }
        TrayEvent::Notify(n) => {
            if mutes(state, &n) {
                notification_closed(state, n.id, crate::notifyview::REASON_DISMISSED);
            } else {
                crate::notifyview::show(state, n);
            }
            false
        }
        TrayEvent::NotifyNames(names) => {
            crate::notifyview::rename(state, &names);
            false
        }
        TrayEvent::Customize => {
            customize(state);
            false
        }
        TrayEvent::CriticalTurnOff => {
            let cmd = state.config.power.poweroff.clone();
            crate::sessionend::begin_critical(state, cmd);
            false
        }
        TrayEvent::Restart => {
            if state.desktop_locked() {
                log::info!("restart asked for while locked; ignored");
            } else {
                let cmd = state.config.power.reboot.clone();
                crate::sessionend::begin(
                    state,
                    reprisekit::controls::endsession::Goal::Restart,
                    Some(cmd),
                    crate::lockview::Origin::Desktop,
                );
            }
            false
        }
        TrayEvent::LogOff { session, reply } => {
            let began = if !ours(state, &session, "log off") {
                false
            } else if state.desktop_locked() {
                log::info!("log off asked for while locked; ignored");
                false
            } else {
                true
            };
            if began {
                crate::sessionend::begin(
                    state,
                    reprisekit::controls::endsession::Goal::LogOff,
                    None,
                    crate::lockview::Origin::Desktop,
                );
            }
            let _ = reply.try_send(began);
            false
        }
        TrayEvent::Disconnect { session, reply } => {
            let began = if !ours(state, &session, "disconnect") {
                false
            } else if state.desktop_locked() {
                log::info!("disconnect asked for while locked; ignored");
                false
            } else if crate::console::disconnect_offered(state) {
                crate::console::disconnect(state);
                true
            } else if crate::loginlink::desk_offers(state) {
                crate::loginlink::switch_user(state, crate::lockview::Origin::Desktop);
                true
            } else {
                log::info!("disconnect asked for with no login screen to show; ignored");
                false
            };
            let _ = reply.try_send(began);
            false
        }
        TrayEvent::EmptyRecycleBin => {
            state.empty_bin();
            false
        }
        TrayEvent::DumpInput(reply) => {
            let _ = reply.try_send(crate::inputdump::log(state));
            false
        }
        TrayEvent::OnScreen {
            act,
            session,
            reply,
        } => {
            let done = if !ours(state, &session, act.asked()) {
                false
            } else if act != ScreenAct::Record && state.desktop_locked() {
                log::info!("{} asked for while locked; ignored", act.asked());
                false
            } else {
                match act {
                    ScreenAct::Record => {
                        let was = state.recording.is_some();
                        state.toggle_screen_recording();
                        was || state.recording.is_some()
                    }
                    ScreenAct::Magnify => {
                        state.toggle_magnifier();
                        true
                    }
                    ScreenAct::Screenshot => {
                        state.open_region_for_program();
                        true
                    }
                }
            };
            let _ = reply.try_send(done);
            false
        }
        TrayEvent::ShowRun(caller) => {
            if state.desktop_locked() {
                log::info!("Run asked for while locked; ignored");
            } else {
                match caller.and_then(|pid| state.task_manager_frame_of(pid)) {
                    Some(frame) => {
                        let d = crate::dialog::Dialog::new_task(&state.dialogs.run_history, frame);
                        state.open_run_box(d);
                    }
                    None => state.run_action(&crate::config::Action::Run, 0),
                }
            }
            false
        }
        TrayEvent::Identify(names) => {
            crate::identifyview::show(state, &names);
            false
        }
        TrayEvent::SetPrimary { output, reply } => {
            let ok = state.set_primary(&output);
            crate::state::run_in_order(move || {
                let _ = reply.try_send(ok);
            });
            false
        }
        TrayEvent::PreviewScreenSaver(saver) => {
            crate::saverview::preview(state, saver);
            false
        }
        TrayEvent::ForgetWindowFrames => {
            state.forget_window_frames();
            false
        }
        TrayEvent::ReloadRemembered => {
            state.reload_remembered();
            false
        }
        TrayEvent::WatchResponding(on) => {
            state.watch_responding(on);
            false
        }
        TrayEvent::CloseRequest(id) => {
            crate::notifyview::close(state, id, crate::notifyview::REASON_CLOSED);
            false
        }
        TrayEvent::TakeBack { id, sender } => {
            crate::notifyview::take_back(state, id, &sender);
            false
        }
        TrayEvent::NotifySenderGone(name) => {
            crate::notifyview::sender_gone(state, &name);
            false
        }
        TrayEvent::ScreenSaverInhibited(on) => {
            log::debug!("tray: screensaver inhibited: {on}");
            state.idle.bus_inhibited = on;
            crate::idle::inhibition_changed(state);
            false
        }
        TrayEvent::WindowsOf {
            pids,
            caller,
            reply,
        } => {
            let n = state.end_task_windows(&pids, caller.as_deref());
            let _ = reply.try_send(u32::try_from(n).unwrap_or(u32::MAX));
            false
        }
        TrayEvent::OnWindow {
            id,
            act,
            caller,
            reply,
        } => {
            let _ = reply.try_send(state.task_window(id, act, caller.as_deref()));
            false
        }
        TrayEvent::EndTaskCallerLeft(name) => {
            state.end_task_caller_left(&name);
            false
        }
        TrayEvent::WindowsByApp(reply) => {
            let _ = reply.try_send(state.windows_by_app());
            false
        }
        TrayEvent::ActivationFor {
            lineage,
            session,
            reply,
        } => {
            let token = state.token_for_focus_holder(&lineage, session);
            log::info!(
                "activation for pid {:?}: {}",
                lineage.first(),
                if token.is_some() {
                    "minted"
                } else {
                    "not the focus holder"
                }
            );
            let _ = reply.try_send(token.unwrap_or_default());
            false
        }
        TrayEvent::Launch {
            start,
            lineage,
            session,
            reply,
        } => {
            state.start_asked(start, &lineage, session, move |started| {
                let _ = reply.try_send(reprisebus::tray::started_wire(&started));
            });
            false
        }
        TrayEvent::KeyringGrant { call, reply } => {
            state.keyring_call(call, reply);
            false
        }
        TrayEvent::WindowIcon {
            lineages,
            title,
            reply,
        } => {
            let found = crate::streamwindow::window_icon(state, &lineages, &title);
            let _ = reply.try_send(reprisebus::tray::WindowIcon::wire(found));
            false
        }
    }
}
