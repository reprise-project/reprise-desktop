//! `org.freedesktop.FileManager1`: another program's "Show in folder" and "Properties" for files.

use crate::instance::Handoff;
use crate::peer::HostOnly;
use std::sync::mpsc::{Receiver, Sender, channel};
use zbus::Connection;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::message::Header;

pub const NAME: &str = "org.freedesktop.FileManager1";
const PATH: &str = "/org/freedesktop/FileManager1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    /// `ShowFolders`: each URI is a folder to open.
    Folders,
    /// `ShowItems`: each URI's folder opens with it selected.
    Items,
    /// `ShowItemProperties`.
    ItemProperties,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub show: Show,
    pub uris: Vec<String>,
    /// The compositor's when the caller holds the keyboard (a browser sends none it would trust),
    /// else the call's `startup_id`.
    pub handoff: Handoff,
}

/// Owns [`NAME`] on the session bus. Each call arrives on the receiver, and `None` once the
/// connection has closed. Err when another process owns the name.
pub fn serve() -> zbus::Result<Receiver<Option<Request>>> {
    let conn = crate::session()?;
    let (tx, rx) = channel();
    let fm = FileManager { tx: tx.clone(), host_only: HostOnly::default() };
    crate::wait(conn.object_server().at(PATH, fm))?;
    match crate::wait(conn.request_name_with_flags(NAME, RequestNameFlags::DO_NOT_QUEUE))? {
        RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner => {
            tell_closed(conn, tx);
            Ok(rx)
        }
        _ => Err(zbus::Error::NameTaken),
    }
}

fn tell_closed(conn: Connection, tx: Sender<Option<Request>>) {
    crate::thread::start("filemanager1 closed", move || {
        crate::wait(conn.closed());
        let _ = tx.send(None);
    });
}

/// The portal does not say for which program it calls, but keeps its request open until our reply:
/// no token while one open request is of a program that is not in front.
async fn token_for(conn: &Connection, caller: &str) -> Option<String> {
    if crate::name_owner(conn, crate::portal::PORTAL).await.as_deref() != Some(caller) {
        return crate::tray::activation_for(conn, caller).await;
    }
    let programs = (crate::portal::requesters(conn, caller).await)
        .inspect_err(|e| log::info!("the portal's open requests: {e}"))
        .ok()?;
    let mut token = None;
    for program in programs {
        token = Some(crate::tray::activation_for(conn, &program).await?);
    }
    token
}

/// A sandboxed caller names paths inside its sandbox and is refused; xdg-desktop-portal's
/// `OpenDirectory` calls `ShowItems` for it with the host path.
struct FileManager {
    tx: Sender<Option<Request>>,
    host_only: HostOnly,
}

impl FileManager {
    async fn take(
        &self,
        conn: &Connection,
        header: &Header<'_>,
        show: Show,
        uris: Vec<String>,
        startup_id: String,
    ) -> zbus::fdo::Result<()> {
        self.host_only.check(conn, header).await?;
        let minted = match header.sender() {
            Some(caller) => token_for(conn, caller).await,
            None => None,
        };
        let handoff =
            Handoff { token: minted.or(crate::instance::usable_token(startup_id)), by_key: false };
        let _ = self.tx.send(Some(Request { show, uris, handoff }));
        Ok(())
    }
}

#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl FileManager {
    async fn show_folders(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
        uris: Vec<String>,
        startup_id: String,
    ) -> zbus::fdo::Result<()> {
        self.take(conn, &header, Show::Folders, uris, startup_id).await
    }

    async fn show_items(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
        uris: Vec<String>,
        startup_id: String,
    ) -> zbus::fdo::Result<()> {
        self.take(conn, &header, Show::Items, uris, startup_id).await
    }

    async fn show_item_properties(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
        uris: Vec<String>,
        startup_id: String,
    ) -> zbus::fdo::Result<()> {
        self.take(conn, &header, Show::ItemProperties, uris, startup_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reply to another peer's call, and the requests a [`FileManager`] reading processes under
    /// `proc` handed on.
    fn called(
        bus: &crate::peer::tests::Bus,
        proc: &std::path::Path,
        member: &str,
        uris: &[&str],
        startup_id: &str,
    ) -> (zbus::Result<()>, Vec<Request>) {
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (server, caller) = (connect(), connect());
        let (tx, rx) = channel();
        let fm = FileManager { tx, host_only: HostOnly::under(proc) };
        let to = server.unique_name().unwrap().to_string();
        let uris: Vec<String> = uris.iter().map(|u| u.to_string()).collect();
        let reply = zbus::block_on(async {
            crate::testbus::serve(&server, PATH, fm).await;
            caller
                .call_method(Some(to.as_str()), PATH, Some(NAME), member, &(uris, startup_id))
                .await
                .map(drop)
        });
        (reply, rx.try_iter().flatten().collect())
    }

    #[test]
    fn each_method_hands_its_uris_and_startup_id_on() {
        let bus = crate::peer::tests::bus();
        let host = std::path::Path::new("/proc");
        for (member, show) in [
            ("ShowFolders", Show::Folders),
            ("ShowItems", Show::Items),
            ("ShowItemProperties", Show::ItemProperties),
        ] {
            let (reply, requests) = called(&bus, host, member, &["file:///a", "file:///b"], "t-1");
            assert!(reply.is_ok(), "{member}: {reply:?}");
            assert_eq!(
                requests,
                [Request {
                    show,
                    uris: vec!["file:///a".into(), "file:///b".into()],
                    handoff: Handoff { token: Some("t-1".into()), by_key: false },
                }],
                "{member}"
            );
        }
        let (_, requests) = called(&bus, host, "ShowItems", &["file:///a"], "");
        assert_eq!(requests[0].handoff.token, None, "an empty startup_id carries no token");
        let (_, requests) = called(&bus, host, "ShowItems", &["file:///a"], &"a".repeat(5000));
        assert_eq!(
            requests[0].handoff.token, None,
            "a startup_id over the token limit carries no token"
        );
    }

    /// Mints for the bus peer `front` alone.
    struct Compositor {
        front: String,
    }

    #[zbus::interface(name = "org.reprise.Tray")]
    impl Compositor {
        fn activation_for(&self, caller: String) -> String {
            if caller == self.front { "minted".into() } else { String::new() }
        }
    }

    struct Open;

    #[zbus::interface(name = "org.freedesktop.portal.Request")]
    impl Open {}

    #[test]
    fn a_call_of_the_portal_gets_a_token_only_while_every_open_request_is_the_front_programs() {
        let bus = crate::testbus::bus_with_no_services();
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (tray, server, portal, front, other) =
            (connect(), connect(), connect(), connect(), connect());
        let name = |c: &Connection| c.unique_name().unwrap().to_string();
        let (tx, rx) = channel();
        let fm = FileManager { tx, host_only: HostOnly::under(std::path::Path::new("/proc")) };
        let request = |c: &Connection| {
            let path = crate::portal::request_path(&name(c), "t");
            path.trim_end_matches("/t").to_string()
        };
        let to = name(&server);
        let ask = || {
            let body = (vec!["file:///a"], "");
            let call = portal.call_method(Some(to.as_str()), PATH, Some(NAME), "ShowItems", &body);
            zbus::block_on(call).unwrap();
            rx.try_iter().flatten().next().unwrap().handoff.token
        };
        zbus::block_on(async {
            crate::testbus::serve(&tray, crate::tray::PATH, Compositor { front: name(&front) })
                .await;
            tray.request_name(crate::tray::NAME).await.unwrap();
            crate::testbus::serve(&server, PATH, fm).await;
            crate::testbus::serve(&portal, request(&front).as_str(), Open).await;
        });
        assert_eq!(ask(), None, "any other program with a front program's request open");
        zbus::block_on(portal.request_name(crate::portal::PORTAL)).unwrap();
        assert_eq!(ask().as_deref(), Some("minted"), "the front program alone");
        zbus::block_on(crate::testbus::serve(&portal, request(&other).as_str(), Open));
        assert_eq!(ask(), None, "another program too");
        zbus::block_on(portal.object_server().remove::<Open, _>(request(&front))).unwrap();
        assert_eq!(ask(), None, "another program alone");
    }

    #[test]
    fn a_closed_connection_is_told_to_the_receiver() {
        let (conn, peer) = crate::tests::pair();
        let (tx, rx) = channel();
        tell_closed(conn, tx);
        assert!(rx.try_recv().is_err(), "nothing while it is open");
        crate::wait(peer.close()).unwrap();
        let told = rx.recv_timeout(std::time::Duration::from_secs(60));
        assert_eq!(told, Ok(None));
    }

    #[test]
    fn a_sandboxed_peer_is_refused_every_method() {
        let bus = crate::peer::tests::bus();
        let sandboxed = crate::peer::tests::sandboxed_proc();
        for member in ["ShowFolders", "ShowItems", "ShowItemProperties"] {
            let (reply, requests) = called(&bus, sandboxed.path(), member, &["file:///a"], "");
            let refusal = reply.as_ref().err().and_then(crate::error::name);
            assert_eq!(
                refusal.as_deref(),
                Some("org.freedesktop.DBus.Error.AccessDenied"),
                "{member} answers AccessDenied"
            );
            assert_eq!(requests, [], "{member} hands nothing on");
        }
    }
}
