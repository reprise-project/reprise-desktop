//! The portals' permission store on the session bus: the answers the portals keep per app,
//! read and revoked by Reprise Settings and written by reprise-portal's remembered prompts.

use std::collections::HashMap;

use zbus::{OwnedVariant, Variant};

const NAME: &str = "org.freedesktop.impl.portal.PermissionStore";
const PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";
const INTERFACE: &str = "org.freedesktop.impl.portal.PermissionStore";
/// What the store answers for a table or id it has never written.
const NOT_FOUND: &str = "org.freedesktop.portal.Error.NotFound";
/// What reprise-portal answers where it could not forget.
const FAILED: &str = "org.freedesktop.DBus.Error.Failed";

/// The programs `table` holds an answer for under `id`, by app id, each with its stored
/// values. Sorted by app id; empty when the store has never written the table or id.
pub fn answers(table: &str, id: &str) -> zbus::Result<Vec<(String, Vec<String>)>> {
    let conn = crate::session()?;
    let reply =
        crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), "Lookup", &(table, id)));
    let reply = match reply {
        Err(e) if crate::error::name(&e).is_some_and(|n| n == NOT_FOUND) => {
            return Ok(Vec::new());
        }
        r => r?,
    };
    let (perms, _): (HashMap<String, Vec<String>>, OwnedVariant) = reply.body().deserialize()?;
    let mut out: Vec<_> = perms.into_iter().collect();
    out.sort();
    Ok(out)
}

/// Beside the devices in the mask of a remembered RemoteDesktop grant (`app:kept:id:remote-desktop:mask`,
/// written by reprise-portal): the app's sessions may answer permission prompts.
pub const GRANT_PROMPTS: u32 = 1 << 9;

/// Whether `data`, that of a `remote-desktop` entry, holds a grant with [`GRANT_PROMPTS`].
pub fn answers_prompts(data: &Variant<'_>) -> bool {
    let grant = match data {
        Variant::Variant(inner) => return answers_prompts(inner),
        Variant::Str(s) => s.as_str(),
        Variant::Structure(s) => return s.fields().last().is_some_and(answers_prompts),
        _ => return false,
    };
    let mask = (grant.split_once(":remote-desktop:"))
        .and_then(|(_, rest)| rest.split(';').next()?.parse::<u32>().ok());
    mask.is_some_and(|m| m & GRANT_PROMPTS != 0)
}

/// An entry of a table: its id, each program it holds a permission for with the values, and
/// the entry's data.
pub struct Entry {
    pub id: String,
    pub apps: HashMap<String, Vec<String>>,
    pub data: OwnedVariant,
}

/// Every entry of `table` in the store on `conn`; empty when the store has never written the
/// table. An entry deleted between the listing and its lookup is left out; any other failure is
/// the whole's.
pub async fn entries(conn: &zbus::Connection, table: &str) -> zbus::Result<Vec<Entry>> {
    let listed = conn
        .call_method(Some(NAME), PATH, Some(INTERFACE), "List", &(table,))
        .await;
    let ids: Vec<String> = match listed {
        Err(e) if crate::error::name(&e).is_some_and(|n| n == NOT_FOUND) => {
            return Ok(Vec::new());
        }
        r => r?.body().deserialize()?,
    };
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let found = conn
            .call_method(Some(NAME), PATH, Some(INTERFACE), "Lookup", &(table, &id))
            .await;
        let found = match found {
            Err(e) if crate::error::name(&e).is_some_and(|n| n == NOT_FOUND) => continue,
            r => r?,
        };
        let (apps, data) = found.body().deserialize()?;
        out.push(Entry { id, apps, data });
    }
    Ok(out)
}

/// Call `changed` once the store is followed and then at each change in it, for as long as the
/// session bus lasts. Blocking.
pub fn follow(mut changed: impl FnMut()) -> zbus::Result<()> {
    use futures_util::StreamExt;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(INTERFACE)
        .path(PATH)
        .member("Changed")
        .build()?;
    let conn = crate::session()?;
    crate::wait(async {
        let mut signals = crate::required_signals(&conn, NAME, vec![rule.into()]).await?;
        changed();
        while signals.next().await.is_some() {
            changed();
        }
        Ok(())
    })
}

/// Drop `app`'s answer under `table` and `id`, if the store still has it: the portal asks it again
/// next time.
pub fn forget(table: &str, id: &str, app: &str) -> zbus::Result<()> {
    let dropped = crate::wait(crate::session()?.call_method(
        Some(NAME),
        PATH,
        Some(INTERFACE),
        "DeletePermission",
        &(table, id, app),
    ));
    match dropped {
        Err(e) if crate::error::name(&e).is_some_and(|n| n == NOT_FOUND) => Ok(()),
        r => r.map(drop),
    }
}

/// Have reprise-portal forget what `app` was allowed under `table`, `screencast` or
/// `remote-desktop`: every token of its own goes and one written back restores nothing. Returns
/// whether a session of the app goes on now, None where the portal can't be asked.
pub fn forget_grants(table: &str, app: &str) -> zbus::Result<Option<bool>> {
    let asked = crate::wait(crate::session()?.call_method(
        Some("org.freedesktop.impl.portal.desktop.reprise"),
        "/org/freedesktop/portal/desktop",
        Some("org.reprise.Grants"),
        "Forget",
        &(table, app),
    ));
    match asked {
        Err(e) if crate::error::name(&e).is_none_or(|n| n != FAILED) => {
            log::warn!("reprise-portal forgets nothing: {e}");
            Ok(None)
        }
        r => r?.body().deserialize().map(Some),
    }
}

/// `app_id`'s permission in entry `id` of `table`; None when the store holds none.
pub fn app_permission(table: &str, id: &str, app_id: &str) -> zbus::Result<Option<Vec<String>>> {
    let conn = crate::session()?;
    let reply =
        crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), "Lookup", &(table, id)));
    let reply = match reply {
        Err(e) if crate::error::name(&e).is_some_and(|n| n == NOT_FOUND) => return Ok(None),
        r => r?,
    };
    let (mut perms, _): (HashMap<String, Vec<String>>, OwnedVariant) =
        reply.body().deserialize()?;
    Ok(perms.remove(app_id))
}

/// Store `perms` as `app_id`'s permission in entry `id` of `table`, creating both if missing.
pub fn set_app_permission(table: &str, id: &str, app_id: &str, perms: &[&str]) -> zbus::Result<()> {
    crate::wait(crate::session()?.call_method(
        Some(NAME),
        PATH,
        Some(INTERFACE),
        "SetPermission",
        &(table, true, id, app_id, perms),
    ))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_remote_desktop_grant_with_the_bit_answers_prompts() {
        let data = |grant: &str| {
            let inner = Variant::from(grant.to_string()).try_to_owned().unwrap();
            let token = Variant::from(("reprise".to_string(), 3u32, inner));
            Variant::Variant(Box::new(token))
        };
        let desk = "org.example.Desk";
        assert!(answers_prompts(&data(&format!(
            "{desk}:remote-desktop:515"
        ))));
        let screen = format!("{desk}:remote-desktop:771;output:DP-1");
        assert!(answers_prompts(&data(&screen)));
        for grant in [
            "remote-desktop:259",
            "remote-desktop:3;512",
            "remote-desktop:x",
            "512",
        ] {
            let grant = format!("{desk}:{grant}");
            assert!(!answers_prompts(&data(&grant)), "{grant}");
        }
        assert!(!answers_prompts(&Variant::U32(512)));
    }
}
