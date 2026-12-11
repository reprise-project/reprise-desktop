//! A strict reader for NetworkManager's `a{sa{sv}}` connection dicts. It copies only the keys
//! [`kind`] names, each under its cap, and skips every other value unread. A value past its cap,
//! or of another type than its key's, makes the whole dict [`Invalid`]: nothing is truncated.

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use zbus::zvariant::Type;
use zbus::{OwnedVariant, Signature};
use zeroize::Zeroizing;

use crate::need;

/// Bytes in a string.
pub const STR_MAX: usize = 64 * 1024;
/// Bytes in an `ay`: an 802.1X blob such as a PKCS#12 key fits.
pub const BYTES_MAX: usize = 1024 * 1024;
/// Entries in an `a{ss}`.
pub const MAP_MAX: usize = 1024;
/// Items in an `as`.
pub const LIST_MAX: usize = 256;
/// WireGuard peers.
pub const PEERS_MAX: usize = 1024;
/// `GetSecrets` hints.
pub const HINTS_MAX: usize = 256;

/// The group a WireGuard peer's keys are read under.
const PEER: &str = "wireguard.peers";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Str,
    Secret,
    U32,
    /// An `i`, read as a [`Value::U32`] with a negative one as 0.
    I32,
    /// A `b`, read as a [`Value::U32`] of 0 or 1.
    Bool,
    List,
    Bytes,
    Map,
    Peers,
}

impl Kind {
    fn signature(self) -> &'static str {
        match self {
            Kind::Str | Kind::Secret => "s",
            Kind::U32 => "u",
            Kind::I32 => "i",
            Kind::Bool => "b",
            Kind::List => "as",
            Kind::Bytes => "ay",
            Kind::Map => "a{ss}",
            Kind::Peers => "aa{sv}",
        }
    }
}

/// The keys the agent reads, by group: the connection's names and interface, the card and match
/// rules a profile may use, each method's keys, secrets and flags, PPP's authentication choices,
/// the VPN plugin's data and secrets, and the WireGuard peers.
fn kind(group: &str, key: &str) -> Option<Kind> {
    const WIFI: &str = "802-11-wireless-security";
    Some(match (group, key) {
        ("connection", "id" | "uuid" | "type") => Kind::Str,
        ("connection", "permissions") => Kind::List,
        ("connection", "interface-name") => Kind::Str,
        ("802-3-ethernet", "mac-address") => Kind::Bytes,
        ("match", "interface-name" | "path" | "driver" | "kernel-command-line") => Kind::List,
        ("pppoe", "parent" | "service" | "username") => Kind::Str,
        ("adsl", "username" | "protocol" | "encapsulation") => Kind::Str,
        ("adsl", "vpi" | "vci") => Kind::U32,
        (
            "ppp",
            "noauth" | "refuse-eap" | "refuse-pap" | "refuse-chap" | "refuse-mschap"
            | "refuse-mschapv2" | "require-mppe" | "require-mppe-128",
        ) => Kind::Bool,
        ("vpn", "service-type" | "user-name") => Kind::Str,
        ("vpn", "data" | "secrets") => Kind::Map,
        ("802-11-wireless", "ssid") => Kind::Bytes,
        (WIFI, "key-mgmt" | "auth-alg" | "leap-username") => Kind::Str,
        (WIFI, "wep-key-type" | "wep-tx-keyidx") => Kind::U32,
        ("802-1x", "eap" | "altsubject-matches" | "phase2-altsubject-matches") => Kind::List,
        (
            "802-1x",
            "phase2-auth"
            | "phase2-autheap"
            | "identity"
            | "anonymous-identity"
            | "ca-path"
            | "phase2-ca-path"
            | "domain-suffix-match"
            | "phase2-domain-suffix-match"
            | "domain-match"
            | "phase2-domain-match"
            | "subject-match"
            | "phase2-subject-match"
            | "phase1-peapver"
            | "phase1-peaplabel"
            | "phase1-fast-provisioning"
            | "pac-file",
        ) => Kind::Str,
        ("802-1x", "system-ca-certs") => Kind::Bool,
        ("802-1x", "auth-timeout") => Kind::I32,
        ("vpn", "timeout") => Kind::U32,
        (
            "802-1x",
            "private-key" | "phase2-private-key" | "password-raw" | "ca-cert" | "phase2-ca-cert"
            | "client-cert" | "phase2-client-cert",
        ) => Kind::Bytes,
        ("gsm" | "cdma", "username") | ("gsm", "sim-id") => Kind::Str,
        ("macsec", "parent" | "mka-ckn") => Kind::Str,
        ("macsec", "mode" | "port" | "validation" | "offload") => Kind::I32,
        ("macsec", "encrypt" | "send-sci") => Kind::Bool,
        (g, k) if need::secret_keys(g).contains(&k) => Kind::Secret,
        ("wireguard", "peers") => Kind::Peers,
        (PEER, "public-key") => Kind::Str,
        (PEER, "preshared-key") => Kind::Secret,
        (g, k) if k.ends_with("-flags") && (is_method(g) || g == PEER) => Kind::U32,
        _ => return None,
    })
}

/// The groups that hold a method's secrets.
fn is_method(group: &str) -> bool {
    matches!(
        group,
        "802-11-wireless-security"
            | "802-1x"
            | "wireguard"
            | "pppoe"
            | "adsl"
            | "gsm"
            | "cdma"
            | "macsec"
    )
}

/// What one read key held.
pub enum Value {
    Str(String),
    Secret(Zeroizing<String>),
    U32(u32),
    List(Vec<String>),
    Bytes(Zeroizing<Vec<u8>>),
    Map(HashMap<String, Zeroizing<String>>),
    Peers(Vec<Group>),
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Str(s) => write!(f, "{s:?}"),
            Value::Secret(_) => write!(f, "<secret>"),
            Value::U32(n) => write!(f, "{n}"),
            Value::List(l) => write!(f, "{l:?}"),
            Value::Bytes(b) => write!(f, "<{} bytes>", b.len()),
            Value::Map(m) => f.debug_set().entries(m.keys()).finish(),
            Value::Peers(p) => write!(f, "{p:?}"),
        }
    }
}

/// One setting group's read keys.
pub type Group = HashMap<String, Value>;

/// A connection dict as read: each group that had a read key.
#[derive(Debug, Default)]
pub struct Settings(pub HashMap<String, Group>);

impl Settings {
    pub(crate) fn get(&self, group: &str, key: &str) -> Option<&Value> {
        self.0.get(group)?.get(key)
    }

    /// `group.key` when it is a string or a secret, else "".
    pub fn text(&self, group: &str, key: &str) -> &str {
        match self.get(group, key) {
            Some(Value::Str(s)) => s,
            Some(Value::Secret(s)) => s,
            _ => "",
        }
    }

    /// `group.key` when it is a list of strings, else empty.
    pub fn list(&self, group: &str, key: &str) -> &[String] {
        match self.get(group, key) {
            Some(Value::List(l)) => l,
            _ => &[],
        }
    }

    /// `group.key` when it is a number, else 0, NetworkManager's default for flags.
    pub fn uint(&self, group: &str, key: &str) -> u32 {
        match self.get(group, key) {
            Some(Value::U32(n)) => *n,
            _ => 0,
        }
    }

    /// `group.key` when it is an `ay`, else empty.
    pub fn bytes(&self, group: &str, key: &str) -> &[u8] {
        match self.get(group, key) {
            Some(Value::Bytes(b)) => b,
            _ => &[],
        }
    }

    /// `group.key` when it is an `a{ss}`.
    pub fn map(&self, group: &str, key: &str) -> Option<&HashMap<String, Zeroizing<String>>> {
        match self.get(group, key) {
            Some(Value::Map(m)) => Some(m),
            _ => None,
        }
    }
}

/// Why a dict was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Invalid {
    TooLarge(String),
    WrongType(String),
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Invalid::TooLarge(at) => write!(f, "{at} is past its size limit"),
            Invalid::WrongType(at) => write!(f, "{at} has the wrong type"),
        }
    }
}

/// The first problem a read met; later ones are skipped like any unread value.
struct Problems(Cell<Option<Invalid>>);

impl Problems {
    fn note(&self, p: Invalid) {
        let first = self.0.take().unwrap_or(p);
        self.0.set(Some(first));
    }
}

/// A `GetSecrets` connection argument: the dict, or why it was refused.
pub struct Decoded(pub Result<Settings, Invalid>);

impl Type for Decoded {
    const SIGNATURE: &'static Signature =
        <HashMap<String, HashMap<String, OwnedVariant>> as Type>::SIGNATURE;
}

impl<'de> de::Deserialize<'de> for Decoded {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let problems = Problems(Cell::new(None));
        let groups = d.deserialize_map(Groups(&problems))?;
        Ok(Decoded(match problems.0.take() {
            Some(p) => Err(p),
            None => Ok(Settings(groups)),
        }))
    }
}

/// A `GetSecrets` hints argument: the hints, or why they were refused.
pub struct Hints(pub Result<Vec<String>, Invalid>);

impl Type for Hints {
    const SIGNATURE: &'static Signature = <Vec<String> as Type>::SIGNATURE;
}

impl<'de> de::Deserialize<'de> for Hints {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let problems = Problems(Cell::new(None));
        let at = "hints".to_owned();
        let list = d.deserialize_seq(List {
            at: &at,
            max: HINTS_MAX,
            problems: &problems,
        })?;
        Ok(Hints(match problems.0.take() {
            Some(p) => Err(p),
            None => Ok(list),
        }))
    }
}

struct Groups<'p>(&'p Problems);

impl<'de> Visitor<'de> for Groups<'_> {
    type Value = HashMap<String, Group>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a{sa{sv}}")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut out: HashMap<String, Group> = HashMap::new();
        while let Some(name) = map.next_key::<&str>()? {
            if !(matches!(
                name,
                "connection" | "802-11-wireless" | "802-3-ethernet" | "match" | "vpn" | "ppp"
            ) || is_method(name))
            {
                map.next_value::<IgnoredAny>()?;
                continue;
            }
            let group = map.next_value_seed(GroupSeed {
                name,
                problems: self.0,
            })?;
            out.entry(name.to_owned()).or_default().extend(group);
        }
        Ok(out)
    }
}

struct GroupSeed<'a> {
    name: &'a str,
    problems: &'a Problems,
}

impl<'de> DeserializeSeed<'de> for GroupSeed<'_> {
    type Value = Group;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Group, D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for GroupSeed<'_> {
    type Value = Group;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a{sv}")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Group, A::Error> {
        let mut out = Group::new();
        while let Some(key) = map.next_key::<&str>()? {
            let Some(kind) = kind(self.name, key) else {
                map.next_value::<IgnoredAny>()?;
                continue;
            };
            let at = format!("{}.{key}", self.name);
            let value = map.next_value_seed(Variant {
                kind,
                at: &at,
                problems: self.problems,
            })?;
            if let Some(v) = value {
                out.insert(key.to_owned(), v);
            }
        }
        Ok(out)
    }
}

/// A `v` that should hold a `kind`.
struct Variant<'a> {
    kind: Kind,
    at: &'a str,
    problems: &'a Problems,
}

impl<'de> DeserializeSeed<'de> for Variant<'_> {
    type Value = Option<Value>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Option<Value>, D::Error> {
        d.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Variant<'_> {
    type Value = Option<Value>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a variant")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Option<Value>, A::Error> {
        let signature: &str = seq
            .next_element()?
            .ok_or_else(|| de::Error::custom("a variant without a signature"))?;
        if signature != self.kind.signature() {
            seq.next_element::<IgnoredAny>()?;
            self.problems.note(Invalid::WrongType(self.at.to_owned()));
            return Ok(None);
        }
        let read = Read {
            kind: self.kind,
            at: self.at,
            problems: self.problems,
        };
        Ok(seq.next_element_seed(read)?.flatten())
    }
}

/// The value inside a variant whose signature matched its kind.
struct Read<'a> {
    kind: Kind,
    at: &'a str,
    problems: &'a Problems,
}

impl Read<'_> {
    fn too_large<T>(&self) -> Option<T> {
        self.problems.note(Invalid::TooLarge(self.at.to_owned()));
        None
    }

    fn text<'de, D: Deserializer<'de>>(&self, d: D) -> Result<Option<&'de str>, D::Error> {
        let s = <&str>::deserialize(d)?;
        Ok(if s.len() <= STR_MAX {
            Some(s)
        } else {
            self.too_large()
        })
    }
}

impl<'de> DeserializeSeed<'de> for Read<'_> {
    type Value = Option<Value>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Option<Value>, D::Error> {
        Ok(match self.kind {
            Kind::Str => self.text(d)?.map(|s| Value::Str(s.to_owned())),
            Kind::Secret => (self.text(d)?).map(|s| Value::Secret(Zeroizing::new(s.to_owned()))),
            Kind::U32 => Some(Value::U32(u32::deserialize(d)?)),
            Kind::I32 => Some(Value::U32(i32::deserialize(d)?.max(0).unsigned_abs())),
            Kind::Bool => Some(Value::U32(u32::from(bool::deserialize(d)?))),
            Kind::List => {
                let list = d.deserialize_seq(List {
                    at: self.at,
                    max: LIST_MAX,
                    problems: self.problems,
                })?;
                Some(Value::List(list))
            }
            Kind::Bytes => {
                let bytes = d.deserialize_bytes(Bytes)?;
                if bytes.len() <= BYTES_MAX {
                    Some(Value::Bytes(Zeroizing::new(bytes.to_vec())))
                } else {
                    self.too_large()
                }
            }
            Kind::Map => d.deserialize_map(Map(&self))?.map(Value::Map),
            Kind::Peers => d.deserialize_seq(Peers(&self))?.map(Value::Peers),
        })
    }
}

struct List<'a> {
    at: &'a str,
    max: usize,
    problems: &'a Problems,
}

impl<'de> Visitor<'de> for List<'_> {
    type Value = Vec<String>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("as")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<String>, A::Error> {
        let mut out = Vec::new();
        let mut over = false;
        while let Some(s) = seq.next_element::<&str>()? {
            if out.len() == self.max || s.len() > STR_MAX {
                over = true;
            }
            if !over {
                out.push(s.to_owned());
            }
        }
        if over {
            self.problems.note(Invalid::TooLarge(self.at.to_owned()));
            out.clear();
        }
        Ok(out)
    }
}

struct Bytes;

impl<'de> Visitor<'de> for Bytes {
    type Value = &'de [u8];

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ay")
    }

    fn visit_borrowed_bytes<E: de::Error>(self, v: &'de [u8]) -> Result<&'de [u8], E> {
        Ok(v)
    }
}

struct Map<'r, 'a>(&'r Read<'a>);

impl<'de> Visitor<'de> for Map<'_, '_> {
    type Value = Option<HashMap<String, Zeroizing<String>>>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a{ss}")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut out = HashMap::new();
        let mut over = false;
        while let Some((k, v)) = map.next_entry::<&str, &str>()? {
            over |= out.len() == MAP_MAX || k.len() > STR_MAX || v.len() > STR_MAX;
            if !over {
                out.insert(k.to_owned(), Zeroizing::new(v.to_owned()));
            }
        }
        Ok(if over { self.0.too_large() } else { Some(out) })
    }
}

struct Peers<'r, 'a>(&'r Read<'a>);

impl<'de> Visitor<'de> for Peers<'_, '_> {
    type Value = Option<Vec<Group>>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("aa{sv}")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut out = Vec::new();
        loop {
            if out.len() == PEERS_MAX {
                if seq.next_element::<IgnoredAny>()?.is_none() {
                    break;
                }
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                return Ok(self.0.too_large());
            }
            let seed = GroupSeed {
                name: PEER,
                problems: self.0.problems,
            };
            match seq.next_element_seed(seed)? {
                Some(peer) => out.push(peer),
                None => break,
            }
        }
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Variant as V;
    use zbus::wire::{LE, serialized::Context, to_bytes};

    type Dict<'a> = HashMap<&'a str, HashMap<&'a str, V<'a>>>;

    fn read(dict: &Dict<'_>) -> Result<Settings, Invalid> {
        let ctxt = Context::new(LE, 0);
        let bytes = to_bytes(ctxt, dict).unwrap();
        let (d, _): (Decoded, _) = bytes.deserialize().unwrap();
        d.0
    }

    fn dict<'a>(groups: &[(&'a str, Vec<(&'a str, V<'a>)>)]) -> Dict<'a> {
        groups
            .iter()
            .map(|(g, kv)| {
                (
                    *g,
                    kv.iter()
                        .map(|(k, v)| (*k, v.try_clone().unwrap()))
                        .collect(),
                )
            })
            .collect()
    }

    #[test]
    fn the_read_keys_come_out_and_the_rest_is_skipped() {
        let d = dict(&[
            (
                "connection",
                vec![
                    ("id", V::from("Home")),
                    ("uuid", V::from("u-1")),
                    ("type", V::from("802-11-wireless")),
                    ("permissions", V::from(vec!["user:ann:"])),
                    ("timestamp", V::from(17u64)),
                ],
            ),
            (
                "802-11-wireless-security",
                vec![
                    ("key-mgmt", V::from("wpa-psk")),
                    ("psk", V::from("hunter22")),
                    ("psk-flags", V::from(2u32)),
                    ("proto", V::from(vec!["rsn"])),
                ],
            ),
            (
                "802-11-wireless",
                vec![
                    ("ssid", V::from(b"Home\n".to_vec())),
                    ("mode", V::from("infrastructure")),
                ],
            ),
            ("ipv4", vec![("method", V::from("auto"))]),
        ]);
        let s = read(&d).unwrap();
        assert_eq!(s.text("connection", "id"), "Home");
        assert_eq!(s.text("connection", "uuid"), "u-1");
        assert_eq!(s.text("802-11-wireless-security", "key-mgmt"), "wpa-psk");
        assert_eq!(s.text("802-11-wireless-security", "psk"), "hunter22");
        assert_eq!(s.uint("802-11-wireless-security", "psk-flags"), 2);
        assert!(matches!(
            s.get("connection", "permissions"),
            Some(Value::List(l)) if l == &["user:ann:"]
        ));
        assert!(s.get("connection", "timestamp").is_none());
        assert!(s.get("802-11-wireless-security", "proto").is_none());
        assert_eq!(s.bytes("802-11-wireless", "ssid"), b"Home\n");
        assert!(s.get("802-11-wireless", "mode").is_none());
        assert!(!s.0.contains_key("ipv4"));
    }

    #[test]
    fn an_8021x_cert_password_is_read_as_a_secret() {
        let d = dict(&[(
            "802-1x",
            vec![("phase2-client-cert-password", V::from("1234"))],
        )]);
        let s = read(&d).unwrap();
        assert!(matches!(
            s.get("802-1x", "phase2-client-cert-password"),
            Some(Value::Secret(v)) if v.as_str() == "1234"
        ));
    }

    #[test]
    fn a_macsec_setting_is_read_with_its_key_as_a_secret() {
        let d = dict(&[(
            "macsec",
            vec![
                ("parent", V::from("eth0")),
                ("mode", V::from(0i32)),
                ("encrypt", V::from(true)),
                ("mka-cak", V::from("00112233445566778899aabbccddeeff")),
                ("mka-cak-flags", V::from(1u32)),
                ("mka-ckn", V::from("ab")),
                ("port", V::from(1i32)),
                ("validation", V::from(2i32)),
                ("send-sci", V::from(true)),
                ("offload", V::from(-1i32)),
            ],
        )]);
        let s = read(&d).unwrap();
        assert!(matches!(s.get("macsec", "mka-cak"), Some(Value::Secret(_))));
        assert_eq!(s.text("macsec", "mka-ckn"), "ab");
        assert_eq!(s.text("macsec", "parent"), "eth0");
        assert_eq!(s.uint("macsec", "mka-cak-flags"), 1);
        assert_eq!(s.uint("macsec", "encrypt"), 1);
        assert_eq!(s.uint("macsec", "validation"), 2);
    }

    #[test]
    fn a_pppoe_profile_is_read_with_its_interface_and_ppp_authentication() {
        let d = dict(&[
            ("connection", vec![("interface-name", V::from("ppp0"))]),
            (
                "pppoe",
                vec![
                    ("parent", V::from("eth0")),
                    ("service", V::from("isp")),
                    ("username", V::from("ann")),
                    ("password", V::from("pw")),
                ],
            ),
            (
                "ppp",
                vec![("refuse-pap", V::from(false)), ("mtu", V::from(1492u32))],
            ),
        ]);
        let s = read(&d).unwrap();
        assert_eq!(s.text("connection", "interface-name"), "ppp0");
        assert_eq!(s.text("pppoe", "parent"), "eth0");
        assert_eq!(s.text("pppoe", "service"), "isp");
        assert!(matches!(s.get("pppoe", "password"), Some(Value::Secret(_))));
        assert_eq!(s.get("ppp", "refuse-pap").map(|_| ()), Some(()));
        assert!(s.get("ppp", "mtu").is_none(), "a key not read is skipped");
    }

    #[test]
    fn the_card_and_match_rules_a_profile_may_use_are_read() {
        let d = dict(&[
            (
                "802-3-ethernet",
                vec![
                    ("mac-address", V::from(vec![2u8, 0, 0, 0, 0, 1])),
                    ("mtu", V::from(1500u32)),
                ],
            ),
            ("match", vec![("path", V::from(vec!["pci-0000:01:00.0"]))]),
        ]);
        let s = read(&d).unwrap();
        assert_eq!(s.bytes("802-3-ethernet", "mac-address"), [2, 0, 0, 0, 0, 1]);
        assert!(s.get("802-3-ethernet", "mtu").is_none());
        assert_eq!(s.list("match", "path"), ["pci-0000:01:00.0"]);
    }

    #[test]
    fn the_system_ca_switch_is_read_as_0_or_1() {
        let read_ca = |on: bool| {
            let d = dict(&[("802-1x", vec![("system-ca-certs", V::from(on))])]);
            read(&d).unwrap().uint("802-1x", "system-ca-certs")
        };
        assert_eq!((read_ca(false), read_ca(true)), (0, 1));
    }

    #[test]
    fn the_authentication_timeout_is_read_as_a_count_of_seconds() {
        let timeout = |t: i32| {
            let d = dict(&[("802-1x", vec![("auth-timeout", V::from(t))])]);
            read(&d).unwrap().uint("802-1x", "auth-timeout")
        };
        assert_eq!(timeout(60), 60);
        assert_eq!(timeout(-1), 0);
    }

    #[test]
    fn the_vpn_timeout_is_read_as_a_uint32_count_of_seconds() {
        let d = dict(&[("vpn", vec![("timeout", V::from(120u32))])]);
        assert_eq!(read(&d).map(|s| s.uint("vpn", "timeout")), Ok(120));
    }

    #[test]
    fn a_600_kib_key_blob_is_read_whole() {
        let blob = vec![1u8; 600 * 1024];
        let d = dict(&[("802-1x", vec![("private-key", V::from(blob.clone()))])]);
        let s = read(&d).unwrap();
        assert!(matches!(
            s.get("802-1x", "private-key"),
            Some(Value::Bytes(b)) if b.len() == blob.len()
        ));
    }

    #[test]
    fn a_value_past_its_limit_refuses_the_dict_instead_of_truncating() {
        let over = [
            ("connection", "id", V::from("x".repeat(STR_MAX + 1))),
            (
                "802-11-wireless-security",
                "psk",
                V::from("x".repeat(STR_MAX + 1)),
            ),
            ("802-1x", "private-key", V::from(vec![0u8; BYTES_MAX + 1])),
            (
                "connection",
                "permissions",
                V::from(vec!["user:a"; LIST_MAX + 1]),
            ),
            (
                "vpn",
                "data",
                V::from(
                    (0..=MAP_MAX)
                        .map(|i| (i.to_string(), "v".to_owned()))
                        .collect::<HashMap<_, _>>(),
                ),
            ),
        ];
        for (g, k, v) in over {
            let d = dict(&[(g, vec![(k, v)])]);
            assert_eq!(
                read(&d).unwrap_err(),
                Invalid::TooLarge(format!("{g}.{k}")),
                "{g}.{k}"
            );
        }
        let at_limit = dict(&[
            ("connection", vec![("id", V::from("x".repeat(STR_MAX)))]),
            (
                "802-1x",
                vec![("private-key", V::from(vec![0u8; BYTES_MAX]))],
            ),
        ]);
        assert!(read(&at_limit).is_ok(), "a value at its limit is read");
    }

    #[test]
    fn peers_past_their_limit_refuse_the_dict() {
        let peer = || {
            HashMap::from([
                ("public-key", V::from("k")),
                ("preshared-key", V::from("p")),
            ])
        };
        let peers = |n: usize| V::from((0..n).map(|_| peer()).collect::<Vec<_>>());
        let d = dict(&[("wireguard", vec![("peers", peers(PEERS_MAX))])]);
        let s = read(&d).unwrap();
        let Some(Value::Peers(p)) = s.get("wireguard", "peers") else {
            panic!("peers read");
        };
        assert_eq!(p.len(), PEERS_MAX);
        assert!(matches!(p[0].get("preshared-key"), Some(Value::Secret(s)) if s.as_str() == "p"));
        let d = dict(&[("wireguard", vec![("peers", peers(PEERS_MAX + 1))])]);
        assert_eq!(
            read(&d).unwrap_err(),
            Invalid::TooLarge("wireguard.peers".into())
        );
    }

    #[test]
    fn a_read_key_of_another_type_refuses_the_dict() {
        let d = dict(&[(
            "802-11-wireless-security",
            vec![("psk-flags", V::from("2"))],
        )]);
        assert_eq!(
            read(&d).unwrap_err(),
            Invalid::WrongType("802-11-wireless-security.psk-flags".into())
        );
    }

    #[test]
    fn hints_past_their_limit_are_refused() {
        let ctxt = Context::new(LE, 0);
        let hints = |n: usize| {
            let bytes = to_bytes(ctxt, &vec!["psk"; n]).unwrap();
            let (h, _): (Hints, _) = bytes.deserialize().unwrap();
            h.0
        };
        assert_eq!(hints(HINTS_MAX).unwrap().len(), HINTS_MAX);
        assert_eq!(
            hints(HINTS_MAX + 1).unwrap_err(),
            Invalid::TooLarge("hints".into())
        );
    }

    #[test]
    fn a_secret_never_prints() {
        let d = dict(&[(
            "802-11-wireless-security",
            vec![("psk", V::from("hunter22"))],
        )]);
        let s = read(&d).unwrap();
        assert!(!format!("{s:?}").contains("hunter22"));
    }
}
