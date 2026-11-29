//! The box's Remember row. It may change a secret's flags only on a profile this user alone owns
//! (one `connection.permissions` entry naming them), which NetworkManager lets the user modify
//! without an administrator. Unchecking makes the secret NOT_SAVED; checking stores the typed
//! secret and makes it AGENT_OWNED. The profile's update carries no secret, so NetworkManager
//! keeps every other secret of the profile. Any other profile keeps its flags, and the row is
//! greyed with the profile's own state. A box asking several keys (WireGuard's) has one row, and
//! its flip writes every asked key's flags. The VPN box has none: the plugin's auth dialog picks
//! its rows, and their flags in `vpn.data` stay as the profile has them.

use std::collections::HashMap;

use reprise_network::rules;
use reprisekit::tr;
use zbus::{OwnedVariant, Variant};

use crate::need::Asked;
use crate::wireguard::{self, Field};

/// Why the row is greyed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Greyed {
    /// The profile isn't this user's alone, so its flags stay.
    Shared,
    /// The secret would be kept in the keyring, and no Secret Service runs.
    NoKeyring,
    /// A SIM PIN of a profile that names no SIM (`gsm.sim-id`), which is never kept.
    NoSim,
}

/// The row as the box opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub checked: bool,
    pub greyed: Option<Greyed>,
}

/// What follows a Connect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The typed secret goes into the keyring.
    pub store: bool,
    /// The flags the profile's update writes.
    pub flags: Option<u32>,
}

/// Whether `permissions` hold one entry, and it names `user`. NetworkManager reads `user:<name>`
/// back as `user:<name>:`.
pub fn owned_by(permissions: &[String], user: &str) -> bool {
    let [only] = permissions else {
        return false;
    };
    let name = only
        .strip_prefix("user:")
        .and_then(|rest| rest.split(':').next());
    !user.is_empty() && name == Some(user)
}

/// Whether the row for a secret with `flags` depends on the keyring: it keeps the secret there,
/// or checking would.
pub fn in_keyring(flags: u32) -> bool {
    flags == rules::AGENT_OWNED || flags & rules::NOT_SAVED != 0
}

/// The flags one row stands for, for the box's secrets with `flags`: NOT_SAVED when any is never
/// saved, else AGENT_OWNED when any is kept, else the first's.
pub fn shown(flags: &[u32]) -> u32 {
    let find = |p: &dyn Fn(u32) -> bool| flags.iter().copied().find(|f| p(*f));
    find(&|f| f & rules::NOT_SAVED != 0)
        .or_else(|| find(&|f| f == rules::AGENT_OWNED))
        .or(flags.first().copied())
        .unwrap_or(0)
}

/// The row for a secret with `flags` on a profile this user alone owns or not, with a Secret
/// Service running or not.
pub fn row(flags: u32, owned: bool, keyring: bool) -> Row {
    let kept = flags & rules::NOT_SAVED == 0;
    let (checked, greyed) = if in_keyring(flags) && !keyring {
        (false, Some(Greyed::NoKeyring))
    } else if !owned {
        (kept, Some(Greyed::Shared))
    } else {
        (kept, None)
    };
    Row { checked, greyed }
}

/// The plan for a secret with `flags` answered with Remember at `remember` in `row`.
pub fn plan(flags: u32, row: Row, remember: bool) -> Plan {
    let flipped = row.greyed.is_none() && remember != row.checked;
    let new = match (flipped, remember) {
        (false, _) => None,
        (true, true) => Some(rules::AGENT_OWNED),
        (true, false) => Some(rules::NOT_SAVED),
    };
    let kept = new.unwrap_or(flags) == rules::AGENT_OWNED;
    Plan {
        store: kept && matches!(row.greyed, None | Some(Greyed::Shared)),
        flags: new,
    }
}

/// The `$what` of the row's messages in a box asking `fields` keys ([`PASSWORD`] in the Wi-Fi
/// box).
pub fn keys(fields: usize) -> &'static str {
    if fields == 1 { "key" } else { "keys" }
}

pub const PASSWORD: &str = "password";

/// The note under a greyed row; `what` is [`PASSWORD`] or [`keys`].
pub fn note(greyed: Greyed, what: &str) -> String {
    match greyed {
        Greyed::Shared => tr!("netagent-shared", what = what),
        Greyed::NoKeyring => tr!("netagent-no-keyring", what = what),
        Greyed::NoSim => tr!("netagent-no-sim"),
    }
}

/// A profile as `GetSettings` returns it and `Update2` takes it.
pub type Profile = HashMap<String, HashMap<String, OwnedVariant>>;

type Peer = HashMap<String, OwnedVariant>;

fn peers(group: &HashMap<String, OwnedVariant>) -> Option<Vec<Peer>> {
    Vec::<Peer>::try_from(group.get(wireguard::PEERS)?.clone()).ok()
}

fn public_key(peer: &Peer) -> Option<String> {
    String::try_from(peer.get("public-key")?.clone()).ok()
}

/// `profile` with the flags of each `asked` secret in `setting` set to `flags` and no value for
/// it. NetworkManager merges the profile's secrets back only into an update that carries none.
/// A peer's flags sit in its entry of `peers`, found by public key; the update replaces the list
/// whole, so every other peer goes back as read, and None when the list can't be read.
pub fn updated(mut profile: Profile, setting: &str, asked: &Asked, flags: u32) -> Option<Profile> {
    let group = profile.entry(setting.to_owned()).or_default();
    let fields = match asked {
        Asked::One(secret) => {
            group.insert(secret.flags_key().to_owned(), OwnedVariant::from(flags));
            group.remove(secret.key());
            return Some(profile);
        }
        Asked::WireGuard(fields) => fields,
        // The VPN box has no Remember row: the plugin's flags in `vpn.data` stay.
        Asked::Vpn(_) => return None,
    };
    let mut publics = Vec::new();
    for field in fields {
        match field {
            Field::Private => {
                group.insert(
                    wireguard::PRIVATE_FLAGS.to_owned(),
                    OwnedVariant::from(flags),
                );
                group.remove(wireguard::PRIVATE);
            }
            Field::Preshared(public) => publics.push(public.as_str()),
        }
    }
    if publics.is_empty() {
        return Some(profile);
    }
    let mut list = peers(group)?;
    for peer in &mut list {
        if public_key(peer).is_some_and(|p| publics.contains(&p.as_str())) {
            peer.insert("preshared-key-flags".into(), OwnedVariant::from(flags));
            peer.remove("preshared-key");
        }
    }
    let list = OwnedVariant::try_from(Variant::from(list)).ok()?;
    group.insert(wireguard::PEERS.to_owned(), list);
    Some(profile)
}

/// The flags of each `asked` secret of `setting` in `profile`, in order; 0 when unset.
pub fn flags(profile: &Profile, setting: &str, asked: &Asked) -> Vec<u32> {
    let Some(group) = profile.get(setting) else {
        return asked.keys().iter().map(|_| 0).collect();
    };
    let uint = |g: &HashMap<String, OwnedVariant>, key: &str| {
        (g.get(key))
            .and_then(|f| u32::try_from(f).ok())
            .unwrap_or(0)
    };
    match asked {
        Asked::One(secret) => vec![uint(group, secret.flags_key())],
        Asked::Vpn(a) => {
            let data = (group.get("data"))
                .and_then(|v| HashMap::<String, String>::try_from(v.clone()).ok())
                .unwrap_or_default();
            let flags = |key: &str| {
                data.get(&format!("{key}-flags"))
                    .and_then(|f| f.parse().ok())
            };
            a.rows.iter().map(|r| flags(&r.key).unwrap_or(0)).collect()
        }
        Asked::WireGuard(fields) => {
            let list = peers(group).unwrap_or_default();
            (fields.iter())
                .map(|field| match field {
                    Field::Private => uint(group, wireguard::PRIVATE_FLAGS),
                    Field::Preshared(public) => (list.iter())
                        .find(|p| public_key(p).as_deref() == Some(public))
                        .map_or(0, |p| uint(p, "preshared-key-flags")),
                })
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::need::Secret;
    use rules::{AGENT_OWNED, NOT_SAVED};
    use zbus::Variant;

    const WIFI: &str = "802-11-wireless-security";

    #[test]
    fn the_profile_is_owned_only_by_its_one_user_entry() {
        let perms = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(owned_by(&perms(&["user:ann"]), "ann"), "as written");
        assert!(owned_by(&perms(&["user:ann:"]), "ann"), "as read back");
        assert!(!owned_by(&perms(&["user:anna:"]), "ann"));
        assert!(!owned_by(&perms(&["user:ann:", "user:bob:"]), "ann"));
        assert!(!owned_by(&perms(&[]), "ann"), "system-wide");
        assert!(!owned_by(&perms(&["ann"]), "ann"));
        assert!(!owned_by(&perms(&["user::"]), ""));
    }

    #[test]
    fn the_row_follows_the_flags_ownership_and_keyring() {
        let on = |checked| Row {
            checked,
            greyed: None,
        };
        let greyed = |checked, why| Row {
            checked,
            greyed: Some(why),
        };
        // (flags, owned, keyring) -> row
        let table = [
            ((AGENT_OWNED, true, true), on(true)),
            ((NOT_SAVED, true, true), on(false)),
            ((0, true, true), on(true)),
            ((0, true, false), on(true)),
            ((AGENT_OWNED, true, false), greyed(false, Greyed::NoKeyring)),
            ((NOT_SAVED, true, false), greyed(false, Greyed::NoKeyring)),
            ((AGENT_OWNED, false, true), greyed(true, Greyed::Shared)),
            ((NOT_SAVED, false, true), greyed(false, Greyed::Shared)),
            ((0, false, true), greyed(true, Greyed::Shared)),
            ((0, false, false), greyed(true, Greyed::Shared)),
            (
                (AGENT_OWNED, false, false),
                greyed(false, Greyed::NoKeyring),
            ),
        ];
        for ((flags, owned, keyring), want) in table {
            assert_eq!(
                row(flags, owned, keyring),
                want,
                "flags {flags} owned {owned} keyring {keyring}"
            );
        }
    }

    #[test]
    fn a_flip_writes_new_flags_and_only_an_agent_owned_secret_is_stored() {
        let plan_of = |flags, owned, keyring, remember| {
            let r = row(flags, owned, keyring);
            let p = plan(flags, r, remember);
            (p.store, p.flags)
        };
        // (flags, owned, keyring, remember) -> (store, new flags)
        let table = [
            ((AGENT_OWNED, true, true, true), (true, None)),
            ((AGENT_OWNED, true, true, false), (false, Some(NOT_SAVED))),
            ((NOT_SAVED, true, true, true), (true, Some(AGENT_OWNED))),
            ((NOT_SAVED, true, true, false), (false, None)),
            ((0, true, true, true), (false, None)),
            ((0, true, true, false), (false, Some(NOT_SAVED))),
            ((AGENT_OWNED, false, true, true), (true, None)),
            ((NOT_SAVED, false, true, false), (false, None)),
            ((AGENT_OWNED, true, false, false), (false, None)),
            ((NOT_SAVED, true, false, false), (false, None)),
        ];
        for ((flags, owned, keyring, remember), want) in table {
            assert_eq!(
                plan_of(flags, owned, keyring, remember),
                want,
                "flags {flags} owned {owned} keyring {keyring} remember {remember}"
            );
        }
    }

    fn profile() -> Profile {
        let group = HashMap::from([
            (
                "key-mgmt".to_owned(),
                OwnedVariant::try_from(Variant::from("wpa-psk")).unwrap(),
            ),
            ("psk-flags".to_owned(), OwnedVariant::from(NOT_SAVED)),
        ]);
        HashMap::from([(WIFI.to_owned(), group)])
    }

    #[test]
    fn an_update_writes_the_flags_and_carries_no_secret() {
        for flags in [AGENT_OWNED, NOT_SAVED] {
            let mut had = profile();
            let psk = OwnedVariant::try_from(Variant::from("old")).unwrap();
            had.get_mut(WIFI).unwrap().insert("psk".into(), psk);
            let mut want = profile();
            want.get_mut(WIFI)
                .unwrap()
                .insert("psk-flags".into(), OwnedVariant::from(flags));
            assert_eq!(
                updated(had, WIFI, &Asked::One(Secret::Psk), flags).unwrap(),
                want,
                "flags {flags}"
            );
        }

        let wep = Secret::Wep {
            index: 2,
            kind: crate::need::WepKind::Key,
        };
        let on = updated(profile(), WIFI, &Asked::One(wep), AGENT_OWNED).unwrap();
        assert_eq!(
            u32::try_from(&on[WIFI]["wep-key-flags"]).unwrap(),
            AGENT_OWNED
        );
        assert!(!on[WIFI].contains_key("wep-key2"));
    }

    const PEER_A: &str = "xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=";
    const PEER_B: &str = "HIgo9xNzJMWLKASShiTqIybxZ0U3wGLiUeJ1PKf8ykw=";

    fn variant(v: Variant<'_>) -> OwnedVariant {
        OwnedVariant::try_from(v).unwrap()
    }

    fn peer(public: &str, flags: u32) -> Peer {
        HashMap::from([
            ("public-key".to_owned(), variant(Variant::from(public))),
            (
                "endpoint".to_owned(),
                variant(Variant::from("192.0.2.1:51820")),
            ),
            ("preshared-key-flags".to_owned(), OwnedVariant::from(flags)),
        ])
    }

    #[test]
    fn a_wireguard_update_flips_the_private_key_and_each_asked_peer_alone() {
        let wg = wireguard::SETTING;
        let group = HashMap::from([
            (
                "private-key-flags".to_owned(),
                OwnedVariant::from(NOT_SAVED),
            ),
            (
                "peers".to_owned(),
                variant(Variant::from(vec![
                    peer(PEER_A, NOT_SAVED),
                    peer(PEER_B, 0),
                ])),
            ),
        ]);
        let had = HashMap::from([(wg.to_owned(), group)]);
        let asked = Asked::WireGuard(vec![Field::Private, Field::Preshared(PEER_A.into())]);
        assert_eq!(flags(&had, wg, &asked), [NOT_SAVED, NOT_SAVED]);
        let on = updated(had, wg, &asked, AGENT_OWNED).unwrap();
        assert_eq!(flags(&on, wg, &asked), [AGENT_OWNED, AGENT_OWNED]);
        let list = peers(&on[wg]).unwrap();
        assert_eq!(list.len(), 2, "every peer goes back");
        assert_eq!(list[1], peer(PEER_B, 0), "the peer not asked is as read");
        assert!(list[0].contains_key("endpoint"));
    }

    #[test]
    fn a_peer_list_that_does_not_convert_refuses_the_update() {
        let wg = wireguard::SETTING;
        let group = HashMap::from([("peers".to_owned(), variant(Variant::from("peers")))]);
        let had = HashMap::from([(wg.to_owned(), group)]);
        let asked = Asked::WireGuard(vec![Field::Private, Field::Preshared(PEER_A.into())]);
        assert_eq!(updated(had.clone(), wg, &asked, AGENT_OWNED), None);
        let private = Asked::WireGuard(vec![Field::Private]);
        let on = updated(had, wg, &private, AGENT_OWNED).expect("no peer is asked");
        assert_eq!(
            on[wg]["peers"],
            variant(Variant::from("peers")),
            "peers as read"
        );
    }
}
