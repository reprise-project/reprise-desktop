//! The compositor's view of its session on the session bus, under one [`name`] per logind
//! session: whether someone sees the desktop (the seat's own outputs, or a remote client), and
//! whether that view's lock is up. logind can't tell: a remote desktop session in the background
//! is inactive, and lock mode sets `LockedHint` while the remote side works unlocked.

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
