//! The bus object of reprise-netagent, NetworkManager's secret agent for one logind session. A
//! program `Expect`s a connection there before activating it, so the box opens in its own session
//! with the focus, and tells every session's agent which values it typed ([`typed`]).

use std::time::Duration;

pub const PATH: &str = "/reprise/netagent/Expectations";
pub const INTERFACE: &str = "reprise.netagent.Expectations";
pub const PREFIX: &str = "reprise.netagent.session";
const EXPECT_LIMIT: Duration = Duration::from_secs(1);

/// The bus name of logind session `session`'s agent, also its agent identifier with NetworkManager.
/// None for an id that is not alphanumeric, which logind never gives.
pub fn name(session: &str) -> Option<String> {
    crate::polkit::session_id(session).then(|| format!("{PREFIX}{session}"))
}

/// The logind session whose agent serves programs of the compositor with pid `compositor`, else of
/// this process: the one its cgroup puts it in, else its `XDG_SESSION_ID` ([`served_session`]).
pub fn session(compositor: Option<u32>) -> String {
    let pid = compositor.unwrap_or_else(std::process::id);
    let cgroup = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap_or_default();
    let xdg = crate::pidfd::started_with(pid, "XDG_SESSION_ID").unwrap_or_default();
    served_session(&cgroup, &xdg)
}

/// The session the compositor's `cgroup` listing names, else `xdg`. A process started outside the
/// session (a user unit, a shell over ssh) has another `XDG_SESSION_ID`, or none.
pub fn served_session(cgroup: &str, xdg: &str) -> String {
    match crate::logind::session_of_cgroup(cgroup) {
        Some(own) => own.to_owned(),
        None => xdg.to_owned(),
    }
}

/// Tells session `session`'s agent that the user is about to activate connection `uuid`. Returns
/// whether it can open a box for it here: not while the session is locked or inactive, or before
/// logind has answered. Waits at most a second.
pub async fn expect(session: &str, uuid: &str) -> Result<bool, String> {
    let agent = name(session).ok_or("no logind session")?;
    let conn = crate::session().map_err(|e| e.to_string())?;
    let call = async {
        // A sandboxed program may own the name ahead of the agent, which then waits in its queue.
        let Some(owner) = host_owner(&conn, &agent).await? else {
            return Err(zbus::Error::Failure(format!("{agent} has no owner outside a sandbox")));
        };
        let body = (uuid,);
        let to = Some(owner.as_str());
        let reply = conn.call_method(to, PATH, Some(INTERFACE), "Expect", &body);
        reply.await?.body().deserialize::<bool>()
    };
    crate::within(EXPECT_LIMIT, call).await.map_err(|e| e.to_string())
}

/// The most agents [`typed`] tells: one per session of the user.
const AGENTS_MAX: usize = 16;

/// The digest [`typed`] names a key by: the SHA-256, in hex, of the connection `uuid`, the
/// `setting`, the `key` and the `value` typed for it, each after its length.
pub fn typed_digest(uuid: &str, setting: &str, key: &str, value: &str) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    for part in [uuid, setting, key, value] {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn is_typed_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Tells the agents of all the user's sessions that the coming update of connection `uuid` carries
/// the values of `digests` the user typed, so a profile others may change keeps them in the
/// keyring; NetworkManager may hand the save to any agent. An agent that can't be told is skipped.
pub async fn typed(uuid: &str, digests: &[String]) -> Result<(), String> {
    let conn = crate::session().map_err(|e| e.to_string())?;
    let call = async {
        let names = zbus::fdo::DBusProxy::new(&conn).await?.list_names().await?;
        let agents = (names.iter().map(|n| n.as_str()))
            .filter(|n| n.strip_prefix(PREFIX).and_then(name).as_deref() == Some(*n))
            .take(AGENTS_MAX);
        for agent in agents {
            let Some(owner) = host_owner(&conn, agent).await? else {
                continue;
            };
            let body = (uuid, digests);
            let to = Some(owner.as_str());
            let told = conn.call_method(to, PATH, Some(INTERFACE), "Typed", &body);
            if let Err(e) = told.await {
                log::info!("{agent} not told of the values typed for {uuid}: {e}");
            }
        }
        Ok(())
    };
    crate::within(EXPECT_LIMIT, call).await.map_err(|e: zbus::Error| e.to_string())
}

/// Whether session `session`'s agent runs outside a sandbox; asks for a second at most.
pub async fn running(session: &str) -> bool {
    let Some(agent) = name(session) else {
        return false;
    };
    let Ok(conn) = crate::session() else {
        return false;
    };
    crate::within(EXPECT_LIMIT, host_owner(&conn, &agent)).await.is_ok_and(|owner| owner.is_some())
}

/// Asks session `session`'s agent to unlock the keyring through its prompt when every network item
/// in it is locked. Whether none stays locked; None when the session has no agent. Waits up to
/// [`crate::secrets::PROMPT_WAIT`].
pub async fn unlock_keyring(session: &str) -> Result<Option<bool>, String> {
    let agent = name(session).ok_or("no logind session")?;
    let conn = crate::session().map_err(|e| e.to_string())?;
    let call = async {
        let owner = match host_owner(&conn, &agent).await {
            Ok(Some(owner)) => owner,
            Ok(None) => return Ok(None),
            Err(e) if crate::error::name(&e).is_some_and(|n| n.ends_with(".NameHasNoOwner")) => {
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let p = zbus::Proxy::new(&conn, owner, PATH, INTERFACE).await?;
        let flags = zbus::proxy::MethodFlags::empty();
        let reply = p.call_with_flags::<_, _, bool>("UnlockKeyring", flags, &());
        Ok(Some(reply.await?.unwrap_or(false)))
    };
    let limit = crate::secrets::PROMPT_WAIT + Duration::from_secs(5);
    crate::within(limit, call).await.map_err(|e| e.to_string())
}

/// The first peer in `name`'s queue, its owner first, that runs outside a sandbox.
pub async fn host_owner(conn: &zbus::Connection, name: &str) -> zbus::Result<Option<String>> {
    host_owner_judged(conn, name, &crate::peer::HostOnly::default()).await
}

pub async fn host_owner_judged(
    conn: &zbus::Connection,
    name: &str,
    judge: &crate::peer::HostOnly,
) -> zbus::Result<Option<String>> {
    let dbus = zbus::fdo::DBusProxy::new(conn).await?;
    let name = zbus::names::WellKnownName::try_from(name)?;
    for peer in dbus.list_queued_owners(name).await? {
        if !judge.sandboxed(conn, peer.as_str()).await {
            return Ok(Some(peer.to_string()));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::{is_typed_digest, typed_digest};

    #[test]
    fn a_typed_digest_binds_the_value_and_keeps_its_parts_apart() {
        let d = typed_digest("u-1", "802-11-wireless-security", "psk", "hunter22");
        assert!(is_typed_digest(&d));
        assert_ne!(d, typed_digest("u-1", "802-11-wireless-security", "psk", "hunter23"));
        assert_ne!(d, typed_digest("u-2", "802-11-wireless-security", "psk", "hunter22"));
        assert_ne!(typed_digest("ab", "c", "k", "v"), typed_digest("a", "bc", "k", "v"));
        assert!(!is_typed_digest(&d.to_uppercase()));
        assert!(!is_typed_digest(&d[1..]));
    }

    #[test]
    fn the_agent_is_the_compositors_sessions() {
        let scope = "0::/user.slice/user-1000.slice/session-4.scope\n";
        let unit = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/x.service\n";
        assert_eq!(
            super::served_session(scope, "198"),
            "4",
            "not the ssh session a program was started from"
        );
        assert_eq!(super::served_session(scope, ""), "4");
        assert_eq!(
            super::served_session(unit, "4"),
            "4",
            "XDG_SESSION_ID when the compositor's is unknown"
        );
        assert_eq!(super::served_session("", ""), "");
        // It shares the test's cgroup, so only its environment tells it apart.
        let mut compositor = std::process::Command::new("sleep");
        let mut compositor = compositor.arg("60").env("XDG_SESSION_ID", "41").spawn().unwrap();
        let pid = compositor.id();
        let started = || crate::pidfd::started_with(pid, "XDG_SESSION_ID").is_some();
        crate::testbus::until("the kernel shows its environment", started);
        let session = super::session(Some(pid));
        compositor.kill().and_then(|()| compositor.wait()).unwrap();
        assert_eq!(session, super::served_session(&crate::logind::own_cgroup(), "41"));
    }

    #[test]
    fn each_session_has_its_own_name() {
        assert_eq!(super::name("3").as_deref(), Some("reprise.netagent.session3"));
        assert_eq!(super::name("c2").as_deref(), Some("reprise.netagent.sessionc2"));
        assert_eq!(super::name(""), None);
        assert_eq!(super::name("3.x"), None);
    }
}
