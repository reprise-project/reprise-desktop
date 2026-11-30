//! The compositor's view of its session on the session bus, under one [`name`] per logind
//! session: whether someone sees the desktop (the seat's own outputs, or a remote client), and
//! whether that view's lock is up. logind can't tell: a remote desktop session in the background
//! is inactive, and lock mode sets `LockedHint` while the remote side works unlocked. The same
//! object takes reprise-netagent's [`arm_keyring_prompt`], [`disarm_keyring_prompt`] and
//! [`close_keyring_prompt`].

use crate::bounded;

pub const PATH: &str = "/reprise/View";
pub const INTERFACE: &str = "reprise.View";

/// What the compositor publishes: properties `Viewed` and `Locked`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub viewed: bool,
    pub locked: bool,
}

impl View {
    /// Whether a person sees the desktop unlocked.
    pub fn seen_unlocked(&self) -> bool {
        self.viewed && !self.locked
    }
}

/// The session bus name of the compositor serving logind session `session`. None for an id with a
/// byte other than a letter or digit, which logind never gives.
pub fn name(session: &str) -> Option<String> {
    crate::polkit::session_id(session).then(|| format!("reprise.view.session{session}"))
}

/// How long an arm or disarm waits for the compositor, which answers from its main loop.
const ARM_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// Asks the compositor holding view name `name` to let the keyring's next prompt window take the
/// keyboard; returns the grant's serial once armed. Only reprise-netagent may ask.
pub async fn arm_keyring_prompt(conn: &zbus::Connection, name: &str) -> zbus::Result<u64> {
    let call = conn.call_method(Some(name), PATH, Some(INTERFACE), "ArmKeyringPrompt", &());
    crate::within(ARM_WAIT, call).await?.body().deserialize()
}

/// Ends grant `serial` at view name `name`, once that prompt is over.
pub async fn disarm_keyring_prompt(
    conn: &zbus::Connection,
    name: &str,
    serial: u64,
) -> zbus::Result<()> {
    keyring_grant(conn, name, "DisarmKeyringPrompt", serial).await
}

/// Asks the compositor holding view name `name` to close the prompt window grant `serial` gave the
/// keyboard, after the prompt was dismissed: the prompter leaves a dismissed prompt's window up.
pub async fn close_keyring_prompt(
    conn: &zbus::Connection,
    name: &str,
    serial: u64,
) -> zbus::Result<()> {
    keyring_grant(conn, name, "CloseKeyringPrompt", serial).await
}

async fn keyring_grant(
    conn: &zbus::Connection,
    name: &str,
    method: &str,
    serial: u64,
) -> zbus::Result<()> {
    let body = (serial,);
    let call = conn.call_method(Some(name), PATH, Some(INTERFACE), method, &body);
    crate::within(ARM_WAIT, call).await.map(drop)
}

/// The [`View`] the connection `owner` serves, both properties read in one bounded `GetAll`.
pub async fn read(conn: &zbus::Connection, owner: &str) -> Result<View, String> {
    let proxy = bounded::proxy(conn, owner, PATH, INTERFACE)
        .await
        .map_err(|e| e.to_string())?;
    let props = bounded::properties(&proxy)
        .await
        .map_err(|e| e.to_string())?;
    let flag = |key: &str| {
        (props.get(key).and_then(bounded::Value::bool)).ok_or_else(|| format!("no {key}"))
    };
    Ok(View {
        viewed: flag("Viewed")?,
        locked: flag("Locked")?,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_session_has_its_own_name() {
        assert_eq!(super::name("3").as_deref(), Some("reprise.view.session3"));
        assert_eq!(super::name(""), None);
        assert_eq!(super::name("3.x"), None);
    }
}
