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

/// `wep-key-type` of a WEP key typed as hex digits or printable characters.
pub const WEP_KEY: u32 = 1;
/// `wep-key-type` of a WEP passphrase, which NetworkManager hashes into the key.
pub const WEP_PASSPHRASE: u32 = 2;

/// Whether NetworkManager takes `key` as a WEP key of `wep-key-type` `kind`: [`WEP_KEY`] is 5 or
/// 13 printable ASCII characters or 10 or 26 hex digits, [`WEP_PASSPHRASE`] 1 to 64 bytes, and
/// any other kind (0, unset) either.
pub fn wep_valid(key: &str, kind: u32) -> bool {
    let as_key = match key.len() {
        5 | 13 => key.bytes().all(|c| c.is_ascii_graphic() || c == b' '),
        10 | 26 => key.bytes().all(|c| c.is_ascii_hexdigit()),
        _ => false,
    };
    let as_passphrase = (1..=64).contains(&key.len());
    match kind {
        WEP_KEY => as_key,
        WEP_PASSPHRASE => as_passphrase,
        _ => as_key || as_passphrase,
    }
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
    fn a_wep_key_is_checked_by_its_type() {
        let key = |k: &str| wep_valid(k, WEP_KEY);
        assert!(key("abcde"));
        assert!(key("abc e"), "a space is printable");
        assert!(key("abcdefghijklm"));
        assert!(key("0123456789"));
        assert!(key(&"aF".repeat(13)));
        assert!(!key("abcd"));
        assert!(!key("abcdefghij"), "ten characters are hex digits only");
        assert!(!key("ééa"), "five bytes that are not five characters");
        assert!(!key("abc\u{7f}e"), "no control character");
        assert!(!key(&"x".repeat(26)));
        let passphrase = |k: &str| wep_valid(k, WEP_PASSPHRASE);
        assert!(passphrase("x"));
        assert!(passphrase(&"x".repeat(64)));
        assert!(!passphrase(""));
        assert!(!passphrase(&"x".repeat(65)));
        assert!(wep_valid("abcdefgh", 0), "an unset type takes a passphrase");
        assert!(wep_valid("0123456789", 0));
        assert!(!wep_valid("", 0));
    }

    #[test]
    fn an_sae_password_is_any_nonempty_text() {
        assert!(!sae_valid(""));
        assert!(sae_valid("x"));
    }
}
