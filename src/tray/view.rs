//! `reprise.View` on the compositor's bus connection under the session's own name
//! (`reprisebus::view::name`): who sees the desktop and whether that view is locked
//! ([`State::view`](crate::compositor::State::view)), for the network secret agent.

use crate::mutex::lock;
use reprisebus::view::View;
use std::sync::{Arc, Mutex};
use zbus::Connection;

/// The view as last published; the object answers from it on every connection the thread makes.
pub type Shared = Arc<Mutex<View>>;

/// Before the compositor says otherwise, nobody sees the desktop.
pub fn unseen() -> Shared {
    Arc::new(Mutex::new(View {
        viewed: false,
        locked: true,
    }))
}

pub struct ViewObject(pub Shared);

#[zbus::interface(name = "reprise.View")]
impl ViewObject {
    #[zbus(property)]
    fn viewed(&self) -> bool {
        lock(&self.0).viewed
    }

    #[zbus(property)]
    fn locked(&self) -> bool {
        lock(&self.0).locked
    }
}

/// Serves the view and asks for `name`, without queueing: a holder of it keeps it.
pub async fn host(conn: &Connection, shared: &Shared, name: &str) -> Result<(), String> {
    conn.object_server()
        .at(reprisebus::view::PATH, ViewObject(shared.clone()))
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
