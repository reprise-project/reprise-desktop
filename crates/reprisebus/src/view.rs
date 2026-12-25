//! The compositor's view of its session on the session bus, under one [`name`] per logind session:
//! whether someone sees the desktop (the seat's outputs or a remote client) and whether that view's
//! lock is up. logind can't tell: a remote desktop session in the background is inactive, and lock
//! mode sets `LockedHint` while the remote side works unlocked.

use crate::bounded;

pub const PATH: &str = "/reprise/View";
pub const INTERFACE: &str = "reprise.View";
/// The bus name namespace every session's [`name`] is in.
pub const NAMESPACE: &str = "reprise.view";

/// What the compositor publishes: properties `Viewed` and `Locked`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub viewed: bool,
    pub locked: bool,
}

impl View {
    pub fn seen_unlocked(&self) -> bool {
        self.viewed && !self.locked
    }
}

/// The session bus name of the compositor serving logind session `session`. None for an id with a
/// byte other than a letter or digit, which logind never gives.
pub fn name(session: &str) -> Option<String> {
    crate::polkit::session_id(session).then(|| format!("{NAMESPACE}.session{session}"))
}

/// The unique name holding view name `name`, when that connection is process `pid`'s, the
/// compositor's. Calls to the view name itself would reach whoever holds it.
pub async fn owner(conn: &zbus::Connection, name: &str, pid: u32) -> Result<String, String> {
    let owner =
        (crate::name_owner(conn, name).await).ok_or_else(|| format!("{name} has no owner"))?;
    match crate::peer::is_process(conn, &owner, pid).await {
        Ok(true) => Ok(owner),
        Ok(false) => Err(format!("{name}'s owner {owner} is not the compositor")),
        Err(e) => Err(format!("the process behind {name}'s owner {owner}: {e}")),
    }
}

/// How long a keyring prompt's slot waits for the prompter's window, at most: the bus may have to
/// start the prompter first.
pub const KEYRING_GRANT: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a call waits for the compositor, which answers from its main loop. Past it, an arm's
/// prompt shows without the keyboard.
const CALL_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// Asks the compositor at unique name `name` ([`owner`]) to let the keyring's next prompt window
/// take the keyboard; returns the grant's serial. Only reprise-netagent may ask.
pub async fn arm_keyring_prompt(conn: &zbus::Connection, name: &str) -> zbus::Result<u64> {
    let call = conn.call_method(Some(name), PATH, Some(INTERFACE), "ArmKeyringPrompt", &());
    crate::within(CALL_WAIT, call).await?.body().deserialize()
}

/// Ends grant `serial` at the compositor's unique name `name`, once that prompt is over.
pub async fn disarm_keyring_prompt(
    conn: &zbus::Connection,
    name: &str,
    serial: u64,
) -> zbus::Result<()> {
    keyring_grant(conn, name, "DisarmKeyringPrompt", serial).await
}

/// Asks the compositor at unique name `name` to close grant `serial`'s prompt window after the
/// prompt was dismissed: the prompter leaves a dismissed prompt's window up.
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
    crate::within(CALL_WAIT, call).await.map(drop)
}

pub async fn read(conn: &zbus::Connection, owner: &str) -> Result<View, String> {
    let proxy = crate::uncached(conn, owner, PATH, INTERFACE).await.map_err(|e| e.to_string())?;
    let props = bounded::properties(&proxy).await.map_err(|e| e.to_string())?;
    let flag = |key: &str| {
        (props.get(key).and_then(bounded::Value::bool)).ok_or_else(|| format!("no {key}"))
    };
    Ok(View { viewed: flag("Viewed")?, locked: flag("Locked")? })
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
