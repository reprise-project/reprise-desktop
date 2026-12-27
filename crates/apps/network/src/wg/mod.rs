//! A WireGuard connection as the editor holds it, with the wg-quick `.conf` reader and the
//! NetworkManager settings it becomes. Nothing here touches the bus.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};

use base64::Engine;
use base64::prelude::BASE64_STANDARD as STANDARD;
use reprisebus::prop;
use reprisekit::tr;
use x25519_dalek::{X25519_BASEPOINT_BYTES, x25519};
use zbus::Variant;
use zeroize::Zeroizing;

use crate::nm::{AGENT_FLAGS, Props, Psk, agent_flags, dicts, name_servers, strings, text, uint};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Peer {
    pub public_key: String,
    pub preshared_key: Psk,
    /// Empty for a peer that only ever calls in.
    pub endpoint: String,
    pub allowed_ips: Vec<String>,
    /// Seconds; `None` sends no keepalives.
    pub keepalive: Option<u16>,
    /// The public key the profile has, which the preshared key below belongs to. Empty for a new
    /// peer.
    pub saved_key: String,
    /// NetworkManager holds a key it did not give out; an empty `preshared_key` keeps it under
    /// `saved_key`.
    pub stored_psk: bool,
    /// The flags when they leave the key to a secret agent, else 0. They go back as they were; a
    /// typed key goes with them only under AGENT_OWNED, for the agent to keep.
    pub psk_flags: u32,
    /// The key NetworkManager gave out. Unchanged under `psk_flags` and `saved_key` it goes out as
    /// flags alone; emptied, it is dropped whatever the public key.
    pub held_psk: Psk,
}

/// A `.conf` has no line for the profile's name and interface name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    pub name: String,
    pub iface: String,
    pub private_key: Psk,
    /// `10.0.0.2/24`, `fd00::2/64`; a bare address is a host route.
    pub addresses: Vec<String>,
    /// Search domains among them, as wg-quick allows.
    pub dns: Vec<String>,
    pub listen_port: Option<u16>,
    pub mtu: Option<u32>,
    /// `false`: the peers' allowed IPs add no routes. This and the two below come from an import
    /// alone; [`merge`] keeps what a saved profile has.
    pub peer_routes: Option<bool>,
    pub route_table: Option<u32>,
    pub fwmark: Option<u32>,
    pub peers: Vec<Peer>,
    /// As [`Peer::stored_psk`].
    pub stored_key: bool,
    /// As [`Peer::psk_flags`].
    pub key_flags: u32,
    /// The key a secret agent gave out under `key_flags`; unchanged, it goes out as flags alone.
    pub agent_key: Psk,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Secret<'a> {
    New(&'a str, u32),
    Kept,
    None,
    Agent(u32),
}

/// `renamed`: the agent would look for `held` under another name than the one it was saved with.
fn secret<'a>(value: &'a str, stored: bool, agent: u32, held: &str, renamed: bool) -> Secret<'a> {
    match value.trim() {
        "" if !held.trim().is_empty() => Secret::None,
        v if agent != 0 && typed(agent) && !v.is_empty() && (renamed || v != held.trim()) => {
            Secret::New(v, agent)
        }
        _ if agent != 0 => Secret::Agent(agent),
        "" if stored => Secret::Kept,
        "" => Secret::None,
        v => Secret::New(v, 0),
    }
}

/// Whether a key under flags `agent` is typed in the sheet: NetworkManager keeps it, or
/// reprise-netagent in the keyring, where a typed value replaces it through SaveSecrets.
pub fn typed(agent: u32) -> bool {
    agent == 0 || agent == crate::rules::AGENT_OWNED
}

impl Config {
    /// NetworkManager gives an update that carries no secret all the old ones back, so an unchanged
    /// key goes along when a preshared one is dropped.
    fn private_secret(&self) -> Secret<'_> {
        let own =
            secret(&self.private_key, self.stored_key, self.key_flags, &self.agent_key, false);
        match own {
            Secret::Agent(crate::rules::AGENT_OWNED)
                if !self.agent_key.trim().is_empty() && self.peers.iter().any(Peer::drops_psk) =>
            {
                Secret::New(self.agent_key.trim(), crate::rules::AGENT_OWNED)
            }
            own => own,
        }
    }
}

impl Peer {
    fn drops_psk(&self) -> bool {
        self.preshared_key.trim().is_empty() && !self.held_psk.trim().is_empty()
    }

    /// Whether an empty `preshared_key` keeps the one NetworkManager holds.
    pub fn keeps_psk(&self) -> bool {
        self.stored_psk && !self.renamed()
    }

    fn renamed(&self) -> bool {
        self.public_key.trim() != self.saved_key
    }

    fn psk_secret(&self) -> Secret<'_> {
        secret(
            &self.preshared_key,
            self.keeps_psk(),
            self.psk_flags,
            &self.held_psk,
            self.renamed(),
        )
    }
}

pub fn join(items: &[String]) -> String {
    items.join(", ")
}

pub fn split(s: &str) -> Vec<String> {
    s.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

pub fn decode_key(s: &str) -> Option<Zeroizing<[u8; 32]>> {
    // The decoder wants room for the padding too.
    let mut bytes = Zeroizing::new([0u8; 33]);
    let n = STANDARD.decode_slice(s.trim(), &mut *bytes).ok()?;
    let mut key = Zeroizing::new([0u8; 32]);
    if n != key.len() {
        return None;
    }
    key.copy_from_slice(&bytes[..n]);
    Some(key)
}

/// Clamped as `wg genkey` does.
pub fn generate_key() -> Option<Psk> {
    let mut k = Zeroizing::new([0u8; 32]);
    if let Err(e) = getrandom::fill(&mut *k) {
        log::warn!("no random bytes for a WireGuard key: {e}");
        return None;
    }
    k[0] &= 248;
    k[31] = (k[31] & 127) | 64;
    Some(STANDARD.encode(k.as_slice()).into())
}

pub fn public_key(private: &str) -> Option<String> {
    decode_key(private).map(|k| STANDARD.encode(x25519(*k, X25519_BASEPOINT_BYTES)))
}

const HOOKS: [&str; 4] = ["PreUp", "PostUp", "PreDown", "PostDown"];

/// `off` is 0, which NetworkManager takes for no mark.
fn parse_fwmark(value: &str) -> Option<u32> {
    if value.eq_ignore_ascii_case("off") {
        return Some(0);
    }
    match value.strip_prefix("0x").or(value.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => value.parse().ok(),
    }
}

/// Also names the file's [`HOOKS`], which NetworkManager cannot run. SaveConfig is skipped, and
/// anything else unknown is an error naming its line.
pub fn parse_conf(text: &str, name: &str) -> Result<(Config, Vec<&'static str>), String> {
    #[derive(PartialEq)]
    enum Section {
        None,
        Interface,
        Peer,
    }
    let mut cfg = Config { name: name.to_string(), iface: iface_for(name), ..Config::default() };
    let mut hooks = Vec::new();
    let mut section = Section::None;
    let mut seen_interface = false;
    for (n, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let at = |what: &str| tr!("wg-parse-line", number = (n + 1).to_string(), what = what);
        if line.starts_with('[') {
            section = match line.to_ascii_lowercase().as_str() {
                "[interface]" => {
                    seen_interface = true;
                    Section::Interface
                }
                "[peer]" => {
                    cfg.peers.push(Peer::default());
                    Section::Peer
                }
                _ => return Err(at(&tr!("wg-parse-section", line = line))),
            };
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(at(&tr!("wg-parse-expected")));
        };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
        let number =
            |what: &str| value.parse::<u32>().map_err(|_| at(&tr!("wg-parse-number", what = what)));
        match (&section, key.as_str()) {
            (Section::Interface, "privatekey") => cfg.private_key = Psk::new(value),
            (Section::Interface, "address") => cfg.addresses.extend(split(value)),
            (Section::Interface, "dns") => cfg.dns.extend(split(value)),
            (Section::Interface, "listenport") => {
                cfg.listen_port = Some(
                    u16::try_from(number("ListenPort")?).map_err(|_| at(&tr!("wg-parse-port")))?,
                )
            }
            (Section::Interface, "mtu") => cfg.mtu = Some(number("MTU")?),
            (Section::Interface, "table") if value.eq_ignore_ascii_case("auto") => {}
            (Section::Interface, "table") if value.eq_ignore_ascii_case("off") => {
                cfg.peer_routes = Some(false)
            }
            (Section::Interface, "table") => {
                cfg.route_table = Some(number("Table")?).filter(|&t| t != 0)
            }
            (Section::Interface, "fwmark") => {
                let mark = parse_fwmark(value)
                    .ok_or_else(|| at(&tr!("wg-parse-number", what = "FwMark")))?;
                cfg.fwmark = Some(mark).filter(|&m| m != 0)
            }
            (Section::Interface, "saveconfig") => {}
            (Section::Interface, k) if HOOKS.iter().any(|h| h.eq_ignore_ascii_case(k)) => {
                hooks.push(key)
            }
            (Section::Peer, _) => {
                let Some(peer) = cfg.peers.last_mut() else {
                    continue;
                };
                match key.as_str() {
                    "publickey" => peer.public_key = value.to_string(),
                    "presharedkey" => peer.preshared_key = Psk::new(value),
                    "endpoint" => peer.endpoint = value.to_string(),
                    "allowedips" => peer.allowed_ips.extend(split(value)),
                    "persistentkeepalive" if value.eq_ignore_ascii_case("off") => {}
                    "persistentkeepalive" => {
                        peer.keepalive = Some(
                            u16::try_from(number("PersistentKeepalive")?)
                                .map_err(|_| at(&tr!("wg-parse-keepalive")))?,
                        )
                    }
                    _ => return Err(at(&tr!("wg-parse-peer-setting", key = key.as_str()))),
                }
            }
            (Section::None, _) => return Err(at(&tr!("wg-parse-before-interface"))),
            (Section::Interface, _) => {
                return Err(at(&tr!("wg-parse-interface-setting", key = key.as_str())));
            }
        }
    }
    if !seen_interface {
        return Err(tr!("wg-parse-no-interface"));
    }
    let skipped =
        (HOOKS.into_iter()).filter(|h| hooks.iter().any(|k| h.eq_ignore_ascii_case(k))).collect();
    Ok((cfg, skipped))
}

/// `name`'s letters, digits, `-` and `_`, cut to the kernel's 15, or `wg0` when nothing is left.
pub fn iface_for(name: &str) -> String {
    let s: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(15)
        .collect();
    if s.is_empty() { "wg0".into() } else { s }
}

/// `wanted`, or the first free `wg0`, `wg1`... when `taken` holds it: NetworkManager runs one
/// connection per interface, so connecting one of two on the same name ends the other.
pub fn free_iface(wanted: &str, taken: &[String]) -> String {
    let free = |name: &str| !taken.iter().any(|t| t == name);
    if free(wanted) {
        return wanted.to_string();
    }
    (0..).map(|n| format!("wg{n}")).find(|name| free(name)).unwrap_or_default()
}

/// A bare address takes the whole width (/32, /128).
pub fn parse_cidr(s: &str) -> Option<(IpAddr, u8)> {
    let (ip, prefix) = match s.split_once('/') {
        Some((ip, p)) => (ip.parse::<IpAddr>().ok()?, Some(p.parse::<u8>().ok()?)),
        None => (s.parse::<IpAddr>().ok()?, None),
    };
    let max = if ip.is_ipv4() { 32 } else { 128 };
    match prefix {
        Some(p) if p > max => None,
        Some(p) => Some((ip, p)),
        None => Some((ip, max)),
    }
}

fn endpoint_ok(s: &str) -> bool {
    let Some((host, port)) = s.rsplit_once(':') else {
        return false;
    };
    let host_ok = match host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        Some(v6) => v6.parse::<std::net::Ipv6Addr>().is_ok(),
        None => !host.is_empty() && !host.contains(':') && !host.contains(char::is_whitespace),
    };
    host_ok && port.parse::<u16>().is_ok_and(|p| p != 0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Its id in the sheet, and its peer.
    pub field: (&'static str, Option<usize>),
    pub text: String,
}

pub fn check(cfg: &Config) -> Option<Problem> {
    let bad = |field, text: &str| Some(Problem { field, text: text.to_string() });
    if cfg.name.trim().is_empty() {
        return bad(("name", None), &tr!("ovpn-need-name"));
    }
    let iface = cfg.iface.as_str();
    if iface.is_empty()
        || iface.len() > 15
        || iface == "."
        || iface == ".."
        || iface.contains(['/', ':'])
        || iface.contains(char::is_whitespace)
    {
        return bad(("iface", None), &tr!("wg-check-iface"));
    }
    if !matches!(cfg.private_secret(), Secret::Kept | Secret::Agent(_))
        && decode_key(&cfg.private_key).is_none()
    {
        return bad(("key", None), &tr!("wg-check-private-key"));
    }
    if let Some(a) = cfg.addresses.iter().find(|a| parse_cidr(a).is_none()) {
        return bad(("addr", None), &tr!("wg-check-address", address = a.as_str()));
    }
    if let Some(d) = cfg.dns.iter().find(|d| d.contains(char::is_whitespace)) {
        return bad(("dns", None), &tr!("wg-check-dns", dns = d.as_str()));
    }
    // NetworkManager refuses a name server in a family without an address.
    let has =
        |v6| cfg.addresses.iter().any(|a| parse_cidr(a).is_some_and(|(ip, _)| ip.is_ipv6() == v6));
    for d in &cfg.dns {
        if let Some(v6) = server_ip(d).map(|ip| ip.is_ipv6()).filter(|&v6| !has(v6)) {
            let family = if v6 { "IPv6" } else { "IPv4" };
            return bad(
                ("dns", None),
                &tr!("wg-check-dns-family", dns = d.as_str(), family = family),
            );
        }
    }
    // NetworkManager carries the stored secrets over only into an update
    // that holds none, so keeping one key while changing another loses it.
    let secrets: Vec<_> = std::iter::once((("key", None), cfg.private_secret()))
        .chain(cfg.peers.iter().enumerate().map(|(i, p)| (("psk", Some(i)), p.psk_secret())))
        .collect();
    if let Some(&(field, _)) = secrets.iter().find(|(_, s)| *s == Secret::Kept)
        && secrets.iter().any(|(_, s)| matches!(s, Secret::New(..)))
    {
        return bad(field, &tr!("wg-check-kept-key"));
    }
    for (i, p) in cfg.peers.iter().enumerate() {
        let n = i + 1;
        if decode_key(&p.public_key).is_none() {
            return bad(("pk", Some(i)), &tr!("wg-check-peer-public-key", number = n.to_string()));
        }
        if matches!(p.psk_secret(), Secret::New(..)) && decode_key(&p.preshared_key).is_none() {
            return bad(("psk", Some(i)), &tr!("wg-check-peer-preshared", number = n.to_string()));
        }
        if !p.endpoint.is_empty() && !endpoint_ok(&p.endpoint) {
            return bad(
                ("endpoint", Some(i)),
                &tr!("wg-check-peer-endpoint", number = n.to_string()),
            );
        }
        if let Some(a) = p.allowed_ips.iter().find(|a| parse_cidr(a).is_none()) {
            return bad(("allowed", Some(i)), &tr!("wg-check-allowed", network = a.as_str()));
        }
    }
    None
}

pub type Settings = HashMap<String, HashMap<String, Variant<'static>>>;

/// The flags of a peer with no preshared key, so NetworkManager asks no secret agent for one, and
/// their value when a peer's settings leave them out.
const SECRET_NOT_REQUIRED: u32 = crate::rules::NOT_REQUIRED;

/// With an `owner` the profile is that login's own, else system-wide. A typed secret goes in with
/// its flags; a kept one, or one asked at each connect, as its flags alone.
pub fn settings(cfg: &Config, owner: Option<&str>) -> Settings {
    let mut connection: HashMap<String, Variant<'static>> = HashMap::from([
        ("id".to_string(), Variant::from(cfg.name.trim().to_string())),
        ("type".to_string(), Variant::from("wireguard")),
        ("interface-name".to_string(), Variant::from(cfg.iface.clone())),
        ("autoconnect".to_string(), Variant::from(false)),
    ]);
    if let Some(owner) = owner {
        connection.insert("permissions".to_string(), Variant::from(vec![format!("user:{owner}")]));
    }
    let peers: Vec<HashMap<String, Variant<'static>>> = cfg
        .peers
        .iter()
        .map(|p| {
            let mut m = HashMap::from([
                ("public-key".to_string(), Variant::from(p.public_key.trim().to_string())),
                ("allowed-ips".to_string(), Variant::from(p.allowed_ips.clone())),
            ]);
            if !p.endpoint.is_empty() {
                m.insert("endpoint".into(), Variant::from(p.endpoint.clone()));
            }
            if let Some(k) = p.keepalive {
                m.insert("persistent-keepalive".into(), Variant::from(u32::from(k)));
            }
            match p.psk_secret() {
                Secret::None => {
                    m.insert("preshared-key-flags".into(), Variant::from(SECRET_NOT_REQUIRED));
                }
                Secret::Kept => {
                    m.insert("preshared-key-flags".into(), Variant::from(0u32));
                }
                Secret::New(k, flags) => {
                    m.insert("preshared-key".into(), Variant::from(k.to_string()));
                    m.insert("preshared-key-flags".into(), Variant::from(flags));
                }
                Secret::Agent(flags) => {
                    m.insert("preshared-key-flags".into(), Variant::from(flags));
                }
            }
            m
        })
        .collect();
    let mut wireguard: HashMap<String, Variant<'static>> = HashMap::from([
        ("private-key-flags".to_string(), Variant::from(cfg.key_flags)),
        ("peers".to_string(), Variant::from(peers)),
    ]);
    if let Secret::New(k, _) = cfg.private_secret() {
        wireguard.insert("private-key".into(), Variant::from(k.to_string()));
    }
    if let Some(port) = cfg.listen_port {
        wireguard.insert("listen-port".into(), Variant::from(u32::from(port)));
    }
    if let Some(mtu) = cfg.mtu {
        wireguard.insert("mtu".into(), Variant::from(mtu));
    }
    if let Some(routes) = cfg.peer_routes {
        wireguard.insert("peer-routes".into(), Variant::from(routes));
    }
    // Left at their default, NetworkManager sends everything into the tunnel for a peer of
    // 0.0.0.0/0, whatever the two above say.
    if cfg.peer_routes == Some(false) || cfg.route_table.is_some() {
        for key in ["ip4-auto-default-route", "ip6-auto-default-route"] {
            wireguard.insert(key.into(), Variant::from(0i32));
        }
    }
    if let Some(mark) = cfg.fwmark {
        wireguard.insert("fwmark".into(), Variant::from(mark));
    }
    let (mut ipv4, mut ipv6) = ip_groups(cfg);
    if let Some(table) = cfg.route_table {
        for group in [&mut ipv4, &mut ipv6] {
            group.insert("route-table".into(), Variant::from(table));
        }
    }
    HashMap::from([
        ("connection".to_string(), connection),
        ("wireguard".to_string(), wireguard),
        ("ipv4".to_string(), ipv4),
        ("ipv6".to_string(), ipv6),
    ])
}

/// The name the secret agent gives a peer's preshared key in the `wireguard` setting.
fn psk_key(peer: &Peer) -> String {
    format!("peers.{}.preshared-key", peer.public_key.trim())
}

/// Each secret of `cfg` as the secret agent names it, with what [`settings`] sends of it.
fn secrets(cfg: &Config) -> impl Iterator<Item = (String, Secret<'_>)> {
    let peers = cfg.peers.iter().map(|p| (psk_key(p), p.psk_secret()));
    std::iter::once(("private-key".to_owned(), cfg.private_secret())).chain(peers)
}

/// The typed keys that go out under AGENT_OWNED, named as in [`typed_keys`].
pub fn agent_keys(cfg: &Config) -> Vec<String> {
    (secrets(cfg))
        .filter(|(_, s)| matches!(s, Secret::New(_, crate::rules::AGENT_OWNED)))
        .map(|(k, _)| k)
        .collect()
}

/// `keys` ([`agent_keys`]) are kept in the profile at flags 0 instead.
pub fn in_profile(mut cfg: Config, keys: &[String]) -> Config {
    if keys.iter().any(|k| k == "private-key") {
        cfg.key_flags = 0;
    }
    for p in &mut cfg.peers {
        if keys.contains(&psk_key(p)) {
            p.psk_flags = 0;
        }
    }
    cfg
}

/// The typed secrets as the secret agent names them: the setting, the key and the value.
pub fn typed_keys(cfg: &Config) -> Vec<(&'static str, String, &str)> {
    (secrets(cfg))
        .filter_map(|(k, s)| match s {
            Secret::New(v, _) => Some(("wireguard", k, v)),
            _ => None,
        })
        .collect()
}

/// The address in a `dns-data` entry (`1.1.1.1`, `1.1.1.1#one.example`, `dns+tls://1.1.1.1:853`);
/// None for a search domain.
fn server_ip(entry: &str) -> Option<IpAddr> {
    let s = entry.split('#').next()?;
    let s = s.split_once("://").map_or(s, |(_, rest)| rest);
    if let Ok(at) = s.parse::<SocketAddr>() {
        return Some(at.ip());
    }
    let s = s.trim_start_matches('[').trim_end_matches(']');
    s.split('%').next()?.parse().ok()
}

/// The search domains go on ipv4, or on ipv6 when only that has an address.
fn ip_groups(
    cfg: &Config,
) -> (HashMap<String, Variant<'static>>, HashMap<String, Variant<'static>>) {
    let (mut v4, mut v6) = (Vec::new(), Vec::new());
    for a in &cfg.addresses {
        if let Some((ip, prefix)) = parse_cidr(a) {
            let m = HashMap::from([
                ("address".to_string(), Variant::from(ip.to_string())),
                ("prefix".to_string(), Variant::from(u32::from(prefix))),
            ]);
            if ip.is_ipv4() {
                v4.push(m);
            } else {
                v6.push(m);
            }
        }
    }
    let (mut dns4, mut dns6, mut search) = (Vec::<u32>::new(), Vec::<Vec<u8>>::new(), Vec::new());
    let (mut named4, mut named6) = (Vec::new(), Vec::new());
    for d in &cfg.dns {
        match server_ip(d) {
            // A u32 in network byte order: the octets as they sit in memory.
            Some(IpAddr::V4(ip)) => {
                dns4.push(u32::from_ne_bytes(ip.octets()));
                named4.push(d.clone());
            }
            Some(IpAddr::V6(ip)) => {
                dns6.push(ip.octets().to_vec());
                named6.push(d.clone());
            }
            None => search.push(d.clone()),
        }
    }
    // `dns` holds bare addresses only.
    let servers = |bare: Variant<'static>, named: Vec<String>| match named
        .iter()
        .all(|s| s.parse::<IpAddr>().is_ok())
    {
        true => ("dns".to_string(), bare),
        false => ("dns-data".to_string(), Variant::from(named)),
    };
    let group = |addrs: Vec<HashMap<String, Variant<'static>>>, without: &'static str| {
        let mut g: HashMap<String, Variant<'static>> = HashMap::new();
        if addrs.is_empty() {
            g.insert("method".into(), Variant::from(without));
        } else {
            g.insert("method".into(), Variant::from("manual"));
            g.insert("address-data".into(), Variant::from(addrs));
        }
        g
    };
    let only6 = v4.is_empty() && !v6.is_empty();
    let mut ipv4 = group(v4, "disabled");
    let mut ipv6 = group(
        v6,
        if cfg.peers.iter().any(|p| routes_ip6(&p.allowed_ips)) { IP6_ON } else { "disabled" },
    );
    ipv4.extend([servers(Variant::from(dns4), named4)]);
    ipv6.extend([servers(Variant::from(dns6), named6)]);
    let searching = if only6 { &mut ipv6 } else { &mut ipv4 };
    searching.insert("dns-search".into(), Variant::from(search));
    (ipv4, ipv6)
}

/// The `ipv6.method` of a tunnel without an IPv6 address whose peers take IPv6 traffic. With
/// "disabled" the kernel refuses their routes, and that traffic leaves outside the tunnel.
const IP6_ON: &str = "link-local";

fn routes_ip6(allowed_ips: &[String]) -> bool {
    allowed_ips.iter().any(|a| parse_cidr(a).is_some_and(|(ip, _)| ip.is_ipv6()))
}

/// Why IPv6 traffic goes past a WireGuard tunnel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ip6Outside {
    /// The fault that [`IP6_ON`] tells of.
    Off,
    /// Its peers take all IPv4 traffic and no IPv6.
    NotRouted,
}

/// `route`: this computer has a default IPv6 route that is no tunnel's.
pub fn ip6_outside(settings: &HashMap<String, Props>, route: bool) -> Option<Ip6Outside> {
    let (wg, ip6) = (settings.get("wireguard")?, settings.get("ipv6")?);
    if !prop(wg, "peer-routes").unwrap_or(true) {
        return None;
    }
    let allowed: Vec<String> =
        dicts(wg, "peers").iter().flat_map(|p| strings(p, "allowed-ips")).collect();
    if routes_ip6(&allowed) {
        return (text(ip6, "method") == "disabled").then_some(Ip6Outside::Off);
    }
    // Rules of the person's own pick what goes into a routing table of the tunnel's own, and
    // NetworkManager adds no route for 0.0.0.0/0 beside `never-default`.
    let partial = settings.get("ipv4").is_some_and(|ip4| {
        uint(ip4, "route-table") != 0 || prop(ip4, "never-default").unwrap_or(false)
    });
    (route && !partial && routes_all_ip4(&allowed)).then_some(Ip6Outside::NotRouted)
}

/// By 0.0.0.0/0 or its two halves.
fn routes_all_ip4(allowed_ips: &[String]) -> bool {
    let half = |upper: bool| {
        allowed_ips.iter().any(|a| match parse_cidr(a) {
            Some((IpAddr::V4(ip), prefix)) => {
                prefix == 0 || prefix == 1 && (ip.octets()[0] >= 128) == upper
            }
            _ => false,
        })
    };
    half(false) && half(true)
}

pub fn with_ip6(current: HashMap<String, Props>) -> Settings {
    let mut out = crate::nm::owned_to_values(current);
    out.entry("ipv6".into()).or_default().insert("method".into(), Variant::from(IP6_ON));
    out
}

/// The keys [`settings`] owns: an edit replaces these, and everything else in the profile stays.
/// NetworkManager would read `addresses`, the old form of `address-data`, in its place.
const OWNED: &[(&str, &[&str])] = &[
    ("connection", &["id", "interface-name", "autoconnect", "permissions"]),
    ("wireguard", &["private-key", "private-key-flags", "peers", "listen-port", "mtu"]),
    ("ipv4", &["method", "addresses", "address-data", "dns", "dns-data", "dns-search"]),
    ("ipv6", &["method", "addresses", "address-data", "dns", "dns-data", "dns-search"]),
];

/// `connection.autoconnect` and `permissions` stay: the editor shows neither. The name servers keep
/// the form the profile holds, `dns-data` or `dns`.
pub fn merge(current: HashMap<String, Props>, mut new: Settings) -> Settings {
    let mut out = crate::nm::owned_to_values(current);
    if let Some(c) = new.get_mut("connection") {
        c.remove("autoconnect");
        c.remove("permissions");
    }
    for (group, keys) in OWNED {
        let Some(mut fresh) = new.remove(*group) else {
            continue;
        };
        let g = out.entry(group.to_string()).or_default();
        if g.contains_key("dns-data")
            && let Some(Ok(bare)) = fresh.remove("dns").map(|v| v.try_to_owned())
        {
            let servers = name_servers(&Props::from([("dns".to_string(), bare)]));
            fresh.insert("dns-data".into(), Variant::from(servers));
        }
        for k in *keys {
            if !matches!(*k, "autoconnect" | "permissions") {
                g.remove(*k);
            }
        }
        g.extend(fresh);
        // NetworkManager refuses a gateway without an address.
        if !g.contains_key("address-data") {
            g.remove("gateway");
        }
    }
    out
}

/// `secrets` is the `wireguard` group's `GetSecrets`. Without it the key fields come back empty,
/// marked stored where the flags say NetworkManager keeps one.
pub fn from_settings(
    settings: &HashMap<String, Props>,
    secrets: Option<&HashMap<String, Props>>,
) -> Config {
    let empty = Props::new();
    let group = |name: &str| settings.get(name).unwrap_or(&empty);
    let conn = group("connection");
    let wg = group("wireguard");
    let secret = secrets.and_then(|s| s.get("wireguard"));
    let key_flags = agent_flags(uint(wg, "private-key-flags"));
    let secret_peers: HashMap<String, String> = secret
        .map(|s| {
            dicts(s, "peers")
                .iter()
                .map(|p| (text(p, "public-key"), text(p, "preshared-key")))
                .collect()
        })
        .unwrap_or_default();
    let peers = dicts(wg, "peers")
        .iter()
        .map(|p| {
            let public_key = text(p, "public-key");
            let flags = prop(p, "preshared-key-flags").unwrap_or(SECRET_NOT_REQUIRED);
            let preshared_key =
                Psk::new(secret_peers.get(&public_key).map(String::as_str).unwrap_or_default());
            let psk_flags = agent_flags(flags);
            Peer {
                stored_psk: secrets.is_none() && flags & (AGENT_FLAGS | SECRET_NOT_REQUIRED) == 0,
                held_psk: preshared_key.clone(),
                preshared_key,
                psk_flags,
                saved_key: public_key.clone(),
                public_key,
                endpoint: text(p, "endpoint"),
                allowed_ips: strings(p, "allowed-ips"),
                keepalive: prop::<u32>(p, "persistent-keepalive")
                    .filter(|&k| k != 0)
                    .and_then(|k| u16::try_from(k).ok()),
            }
        })
        .collect();
    let mut addresses = Vec::new();
    let mut dns = Vec::new();
    for fam in ["ipv4", "ipv6"] {
        let g = group(fam);
        for a in dicts(g, "address-data") {
            addresses.push(format!("{}/{}", text(&a, "address"), uint(&a, "prefix")));
        }
        dns.extend(name_servers(g));
    }
    for d in ["ipv4", "ipv6"].iter().flat_map(|fam| strings(group(fam), "dns-search")) {
        if !dns.contains(&d) {
            dns.push(d);
        }
    }
    let private_key = Psk::new(&secret.map(|s| text(s, "private-key")).unwrap_or_default());
    Config {
        name: text(conn, "id"),
        iface: text(conn, "interface-name"),
        agent_key: if key_flags != 0 { private_key.clone() } else { Psk::default() },
        private_key,
        addresses,
        dns,
        listen_port: prop::<u32>(wg, "listen-port")
            .filter(|&p| p != 0)
            .and_then(|p| u16::try_from(p).ok()),
        mtu: prop(wg, "mtu").filter(|&m: &u32| m != 0),
        peer_routes: None,
        route_table: None,
        fwmark: None,
        peers,
        stored_key: secrets.is_none() && key_flags == 0,
        key_flags,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_A: &str = "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=";
    const KEY_B: &str = "xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=";

    #[test]
    fn a_key_round_trips_through_base64() {
        let k = decode_key(KEY_A).expect("a valid key");
        assert_eq!(STANDARD.encode(k.as_slice()), KEY_A);
        assert_eq!(decode_key("short"), None);
        assert_eq!(decode_key(&KEY_A.replace('=', "A")), None, "no padding");
        assert_eq!(
            decode_key("yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmn="),
            None,
            "the last character carries bits past the 32 bytes"
        );
    }

    #[test]
    fn the_public_key_follows_from_the_private_one() {
        // By `wg pubkey` of wireguard-tools 1.0.20250521; the first is not clamped, as a key from
        // another program may be.
        for (private, public) in [
            (
                "BwAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAIA=",
                "L+V9o0fNYkMVKNqsX7spBzD/9oSvxM/C7ZCZX1jLO3Q=",
            ),
            (
                "gP7FGvcYDiYe6Y/uDSkC1pjSOAk4cwFN7Ej5yXCESVY=",
                "UYLb6w13p1m6g0ZY4eQZRZXhrlihVKdSWUjDBsHlHXE=",
            ),
            (KEY_A, "HIgo9xNzJMWLKASShiTqIybxZ0U3wGLiUeJ1PKf8ykw="),
        ] {
            assert_eq!(public_key(private).as_deref(), Some(public));
        }
        assert_eq!(public_key("not a key"), None);
    }

    #[test]
    fn a_generated_key_is_clamped_and_unique() {
        let a = generate_key().unwrap();
        let b = generate_key().unwrap();
        assert_ne!(a, b);
        let k = decode_key(&a).unwrap();
        assert_eq!(k[0] & 7, 0);
        assert_eq!(k[31] & 0xc0, 0x40, "bit 254 set, bit 255 clear");
        assert!(public_key(&a).is_some());
    }

    const CONF: &str = "\
# home tunnel
[Interface]
PrivateKey = yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=
Address = 10.192.122.3/24, fd00::3/64
Address = 10.10.0.1/16
DNS = 10.192.122.1, home.lan
ListenPort = 51820
Table = 1234
FwMark = 0xca6c
SaveConfig = true
PreDown = iptables -D FORWARD -i %i -j ACCEPT
PostUp = iptables -A FORWARD -i %i -j ACCEPT
PostUp = iptables -A OUTPUT ! -o %i -j REJECT

[Peer]
PublicKey = xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=
Endpoint = 192.95.5.67:1234
AllowedIPs = 10.192.122.3/32, 10.192.124.1/24
PersistentKeepalive = 25

[Peer]
PublicKey = TrMvSoP4jYQlY6RIzBgbssQqY3vxI2Pi+y71lOWWXX0=
PresharedKey = yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=
AllowedIPs = 0.0.0.0/0
";

    #[test]
    fn a_conf_file_reads_into_a_connection() {
        let (c, skipped) = parse_conf(CONF, "home tunnel").unwrap();
        assert_eq!(skipped, ["PostUp", "PreDown"]);
        assert_eq!(c.name, "home tunnel");
        assert_eq!(c.iface, "hometunnel");
        assert_eq!(&*c.private_key, KEY_A);
        assert_eq!(c.addresses, ["10.192.122.3/24", "fd00::3/64", "10.10.0.1/16"]);
        assert_eq!(c.dns, ["10.192.122.1", "home.lan"]);
        assert_eq!(c.listen_port, Some(51820));
        assert_eq!(c.peers.len(), 2);
        assert_eq!(c.peers[0].public_key, KEY_B);
        assert_eq!(c.peers[0].endpoint, "192.95.5.67:1234");
        assert_eq!(c.peers[0].allowed_ips, ["10.192.122.3/32", "10.192.124.1/24"]);
        assert_eq!(c.peers[0].keepalive, Some(25));
        assert_eq!(&*c.peers[1].preshared_key, KEY_A);
        assert_eq!(c.peers[1].endpoint, "");
        assert_eq!(check(&c), None);
    }

    #[test]
    fn a_conf_files_routing_lines_go_into_the_profile() {
        let read = |lines: &str| {
            let text = format!("[Interface]\nAddress = 10.0.0.2/24\n{lines}\n");
            let s = settings(&parse_conf(&text, "away").unwrap().0, None);
            let of = |group: &str, key: &str| s[group].get(key).cloned();
            (
                of("wireguard", "peer-routes"),
                of("wireguard", "fwmark"),
                [of("ipv4", "route-table"), of("ipv6", "route-table")],
                ["ip4-auto-default-route", "ip6-auto-default-route"].map(|k| of("wireguard", k)),
            )
        };
        let none = (None, None, [None, None], [None, None]);
        let off = || [Some(Variant::from(0i32)), Some(Variant::from(0i32))];
        assert_eq!(read(""), none);
        assert_eq!(read("Table = auto\nFwMark = off"), none);
        let table = Some(Variant::from(1234u32));
        assert_eq!(
            read("Table = 1234\nFwMark = 0xca6c"),
            (None, Some(Variant::from(0xca6cu32)), [table.clone(), table], off())
        );
        assert_eq!(
            read("Table = OFF\nFwMark = 51820"),
            (Some(Variant::from(false)), Some(Variant::from(51820u32)), [None, None], off())
        );
        let imported = parse_conf("[Interface]\nTable = 1234\n", "away").unwrap().0;
        let saved: HashMap<String, Props> = (settings(&imported, None).into_iter())
            .map(|(group, keys)| {
                let keys = keys.into_iter().map(|(k, v)| (k, v.try_to_owned().unwrap()));
                (group, keys.collect())
            })
            .collect();
        let edited = settings(&from_settings(&saved, None), None);
        let wg = &merge(saved, edited)["wireguard"];
        assert_eq!(
            ["ip4-auto-default-route", "ip6-auto-default-route"].map(|k| wg.get(k).cloned()),
            off()
        );
        for bad in ["Table = main", "FwMark = 0xzz"] {
            let text = format!("[Interface]\n{bad}\n");
            assert!(parse_conf(&text, "away").is_err(), "{bad}");
        }
    }

    #[test]
    fn a_broken_conf_names_its_line() {
        assert_eq!(
            parse_conf("[Interface]\nPrivateKey\n", "x"),
            Err("Line 2: expected Key = Value.".into())
        );
        assert_eq!(
            parse_conf("[Interface]\nFoo = 1\n", "x"),
            Err("Line 2: foo is not an interface setting.".into())
        );
        assert_eq!(parse_conf("[Peer]\nPublicKey = a\n", "x"), Err(tr!("wg-parse-no-interface")));
        assert_eq!(
            parse_conf("client\ndev tun\n", "x"),
            Err("Line 1: expected Key = Value.".into()),
            "an OpenVPN file is no WireGuard one"
        );
    }

    fn good() -> Config {
        Config {
            name: "Away".into(),
            iface: "wg0".into(),
            private_key: Psk::new(KEY_A),
            addresses: vec!["10.0.0.2/24".into()],
            peers: vec![Peer {
                public_key: KEY_B.into(),
                endpoint: "vpn.example.org:51820".into(),
                allowed_ips: vec!["0.0.0.0/0".into(), "::/0".into()],
                ..Peer::default()
            }],
            ..Config::default()
        }
    }

    #[test]
    fn check_names_the_first_bad_field() {
        assert_eq!(check(&good()), None);
        let field = |f: fn(&mut Config)| {
            let mut c = good();
            f(&mut c);
            check(&c).map(|p| p.field)
        };
        assert_eq!(field(|c| c.name.clear()), Some(("name", None)));
        assert_eq!(field(|c| c.iface = "a/b".into()), Some(("iface", None)));
        assert_eq!(field(|c| c.iface = "sixteen-chars-xx".into()), Some(("iface", None)));
        assert_eq!(field(|c| c.private_key = Psk::new("")), Some(("key", None)));
        assert_eq!(field(|c| c.addresses = vec!["10.0.0.300/24".into()]), Some(("addr", None)));
        assert_eq!(field(|c| c.addresses = vec!["10.0.0.1/33".into()]), Some(("addr", None)));
        assert_eq!(field(|c| c.dns = vec!["10.0.0.1".into(), "corp".into()]), None);
        assert_eq!(
            field(|c| c.dns = vec!["fd00::1".into()]),
            Some(("dns", None)),
            "no IPv6 address"
        );
        assert_eq!(field(|c| c.peers[0].public_key = "nope".into()), Some(("pk", Some(0))));
        assert_eq!(
            field(|c| c.peers[0].endpoint = "vpn.example.org".into()),
            Some(("endpoint", Some(0)))
        );
        assert_eq!(field(|c| c.peers[0].endpoint = "[fd00::1]:51820".into()), None);
        assert_eq!(
            field(|c| c.peers[0].allowed_ips = vec!["everything".into()]),
            Some(("allowed", Some(0)))
        );
    }

    #[test]
    fn the_settings_carry_every_field() {
        let mut c = good();
        c.dns = vec!["1.1.1.1".into(), "2606:4700::1111".into(), "corp".into()];
        c.addresses.push("fd00::2/64".into());
        c.listen_port = Some(51820);
        c.peers[0].keepalive = Some(25);
        let s = settings(&c, Some("alice"));
        assert_eq!(s["connection"]["type"], Variant::from("wireguard"));
        assert_eq!(s["connection"]["interface-name"], Variant::from("wg0"));
        assert_eq!(s["connection"]["permissions"], Variant::from(vec!["user:alice".to_string()]));
        assert_eq!(s["wireguard"]["private-key"], Variant::from(KEY_A));
        assert_eq!(s["wireguard"]["listen-port"], Variant::from(51820u32));
        assert_eq!(s["ipv4"]["method"], Variant::from("manual"));
        assert_eq!(s["ipv6"]["method"], Variant::from("manual"));
        assert_eq!(
            s["ipv4"]["dns"],
            Variant::from(vec![u32::from_ne_bytes([1, 1, 1, 1])]),
            "1.1.1.1 in network byte order"
        );
        assert_eq!(s["ipv4"]["dns-search"], Variant::from(vec!["corp".to_string()]));
        let owned = |s: &Settings| -> HashMap<String, Props> {
            s.iter()
                .map(|(g, m)| {
                    let m = m.iter().map(|(k, v)| (k.clone(), v.try_to_owned().unwrap())).collect();
                    (g.clone(), m)
                })
                .collect()
        };
        let all = owned(&s);
        let back = from_settings(&all, Some(&all));
        c.peers[0].saved_key = KEY_B.into();
        assert_eq!(back, c);
        let mut only6 = c.clone();
        only6.addresses.remove(0);
        only6.dns.remove(0);
        let s = settings(&only6, None);
        assert!(!s["ipv4"].contains_key("dns-search"), "refused beside a disabled method");
        let s = owned(&s);
        assert_eq!(from_settings(&s, Some(&s)), only6);
        let keyless = from_settings(&all, None);
        assert_eq!(&*keyless.private_key, "");
        assert_eq!(keyless.peers[0].public_key, KEY_B);
    }

    #[test]
    fn a_peer_without_a_preshared_key_needs_none() {
        let s = settings(&good(), None);
        assert!(!s["connection"].contains_key("permissions"));
        let peers =
            Vec::<HashMap<String, Variant>>::try_from(s["wireguard"]["peers"].clone()).unwrap();
        assert_eq!(peers[0]["preshared-key-flags"], Variant::from(4u32));
        assert!(!peers[0].contains_key("preshared-key"));
    }

    #[test]
    fn a_saved_tunnel_is_told_apart_whose_peers_ipv6_goes_outside_until_ipv6_is_on() {
        let saved = |method: &str, allowed: &[&str], routes: Option<bool>, ip4: &str| {
            let v = |x: Variant<'static>| x.try_to_owned().unwrap();
            let allowed: Vec<String> = allowed.iter().map(|a| a.to_string()).collect();
            let peer = HashMap::from([("allowed-ips".to_string(), Variant::from(allowed))]);
            let mut wg = Props::from([("peers".to_string(), v(Variant::from(vec![peer])))]);
            wg.extend(routes.map(|on| ("peer-routes".to_string(), v(Variant::from(on)))));
            let ip6 = Props::from([
                ("method".to_string(), v(Variant::from(method.to_string()))),
                ("dns-search".to_string(), v(Variant::from(vec!["corp".to_string()]))),
            ]);
            let set = [("route-table", Variant::from(1234u32)), ("never-default", true.into())];
            let ip4 = (set.into_iter().filter(|(key, _)| *key == ip4))
                .map(|(key, x)| (key.to_string(), v(x)))
                .collect();
            let groups = [("wireguard", wg), ("ipv4", ip4), ("ipv6", ip6)];
            HashMap::from(groups.map(|(name, group)| (name.to_string(), group)))
        };
        let all = ["0.0.0.0/0", "::/0"];
        let (off, not_routed) = (Some(Ip6Outside::Off), Some(Ip6Outside::NotRouted));
        for (method, allowed, routes, ip4, outside) in [
            ("disabled", &all[..], None, "", off),
            ("disabled", &all, Some(true), "", off),
            ("disabled", &["2001:db8::/32"], None, "", off),
            ("disabled", &all, Some(false), "", None),
            ("link-local", &all, None, "", None),
            ("manual", &all, None, "", None),
            ("disabled", &["10.8.0.0/24", "0.0.0.0/0"], None, "", not_routed),
            ("manual", &["0.0.0.0/0"], None, "", not_routed),
            ("disabled", &["0.0.0.0/1", "128.0.0.0/1"], None, "", not_routed),
            ("disabled", &["0.0.0.0/1", "10.0.0.0/1"], None, "", None),
            ("disabled", &["0.0.0.0/0"], Some(false), "", None),
            ("disabled", &["0.0.0.0/0"], None, "route-table", None),
            ("disabled", &["0.0.0.0/0"], None, "never-default", None),
        ] {
            let s = saved(method, allowed, routes, ip4);
            let row = format!("{method} {allowed:?} {routes:?} {ip4}");
            assert_eq!(ip6_outside(&s, true), outside, "{row}");
            assert_eq!(ip6_outside(&s, false), outside.filter(|o| Some(*o) == off), "{row}");
        }
        assert_eq!(ip6_outside(&HashMap::new(), true), None, "no tunnel");
        let on = with_ip6(saved("disabled", &all, None, ""));
        assert_eq!(on["ipv6"]["method"], Variant::from("link-local"));
        assert_eq!(on["ipv6"]["dns-search"], Variant::from(vec!["corp".to_string()]));
        assert!(on["wireguard"].contains_key("peers"));
    }

    #[test]
    fn a_family_without_an_address_keeps_the_routes_of_its_peers_in_the_tunnel() {
        let (v4, v6) = ("10.0.0.2/32", "fd00::2/128");
        let (all4, all6) = ("0.0.0.0/0", "::/0");
        for (addresses, allowed, methods) in [
            (&[v4][..], &[all4, all6][..], ["manual", "link-local"]),
            (&[v4], &[all4, "2001:db8::/32"], ["manual", "link-local"]),
            (&[v4], &[all4], ["manual", "disabled"]),
            (&[v6], &[all4, all6], ["disabled", "manual"]),
            (&[v4, v6], &[all4, all6], ["manual", "manual"]),
        ] {
            let mut c = good();
            c.addresses = addresses.iter().map(|a| a.to_string()).collect();
            c.peers[0].allowed_ips.clear();
            let allowed_ips = allowed.iter().map(|a| a.to_string()).collect();
            c.peers.push(Peer { allowed_ips, ..Peer::default() });
            let s = settings(&c, None);
            assert_eq!(
                [&s["ipv4"]["method"], &s["ipv6"]["method"]],
                methods.map(Variant::from).each_ref(),
                "{addresses:?} with {allowed:?}"
            );
        }
    }

    fn kept() -> Config {
        let mut c = good();
        c.private_key = Psk::new("");
        c.stored_key = true;
        c.peers[0].stored_psk = true;
        c.peers[0].saved_key = c.peers[0].public_key.clone();
        c
    }

    #[test]
    fn kept_keys_go_out_as_flags_alone() {
        assert_eq!(check(&kept()), None);
        let s = settings(&kept(), None);
        assert!(!s["wireguard"].contains_key("private-key"));
        assert_eq!(s["wireguard"]["private-key-flags"], Variant::from(0u32));
        let peers =
            Vec::<HashMap<String, Variant>>::try_from(s["wireguard"]["peers"].clone()).unwrap();
        assert!(!peers[0].contains_key("preshared-key"));
        assert_eq!(
            peers[0]["preshared-key-flags"],
            Variant::from(0u32),
            "a kept preshared key stays required"
        );
    }

    #[test]
    fn keys_asked_at_each_connect_are_never_written_and_keep_their_flags() {
        let mut c = good();
        c.key_flags = 2;
        c.peers[0].psk_flags = 1;
        assert_eq!(check(&c), None);
        let s = settings(&c, None);
        assert!(!s["wireguard"].contains_key("private-key"));
        assert_eq!(s["wireguard"]["private-key-flags"], Variant::from(2u32));
        let peers =
            Vec::<HashMap<String, Variant>>::try_from(s["wireguard"]["peers"].clone()).unwrap();
        assert!(!peers[0].contains_key("preshared-key"));
        assert_eq!(peers[0]["preshared-key-flags"], Variant::from(1u32));
        c.private_key = Psk::new("");
        assert_eq!(check(&c), None, "an agent's key needs none typed");
    }

    #[test]
    fn a_key_typed_for_the_agent_goes_out_with_its_value_and_flags_1() {
        let mut c = good();
        c.key_flags = 1;
        c.peers[0].psk_flags = 1;
        c.peers[0].preshared_key = Psk::new(KEY_B);
        assert_eq!(check(&c), None);
        let s = settings(&c, None);
        assert_eq!(s["wireguard"]["private-key"], Variant::from(KEY_A));
        assert_eq!(s["wireguard"]["private-key-flags"], Variant::from(1u32));
        let peers =
            Vec::<HashMap<String, Variant>>::try_from(s["wireguard"]["peers"].clone()).unwrap();
        assert_eq!(peers[0]["preshared-key"], Variant::from(KEY_B));
        assert_eq!(peers[0]["preshared-key-flags"], Variant::from(1u32));
        c.private_key = Psk::new("not a key");
        assert_eq!(check(&c).map(|p| p.field), Some(("key", None)));
        let mut c = kept();
        c.key_flags = 1;
        c.stored_key = false;
        c.private_key = Psk::new(KEY_A);
        assert_eq!(
            check(&c).map(|p| p.field),
            Some(("psk", Some(0))),
            "a typed agent key is a secret in the update, so a kept one beside it is lost"
        );
    }

    #[test]
    fn a_key_the_agent_gave_out_goes_back_as_flags_alone_until_it_changes() {
        let v = |x: Variant<'static>| x.try_to_owned().unwrap();
        let peer = |key: (&str, Variant<'static>)| {
            v(Variant::from(vec![HashMap::from([
                ("public-key".to_string(), v(Variant::from(KEY_B))),
                (key.0.to_string(), v(key.1)),
            ])]))
        };
        let profile = HashMap::from([(
            "wireguard".to_string(),
            HashMap::from([
                ("private-key-flags".to_string(), v(Variant::from(1u32))),
                ("peers".to_string(), peer(("preshared-key-flags", Variant::from(1u32)))),
            ]),
        )]);
        let secrets = HashMap::from([(
            "wireguard".to_string(),
            HashMap::from([
                ("private-key".to_string(), v(Variant::from(KEY_A))),
                ("peers".to_string(), peer(("preshared-key", Variant::from(KEY_A)))),
            ]),
        )]);
        let c = from_settings(&profile, Some(&secrets));
        assert_eq!((&*c.private_key, &*c.peers[0].preshared_key), (KEY_A, KEY_A));
        assert!(agent_keys(&c).is_empty(), "the agent's own keys are not typed");
        assert!(typed_keys(&c).is_empty());
        let s = settings(&c, None);
        assert!(!s["wireguard"].contains_key("private-key"));
        assert_eq!(s["wireguard"]["private-key-flags"], Variant::from(1u32));
        let peers =
            Vec::<HashMap<String, Variant>>::try_from(s["wireguard"]["peers"].clone()).unwrap();
        assert!(!peers[0].contains_key("preshared-key"));
        assert_eq!(peers[0]["preshared-key-flags"], Variant::from(1u32));
        let mut psk = c.clone();
        psk.peers[0].preshared_key = Psk::new(KEY_B);
        assert_eq!(
            agent_keys(&psk),
            [format!("peers.{KEY_B}.preshared-key")],
            "a changed preshared key is typed"
        );
        let mut key = c.clone();
        key.private_key = Psk::new(KEY_B);
        assert_eq!(agent_keys(&key), ["private-key"], "a changed private key is typed");
        assert_eq!(typed_keys(&key).len(), 1);

        let c = Config { name: "Office".into(), iface: "wg0".into(), ..c };
        let mut gone = c.clone();
        gone.private_key = Psk::new("");
        assert_eq!(
            check(&gone).map(|p| p.field),
            Some(("key", None)),
            "a cleared private key is refused"
        );
        let mut gone = c;
        gone.peers[0].preshared_key = Psk::new("");
        assert_eq!(check(&gone), None);
        assert_drops_psk(&gone);
    }

    /// The preshared key of `c`'s peer goes out as not required, beside the private key's value: an
    /// update with no secret in it gets the old ones back.
    fn assert_drops_psk(c: &Config) {
        let s = settings(c, None);
        let peers =
            Vec::<HashMap<String, Variant>>::try_from(s["wireguard"]["peers"].clone()).unwrap();
        assert!(!peers[0].contains_key("preshared-key"));
        assert_eq!(peers[0]["preshared-key-flags"], Variant::from(crate::rules::NOT_REQUIRED));
        assert_eq!(s["wireguard"]["private-key"], Variant::from(KEY_A));
        assert_eq!(s["wireguard"]["private-key-flags"], Variant::from(1u32));
        assert_eq!(agent_keys(c), ["private-key"]);
    }

    #[test]
    fn a_cleared_preshared_key_of_the_profile_is_dropped_beside_an_agents_private_key() {
        let v = |x: Variant<'static>| x.try_to_owned().unwrap();
        let group = |key: (&str, Variant<'static>), psk: (&str, Variant<'static>)| {
            let peer = HashMap::from([
                ("public-key".to_string(), v(Variant::from(KEY_B))),
                (psk.0.to_string(), v(psk.1)),
            ]);
            HashMap::from([(
                "wireguard".to_string(),
                HashMap::from([
                    (key.0.to_string(), v(key.1)),
                    ("peers".to_string(), v(Variant::from(vec![peer]))),
                ]),
            )])
        };
        let profile = group(
            ("private-key-flags", Variant::from(1u32)),
            ("preshared-key-flags", Variant::from(0u32)),
        );
        let secrets =
            group(("private-key", Variant::from(KEY_A)), ("preshared-key", Variant::from(KEY_A)));
        let mut c = from_settings(&profile, Some(&secrets));
        c.peers[0].preshared_key = Psk::new("");
        assert_drops_psk(&c);
    }

    #[test]
    fn a_preshared_key_kept_in_the_profile_goes_to_its_own_peer_alone() {
        let mut c = good();
        c.key_flags = 1;
        c.peers[0].psk_flags = 1;
        c.peers[0].preshared_key = Psk::new(KEY_A);
        c.peers.push(Peer {
            public_key: KEY_A.into(),
            preshared_key: Psk::new(KEY_B),
            psk_flags: 1,
            ..Peer::default()
        });
        let typed = format!("peers.{KEY_A}.preshared-key");
        assert_eq!(agent_keys(&c).len(), 3);
        let s = settings(&in_profile(c, std::slice::from_ref(&typed)), None);
        assert_eq!(s["wireguard"]["private-key-flags"], Variant::from(1u32));
        let peers =
            Vec::<HashMap<String, Variant>>::try_from(s["wireguard"]["peers"].clone()).unwrap();
        assert_eq!(peers[0]["preshared-key"], Variant::from(KEY_A));
        assert_eq!(
            peers[0]["preshared-key-flags"],
            Variant::from(1u32),
            "the other peer's key stays the agent's"
        );
        assert_eq!(peers[1]["preshared-key"], Variant::from(KEY_B));
        assert_eq!(peers[1]["preshared-key-flags"], Variant::from(0u32));
    }

    #[test]
    fn a_kept_key_beside_a_changed_one_is_a_problem() {
        let mut c = kept();
        c.peers[0].preshared_key = Psk::new(KEY_A);
        assert_eq!(check(&c).map(|p| p.field), Some(("key", None)));
        let mut c = kept();
        c.private_key = Psk::new(KEY_A);
        assert_eq!(check(&c).map(|p| p.field), Some(("psk", Some(0))));
        c.peers[0].preshared_key = Psk::new(KEY_B);
        assert_eq!(check(&c), None, "every key typed again");
        let mut c = kept();
        c.peers[0].stored_psk = false;
        c.private_key = Psk::new(KEY_A);
        assert_eq!(check(&c), None, "a peer with no key keeps nothing");
    }

    #[test]
    fn refused_secrets_read_back_as_stored_keys() {
        let v = |x: Variant<'static>| x.try_to_owned().unwrap();
        let peer = |flags: Option<u32>| {
            let mut p = HashMap::from([("public-key".to_string(), v(Variant::from(KEY_B)))]);
            if let Some(f) = flags {
                p.insert("preshared-key-flags".into(), v(Variant::from(f)));
            }
            p
        };
        let profile = |key_flags: Option<u32>| {
            let mut wg = HashMap::from([(
                "peers".to_string(),
                v(Variant::from(vec![peer(Some(0)), peer(None), peer(Some(2))])),
            )]);
            if let Some(f) = key_flags {
                wg.insert("private-key-flags".into(), v(Variant::from(f)));
            }
            HashMap::from([("wireguard".to_string(), wg)])
        };
        let c = from_settings(&profile(None), None);
        assert!(c.stored_key);
        let stored: Vec<bool> = c.peers.iter().map(|p| p.stored_psk).collect();
        assert_eq!(
            stored,
            [true, false, false],
            "flags 0 store a key; none (not required) and not-saved do not"
        );
        let flags: Vec<u32> = c.peers.iter().map(|p| p.psk_flags).collect();
        assert_eq!(flags, [0, 0, 2], "only an agent's flags are carried");
        for f in [1, 2] {
            let agent = from_settings(&profile(Some(f)), None);
            assert!(!agent.stored_key, "flags {f}");
            assert_eq!(agent.key_flags, f);
        }
        let given = from_settings(&profile(None), Some(&HashMap::new()));
        assert!(!given.stored_key, "secrets given out leave nothing hidden");
        assert!(given.peers.iter().all(|p| !p.stored_psk));
    }

    #[test]
    fn an_edit_keeps_the_name_servers_and_the_gateway_as_they_were() {
        let v = |x: Variant<'static>| x.try_to_owned().unwrap();
        let address = |a: &str| {
            Variant::from(vec![HashMap::from([
                ("address".to_string(), Variant::from(a.to_string())),
                ("prefix".to_string(), Variant::from(24u32)),
            ])])
        };
        let servers =
            |list: &[&str]| Variant::from(list.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let named = servers(&["1.1.1.1#one.example", "dns+tls://9.9.9.9:853#nine.example"]);
        let named6 = servers(&["2606:4700::1111#one.example", "[2620:fe::fe]:853"]);
        let group = |a: &str, dns: Variant<'static>, gateway: &str| {
            Props::from([
                ("method".to_string(), v(Variant::from("manual"))),
                ("address-data".to_string(), v(address(a))),
                ("dns-data".to_string(), v(dns)),
                ("gateway".to_string(), v(Variant::from(gateway.to_string()))),
            ])
        };
        let current = HashMap::from([
            ("ipv4".to_string(), group("10.0.0.2", named.clone(), "10.0.0.1")),
            ("ipv6".to_string(), group("fd00::2", named6.clone(), "fd00::1")),
        ]);
        let mut c = from_settings(&current, None);
        assert_eq!(c.dns.len(), 4);
        let m = merge(current.clone(), settings(&c, None));
        assert_eq!((&m["ipv4"]["dns-data"], &m["ipv6"]["dns-data"]), (&named, &named6));
        assert_eq!(m["ipv4"]["gateway"], Variant::from("10.0.0.1"));
        assert_eq!(m["ipv4"]["dns-search"], servers(&[]));

        c.dns = vec!["8.8.8.8".into(), "corp".into()];
        c.addresses = vec!["10.0.0.2/24".into()];
        let m = merge(current.clone(), settings(&c, None));
        assert_eq!(m["ipv4"]["dns-data"], servers(&["8.8.8.8"]));
        assert_eq!(m["ipv4"]["dns-search"], servers(&["corp"]));
        assert_eq!(m["ipv6"]["dns-data"], servers(&[]));
        assert!(["ipv4", "ipv6"].iter().all(|g| !m[*g].contains_key("dns")));
        assert!(!m["ipv6"].contains_key("gateway"), "no address, no gateway");

        c.peers = vec![Peer { allowed_ips: vec!["::/0".into()], ..Peer::default() }];
        let m = merge(current, settings(&c, None));
        assert_eq!(m["ipv6"]["method"], Variant::from("link-local"));
        assert!(!m["ipv6"].contains_key("gateway"), "nor beside a route");
    }

    #[test]
    fn an_edit_keeps_what_the_editor_does_not_show() {
        let v = |x: Variant<'static>| x.try_to_owned().unwrap();
        let current = HashMap::from([
            (
                "connection".to_string(),
                HashMap::from([
                    ("id".to_string(), v(Variant::from("Old"))),
                    ("uuid".to_string(), v(Variant::from("1234"))),
                    ("autoconnect".to_string(), v(Variant::from(true))),
                ]),
            ),
            (
                "ipv4".to_string(),
                HashMap::from([
                    ("addresses".to_string(), v(Variant::from(vec![vec![1u32, 24, 0]]))),
                    ("route-metric".to_string(), v(Variant::from(50i64))),
                ]),
            ),
        ]);
        let m = merge(current, settings(&good(), Some("alice")));
        assert_eq!(m["connection"]["id"], Variant::from("Away"));
        assert_eq!(m["connection"]["uuid"], Variant::from("1234"));
        assert_eq!(m["connection"]["autoconnect"], Variant::from(true));
        assert!(!m["connection"].contains_key("permissions"));
        assert!(!m["ipv4"].contains_key("addresses"), "the old form goes");
        assert_eq!(m["ipv4"]["route-metric"], Variant::from(50i64));
        assert!(m["ipv4"].contains_key("address-data"));
    }
}
