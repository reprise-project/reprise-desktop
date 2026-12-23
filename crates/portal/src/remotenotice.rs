//! The balloon a RemoteDesktop session started from a remembered grant shows, since no dialog
//! asked; its button ends the session and deletes the grant from xdg-desktop-portal's store.

use crate::grants::Forget;
use crate::stops::Kind;
use crate::{SessionData, Sessions};
use reprisekit::tr;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use zbus::Variant;

const SERVER: &str = "org.freedesktop.Notifications";
const SERVER_PATH: &str = "/org/freedesktop/Notifications";
const SENDER: &str = "Reprise";
const FORGET_KEY: &str = "forget";
/// How long the balloon stays up before it waits in the history.
const TIMEOUT_MS: i32 = 30_000;

/// The balloons shown.
#[derive(Clone, Default)]
pub(crate) struct Notices(Arc<Mutex<Book>>);

#[derive(Default)]
struct Book {
    /// The server's id to the app it tells of and that app's restored sessions.
    shown: HashMap<u32, (String, HashSet<String>)>,
}

/// Holds the balloon lookup, Notify and the book's entry together, so two sessions of one app
/// restored at once share a balloon.
static SHOWING: async_lock::Mutex<()> = async_lock::Mutex::new(());

impl Notices {
    /// Tell the user that `app_id`'s session `key` started from a remembered grant, in the
    /// app's balloon still open if it has one.
    pub(crate) async fn show(
        self,
        conn: zbus::Connection,
        sessions: Sessions,
        key: String,
        app_id: String,
    ) {
        let id = app_id.clone();
        let (name, icon) = blocking::unblock(move || face(&id)).await;
        let summary = match name.is_empty() {
            true => tr!("remote-notice-unknown"),
            false => tr!("remote-notice-named", name = name.as_str()),
        };
        // From Reprise and critical, so neither the app's own mute nor Do Not Disturb holds it,
        // and the history keeps it open until dismissed or the session ends.
        let mut hints: HashMap<&str, Variant<'_>> = HashMap::new();
        hints.insert("urgency", Variant::U8(2));
        if !icon.is_empty() {
            hints.insert("image-path", Variant::from(icon.as_str()));
        }
        let _showing = SHOWING.lock().await;
        let replaces = (self.0.lock().unwrap().shown.iter())
            .find(|(_, (app, _))| *app == app_id)
            .map_or(0, |(id, _)| *id);
        let answers = (sessions.lock().unwrap().values_mut())
            .filter_map(SessionData::remote_mut)
            .any(|s| s.app_id == app_id && s.prompts);
        let note = match answers {
            true => tr!("remote-notice-body-prompts"),
            false => tr!("remote-notice-body"),
        };
        let forget = tr!("remote-notice-forget");
        let body = (
            SENDER,
            replaces,
            "",
            summary.as_str(),
            note.as_str(),
            vec![FORGET_KEY, forget.as_str()],
            hints,
            TIMEOUT_MS,
        );
        let reply = conn
            .call_method(Some(SERVER), SERVER_PATH, Some(SERVER), "Notify", &body)
            .await;
        match reply.and_then(|r| r.body().deserialize::<u32>()) {
            Ok(id) => {
                log::info!("RemoteDesktop {key}: restored for {app_id:?}; balloon {id}");
                let mut book = self.0.lock().unwrap();
                let (_, keys) = book.shown.entry(id).or_insert((app_id, HashSet::new()));
                keys.insert(key.clone());
                drop(book);
                let shown = Shown {
                    id,
                    key: key.clone(),
                    notices: self,
                    conn,
                };
                let mut map = sessions.lock().unwrap();
                if let Some(s) = map.get_mut(&key).and_then(SessionData::remote_mut) {
                    s.notice = Some(shown);
                }
            }
            Err(e) => log::warn!("RemoteDesktop {key}: restored for {app_id:?}; no balloon: {e}"),
        }
    }

    /// The app of balloon `server_id`, whose Stop and forget was clicked. Taken as the click comes
    /// in, since the server's `NotificationClosed` for it follows at once.
    fn take(&self, server_id: u32) -> Option<String> {
        let (app_id, _) = self.0.lock().unwrap().shown.remove(&server_id)?;
        Some(app_id)
    }
}

/// Session `key`'s hold on balloon `id`: the balloon closes once the last session of its app goes.
pub(crate) struct Shown {
    id: u32,
    key: String,
    notices: Notices,
    conn: zbus::Connection,
}

impl Drop for Shown {
    fn drop(&mut self) {
        let mut book = self.notices.0.lock().unwrap();
        let Some((_, keys)) = book.shown.get_mut(&self.id) else {
            return;
        };
        if !keys.remove(&self.key) || !keys.is_empty() {
            return;
        }
        book.shown.remove(&self.id);
        let (conn, id) = (self.conn.clone(), self.id);
        zruntime::spawn(async move {
            let body = (id,);
            let close = "CloseNotification";
            let sent = conn.call_method(Some(SERVER), SERVER_PATH, Some(SERVER), close, &body);
            if let Err(e) = sent.await {
                log::warn!("RemoteDesktop: balloon {id} stays: {e}");
            }
        })
        .detach();
    }
}

/// Forget the app's grants and end every RemoteDesktop session of `app_id`. The grants go first:
/// a program whose session ended may start anew at once.
async fn stop_and_forget(conn: zbus::Connection, forget: Forget, app_id: String) {
    forget.grants.revoke(Kind::Control, &app_id).await;
    let gone: Vec<(String, SessionData)> = (forget.sessions.lock().unwrap())
        .extract_if(|_, s| s.remote_mut().is_some_and(|r| r.app_id == app_id))
        .collect();
    for (key, data) in gone {
        log::info!("RemoteDesktop {key}: stopped from its balloon");
        crate::end_session(&conn, &key, Some(data)).await;
    }
    match forget.forget(&conn, Kind::Control, &app_id).await {
        Ok(()) => log::info!("RemoteDesktop: forgot the grants of {app_id:?}"),
        Err(e) => log::warn!("RemoteDesktop: could not forget the grants of {app_id:?}: {e}"),
    }
}

/// The app's name and icon as its desktop entry gives them; the app id and no icon without one.
fn face(app_id: &str) -> (String, String) {
    match crate::remotedesktop::app_entry(app_id) {
        Some(a) => (a.name, a.icon.unwrap_or_default()),
        None => (app_id.to_string(), String::new()),
    }
}

/// Follow the server's `ActionInvoked` and `NotificationClosed` for the balloons in `notices`.
/// Runs for as long as the connection does.
pub(crate) async fn watch(conn: zbus::Connection, forget: Forget, notices: Notices) {
    use futures_lite::StreamExt;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(SERVER)
        .path(SERVER_PATH)
        .build()
        .map(Into::into);
    let rules = match rule {
        Ok(r) => vec![r],
        Err(e) => {
            log::warn!("RemoteDesktop balloons: {e}");
            return;
        }
    };
    let mut signals = reprisebus::owner_signals(&conn, SERVER, rules).await;
    while let Some(sig) = signals.next().await {
        let m = match sig {
            reprisebus::Signal::Message(m) => m,
            // A new server numbers its notifications afresh.
            reprisebus::Signal::OwnerChanged => {
                notices.0.lock().unwrap().shown.clear();
                continue;
            }
        };
        let member = m.header().member().map(|m| m.to_string());
        match member.as_deref() {
            Some("ActionInvoked") => {
                if let Ok((id, key)) = m.body().deserialize::<(u32, String)>()
                    && key == FORGET_KEY
                    && let Some(app_id) = notices.take(id)
                {
                    let stop = stop_and_forget(conn.clone(), forget.clone(), app_id);
                    zruntime::spawn(stop).detach();
                }
            }
            Some("NotificationClosed") => {
                if let Ok((id, _)) = m.body().deserialize::<(u32, u32)>() {
                    notices.0.lock().unwrap().shown.remove(&id);
                }
            }
            _ => {}
        }
    }
}
