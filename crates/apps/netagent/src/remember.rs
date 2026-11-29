//! The box's Remember row. It may change a secret's flags only on a profile this user alone owns
//! (one `connection.permissions` entry naming them), which NetworkManager lets the user modify
//! without an administrator. Unchecking makes the secret NOT_SAVED; checking stores the typed
//! secret and makes it AGENT_OWNED. The profile's update carries no secret, so NetworkManager
//! keeps every other secret of the profile. Any other profile keeps its flags, and the row is
//! greyed with the profile's own state.

use std::collections::HashMap;

use reprise_network::rules;
use reprisekit::tr;
use zbus::OwnedVariant;

use crate::need::Secret;

/// Why the row is greyed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Greyed {
    /// The profile isn't this user's alone, so its flags stay.
    Shared,
    /// The secret would be kept in the keyring, and no Secret Service runs.
    NoKeyring,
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
        store: kept && row.greyed != Some(Greyed::NoKeyring),
        flags: new,
    }
}

/// The note under a greyed row.
pub fn note(greyed: Greyed) -> String {
    match greyed {
        Greyed::Shared => tr!("netagent-shared"),
        Greyed::NoKeyring => tr!("netagent-no-keyring"),
    }
}

/// A profile as `GetSettings` returns it and `Update2` takes it.
pub type Profile = HashMap<String, HashMap<String, OwnedVariant>>;

/// `profile` with `secret`'s flags in `setting` set to `flags` and no value for it.
/// NetworkManager merges the profile's secrets back only into an update that carries none.
pub fn updated(mut profile: Profile, setting: &str, secret: Secret, flags: u32) -> Profile {
    let group = profile.entry(setting.to_owned()).or_default();
    group.insert(secret.flags_key().to_owned(), OwnedVariant::from(flags));
    group.remove(secret.key());
    profile
}

#[cfg(test)]
mod tests {
    use super::*;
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
                updated(had, WIFI, Secret::Psk, flags),
                want,
                "flags {flags}"
            );
        }

        let wep = Secret::Wep {
            index: 2,
            kind: crate::need::WepKind::Key,
        };
        let on = updated(profile(), WIFI, wep, AGENT_OWNED);
        assert_eq!(
            u32::try_from(&on[WIFI]["wep-key-flags"]).unwrap(),
            AGENT_OWNED
        );
        assert!(!on[WIFI].contains_key("wep-key2"));
    }
}
