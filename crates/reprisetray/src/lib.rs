//! A notification-area item for an applet: a StatusNotifierItem with a dbusmenu, served on its own
//! D-Bus thread, plus balloons through `org.freedesktop.Notifications` and the single-instance bus name.
//!
//! The applet hands over a [`Config`] and a [`Shown`], talks to the thread through [`TrayHandle`] and
//! drains [`Msg`]s on every wake. Row meaning, icon art and click handling stay with the applet.

#[cfg(test)]
reprisebus::test_session!();

// Marks the pin crate used for cargo's unused_dependencies lint (see Cargo.toml).
use repriseapp_pins as _;

use futures_util::stream::StreamExt;
use reprisebus::mutex::lock;
use reprisebus::notify::tray_hints;
use reprisebus::tray::ITEM_INTERFACE;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::object_server::SignalEmitter;
use zbus::{Connection, Proxy};
use zbus::{ObjectPath, OwnedVariant, Variant};

use reprisebus::airplane::Mode;
use reprisebus::instance::Handoff;

pub const ITEM_PATH: &str = "/StatusNotifierItem";
pub const MENU_PATH: &str = "/MenuBar";

const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const MENU_IFACE: &str = "com.canonical.dbusmenu";
const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const NOTIFY_NAME: &str = "org.freedesktop.Notifications";
const NOTIFY_PATH: &str = "/org/freedesktop/Notifications";

#[derive(Clone, Debug)]
pub struct Config {
    pub bus_name: &'static str,
    /// The program's desktop entry id, so balloons carry its Name and icon.
    pub id: &'static str,
    pub title: String,
    pub notify_icon: &'static str,
    pub raise: Raise,
}

/// How a second instance raises the first: SNI `Activate`, or a click on one dbusmenu row when `Activate` opens something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Raise {
    Activate,
    MenuRow(i32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Icon {
    Name(String),
    /// One picture drawn at several square sizes: the host takes the one that fits its icon at
    /// the output's scale.
    Pixmaps(Pixmaps),
    /// An icon and its badge, served as the overlay so the host draws it on after inking a
    /// glyph icon.
    Badged(Box<Icon>, Pixmaps),
    /// A `reprisekit::trayart::TrayArt` id, served as `org.reprise.TrayItem.Art`, which the
    /// Reprise compositor draws in the interface's own style; the icon is what other hosts show.
    Art(String, Box<Icon>),
}

impl Icon {
    /// `IconName`, empty for a picture.
    fn name(&self) -> String {
        match self {
            Icon::Name(n) => n.clone(),
            Icon::Pixmaps(_) => String::new(),
            Icon::Badged(icon, _) | Icon::Art(_, icon) => icon.name(),
        }
    }

    /// `IconPixmap`, empty for a name.
    fn pixmaps(&self) -> Vec<(i32, i32, Vec<u8>)> {
        match self {
            Icon::Name(_) => Vec::new(),
            Icon::Pixmaps(all) => square(all),
            Icon::Badged(icon, _) | Icon::Art(_, icon) => icon.pixmaps(),
        }
    }

    /// The [`Icon::Art`] id, empty without one.
    fn art(&self) -> &str {
        match self {
            Icon::Art(id, _) => id,
            _ => "",
        }
    }

    /// `OverlayIconPixmap`.
    fn badge(&self) -> Vec<(i32, i32, Vec<u8>)> {
        match self {
            Icon::Badged(_, badge) => square(badge),
            Icon::Art(_, icon) => icon.badge(),
            _ => Vec::new(),
        }
    }
}

fn square(all: &Pixmaps) -> Vec<(i32, i32, Vec<u8>)> {
    all.iter()
        .map(|(size, argb)| (*size, *size, argb.clone()))
        .collect()
}

/// Square ARGB32 pixmaps (big-endian per pixel), each with its side.
pub type Pixmaps = Vec<(i32, Vec<u8>)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub id: i32,
    pub label: String,
    /// The row's access key, a char index into `label`, set by [`Node::marked`].
    pub mnemonic: Option<usize>,
    pub separator: bool,
    pub toggle: Option<bool>,
    /// The toggle is one of a set of radio rows (a bullet) rather than a checkmark.
    pub radio: bool,
    /// The menu's default row, drawn bold by the host: what a double click on the icon does. Sent as [`DEFAULT_PROP`].
    pub default: bool,
    /// False for a greyed row that only tells something.
    pub enabled: bool,
}

/// The dbusmenu property marking a menu's default row, a vendor property under the spec's `x-<vendor>-` prefix.
pub const DEFAULT_PROP: &str = "x-reprise-default";

impl Node {
    pub fn row(id: i32, label: impl Into<String>) -> Node {
        Node {
            id,
            label: label.into(),
            mnemonic: None,
            separator: false,
            toggle: None,
            radio: false,
            default: false,
            enabled: true,
        }
    }

    pub fn separator(id: i32) -> Node {
        Node {
            id,
            label: String::new(),
            mnemonic: None,
            separator: true,
            toggle: None,
            radio: false,
            default: false,
            enabled: true,
        }
    }

    /// A greyed row: a line of status in the menu, no click.
    pub fn inert(id: i32, label: impl Into<String>) -> Node {
        Node {
            enabled: false,
            ..Node::row(id, label)
        }
    }

    /// Reads the label's access key as the kit's menus do (`split_mnemonic`). For translated rows,
    /// never for names a row shows.
    pub fn marked(self) -> Node {
        let (label, mnemonic) = reprisekit::text::split_mnemonic(&self.label);
        Node {
            label,
            mnemonic,
            ..self
        }
    }

    /// The label as dbusmenu sends it: `_` before the access key, every literal `_` doubled.
    pub fn dbus_label(&self) -> String {
        let mut out = String::with_capacity(self.label.len() + 1);
        for (i, c) in self.label.chars().enumerate() {
            if Some(i) == self.mnemonic {
                out.push('_');
            }
            if c == '_' {
                out.push('_');
            }
            out.push(c);
        }
        out
    }

    pub fn as_default(self) -> Node {
        Node {
            default: true,
            ..self
        }
    }

    pub fn toggle(id: i32, label: impl Into<String>, on: bool) -> Node {
        Node {
            toggle: Some(on),
            ..Node::row(id, label)
        }
    }

    pub fn radio(id: i32, label: impl Into<String>, on: bool) -> Node {
        Node {
            radio: true,
            ..Node::toggle(id, label, on)
        }
    }
}

/// A dbusmenu's rows, each standing for a value of the applet's `T`. A row's id comes from its
/// value, so it stays the same across rebuilds and a click on a menu the host still shows from an
/// earlier layout means the same row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rows<T> {
    nodes: Vec<Node>,
    rows: Vec<(i32, T)>,
}

#[derive(Hash)]
enum RowKey<'a, T> {
    Row(&'a T),
    Separator(usize),
}

impl<T> Default for Rows<T> {
    fn default() -> Self {
        Rows {
            nodes: Vec::new(),
            rows: Vec::new(),
        }
    }
}

impl<T: Hash + PartialEq + Clone> Rows<T> {
    /// The id `row` gets: positive, since 0 is the dbusmenu's root.
    pub fn id(row: &T) -> i32 {
        key_id(&RowKey::Row(row))
    }

    /// The message a click on `row`'s row sends.
    pub fn clicked(row: &T) -> Msg {
        Msg::Clicked(Self::id(row))
    }

    /// Appends the row for `row`, which `node` makes from its id.
    pub fn add(&mut self, row: T, node: impl FnOnce(i32) -> Node) -> &mut Self {
        let id = self.free(Self::id(&row));
        self.rows.push((id, row));
        self.nodes.push(node(id));
        self
    }

    /// The Airplane Mode check row for `mode` as `row`. Under a hardware kill it greys, with
    /// `note`'s greyed row under it saying
    /// `killed`. `label` is the check row's text, its `&` marking the access key.
    pub fn airplane(
        &mut self,
        row: T,
        note: T,
        mode: Mode,
        label: &str,
        killed: &str,
    ) -> &mut Self {
        let held = mode == Mode::Killed;
        self.add(row, |id| Node {
            enabled: !held,
            ..Node::toggle(id, label, mode.on()).marked()
        });
        if held {
            self.add(note, |id| Node::inert(id, killed));
        }
        self
    }

    pub fn separator(&mut self) -> &mut Self {
        let n = self.nodes.iter().filter(|n| n.separator).count();
        let id = self.free(key_id(&RowKey::<T>::Separator(n)));
        self.nodes.push(Node::separator(id));
        self
    }

    /// The value of the row a [`Msg::Clicked`] names, if it is one of these.
    pub fn translate(&self, msg: Msg) -> Option<T> {
        let Msg::Clicked(id) = msg else {
            return None;
        };
        self.rows
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, row)| row.clone())
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn into_nodes(self) -> Vec<Node> {
        self.nodes
    }

    /// `id`, or the next one up no node has yet: two values whose hashes meet still get a row each.
    fn free(&self, mut id: i32) -> i32 {
        while self.nodes.iter().any(|n| n.id == id) {
            id = id.checked_add(1).unwrap_or(1);
        }
        id
    }
}

fn key_id<T: Hash>(key: &RowKey<'_, T>) -> i32 {
    let mut h = std::hash::DefaultHasher::new();
    key.hash(&mut h);
    ((h.finish() >> 33) as i32).max(1)
}

/// What the item shows: written by the applet through `set_state`, read by both served interfaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub icon: Icon,
    pub tip: String,
    pub active: bool,
    pub nodes: Vec<Node>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Left click, in global layout coordinates: reported over the icon's centre on the taskbar's edge
    /// facing the screen, so a popup opened there meets the bar.
    Activate(i32, i32),
    SecondaryActivate,
    Scroll(i32),
    Clicked(i32),
    /// A balloon sent with `notify_clickable` was clicked, by its tag; the window's token waits in `take_activation_token`.
    BalloonClicked(u32),
    /// Button `i` (in the order given) of a balloon sent with `notify_buttons` was pressed, by its tag; the token waits as for a click.
    BalloonButton(u32, usize),
}

pub type Wake = Arc<dyn Fn() + Send + Sync>;

fn owned(v: Variant<'_>) -> OwnedVariant {
    v.try_to_owned().expect("menu property is ownable")
}

fn props(node: &Node) -> Vec<(&'static str, Variant<'static>)> {
    if node.separator {
        return vec![("type", Variant::from("separator"))];
    }
    let mut out = vec![
        ("label", Variant::from(node.dbus_label())),
        ("enabled", Variant::from(node.enabled)),
        ("visible", Variant::from(true)),
    ];
    if let Some(on) = node.toggle {
        let kind = if node.radio { "radio" } else { "checkmark" };
        out.push(("toggle-type", Variant::from(kind)));
        out.push(("toggle-state", Variant::from(if on { 1i32 } else { 0i32 })));
    }
    if node.default {
        out.push((DEFAULT_PROP, Variant::from(true)));
    }
    out
}

pub fn node_value(node: &Node) -> OwnedVariant {
    let props: HashMap<&str, Variant<'static>> = props(node).into_iter().collect();
    owned(Variant::from((node.id, props, Vec::<Variant>::new())))
}

fn node_props(node: &Node) -> HashMap<String, OwnedVariant> {
    props(node)
        .into_iter()
        .map(|(k, v)| (k.to_string(), owned(v)))
        .collect()
}

type LayoutItem = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

#[derive(Debug)]
struct State {
    shown: Shown,
    revision: u32,
}

enum Cmd {
    Set(Shown),
    Notify {
        summary: String,
        body: String,
        tag: Option<u32>,
        buttons: Vec<String>,
        /// An icon name in place of [`Config::notify_icon`].
        icon: Option<String>,
        /// A `TrayArt` id in place of the one the item shows.
        art: Option<String>,
        /// How long the server keeps it up; `None` leaves it to the server.
        expire: Option<Duration>,
        /// The `resident` hint: a click leaves it open in the server's list.
        resident: bool,
        /// The critical `urgency` hint.
        urgent: bool,
    },
    /// Close every balloon sent with this tag that is still open.
    Withdraw(u32),
}

/// What a second instance or a balloon click handed over, until the applet takes it.
type Token = Arc<Mutex<Option<Handoff>>>;

pub struct TrayHandle {
    commands: async_channel::Sender<Cmd>,
    token: Token,
}

impl TrayHandle {
    pub fn set_state(&self, shown: Shown) {
        let _ = self.commands.send_blocking(Cmd::Set(shown));
    }

    /// A balloon over the tray, through `org.freedesktop.Notifications`. `body` is plain text: the spec
    /// lets a daemon read a markup subset, so what came off the air (an SSID) is escaped here.
    pub fn notify(&self, summary: &str, body: &str) {
        let _ = self.commands.send_blocking(Cmd::Notify {
            summary: summary.into(),
            body: escape_markup(body),
            tag: None,
            buttons: Vec::new(),
            icon: None,
            art: None,
            expire: None,
            resident: false,
            urgent: false,
        });
    }

    /// [`TrayHandle::notify`] with icon name `icon` in place of [`Config::notify_icon`].
    pub fn notify_with_icon(&self, summary: &str, body: &str, icon: &str) {
        let _ = self.commands.send_blocking(Cmd::Notify {
            summary: summary.into(),
            body: escape_markup(body),
            tag: None,
            buttons: Vec::new(),
            icon: Some(icon.into()),
            art: None,
            expire: None,
            resident: false,
            urgent: false,
        });
    }

    /// A balloon about the tray picture `art` names (a `TrayArt` id): an interface with its own
    /// picture for it shows that in place of [`Config::notify_icon`]. With `tag`, as
    /// [`TrayHandle::notify_clickable`].
    pub fn notify_art(&self, summary: &str, body: &str, tag: Option<u32>, art: String) {
        let _ = self.commands.send_blocking(Cmd::Notify {
            summary: summary.into(),
            body: escape_markup(body),
            tag,
            buttons: Vec::new(),
            icon: None,
            art: Some(art),
            expire: None,
            resident: false,
            urgent: false,
        });
    }

    /// [`TrayHandle::notify_resident`] about the tray picture `art` names, for news that cannot
    /// wait: critical, so it shows over a full-screen window and under Do Not Disturb, and stays
    /// until closed or withdrawn.
    pub fn notify_urgent(&self, summary: &str, body: &str, tag: u32, art: String) {
        let _ = self.commands.send_blocking(Cmd::Notify {
            summary: summary.into(),
            body: escape_markup(body),
            tag: Some(tag),
            buttons: Vec::new(),
            icon: None,
            art: Some(art),
            expire: None,
            resident: true,
            urgent: true,
        });
    }

    pub fn notify_clickable(&self, summary: &str, body: &str, tag: u32) {
        let _ = self.commands.send_blocking(Cmd::Notify {
            summary: summary.into(),
            body: escape_markup(body),
            tag: Some(tag),
            buttons: Vec::new(),
            icon: None,
            art: None,
            expire: None,
            resident: false,
            urgent: false,
        });
    }

    /// [`TrayHandle::notify_clickable`], or [`TrayHandle::notify_buttons`] with `buttons`, for
    /// news [`TrayHandle::withdraw`] takes back: a click leaves it open in the server's list, so
    /// the withdraw still finds it.
    pub fn notify_resident(&self, summary: &str, body: &str, tag: u32, buttons: &[&str]) {
        let _ = self.commands.send_blocking(Cmd::Notify {
            summary: summary.into(),
            body: escape_markup(body),
            tag: Some(tag),
            buttons: buttons.iter().map(|b| b.to_string()).collect(),
            icon: None,
            art: None,
            expire: None,
            resident: true,
            urgent: false,
        });
    }

    /// A balloon with a button per label and no click on its body; a press comes back as [`Msg::BalloonButton`].
    pub fn notify_buttons(&self, summary: &str, body: &str, tag: u32, buttons: &[&str]) {
        let _ = self.commands.send_blocking(Cmd::Notify {
            summary: summary.into(),
            body: escape_markup(body),
            tag: Some(tag),
            buttons: buttons.iter().map(|b| b.to_string()).collect(),
            icon: None,
            art: None,
            expire: None,
            resident: false,
            urgent: false,
        });
    }

    /// [`TrayHandle::notify_buttons`] for a balloon asking a decision, kept up for `expire`
    /// in place of the server's default.
    pub fn notify_ask(
        &self,
        summary: &str,
        body: &str,
        tag: u32,
        buttons: &[&str],
        expire: Duration,
    ) {
        let _ = self.commands.send_blocking(Cmd::Notify {
            summary: summary.into(),
            body: escape_markup(body),
            tag: Some(tag),
            buttons: buttons.iter().map(|b| b.to_string()).collect(),
            icon: None,
            art: None,
            expire: Some(expire),
            resident: false,
            urgent: false,
        });
    }

    /// Takes down the balloons sent with `tag` that are still open, and out of the server's list,
    /// a resident one also after the user closed it: for news that no longer holds.
    pub fn withdraw(&self, tag: u32) {
        let _ = self.commands.send_blocking(Cmd::Withdraw(tag));
    }

    /// What a second instance handed over before its raise, or a balloon click left, once; for the
    /// `Reply::activate` of the window the raise shows.
    pub fn take_handoff(&self) -> Option<Handoff> {
        lock(&self.token).take()
    }

    /// The token [`TrayHandle::take_handoff`] would give, for a window another process opens.
    pub fn take_activation_token(&self) -> Option<String> {
        self.take_handoff().and_then(|h| h.token)
    }

    /// A handle with no tray behind it, holding `handoff` as if a second instance had sent it: for
    /// the applets' tests.
    #[doc(hidden)]
    pub fn holding(handoff: Handoff) -> TrayHandle {
        TrayHandle {
            commands: async_channel::unbounded().0,
            token: Arc::new(Mutex::new(Some(handoff))),
        }
    }

    /// A handle with no tray behind it whose balloons land in the returned [`Sent`]: for the
    /// applets' tests.
    #[doc(hidden)]
    pub fn recording() -> (TrayHandle, Sent) {
        let (commands, rx) = async_channel::unbounded();
        let handle = TrayHandle {
            commands,
            token: Token::default(),
        };
        (handle, Sent(rx))
    }
}

/// The balloons a [`TrayHandle::recording`] handle sent.
#[doc(hidden)]
pub struct Sent(async_channel::Receiver<Cmd>);

/// One thing a [`TrayHandle::recording`] handle sent: a new state with the picture name it shows
/// (empty for none), or a balloon's summary.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    State(String),
    Balloon(String),
    /// A balloon sent with [`TrayHandle::notify_resident`] or [`TrayHandle::notify_urgent`].
    Resident(String),
    Withdrawn(u32),
}

impl Sent {
    /// Each state and balloon sent since the last call, in the order sent.
    pub fn stream(&self) -> Vec<Seen> {
        std::iter::from_fn(|| self.0.try_recv().ok())
            .map(|c| match c {
                Cmd::Set(shown) => Seen::State(shown.icon.art().to_string()),
                Cmd::Notify {
                    summary,
                    resident: true,
                    ..
                } => Seen::Resident(summary),
                Cmd::Notify { summary, .. } => Seen::Balloon(summary),
                Cmd::Withdraw(tag) => Seen::Withdrawn(tag),
            })
            .collect()
    }

    /// Each balloon sent since the last call, as its summary and whether it is critical.
    pub fn urgencies(&self) -> Vec<(String, bool)> {
        std::iter::from_fn(|| self.0.try_recv().ok())
            .filter_map(|c| match c {
                Cmd::Notify {
                    summary, urgent, ..
                } => Some((summary, urgent)),
                Cmd::Set(_) | Cmd::Withdraw(_) => None,
            })
            .collect()
    }

    /// Each balloon sent since the last call, as its summary and how long it asked to stay up.
    pub fn balloons(&self) -> Vec<(String, Option<Duration>)> {
        std::iter::from_fn(|| self.0.try_recv().ok())
            .filter_map(|c| match c {
                Cmd::Notify {
                    summary, expire, ..
                } => Some((summary, expire)),
                Cmd::Set(_) | Cmd::Withdraw(_) => None,
            })
            .collect()
    }
}

/// The handoff for the tray messages one wake handled (`raised`), paired with the window they
/// showed. A message that shows none drops it: it came with that message, not a later one. A wake
/// with no message leaves it for the message still on its way.
pub fn handoff_for<W>(
    tray: Option<&TrayHandle>,
    raised: bool,
    shown: Option<W>,
) -> Option<(W, Handoff)> {
    let handoff = tray.filter(|_| raised)?.take_handoff();
    shown.zip(handoff)
}

/// `s` as a notification body reads it literally: the markup subset's three characters escaped.
pub fn escape_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

#[derive(Clone)]
struct Shared {
    state: Arc<Mutex<State>>,
    token: Token,
    msgs: Sender<Msg>,
    wake: Wake,
    config: Config,
}

impl Shared {
    fn send(&self, msg: Msg) {
        if self.msgs.send(msg).is_ok() {
            (self.wake)();
        }
    }

    fn with<R>(&self, f: impl FnOnce(&State) -> R) -> R {
        f(&lock(&self.state))
    }
}

/// A token on its own (the tray host's `ProvideXdgActivationToken`, a balloon click) came from a
/// pointer: it drops an earlier by-key mark.
fn hand_token(handoff: &Token, token: String) {
    *lock(handoff) = Some(Handoff {
        token: Some(token),
        by_key: false,
    });
}

/// What the item tells a Reprise host beside the SNI interface: the [`Handoff`] of a second
/// instance or of the tray host's click by key (the SNI interface carries only a token), and the
/// icon's [`Icon::Art`].
struct Handoffs(Token, Arc<Mutex<State>>);

#[zbus::interface(name = "org.reprise.TrayItem")]
impl Handoffs {
    fn provide_platform_data(&self, platform_data: HashMap<String, OwnedVariant>) {
        *lock(&self.0) = Some(Handoff::from_platform_data(&platform_data));
    }

    /// Empty when the icon carries no art.
    #[zbus(property)]
    fn art(&self) -> String {
        lock(&self.1).shown.icon.art().to_string()
    }
}

struct Item(Shared);

type ToolTip = (String, Vec<(i32, i32, Vec<u8>)>, String, String);

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    fn activate(&self, x: i32, y: i32) {
        self.0.send(Msg::Activate(x, y));
    }

    fn secondary_activate(&self, _x: i32, _y: i32) {
        self.0.send(Msg::SecondaryActivate);
    }

    fn provide_xdg_activation_token(&self, token: String) {
        hand_token(&self.0.token, token);
    }

    fn context_menu(&self, _x: i32, _y: i32) {}

    fn scroll(&self, delta: i32, orientation: &str) {
        if orientation.eq_ignore_ascii_case("vertical") {
            self.0.send(Msg::Scroll(delta));
        }
    }

    #[zbus(property)]
    fn category(&self) -> &str {
        "Hardware"
    }

    #[zbus(property)]
    fn id(&self) -> &str {
        self.0.config.id
    }

    #[zbus(property)]
    fn title(&self) -> &str {
        &self.0.config.title
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        if self.0.with(|s| s.shown.active) {
            "Active"
        } else {
            "Passive"
        }
    }

    #[zbus(property)]
    fn icon_name(&self) -> String {
        self.0.with(|s| s.shown.icon.name())
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        self.0.with(|s| s.shown.icon.pixmaps())
    }

    #[zbus(property)]
    fn overlay_icon_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn overlay_icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        self.0.with(|s| s.shown.icon.badge())
    }

    #[zbus(property)]
    fn tool_tip(&self) -> ToolTip {
        (
            String::new(),
            Vec::new(),
            self.0.with(|s| s.shown.tip.clone()),
            String::new(),
        )
    }

    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'_> {
        ObjectPath::from_static_str_unchecked(MENU_PATH)
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(signal)]
    async fn new_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_overlay_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_title(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_status(emitter: &SignalEmitter<'_>, status: &str) -> zbus::Result<()>;
}

struct Menu(Shared);

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    /// The menu is one flat level under the root (id 0); any other parent has no children.
    fn get_layout(
        &self,
        parent_id: i32,
        _recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> (u32, LayoutItem) {
        self.0.with(|s| {
            if parent_id != 0 {
                return (s.revision, (parent_id, HashMap::new(), Vec::new()));
            }
            let mut root = HashMap::new();
            root.insert(
                "children-display".to_string(),
                owned(Variant::from("submenu")),
            );
            let children = s.shown.nodes.iter().map(node_value).collect();
            (s.revision, (0, root, children))
        })
    }

    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        _property_names: Vec<String>,
    ) -> Vec<(i32, HashMap<String, OwnedVariant>)> {
        self.0.with(|s| {
            s.shown
                .nodes
                .iter()
                .filter(|n| ids.is_empty() || ids.contains(&n.id))
                .map(|n| (n.id, node_props(n)))
                .collect()
        })
    }

    /// The layout never changes behind the host's back: `set_state` bumps the revision and signals `LayoutUpdated`.
    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn event(&self, id: i32, event_id: &str, _data: Variant<'_>, _timestamp: u32) {
        if event_id == "clicked" {
            self.0.send(Msg::Clicked(id));
        }
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }

    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(signal)]
    async fn layout_updated(
        emitter: &SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;
}

/// Tell the watcher about our item. Harmless when no watcher is up: the next `NameOwnerChanged` brings us back.
async fn register(conn: &Connection) {
    let Ok(proxy) = Proxy::new(conn, WATCHER_NAME, WATCHER_PATH, WATCHER_NAME).await else {
        return;
    };
    if let Err(e) = proxy
        .call_method("RegisterStatusNotifierItem", &(ITEM_PATH,))
        .await
    {
        log::debug!("tray: RegisterStatusNotifierItem failed: {e}");
    }
}

/// Whether a start with `args` shows the running copy: one with `--tray` (autostart, window
/// hidden) leaves it as it is.
fn raises_running<S: AsRef<std::ffi::OsStr>>(args: impl IntoIterator<Item = S>) -> bool {
    !args.into_iter().any(|a| a.as_ref() == "--tray")
}

/// Ask the instance that owns the bus name to show itself, handing over our [`Handoff`] first so its
/// window takes focus, with its cues out after a start by key.
async fn activate_existing(conn: &Connection, config: &Config) {
    let handoff = Handoff::from_env();
    if handoff != Handoff::default()
        && let Ok(proxy) = Proxy::new(conn, config.bus_name, ITEM_PATH, ITEM_INTERFACE).await
        && let Err(e) = proxy
            .call_method("ProvidePlatformData", &(handoff.platform_data(),))
            .await
    {
        log::debug!("tray: ProvidePlatformData failed: {e}");
    }
    let result = match config.raise {
        Raise::Activate => match Proxy::new(conn, config.bus_name, ITEM_PATH, ITEM_IFACE).await {
            Ok(proxy) => proxy.call_method("Activate", &(0i32, 0i32)).await,
            Err(e) => Err(e),
        },
        Raise::MenuRow(id) => {
            match Proxy::new(conn, config.bus_name, MENU_PATH, MENU_IFACE).await {
                Ok(proxy) => {
                    let data = Variant::from(0u32);
                    proxy
                        .call_method("Event", &(id, "clicked", data, 0u32))
                        .await
                }
                Err(e) => Err(e),
            }
        }
    };
    if let Err(e) = result {
        log::warn!("could not raise the running {}: {e}", config.id);
    }
}

async fn publish(conn: &Connection, state: &Arc<Mutex<State>>) {
    let (revision, active) = {
        let s = lock(state);
        (s.revision, s.shown.active)
    };
    if let Ok(item) = conn.object_server().interface::<_, Item>(ITEM_PATH).await {
        let e = item.signal_emitter();
        let _ = Item::new_icon(e).await;
        let _ = Item::new_overlay_icon(e).await;
        let _ = Item::new_tool_tip(e).await;
        let _ = Item::new_status(e, if active { "Active" } else { "Passive" }).await;
    }
    if let Ok(menu) = conn.object_server().interface::<_, Menu>(MENU_PATH).await {
        let _ = Menu::layout_updated(menu.signal_emitter(), revision, 0).await;
    }
}

/// The `Notify` actions list: a key and label per button, else a `default` action when `clickable`.
fn actions(clickable: bool, buttons: &[String]) -> Vec<String> {
    if !buttons.is_empty() {
        buttons
            .iter()
            .enumerate()
            .flat_map(|(i, label)| [format!("{BUTTON_KEY}{i}"), label.clone()])
            .collect()
    } else if clickable {
        vec!["default".into(), String::new()]
    } else {
        Vec::new()
    }
}

const BUTTON_KEY: &str = "button";

/// A balloon: `Notify(app_name, replaces_id, icon, summary, body, actions, hints, timeout)`, with
/// [`actions`], [`tray_hints`] and [`expire_ms`]. The server's id for it, None when the call failed.
#[expect(clippy::too_many_arguments)]
async fn notify(
    conn: &Connection,
    config: &Config,
    icon: &str,
    summary: &str,
    body: &str,
    actions: Vec<String>,
    hints: HashMap<&'static str, Variant<'static>>,
    expire: Option<Duration>,
) -> Option<u32> {
    let proxy = Proxy::new(conn, NOTIFY_NAME, NOTIFY_PATH, NOTIFY_NAME)
        .await
        .ok()?;
    let reply = proxy
        .call_method(
            "Notify",
            &(
                config.id,
                0u32,
                icon,
                summary,
                body,
                actions,
                hints,
                expire_ms(expire),
            ),
        )
        .await;
    match reply.and_then(|m| m.body().deserialize::<u32>()) {
        Ok(id) => Some(id),
        Err(e) => {
            log::warn!("notification failed: {e}");
            None
        }
    }
}

/// `CloseNotification(id)`: the server takes balloon `id` down and out of its list.
async fn close(conn: &Connection, id: u32) {
    let Ok(proxy) = Proxy::new(conn, NOTIFY_NAME, NOTIFY_PATH, NOTIFY_NAME).await else {
        return;
    };
    if let Err(e) = proxy.call_method("CloseNotification", &(id,)).await {
        log::warn!("closing notification {id} failed: {e}");
    }
}

/// `Notify`'s timeout in ms: -1 leaves it to the server.
fn expire_ms(expire: Option<Duration>) -> i32 {
    expire.map_or(-1, |d| i32::try_from(d.as_millis()).unwrap_or(i32::MAX))
}

/// The icon name and `TrayArt` id a balloon goes out with: its own icon and art, else the
/// program's icon and the art the item shows now, `shown` (empty for none). A balloon with an
/// icon of its own takes no art but its own.
fn balloon_look(
    config: &Config,
    icon: Option<String>,
    art: Option<String>,
    shown: &str,
) -> (String, Option<String>) {
    match icon {
        Some(icon) => (icon, art),
        None => {
            let now = Some(shown).filter(|a| !a.is_empty()).map(Into::into);
            (config.notify_icon.into(), art.or(now))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum BalloonSignal {
    ActivationToken(u32, String),
    ActionInvoked(u32, String),
    Closed(u32),
    /// Another server has the name, or none: the ids of the one before mean nothing to it.
    ServerChanged,
}

fn balloon_signal(m: &zbus::Message) -> Option<BalloonSignal> {
    let hdr = m.header();
    if hdr.interface().map(|i| i.as_str()) != Some(NOTIFY_NAME) {
        return None;
    }
    let body = m.body();
    match hdr.member()?.as_str() {
        "ActivationToken" => {
            let (id, token): (u32, String) = body.deserialize().ok()?;
            Some(BalloonSignal::ActivationToken(id, token))
        }
        "ActionInvoked" => {
            let (id, key): (u32, String) = body.deserialize().ok()?;
            Some(BalloonSignal::ActionInvoked(id, key))
        }
        "NotificationClosed" => {
            let (id, _reason): (u32, u32) = body.deserialize().ok()?;
            Some(BalloonSignal::Closed(id))
        }
        _ => None,
    }
}

/// The clickable balloons and balloons with buttons still up, by server id, with the tag each comes
/// back with and whether it is resident: a resident balloon stays clickable until it closes.
#[derive(Debug, Default)]
struct Clickable(HashMap<u32, (u32, bool)>);

impl Clickable {
    /// What a server signal means here: a click or button press on one of ours, by its tag; its token goes to `token`.
    fn on(&mut self, signal: BalloonSignal, token: &Token) -> Option<Msg> {
        match signal {
            BalloonSignal::ActivationToken(id, t) if self.0.contains_key(&id) => {
                hand_token(token, t);
                None
            }
            BalloonSignal::ActionInvoked(id, key) if key == "default" => {
                let (tag, resident) = *self.0.get(&id)?;
                if !resident {
                    self.0.remove(&id);
                }
                Some(Msg::BalloonClicked(tag))
            }
            BalloonSignal::ActionInvoked(id, key) => {
                let i = key.strip_prefix(BUTTON_KEY)?.parse().ok()?;
                let (tag, resident) = *self.0.get(&id)?;
                if !resident {
                    self.0.remove(&id);
                }
                Some(Msg::BalloonButton(tag, i))
            }
            BalloonSignal::Closed(id) => {
                self.0.remove(&id);
                None
            }
            _ => None,
        }
    }
}

/// The tagged balloons the server lists, by server id, with their tag and whether they are
/// resident: what [`TrayHandle::withdraw`] closes. A resident one the user closed stays, as the
/// server's history may still show it.
#[derive(Debug, Default)]
struct Open(HashMap<u32, (u32, bool)>);

impl Open {
    fn on(&mut self, signal: &BalloonSignal) {
        match signal {
            BalloonSignal::Closed(id) => self.0.retain(|i, (_, resident)| i != id || *resident),
            BalloonSignal::ServerChanged => self.0.clear(),
            _ => {}
        }
    }

    /// The ids of the balloons sent with `tag`, which leave the map.
    fn take(&mut self, tag: u32) -> Vec<u32> {
        let ids: Vec<u32> = (self.0.iter())
            .filter(|(_, (t, _))| *t == tag)
            .map(|(id, _)| *id)
            .collect();
        for id in &ids {
            self.0.remove(id);
        }
        ids
    }
}

/// Follow the server's balloon signals, only from its current owner (see [`reprisebus::owner_signals`]).
async fn balloon_signals(conn: &Connection) -> futures_util::stream::BoxStream<'static, Wakeup> {
    let mut rules = Vec::new();
    for member in ["ActivationToken", "ActionInvoked", "NotificationClosed"] {
        match zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(NOTIFY_NAME)
            .path(NOTIFY_PATH)
            .interface(NOTIFY_NAME)
            .member(member)
            .build()
        {
            Ok(r) => rules.push(r.into()),
            Err(e) => log::warn!("no match rule for {member}: {e}"),
        }
    }
    reprisebus::owner_signals(conn, NOTIFY_NAME, rules)
        .await
        .filter_map(|s| {
            std::future::ready(match s {
                reprisebus::Signal::Message(m) => balloon_signal(&m).map(Wakeup::Balloon),
                reprisebus::Signal::OwnerChanged => {
                    Some(Wakeup::Balloon(BalloonSignal::ServerChanged))
                }
            })
        })
        .boxed()
}

enum Wakeup {
    Cmd(Cmd),
    WatcherUp,
    Balloon(BalloonSignal),
    /// Every `TrayHandle` is gone: the applet dropped it, or `start` gave up waiting.
    HandleDropped,
    /// The bus closed the connection.
    Closed,
}

/// Why [`run`] returned.
#[derive(Debug, PartialEq)]
enum Ended {
    HandleDropped,
    Closed,
}

/// Serves the item on `conn` until every handle is gone or the connection closes.
async fn run(conn: Connection, shared: Shared, commands: async_channel::Receiver<Cmd>) -> Ended {
    let (config, state) = (shared.config.clone(), shared.state.clone());
    let mut clickable = Clickable::default();
    let mut open = Open::default();
    let mut streams: futures_util::stream::SelectAll<
        futures_util::stream::BoxStream<'static, Wakeup>,
    > = futures_util::stream::SelectAll::new();
    streams.push(
        commands
            .map(Wakeup::Cmd)
            .chain(futures_util::stream::once(std::future::ready(
                Wakeup::HandleDropped,
            )))
            .boxed(),
    );
    if let Ok(dbus) = zbus::fdo::DBusProxy::new(&conn).await
        && let Ok(s) = dbus
            .receive_name_owner_changed_with_args(&[(0, WATCHER_NAME)])
            .await
    {
        streams.push(
            s.filter_map(|m| async move {
                m.args()
                    .ok()?
                    .new_owner()
                    .is_some()
                    .then_some(Wakeup::WatcherUp)
            })
            .boxed(),
        );
    }
    let bus = conn.clone();
    streams.push(
        futures_util::stream::once(async move {
            bus.closed().await;
            Wakeup::Closed
        })
        .boxed(),
    );
    // Subscribing takes bus round trips, which must not hold up the commands or the loop's end.
    let bus = conn.clone();
    streams.push(
        futures_util::stream::once(async move { balloon_signals(&bus).await })
            .flatten()
            .boxed(),
    );
    while let Some(wake) = streams.next().await {
        match wake {
            Wakeup::Cmd(Cmd::Set(shown)) => {
                {
                    let mut s = lock(&state);
                    s.shown = shown;
                    s.revision = s.revision.wrapping_add(1);
                }
                publish(&conn, &state).await;
            }
            Wakeup::Cmd(Cmd::Notify {
                summary,
                body,
                tag,
                buttons,
                icon,
                art,
                expire,
                resident,
                urgent,
            }) => {
                let actions = actions(tag.is_some(), &buttons);
                // The item's `Set`s ahead of this balloon have landed: it shows their art.
                let shown = lock(&state).shown.icon.art().to_string();
                let (icon, art) = balloon_look(&config, icon, art, &shown);
                let hints = tray_hints(config.id, art, resident, urgent);
                let id = notify(
                    &conn, &config, &icon, &summary, &body, actions, hints, expire,
                )
                .await;
                if let (Some(id), Some(tag)) = (id, tag) {
                    clickable.0.insert(id, (tag, resident));
                    open.0.insert(id, (tag, resident));
                }
            }
            Wakeup::Cmd(Cmd::Withdraw(tag)) => {
                for id in open.take(tag) {
                    close(&conn, id).await;
                }
            }
            Wakeup::Balloon(signal) => {
                open.on(&signal);
                if let Some(msg) = clickable.on(signal, &shared.token) {
                    shared.send(msg);
                }
            }
            Wakeup::WatcherUp => register(&conn).await,
            Wakeup::HandleDropped => return Ended::HandleDropped,
            Wakeup::Closed => return Ended::Closed,
        }
    }
    Ended::HandleDropped
}

/// Serves the item, its handoffs and its menu on `conn`, then asks for the program's bus name;
/// whether it got the name.
async fn serve_item(conn: &Connection, shared: &Shared) -> zbus::Result<bool> {
    let server = conn.object_server();
    server.at(ITEM_PATH, Item(shared.clone())).await?;
    server
        .at(
            ITEM_PATH,
            Handoffs(shared.token.clone(), shared.state.clone()),
        )
        .await?;
    server.at(MENU_PATH, Menu(shared.clone())).await?;
    let owned = conn
        .request_name_with_flags(shared.config.bus_name, RequestNameFlags::DO_NOT_QUEUE)
        .await;
    Ok(matches!(owned, Ok(RequestNameReply::PrimaryOwner)))
}

/// A new session bus connection with the item served on it and the program's name owned.
async fn reconnect(shared: &Shared) -> zbus::Result<Connection> {
    let conn = Connection::session().await?;
    match serve_item(&conn, shared).await? {
        true => Ok(conn),
        false => Err(zbus::Error::NameTaken),
    }
}

/// Serves the item on `conn` until every handle is gone, connecting again with
/// [`reprisebus::reconnect_pause`] between tries each time the connection closes.
fn serve(conn: Connection, shared: Shared, commands: async_channel::Receiver<Cmd>) {
    let mut conn = Some(conn);
    let mut pause = Duration::ZERO;
    loop {
        let began = std::time::Instant::now();
        let id = shared.config.id;
        match conn
            .take()
            .map_or_else(|| zbus::block_on(reconnect(&shared)), Ok)
        {
            Ok(c) => {
                let ended = zbus::block_on(async {
                    register(&c).await;
                    run(c, shared.clone(), commands.clone()).await
                });
                if ended == Ended::HandleDropped {
                    return;
                }
                log::warn!("{id}: lost the session bus connection");
            }
            Err(e) => log::warn!("{id}: could not serve the tray item again: {e}"),
        }
        pause = reprisebus::reconnect_pause(pause, began.elapsed());
        std::thread::sleep(pause);
        if commands.is_closed() {
            return;
        }
    }
}

/// How long `start` waits for the bus thread. A bus that answers nothing would otherwise keep the window off the screen.
const READY_TIMEOUT: Duration = Duration::from_secs(10);

pub enum Started {
    /// The item is up: push state through the handle, drain the receiver on every wake.
    Running(TrayHandle, Receiver<Msg>),
    /// Another instance owns the bus name (and was asked to raise itself, unless this start has
    /// `--tray`); this one should exit.
    AlreadyRunning,
    /// No session bus or thread, or no answer within `READY_TIMEOUT`: the program runs with its window only.
    Unavailable,
}

/// A running item's handle and the receiver the applet drains on every wake.
pub type Tray = (TrayHandle, Receiver<Msg>);

impl Started {
    /// The applet's policy on the outcome: run with the item, or without one unless the program
    /// has no window to fall back on (`tray_only`); `Err` carries the code to exit with.
    pub fn or_exit(self, tray_only: bool) -> Result<Option<Tray>, i32> {
        match self {
            Started::Running(handle, msgs) => Ok(Some((handle, msgs))),
            Started::AlreadyRunning => Err(0),
            Started::Unavailable if tray_only => {
                log::error!(
                    "the tray item could not start (no session bus?) and there is no window without it; exiting"
                );
                Err(1)
            }
            Started::Unavailable => Ok(None),
        }
    }
}

/// Bring the tray item up on its own thread, showing `initial` until the first `set_state`.
pub fn start(config: Config, initial: Shown, wake: Wake) -> Started {
    let (ready_tx, ready_rx) = channel::<Started>();
    let spawned = std::thread::Builder::new()
        .name(format!("{}-dbus", config.id))
        .spawn(move || {
            let up = zbus::block_on(async move {
                let conn = match Connection::session().await {
                    Ok(c) => c,
                    Err(e) => {
                        log::info!("no session bus, running without a tray icon: {e}");
                        let _ = ready_tx.send(Started::Unavailable);
                        return None;
                    }
                };
                let state = Arc::new(Mutex::new(State {
                    shown: initial,
                    revision: 1,
                }));
                let (msg_tx, msg_rx) = channel::<Msg>();
                let token = Token::default();
                let shared = Shared {
                    state,
                    token: token.clone(),
                    msgs: msg_tx,
                    wake,
                    config: config.clone(),
                };
                match serve_item(&conn, &shared).await {
                    Ok(true) => {}
                    Ok(false) => {
                        if raises_running(std::env::args_os()) {
                            activate_existing(&conn, &config).await;
                        }
                        let _ = ready_tx.send(Started::AlreadyRunning);
                        return None;
                    }
                    Err(e) => {
                        log::warn!("could not serve the tray item: {e}");
                        let _ = ready_tx.send(Started::Unavailable);
                        return None;
                    }
                }
                let (cmd_tx, cmd_rx) = async_channel::unbounded::<Cmd>();
                let handle = TrayHandle {
                    commands: cmd_tx,
                    token,
                };
                ready_tx
                    .send(Started::Running(handle, msg_rx))
                    .ok()
                    .map(|()| (conn, shared, cmd_rx))
            });
            if let Some((conn, shared, commands)) = up {
                serve(conn, shared, commands);
            }
        });
    if spawned.is_err() {
        return Started::Unavailable;
    }
    ready_rx.recv_timeout(READY_TIMEOUT).unwrap_or_else(|e| {
        log::warn!("the session bus did not answer in time ({e}); running without a tray icon");
        Started::Unavailable
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, Hash, PartialEq)]
    enum Row {
        Open,
        Item(usize),
        Exit,
    }

    #[test]
    fn a_badged_icon_serves_its_badge_as_the_overlay() {
        let badge = vec![(8, vec![1; 256]), (16, vec![2; 1024])];
        let named = Icon::Badged(Box::new(Icon::Name("speaker".into())), badge.clone());
        assert_eq!(named.name(), "speaker");
        assert!(named.pixmaps().is_empty());
        let sizes: Vec<_> = named.badge().iter().map(|(w, h, _)| (*w, *h)).collect();
        assert_eq!(sizes, [(8, 8), (16, 16)]);
        let drawn = Icon::Pixmaps(vec![(16, vec![3; 1024])]);
        assert!(drawn.badge().is_empty(), "a plain icon has no overlay");
    }

    #[test]
    fn art_rides_beside_the_icon_other_hosts_show() {
        let badge = vec![(8, vec![1; 256])];
        let under = Icon::Badged(Box::new(Icon::Name("speaker".into())), badge);
        let art = Icon::Art("volume-none".into(), Box::new(under.clone()));
        assert_eq!(art.art(), "volume-none");
        assert_eq!(art.name(), under.name());
        assert_eq!(art.badge(), under.badge());
        assert_eq!(under.art(), "", "an icon without art serves none");
        let state = test_shared().state;
        lock(&state).shown.icon = art;
        assert_eq!(Handoffs(Token::default(), state).art(), "volume-none");
    }

    fn menu(items: usize) -> Rows<Row> {
        let mut rows = Rows::default();
        rows.add(Row::Open, |id| Node::row(id, "Open")).separator();
        for i in 0..items {
            rows.add(Row::Item(i), |id| Node::row(id, format!("Item {i}")));
        }
        rows.separator().add(Row::Exit, |id| Node::row(id, "Exit"));
        rows
    }

    #[test]
    fn a_rows_id_stays_while_other_rows_come_and_go() {
        let (short, long) = (menu(0), menu(3));
        let id = |rows: &Rows<Row>, label: &str| {
            rows.nodes().iter().find(|n| n.label == label).unwrap().id
        };
        assert_eq!(id(&short, "Exit"), id(&long, "Exit"));
        assert_eq!(id(&long, "Exit"), Rows::id(&Row::Exit));
        assert_eq!(
            long.translate(Rows::clicked(&Row::Item(2))),
            Some(Row::Item(2))
        );
        assert_eq!(
            short.translate(Rows::clicked(&Row::Item(2))),
            None,
            "a row not shown"
        );
        assert_eq!(short.translate(Rows::clicked(&Row::Exit)), Some(Row::Exit));
        assert_eq!(long.translate(Msg::Activate(0, 0)), None);
    }

    #[test]
    fn every_node_has_its_own_id_and_separators_mean_nothing() {
        let rows = menu(3);
        let mut ids: Vec<i32> = rows.nodes().iter().map(|n| n.id).collect();
        assert!(ids.iter().all(|&id| id > 0), "0 is the root");
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), rows.nodes().len());
        for n in rows.nodes().iter().filter(|n| n.separator) {
            assert_eq!(rows.translate(Msg::Clicked(n.id)), None);
        }
    }

    #[test]
    fn a_start_with_its_window_hidden_leaves_the_running_copy_hidden() {
        assert!(!raises_running(["reprise-sound", "--tray"]));
        assert!(raises_running(["reprise-sound"]));
        assert!(raises_running(Vec::<String>::new()));
    }

    #[test]
    fn a_tray_only_program_exits_without_its_item() {
        let running = || Started::Running(TrayHandle::holding(Handoff::default()), channel().1);
        for tray_only in [false, true] {
            assert!(matches!(running().or_exit(tray_only), Ok(Some(_))));
            assert_eq!(Started::AlreadyRunning.or_exit(tray_only).err(), Some(0));
        }
        assert!(matches!(Started::Unavailable.or_exit(false), Ok(None)));
        assert_eq!(Started::Unavailable.or_exit(true).err(), Some(1));
    }

    /// A beacon can carry markup in its SSID; the daemon's body shows it as text.
    #[test]
    fn a_balloon_body_is_escaped_for_the_markup_subset() {
        assert_eq!(
            escape_markup("<b>x</b> & y"),
            "&lt;b&gt;x&lt;/b&gt; &amp; y"
        );
        let (tx, rx) = async_channel::unbounded::<Cmd>();
        TrayHandle {
            commands: tx,
            token: Token::default(),
        }
        .notify("Wireless", "Connected to: <b>cafe</b>");
        match rx.try_recv().expect("the command") {
            Cmd::Notify {
                summary, body, tag, ..
            } => {
                assert_eq!(summary, "Wireless");
                assert_eq!(body, "Connected to: &lt;b&gt;cafe&lt;/b&gt;");
                assert_eq!(tag, None);
            }
            _ => panic!("not a notify"),
        }
    }

    #[test]
    fn a_balloon_can_carry_its_own_icon_or_art() {
        let (tx, rx) = async_channel::unbounded::<Cmd>();
        let tray = TrayHandle {
            commands: tx,
            token: Token::default(),
        };
        tray.notify_with_icon("Low", "Cans", "audio-headphones");
        tray.notify("Plain", "");
        tray.notify_art("Connected", "", Some(3), "net-wired".into());
        let icons: Vec<(Option<String>, Option<String>, Option<u32>)> =
            std::iter::from_fn(|| rx.try_recv().ok())
                .map(|c| match c {
                    Cmd::Notify { icon, art, tag, .. } => (icon, art, tag),
                    _ => panic!("not a notify"),
                })
                .collect();
        assert_eq!(
            icons,
            [
                (Some("audio-headphones".into()), None, None),
                (None, None, None),
                (None, Some("net-wired".into()), Some(3)),
            ]
        );
    }

    #[test]
    fn an_ask_balloon_sends_its_time_and_other_balloons_leave_it_to_the_server() {
        let (tray, sent) = TrayHandle::recording();
        tray.notify_ask("New drive", "", 1, &["Unlock"], Duration::from_secs(30));
        tray.notify_buttons("Received", "", 2, &["Open"]);
        tray.notify("Plain", "");
        let timeouts: Vec<i32> = (sent.balloons().into_iter())
            .map(|(_, expire)| expire_ms(expire))
            .collect();
        assert_eq!(timeouts, [30_000, -1, -1]);
    }

    #[test]
    fn a_balloon_takes_the_items_art_unless_it_wears_its_own_icon() {
        let config = Config {
            bus_name: "reprise.test",
            id: "reprise-printers",
            title: "Printers".into(),
            notify_icon: "printer",
            raise: Raise::Activate,
        };
        let error = Icon::Art(
            "printer+error".into(),
            Box::new(Icon::Name("printer".into())),
        );
        let look = |icon: Option<&str>, art: Option<&str>, shown: &Icon| {
            balloon_look(
                &config,
                icon.map(Into::into),
                art.map(Into::into),
                shown.art(),
            )
        };
        assert_eq!(
            look(None, None, &error),
            ("printer".into(), Some("printer+error".into()))
        );
        let plain = Icon::Name("printer".into());
        assert_eq!(look(None, None, &plain), ("printer".into(), None));
        assert_eq!(
            look(None, Some("printer"), &error),
            ("printer".into(), Some("printer".into()))
        );
        assert_eq!(
            look(Some("audio-headphones"), None, &error),
            ("audio-headphones".into(), None)
        );
    }

    #[test]
    fn the_handoff_interface_has_the_hosts_name() {
        use zbus::object_server::Interface;
        assert_eq!(Handoffs::name().as_str(), ITEM_INTERFACE);
    }

    fn test_shared() -> Shared {
        let config = Config {
            bus_name: "reprise.test",
            id: "reprise-test",
            title: "Test".into(),
            notify_icon: "",
            raise: Raise::Activate,
        };
        let state = Arc::new(Mutex::new(State {
            shown: Shown {
                icon: Icon::Name(String::new()),
                tip: String::new(),
                active: false,
                nodes: Vec::new(),
            },
            revision: 1,
        }));
        Shared {
            state,
            token: Token::default(),
            msgs: channel().0,
            wake: Arc::new(|| {}),
            config,
        }
    }

    /// How [`run`] ends on a p2p connection: with every handle dropped first, or once the
    /// client end closes.
    fn run_ends(drop_handle: bool) -> Option<Ended> {
        let (a, b) = std::os::unix::net::UnixStream::pair().expect("socket pair");
        let (done_tx, done_rx) = channel();
        std::thread::spawn(move || {
            zbus::block_on(async move {
                let (server, client) = futures_util::future::join(
                    zbus::connection::Builder::unix_stream(a)
                        .server(zbus::Guid::generate())
                        .p2p()
                        .build(),
                    zbus::connection::Builder::unix_stream(b).p2p().build(),
                )
                .await;
                let (cmd_tx, cmd_rx) = async_channel::unbounded::<Cmd>();
                let client = client.expect("p2p connection");
                if drop_handle {
                    drop(cmd_tx);
                } else {
                    client.close().await.expect("closed");
                    std::mem::forget(cmd_tx);
                }
                let ended = run(server.expect("p2p connection"), test_shared(), cmd_rx).await;
                let _ = done_tx.send(ended);
            })
        });
        done_rx.recv_timeout(Duration::from_secs(5)).ok()
    }

    /// Once the handle is gone the thread drops its connection, so no item outlives its applet.
    #[test]
    fn the_bus_loop_ends_once_the_handle_is_dropped() {
        assert_eq!(run_ends(true), Some(Ended::HandleDropped));
    }

    #[test]
    fn the_bus_loop_ends_once_its_connection_closes_so_it_can_connect_again() {
        assert_eq!(run_ends(false), Some(Ended::Closed));
    }

    fn sent(h: &Handoff) -> HashMap<String, OwnedVariant> {
        h.platform_data()
            .into_iter()
            .map(|(k, v)| (k.to_string(), OwnedVariant::try_from(v).unwrap()))
            .collect()
    }

    #[test]
    fn a_second_instances_key_mark_waits_for_the_raise_and_a_pointer_token_drops_it() {
        let token = Token::default();
        let handle = TrayHandle {
            commands: async_channel::unbounded().0,
            token: token.clone(),
        };
        let by_key = Handoff {
            token: Some("t-key".into()),
            by_key: true,
        };
        Handoffs(token.clone(), test_shared().state).provide_platform_data(sent(&by_key));
        assert_eq!(handle.take_handoff(), Some(by_key.clone()));
        assert_eq!(handle.take_handoff(), None, "taken once");
        Handoffs(token.clone(), test_shared().state).provide_platform_data(sent(&by_key));
        hand_token(&token, "t-click".into());
        assert_eq!(
            handle.take_handoff(),
            Some(Handoff {
                token: Some("t-click".into()),
                by_key: false
            })
        );
    }

    /// A click on one of our balloons comes back as its tag, token first; another's balloon, another action, or a closed balloon is nothing.
    #[test]
    fn a_click_on_a_clickable_balloon_comes_back_as_its_tag() {
        let token = Token::default();
        let mut c = Clickable::default();
        c.0.insert(7, (42, false));
        assert_eq!(
            c.on(BalloonSignal::ActivationToken(7, "tok".into()), &token),
            None
        );
        assert_eq!(
            c.on(BalloonSignal::ActivationToken(8, "other".into()), &token),
            None
        );
        assert_eq!(
            token
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|h| h.token.as_deref()),
            Some("tok")
        );
        assert_eq!(
            c.on(BalloonSignal::ActionInvoked(9, "default".into()), &token),
            None
        );
        assert_eq!(
            c.on(BalloonSignal::ActionInvoked(7, "open".into()), &token),
            None
        );
        assert_eq!(
            c.on(BalloonSignal::ActionInvoked(7, "default".into()), &token),
            Some(Msg::BalloonClicked(42))
        );
        assert_eq!(
            c.on(BalloonSignal::ActionInvoked(7, "default".into()), &token),
            None,
            "a balloon clicks once"
        );
        c.0.insert(3, (1, false));
        c.on(BalloonSignal::Closed(3), &token);
        assert!(c.0.is_empty(), "a closed balloon is forgotten");
    }

    #[test]
    fn a_resident_balloon_clicks_until_it_closes() {
        let token = Token::default();
        let mut c = Clickable::default();
        c.0.insert(4, (2, true));
        for _ in 0..2 {
            assert_eq!(
                c.on(BalloonSignal::ActivationToken(4, "tok".into()), &token),
                None
            );
            assert_eq!(
                c.on(BalloonSignal::ActionInvoked(4, "default".into()), &token),
                Some(Msg::BalloonClicked(2))
            );
            assert!(
                token.lock().unwrap().take().is_some(),
                "its token is handed on"
            );
        }
        c.on(BalloonSignal::Closed(4), &token);
        assert_eq!(
            c.on(BalloonSignal::ActionInvoked(4, "default".into()), &token),
            None
        );
    }

    #[test]
    fn a_withdraw_closes_the_open_balloons_of_its_tag() {
        let mut open = Open::default();
        open.0
            .extend([(4, 2), (5, 2), (6, 0), (7, 2)].map(|(id, tag)| (id, (tag, false))));
        open.on(&BalloonSignal::Closed(7));
        open.on(&BalloonSignal::ActionInvoked(5, "default".into()));
        let mut ids = open.take(2);
        ids.sort_unstable();
        assert_eq!(ids, [4, 5], "a click alone leaves it open");
        assert!(open.take(2).is_empty(), "each closes once");
        assert_eq!(open.take(0), [6]);
    }

    #[test]
    fn a_withdraw_closes_a_resident_balloon_the_user_closed_unless_the_server_changed() {
        let mut open = Open::default();
        open.0.insert(4, (2, true));
        open.on(&BalloonSignal::Closed(4));
        assert_eq!(open.take(2), [4], "its row in the history");
        open.0.insert(4, (2, true));
        open.on(&BalloonSignal::Closed(4));
        open.on(&BalloonSignal::ServerChanged);
        assert!(open.take(2).is_empty(), "4 is another program's by now");
        open.0.insert(4, (2, true));
        open.on(&BalloonSignal::Closed(4));
        open.0.insert(4, (3, false));
        assert!(open.take(2).is_empty(), "4 is a later balloon of ours");
    }

    #[test]
    fn a_balloon_button_comes_back_as_its_tag_and_index() {
        assert_eq!(
            actions(true, &["Mount and Open".into(), "Mount".into()]),
            ["button0", "Mount and Open", "button1", "Mount"],
            "buttons replace the body click"
        );
        assert_eq!(actions(true, &[]), ["default", ""]);
        assert!(actions(false, &[]).is_empty());
        let token = Token::default();
        let mut c = Clickable::default();
        c.0.insert(5, (9, false));
        assert_eq!(
            c.on(BalloonSignal::ActionInvoked(5, "other".into()), &token),
            None
        );
        assert_eq!(
            c.on(BalloonSignal::ActionInvoked(5, "button1".into()), &token),
            Some(Msg::BalloonButton(9, 1))
        );
        assert_eq!(
            c.on(BalloonSignal::ActionInvoked(5, "button0".into()), &token),
            None,
            "a balloon answers once"
        );
        c.0.insert(6, (9, true));
        for _ in 0..2 {
            assert_eq!(
                c.on(BalloonSignal::ActionInvoked(6, "button0".into()), &token),
                Some(Msg::BalloonButton(9, 0)),
                "a resident one until it closes"
            );
        }
    }

    fn prop(row: &OwnedVariant, key: &str) -> Option<OwnedVariant> {
        let Variant::Structure(s) = &**row else {
            panic!("a menu row is not a structure");
        };
        let Some(Variant::Dict(props)) = s.fields().get(1) else {
            panic!("a menu row has no property dictionary");
        };
        props.iter().find_map(|(k, v)| match k {
            Variant::Str(k) if k.as_str() == key => match v {
                Variant::Variant(inner) => Some(owned((**inner).clone())),
                other => Some(owned(other.clone())),
            },
            _ => None,
        })
    }

    /// The host's `parse_layout` reads `(i, a{sv}, av)` children with these exact property names; pin the serialized shape.
    #[test]
    fn nodes_serialize_as_dbusmenu_children() {
        let mute = node_value(&Node::toggle(2, "Mute", true));
        let Variant::Structure(s) = &*mute else {
            panic!("a menu row is not a structure");
        };
        assert_eq!(s.fields().first(), Some(&Variant::I32(2)));
        assert_eq!(prop(&mute, "label"), Some(owned(Variant::from("Mute"))));
        assert_eq!(
            prop(&mute, "toggle-type"),
            Some(owned(Variant::from("checkmark")))
        );
        assert_eq!(
            prop(&mute, "toggle-state"),
            Some(owned(Variant::from(1i32)))
        );
        assert_eq!(prop(&mute, "enabled"), Some(owned(Variant::from(true))));
        assert_eq!(
            prop(&node_value(&Node::toggle(2, "Mute", false)), "toggle-state"),
            Some(owned(Variant::from(0i32)))
        );

        let saver = node_value(&Node::radio(16, "Power saver", true));
        assert_eq!(
            prop(&saver, "toggle-type"),
            Some(owned(Variant::from("radio")))
        );
        assert_eq!(
            prop(&saver, "toggle-state"),
            Some(owned(Variant::from(1i32)))
        );

        let plain = node_value(&Node::row(1, "Exit"));
        assert_eq!(prop(&plain, "label"), Some(owned(Variant::from("Exit"))));
        assert_eq!(prop(&plain, "toggle-type"), None);
        assert_eq!(
            prop(&plain, DEFAULT_PROP),
            None,
            "a plain row is no default"
        );
        assert_eq!(
            prop(
                &node_value(&Node::row(5, "Open").as_default()),
                DEFAULT_PROP
            ),
            Some(owned(Variant::from(true))),
            "the default row says so"
        );

        let sep = node_value(&Node::separator(3));
        assert_eq!(
            prop(&sep, "type"),
            Some(owned(Variant::from("separator"))),
            "the separator row must carry type=separator"
        );
        assert_eq!(prop(&sep, "label"), None);
    }

    /// A marked row sends its access key as dbusmenu's `_`; a name's own `_` goes doubled, so
    /// the host shows it and takes no key from it.
    #[test]
    fn labels_send_the_access_key_and_double_literal_underscores() {
        let label = |n: Node| prop(&node_value(&n), "label");
        assert_eq!(
            label(Node::row(1, "Open Volume &Control").marked()),
            Some(owned(Variant::from("Open Volume _Control")))
        );
        assert_eq!(
            label(Node::row(1, "Tom && Jerry &Mode").marked()),
            Some(owned(Variant::from("Tom & Jerry _Mode")))
        );
        assert_eq!(
            label(Node::row(1, "HP_LaserJet")),
            Some(owned(Variant::from("HP__LaserJet")))
        );
        assert_eq!(
            label(Node::row(1, "my_&vpn").marked()),
            Some(owned(Variant::from("my___vpn")))
        );
        let marked = Node::row(1, "E&xit").marked();
        assert_eq!((marked.label.as_str(), marked.mnemonic), ("Exit", Some(1)));
    }

    #[test]
    fn group_properties_match_the_layout_row() {
        let p = node_props(&Node::toggle(2, "Mute", true));
        assert_eq!(p.get("label"), Some(&owned(Variant::from("Mute"))));
        assert_eq!(p.get("toggle-state"), Some(&owned(Variant::from(1i32))));
        assert_eq!(
            node_props(&Node::separator(3)).get("type"),
            Some(&owned(Variant::from("separator")))
        );
        let inert = node_props(&Node::inert(4, "Phone: 80%"));
        assert_eq!(inert.get("enabled"), Some(&owned(Variant::from(false))));
    }
}
