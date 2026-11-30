//! NetworkManager's rules on keys and secret flags, the attributes of the keyring items holding
//! them, and how a Wi-Fi network is named, shared with reprise-netagent.

/// A secret's `*-flags` bit: a secret agent keeps it.
pub const AGENT_OWNED: u32 = 0x1;
/// A secret's `*-flags` bit: nobody keeps it, so it is asked on every connect.
pub const NOT_SAVED: u32 = 0x2;
/// A secret's `*-flags` bit: the connection works without it.
pub const NOT_REQUIRED: u32 = 0x4;
/// Either bit leaves the secret to a secret agent.
pub const AGENT_FLAGS: u32 = AGENT_OWNED | NOT_SAVED;

/// The keyring items that hold a profile's agent-owned secrets: their `xdg:schema`, and the
/// attributes naming the profile's uuid and each secret's setting and key.
pub const KEYRING_SCHEMA: &str = "org.freedesktop.NetworkManager.Connection";
pub const KEYRING_XDG_SCHEMA: &str = "xdg:schema";
pub const KEYRING_UUID: &str = "connection-uuid";
pub const KEYRING_SETTING: &str = "setting-name";
pub const KEYRING_KEY: &str = "setting-key";

/// The most keys reprise-netagent's box asks at once; a request wanting more is handed on.
pub const BOX_KEYS_MAX: usize = 6;

/// A `GetSecrets` flag: the agent may ask the user.
pub const ALLOW_INTERACTION: u32 = 0x1;
/// A `GetSecrets` flag: the secret NetworkManager has was refused, so a stored one is skipped.
pub const REQUEST_NEW: u32 = 0x2;
/// A `GetSecrets` flag: the activation was started by a user, not by autoconnect.
pub const USER_REQUESTED: u32 = 0x4;
/// A `GetSecrets` flag: WPS push-button pairing is running beside the request.
pub const WPS_PBC_ACTIVE: u32 = 0x8;

/// The shortest and longest WPA-PSK passphrase in bytes, the unit NetworkManager checks `psk` in.
const PASSPHRASE: std::ops::RangeInclusive<usize> = 8..=63;

/// Whether NetworkManager takes `key` as a `wpa-psk` key: a passphrase, or 64 hex digits, which
/// is a raw PSK.
pub fn psk_valid(key: &str) -> bool {
    let n = key.len();
    PASSPHRASE.contains(&n) || (n == 64 && key.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// Whether NetworkManager takes `key` as an `sae` password.
pub fn sae_valid(key: &str) -> bool {
    !key.is_empty()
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

pub use crate::wg::decode_key as wireguard_key;

/// How a Wi-Fi network is named to the user: its SSID, and the profile `id` with it when the
/// two differ.
pub fn network_name(ssid: &str, id: &str) -> String {
    if id.is_empty() || id == ssid {
        ssid.to_owned()
    } else {
        reprisekit::tr!("nm-network-profile", ssid = ssid, profile = id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_psk_is_8_to_63_bytes_or_64_hex_digits() {
        assert!(!psk_valid("1234567"));
        assert!(psk_valid("12345678"));
        assert!(psk_valid(&"x".repeat(63)));
        assert!(!psk_valid(&"x".repeat(64)));
        assert!(psk_valid(
            &"aB0".repeat(21).chars().chain(['f']).collect::<String>()
        ));
        assert!(!psk_valid(&"a".repeat(65)));
        assert!(psk_valid("ééééé"), "five two-byte characters are ten bytes");
    }

    #[test]
    fn a_network_is_named_by_its_ssid_and_a_profile_name_that_differs() {
        assert_eq!(network_name("Home", "Home"), "Home");
        assert_eq!(network_name("Home", ""), "Home");
        assert_eq!(network_name("i20ap", "i20-ask"), "i20ap (i20-ask)");
    }

    #[test]
    fn an_sae_password_is_any_nonempty_text() {
        assert!(!sae_valid(""));
        assert!(sae_valid("x"));
    }
}
