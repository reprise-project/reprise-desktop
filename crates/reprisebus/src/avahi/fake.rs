//! Test support: avahi-daemon's Server on a [`crate::testbus`] bus, whose browsers announce a set
//! list of services and then say AllForNow.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use zbus::{Connection, OwnedObjectPath};

use super::{BROWSER, DEST, IPV4, Resolved};

/// A service the fake announces, and the IPv4 address and port it resolves to; `None` for one
/// whose resolve never answers. A resolve not asked for IPv4 gives a link-local IPv6 address.
pub struct Announced {
    pub kind: &'static str,
    pub name: String,
    pub at: Option<(&'static str, u16)>,
}

pub struct Daemon {
    services: Vec<Announced>,
    made: AtomicUsize,
}

impl Daemon {
    /// Serves on `conn` as avahi-daemon, announcing `services` in their order.
    pub async fn serve(conn: &Connection, services: Vec<Announced>) {
        let made = AtomicUsize::new(0);
        crate::testbus::serve(conn, "/", Daemon { services, made }).await;
        conn.request_name(DEST).await.unwrap();
    }
}

#[zbus::interface(name = "org.freedesktop.Avahi.Server")]
impl Daemon {
    #[allow(clippy::too_many_arguments)]
    fn service_browser_new(
        &self,
        _iface: i32,
        _proto: i32,
        kind: String,
        _domain: String,
        _flags: u32,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> OwnedObjectPath {
        let n = self.made.fetch_add(1, Relaxed);
        let path = OwnedObjectPath::try_from(format!("/browser/{n}")).unwrap();
        let dest = hdr.sender().unwrap().to_string();
        let names: Vec<String> = (self.services.iter())
            .filter(|s| s.kind == kind)
            .map(|s| s.name.clone())
            .collect();
        let (conn, at) = (conn.clone(), path.clone());
        std::thread::spawn(move || {
            zbus::block_on(async move {
                for name in names {
                    let body = (1i32, 0i32, name, kind.as_str(), "local", 0u32);
                    let _ = conn
                        .emit_signal(Some(dest.as_str()), &at, BROWSER, "ItemNew", &body)
                        .await;
                }
                let _ = conn
                    .emit_signal(Some(dest.as_str()), &at, BROWSER, "AllForNow", &())
                    .await;
            })
        });
        path
    }

    #[allow(clippy::too_many_arguments)]
    async fn resolve_service(
        &self,
        iface: i32,
        proto: i32,
        name: String,
        kind: String,
        domain: String,
        aproto: i32,
        _flags: u32,
    ) -> Resolved {
        let at = (self.services.iter())
            .find(|s| s.kind == kind && s.name == name)
            .and_then(|s| s.at);
        let Some((address, port)) = at else {
            return std::future::pending().await;
        };
        let host = format!("{}.local", name.to_lowercase());
        let address = if aproto == IPV4 {
            address.to_string()
        } else {
            "fe80::1".to_string()
        };
        let (txt, flags) = (Vec::new(), 0);
        (
            iface, proto, name, kind, domain, host, 0, address, port, txt, flags,
        )
    }
}
