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

/// Tells the agent of this process's session (`XDG_SESSION_ID`) that the connection `uuid` is
/// about to be activated by the user; whether the agent can open a box for it in this session
/// (false while the session is locked or inactive, or before logind has answered). Waits at most a
/// second; with no agent there is nothing to tell.
pub async fn expect(uuid: &str) -> Result<bool, String> {
    let session = std::env::var("XDG_SESSION_ID").unwrap_or_default();
    let agent = name(&session).ok_or("no logind session")?;
    let conn = crate::session().map_err(|e| e.to_string())?;
    let body = (uuid,);
    let call = conn.call_method(Some(agent.as_str()), PATH, Some(INTERFACE), "Expect", &body);
    crate::within(EXPECT_LIMIT, call)
        .await
        .and_then(|m| m.body().deserialize::<bool>())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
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
