//! The ScreenCast portal session the recording reads the screen from. Reprise's portal starts
//! the recorder's session without a dialog and casts every screen, or alone the window the person
//! picked (docs/security.md).

use reprisebus::portal::{self, ANSWER, CreateResults, Ignored, Options, PORTAL, PORTAL_PATH};
use reprisekit::tr;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::time::Duration;
use zbus::connection::Builder;
use zbus::zvariant::{DeserializeDict, DynamicType, Type, Variant};
use zbus::{Connection, OwnedObjectPath};

const SCREENCAST: &str = "org.freedesktop.portal.ScreenCast";

const MONITOR: u32 = 1;
const CURSOR_EMBEDDED: u32 = 2;

/// Dropping it closes the session.
pub struct Cast {
    conn: Connection,
    session: OwnedObjectPath,
    pub screens: Vec<Screen>,
}

/// What is cast: its PipeWire node, the output it shows (None for a window) and its logical size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub node: u32,
    pub output: Option<String>,
    pub size: (i32, i32),
}

impl Cast {
    /// A session with the pointer drawn in. A call of its portal may take `answer`.
    pub fn start(bus: Builder<'_>, answer: Duration) -> Result<Cast, String> {
        let conn = zbus::block_on(portal::connect(bus, answer));
        let conn = conn.map_err(|e| unshared("session bus", e))?;
        let token = portal::token();
        let created: CreateResults = request(&conn, "CreateSession", |mut options| {
            options.insert("session_handle_token", Variant::from(token));
            (options,)
        })?;
        let session = OwnedObjectPath::try_from(created.session_handle.unwrap_or_default())
            .map_err(|e| unshared("CreateSession", e))?;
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
        .map_err(|e| unshared("OpenPipeWireRemote", e))?;
        let fd: zbus::OwnedFd =
            (reply.body().deserialize()).map_err(|e| unshared("OpenPipeWireRemote", e))?;
        Ok(fd.into())
    }
}

/// The person's words for `e`, met in `call`; `e` itself goes to the log.
fn unshared(call: &str, e: impl std::fmt::Display) -> String {
    log::warn!("{call}: {e}");
    tr!("portal-refused")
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
            answer => answer.map_err(|e| unshared(method, e)),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus;

    /// A portal with no backend that casts screens.
    struct NoScreens;

    #[zbus::interface(name = "org.freedesktop.portal.Settings")]
    impl NoScreens {}

    /// It answers no call.
    struct Hung;

    #[zbus::interface(name = "org.freedesktop.portal.ScreenCast")]
    impl Hung {
        async fn create_session(&self, _options: Ignored) -> OwnedObjectPath {
            std::future::pending().await
        }
    }

    #[test]
    fn a_portal_that_shares_nothing_is_told_in_words_and_missing_only_when_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let service = format!("[D-BUS Service]\nName={PORTAL}\nExec=/bin/false\n");
        std::fs::write(dir.path().join(format!("{PORTAL}.service")), service).unwrap();
        for (bus, portal, said) in [
            (testbus::bus_with_no_services(), None, tr!("no-portal")),
            (testbus::bus_with_services_in(dir.path()), None, tr!("portal-not-started")),
            (testbus::bus_with_no_services(), Some(false), tr!("portal-refused")),
            (testbus::bus_with_no_services(), Some(true), tr!("portal-refused")),
        ] {
            let conn = zbus::block_on(testbus::connect(&bus.1));
            if let Some(hung) = portal {
                zbus::block_on(async {
                    match hung {
                        true => testbus::serve(&conn, PORTAL_PATH, Hung).await,
                        false => testbus::serve(&conn, PORTAL_PATH, NoScreens).await,
                    }
                    conn.request_name(PORTAL).await.unwrap();
                });
            }
            let answer = if portal == Some(true) { Duration::from_millis(200) } else { ANSWER };
            let asked = Cast::start(Builder::address(bus.1.as_str()), answer);
            assert_eq!(asked.map(drop), Err(said));
        }
    }
}
