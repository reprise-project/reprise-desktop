//! reprise-netagent, NetworkManager's secret agent for one logind session, and its object on the
//! session bus: a program `Expect`s a connection on its own session's agent before it activates
//! it, so the box for that connection opens in that session and takes the focus.

use std::time::Duration;

pub const PATH: &str = "/reprise/netagent/Expectations";
pub const INTERFACE: &str = "reprise.netagent.Expectations";
/// What every session's [`name`] starts with.
pub const PREFIX: &str = "reprise.netagent.session";
/// How long [`expect`] waits for the agent.
const EXPECT_LIMIT: Duration = Duration::from_secs(1);

/// The session bus name of the reprise-netagent serving logind session `session`, which is also
/// its agent identifier with NetworkManager. None for an id with a byte other than a letter or
/// digit, which logind never gives.
pub fn name(session: &str) -> Option<String> {
    crate::polkit::session_id(session).then(|| format!("{PREFIX}{session}"))
}

/// The logind session whose agent serves the programs of the compositor with pid `compositor`:
/// the one its cgroup puts it in, whose screen the boxes open on, else this process's
/// `XDG_SESSION_ID` ([`served_session`]).
pub fn session(compositor: Option<u32>) -> String {
    let cgroup = compositor
        .and_then(|pid| std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok())
        .unwrap_or_default();
    let xdg = std::env::var("XDG_SESSION_ID").unwrap_or_default();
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

/// Tells the agent of logind session `session` ([`session`]) that the connection `uuid` is about
/// to be activated by the user; whether the agent can open a box for it in this session (false
/// while the session is locked or inactive, or before logind has answered). Waits at most a
/// second; with no agent there is nothing to tell.
pub async fn expect(session: &str, uuid: &str) -> Result<bool, String> {
    let agent = name(session).ok_or("no logind session")?;
    let conn = crate::session().map_err(|e| e.to_string())?;
    let call = async {
        // A sandboxed program may own the name ahead of the agent, which then waits in its queue.
        let Some(owner) = host_owner(&conn, &agent).await? else {
            return Err(zbus::Error::Failure(format!(
                "{agent} has no owner outside a sandbox"
            )));
        };
        let body = (uuid,);
        let to = Some(owner.as_str());
        let reply = conn.call_method(to, PATH, Some(INTERFACE), "Expect", &body);
        reply.await?.body().deserialize::<bool>()
    };
    crate::within(EXPECT_LIMIT, call)
        .await
        .map_err(|e| e.to_string())
}

/// Whether the agent of logind session `session` ([`session`]) runs, outside a sandbox, within a
/// second.
pub async fn running(session: &str) -> bool {
    let Some(agent) = name(session) else {
        return false;
    };
    let Ok(conn) = crate::session() else {
        return false;
    };
    crate::within(EXPECT_LIMIT, host_owner(&conn, &agent))
        .await
        .is_ok_and(|owner| owner.is_some())
}

/// Asks the agent of logind session `session` to unlock the keyring through its prompt, which
/// takes the keyboard as the agent's own prompts do, when the network items in it are all locked;
/// whether none stays locked, None when the session has no agent. Waits as long as the prompt may
/// ([`crate::secrets::PROMPT_WAIT`]).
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

/// The first unique name in agent name `name`'s queue, its owner first, that runs outside a
/// sandbox, as [`crate::polkit::host_owner`] finds it.
pub async fn host_owner(conn: &zbus::Connection, name: &str) -> zbus::Result<Option<String>> {
    host_owner_judged(conn, name, &crate::peer::HostOnly::default()).await
}

/// [`host_owner`], its peers judged by `judge`.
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
    }

    #[test]
    fn each_session_has_its_own_name() {
        assert_eq!(
            super::name("3").as_deref(),
            Some("reprise.netagent.session3")
        );
        assert_eq!(
            super::name("c2").as_deref(),
            Some("reprise.netagent.sessionc2")
        );
        assert_eq!(super::name(""), None);
        assert_eq!(super::name("3.x"), None);
    }
}
