//! `reprise.View` on the compositor's bus connection under the session's own name
//! (`reprisebus::view::name`): who sees the desktop and whether that view is locked
//! ([`State::view`](crate::compositor::State::view)), for the network secret agent, and the agent's
//! arm for the keyring's prompt.

use super::{KeyringCall, TrayEvent};
use crate::mutex::lock;
use reprisebus::peer::HostOnly;
use reprisebus::view::View;
use std::os::fd::RawFd;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use zbus::Connection;
use zbus::message::Header;

/// The view as last published; the object answers from it on every connection the thread makes.
pub type Shared = Arc<Mutex<View>>;

/// Before the compositor says otherwise, nobody sees the desktop.
pub fn unseen() -> Shared {
    Arc::new(Mutex::new(View {
        viewed: false,
        locked: true,
    }))
}

pub struct ViewObject {
    pub view: Shared,
    pub events: Sender<TrayEvent>,
    pub eventfd: RawFd,
    pub host_only: HostOnly,
}

#[zbus::interface(name = "reprise.View")]
impl ViewObject {
    #[zbus(property)]
    fn viewed(&self) -> bool {
        lock(&self.view).viewed
    }

    #[zbus(property)]
    fn locked(&self) -> bool {
        lock(&self.view).locked
    }

    /// Lets the keyring's next prompt window take the keyboard ([`crate::mapfocus::KEYRING_GRANT`]);
    /// answered with the grant's serial once armed. Only the installed reprise-netagent may ask.
    async fn arm_keyring_prompt(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] hdr: Header<'_>,
    ) -> zbus::fdo::Result<u64> {
        self.keyring_grant(conn, &hdr, KeyringCall::Arm).await
    }

    /// Ends grant `serial`, once reprise-netagent's prompt is over.
    async fn disarm_keyring_prompt(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] hdr: Header<'_>,
        serial: u64,
    ) -> zbus::fdo::Result<()> {
        self.keyring_grant(conn, &hdr, KeyringCall::Disarm(serial))
            .await
            .map(drop)
    }

    /// Closes the prompt window grant `serial` gave the keyboard.
    async fn close_keyring_prompt(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] hdr: Header<'_>,
        serial: u64,
    ) -> zbus::fdo::Result<()> {
        self.keyring_grant(conn, &hdr, KeyringCall::Close(serial))
            .await
            .map(drop)
    }
}

impl ViewObject {
    async fn keyring_grant(
        &self,
        conn: &Connection,
        hdr: &Header<'_>,
        call: KeyringCall,
    ) -> zbus::fdo::Result<u64> {
        self.host_only.check(conn, hdr).await?;
        let refused = || zbus::fdo::Error::AccessDenied("not the network agent".into());
        let sender = hdr.sender().ok_or_else(refused)?;
        let asker = reprisebus::peer::pid(conn, sender).await;
        let asker = asker
            .and_then(|p| i32::try_from(p).ok())
            .ok_or_else(refused)?;
        if !crate::inputproto::runs_installed(asker, "reprise-netagent") {
            return Err(refused());
        }
        let (reply, answer) = async_channel::bounded(1);
        super::dbus::emit(
            &self.events,
            self.eventfd,
            TrayEvent::KeyringGrant { call, reply },
        );
        answer
            .recv()
            .await
            .map_err(|_| zbus::fdo::Error::Failed("the compositor stopped".into()))
    }
}

/// Serves the view, its arm going out on `events`, and asks for `name`, without queueing: a
/// holder of it keeps it.
pub async fn host(conn: &Connection, object: ViewObject, name: &str) -> Result<(), String> {
    conn.object_server()
        .at(reprisebus::view::PATH, object)
        .await
        .map_err(|e| format!("object server (view): {e}"))?;
    let flags = zbus::fdo::RequestNameFlags::DO_NOT_QUEUE;
    match super::dbus::own(conn, name, flags).await {
        Ok(()) => log::info!("view: hosting {name}"),
        Err(e) => {
            log::warn!("view: {name}: {e}; while another holds it, no Wi-Fi key box opens here")
        }
    }
    Ok(())
}

/// Publishes `view`: `PropertiesChanged` for each property that changed.
pub async fn set(conn: &Connection, shared: &Shared, view: View) {
    let was = std::mem::replace(&mut *lock(shared), view);
    let iface = (conn.object_server())
        .interface::<_, ViewObject>(reprisebus::view::PATH)
        .await;
    let Ok(iface) = iface else {
        return;
    };
    let (object, emitter) = (iface.get().await, iface.signal_emitter());
    if was.viewed != view.viewed {
        let _ = object.viewed_changed(emitter).await;
    }
    if was.locked != view.locked {
        let _ = object.locked_changed(emitter).await;
    }
}
