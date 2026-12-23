use super::decoders::Decoders;
use super::item::{DECODERS, icon_ref, owner_pid};
use super::{Apps, Icons, emit, lock};
use crate::tray::{
    ACTION_ICON_SIZES, APP_CHARS, BODY_CHARS, NOTIFY_SIZES, Notification, Reply, SUMMARY_CHARS,
    TrayEvent, clip, decode_named_at, notify, reply_send,
};
use repriseaudio::sounds::Sound;
use reprisebus::peer::{AppIdentity, Identities};
use reprisefs::apps::AppEntry;
use reprisefs::names::shown_line;
use reprisekit::elide::shorten;
use reprisekit::icon::IconSource;
use std::collections::{HashMap, HashSet};
use std::os::fd::RawFd;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::Connection;
use zbus::message::Header;
use zbus::object_server::SignalEmitter;

/// Connection, app name and PID per open notification. A replace from the connection, the same
/// app's process, or once it left the bus (`notify-send -r`) takes it over; a close only from it.
#[derive(Default)]
pub(super) struct Senders(pub(super) HashMap<u32, (String, String, Option<i32>)>);

impl Senders {
    /// The connection that sent `id` when `sender`, another process under the same app name,
    /// asks to replace it: the replace waits on whether that connection is still on the bus.
    pub(super) fn other_sender(
        &self,
        id: u32,
        sender: &str,
        pid: Option<i32>,
        app: &str,
    ) -> Option<String> {
        let (s, a, p) = self.0.get(&id)?;
        let other = s != sender && !app.is_empty() && a == app && (pid.is_none() || *p != pid);
        other.then(|| s.clone())
    }

    /// The id for a notification from `sender`: `replaces` when it may replace it (`left` says
    /// the [`Senders::other_sender`] has left the bus, and `sender` takes its place), else the
    /// next of `fresh()` that is neither 0, the compositor's own nor open.
    pub(super) fn claim(
        &mut self,
        sender: &str,
        pid: Option<i32>,
        app: &str,
        replaces: u32,
        left: bool,
        mut fresh: impl FnMut() -> u32,
    ) -> u32 {
        let same_app = |a: &String| !app.is_empty() && a == app;
        let id = match self.0.get(&replaces) {
            Some((s, _, _)) if s == sender => replaces,
            Some((_, a, p)) if same_app(a) && pid.is_some() && *p == pid && !left => replaces,
            Some((_, a, _)) if same_app(a) && left => replaces,
            _ => loop {
                let id = fresh();
                if id != 0 && !crate::notifyview::is_own(id) && !self.0.contains_key(&id) {
                    break id;
                }
            },
        };
        self.0
            .insert(id, (sender.to_string(), app.to_string(), pid));
        id
    }

    pub(super) fn owns(&self, id: u32, sender: &str) -> bool {
        self.0.get(&id).is_some_and(|(s, _, _)| s == sender)
    }

    pub(super) fn sent_by(&self, sender: &str) -> bool {
        self.0.values().any(|(s, _, _)| s == sender)
    }
}

/// The programs that sent notifications this session as (key, name), in the order they first
/// came; Settings lists them beside `[notifications] no_balloons` and `no_sounds`. Then the keys
/// whose `desktop-entry` hint came before the first app index, for [`Programs::named`].
#[derive(Default)]
pub(super) struct Programs(pub(super) Vec<(String, String)>, HashSet<String>);

impl Programs {
    const MAX: usize = 200;

    pub(super) fn saw(&mut self, key: &str, name: &str) {
        if key.is_empty() {
            return;
        }
        let full = self.0.len() >= Self::MAX;
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some(p) => p.1 = name.to_string(),
            None if !full => self.0.push((key.to_string(), name.to_string())),
            None => {}
        }
    }

    /// `key`, a `desktop-entry` hint, came while the app index was still empty.
    pub(super) fn owe(&mut self, key: &str) {
        if self.0.iter().any(|(k, _)| k == key) {
            self.1.insert(key.to_string());
        }
    }

    /// The owed keys `apps` names, as (key, name), each renamed here; none is owed after.
    pub(super) fn named(&mut self, apps: &[AppEntry]) -> Vec<(String, String)> {
        let mut named = Vec::new();
        for key in std::mem::take(&mut self.1) {
            let Some(entry) = desktop_entry(apps, &key) else {
                continue;
            };
            let name = shown_line(&entry.name, APP_CHARS);
            self.saw(&key, &name);
            named.push((key, name));
        }
        named
    }
}

/// Whether `name` has an owner on the bus; true when the bus cannot say.
async fn on_bus(conn: &Connection, name: &str) -> bool {
    let Ok(dbus) = zbus::fdo::DBusProxy::new(conn).await else {
        return true;
    };
    let Ok(name) = zbus::names::BusName::try_from(name) else {
        return false;
    };
    dbus.name_has_owner(name).await.unwrap_or(true)
}

pub(super) struct Notifications {
    pub(super) events: Sender<TrayEvent>,
    pub(super) eventfd: RawFd,
    pub(super) next_id: Arc<std::sync::atomic::AtomicU32>,
    pub(super) senders: Arc<Mutex<Senders>>,
    pub(super) programs: Arc<Mutex<Programs>>,
    pub(super) icons: Icons,
    pub(super) identities: Arc<Identities>,
    pub(super) apps: Apps,
}

pub(super) const CAPABILITIES: [&str; 7] = [
    "action-icons",
    "actions",
    "body",
    "body-markup",
    "icon-static",
    "persistence",
    "inline-reply",
];

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notifications {
    #[expect(clippy::too_many_arguments)]
    async fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: notify::ActionList,
        hints: notify::HintMap<'_>,
        expire_timeout: i32,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> u32 {
        let sender = hdr.sender().map_or("", |s| s.as_str()).to_string();
        let mut hints = notify::hints(hints.0);
        let identity = self.identities.of(conn, &sender).await;
        let apps = lock(&self.apps).clone();
        let app_id = app_id_of(&identity, &apps);
        let (app_name, app_icon) = as_sent_by(&identity, &mut hints, app_name, app_icon);
        let app_name = clip(app_name, notify::KEY_CHARS);
        let pid = owner_pid(conn, &sender).await;
        let other = lock(&self.senders).other_sender(replaces_id, &sender, pid, &app_name);
        let left = match other {
            Some(other) => !on_bus(conn, &other).await,
            None => false,
        };
        let id = lock(&self.senders).claim(&sender, pid, &app_name, replaces_id, left, || {
            self.next_id.fetch_add(1, Ordering::Relaxed)
        });
        let sound = hints.balloon_sound();
        let entry = (hints.desktop_entry.as_deref()).and_then(|h| desktop_entry(&apps, h));
        let (app_icon, image) = notification_icons(
            &self.icons,
            &DECODERS,
            &sender,
            &hints,
            app_icon,
            entry.as_ref(),
        )
        .await;
        let key = clip(
            notify::program_key(hints.desktop_entry.as_deref(), &app_name),
            notify::KEY_CHARS,
        );
        let actions = notify::actions(&actions.0);
        let action_icons = if hints.action_icons {
            action_icons(&self.icons, &actions)
        } else {
            HashMap::new()
        };
        let reply = actions
            .iter()
            .any(|(k, _)| k == notify::INLINE_REPLY)
            .then(|| {
                Box::new(Reply {
                    placeholder: shown_line(
                        &hints.reply_placeholder.unwrap_or_default(),
                        notify::ACTION_LABEL_CHARS,
                    ),
                    send: shown_line(
                        &hints.reply_send.unwrap_or_else(reply_send),
                        notify::ACTION_LABEL_CHARS,
                    ),
                })
            });
        // Held until the notice is sent, so a first index landing meanwhile renames it after.
        let mut programs = lock(&self.programs);
        let hinted = hints.desktop_entry.as_deref() == Some(key.as_str());
        let index =
            (entry.is_none() && apps.is_empty() && hinted).then(|| lock(&self.apps).clone());
        let entry = entry.or_else(|| desktop_entry(index.as_deref()?, &key));
        let app = shown_line(&entry.map_or(app_name, |e| e.name), APP_CHARS);
        programs.saw(&key, &app);
        if index.is_some_and(|apps| apps.is_empty()) {
            programs.owe(&key);
        }
        emit(
            &self.events,
            self.eventfd,
            TrayEvent::Notify(Notification {
                id,
                app,
                key,
                summary: shown_line(&shorten(summary, SUMMARY_CHARS), SUMMARY_CHARS),
                body: shorten(notify::plain_text(&body, BODY_CHARS + 1), BODY_CHARS),
                app_icon,
                image: image.sources,
                picture: image.whole.map(Arc::new),
                expire_timeout,
                actions,
                action_icons,
                urgency: hints.urgency,
                passes_auto_dnd: false,
                transient: hints.transient,
                resident: hints.resident,
                sender,
                pid,
                app_id,
                reply,
                sound,
                art: hints.art,
            }),
        );
        drop(programs);
        id
    }

    async fn close_notification(&self, id: u32, #[zbus(header)] hdr: Header<'_>) {
        let sender = hdr.sender().map_or("", |s| s.as_str()).to_string();
        let event = match lock(&self.senders).owns(id, &sender) {
            true => TrayEvent::CloseRequest(id),
            false => TrayEvent::TakeBack { id, sender },
        };
        emit(&self.events, self.eventfd, event);
    }

    fn get_capabilities(&self) -> Vec<String> {
        CAPABILITIES.iter().map(|c| c.to_string()).collect()
    }

    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "reprise".to_string(),
            "reprise".to_string(),
            env!("CARGO_PKG_VERSION").to_string(),
            "1.2".to_string(),
        )
    }

    #[zbus(signal)]
    pub(super) async fn notification_closed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub(super) async fn action_invoked(
        emitter: &SignalEmitter<'_>,
        id: u32,
        action_key: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub(super) async fn notification_replied(
        emitter: &SignalEmitter<'_>,
        id: u32,
        text: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub(super) async fn activation_token(
        emitter: &SignalEmitter<'_>,
        id: u32,
        activation_token: &str,
    ) -> zbus::Result<()>;
}

/// Each of `actions`' [`notify::icon_keys`] that resolves as a theme icon, decoded.
pub(super) fn action_icons(
    icons: &Icons,
    actions: &[(String, String)],
) -> HashMap<String, Vec<IconSource>> {
    notify::icon_keys(actions)
        .filter_map(|k| {
            let sources = decode_named_at(&mut lock(icons), k, &[], &ACTION_ICON_SIZES);
            (!sources.is_empty()).then(|| (k.to_string(), sources))
        })
        .collect()
}

/// The app name, app icon and `desktop-entry` a notification from `identity` goes under: a
/// sandboxed app's own app id, nothing for an unknown sender, a host's own (docs/security.md).
/// Only a host names a picture or sound file, which would be read with the user's rights.
pub(super) fn as_sent_by(
    identity: &AppIdentity,
    hints: &mut notify::Hints<'_>,
    app_name: String,
    app_icon: String,
) -> (String, String) {
    if !matches!(identity, AppIdentity::Host { .. }) {
        hints.image_path.take_if(|p| p.contains('/'));
        hints.sound.take_if(|s| matches!(s, Sound::File(_)));
    }
    match identity {
        AppIdentity::Host { .. } => (app_name, app_icon),
        AppIdentity::Sandboxed { app_id } => {
            hints.desktop_entry = Some(app_id.clone());
            (app_id.clone(), String::new())
        }
        AppIdentity::Unknown => {
            hints.desktop_entry = None;
            (String::new(), String::new())
        }
    }
}

/// The app `identity` runs as: a sandboxed app's id, else the Reprise app scope's desktop id.
pub(super) fn app_id_of(identity: &AppIdentity, apps: &[AppEntry]) -> Option<String> {
    app_id_with(identity, |hint| desktop_entry(apps, hint))
}

/// [`app_id_of`], reading desktop entries with `entry`.
pub(super) fn app_id_with(
    identity: &AppIdentity,
    entry: impl Fn(&str) -> Option<AppEntry>,
) -> Option<String> {
    match identity {
        AppIdentity::Sandboxed { app_id } => Some(app_id.clone()),
        // A terminal's scope holds whatever was started in it, so it names no one app.
        AppIdentity::Host { desktop_id } => desktop_id
            .clone()
            .filter(|id| !entry(id).is_some_and(|e| e.in_category("TerminalEmulator"))),
        AppIdentity::Unknown => None,
    }
}

/// The entry `hint` names in the app index, which holds `NoDisplay` entries too: they still name
/// their program, as Reprise's own tray services' entries do.
pub(super) fn desktop_entry(apps: &[AppEntry], hint: &str) -> Option<AppEntry> {
    let app = reprisefs::apps::AppId::new(hint)?;
    (app.desktop_ids().iter()).find_map(|id| apps.iter().find(|e| e.id == *id).cloned())
}

/// How long a notification's files get to be read and decoded; past it the notification shows
/// without them.
const PICTURE_WITHIN: Duration = Duration::from_secs(2);

/// [`notify::picture_file_sources`] on `decoders` as `sender`'s, so the bus thread waits until
/// `until` at most, counting the wait for a thread.
pub(super) async fn picture_file(
    decoders: &Decoders,
    sender: &str,
    path: PathBuf,
    until: Instant,
) -> notify::Picture {
    let decode = move || notify::picture_file_sources(&path);
    let decoded = async { decoders.run(sender, decode).await.unwrap_or_default() };
    let late = async {
        async_io::Timer::at(until).await;
        notify::Picture::default()
    };
    futures_lite::future::or(decoded, late).await
}

/// `(app_icon, image)`: the app icon, else the desktop entry's icon; the `image-data` hint, else
/// `image-path`, its `whole` only for a picture. Each is the first that resolves. An `image-path` naming a theme icon is an icon,
/// so with no app icon it is the app icon and there is no picture. A theme name is looked up
/// here; a file is read on `decoders` as `sender`'s, all of them within [`PICTURE_WITHIN`].
pub(super) async fn notification_icons(
    icons: &Icons,
    decoders: &Decoders,
    sender: &str,
    hints: &notify::Hints<'_>,
    app_icon: String,
    entry: Option<&reprisefs::apps::AppEntry>,
) -> (Vec<IconSource>, notify::Picture) {
    let until = Instant::now() + PICTURE_WITHIN;
    let source = async |name: Option<String>| match icon_ref(name) {
        Some(name) if name.starts_with('/') => {
            picture_file(decoders, sender, PathBuf::from(name), until).await
        }
        Some(name) => {
            let mut icons = lock(icons);
            decode_named_at(&mut icons, &name, &[], &NOTIFY_SIZES).into()
        }
        None => notify::Picture::default(),
    };
    let image = async {
        let data = (hints.image.as_ref()).map(notify::image_sources);
        if let Some(data) = data.filter(|d| !d.sources.is_empty()) {
            return (data, false);
        }
        let path = (hints.image_path.as_deref()).map(|p| match p.strip_prefix("file://") {
            Some(rest) => String::from_utf8_lossy(&reprisefs::trash::percent_decode(rest)).into(),
            None => p.to_string(),
        });
        let named = path.as_deref().is_some_and(|p| !p.starts_with('/'));
        (source(path).await, named)
    };
    let app = async {
        for name in [Some(app_icon), entry.and_then(|e| e.icon.clone())] {
            let sources = source(name).await.sources;
            if !sources.is_empty() {
                return sources;
            }
        }
        Vec::new()
    };
    match futures_lite::future::zip(app, image).await {
        (app, (named, true)) if app.is_empty() => (named.sources, notify::Picture::default()),
        (app, (image, _)) => (app, image),
    }
}
