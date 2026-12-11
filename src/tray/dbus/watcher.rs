use super::{Wake, lock};
use reprisebus::peer::{AppIdentity, Identities};
use std::sync::{Arc, Mutex};
use zbus::message::Header;
use zbus::object_server::SignalEmitter;

/// `service` as RegisterStatusNotifierItem passes it: an object path on the caller's bus name, a
/// bus name at the well-known path, or a bus name followed by the path. `None` for one the bus
/// cannot address or whose path is over [`MAX_ITEM_PATH`] bytes.
pub(super) fn resolve_registration(
    service: &str,
    sender: Option<&str>,
) -> Option<(String, String)> {
    let (bus, path) = if service.starts_with('/') {
        (sender?, service)
    } else {
        match service.find('/') {
            Some(i) => service.split_at(i),
            None => (service, "/StatusNotifierItem"),
        }
    };
    let usable = bus.len() <= MAX_BUS_NAME
        && path.len() <= MAX_ITEM_PATH
        && zbus::names::BusName::try_from(bus).is_ok()
        && zbus::ObjectPath::try_from(path).is_ok();
    usable.then(|| (bus.to_string(), path.to_string()))
}

const MAX_BUS_NAME: usize = 255;
/// The bus daemon refuses a match rule over 1024 bytes, so an item at a much longer path never
/// gets its change signals.
pub(super) const MAX_ITEM_PATH: usize = 512;

pub(super) fn split_service(service: &str) -> (String, String) {
    match service.find('/') {
        Some(i) => (service[..i].to_string(), service[i..].to_string()),
        None => (service.to_string(), "/StatusNotifierItem".to_string()),
    }
}

/// Each item costs property round-trips and a match rule per [`super::ITEM_SIGNALS`] entry, and
/// the bus daemon caps rules per connection.
pub(super) const MAX_REGISTRATIONS: usize = 64;
/// Per app: a sandboxed app counts as one however many connections it opens.
pub(super) const MAX_REGISTRATIONS_PER_APP: usize = 8;

pub(super) struct Published {
    pub(super) key: String,
    /// Who the per-app cap counts it under: a sandboxed registrant's app id, else its unique name.
    pub(super) app: String,
}

#[derive(Debug, PartialEq)]
pub(super) enum Admission {
    Known,
    New,
    TotalFull,
    AppFull,
}

pub(super) fn admit(published: &[Published], key: &str, app: &str) -> Admission {
    if published.iter().any(|p| p.key == key) {
        return Admission::Known;
    }
    if published.len() >= MAX_REGISTRATIONS {
        return Admission::TotalFull;
    }
    if published.iter().filter(|p| p.app == app).count() >= MAX_REGISTRATIONS_PER_APP {
        return Admission::AppFull;
    }
    Admission::New
}

pub(super) struct Watcher {
    pub(super) items: Arc<Mutex<Vec<Published>>>,
    pub(super) registrations: async_channel::Sender<Wake>,
    pub(super) identities: Arc<Identities>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        let Some(sender) = hdr.sender().map(|s| s.as_str()) else {
            return;
        };
        let Some((bus, path)) = resolve_registration(service, Some(sender)) else {
            let head: String = service.chars().take(80).collect();
            log::warn!(
                "tray: ignoring item registration {head:?} ({} bytes) from {sender}",
                service.len()
            );
            return;
        };
        let key = format!("{bus}{path}");
        let app = match self.identities.of(conn, sender).await {
            AppIdentity::Sandboxed { app_id } => app_id,
            _ => sender.to_string(),
        };
        {
            let mut items = lock(&self.items);
            match admit(&items, &key, &app) {
                Admission::Known => {}
                Admission::New => items.push(Published {
                    key: key.clone(),
                    app,
                }),
                Admission::TotalFull => {
                    log::warn!("tray: refusing item {key}: {MAX_REGISTRATIONS} already registered");
                    return;
                }
                Admission::AppFull => {
                    log::warn!(
                        "tray: refusing item {key}: {app} already registered {MAX_REGISTRATIONS_PER_APP}"
                    );
                    return;
                }
            }
        }
        let _ = self
            .registrations
            .send(Wake::Registered { bus, path })
            .await;
        let _ = Self::status_notifier_item_registered(&emitter, &key).await;
    }

    async fn register_status_notifier_host(
        &self,
        _service: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        let _ = Self::status_notifier_host_registered(&emitter).await;
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        let items = lock(&self.items);
        items.iter().map(|p| p.key.clone()).collect()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub(super) async fn status_notifier_item_unregistered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}
