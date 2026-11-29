//! Which secret a request asks for, ported from NetworkManager's need-secrets for each method.
//!
//! The method's secret is wanted when its value fails the method's rule, under REQUEST_NEW
//! (the value NetworkManager tried was refused), and when its flags are NOT_SAVED. A request
//! that may ask the user asks the method's secret even when that set comes out empty: NetworkManager
//! calls only when it lacks one, and it strips system secrets from the dict for an agent that may
//! not modify the profile. NOT_REQUIRED is never asked.

use reprise_network::rules;

use crate::dict::Settings;

pub const WIRELESS_SECURITY: &str = "802-11-wireless-security";

/// How a WEP key is typed (`wep-key-type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WepKind {
    /// Not said: either form below.
    Unknown,
    /// 10 or 26 hex digits, or 5 or 13 printable ASCII characters.
    Key,
    /// 1 to 64 bytes, hashed into the key.
    Passphrase,
}

impl WepKind {
    fn of(n: u32) -> WepKind {
        match n {
            1 => WepKind::Key,
            2 => WepKind::Passphrase,
            _ => WepKind::Unknown,
        }
    }

    /// Whether NetworkManager takes `key` as a WEP key of this kind.
    pub fn valid(self, key: &str) -> bool {
        let n = key.len();
        match self {
            WepKind::Unknown => WepKind::Key.valid(key) || WepKind::Passphrase.valid(key),
            WepKind::Key => match n {
                10 | 26 => key.bytes().all(|c| c.is_ascii_hexdigit()),
                5 | 13 => key.bytes().all(|c| c.is_ascii_graphic() || c == b' '),
                _ => false,
            },
            WepKind::Passphrase => (1..=64).contains(&n),
        }
    }
}

/// A secret the box asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Secret {
    /// A `wpa-psk` key.
    Psk,
    /// An `sae` password.
    Sae,
    /// The WEP key at `wep-tx-keyidx` (0 to 3).
    Wep { index: u8, kind: WepKind },
    /// A LEAP password.
    Leap,
}

impl Secret {
    /// Whether NetworkManager takes `key` for this secret.
    pub fn valid(self, key: &str) -> bool {
        match self {
            Secret::Psk => rules::psk_valid(key),
            Secret::Sae => rules::sae_valid(key),
            Secret::Wep { kind, .. } => kind.valid(key),
            Secret::Leap => !key.is_empty(),
        }
    }

    /// The key of the secret in the setting, which the reply carries.
    pub fn key(self) -> &'static str {
        match self {
            Secret::Psk | Secret::Sae => "psk",
            Secret::Wep { index, .. } => {
                ["wep-key0", "wep-key1", "wep-key2", "wep-key3"][index as usize]
            }
            Secret::Leap => "leap-password",
        }
    }

    /// The key of the secret's flags.
    pub fn flags_key(self) -> &'static str {
        match self {
            Secret::Psk | Secret::Sae => "psk-flags",
            Secret::Wep { .. } => "wep-key-flags",
            Secret::Leap => "leap-password-flags",
        }
    }
}

/// The secret `s`'s wireless security method uses; None for one this agent doesn't ask for
/// (802.1X, OWE, an out-of-range WEP index).
fn method(s: &Settings) -> Option<Secret> {
    let text = |key| s.text(WIRELESS_SECURITY, key);
    Some(match text("key-mgmt") {
        "wpa-psk" => Secret::Psk,
        "sae" => Secret::Sae,
        "none" => {
            let index = u8::try_from(s.uint(WIRELESS_SECURITY, "wep-tx-keyidx"))
                .ok()
                .filter(|i| *i <= 3)?;
            let kind = WepKind::of(s.uint(WIRELESS_SECURITY, "wep-key-type"));
            Secret::Wep { index, kind }
        }
        "ieee8021x" if text("auth-alg") == "leap" => Secret::Leap,
        _ => return None,
    })
}

/// The secret a `GetSecrets` for `setting` of `s` with `flags` wants; None when it wants none or
/// is for a method this agent doesn't ask for.
pub fn wanted(s: &Settings, setting: &str, flags: u32) -> Option<Secret> {
    if setting != WIRELESS_SECURITY {
        return None;
    }
    let secret = method(s)?;
    let secret_flags = s.uint(WIRELESS_SECURITY, secret.flags_key());
    if secret_flags & rules::NOT_REQUIRED != 0 {
        return None;
    }
    let computed = flags & rules::REQUEST_NEW != 0
        || secret_flags & rules::NOT_SAVED != 0
        || !secret.valid(s.text(WIRELESS_SECURITY, secret.key()));
    (computed || flags & rules::ALLOW_INTERACTION != 0).then_some(secret)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dict::Value;
    use std::collections::HashMap;
    use zeroize::Zeroizing;

    fn wifi(key_mgmt: &str, psk: Option<&str>, psk_flags: u32) -> Settings {
        let mut g = HashMap::from([
            ("key-mgmt".to_owned(), Value::Str(key_mgmt.to_owned())),
            ("psk-flags".to_owned(), Value::U32(psk_flags)),
        ]);
        if let Some(p) = psk {
            g.insert("psk".into(), Value::Secret(Zeroizing::new(p.to_owned())));
        }
        Settings(HashMap::from([(WIRELESS_SECURITY.to_owned(), g)]))
    }

    const ASK: u32 = rules::ALLOW_INTERACTION;

    #[test]
    fn a_psk_is_wanted_when_missing_invalid_refused_or_never_saved() {
        let w = |psk, psk_flags, flags| {
            wanted(&wifi("wpa-psk", psk, psk_flags), WIRELESS_SECURITY, flags)
        };
        assert_eq!(w(None, 0, 0), Some(Secret::Psk));
        assert_eq!(w(Some("short"), 0, 0), Some(Secret::Psk));
        assert_eq!(w(Some("hunter22"), 0, 0), None);
        assert_eq!(
            w(Some("hunter22"), 0, rules::REQUEST_NEW),
            Some(Secret::Psk)
        );
        assert_eq!(w(Some("hunter22"), rules::NOT_SAVED, 0), Some(Secret::Psk));
        assert_eq!(w(Some("hunter22"), rules::AGENT_OWNED, 0), None);
    }

    #[test]
    fn an_interactive_request_asks_even_when_nothing_is_computed() {
        let s = wifi("wpa-psk", Some("hunter22"), 0);
        assert_eq!(wanted(&s, WIRELESS_SECURITY, ASK), Some(Secret::Psk));
    }

    #[test]
    fn a_secret_not_required_is_never_asked() {
        let s = wifi("wpa-psk", None, rules::NOT_REQUIRED);
        assert_eq!(
            wanted(&s, WIRELESS_SECURITY, ASK | rules::REQUEST_NEW),
            None
        );
    }

    #[test]
    fn an_sae_password_is_wanted_when_empty() {
        let w = |psk, flags| wanted(&wifi("sae", psk, 0), WIRELESS_SECURITY, flags);
        assert_eq!(w(None, 0), Some(Secret::Sae));
        assert_eq!(w(Some("x"), 0), None);
        assert_eq!(w(Some("x"), rules::REQUEST_NEW), Some(Secret::Sae));
        assert_eq!(w(Some("x"), ASK), Some(Secret::Sae));
    }

    fn wep(key: Option<&str>, kind: u32, index: u32, flags: u32) -> Settings {
        let mut s = wifi("none", None, 0);
        let g = s.0.get_mut(WIRELESS_SECURITY).unwrap();
        g.insert("wep-key-type".into(), Value::U32(kind));
        g.insert("wep-tx-keyidx".into(), Value::U32(index));
        g.insert("wep-key-flags".into(), Value::U32(flags));
        if let Some(k) = key {
            let name = format!("wep-key{index}");
            g.insert(name, Value::Secret(Zeroizing::new(k.to_owned())));
        }
        s
    }

    #[test]
    fn a_wep_key_is_wanted_at_the_transmit_index_when_invalid_for_its_kind() {
        let w =
            |key, kind, index, flags| wanted(&wep(key, kind, index, 0), WIRELESS_SECURITY, flags);
        let key = |index| {
            Some(Secret::Wep {
                index,
                kind: WepKind::Key,
            })
        };
        assert_eq!(w(None, 1, 0, 0), key(0));
        assert_eq!(w(Some("0123456789"), 1, 2, 0), None, "10 hex digits");
        assert_eq!(w(Some("012345678g"), 1, 2, 0), key(2));
        assert_eq!(w(Some("abcde"), 1, 3, 0), None, "five characters");
        assert_eq!(w(Some("abcde"), 1, 3, rules::REQUEST_NEW), key(3));
        assert_eq!(w(Some("abcde"), 1, 1, ASK), key(1));
        assert_eq!(w(None, 1, 4, ASK), None, "no fifth key");
        let phrase = Some(Secret::Wep {
            index: 0,
            kind: WepKind::Passphrase,
        });
        assert_eq!(w(Some("any length"), 2, 0, 0), None);
        assert_eq!(w(Some(""), 2, 0, 0), phrase);
        let never = wep(Some("abcde"), 1, 0, rules::NOT_SAVED);
        assert!(
            wanted(&never, WIRELESS_SECURITY, 0).is_some(),
            "never saved"
        );
        let not_required = wep(None, 1, 0, rules::NOT_REQUIRED);
        assert_eq!(wanted(&not_required, WIRELESS_SECURITY, ASK), None);
    }

    #[test]
    fn a_wep_key_of_no_kind_takes_either_form() {
        let any = WepKind::Unknown;
        for ok in ["0123456789", "abcde", &"A1".repeat(13), "a passphrase"] {
            assert!(any.valid(ok), "{ok}");
        }
        assert!(!any.valid(""));
        assert!(!WepKind::Key.valid("a passphrase"));
        assert!(!WepKind::Key.valid("abc\u{7f}e"));
        assert!(!WepKind::Passphrase.valid(&"x".repeat(65)));
    }

    #[test]
    fn a_leap_password_is_wanted_when_empty() {
        let leap = |password: Option<&str>| {
            let mut s = wifi("ieee8021x", None, 0);
            let g = s.0.get_mut(WIRELESS_SECURITY).unwrap();
            g.insert("auth-alg".into(), Value::Str("leap".into()));
            if let Some(p) = password {
                let p = Value::Secret(Zeroizing::new(p.to_owned()));
                g.insert("leap-password".into(), p);
            }
            s
        };
        assert_eq!(
            wanted(&leap(None), WIRELESS_SECURITY, 0),
            Some(Secret::Leap)
        );
        assert_eq!(wanted(&leap(Some("pw")), WIRELESS_SECURITY, 0), None);
        let refused = wanted(&leap(Some("pw")), WIRELESS_SECURITY, rules::REQUEST_NEW);
        assert_eq!(refused, Some(Secret::Leap));
        assert_eq!(Secret::Leap.key(), "leap-password");
    }

    #[test]
    fn other_methods_and_settings_want_nothing_here() {
        for m in ["ieee8021x", "wpa-eap", "owe"] {
            assert_eq!(
                wanted(&wifi(m, None, 0), WIRELESS_SECURITY, ASK),
                None,
                "{m}"
            );
        }
        assert_eq!(wanted(&wifi("wpa-psk", None, 0), "802-1x", ASK), None);
    }
}
