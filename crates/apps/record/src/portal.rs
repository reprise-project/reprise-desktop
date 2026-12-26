//! The ScreenCast portal session the recording reads the screen from. Reprise's portal starts
//! the recorder's session without a dialog and casts every screen (docs/security.md).

use reprisebus::portal::{self, CreateResults, Ignored, Options, PORTAL, PORTAL_PATH};
use reprisekit::tr;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::time::Duration;
use zbus::zvariant::{DeserializeDict, DynamicType, Type, Variant};
use zbus::{Connection, OwnedObjectPath};

const SCREENCAST: &str = "org.freedesktop.portal.ScreenCast";

const MONITOR: u32 = 1;
const CURSOR_EMBEDDED: u32 = 2;
/// How long a request may go unanswered: no dialog is expected, so a silent portal is stuck.
const ANSWER: Duration = Duration::from_secs(30);

/// Dropping it closes the session.
pub struct Cast {
    conn: Connection,
    session: OwnedObjectPath,
    pub screens: Vec<Screen>,
}

/// A cast screen: its PipeWire node, the output it shows and its logical size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub node: u32,
    pub output: Option<String>,
    pub size: (i32, i32),
}

impl Cast {
    /// A session casting every screen with the pointer drawn in.
    pub fn start() -> Result<Cast, String> {
        let conn = zbus::block_on(Connection::session());
        let conn = conn.map_err(|e| format!("no session bus: {e}"))?;
        let token = portal::token();
        let created: CreateResults = request(&conn, "CreateSession", |mut options| {
            options.insert("session_handle_token", Variant::from(token));
            (options,)
        })?;
        let session = created.session_handle.ok_or("CreateSession: no session")?;
        let session = OwnedObjectPath::try_from(session).map_err(|e| e.to_string())?;
        let mut cast = Cast { conn, session, screens: Vec::new() };
        let _: Ignored = request(&cast.conn, "SelectSources", |mut options| {
            options.insert("types", Variant::from(MONITOR));
            options.insert("multiple", Variant::from(true));
            options.insert("cursor_mode", Variant::from(CURSOR_EMBEDDED));
            (&cast.session, options)
        })?;
        let started: StartResults =
            request(&cast.conn, "Start", |options| (&cast.session, "", options))?;
        cast.screens = screens(started.streams.unwrap_or_default());
        Ok(cast)
    }

    pub fn screen(&self, name: &str) -> Option<&Screen> {
        self.screens.iter().find(|s| s.output.as_deref() == Some(name))
    }

    pub fn pipewire(&self) -> Result<OwnedFd, String> {
        let reply = zbus::block_on(self.conn.call_method(
            Some(PORTAL),
            PORTAL_PATH,
            Some(SCREENCAST),
            "OpenPipeWireRemote",
            &(&self.session, HashMap::<&str, Variant>::new()),
        ))
        .map_err(|e| format!("OpenPipeWireRemote: {e}"))?;
        let fd: zbus::OwnedFd =
            (reply.body().deserialize()).map_err(|e| format!("OpenPipeWireRemote: {e}"))?;
        Ok(fd.into())
    }
}

fn screens(streams: Vec<(u32, StreamProps)>) -> Vec<Screen> {
    (streams.into_iter())
        .map(|(node, s)| Screen { node, output: s.mapping_id, size: s.size.unwrap_or_default() })
        .collect()
}

#[derive(DeserializeDict, Type)]
#[zvariant(signature = "a{sv}")]
struct StartResults {
    streams: Option<Vec<(u32, StreamProps)>>,
}

#[derive(DeserializeDict, Type)]
#[zvariant(signature = "a{sv}")]
struct StreamProps {
    size: Option<(i32, i32)>,
    mapping_id: Option<String>,
}

/// Calls ScreenCast's `method` with the body `body` builds around the request's options, and waits
/// up to [`ANSWER`] for the portal's Response.
fn request<B, R>(
    conn: &Connection,
    method: &str,
    body: impl FnOnce(Options) -> B,
) -> Result<R, String>
where
    B: Serialize + DynamicType,
    R: DeserializeOwned + Type,
{
    zbus::block_on(async {
        match portal::request(conn, SCREENCAST, method, Some(ANSWER), body).await {
            // A portal whose start failed has no owner either, as in the first second of a session.
            Err(portal::Error::Bus(e)) if reprisebus::error::no_service(&e) => {
                Err(match reprisebus::startable(conn, PORTAL).await {
                    true => tr!("portal-not-started"),
                    false => tr!("no-portal"),
                })
            }
            answer => answer.map_err(|e| format!("{method}: {e}")),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus;

    #[test]
    fn a_portal_that_did_not_start_is_not_called_missing() {
        let dir = tempfile::tempdir().unwrap();
        let service = format!("[D-BUS Service]\nName={PORTAL}\nExec=/bin/false\n");
        std::fs::write(dir.path().join(format!("{PORTAL}.service")), service).unwrap();
        for (bus, said) in [
            (testbus::bus_with_no_services(), tr!("no-portal")),
            (testbus::bus_with_services_in(dir.path()), tr!("portal-not-started")),
        ] {
            let conn = zbus::block_on(testbus::connect(&bus.1));
            let asked = request::<_, Ignored>(&conn, "Start", |options| (options,));
            assert_eq!(asked.map(drop), Err(said));
        }
    }
}
