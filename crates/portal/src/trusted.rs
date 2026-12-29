//! RemoteDesktop sessions skip the dialog when the request comes from Reprise's installed remote
//! desktop server: its enabled user unit (enabling it is the consent) or reprise-login's hand-over.

use reprisebus::services;
use reprisefs::multicall::{is_installed_exe, runs_installed};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const APP_ID: &str = "org.reprise.RemoteDesktop";
pub const UNIT: &str = "app-org.reprise.RemoteDesktop.service";
/// The server reprise-login's hand-overs start; the frontend gives its requests no app id.
pub const HANDOVER_UNIT: &str = "reprise-rdp-handover.service";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnitFacts {
    pub file_state: String,
    pub active_state: String,
    /// 0 without a main process.
    pub main_pid: u32,
    /// The main process's executable; None without one.
    pub exe: Option<PathBuf>,
}

/// Whether RemoteDesktop.Start skips the dialog: `app_id` is [`APP_ID`] and `caller` (the request's
/// bus peer) is the main process of `unit`, enabled and active with the installed server.
pub fn trusted(app_id: &str, caller: Option<u32>, unit: Option<&UnitFacts>) -> bool {
    app_id == APP_ID && unit.is_some_and(|u| u.file_state == "enabled" && serves(caller, u))
}

/// Which server a RemoteDesktop.Start that skips the dialog comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    /// The user's own enabled server.
    Own,
    /// The server reprise-login's hand-overs start.
    HandOver,
}

/// Whether RemoteDesktop.Start from `caller` skips the dialog: [`trusted`] for the per-user
/// server `own`, or `caller` is the main process of the running hand-over server `handover`.
pub fn start_trusted(
    app_id: &str,
    caller: Option<u32>,
    own: Option<&UnitFacts>,
    handover: Option<&UnitFacts>,
) -> Option<Trust> {
    if trusted(app_id, caller, own) {
        return Some(Trust::Own);
    }
    handover.is_some_and(|u| serves(caller, u)).then_some(Trust::HandOver)
}

/// Whether `caller` is the main process of `unit`, active and running an installed server.
fn serves(caller: Option<u32>, unit: &UnitFacts) -> bool {
    if unit.main_pid == 0 || caller != Some(unit.main_pid) {
        return false;
    }
    let installed = (unit.exe.as_deref())
        .is_some_and(|exe| is_installed_exe(exe.as_os_str().as_bytes(), "reprise-rdp"));
    unit.active_state == "active" && installed
}

/// How long the compositor's grant for a recorder waits for that recorder's ScreenCast Start.
const GRANT_LIFE: Duration = Duration::from_secs(10);

/// What the compositor lets a recorder's session show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Granted {
    Screens,
    /// The one toplevel with this identifier.
    Window(String),
}

/// The recorders the compositor started for a recording the user asked for, by pid, each good for
/// one ScreenCast Start within [`GRANT_LIFE`].
#[derive(Debug, Default)]
pub struct Grants(Vec<(u32, Granted, Instant)>);

impl Grants {
    pub fn grant(&mut self, pid: u32, granted: Granted, now: Instant) {
        self.0.retain(|&(_, _, at)| now.duration_since(at) < GRANT_LIFE);
        self.0.push((pid, granted, now));
    }

    /// Use up a fresh grant for `pid`.
    pub fn take(&mut self, pid: u32, now: Instant) -> Option<Granted> {
        self.0.retain(|&(_, _, at)| now.duration_since(at) < GRANT_LIFE);
        let i = self.0.iter().position(|&(p, ..)| p == pid)?;
        Some(self.0.remove(i).1)
    }
}

/// Whether process `caller` runs the installed screen recorder, whose ScreenCast Start skips the
/// dialog when the compositor granted it.
pub fn runs_recorder(caller: u32) -> bool {
    i32::try_from(caller).is_ok_and(|pid| runs_installed(pid, "reprise-record"))
}

/// The unique bus name that made the session at `session_handle`, named by the frontend as
/// `/org/freedesktop/portal/desktop/session/SENDER/TOKEN`: SENDER without `:`, every `.` as `_`.
pub fn session_sender(session_handle: &str) -> Option<String> {
    sender_under(session_handle, "/org/freedesktop/portal/desktop/session/")
}

/// The unique bus name that made the request at `handle`, named the same way under `request/`.
pub fn request_sender(handle: &str) -> Option<String> {
    sender_under(handle, "/org/freedesktop/portal/desktop/request/")
}

/// Whose share of a limit a call with request `handle` takes: the app's, or the connection's for a
/// program without an app id.
pub fn share_of(app_id: &str, handle: &str) -> String {
    match app_id {
        "" => request_sender(handle).unwrap_or_default(),
        id => id.to_owned(),
    }
}

fn sender_under(handle: &str, prefix: &str) -> Option<String> {
    let (sender, token) = handle.strip_prefix(prefix)?.split_once('/')?;
    let unique = !sender.is_empty() && sender.bytes().all(|b| b.is_ascii_digit() || b == b'_');
    (unique && !token.is_empty()).then(|| format!(":{}", sender.replace('_', ".")))
}

/// The pid behind the connection that made the session at `session_handle`; None when it has
/// gone or the bus does not answer.
pub async fn session_caller(conn: &zbus::Connection, session_handle: &str) -> Option<u32> {
    pid_of(conn, &session_sender(session_handle)?).await
}

/// The pid behind the connection that owns `name`; None when it has gone or the bus does not
/// answer.
pub async fn pid_of(conn: &zbus::Connection, name: &str) -> Option<u32> {
    let pid = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetConnectionUnixProcessID",
            &(name,),
        )
        .await
        .and_then(|reply| reply.body().deserialize::<u32>());
    match pid {
        Ok(pid) => Some(pid),
        Err(e) => {
            log::info!("{name}: no pid: {e}");
            None
        }
    }
}

/// `unit` as the user manager on `conn` sees it; None when it is not loaded or the manager
/// does not answer.
pub async fn unit_facts(conn: &zbus::Connection, unit: &str) -> Option<UnitFacts> {
    match read_unit(conn, unit).await {
        Ok(facts) => Some(facts),
        Err(e) => {
            log::info!("{unit}: {e}");
            None
        }
    }
}

async fn read_unit(conn: &zbus::Connection, unit: &str) -> zbus::Result<UnitFacts> {
    let path = services::unit(conn, "GetUnit", unit).await?;
    let unit =
        reprisebus::uncached(conn, services::DEST, path.as_str(), "org.freedesktop.systemd1.Unit")
            .await?;
    let service = reprisebus::uncached(
        conn,
        services::DEST,
        path.as_str(),
        "org.freedesktop.systemd1.Service",
    )
    .await?;
    let pid: u32 = service.get_property("MainPID").await?;
    Ok(UnitFacts {
        file_state: unit.get_property("UnitFileState").await?,
        active_state: unit.get_property("ActiveState").await?,
        main_pid: pid,
        exe: (pid != 0).then(|| std::fs::read_link(format!("/proc/{pid}/exe")).ok()).flatten(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recorder_grant_is_used_once_and_only_while_fresh() {
        let t0 = Instant::now();
        let mut g = Grants::default();
        let window = Granted::Window("w1".into());
        assert_eq!(g.take(7, t0), None, "no grant: the dialog asks");
        g.grant(7, window.clone(), t0);
        assert_eq!(g.take(8, t0), None, "another process");
        assert_eq!(g.take(7, t0 + Duration::from_secs(1)), Some(window));
        assert_eq!(g.take(7, t0 + Duration::from_secs(2)), None, "used up");
        g.grant(7, Granted::Screens, t0);
        assert_eq!(g.take(7, t0 + GRANT_LIFE), None, "expired");
    }

    const SERVER: u32 = 4242;

    fn running(exe: &str) -> UnitFacts {
        UnitFacts {
            file_state: "enabled".into(),
            active_state: "active".into(),
            main_pid: SERVER,
            exe: Some(exe.into()),
        }
    }

    #[test]
    fn the_sender_is_read_from_the_session_handle() {
        let s = |h| session_sender(h);
        assert_eq!(
            s("/org/freedesktop/portal/desktop/session/1_42/reprise_rdp1"),
            Some(":1.42".into())
        );
        assert_eq!(
            s("/org/freedesktop/portal/desktop/session/1_42/token/u7"),
            Some(":1.42".into()),
            "a token taken twice gets a suffix"
        );
        assert_eq!(
            request_sender("/org/freedesktop/portal/desktop/request/1_42/t"),
            Some(":1.42".into())
        );
        for bad in [
            "/org/freedesktop/portal/desktop/request/1_42/token",
            "/org/freedesktop/portal/desktop/session/1_42",
            "/org/freedesktop/portal/desktop/session//token",
            "/org/freedesktop/portal/desktop/session/x_1/token",
            "/org/example/session/1_42/token",
        ] {
            assert_eq!(s(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_the_enabled_running_installed_server_is_trusted() {
        let (server, up) = (Some(SERVER), running("/usr/bin/reprise-rdp"));
        let file = |state: &str| UnitFacts { file_state: state.into(), ..up.clone() };
        let active = |state: &str| UnitFacts { active_state: state.into(), ..up.clone() };
        for (app, caller, unit, want) in [
            (APP_ID, server, up.clone(), true),
            (APP_ID, server, running("/usr/local/bin/reprise-rdp"), true),
            // An upgrade replaced the running file.
            (APP_ID, server, running("/usr/bin/reprise-rdp (deleted)"), true),
            // A sandbox's bus proxy or any other process.
            (APP_ID, Some(SERVER + 1), up.clone(), false),
            (APP_ID, Some(0), up.clone(), false),
            (APP_ID, None, up.clone(), false),
            (APP_ID, Some(0), UnitFacts { main_pid: 0, ..up.clone() }, false),
            (APP_ID, server, file("disabled"), false),
            (APP_ID, server, file("masked"), false),
            (APP_ID, server, file("static"), false),
            (APP_ID, server, file("enabled-runtime"), false),
            (APP_ID, server, active("inactive"), false),
            (APP_ID, server, active("activating"), false),
            (APP_ID, server, active("deactivating"), false),
            (APP_ID, server, active("failed"), false),
            (APP_ID, server, UnitFacts { exe: None, ..up.clone() }, false),
            (APP_ID, server, running("/home/x/reprise-rdp"), false),
            (APP_ID, server, running("/usr/bin/reprise-rdp-old"), false),
            (APP_ID, server, running("/usr/bin/sh"), false),
            (APP_ID, server, running("/usr/bin/../../home/x/reprise-rdp"), false),
            ("org.example.Remote", server, up.clone(), false),
            ("", server, up.clone(), false),
            ("org.reprise.RemoteDesktop.Other", server, up.clone(), false),
        ] {
            assert_eq!(trusted(app, caller, Some(&unit)), want, "{app:?}, {caller:?}, {unit:?}");
        }
        assert!(!trusted(APP_ID, server, None));
    }

    fn handover(exe: &str) -> UnitFacts {
        UnitFacts { file_state: "static".into(), ..running(exe) }
    }

    #[test]
    fn the_hand_over_server_is_trusted_without_an_app_id() {
        let unit = handover("/usr/bin/reprise-rdp");
        let hand_over = Some(Trust::HandOver);
        assert_eq!(start_trusted("", Some(SERVER), None, Some(&unit)), hand_over);
        assert_eq!(start_trusted("", Some(SERVER + 1), None, Some(&unit)), None);
        assert_eq!(start_trusted("", None, None, Some(&unit)), None);
        for state in ["inactive", "failed"] {
            let stopped =
                UnitFacts { active_state: state.into(), ..handover("/usr/bin/reprise-rdp") };
            assert_eq!(start_trusted("", Some(SERVER), None, Some(&stopped)), None, "{state}");
        }
        let other = handover("/home/x/reprise-rdp");
        assert_eq!(start_trusted("", Some(SERVER), None, Some(&other)), None);
        assert_eq!(start_trusted("", Some(SERVER), None, None), None);
    }

    #[test]
    fn the_per_user_server_still_needs_its_app_id_beside_the_hand_over_unit() {
        let own = running("/usr/bin/reprise-rdp");
        assert_eq!(start_trusted(APP_ID, Some(SERVER), Some(&own), None), Some(Trust::Own));
        assert_eq!(start_trusted("", Some(SERVER), Some(&own), None), None);
    }
}
