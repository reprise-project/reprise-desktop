//! Balloons through `org.freedesktop.Notifications`, for a program with no tray item: a one-off
//! ([`notify`]), or one with actions ([`send`]) whose clicks [`events`] follows ([`follow`] for
//! one balloon on a thread of its own).

use std::collections::HashMap;
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::stream::BoxStream;
use zbus::Variant;

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// The action a click on the balloon itself invokes.
pub const DEFAULT_ACTION: &str = "default";

/// The vendor hint in which a Reprise program names the `reprisekit::trayart::TrayArt` id its
/// balloon is about.
pub const ART_HINT: &str = "x-reprise-art";

/// The vendor hint on a balloon whose buttons give a permission.
pub const CONSENT_HINT: &str = "x-reprise-consent";

/// The hints of a balloon from the tray program `id` about tray picture `art`. `resident`: a click
/// leaves it open. `urgent`: Do Not Disturb and full-screen windows do not hold it back.
pub fn tray_hints(
    id: &'static str,
    art: Option<String>,
    resident: bool,
    urgent: bool,
) -> HashMap<&'static str, Variant<'static>> {
    let mut hints = HashMap::from([("desktop-entry", Variant::from(id))]);
    if let Some(art) = art {
        hints.insert(ART_HINT, Variant::from(art));
    }
    if resident {
        hints.insert("resident", Variant::from(true));
    }
    if urgent {
        hints.insert("urgency", Variant::U8(2));
    }
    hints
}

/// A balloon: `summary` and `body` (plain text, escaped when sent) as `app` with `icon`, a themed
/// icon's name, and its actions as `(key, label)` pairs.
#[derive(Default)]
pub struct Balloon<'a> {
    pub app: &'a str,
    pub icon: &'a str,
    /// The server's id of the balloon it takes the place of, 0 for none.
    pub replaces: u32,
    pub summary: &'a str,
    pub body: &'a str,
    pub actions: &'a [(&'a str, &'a str)],
    pub hints: HashMap<&'a str, Variant<'a>>,
    /// `None` leaves it to the server.
    pub expire: Option<Duration>,
}

/// Shows `b` on `conn`, a session bus; the server's id for it.
pub async fn send(conn: &zbus::Connection, b: &Balloon<'_>) -> zbus::Result<u32> {
    let actions: Vec<&str> = b.actions.iter().flat_map(|(k, l)| [*k, *l]).collect();
    let ms = b.expire.map_or(-1, |d| i32::try_from(d.as_millis()).unwrap_or(i32::MAX));
    let body = (b.app, b.replaces, b.icon, b.summary, escape(b.body), actions, &b.hints, ms);
    let reply = conn.call_method(Some(NAME), PATH, Some(NAME), "Notify", &body).await?;
    reply.body().deserialize::<u32>()
}

/// [`send`] for a one-off without actions; blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn notify(app: &str, icon: &str, summary: &str, body: &str) -> zbus::Result<()> {
    let conn = crate::session()?;
    let b = Balloon { app, icon, summary, body, ..Balloon::default() };
    crate::wait(send(&conn, &b))?;
    Ok(())
}

/// [`notify`] for news that cannot wait: critical, so it stays until the user or [`close`] takes
/// it down. Its id for [`close`].
pub fn notify_urgent(app: &str, icon: &str, summary: &str, body: &str) -> zbus::Result<u32> {
    let conn = crate::session()?;
    let hints = HashMap::from([("urgency", Variant::U8(2))]);
    let b = Balloon { app, icon, summary, body, hints, ..Balloon::default() };
    crate::wait(send(&conn, &b))
}

/// Takes balloon `id` of this program down and out of the server's list. Blocks for at most
/// [`crate::METHOD_TIMEOUT`].
pub fn close(id: u32) -> zbus::Result<()> {
    let conn = crate::session()?;
    crate::wait(close_on(&conn, id))
}

/// [`close`] on `conn`, a session bus.
pub async fn close_on(conn: &zbus::Connection, id: u32) -> zbus::Result<()> {
    let close = "CloseNotification";
    conn.call_method(Some(NAME), PATH, Some(NAME), close, &(id,)).await.map(drop)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Invoked {
        id: u32,
        key: String,
    },
    Closed(u32),
    /// The activation token for the action of balloon `id` invoked next.
    Token {
        id: u32,
        token: String,
    },
    /// The server changed hands or left: the ids it gave are gone.
    ServerChanged,
}

/// The server's events for the balloons `conn` sent, only from its current owner (see
/// [`crate::owner_signals`]). Poll it continuously.
pub async fn events(conn: &zbus::Connection) -> BoxStream<'static, Event> {
    // One rule for the whole interface keeps a token ahead of the click it belongs to: each rule
    // has a queue of its own.
    let on = crate::On::signal(PATH, NAME, "");
    let signals = crate::owner_signals(conn, NAME, &[on]).await;
    signals
        .filter_map(|s| {
            std::future::ready(match s {
                crate::Signal::OwnerChanged => Some(Event::ServerChanged),
                crate::Signal::Message(m) => event(&m),
            })
        })
        .boxed()
}

fn event(m: &zbus::Message) -> Option<Event> {
    let hdr = m.header();
    if hdr.interface().map(|i| i.as_str()) != Some(NAME) {
        return None;
    }
    let body = m.body();
    match hdr.member()?.as_str() {
        "ActionInvoked" => {
            let (id, key): (u32, String) = body.deserialize().ok()?;
            Some(Event::Invoked { id, key })
        }
        "NotificationClosed" => {
            let (id, _reason): (u32, u32) = body.deserialize().ok()?;
            Some(Event::Closed(id))
        }
        "ActivationToken" => {
            let (id, token): (u32, String) = body.deserialize().ok()?;
            Some(Event::Token { id, token })
        }
        _ => None,
    }
}

/// Shows `b`, calls `shown` once the server has it, and gives `pressed` each action key with its
/// activation token, until it closes or the server changes hands. Blocks.
pub fn follow(
    b: &Balloon<'_>,
    shown: impl FnOnce(),
    mut pressed: impl FnMut(&str, Option<String>),
) -> zbus::Result<()> {
    let conn = crate::session()?;
    zbus::block_on(async {
        let mut events = events(&conn).await;
        let id = send(&conn, b).await?;
        shown();
        let mut token = None;
        while let Some(ev) = events.next().await {
            match ev {
                Event::Token { id: i, token: t } if i == id => token = Some(t),
                Event::Invoked { id: i, key } if i == id => pressed(&key, token.take()),
                Event::Closed(i) if i == id => break,
                Event::ServerChanged => break,
                _ => {}
            }
        }
        Ok(())
    })
}

/// `s` as a body reads it literally: the spec lets a daemon read a markup subset.
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testbus::{bus_with_no_services, connect, serve};
    use std::sync::{Arc, Mutex};

    const PEER: &str = "org.freedesktop.DBus.Peer";

    /// Each balloon's body, actions, hints and time.
    type Sent = Arc<Mutex<Vec<(String, Vec<String>, HashMap<String, zbus::OwnedVariant>, i32)>>>;

    struct Server(Sent);

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Server {
        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            _app: String,
            _replaces: u32,
            _icon: String,
            _summary: String,
            body: String,
            actions: Vec<String>,
            hints: HashMap<String, zbus::OwnedVariant>,
            timeout: i32,
        ) -> u32 {
            self.0.lock().unwrap().push((body, actions, hints, timeout));
            41
        }
    }

    #[test]
    fn a_tray_balloons_hints_carry_its_desktop_entry_art_and_flags() {
        let plain = tray_hints("reprise-printers", None, false, false);
        assert_eq!(plain, HashMap::from([("desktop-entry", Variant::from("reprise-printers"))]));
        let full = tray_hints("reprise-printers", Some("printer+error".into()), true, true);
        assert_eq!(full.get(ART_HINT), Some(&Variant::from("printer+error")));
        assert_eq!(full.get("resident"), Some(&Variant::from(true)));
        assert_eq!(full.get("urgency"), Some(&Variant::U8(2)));
    }

    #[test]
    fn a_balloon_carries_its_actions_and_its_clicks_come_back() {
        let bus = bus_with_no_services();
        let sent = Sent::default();
        zbus::block_on(async {
            let server = connect(&bus.1).await;
            serve(&server, PATH, Server(sent.clone())).await;
            server.request_name(NAME).await.unwrap();
            let client = connect(&bus.1).await;
            let mut events = events(&client).await;
            let b = Balloon {
                app: "Network Passwords",
                icon: "network-wireless",
                summary: "Home needs a password to connect.",
                body: "<b>cafe</b> & bar",
                actions: &[(DEFAULT_ACTION, ""), ("connect", "Connect...")],
                hints: HashMap::from([("resident", Variant::from(true))]),
                expire: Some(Duration::from_secs(30)),
                ..Balloon::default()
            };
            assert_eq!(send(&client, &b).await.unwrap(), 41);
            send(&client, &Balloon::default()).await.unwrap();
            let to = client.unique_name().unwrap().to_string();
            let emitter = zbus::object_server::SignalEmitter::new(&server, PATH)
                .unwrap()
                .set_destination(zbus::names::BusName::try_from(to).unwrap());
            let send_token = async |id: u32, token: &str| {
                emitter.emit(NAME, "ActivationToken", &(id, token)).await.unwrap();
            };
            let click = async |id: u32, key: &str| {
                emitter.emit(NAME, "ActionInvoked", &(id, key)).await.unwrap();
            };
            let token = |id, token: &str| Some(Event::Token { id, token: token.into() });
            let invoked = |id, key: &str| Some(Event::Invoked { id, key: key.into() });
            send_token(41, "first").await;
            assert_eq!(events.next().await, token(41, "first"));
            // The click comes once the reader waits for it, as it does on a desktop.
            assert_eq!(futures_lite::future::poll_once(events.next()).await, None);
            click(41, "connect").await;
            assert_eq!(events.next().await, invoked(41, "connect"));
            send_token(42, "second").await;
            click(42, "default").await;
            emitter.emit(NAME, "NotificationClosed", &(41u32, 2u32)).await.unwrap();
            // Its reply comes behind the signals: all three wait when the first is read.
            let ping = client.call_method(Some(NAME), PATH, Some(PEER), "Ping", &());
            ping.await.unwrap();
            assert_eq!(events.next().await, token(42, "second"), "a token before its click");
            assert_eq!(events.next().await, invoked(42, "default"));
            assert_eq!(events.next().await, Some(Event::Closed(41)));
        });
        let sent = sent.lock().unwrap();
        let (body, actions, hints, ms) = &sent[0];
        assert_eq!(body, "&lt;b&gt;cafe&lt;/b&gt; &amp; bar", "a server reads markup in a body");
        assert_eq!(actions, &["default", "", "connect", "Connect..."]);
        assert_eq!(*hints["resident"], Variant::from(true));
        assert_eq!((*ms, sent[1].3), (30_000, -1));
    }
}
