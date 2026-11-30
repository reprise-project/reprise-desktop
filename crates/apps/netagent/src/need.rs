//! Which secret a request asks for, ported from NetworkManager's need-secrets for each method.
//!
//! The method's secret is wanted when its value fails the method's rule, under REQUEST_NEW
//! (the value NetworkManager tried was refused), and when its flags are NOT_SAVED. A request
//! that may ask the user asks the method's secret even when that set comes out empty: NetworkManager
//! calls only when it lacks one, and it strips system secrets from the dict for an agent that may
//! not modify the profile. NOT_REQUIRED is never asked.
//!
//! 802.1X stops at the first EAP method in `eap` whose secret is wanted, and asks nothing when
//! that secret is NOT_REQUIRED: a password (or `password-raw`) for the password methods and FAST,
//! the private key's password for TLS, and PEAP and TTLS through their phase 2 method. A TLS
//! method whose key or certificate is a PKCS#11 URI asks a smart card's PIN for each such object
//! that has no password, in one box with the method's other secrets ([`Asked::Tls`]): one PIN row
//! per card, which answers each of its objects.
//! NetworkManager's need-secrets leaves a TLS key password out under REQUEST_NEW alone (the agent
//! still takes REQUEST_NEW as its refusal, see agent.rs), and NOT_REQUIRED passes on to the next
//! method. With nothing wanted, an interactive request asks a listed key password before the
//! first method's secret: a refused password would have been wanted. Hints, when NetworkManager
//! sends them, name the secret whatever its value. EAP-SIM and the methods with no secret want
//! nothing here.
//!
//! PPPoE wants its password. GSM and CDMA want theirs only when the profile names a user, and GSM
//! its SIM PIN only when NetworkManager hints it: while the modem is locked and the profile holds
//! no PIN, with REQUEST_NEW when the modem still asks after one. A PIN the modem refuses outright
//! fails the activation instead (agent.rs follows it).
//!
//! MACsec wants its pre-shared key (CAK) in PSK mode, NetworkManager's default; in EAP mode the
//! key comes from 802.1X.

use std::collections::HashMap;

use reprise_network::rules;
use zeroize::Zeroizing;

use crate::dict::{Settings, Value};
use crate::vpn;
use crate::wireguard::{self, Field};

pub const WIRELESS_SECURITY: &str = "802-11-wireless-security";
pub const DOT1X: &str = "802-1x";
pub const PPPOE: &str = "pppoe";
pub const ADSL: &str = "adsl";
pub const GSM: &str = "gsm";
pub const CDMA: &str = "cdma";
pub const MACSEC: &str = "macsec";
/// `macsec.mode` for a pre-shared CAK.
const MACSEC_PSK: u32 = 0;
/// Hex digits in a MACsec CAK (`NM_SETTING_MACSEC_MKA_CAK_LENGTH`).
pub const CAK_LEN: usize = 32;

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

/// A TLS method's object a PKCS#11 URI may name, whose password is the card's PIN.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardObject {
    Key,
    ClientCert,
    CaCert,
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
    /// An 802.1X password.
    Password,
    /// The password of a TLS private key.
    KeyPassword,
    /// The password of a phase 2 TLS private key.
    Phase2KeyPassword,
    /// A smart card's PIN for a PKCS#11 object of a TLS method; `phase2` for phase 2 TLS.
    CardPin { object: CardObject, phase2: bool },
    /// A PPPoE password.
    DslPassword,
    /// An ADSL password.
    AdslPassword,
    /// A GSM or CDMA password.
    MobilePassword,
    /// A GSM SIM card's PIN.
    SimPin,
    /// A MACsec pre-shared connectivity association key.
    MacsecCak,
}

impl Secret {
    /// Whether NetworkManager takes `key` for this secret.
    pub fn valid(self, key: &str) -> bool {
        match self {
            Secret::Psk => rules::psk_valid(key),
            Secret::Sae => rules::sae_valid(key),
            Secret::Wep { kind, .. } => kind.valid(key),
            Secret::SimPin => {
                (4..=8).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_digit())
            }
            Secret::MacsecCak => key.len() == CAK_LEN && key.bytes().all(|b| b.is_ascii_hexdigit()),
            Secret::Leap
            | Secret::Password
            | Secret::KeyPassword
            | Secret::Phase2KeyPassword
            | Secret::CardPin { .. }
            | Secret::DslPassword
            | Secret::AdslPassword
            | Secret::MobilePassword => !key.is_empty(),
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
            Secret::Password
            | Secret::DslPassword
            | Secret::AdslPassword
            | Secret::MobilePassword => "password",
            Secret::KeyPassword => "private-key-password",
            Secret::Phase2KeyPassword => "phase2-private-key-password",
            Secret::CardPin { object, phase2 } => match (object, phase2) {
                (CardObject::Key, false) => "private-key-password",
                (CardObject::Key, true) => "phase2-private-key-password",
                (CardObject::ClientCert, false) => "client-cert-password",
                (CardObject::ClientCert, true) => "phase2-client-cert-password",
                (CardObject::CaCert, false) => "ca-cert-password",
                (CardObject::CaCert, true) => "phase2-ca-cert-password",
            },
            Secret::SimPin => "pin",
            Secret::MacsecCak => "mka-cak",
        }
    }

    /// The key of the secret's flags.
    pub fn flags_key(self) -> &'static str {
        match self {
            Secret::Psk | Secret::Sae => "psk-flags",
            Secret::Wep { .. } => "wep-key-flags",
            Secret::Leap => "leap-password-flags",
            Secret::Password
            | Secret::DslPassword
            | Secret::AdslPassword
            | Secret::MobilePassword => "password-flags",
            Secret::KeyPassword => "private-key-password-flags",
            Secret::Phase2KeyPassword => "phase2-private-key-password-flags",
            Secret::CardPin { object, phase2 } => match (object, phase2) {
                (CardObject::Key, false) => "private-key-password-flags",
                (CardObject::Key, true) => "phase2-private-key-password-flags",
                (CardObject::ClientCert, false) => "client-cert-password-flags",
                (CardObject::ClientCert, true) => "phase2-client-cert-password-flags",
                (CardObject::CaCert, false) => "ca-cert-password-flags",
                (CardObject::CaCert, true) => "phase2-ca-cert-password-flags",
            },
            Secret::SimPin => "pin-flags",
            Secret::MacsecCak => "mka-cak-flags",
        }
    }

    /// Whether the secret is a private key's password or a smart card's PIN, which
    /// NetworkManager's need-secrets doesn't want under REQUEST_NEW alone and passes by when
    /// NOT_REQUIRED.
    pub fn opens_key(self) -> bool {
        matches!(
            self,
            Secret::KeyPassword | Secret::Phase2KeyPassword | Secret::CardPin { .. }
        )
    }

    pub fn is_card(self) -> bool {
        matches!(self, Secret::CardPin { .. })
    }

    /// Whether `setting` of `s` holds a value NetworkManager takes for the secret.
    fn present(self, s: &Settings, setting: &str) -> bool {
        let raw =
            || matches!(s.get(setting, "password-raw"), Some(Value::Bytes(b)) if !b.is_empty());
        self.valid(s.text(setting, self.key())) || (self == Secret::Password && raw())
    }

    /// Whether the secret is wanted in `setting` of `s` before interaction counts. Only a key
    /// password's NOT_REQUIRED counts here, as NetworkManager checks no other.
    fn computed(self, s: &Settings, setting: &str, flags: u32) -> bool {
        let own = s.uint(setting, self.flags_key());
        if self.opens_key() && own & rules::NOT_REQUIRED != 0 {
            return false;
        }
        (flags & rules::REQUEST_NEW != 0 && !self.opens_key())
            || own & rules::NOT_SAVED != 0
            || !self.present(s, setting)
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

/// Whether 802.1X `key` of `s` names a PKCS#11 object (NetworkManager's `pkcs11:` scheme).
fn on_card(s: &Settings, key: &str) -> bool {
    s.bytes(DOT1X, key).starts_with(b"pkcs11:")
}

/// Whether each of `keys` of `setting` in `s` is the PIN of a PKCS#11 object: an 802.1X
/// `[phase2-]{private-key,client-cert,ca-cert}-password` whose object is on a card.
pub fn card_pins(s: &Settings, setting: &str, keys: &[String]) -> bool {
    const OBJECTS: [&str; 6] = [
        "private-key",
        "client-cert",
        "ca-cert",
        "phase2-private-key",
        "phase2-client-cert",
        "phase2-ca-cert",
    ];
    let pin = |key: &String| {
        key.strip_suffix("-password")
            .is_some_and(|object| OBJECTS.contains(&object) && on_card(s, object))
    };
    setting == DOT1X && !keys.is_empty() && keys.iter().all(pin)
}

/// The secrets of a TLS method, `phase2` for phase 2 TLS: its private key's password, a smart
/// card's PIN when the key is a PKCS#11 object, and the PIN of each certificate that is one.
fn tls(s: &Settings, phase2: bool) -> Vec<Secret> {
    let prefix = if phase2 { "phase2-" } else { "" };
    let key = match (on_card(s, &format!("{prefix}private-key")), phase2) {
        (false, false) => Secret::KeyPassword,
        (false, true) => Secret::Phase2KeyPassword,
        (true, _) => Secret::CardPin {
            object: CardObject::Key,
            phase2,
        },
    };
    let certs = [
        ("client-cert", CardObject::ClientCert),
        ("ca-cert", CardObject::CaCert),
    ];
    let certs = (certs.into_iter())
        .filter(|(cert, _)| on_card(s, &format!("{prefix}{cert}")))
        .map(|(_, object)| Secret::CardPin { object, phase2 });
    std::iter::once(key).chain(certs).collect()
}

/// The 802.1X secrets EAP `method` uses; `inner` for a phase 2 method.
fn eap_method(s: &Settings, method: &str, inner: bool) -> Vec<Secret> {
    match method {
        "leap" | "pwd" | "md5" | "pap" | "chap" | "mschap" | "mschapv2" | "gtc" | "fast" => {
            vec![Secret::Password]
        }
        "tls" => tls(s, inner),
        "peap" | "ttls" if !inner => {
            let phase2 = match s.text(DOT1X, "phase2-auth") {
                "" => s.text(DOT1X, "phase2-autheap"),
                auth => auth,
            };
            eap_method(s, phase2, true)
        }
        _ => Vec::new(),
    }
}

/// The secret of `setting` of `s` a hint names.
fn hinted(s: &Settings, setting: &str, hint: &str) -> Option<Secret> {
    let named: Vec<Secret> = match setting {
        DOT1X => [vec![Secret::Password], tls(s, false), tls(s, true)].concat(),
        PPPOE => vec![Secret::DslPassword],
        ADSL => vec![Secret::AdslPassword],
        GSM => vec![Secret::MobilePassword, Secret::SimPin],
        CDMA => vec![Secret::MobilePassword],
        MACSEC => vec![Secret::MacsecCak],
        _ => Vec::new(),
    };
    named.into_iter().find(|secret| secret.key() == hint)
}

/// The password a PPPoE, ADSL, GSM or CDMA `setting` of `s` dials with: GSM and CDMA have one
/// only for a named user.
fn dial_password(s: &Settings, setting: &str) -> Option<Secret> {
    match setting {
        PPPOE => Some(Secret::DslPassword),
        ADSL => Some(Secret::AdslPassword),
        GSM | CDMA if !s.text(setting, "username").is_empty() => Some(Secret::MobilePassword),
        _ => None,
    }
}

/// The secrets a `GetSecrets` for `setting` of `s` with `flags` and `hints` wants, those of one
/// method; empty when it wants none or is for a method this agent doesn't ask for.
fn wants(s: &Settings, setting: &str, flags: u32, hints: &[String]) -> Vec<Secret> {
    let by_hint = setting != WIRELESS_SECURITY && !hints.is_empty();
    let not_required = |m: &Secret| s.uint(setting, m.flags_key()) & rules::NOT_REQUIRED != 0;
    if by_hint && matches!(setting, DOT1X | PPPOE | ADSL | GSM | CDMA | MACSEC) {
        let named = hints.iter().filter_map(|h| hinted(s, setting, h));
        return named.filter(|m| !not_required(m)).collect();
    }
    let methods: Vec<Vec<Secret>> = match setting {
        WIRELESS_SECURITY => method(s).into_iter().map(|m| vec![m]).collect(),
        DOT1X => match s.get(DOT1X, "eap") {
            Some(Value::List(eap)) => (eap.iter())
                .map(|m| eap_method(s, m, false))
                .filter(|m| !m.is_empty())
                .collect(),
            _ => Vec::new(),
        },
        PPPOE | ADSL | GSM | CDMA => dial_password(s, setting)
            .into_iter()
            .map(|m| vec![m])
            .collect(),
        MACSEC if s.uint(MACSEC, "mode") == MACSEC_PSK => vec![vec![Secret::MacsecCak]],
        _ => return Vec::new(),
    };
    let computed = |m: &&Secret| m.computed(s, setting, flags);
    if let Some(method) = methods.iter().find(|m| m.iter().any(|x| computed(&x))) {
        return (method.iter().filter(computed))
            .filter(|m| !not_required(m))
            .copied()
            .collect();
    }
    if flags & rules::ALLOW_INTERACTION == 0 {
        return Vec::new();
    }
    let asked: Vec<Vec<Secret>> = (methods.into_iter())
        .map(|m| {
            m.into_iter()
                .filter(|m| !not_required(m))
                .collect::<Vec<_>>()
        })
        .filter(|m| !m.is_empty())
        .collect();
    // Which of a TLS method's secrets was refused isn't known: its box asks them all again.
    match asked.iter().find(|m| m.iter().any(|x| x.opens_key())) {
        Some(method) => method.iter().copied().filter(|m| m.opens_key()).collect(),
        None => asked.first().map(|m| vec![m[0]]).unwrap_or_default(),
    }
}

/// The secret keys of `setting`, each with its own flags but WEP's four keys.
pub fn secret_keys(setting: &str) -> &'static [&'static str] {
    match setting {
        WIRELESS_SECURITY => &[
            "psk",
            "wep-key0",
            "wep-key1",
            "wep-key2",
            "wep-key3",
            "leap-password",
        ],
        DOT1X => &[
            "password",
            "password-raw",
            "private-key-password",
            "phase2-private-key-password",
            "pin",
            "ca-cert-password",
            "client-cert-password",
            "phase2-ca-cert-password",
            "phase2-client-cert-password",
        ],
        "wireguard" => &["private-key"],
        PPPOE | ADSL | CDMA => &["password"],
        GSM => &["password", "pin", "initial-eps-bearer-password"],
        MACSEC => &["mka-cak"],
        _ => &[],
    }
}

/// A secret NetworkManager sent with a request, as the reply passes it back.
pub enum Carried {
    Text(Zeroizing<String>),
    Bytes(Zeroizing<Vec<u8>>),
}

/// The secrets of `setting` a reply to a request with `flags` passes back besides the `asked`
/// keys: under ALLOW_INTERACTION, each secret key of the setting that `s` holds a value for, and
/// each peer's preshared key as `peers.<public key>.preshared-key`. The device clears every
/// secret of the setting before it asks and applies only the reply, so a system-owned secret left
/// out is gone for the activation (a peer without its key is dropped). Only secret keys go back:
/// NetworkManager refuses a reply holding any other. A read keeps its own and gets none.
pub fn carried(
    s: &Settings,
    setting: &str,
    asked: &[String],
    flags: u32,
) -> Vec<(String, Carried)> {
    if flags & rules::ALLOW_INTERACTION == 0 {
        return Vec::new();
    }
    let asked = |key: &str| asked.iter().any(|a| a == key);
    let top = (secret_keys(setting).iter())
        .filter(|key| !asked(key))
        .filter_map(|&key| match s.get(setting, key)? {
            Value::Secret(v) if !v.is_empty() => Some((key.to_owned(), Carried::Text(v.clone()))),
            Value::Bytes(b) if !b.is_empty() => Some((key.to_owned(), Carried::Bytes(b.clone()))),
            _ => None,
        });
    let peers = (wireguard::preshared(s, setting).into_iter())
        .filter(|(key, _)| !asked(key))
        .map(|(key, v)| (key, Carried::Text(v)));
    top.chain(peers).collect()
}

/// A secret of a TLS method that uses a smart card, with the name of the card a PIN is for
/// (its PKCS#11 `token`); None for a private key file's password.
pub type TlsSecret = (Secret, Option<String>);

/// What a request asks for: one secret, a TLS method's secrets when it uses a smart card,
/// WireGuard's keys, or the rows of a VPN plugin's auth dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    One(Secret),
    /// The secrets in box order: a key file's password first, then the PINs card by card.
    Tls(Vec<TlsSecret>),
    WireGuard(Vec<Field>),
    Vpn(vpn::Asked),
}

impl Asked {
    /// Each asked secret's key in its setting, in order: the reply's and the keyring's name for it.
    pub fn keys(&self) -> Vec<String> {
        match self {
            Asked::One(secret) => vec![secret.key().to_owned()],
            Asked::Tls(secrets) => secrets.iter().map(|(s, _)| s.key().to_owned()).collect(),
            Asked::WireGuard(fields) => fields.iter().map(Field::key).collect(),
            Asked::Vpn(a) => a.rows.iter().map(|r| r.key.clone()).collect(),
        }
    }

    /// Whether NetworkManager takes `value` for each of the asked secrets.
    pub fn valid(&self, value: &str) -> bool {
        match self {
            Asked::One(secret) => secret.valid(value),
            Asked::Tls(_) => !value.is_empty(),
            Asked::WireGuard(_) => wireguard::valid(value),
            Asked::Vpn(_) => !value.is_empty(),
        }
    }

    /// Each asked secret's flags in `setting` of `s`, in order.
    pub fn flags(&self, s: &Settings, setting: &str) -> Vec<u32> {
        match self {
            Asked::One(secret) => vec![s.uint(setting, secret.flags_key())],
            Asked::Tls(secrets) => (secrets.iter())
                .map(|(m, _)| s.uint(setting, m.flags_key()))
                .collect(),
            Asked::WireGuard(fields) => {
                let all = wireguard::fields(s);
                let of = |field: &Field| all.iter().find(|(f, _)| f == field).map(|(_, n)| *n);
                fields.iter().map(|f| of(f).unwrap_or(0)).collect()
            }
            Asked::Vpn(a) => {
                let none = HashMap::new();
                let data = s.map(setting, "data").unwrap_or(&none);
                a.rows.iter().map(|r| vpn::flags(data, &r.key)).collect()
            }
        }
    }

    /// The asked secrets at `indices`, in their order.
    pub fn only(&self, indices: &[usize]) -> Asked {
        match self {
            Asked::One(secret) => Asked::One(*secret),
            Asked::Tls(secrets) => {
                Asked::Tls(indices.iter().map(|i| secrets[*i].clone()).collect())
            }
            Asked::WireGuard(fields) => {
                Asked::WireGuard(indices.iter().map(|i| fields[*i].clone()).collect())
            }
            Asked::Vpn(a) => Asked::Vpn(vpn::Asked {
                rows: indices.iter().map(|i| a.rows[*i].clone()).collect(),
                ..a.clone()
            }),
        }
    }

    /// Whether a wrong answer spends one of a card's tries: a SIM's PIN or a smart card's.
    pub fn spends_tries(&self) -> bool {
        self.pins().contains(&true)
    }

    /// Whether each asked secret, in order, is a SIM's or a smart card's PIN.
    pub fn pins(&self) -> Vec<bool> {
        match self {
            Asked::One(secret) => vec![*secret == Secret::SimPin],
            Asked::Tls(secrets) => secrets.iter().map(|(s, _)| s.is_card()).collect(),
            Asked::WireGuard(fields) => vec![false; fields.len()],
            Asked::Vpn(a) => vec![false; a.rows.len()],
        }
    }
}

/// The PKCS#11 `token` a card PIN's object names in `s`, percent-decoded; empty when the URI
/// names none.
fn card_name(s: &Settings, secret: Secret) -> String {
    let Secret::CardPin { object, phase2 } = secret else {
        return String::new();
    };
    let prefix = if phase2 { "phase2-" } else { "" };
    let key = match object {
        CardObject::Key => "private-key",
        CardObject::ClientCert => "client-cert",
        CardObject::CaCert => "ca-cert",
    };
    let uri = s.bytes(DOT1X, &format!("{prefix}{key}"));
    let uri = String::from_utf8_lossy(uri.strip_prefix(b"pkcs11:").unwrap_or_default());
    let path = (uri.trim_end_matches('\0').split(['?', '#']).next()).unwrap_or_default();
    (path.split(';'))
        .find_map(|attr| attr.strip_prefix("token="))
        .map(percent_decoded)
        .unwrap_or_default()
}

fn percent_decoded(s: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        let hex = |c: Option<u8>| (c? as char).to_digit(16);
        match b {
            b'%' => {
                let (hi, lo) = (bytes.next(), bytes.next());
                match (hex(hi), hex(lo)) {
                    (Some(h), Some(l)) => out.push((h * 16 + l) as u8),
                    _ => out.extend([Some(b), hi, lo].into_iter().flatten()),
                }
            }
            b => out.push(b),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What a `GetSecrets` for `setting` of `s` with `flags` and `hints` asks for ([`wants`],
/// [`wireguard::wanted`]); None when it wants nothing this agent asks for. A TLS method that uses
/// a smart card asks all its wanted secrets in one box: NetworkManager clears the agent's secrets
/// before it asks again, so a reply short of one would bring the same request back.
pub fn asked(s: &Settings, setting: &str, flags: u32, hints: &[String]) -> Option<Asked> {
    if setting == wireguard::SETTING {
        return wireguard::wanted(s, flags).map(Asked::WireGuard);
    }
    let wants = wants(s, setting, flags, hints);
    if !wants.iter().any(|m| m.is_card()) {
        return wants.first().map(|m| Asked::One(*m));
    }
    let mut secrets: Vec<TlsSecret> = (wants.into_iter())
        .map(|m| (m, m.is_card().then(|| card_name(s, m))))
        .collect();
    let mut cards: Vec<Option<String>> = Vec::new();
    for (_, card) in &secrets {
        if !cards.contains(card) {
            cards.push(card.clone());
        }
    }
    secrets.sort_by_key(|(_, card)| (card.is_some(), cards.iter().position(|c| c == card)));
    Some(Asked::Tls(secrets))
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::dict::Value;
    use std::collections::HashMap;
    use zeroize::Zeroizing;

    /// The first secret a `GetSecrets` for `setting` of `s` with `flags` and `hints` wants.
    fn wanted(s: &Settings, setting: &str, flags: u32, hints: &[String]) -> Option<Secret> {
        wants(s, setting, flags, hints).into_iter().next()
    }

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
            wanted(
                &wifi("wpa-psk", psk, psk_flags),
                WIRELESS_SECURITY,
                flags,
                &[],
            )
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
        assert_eq!(wanted(&s, WIRELESS_SECURITY, ASK, &[]), Some(Secret::Psk));
    }

    #[test]
    fn a_secret_not_required_is_never_asked() {
        let s = wifi("wpa-psk", None, rules::NOT_REQUIRED);
        assert_eq!(
            wanted(&s, WIRELESS_SECURITY, ASK | rules::REQUEST_NEW, &[]),
            None
        );
    }

    #[test]
    fn an_sae_password_is_wanted_when_empty() {
        let w = |psk, flags| wanted(&wifi("sae", psk, 0), WIRELESS_SECURITY, flags, &[]);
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
        let w = |key, kind, index, flags| {
            wanted(&wep(key, kind, index, 0), WIRELESS_SECURITY, flags, &[])
        };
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
            wanted(&never, WIRELESS_SECURITY, 0, &[]).is_some(),
            "never saved"
        );
        let not_required = wep(None, 1, 0, rules::NOT_REQUIRED);
        assert_eq!(wanted(&not_required, WIRELESS_SECURITY, ASK, &[]), None);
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
            wanted(&leap(None), WIRELESS_SECURITY, 0, &[]),
            Some(Secret::Leap)
        );
        assert_eq!(wanted(&leap(Some("pw")), WIRELESS_SECURITY, 0, &[]), None);
        let refused = wanted(
            &leap(Some("pw")),
            WIRELESS_SECURITY,
            rules::REQUEST_NEW,
            &[],
        );
        assert_eq!(refused, Some(Secret::Leap));
        assert_eq!(Secret::Leap.key(), "leap-password");
    }

    #[test]
    fn other_methods_and_settings_want_nothing_here() {
        for m in ["ieee8021x", "wpa-eap", "owe"] {
            assert_eq!(
                wanted(&wifi(m, None, 0), WIRELESS_SECURITY, ASK, &[]),
                None,
                "{m}"
            );
        }
        assert_eq!(wanted(&wifi("wpa-psk", None, 0), DOT1X, ASK, &[]), None);
    }

    /// An 802.1X setting with EAP methods `eap`, string or secret `keys` (a key ending in
    /// "password" is a secret) and `secret_flags`.
    fn dot1x(eap: &[&str], keys: &[(&str, &str)], secret_flags: &[(&str, u32)]) -> Settings {
        let list = eap.iter().map(|m| m.to_string()).collect();
        let mut g = HashMap::from([("eap".to_owned(), Value::List(list))]);
        for (key, v) in keys {
            let v = if key.ends_with("password") {
                Value::Secret(Zeroizing::new(v.to_string()))
            } else {
                Value::Str(v.to_string())
            };
            g.insert(key.to_string(), v);
        }
        for (key, flags) in secret_flags {
            g.insert(key.to_string(), Value::U32(*flags));
        }
        Settings(HashMap::from([(DOT1X.to_owned(), g)]))
    }

    #[test]
    fn an_eap_password_is_wanted_when_empty_refused_or_never_saved() {
        let methods = [
            ("peap", Some(("phase2-auth", "mschapv2"))),
            ("ttls", Some(("phase2-auth", "pap"))),
            ("ttls", Some(("phase2-autheap", "gtc"))),
            ("fast", Some(("phase2-auth", "gtc"))),
            ("fast", None),
            ("fast", Some(("phase2-autheap", "tls"))),
            ("md5", None),
            ("pwd", None),
            ("leap", None),
        ];
        let pw = Some(Secret::Password);
        for (eap, phase2) in methods {
            let w = |password: Option<&str>, password_flags, flags| {
                let mut keys: Vec<_> = phase2.into_iter().collect();
                keys.extend(password.map(|p| ("password", p)));
                let s = dot1x(&[eap], &keys, &[("password-flags", password_flags)]);
                wanted(&s, DOT1X, flags, &[])
            };
            assert_eq!(w(None, 0, 0), pw, "{eap:?} empty");
            assert_eq!(w(Some("pw"), 0, 0), None, "{eap:?} saved");
            assert_eq!(w(Some("pw"), 0, rules::REQUEST_NEW), pw, "{eap:?} refused");
            assert_eq!(
                w(Some("pw"), rules::NOT_SAVED, 0),
                pw,
                "{eap:?} never saved"
            );
            assert_eq!(w(Some("pw"), 0, ASK), pw, "{eap:?} interactive");
            assert_eq!(
                w(None, rules::NOT_REQUIRED, ASK),
                None,
                "{eap:?} not required"
            );
        }
    }

    #[test]
    fn a_tls_key_password_is_wanted_when_missing_and_never_counts_as_refused() {
        let outer = |password: Option<&str>, key_flags, flags| {
            let keys: Vec<_> = password
                .map(|p| ("private-key-password", p))
                .into_iter()
                .collect();
            let s = dot1x(
                &["tls"],
                &keys,
                &[("private-key-password-flags", key_flags)],
            );
            wanted(&s, DOT1X, flags, &[])
        };
        let key = Some(Secret::KeyPassword);
        assert_eq!(outer(None, 0, 0), key);
        assert_eq!(outer(Some("pw"), 0, 0), None);
        assert_eq!(
            outer(Some("pw"), 0, rules::REQUEST_NEW),
            None,
            "a key password is never refused"
        );
        assert_eq!(outer(Some("pw"), rules::NOT_SAVED, 0), key);
        assert_eq!(
            outer(Some("pw"), 0, ASK | rules::REQUEST_NEW),
            key,
            "interactive"
        );
        assert_eq!(outer(None, rules::NOT_REQUIRED, ASK), None);
        let inner = |eap: &str, password: Option<&str>, flags| {
            let mut keys = vec![("phase2-autheap", "tls")];
            keys.extend(password.map(|p| ("phase2-private-key-password", p)));
            wanted(&dot1x(&[eap], &keys, &[]), DOT1X, flags, &[])
        };
        for eap in ["peap", "ttls"] {
            assert_eq!(
                inner(eap, None, 0),
                Some(Secret::Phase2KeyPassword),
                "{eap}"
            );
            assert_eq!(inner(eap, Some("pw"), rules::REQUEST_NEW), None, "{eap}");
        }
        assert_eq!(
            Secret::Phase2KeyPassword.key(),
            "phase2-private-key-password"
        );
        assert_eq!(
            Secret::KeyPassword.flags_key(),
            "private-key-password-flags"
        );
    }

    #[test]
    fn the_first_eap_method_that_wants_its_secret_is_asked() {
        let keys = [("phase2-auth", "mschapv2"), ("private-key-password", "pw")];
        let s = dot1x(&["tls", "peap"], &keys, &[]);
        assert_eq!(wanted(&s, DOT1X, 0, &[]), Some(Secret::Password));
        let keys = [
            ("phase2-auth", "mschapv2"),
            ("private-key-password", "pw"),
            ("password", "pw"),
        ];
        let s = dot1x(&["tls", "peap"], &keys, &[]);
        assert_eq!(wanted(&s, DOT1X, 0, &[]), None);
        assert_eq!(
            wanted(&s, DOT1X, ASK, &[]),
            Some(Secret::KeyPassword),
            "the first method's"
        );
        let s = dot1x(&["peap", "tls"], &keys, &[]);
        assert_eq!(
            wanted(&s, DOT1X, ASK, &[]),
            Some(Secret::KeyPassword),
            "a stored key password, the one secret that can be found wrong, before a password"
        );
    }

    #[test]
    fn a_password_not_required_stops_the_methods_but_a_key_password_passes_on() {
        let keys = [("phase2-auth", "mschapv2")];
        let flags = [("password-flags", rules::NOT_REQUIRED)];
        let s = dot1x(&["peap", "tls"], &keys, &flags);
        assert_eq!(wanted(&s, DOT1X, ASK, &[]), None);
        let flags = [("private-key-password-flags", rules::NOT_REQUIRED)];
        let s = dot1x(&["tls", "peap"], &keys, &flags);
        assert_eq!(wanted(&s, DOT1X, 0, &[]), Some(Secret::Password));
    }

    #[test]
    fn a_raw_password_counts_as_the_password() {
        let mut s = dot1x(&["md5"], &[], &[]);
        let raw = Value::Bytes(Zeroizing::new(b"pw".to_vec()));
        s.0.get_mut(DOT1X)
            .unwrap()
            .insert("password-raw".into(), raw);
        assert_eq!(wanted(&s, DOT1X, 0, &[]), None);
        assert_eq!(
            wanted(&s, DOT1X, rules::REQUEST_NEW, &[]),
            Some(Secret::Password)
        );
    }

    #[test]
    fn hints_name_the_secret_asked() {
        let hints = |h: &[&str]| h.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let tls = dot1x(&["tls"], &[], &[("password-flags", rules::NOT_REQUIRED)]);
        assert_eq!(
            wanted(
                &tls,
                DOT1X,
                ASK,
                &hints(&["identity", "private-key-password"])
            ),
            Some(Secret::KeyPassword)
        );
        let peap = dot1x(
            &["peap"],
            &[("phase2-auth", "mschapv2"), ("password", "pw")],
            &[],
        );
        assert_eq!(
            wanted(&peap, DOT1X, 0, &hints(&["password"])),
            Some(Secret::Password)
        );
        assert_eq!(
            wanted(&peap, DOT1X, ASK, &hints(&["identity"])),
            None,
            "no identity row"
        );
        assert_eq!(
            wanted(&tls, DOT1X, ASK, &hints(&["password"])),
            None,
            "not required"
        );
    }

    #[test]
    fn sim_and_methods_without_a_secret_want_nothing() {
        for eap in [&["sim"][..], &["aka"], &["external"], &["peap"], &[]] {
            let s = dot1x(eap, &[], &[]);
            assert_eq!(
                wanted(&s, DOT1X, ASK | rules::REQUEST_NEW, &[]),
                None,
                "{eap:?}"
            );
        }
        let sim = dot1x(&["sim"], &[], &[]);
        assert_eq!(
            wanted(&sim, DOT1X, ASK, &["pin".to_owned()]),
            None,
            "a SIM PIN is not asked"
        );
    }

    /// A TLS profile (`phase2` for TLS inside PEAP) whose `on_card` objects are PKCS#11 URIs on
    /// card "Card A" (the CA on `ca_card` when given) and the rest files, with `keys` and
    /// `secret_flags` as [`dot1x`].
    fn tls_card(
        phase2: bool,
        on_card: &[&str],
        keys: &[(&str, &str)],
        secret_flags: &[(&str, u32)],
    ) -> Settings {
        tls_cards(phase2, on_card, None, keys, secret_flags)
    }

    fn tls_cards(
        phase2: bool,
        on_card: &[&str],
        ca_card: Option<&str>,
        keys: &[(&str, &str)],
        secret_flags: &[(&str, u32)],
    ) -> Settings {
        let (eap, prefix) = if phase2 {
            ("peap", "phase2-")
        } else {
            ("tls", "")
        };
        let mut keys = keys.to_vec();
        if phase2 {
            keys.push(("phase2-autheap", "tls"));
        }
        let mut s = dot1x(&[eap], &keys, secret_flags);
        let g = s.0.get_mut(DOT1X).unwrap();
        for object in ["private-key", "client-cert", "ca-cert"] {
            let card = match object {
                "ca-cert" => ca_card.unwrap_or("Card%20A"),
                _ => "Card%20A",
            };
            let uri = match on_card.contains(&object) {
                true => format!("pkcs11:token={card};object=ann\0"),
                false => "file:///etc/ann.pem\0".to_owned(),
            };
            let uri = Value::Bytes(Zeroizing::new(uri.into_bytes()));
            g.insert(format!("{prefix}{object}"), uri);
        }
        s
    }

    fn card(object: CardObject, phase2: bool) -> TlsSecret {
        (
            Secret::CardPin { object, phase2 },
            Some("Card A".to_owned()),
        )
    }

    #[test]
    fn a_smart_cards_pin_is_asked_for_each_pkcs11_object_without_a_password() {
        use CardObject::{CaCert, ClientCert, Key};
        for phase2 in [false, true] {
            let all = ["private-key", "client-cert", "ca-cert"];
            let s = tls_card(phase2, &all, &[], &[]);
            let want = [
                card(Key, phase2),
                card(ClientCert, phase2),
                card(CaCert, phase2),
            ];
            assert_eq!(
                asked(&s, DOT1X, 0, &[]),
                Some(Asked::Tls(want.to_vec())),
                "phase2 {phase2}: every object of the card"
            );
            let s = tls_card(phase2, &["private-key", "client-cert"], &[], &[]);
            assert_eq!(
                asked(&s, DOT1X, 0, &[]),
                Some(Asked::Tls(vec![
                    card(Key, phase2),
                    card(ClientCert, phase2)
                ])),
                "phase2 {phase2}: a CA in a file needs no PIN"
            );
        }
        let s = tls_card(
            false,
            &["client-cert"],
            &[("client-cert-password", "1234")],
            &[],
        );
        assert_eq!(
            asked(&s, DOT1X, 0, &[]),
            Some(Asked::One(Secret::KeyPassword)),
            "the file key's password alone"
        );
        let asked = Asked::Tls(vec![card(ClientCert, true), card(CaCert, false)]);
        assert_eq!(
            asked.keys(),
            ["phase2-client-cert-password", "ca-cert-password"]
        );
        assert_eq!(asked.pins(), [true, true]);
        assert_eq!(
            Secret::CardPin {
                object: Key,
                phase2: true
            }
            .flags_key(),
            "phase2-private-key-password-flags"
        );
    }

    #[test]
    fn a_file_key_beside_a_card_certificate_asks_both_in_one_box() {
        let key = (Secret::KeyPassword, None);
        let pin = card(CardObject::ClientCert, false);
        let s = tls_card(false, &["client-cert"], &[], &[]);
        assert_eq!(
            asked(&s, DOT1X, 0, &[]),
            Some(Asked::Tls(vec![key.clone(), pin.clone()]))
        );
        let both = [
            ("private-key-password", "pw"),
            ("client-cert-password", "1234"),
        ];
        let s = tls_card(false, &["client-cert"], &both, &[]);
        assert_eq!(
            asked(&s, DOT1X, ASK | rules::REQUEST_NEW, &[]),
            Some(Asked::Tls(vec![key.clone(), pin])),
            "which was wrong isn't known"
        );
        assert_eq!(Asked::Tls(vec![key]).pins(), [false]);
    }

    #[test]
    fn each_card_is_named_and_its_pins_follow_the_key_files_password() {
        let s = tls_cards(
            false,
            &["client-cert", "ca-cert"],
            Some("System%20Trust"),
            &[],
            &[],
        );
        let Some(Asked::Tls(secrets)) = asked(&s, DOT1X, 0, &[]) else {
            panic!("a TLS box");
        };
        let cards: Vec<Option<&str>> = secrets.iter().map(|(_, c)| c.as_deref()).collect();
        assert_eq!(cards, [None, Some("Card A"), Some("System Trust")]);
        assert_eq!(percent_decoded("a%2"), "a%2", "a cut escape stays");
    }

    #[test]
    fn a_card_pin_is_never_refused_alone_and_an_interactive_request_asks_every_one() {
        use CardObject::{ClientCert, Key};
        let pins = [
            ("private-key-password", "1234"),
            ("client-cert-password", "1234"),
        ];
        let s = tls_card(false, &["private-key", "client-cert"], &pins, &[]);
        assert_eq!(
            asked(&s, DOT1X, 0, &[]),
            None,
            "a set PIN is taken as right"
        );
        assert_eq!(asked(&s, DOT1X, rules::REQUEST_NEW, &[]), None);
        assert_eq!(
            asked(&s, DOT1X, ASK | rules::REQUEST_NEW, &[]),
            Some(Asked::Tls(vec![card(Key, false), card(ClientCert, false)])),
            "a wrong PIN was every object's"
        );
        let saved_once = [("client-cert-password-flags", rules::NOT_SAVED)];
        let s = tls_card(false, &["private-key", "client-cert"], &pins, &saved_once);
        assert_eq!(
            asked(&s, DOT1X, 0, &[]),
            Some(Asked::Tls(vec![card(ClientCert, false)]))
        );
    }

    #[test]
    fn a_card_pin_not_required_is_never_asked() {
        let flags = [("client-cert-password-flags", rules::NOT_REQUIRED)];
        let s = tls_card(false, &["private-key", "client-cert"], &[], &flags);
        assert_eq!(
            asked(&s, DOT1X, ASK, &[]),
            Some(Asked::Tls(vec![card(CardObject::Key, false)]))
        );
        let flags = [
            ("private-key-password-flags", rules::NOT_REQUIRED),
            ("client-cert-password-flags", rules::NOT_REQUIRED),
        ];
        let s = tls_card(false, &["private-key", "client-cert"], &[], &flags);
        assert_eq!(asked(&s, DOT1X, ASK, &[]), None);
    }

    #[test]
    fn a_hint_names_a_card_pin() {
        let s = tls_card(false, &["private-key"], &[], &[]);
        let asked = asked(&s, DOT1X, ASK, &hints(&["private-key-password"]));
        assert_eq!(asked, Some(Asked::Tls(vec![card(CardObject::Key, false)])));
        assert!(asked.unwrap().spends_tries());
        assert!(!Asked::One(Secret::KeyPassword).spends_tries());
    }

    /// A MACsec profile in `mode` with `cak` and its `flags`.
    fn macsec(mode: u32, cak: Option<&str>, flags: u32) -> Settings {
        let mut g = HashMap::from([
            ("mode".to_owned(), Value::U32(mode)),
            ("mka-ckn".to_owned(), Value::Str("ab".repeat(32))),
            ("mka-cak-flags".to_owned(), Value::U32(flags)),
        ]);
        if let Some(cak) = cak {
            g.insert("mka-cak".into(), Value::Secret(Zeroizing::new(cak.into())));
        }
        Settings(HashMap::from([(MACSEC.to_owned(), g)]))
    }

    #[test]
    fn a_macsec_key_is_wanted_in_psk_mode_when_missing_refused_or_never_saved() {
        let cak = "0123456789abcdef0123456789ABCDEF";
        let w = |mode, cak, own, flags| wanted(&macsec(mode, cak, own), MACSEC, flags, &[]);
        let want = Some(Secret::MacsecCak);
        assert_eq!(w(0, None, 0, 0), want);
        assert_eq!(w(0, Some(cak), 0, 0), None);
        assert_eq!(w(0, Some(cak), 0, rules::REQUEST_NEW), want, "refused");
        assert_eq!(w(0, Some(cak), rules::NOT_SAVED, 0), want);
        assert_eq!(w(0, None, rules::NOT_REQUIRED, ASK), None);
        assert_eq!(w(1, None, 0, ASK), None, "EAP mode asks through 802.1X");
        assert_eq!(Secret::MacsecCak.key(), "mka-cak");
        assert_eq!(Secret::MacsecCak.flags_key(), "mka-cak-flags");
        let carried = carried_keys(&macsec(0, Some(cak), 0), MACSEC, &[], ASK);
        assert_eq!(carried, ["mka-cak"], "no key name, which isn't secret");
    }

    #[test]
    fn a_macsec_key_is_32_hexadecimal_digits() {
        let valid = |k: &str| Secret::MacsecCak.valid(k);
        assert!(valid("0123456789abcdef0123456789ABCDEF"));
        assert!(!valid("0123456789abcdef0123456789abcde"), "31 digits");
        assert!(
            !valid(&"0".repeat(64)),
            "a 64-digit key is the key name's length"
        );
        assert!(!valid("0123456789abcdef0123456789abcdeg"));
    }

    fn carried_keys(s: &Settings, setting: &str, asked: &[&str], flags: u32) -> Vec<String> {
        let asked: Vec<String> = asked.iter().map(|k| (*k).to_owned()).collect();
        (carried(s, setting, &asked, flags).into_iter())
            .map(|(k, _)| k)
            .collect()
    }

    #[test]
    fn a_reply_that_may_box_carries_back_the_settings_other_secrets_and_a_read_none() {
        let mut tls = dot1x(
            &["tls"],
            &[
                ("identity", "ann"),
                ("private-key-password", "kp"),
                ("ca-cert-password", "ca"),
                ("client-cert-password", ""),
            ],
            &[
                ("private-key-password-flags", 1),
                ("ca-cert-password-flags", 0),
            ],
        );
        let raw = Value::Bytes(Zeroizing::new(b"raw".to_vec()));
        tls.0
            .get_mut(DOT1X)
            .unwrap()
            .insert("password-raw".into(), raw);
        let asked = [Secret::KeyPassword.key()];
        assert_eq!(
            carried_keys(&tls, DOT1X, &asked, ASK),
            ["password-raw", "ca-cert-password"],
            "no identity, no empty value"
        );
        let got = carried(&tls, DOT1X, &[asked[0].to_owned()], ASK);
        assert!(matches!(&got[0].1, Carried::Bytes(b) if b.as_slice() == b"raw"));
        assert!(matches!(&got[1].1, Carried::Text(v) if v.as_str() == "ca"));
        assert!(carried_keys(&tls, DOT1X, &asked, 0).is_empty(), "a read");

        let mut wep = wifi("none", None, 0);
        let g = wep.0.get_mut(WIRELESS_SECURITY).unwrap();
        for (key, v) in [("wep-key0", "abcde"), ("wep-key1", "fghij")] {
            g.insert(key.into(), Value::Secret(Zeroizing::new(v.into())));
        }
        assert_eq!(
            carried_keys(&wep, WIRELESS_SECURITY, &["wep-key0"], ASK),
            ["wep-key1"]
        );
        assert!(carried_keys(&wep, "vpn", &[], ASK).is_empty());
    }

    fn hints(h: &[&str]) -> Vec<String> {
        h.iter().map(|s| s.to_string()).collect()
    }

    /// A dial-up `setting` with `keys` (its secret keys as secrets) and `flags`.
    fn dial(setting: &str, keys: &[(&str, &str)], flags: &[(&str, u32)]) -> Settings {
        let mut g: HashMap<String, Value> = (keys.iter())
            .map(|(k, v)| {
                let v = match *k {
                    "password" | "pin" | "initial-eps-bearer-password" => {
                        Value::Secret(Zeroizing::new((*v).to_owned()))
                    }
                    _ => Value::Str((*v).to_owned()),
                };
                ((*k).to_owned(), v)
            })
            .collect();
        g.extend(flags.iter().map(|(k, n)| ((*k).to_owned(), Value::U32(*n))));
        Settings(HashMap::from([(setting.to_owned(), g)]))
    }

    #[test]
    fn an_adsl_password_is_wanted_like_a_pppoe_one() {
        let want = Some(Secret::AdslPassword);
        let missing = dial(ADSL, &[("username", "ann")], &[]);
        assert_eq!(wanted(&missing, ADSL, 0, &[]), want, "missing");
        let set = dial(ADSL, &[("username", "ann"), ("password", "pw")], &[]);
        assert_eq!(wanted(&set, ADSL, 0, &[]), None, "set");
        assert_eq!(wanted(&set, ADSL, rules::REQUEST_NEW, &[]), want);
        let never = dial(ADSL, &[("password", "pw")], &[("password-flags", 2)]);
        assert_eq!(wanted(&never, ADSL, 0, &[]), want, "never saved");
        let optional = dial(ADSL, &[], &[("password-flags", rules::NOT_REQUIRED)]);
        assert_eq!(wanted(&optional, ADSL, ASK | rules::REQUEST_NEW, &[]), None);
        assert_eq!(wanted(&missing, ADSL, ASK, &hints(&["password"])), want);
        assert_eq!(Secret::AdslPassword.key(), "password");
        assert_eq!(Secret::AdslPassword.flags_key(), "password-flags");
    }

    #[test]
    fn a_pppoe_password_is_wanted_when_missing_refused_or_never_saved() {
        let want = Some(Secret::DslPassword);
        let missing = dial(PPPOE, &[("username", "ann")], &[]);
        assert_eq!(wanted(&missing, PPPOE, 0, &[]), want, "missing");
        let set = dial(PPPOE, &[("username", "ann"), ("password", "pw")], &[]);
        assert_eq!(wanted(&set, PPPOE, 0, &[]), None, "set");
        assert_eq!(wanted(&set, PPPOE, rules::REQUEST_NEW, &[]), want);
        assert_eq!(
            wanted(&set, PPPOE, ASK, &[]),
            want,
            "NetworkManager's call asks"
        );
        let never = dial(PPPOE, &[("password", "pw")], &[("password-flags", 2)]);
        assert_eq!(wanted(&never, PPPOE, 0, &[]), want, "never saved");
        let optional = dial(PPPOE, &[], &[("password-flags", rules::NOT_REQUIRED)]);
        assert_eq!(
            wanted(&optional, PPPOE, ASK | rules::REQUEST_NEW, &[]),
            None
        );
        assert_eq!(wanted(&missing, PPPOE, ASK, &hints(&["password"])), want);
        assert_eq!(
            asked(&missing, PPPOE, ASK, &[]),
            Some(Asked::One(Secret::DslPassword))
        );
    }

    #[test]
    fn a_mobile_password_is_wanted_only_for_a_named_user() {
        let want = Some(Secret::MobilePassword);
        for setting in [GSM, CDMA] {
            let user = dial(setting, &[("username", "ann")], &[]);
            assert_eq!(wanted(&user, setting, 0, &[]), want, "{setting}");
            let set = dial(setting, &[("username", "ann"), ("password", "pw")], &[]);
            assert_eq!(wanted(&set, setting, 0, &[]), None, "{setting}");
            assert_eq!(wanted(&set, setting, rules::REQUEST_NEW, &[]), want);
            let nobody = dial(setting, &[], &[("password-flags", 2)]);
            let flags = ASK | rules::REQUEST_NEW;
            assert_eq!(wanted(&nobody, setting, flags, &[]), None, "no user");
            let optional = dial(
                setting,
                &[("username", "ann")],
                &[("password-flags", rules::NOT_REQUIRED)],
            );
            assert_eq!(wanted(&optional, setting, ASK, &[]), None, "{setting}");
            assert_eq!(wanted(&user, setting, ASK, &hints(&["password"])), want);
        }
    }

    #[test]
    fn a_sim_pin_is_wanted_when_networkmanager_hints_it() {
        let want = Some(Secret::SimPin);
        let keys = [("username", "ann"), ("password", "pw"), ("pin", "1234")];
        let gsm = dial(GSM, &keys, &[]);
        let pin = hints(&["pin"]);
        assert_eq!(wanted(&gsm, GSM, ASK, &pin), want, "whatever its value");
        assert_eq!(wanted(&gsm, GSM, ASK | rules::REQUEST_NEW, &pin), want);
        let locked = dial(GSM, &[], &[]);
        assert_eq!(
            wanted(&locked, GSM, ASK | rules::REQUEST_NEW, &[]),
            None,
            "never without the hint"
        );
        let cdma = dial(CDMA, &keys, &[]);
        assert_eq!(wanted(&cdma, CDMA, ASK, &pin), None, "CDMA has no SIM");
        let optional = dial(GSM, &[], &[("pin-flags", rules::NOT_REQUIRED)]);
        assert_eq!(wanted(&optional, GSM, ASK, &pin), None, "not required");
        assert_eq!(Secret::SimPin.key(), "pin");
        assert_eq!(Secret::SimPin.flags_key(), "pin-flags");
    }

    #[test]
    fn a_sim_pin_is_four_to_eight_digits() {
        for (pin, ok) in [
            ("", false),
            ("123", false),
            ("1234", true),
            ("12345678", true),
            ("123456789", false),
            ("12a4", false),
            (" 1234", false),
        ] {
            assert_eq!(Secret::SimPin.valid(pin), ok, "{pin:?}");
        }
        assert!(Secret::DslPassword.valid("x") && !Secret::MobilePassword.valid(""));
    }

    #[test]
    fn a_dial_up_reply_carries_back_the_other_secret_of_its_setting() {
        let gsm = dial(
            GSM,
            &[("username", "ann"), ("pin", "1234")],
            &[("pin-flags", 0)],
        );
        assert_eq!(carried_keys(&gsm, GSM, &["password"], ASK), ["pin"]);
        assert!(carried_keys(&gsm, GSM, &["pin"], ASK).is_empty());
        let eps = dial(GSM, &[("initial-eps-bearer-password", "eps")], &[]);
        assert_eq!(
            carried_keys(&eps, GSM, &["pin"], ASK),
            ["initial-eps-bearer-password"]
        );
        let pppoe = dial(PPPOE, &[("username", "ann"), ("password", "pw")], &[]);
        assert!(carried_keys(&pppoe, PPPOE, &["password"], ASK).is_empty());
        assert_eq!(carried_keys(&pppoe, PPPOE, &[], ASK), ["password"]);
        let cdma = dial(CDMA, &[("password", "pw")], &[]);
        assert_eq!(carried_keys(&cdma, CDMA, &[], ASK), ["password"]);
    }
}
