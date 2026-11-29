//! Which WireGuard keys a request asks for, ported from NetworkManager's need-secrets for the
//! `wireguard` setting.
//!
//! A key is wanted when its value isn't a WireGuard key or its flags are NOT_SAVED, unless its
//! flags are NOT_REQUIRED (a peer without `preshared-key-flags` is NOT_REQUIRED). A peer whose
//! public key isn't a key is skipped. NetworkManager never sends REQUEST_NEW for `wireguard`, so
//! the flag counts for nothing here. A request that may ask the user and wants nothing asks the
//! private key and every preshared key left to an agent. NOT_REQUIRED is never asked.

use reprise_network::rules;

use zeroize::Zeroizing;

use crate::dict::{Group, Settings, Value};

pub const SETTING: &str = "wireguard";
pub const PEERS: &str = "peers";
pub const PRIVATE: &str = "private-key";
pub const PRIVATE_FLAGS: &str = "private-key-flags";

/// The most keys one box asks for; a request wanting more is handed on.
pub const FIELDS_MAX: usize = rules::BOX_KEYS_MAX;

/// A WireGuard key the box asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Field {
    Private,
    /// The preshared key of the peer with this public key.
    Preshared(String),
}

impl Field {
    /// The key the keyring names the secret by: `private-key`, or
    /// `peers.<public key>.preshared-key`, NetworkManager's name for it.
    pub fn key(&self) -> String {
        match self {
            Field::Private => PRIVATE.to_owned(),
            Field::Preshared(public) => format!("{PEERS}.{public}.preshared-key"),
        }
    }
}

/// The public key of the peer whose preshared key the keyring names `key`.
pub fn peer_of(key: &str) -> Option<&str> {
    key.strip_prefix("peers.")?.strip_suffix(".preshared-key")
}

/// Whether NetworkManager takes `key` as a WireGuard key: 32 bytes in base64.
pub fn valid(key: &str) -> bool {
    rules::wireguard_key(key).is_some()
}

fn peers(s: &Settings) -> &[Group] {
    match s.0.get(SETTING).and_then(|g| g.get(PEERS)) {
        Some(Value::Peers(p)) => p,
        _ => &[],
    }
}

fn peer_text<'a>(peer: &'a Group, key: &str) -> &'a str {
    match peer.get(key) {
        Some(Value::Str(s)) => s,
        Some(Value::Secret(s)) => s,
        _ => "",
    }
}

/// Each field `s` defines with its flags: the private key, then each peer with a valid public
/// key, in order.
pub fn fields(s: &Settings) -> Vec<(Field, u32)> {
    let private = (Field::Private, s.uint(SETTING, PRIVATE_FLAGS));
    let peers = peers(s).iter().filter_map(|peer| {
        let public = peer_text(peer, "public-key");
        let flags = match peer.get("preshared-key-flags") {
            Some(Value::U32(n)) => *n,
            _ => rules::NOT_REQUIRED,
        };
        valid(public).then(|| (Field::Preshared(public.to_owned()), flags))
    });
    std::iter::once(private).chain(peers).collect()
}

/// The value `s` carries for `field`, or "".
fn value<'a>(s: &'a Settings, field: &Field) -> &'a str {
    match field {
        Field::Private => s.text(SETTING, PRIVATE),
        Field::Preshared(public) => peers(s)
            .iter()
            .find(|p| peer_text(p, "public-key") == public)
            .map_or("", |p| peer_text(p, "preshared-key")),
    }
}

/// Each valid preshared key `setting` of `s` holds for a peer with a valid public key, by keyring
/// name ([`Field::key`]).
pub fn preshared(s: &Settings, setting: &str) -> Vec<(String, Zeroizing<String>)> {
    let Some(Value::Peers(peers)) = s.get(setting, PEERS) else {
        return Vec::new();
    };
    (peers.iter())
        .filter_map(|peer| {
            let (public, v) = (
                peer_text(peer, "public-key"),
                peer_text(peer, "preshared-key"),
            );
            let key = Field::Preshared(public.to_owned()).key();
            (valid(public) && valid(v)).then(|| (key, Zeroizing::new(v.to_owned())))
        })
        .collect()
}

/// The keys a `GetSecrets` for `wireguard` with `flags` wants; None when it wants none.
pub fn wanted(s: &Settings, flags: u32) -> Option<Vec<Field>> {
    let all = fields(s);
    let asked = |field: &Field, f: u32| {
        f & rules::NOT_REQUIRED == 0 && (f & rules::NOT_SAVED != 0 || !valid(value(s, field)))
    };
    let mut out: Vec<Field> = (all.iter())
        .filter(|(field, f)| asked(field, *f))
        .map(|(field, _)| field.clone())
        .collect();
    if out.is_empty() && flags & rules::ALLOW_INTERACTION != 0 {
        out = (all.into_iter())
            .filter(|(field, f)| {
                f & rules::NOT_REQUIRED == 0
                    && (*field == Field::Private || f & rules::AGENT_FLAGS != 0)
            })
            .map(|(field, _)| field)
            .collect();
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::need;
    use std::collections::HashMap;
    use zeroize::Zeroizing;

    const KEY: &str = "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=";
    const PEER_A: &str = "xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=";
    const PEER_B: &str = "HIgo9xNzJMWLKASShiTqIybxZ0U3wGLiUeJ1PKf8ykw=";
    const ASK: u32 = rules::ALLOW_INTERACTION;

    fn secret(v: &str) -> Value {
        Value::Secret(Zeroizing::new(v.to_owned()))
    }

    /// A profile with a private key under `flags`, and peers of a public key, a preshared key and
    /// its flags (None: no flags key).
    fn profile(
        private: Option<&str>,
        flags: u32,
        peers: &[(&str, Option<&str>, Option<u32>)],
    ) -> Settings {
        let peers = peers.iter().map(|(public, psk, f)| {
            let mut g = Group::from([("public-key".to_owned(), Value::Str((*public).to_owned()))]);
            if let Some(psk) = psk {
                g.insert("preshared-key".into(), secret(psk));
            }
            if let Some(f) = f {
                g.insert("preshared-key-flags".into(), Value::U32(*f));
            }
            g
        });
        let mut g = Group::from([
            ("private-key-flags".to_owned(), Value::U32(flags)),
            (PEERS.to_owned(), Value::Peers(peers.collect())),
        ]);
        if let Some(k) = private {
            g.insert(PRIVATE.into(), secret(k));
        }
        Settings(HashMap::from([(SETTING.to_owned(), g)]))
    }

    fn psk(public: &str) -> Field {
        Field::Preshared(public.to_owned())
    }

    #[test]
    fn the_private_key_is_wanted_when_missing_invalid_or_never_saved() {
        let w = |key, key_flags, flags| wanted(&profile(key, key_flags, &[]), flags);
        assert_eq!(w(None, 1, 0), Some(vec![Field::Private]));
        assert_eq!(w(Some("short="), 0, 0), Some(vec![Field::Private]));
        assert_eq!(w(Some(KEY), 0, 0), None);
        assert_eq!(
            w(Some(KEY), rules::NOT_SAVED, 0),
            Some(vec![Field::Private])
        );
        assert_eq!(w(None, rules::NOT_REQUIRED, ASK), None);
    }

    #[test]
    fn a_preshared_key_is_wanted_only_when_required_and_not_a_key() {
        let w = |peers: &[(&str, Option<&str>, Option<u32>)], flags| {
            wanted(&profile(Some(KEY), 0, peers), flags)
        };
        assert_eq!(
            w(&[(PEER_A, None, None)], 0),
            None,
            "no flags key: not required"
        );
        assert_eq!(
            w(&[(PEER_A, None, Some(4))], ASK),
            Some(vec![Field::Private]),
            "not required, even when the user may be asked"
        );
        assert_eq!(w(&[(PEER_A, None, Some(1))], 0), Some(vec![psk(PEER_A)]));
        assert_eq!(w(&[(PEER_A, None, Some(0))], 0), Some(vec![psk(PEER_A)]));
        assert_eq!(w(&[(PEER_A, Some(KEY), Some(0))], 0), None);
        assert_eq!(
            w(&[(PEER_A, Some("nope"), Some(0))], 0),
            Some(vec![psk(PEER_A)])
        );
        assert_eq!(
            w(&[("not a key", None, Some(1))], 0),
            None,
            "an invalid peer"
        );
        let both = w(&[(PEER_A, None, Some(2)), (PEER_B, None, Some(1))], 0);
        assert_eq!(both, Some(vec![psk(PEER_A), psk(PEER_B)]));
    }

    #[test]
    fn the_keys_not_asked_are_carried_back_when_the_dict_holds_them() {
        let peers = [
            (PEER_A, Some(KEY), Some(0)),
            (PEER_B, None, Some(rules::AGENT_OWNED)),
            ("not a key", Some(KEY), Some(0)),
        ];
        let s = profile(Some(KEY), 0, &peers);
        let carried = |asked: &[Field], flags| -> Vec<String> {
            let asked: Vec<String> = asked.iter().map(Field::key).collect();
            (need::carried(&s, SETTING, &asked, flags).into_iter())
                .map(|(k, _)| k)
                .collect()
        };
        assert_eq!(
            carried(&[psk(PEER_B)], ASK),
            [Field::Private.key(), psk(PEER_A).key()],
            "the flags-0 preshared key beside the asked one"
        );
        assert!(carried(&[Field::Private, psk(PEER_A)], ASK).is_empty());
        assert!(carried(&[psk(PEER_B)], 0).is_empty(), "a read");
        let bad = profile(Some(KEY), 0, &[(PEER_A, Some("short="), Some(0))]);
        assert!(
            preshared(&bad, SETTING).is_empty(),
            "only keys NetworkManager takes"
        );
    }

    #[test]
    fn a_preshared_key_never_saved_is_wanted_even_when_given() {
        let never = profile(Some(KEY), 0, &[(PEER_A, Some(KEY), Some(rules::NOT_SAVED))]);
        assert_eq!(wanted(&never, 0), Some(vec![psk(PEER_A)]));
    }

    #[test]
    fn an_interactive_request_wanting_nothing_asks_the_agents_keys() {
        let peers = [
            (PEER_A, Some(KEY), Some(rules::AGENT_OWNED)),
            (PEER_B, None, None),
        ];
        let s = profile(Some(KEY), rules::AGENT_OWNED, &peers);
        assert_eq!(wanted(&s, 0), None);
        assert_eq!(wanted(&s, ASK), Some(vec![Field::Private, psk(PEER_A)]));
    }

    #[test]
    fn a_field_is_named_as_networkmanager_names_its_secret() {
        assert_eq!(Field::Private.key(), "private-key");
        let key = psk(PEER_A).key();
        assert_eq!(key, format!("peers.{PEER_A}.preshared-key"));
        assert_eq!(peer_of(&key), Some(PEER_A));
        assert_eq!(peer_of("private-key"), None);
    }

    #[test]
    fn a_key_is_32_bytes_of_base64() {
        assert!(valid(KEY));
        assert!(!valid(""));
        assert!(!valid(&KEY[1..]));
        assert!(!valid("yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBm=="));
    }
}
