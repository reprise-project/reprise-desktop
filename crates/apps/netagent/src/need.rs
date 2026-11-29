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

/// A secret the box asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Secret {
    /// A `wpa-psk` key.
    Psk,
    /// An `sae` password.
    Sae,
}

impl Secret {
    /// Whether NetworkManager takes `key` for this secret.
    pub fn valid(self, key: &str) -> bool {
        match self {
            Secret::Psk => rules::psk_valid(key),
            Secret::Sae => rules::sae_valid(key),
        }
    }
}

/// The secret a `GetSecrets` for `setting` of `s` with `flags` wants; None when it wants none or
/// is for a method this agent doesn't ask for.
pub fn wanted(s: &Settings, setting: &str, flags: u32) -> Option<Secret> {
    if setting != WIRELESS_SECURITY {
        return None;
    }
    let secret = match s.text(WIRELESS_SECURITY, "key-mgmt") {
        "wpa-psk" => Secret::Psk,
        "sae" => Secret::Sae,
        _ => return None,
    };
    let psk_flags = s.uint(WIRELESS_SECURITY, "psk-flags");
    if psk_flags & rules::NOT_REQUIRED != 0 {
        return None;
    }
    let computed = flags & rules::REQUEST_NEW != 0
        || psk_flags & rules::NOT_SAVED != 0
        || !secret.valid(s.text(WIRELESS_SECURITY, "psk"));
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

    #[test]
    fn other_methods_and_settings_want_nothing_here() {
        for m in ["none", "ieee8021x", "wpa-eap", "owe"] {
            assert_eq!(
                wanted(&wifi(m, None, 0), WIRELESS_SECURITY, ASK),
                None,
                "{m}"
            );
        }
        assert_eq!(wanted(&wifi("wpa-psk", None, 0), "802-1x", ASK), None);
    }
}
