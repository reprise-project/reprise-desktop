//! A strict reader for NetworkManager's `a{sa{sv}}` connection dicts. It copies only the keys
//! [`kind`] names, each under its cap, and skips every other value unread. A value past its cap,
//! or of another type than its key's, makes the whole dict invalid: nothing is truncated.

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use zbus::zvariant::Type;
use zbus::{OwnedVariant, Signature};
use zeroize::Zeroizing;

use crate::need;

/// Bytes.
pub const STR_MAX: usize = 64 * 1024;
/// Bytes in an `ay`: an 802.1X blob such as a PKCS#12 key fits.
pub const BYTES_MAX: usize = 1024 * 1024;
pub const MAP_MAX: usize = 1024;
pub const LIST_MAX: usize = 256;
pub const PEERS_MAX: usize = 1024;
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

#[derive(Debug)]
pub enum Value {
    Str(String),
    Secret(Zeroizing<String>),
    U32(u32),
    List(Vec<String>),
    Bytes(Zeroizing<Vec<u8>>),
    Map(HashMap<String, Zeroizing<String>>),
    Peers(Vec<Group>),
}

pub type Group = HashMap<String, Value>;

/// Only the groups that had a read key.
#[derive(Debug, Default)]
pub struct Settings(pub HashMap<String, Group>);

impl Settings {
    pub(crate) fn get(&self, group: &str, key: &str) -> Option<&Value> {
        self.0.get(group)?.get(key)
    }

    /// "" when it is no string or secret.
    pub fn text(&self, group: &str, key: &str) -> &str {
        match self.get(group, key) {
            Some(Value::Str(s)) => s,
            Some(Value::Secret(s)) => s,
            _ => "",
        }
    }

    /// Empty when it is no list of strings.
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

    /// Empty when it is no `ay`.
    pub fn bytes(&self, group: &str, key: &str) -> &[u8] {
        match self.get(group, key) {
            Some(Value::Bytes(b)) => b,
            _ => &[],
        }
    }

    pub fn map(&self, group: &str, key: &str) -> Option<&HashMap<String, Zeroizing<String>>> {
        match self.get(group, key) {
            Some(Value::Map(m)) => Some(m),
            _ => None,
        }
    }
}

/// The first problem a read met; later ones are skipped like any unread value.
struct Problems(Cell<Option<String>>);

impl Problems {
    fn note(&self, at: &str, what: &str) {
        let first = self.0.take().unwrap_or_else(|| format!("{at} {what}"));
        self.0.set(Some(first));
    }
}

pub struct Decoded(pub Result<Settings, String>);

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

pub struct Hints(pub Result<Vec<String>, String>);

impl Type for Hints {
    const SIGNATURE: &'static Signature = <Vec<String> as Type>::SIGNATURE;
}

impl<'de> de::Deserialize<'de> for Hints {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let problems = Problems(Cell::new(None));
        let at = "hints".to_owned();
        let list = d.deserialize_seq(List { at: &at, max: HINTS_MAX, problems: &problems })?;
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
            let group = map.next_value_seed(GroupSeed { name, problems: self.0 })?;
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
            let value = map.next_value_seed(Variant { kind, at: &at, problems: self.problems })?;
            if let Some(v) = value {
                out.insert(key.to_owned(), v);
            }
        }
        Ok(out)
    }
}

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
            self.problems.note(self.at, "has the wrong type");
            return Ok(None);
        }
        let read = Read { kind: self.kind, at: self.at, problems: self.problems };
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
        self.problems.note(self.at, "is past its size limit");
        None
    }

    fn text<'de, D: Deserializer<'de>>(&self, d: D) -> Result<Option<&'de str>, D::Error> {
        let s = <&str>::deserialize(d)?;
        Ok(if s.len() <= STR_MAX { Some(s) } else { self.too_large() })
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
            self.problems.note(self.at, "is past its size limit");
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
            let seed = GroupSeed { name: PEER, problems: self.0.problems };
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

    fn read(dict: &Dict<'_>) -> Result<Settings, String> {
        let ctxt = Context::new(LE, 0);
        let bytes = to_bytes(ctxt, dict).unwrap();
        let (d, _): (Decoded, _) = bytes.deserialize().unwrap();
        d.0
    }

    fn dict<'a>(groups: &[(&'a str, Vec<(&'a str, V<'a>)>)]) -> Dict<'a> {
        groups
            .iter()
            .map(|(g, kv)| (*g, kv.iter().map(|(k, v)| (*k, v.try_clone().unwrap())).collect()))
            .collect()
    }

    #[test]
    fn the_read_keys_come_out_as_their_kind_and_the_rest_is_skipped() {
        let shown = |v: Option<&Value>| match v {
            None => "skipped".to_owned(),
            Some(Value::Str(s)) => format!("text {s}"),
            Some(Value::Secret(s)) => format!("secret {}", s.as_str()),
            Some(Value::U32(n)) => format!("{n}"),
            Some(Value::List(l)) => format!("{l:?}"),
            Some(Value::Bytes(b)) => format!("{:?}", b.as_slice()),
            Some(_) => "another kind".to_owned(),
        };
        let sent = [
            vec![
                ("connection", "id", V::from("Home"), "text Home"),
                ("connection", "uuid", V::from("u-1"), "text u-1"),
                ("connection", "type", V::from("802-11-wireless"), "text 802-11-wireless"),
                ("connection", "interface-name", V::from("ppp0"), "text ppp0"),
                ("connection", "permissions", V::from(vec!["user:ann:"]), r#"["user:ann:"]"#),
                ("connection", "timestamp", V::from(17u64), "skipped"),
                ("802-11-wireless-security", "key-mgmt", V::from("wpa-psk"), "text wpa-psk"),
                ("802-11-wireless-security", "psk", V::from("hunter22"), "secret hunter22"),
                ("802-11-wireless-security", "psk-flags", V::from(2u32), "2"),
                ("802-11-wireless-security", "proto", V::from(vec!["rsn"]), "skipped"),
                ("802-11-wireless", "ssid", V::from(b"Hi\n".to_vec()), "[72, 105, 10]"),
                ("802-11-wireless", "mode", V::from("infrastructure"), "skipped"),
                ("802-3-ethernet", "mac-address", V::from(vec![2u8, 0, 1]), "[2, 0, 1]"),
                ("802-3-ethernet", "mtu", V::from(1500u32), "skipped"),
                ("match", "path", V::from(vec!["pci-0000:01:00.0"]), r#"["pci-0000:01:00.0"]"#),
                ("802-1x", "phase2-client-cert-password", V::from("1234"), "secret 1234"),
                ("802-1x", "system-ca-certs", V::from(true), "1"),
                ("802-1x", "auth-timeout", V::from(60i32), "60"),
                ("macsec", "parent", V::from("eth0"), "text eth0"),
                ("macsec", "mode", V::from(0i32), "0"),
                ("macsec", "encrypt", V::from(true), "1"),
                ("macsec", "mka-cak", V::from("0011"), "secret 0011"),
                ("macsec", "mka-cak-flags", V::from(1u32), "1"),
                ("macsec", "mka-ckn", V::from("ab"), "text ab"),
                ("macsec", "validation", V::from(2i32), "2"),
                ("pppoe", "parent", V::from("eth0"), "text eth0"),
                ("pppoe", "service", V::from("isp"), "text isp"),
                ("pppoe", "password", V::from("pw"), "secret pw"),
                ("ppp", "refuse-pap", V::from(false), "0"),
                ("ppp", "mtu", V::from(1492u32), "skipped"),
                ("vpn", "timeout", V::from(120u32), "120"),
                ("ipv4", "method", V::from("auto"), "skipped"),
            ],
            vec![
                ("802-1x", "system-ca-certs", V::from(false), "0"),
                ("802-1x", "auth-timeout", V::from(-1i32), "0"),
            ],
        ];
        for rows in sent {
            let mut d = Dict::new();
            for (group, key, v, _) in &rows {
                d.entry(group).or_default().insert(key, v.try_clone().unwrap());
            }
            let s = read(&d).unwrap();
            for (group, key, _, want) in rows {
                assert_eq!(shown(s.get(group, key)), want, "{group}.{key}");
            }
        }
    }

    #[test]
    fn a_value_past_its_limit_refuses_the_dict_instead_of_truncating() {
        let over = [
            ("connection", "id", V::from("x".repeat(STR_MAX + 1))),
            ("802-11-wireless-security", "psk", V::from("x".repeat(STR_MAX + 1))),
            ("802-1x", "private-key", V::from(vec![0u8; BYTES_MAX + 1])),
            ("connection", "permissions", V::from(vec!["user:a"; LIST_MAX + 1])),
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
            assert_eq!(read(&d).unwrap_err(), format!("{g}.{k} is past its size limit"));
        }
        let at_limit = dict(&[
            ("connection", vec![("id", V::from("x".repeat(STR_MAX)))]),
            ("802-1x", vec![("private-key", V::from(vec![0u8; BYTES_MAX]))]),
        ]);
        let s = read(&at_limit).unwrap();
        assert_eq!(s.text("connection", "id").len(), STR_MAX);
        assert_eq!(s.bytes("802-1x", "private-key").len(), BYTES_MAX);
    }

    #[test]
    fn peers_past_their_limit_refuse_the_dict() {
        let peer =
            || HashMap::from([("public-key", V::from("k")), ("preshared-key", V::from("p"))]);
        let peers = |n: usize| V::from((0..n).map(|_| peer()).collect::<Vec<_>>());
        let d = dict(&[("wireguard", vec![("peers", peers(PEERS_MAX))])]);
        let s = read(&d).unwrap();
        let Some(Value::Peers(p)) = s.get("wireguard", "peers") else {
            panic!("peers read");
        };
        assert_eq!(p.len(), PEERS_MAX);
        assert!(matches!(p[0].get("preshared-key"), Some(Value::Secret(s)) if s.as_str() == "p"));
        let d = dict(&[("wireguard", vec![("peers", peers(PEERS_MAX + 1))])]);
        assert_eq!(read(&d).unwrap_err(), "wireguard.peers is past its size limit");
    }

    #[test]
    fn a_read_key_of_another_type_refuses_the_dict() {
        let d = dict(&[("802-11-wireless-security", vec![("psk-flags", V::from("2"))])]);
        assert_eq!(read(&d).unwrap_err(), "802-11-wireless-security.psk-flags has the wrong type");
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
        assert_eq!(hints(HINTS_MAX + 1).unwrap_err(), "hints is past its size limit");
    }

    #[test]
    fn a_secret_never_prints() {
        let d = dict(&[("802-11-wireless-security", vec![("psk", V::from("hunter22"))])]);
        let s = read(&d).unwrap();
        assert!(!format!("{s:?}").contains("hunter22"));
        let secret = Zeroizing::new("hunter22".to_owned());
        let bytes = Value::Bytes(Zeroizing::new(vec![222, 173]));
        let map = Value::Map(HashMap::from([("password".to_owned(), secret)]));
        for (value, kept) in [(bytes, "222"), (map, "hunter22")] {
            assert!(!format!("{value:?}").contains(kept));
        }
    }
}
