//! `reprise.View`, under the session's own name ([`reprisebus::view::name`]): who sees the desktop
//! and whether that view is locked, for what must not act on a locked desktop, and the network
//! agent's arm for the keyring's prompt.

use super::dbus::{Kept, installed_caller, own};
use super::{KeyringCall, TrayEvent};
use reprisebus::mutex::lock;
use reprisebus::peer::HostOnly;
use reprisebus::view::View;
use std::sync::{Arc, Mutex};
use zbus::Connection;
use zbus::message::Header;

/// The view as last published; the object answers from it on every connection the thread makes.
pub type Shared = Arc<Mutex<View>>;

/// Before the compositor says otherwise, nobody sees the desktop.
pub fn unseen() -> Shared {
    Arc::new(Mutex::new(View { viewed: false, locked: true }))
}

pub(super) struct ViewObject {
    pub(super) kept: Arc<Kept>,
    pub(super) host_only: HostOnly,
}

#[zbus::interface(name = "reprise.View")]
impl ViewObject {
    #[zbus(property)]
    fn viewed(&self) -> bool {
        lock(&self.kept.view).viewed
    }

    #[zbus(property)]
    fn locked(&self) -> bool {
        lock(&self.kept.view).locked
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

    async fn disarm_keyring_prompt(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] hdr: Header<'_>,
        serial: u64,
    ) -> zbus::fdo::Result<()> {
        self.keyring_grant(conn, &hdr, KeyringCall::Disarm(serial)).await.map(drop)
    }

    async fn close_keyring_prompt(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] hdr: Header<'_>,
        serial: u64,
    ) -> zbus::fdo::Result<()> {
        self.keyring_grant(conn, &hdr, KeyringCall::Close(serial)).await.map(drop)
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
        installed_caller(conn, hdr, &["reprise-netagent"], "not the network agent").await?;
        let (reply, answer) = async_channel::bounded(1);
        self.kept.events.emit(TrayEvent::KeyringGrant { call, reply });
        answer.recv().await.map_err(|_| zbus::fdo::Error::Failed("the compositor stopped".into()))
    }
}

/// Serves the view and asks for `name`, without queueing: a holder of it keeps it.
pub(super) async fn host(conn: &Connection, kept: Arc<Kept>, name: &str) -> Result<(), String> {
    conn.object_server()
        .at(reprisebus::view::PATH, ViewObject { kept, host_only: HostOnly::default() })
        .await
        .map_err(|e| format!("object server (view): {e}"))?;
    let flags = zbus::fdo::RequestNameFlags::DO_NOT_QUEUE;
    match own(conn, name, flags).await {
        Ok(()) => log::info!("view: hosting {name}"),
        Err(e) => {
            log::warn!("view: {name}: {e}; while another holds it, no Wi-Fi key box opens here")
        }
    }
    Ok(())
}

/// The ScreenSaver's `GetActive` reads `shared` too, and is served where no session has the view.
pub async fn set(conn: &Connection, shared: &Shared, view: View) {
    let was = std::mem::replace(&mut *lock(shared), view);
    if was.locked != view.locked {
        super::screensaver::tell_active(conn, view.locked).await;
    }
    let iface = (conn.object_server()).interface::<_, ViewObject>(reprisebus::view::PATH).await;
    let Ok(iface) = iface else {
        return;
    };
    let (object, emitter) = (iface.get().await, iface.signal_emitter());
    // First, as a reader answers `Viewed` with three bus calls before it hears the next signal.
    if was.locked != view.locked {
        let _ = object.locked_changed(emitter).await;
    }
    if was.viewed != view.viewed {
        let _ = object.viewed_changed(emitter).await;
    }
}
