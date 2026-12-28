//! NetworkManager state folded into the model the windows draw, testable without a daemon.

mod bus;

pub use bus::{NmHandle, watch};

use reprisebus::airplane::Mode;
use reprisebus::prop;
use reprisekit::tr;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::Instant;
use zbus::OwnedVariant;
use zeroize::Zeroizing;

use crate::wg::Ip6Outside;

pub type Props = HashMap<String, OwnedVariant>;

/// Everything else NM manages (bridges, tunnels, loopback) is left out of the snapshot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Wired,
    Wifi,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    Unmanaged,
    #[default]
    Unavailable,
    Disconnected,
    Connecting,
    Connected,
    Failed,
}

impl State {
    /// NM's `NM_DEVICE_STATE`: 40..=90 are the connecting steps, 110 is deactivating (still busy).
    pub fn from_code(code: u32) -> State {
        match code {
            10 => State::Unmanaged,
            30 => State::Disconnected,
            40..=90 | 110 => State::Connecting,
            100 => State::Connected,
            120 => State::Failed,
            _ => State::Unavailable,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ip4 {
    pub addr: String,
    pub prefix: u8,
    pub gateway: String,
    pub dns: Vec<String>,
    pub dhcp: bool,
    pub lease: Option<Lease>,
}

/// Times are in seconds since the epoch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lease {
    pub obtained: i64,
    pub expires: i64,
    pub server: String,
}

pub fn subnet_mask(prefix: u8) -> String {
    let bits: u32 = match prefix {
        0 => 0,
        p if p >= 32 => u32::MAX,
        p => u32::MAX << (32 - p),
    };
    format!("{}.{}.{}.{}", bits >> 24, (bits >> 16) & 0xff, (bits >> 8) & 0xff, bits & 0xff)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Security {
    #[default]
    Open,
    Psk,
    Sae,
    Enterprise,
    Wep,
    /// Enhanced Open: encrypted, but joined without a key.
    Owe,
}

impl Security {
    /// `WpaFlags` and `RsnFlags`: 0x100 PSK, 0x200 802.1X, 0x400 SAE, 0x800 OWE, 0x1000 OWE
    /// transition, 0x2000 802.1X Suite-B 192. WEP is privacy (`flags` bit 0) without any of them.
    pub fn from_flags(flags: u32, wpa: u32, rsn: u32) -> Security {
        let both = wpa | rsn;
        if both & 0x200 != 0 {
            Security::Enterprise
        } else if both & 0x100 != 0 {
            Security::Psk
        } else if rsn & 0x400 != 0 {
            Security::Sae
        } else if both & 0x2000 != 0 {
            Security::Enterprise
        } else if rsn & (0x800 | 0x1000) != 0 {
            Security::Owe
        } else if flags & 1 != 0 {
            Security::Wep
        } else {
            Security::Open
        }
    }
}

/// Raw bytes, which need not be UTF-8: two SSIDs are the same network only when their bytes are.
/// `Display` is lossy, for a profile's name; `Debug` escapes, for the log.
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ssid(pub Vec<u8>);

impl std::fmt::Debug for Ssid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ssid(\"{}\")", self.0.escape_ascii())
    }
}

impl Ssid {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// For the windows: whoever runs the network chose it.
    pub fn shown(&self) -> String {
        reprisefs::names::said_name(&self.to_string())
    }
}

impl std::fmt::Display for Ssid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.0))
    }
}

impl From<&str> for Ssid {
    fn from(s: &str) -> Ssid {
        Ssid(s.as_bytes().to_vec())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccessPoint {
    pub path: String,
    pub ssid: Ssid,
    pub strength: u8,
    pub security: Security,
    pub known: bool,
    /// The saved profile leaves its key to a secret agent, so it joins without one and
    /// reprise-netagent asks.
    pub keyless: bool,
    /// Saved with `connection.autoconnect` off: it joins only when picked.
    pub manual: bool,
    /// The saved profiles for its SSID on this radio, which Forget deletes.
    pub profiles: Vec<SavedProfile>,
    pub active: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    pub has_key: bool,
    pub manual: bool,
    pub profiles: Vec<SavedProfile>,
}

/// `shared`: every user of the computer has it (no `connection.permissions`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedProfile {
    pub uuid: String,
    pub id: String,
    pub shared: bool,
    /// `connection.autoconnect`, which NetworkManager defaults to true.
    pub autoconnect: bool,
    /// `802-11-wireless-security.key-mgmt`, empty for an open network.
    pub key_mgmt: String,
    /// The secret is kept, by NetworkManager or an agent; false when it is asked at each connect.
    pub remembered: bool,
    /// This user's alone, so whether its key is kept may change.
    pub mine: bool,
    pub agent_login: AgentLogin,
    pub login: Option<Box<Enterprise>>,
}

/// The 802.1X secrets a profile leaves to a secret agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AgentLogin {
    pub password: bool,
    pub key_password: bool,
}

impl AgentLogin {
    pub fn of(dot1x: &Props) -> AgentLogin {
        let held = |key: LoginSecret| agent_flags(uint(dot1x, key.flags_key())) != 0;
        AgentLogin {
            password: held(LoginSecret::Password),
            key_password: held(LoginSecret::KeyPassword),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wifi {
    pub active_ssid: Option<String>,
    pub strength: u8,
    pub aps: Vec<AccessPoint>,
    /// `LastScan`: when the radio's last scan ended, in ms of `CLOCK_BOOTTIME`; -1 before one.
    pub last_scan: i64,
    pub saved: HashMap<Ssid, Saved>,
    /// None while Wi-Fi is switched on, Killed while a switch on the computer holds it off, else
    /// airplane mode.
    pub off: Option<Mode>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub path: String,
    pub iface: String,
    pub kind: Kind,
    /// "Local Area Connection", "Wireless Network Connection 2", ...: shown when the device has no
    /// profile name.
    pub shell_name: String,
    /// NM publishes no vendor string, so this is the driver and the interface: "e1000e (enp3s0)".
    pub product: String,
    pub state: State,
    pub managed: bool,
    pub carrier: bool,
    pub speed_mbit: u32,
    /// The status window's Duration counts from here and is blank when it is None.
    pub connected_since: Option<Instant>,
    /// The address in use now.
    pub mac: String,
    pub ip4: Option<Ip4>,
    /// Addresses without their prefix length.
    pub ip6: Vec<String>,
    pub wifi: Option<Wifi>,
    pub hotspot: Option<String>,
    /// Devices joined to the hotspot; None when that is not known.
    pub hotspot_clients: Option<usize>,
    /// The user's own for this radio, and whether its password is kept.
    pub saved_hotspot: Option<(Hotspot, bool)>,
    /// The saved connection a wired device's row is named by and renames ([`wired_profile`]).
    pub profile: Option<Profile>,
    /// The profile a radio runs, which TCP/IP Properties edits; a radio's row isn't named by it.
    pub active_wifi: Option<Profile>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub uuid: String,
    pub id: String,
    /// NetworkManager holds it in memory only; a rename would save it to disk, so Rename is greyed.
    pub transient: bool,
    /// Its `ipv4` setting, None when the method is neither `auto` nor `manual`.
    pub ip4: Option<ProfileIp4>,
    /// netplan wrote it at boot, so its id isn't a name anyone gave it.
    pub generated: bool,
}

/// Of an `ipv4` or `ipv6` group. `dns-data` also holds servers `dns` cannot, such as one with a DoT
/// server name.
pub fn name_servers(g: &Props) -> Vec<String> {
    use std::net::{Ipv4Addr, Ipv6Addr};
    if let Some(v) = g.get("dns-data") {
        return Vec::try_from(v.clone()).unwrap_or_default();
    }
    let Some(v) = g.get("dns") else {
        return vec![];
    };
    // An address is its octets as they sit in memory: a u32 for IPv4, 16 bytes for IPv6.
    if let Ok(v4) = Vec::<u32>::try_from(v.clone()) {
        return (v4.iter()).map(|n| Ipv4Addr::from(n.to_ne_bytes()).to_string()).collect();
    }
    let v6 = Vec::<Vec<u8>>::try_from(v.clone()).unwrap_or_default();
    (v6.into_iter())
        .filter_map(|b| <[u8; 16]>::try_from(b).ok())
        .map(|o| Ipv6Addr::from(o).to_string())
        .collect()
}

/// As the TCP/IP Properties sheet edits it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileIp4 {
    pub manual: bool,
    /// The first of `address-data`, empty under `auto`; [`with_ip4`] keeps the later ones.
    pub addr: String,
    pub prefix: u8,
    /// Empty under `auto`, where [`with_ip4`] keeps the profile's own.
    pub gateway: String,
    /// The profile's own servers; under `auto` without `own_dns` they add to DHCP's.
    pub dns: Vec<String>,
    /// `ignore-auto-dns`, or `manual`: only `dns` is used.
    pub own_dns: bool,
}

impl ProfileIp4 {
    /// `ipv4` from a profile's `GetSettings`; None for a method the sheet does not edit.
    pub fn read(settings: &HashMap<String, Props>) -> Option<ProfileIp4> {
        let empty = Props::new();
        let g = settings.get("ipv4").unwrap_or(&empty);
        let manual = match text(g, "method").as_str() {
            "" | "auto" => false,
            "manual" => true,
            _ => return None,
        };
        let first = dicts(g, "address-data").into_iter().next().filter(|_| manual);
        Some(ProfileIp4 {
            manual,
            addr: first.as_ref().map(|a| text(a, "address")).unwrap_or_default(),
            prefix: first.as_ref().map_or(0, |a| uint(a, "prefix").min(32) as u8),
            gateway: if manual { text(g, "gateway") } else { String::new() },
            dns: name_servers(g),
            own_dns: manual || flag(g, "ignore-auto-dns"),
        })
    }
}

/// Under `manual` the typed address replaces the first; later ones, routes and every other setting
/// stay. Going from `manual` to `auto` drops the addresses and gateway; a profile already `auto`
/// keeps its own. The name servers keep the form the profile holds, `dns-data` or `dns`.
pub fn with_ip4(current: HashMap<String, Props>, ip4: &ProfileIp4) -> crate::wg::Settings {
    use zbus::Variant;
    let empty = Props::new();
    let old = current.get("ipv4").unwrap_or(&empty);
    let was_manual = text(old, "method") == "manual";
    let dns_data = old.contains_key("dns-data");
    // Under `auto` no address is the typed one, so every address is a later one.
    let extra: Vec<Props> = dicts(old, "address-data")
        .into_iter()
        .skip(usize::from(was_manual))
        .filter(|a| text(a, "address") != ip4.addr)
        .collect();
    let mut out = owned_to_values(current);
    let g = out.entry("ipv4".into()).or_default();
    for k in ["method", "dns", "dns-data", "ignore-auto-dns"] {
        g.remove(k);
    }
    // NetworkManager reads the old `addresses` form in place of `address-data`.
    if ip4.manual || was_manual {
        for k in ["addresses", "address-data", "gateway"] {
            g.remove(k);
        }
    }
    let method = if ip4.manual { "manual" } else { "auto" };
    g.insert("method".into(), Variant::from(method));
    if ip4.manual {
        let addr = HashMap::from([
            ("address".to_string(), Variant::from(ip4.addr.clone())),
            ("prefix".to_string(), Variant::from(u32::from(ip4.prefix))),
        ]);
        let extra = extra.into_iter().map(|a| {
            (a.into_iter()).map(|(k, v)| (k, Variant::from(v))).collect::<HashMap<_, _>>()
        });
        let addrs: Vec<_> = std::iter::once(addr).chain(extra).collect();
        g.insert("address-data".into(), Variant::from(addrs));
        if !ip4.gateway.is_empty() {
            g.insert("gateway".into(), Variant::from(ip4.gateway.clone()));
        }
    }
    if dns_data {
        g.insert("dns-data".into(), Variant::from(ip4.dns.clone()));
    } else {
        // An IPv4 server is a u32 in network byte order: the octets as they sit in memory.
        let dns: Vec<u32> = (ip4.dns.iter())
            .filter_map(|d| d.parse::<std::net::Ipv4Addr>().ok())
            .map(|ip| u32::from_ne_bytes(ip.octets()))
            .collect();
        g.insert("dns".into(), Variant::from(dns));
    }
    g.insert("ignore-auto-dns".into(), Variant::from(!ip4.manual && ip4.own_dns));
    out
}

/// Whether a profile's `Flags` mark it VOLATILE (0x4) or EXTERNAL (0x8).
pub fn transient(flags: u32) -> bool {
    flags & (0x4 | 0x8) != 0
}

/// netplan names its profiles `netplan-<interface>` and writes them under NetworkManager's
/// `/run` folder at each boot. A renamed one loses the prefix, so its new name shows.
pub fn generated(id: &str, filename: &str) -> bool {
    id.starts_with("netplan-") && filename.starts_with("/run/NetworkManager/system-connections/")
}

impl Device {
    pub fn renamable(&self) -> Option<&Profile> {
        self.profile.as_ref().filter(|p| !p.transient)
    }

    pub fn name(&self) -> &str {
        match &self.profile {
            Some(p) if !p.generated && !p.id.trim().is_empty() => &p.id,
            _ => &self.shell_name,
        }
    }

    /// [`Wifi::off`]; None for a wired device.
    pub fn off(&self) -> Option<Mode> {
        self.wifi.as_ref()?.off
    }

    /// "Hotspot: Desk (2 devices)".
    pub fn hotspot_line(&self) -> Option<String> {
        self.hotspot_summary().map(|h| tr!("hotspot-line", summary = h))
    }

    pub fn hotspot_summary(&self) -> Option<String> {
        let ssid = self.hotspot.as_ref()?;
        Some(match self.hotspot_clients {
            None => ssid.clone(),
            Some(0) => tr!("hotspot-no-devices", ssid = ssid.as_str()),
            Some(n) => tr!("hotspot-clients", ssid = ssid.as_str(), count = n),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Vpn {
    /// A NetworkManager that starts again numbers its paths anew, so what waits for an answer
    /// keeps the `uuid`.
    pub conn_path: String,
    pub uuid: String,
    pub name: String,
    pub kind: String,
    /// `connection.interface-name`, which a WireGuard connection always has.
    pub iface: String,
    pub state: VpnState,
    /// [`crate::wg::ip6_outside`]
    pub ip6_outside: Option<Ip6Outside>,
    /// [`crate::ovpn::named_files`], less those that another saved connection names.
    pub files: BTreeSet<PathBuf>,
}

/// NM's `NMActiveConnectionState`: 1 is Connecting, 2 Up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum VpnState {
    #[default]
    Down,
    Connecting,
    Up,
}

impl Vpn {
    pub fn up(&self) -> bool {
        self.state == VpnState::Up
    }

    pub fn live(&self) -> bool {
        self.state != VpnState::Down
    }

    /// Whether [`Cmd::KeepIp6`] keeps its IPv6 traffic in the tunnel.
    pub fn ip6_off(&self) -> bool {
        self.ip6_outside == Some(Ip6Outside::Off)
    }
}

/// NM's plugin service name without its `org.freedesktop.NetworkManager.` prefix, or `wireguard`.
pub fn vpn_kind_label(kind: &str) -> String {
    match kind {
        "openvpn" => "OpenVPN",
        "wireguard" => "WireGuard",
        "openconnect" => "OpenConnect",
        "vpnc" => "Cisco VPN (vpnc)",
        "l2tp" => "L2TP",
        "pptp" => "PPTP",
        "sstp" => "SSTP",
        "fortisslvpn" => "Fortinet SSL VPN",
        "strongswan" => "IPsec (strongSwan)",
        "libreswan" | "openswan" => "IPsec (Libreswan)",
        "ssh" => "SSH",
        "iodine" => "Iodine DNS tunnel",
        other => other,
    }
    .into()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Connectivity {
    #[default]
    Unknown,
    None,
    Portal,
    Limited,
    Full,
}

impl Connectivity {
    pub fn from_code(code: u32) -> Connectivity {
        match code {
            1 => Connectivity::None,
            2 => Connectivity::Portal,
            3 => Connectivity::Limited,
            4 => Connectivity::Full,
            _ => Connectivity::Unknown,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub devices: Vec<Device>,
    pub vpns: Vec<Vpn>,
    pub primary: Option<String>,
    pub nm_running: bool,
    pub connectivity: Connectivity,
    /// The address NetworkManager's connectivity check fetches: opened in a browser it leads to the
    /// network's sign-in page. Empty when there is none.
    pub check_uri: String,
    /// None on a machine with no radio switch.
    pub airplane: Option<Mode>,
}

/// Numbered per kind, the first one unnumbered.
pub fn shell_names(kinds: &[Kind]) -> Vec<String> {
    let (mut wired, mut wifi) = (0, 0);
    kinds
        .iter()
        .map(|k| {
            let (stem, n) = match k {
                Kind::Wired => {
                    wired += 1;
                    (tr!("device-wired"), wired)
                }
                Kind::Wifi => {
                    wifi += 1;
                    (tr!("device-wifi"), wifi)
                }
            };
            if n == 1 { stem } else { tr!("device-numbered", name = stem, number = n.to_string()) }
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceProps {
    pub path: String,
    pub device: Props,
    /// Those of the device's `Wired` or `Wireless` interface.
    pub link: Props,
    pub ip4: Option<Props>,
    pub ip6: Option<Props>,
    /// The `Options` of the device's `Dhcp4Config`.
    pub dhcp4: Option<Props>,
    pub aps: Vec<(String, Props)>,
    pub known_ssids: HashMap<Ssid, Saved>,
    pub active_ap: Option<String>,
    /// The address came from DHCP rather than from a static profile.
    pub dhcp: bool,
    pub hotspot: Option<String>,
    pub profile: Option<Profile>,
}

pub(crate) fn text(props: &Props, key: &str) -> String {
    prop(props, key).unwrap_or_default()
}

pub(crate) fn uint(props: &Props, key: &str) -> u32 {
    prop(props, key).unwrap_or(0)
}

fn flag(props: &Props, key: &str) -> bool {
    prop(props, key).unwrap_or(false)
}

pub(crate) fn dicts(props: &Props, key: &str) -> Vec<Props> {
    prop(props, key).unwrap_or_default()
}

pub(crate) fn strings(props: &Props, key: &str) -> Vec<String> {
    prop(props, key).unwrap_or_default()
}

fn ssid_of(props: &Props, key: &str) -> Ssid {
    Ssid(prop(props, key).unwrap_or_default())
}

/// A VPN's options, its secrets' flags among them.
fn vpn_data(settings: &HashMap<String, Props>) -> HashMap<String, String> {
    settings.get("vpn").and_then(|vpn| prop(vpn, "data")).unwrap_or_default()
}

/// Whom the profile is for; empty is every user of the computer.
fn permissions(settings: &HashMap<String, Props>) -> Vec<String> {
    settings.get("connection").map(|c| strings(c, "permissions")).unwrap_or_default()
}

/// The caller fills in `shell_name`, whose numbering needs every device, and `connected_since`.
pub fn fold_device(props: &DeviceProps) -> Device {
    let iface = text(&props.device, "Interface");
    let kind = if uint(&props.device, "DeviceType") == 2 { Kind::Wifi } else { Kind::Wired };
    let driver = text(&props.device, "Driver");
    let product = if driver.is_empty() { iface.clone() } else { format!("{driver} ({iface})") };
    let speed_mbit = match kind {
        Kind::Wired => uint(&props.link, "Speed"),
        Kind::Wifi => uint(&props.link, "Bitrate") / 1000,
    };
    Device {
        path: props.path.clone(),
        iface,
        kind,
        shell_name: String::new(),
        product,
        state: State::from_code(uint(&props.device, "State")),
        managed: flag(&props.device, "Managed"),
        carrier: kind == Kind::Wifi || flag(&props.link, "Carrier"),
        speed_mbit,
        connected_since: None,
        mac: text(&props.device, "HwAddress"),
        ip4: (props.ip4.as_ref()).and_then(|m| fold_ip4(m, props.dhcp, props.dhcp4.as_ref())),
        ip6: (props.ip6.as_ref())
            .map(|m| dicts(m, "AddressData").iter().map(|a| text(a, "address")).collect())
            .unwrap_or_default(),
        wifi: (kind == Kind::Wifi).then(|| fold_wifi(props)),
        hotspot: props.hotspot.clone(),
        hotspot_clients: None,
        saved_hotspot: None,
        profile: props.profile.clone(),
        active_wifi: None,
    }
}

fn fold_ip4(props: &Props, dhcp: bool, options: Option<&Props>) -> Option<Ip4> {
    let addresses = dicts(props, "AddressData");
    let first = addresses.first()?;
    Some(Ip4 {
        addr: text(first, "address"),
        prefix: uint(first, "prefix").min(32) as u8,
        gateway: text(props, "Gateway"),
        dns: dicts(props, "NameserverData").iter().map(|d| text(d, "address")).collect(),
        dhcp,
        lease: options.and_then(lease),
    })
}

/// The values are all strings; `expiry` is in seconds since the epoch.
fn lease(options: &Props) -> Option<Lease> {
    let secs = |k| text(options, k).parse::<i64>().ok();
    let expires = secs("expiry")?;
    Some(Lease {
        obtained: expires - secs("dhcp_lease_time")?,
        expires,
        server: text(options, "dhcp_server_identifier"),
    })
}

fn fold_wifi(props: &DeviceProps) -> Wifi {
    let mut aps: Vec<AccessPoint> = props
        .aps
        .iter()
        .map(|(path, ap)| {
            // A hidden AP beacons no SSID, so it folds to an empty one and no
            // saved profile claims it.
            let ssid = ssid_of(ap, "Ssid");
            let saved = (!ssid.is_empty()).then(|| props.known_ssids.get(&ssid)).flatten();
            AccessPoint {
                known: saved.is_some(),
                keyless: saved.is_some_and(|s| !s.has_key),
                manual: saved.is_some_and(|s| s.manual),
                profiles: saved.map(|s| s.profiles.clone()).unwrap_or_default(),
                active: props.active_ap.as_deref() == Some(path.as_str()),
                path: path.clone(),
                ssid,
                strength: prop(ap, "Strength").unwrap_or(0),
                security: Security::from_flags(
                    uint(ap, "Flags"),
                    uint(ap, "WpaFlags"),
                    uint(ap, "RsnFlags"),
                ),
            }
        })
        .collect();
    sort_aps(&mut aps);
    let active = aps.iter().find(|a| a.active);
    Wifi {
        active_ssid: active.map(|a| a.ssid.shown()),
        strength: active.map(|a| a.strength).unwrap_or(0),
        aps,
        off: None,
        last_scan: reprisebus::prop(&props.link, "LastScan").unwrap_or(-1),
        saved: props.known_ssids.clone(),
    }
}

pub fn sort_aps(aps: &mut [AccessPoint]) {
    aps.sort_by(|a, b| b.strength.cmp(&a.strength).then(a.ssid.cmp(&b.ssid)));
}

/// Any typed secret: a Wi-Fi passphrase, a login password or a WireGuard key. Zeroized on drop;
/// `Debug` redacts it, so a logged `Cmd` doesn't carry it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Psk(Zeroizing<String>);

impl Psk {
    pub fn new(key: &str) -> Psk {
        Psk(Zeroizing::new(key.to_string()))
    }
}

/// Moves the text in, so no copy of it is left behind.
impl From<String> for Psk {
    fn from(key: String) -> Psk {
        Psk(Zeroizing::new(key))
    }
}

impl std::ops::Deref for Psk {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Eap {
    #[default]
    Peap,
    Ttls,
    Tls,
}

impl Eap {
    pub const ALL: [Eap; 3] = [Eap::Peap, Eap::Ttls, Eap::Tls];

    pub fn label(self) -> &'static str {
        match self {
            Eap::Peap => "PEAP",
            Eap::Ttls => "TTLS",
            Eap::Tls => "TLS",
        }
    }

    /// The inner methods the tunnel takes; TLS has no tunnel.
    pub fn inner(self) -> &'static [Inner] {
        match self {
            Eap::Peap => &[Inner::Mschapv2, Inner::Gtc],
            Eap::Ttls => &[Inner::Mschapv2, Inner::Pap, Inner::Gtc],
            Eap::Tls => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Inner {
    #[default]
    Mschapv2,
    Pap,
    Gtc,
}

impl Inner {
    pub fn label(self) -> &'static str {
        match self {
            Inner::Mschapv2 => "MSCHAPv2",
            Inner::Pap => "PAP",
            Inner::Gtc => "GTC",
        }
    }

    /// TTLS names an inner EAP method (GTC) apart from its plain ones.
    pub fn setting(self, eap: Eap) -> &'static str {
        match (eap, self) {
            (Eap::Ttls, Inner::Gtc) => "phase2-autheap",
            _ => "phase2-auth",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CaSource {
    /// Any server is accepted.
    #[default]
    None,
    File(std::path::PathBuf),
    System,
    /// The one in the profile, which holds it by value or on a smart card and not by path.
    Kept,
}

/// The paths are absolute. `Debug` shows the EAP method only, so a logged `Cmd` names no login.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Enterprise {
    pub eap: Eap,
    pub anonymous_identity: String,
    pub ca: CaSource,
    /// The suffix the server certificate's name must end in.
    pub domain: String,
    pub inner: Inner,
    pub identity: String,
    pub password: Psk,
    /// None under TLS keeps the profile's, as [`CaSource::Kept`]; so for `private_key`.
    pub client_cert: Option<std::path::PathBuf>,
    pub private_key: Option<std::path::PathBuf>,
    pub private_key_password: Psk,
}

impl Enterprise {
    /// A saved login without its secrets; None for one that the login box can't show.
    pub fn read(settings: &HashMap<String, Props>) -> Option<Enterprise> {
        let key_mgmt = text(settings.get("802-11-wireless-security")?, "key-mgmt");
        if !matches!(key_mgmt.as_str(), "wpa-eap" | "wpa-eap-suite-b-192") {
            return None;
        }
        let d = settings.get("802-1x")?;
        let method = strings(d, "eap").into_iter().next()?;
        let eap = Eap::ALL.into_iter().find(|e| e.label().eq_ignore_ascii_case(&method))?;
        let named = |i: &&Inner| text(d, i.setting(eap)).eq_ignore_ascii_case(i.label());
        let inner = match eap {
            Eap::Tls => Inner::default(),
            Eap::Peap | Eap::Ttls => *eap.inner().iter().find(named)?,
        };
        let ca = match cert_file(d, "ca-cert") {
            _ if flag(d, "system-ca-certs") => CaSource::System,
            Some(file) => CaSource::File(file),
            None if d.contains_key("ca-cert") => CaSource::Kept,
            None => CaSource::None,
        };
        Some(Enterprise {
            eap,
            inner,
            ca,
            anonymous_identity: text(d, "anonymous-identity"),
            domain: text(d, "domain-suffix-match"),
            identity: text(d, "identity"),
            client_cert: cert_file(d, "client-cert"),
            private_key: cert_file(d, "private-key"),
            ..Enterprise::default()
        })
    }

    /// The `802-1x` keys this login leaves as the profile has them.
    pub fn keeps(&self) -> impl Iterator<Item = &'static str> {
        let tls = self.eap == Eap::Tls;
        [
            ("ca-cert", self.ca == CaSource::Kept),
            ("client-cert", tls && self.client_cert.is_none()),
            ("private-key", tls && self.private_key.is_none()),
        ]
        .into_iter()
        .filter_map(|(key, keeps)| keeps.then_some(key))
    }

    pub fn secret(&self) -> LoginSecret {
        let name = |label: &str| label.to_lowercase();
        LoginSecret::of(&name(self.eap.label()), &name(self.inner.label()))
    }
}

/// As NetworkManager's D-Bus API takes a certificate or key by path: the bytes of `file://` and the
/// absolute path, ending in a NUL.
pub fn cert_path(path: &std::path::Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    [b"file://", path.as_os_str().as_bytes(), &[0]].concat()
}

/// What the VPN and the 802.1X settings of a connection name, with values that are no file.
pub(crate) fn named_paths(settings: &HashMap<String, Props>) -> Vec<PathBuf> {
    let login = settings.get("802-1x").into_iter();
    let certs = login.flat_map(|d| d.keys().filter_map(|key| cert_file(d, key)));
    vpn_data(settings).into_values().map(PathBuf::from).chain(certs).collect()
}

/// None for one that is not kept as [`cert_path`], or whose path is no text.
fn cert_file(d: &Props, key: &str) -> Option<std::path::PathBuf> {
    let path = String::from_utf8(prop(d, key)?).ok()?;
    let path = path.strip_prefix("file://")?;
    Some(path.strip_suffix('\0').unwrap_or(path).into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginSecret {
    Password,
    KeyPassword,
    Phase2KeyPassword,
}

impl LoginSecret {
    /// `eap` is an `802-1x.eap` entry.
    pub fn of(eap: &str, phase2: &str) -> LoginSecret {
        match (eap, phase2) {
            ("tls", _) => LoginSecret::KeyPassword,
            ("peap" | "ttls", "tls") => LoginSecret::Phase2KeyPassword,
            _ => LoginSecret::Password,
        }
    }

    pub fn flags_key(self) -> &'static str {
        match self {
            LoginSecret::Password => "password-flags",
            LoginSecret::KeyPassword => "private-key-password-flags",
            LoginSecret::Phase2KeyPassword => "phase2-private-key-password-flags",
        }
    }
}

impl Key {
    /// The setting and key that hold this secret, and its value.
    pub fn secret_slot(&self) -> (&'static str, &'static str, &str) {
        match self {
            Key::Psk(psk) | Key::Sae(psk) => ("802-11-wireless-security", "psk", &**psk),
            Key::Enterprise(e) => {
                let secret = e.secret();
                let key = secret.flags_key().trim_end_matches("-flags");
                let value = match secret {
                    LoginSecret::Password => &e.password,
                    LoginSecret::KeyPassword | LoginSecret::Phase2KeyPassword => {
                        &e.private_key_password
                    }
                };
                ("802-1x", key, &**value)
            }
        }
    }

    /// False only for a TLS login whose key has no password.
    pub fn has_secret(&self) -> bool {
        match self {
            Key::Enterprise(e) => e.eap != Eap::Tls || !e.private_key_password.is_empty(),
            Key::Psk(_) | Key::Sae(_) => true,
        }
    }
}

impl std::fmt::Debug for Enterprise {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Enterprise").field("eap", &self.eap).finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Psk(Psk),
    /// Joined as `sae` whatever the access point says: a hidden network has none to ask.
    Sae(Psk),
    Enterprise(Box<Enterprise>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// Join `ssid` on `device` through access point `ap` ("/" for one in no scan: `hidden`, or
    /// dropped since); `key` is what the user typed, None for an open or already saved network.
    /// `unsaved`: the prompt's Remember was off, so the key's secret is never saved and the secret
    /// agent asks for it at each connect, the first included.
    Connect {
        device: String,
        ap: String,
        ssid: Ssid,
        key: Option<Key>,
        hidden: bool,
        unsaved: bool,
    },
    Disconnect(String),
    /// `remember` off leaves the key to be asked at each connect.
    SaveWifi {
        device: String,
        uuid: String,
        autoconnect: bool,
        remember: bool,
        key: Option<Key>,
    },
    /// Write `ip4` to the profile, then have `device` take it without dropping the link.
    SaveIp4 {
        device: String,
        uuid: String,
        ip4: ProfileIp4,
    },
    Disable(String),
    Enable(String),
    Repair(String),
    /// `token` is the click's activation token, for the login window of a VPN plugin.
    VpnUp {
        connection: String,
        token: Option<String>,
    },
    VpnDown(String),
    /// Turn IPv6 on in the WireGuard profile `uuid` ([`crate::wg::with_ip6`]), and connect it again
    /// when it is `live`.
    KeepIp6 {
        uuid: String,
        live: bool,
        token: Option<String>,
    },
    LoadVpn(String),
    /// `sheet` numbers the window that asked, and comes back in [`NmMsg::VpnSaved`].
    SaveWireGuard {
        sheet: u64,
        uuid: Option<String>,
        cfg: Box<crate::wg::Config>,
    },
    /// `secrets` are new `vpn.secrets` values; the saved ones not named stay. `sheet` as in
    /// [`Cmd::SaveWireGuard`].
    SavePluginVpn {
        sheet: u64,
        uuid: String,
        name: String,
        data: Vec<(String, String)>,
        secrets: Vec<(String, Psk)>,
    },
    /// By its uuid, as the question may stand open for long. `files` are those it said go too.
    DeleteVpn {
        uuid: String,
        files: BTreeSet<PathBuf>,
    },
    /// Delete every profile `device` joins `ssid` with, and the keys the agent keeps for them.
    Forget {
        device: String,
        ssid: Ssid,
    },
    /// Set the `connection.id` of the profile `device`'s row shows.
    RenameProfile {
        device: String,
        uuid: String,
        name: String,
    },
    Import {
        path: std::path::PathBuf,
        kinds: Vec<String>,
    },
    /// `psk` is None to keep the saved one.
    Hotspot {
        device: String,
        spot: Hotspot,
        psk: Option<Psk>,
    },
    /// Unlike `Disconnect`, this lets the radio's saved networks autoconnect again.
    StopHotspot(String),
    Rescan(String),
    /// A scan the chooser starts as it opens; a refusal is only logged.
    Scan(String),
    Airplane(bool),
    WifiRadio(bool),
    Refresh,
    /// Answered by [`NmMsg::Keys`]; unlocks the keyring first.
    LoadKeys,
    /// Delete the keys kept for profile `uuid`, which then asks at each connect, and list again.
    RemoveKeys(String),
}

impl Cmd {
    /// For the log, where a command's fields may name a login or hold typed settings.
    pub fn name(&self) -> String {
        let all = format!("{self:?}");
        all.split([' ', '(']).next().unwrap_or_default().to_owned()
    }
}

/// A network whose keys reprise-netagent keeps in this user's keyring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptKey {
    pub uuid: String,
    /// None once the profile is gone.
    pub name: Option<String>,
    pub kind: NetType,
    /// The profile isn't this user's alone, so Remove leaves its flags.
    pub shared: bool,
    /// A WireGuard private key is among them, which may exist nowhere else.
    pub private: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptList {
    pub keys: Vec<KeptKey>,
    /// Items in another keyring stayed locked and are left out.
    pub partly_locked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetType {
    Wireless,
    Wired,
    Vpn,
    WireGuard,
    Mobile,
    Dsl,
    Bluetooth,
    Other,
}

impl NetType {
    /// `kind` is a `connection.type`, or a keyring item's setting when its profile is gone.
    pub fn of(kind: &str) -> NetType {
        match kind {
            "802-11-wireless" | "802-11-wireless-security" => NetType::Wireless,
            "802-3-ethernet" => NetType::Wired,
            "vpn" => NetType::Vpn,
            "wireguard" => NetType::WireGuard,
            "gsm" | "cdma" => NetType::Mobile,
            "pppoe" => NetType::Dsl,
            "bluetooth" => NetType::Bluetooth,
            _ => NetType::Other,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeysWhy {
    /// No Secret Service runs or can be started.
    NoKeyring,
    /// The unlock prompt was cancelled or not answered.
    Locked,
    Failed(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Band {
    #[default]
    Auto,
    Bg,
    A,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hotspot {
    pub ssid: String,
    pub wpa3: bool,
    pub band: Band,
}

impl Hotspot {
    pub fn read(settings: &HashMap<String, Props>) -> Hotspot {
        let empty = Props::new();
        let group = |g| settings.get(g).unwrap_or(&empty);
        let wireless = group("802-11-wireless");
        Hotspot {
            ssid: ssid_of(wireless, "ssid").to_string(),
            wpa3: text(group("802-11-wireless-security"), "key-mgmt") == "sae",
            band: match text(wireless, "band").as_str() {
                "bg" => Band::Bg,
                "a" => Band::A,
                _ => Band::Auto,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum VpnEdit {
    WireGuard {
        uuid: String,
        cfg: Box<crate::wg::Config>,
    },
    Plugin {
        uuid: String,
        name: String,
        kind: String,
        data: Vec<(String, String)>,
        /// The `vpn.secrets` names NetworkManager gave out; None when unread. OpenVPN only.
        held: Option<Vec<String>>,
    },
}

impl VpnEdit {
    /// An OpenVPN profile that logs on with a user name and has none.
    pub fn lacks_user(&self) -> bool {
        matches!(self, VpnEdit::Plugin { name, kind, data, .. }
            if kind == "openvpn" && crate::ovpn::from_data(name, data).lacks_user())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum NmMsg {
    Snapshot(Snapshot),
    Vpn(VpnEdit),
    Failed {
        title: String,
        body: String,
    },
    /// The join failed on its key, which the agent asks for when `asked`; a [`NmMsg::Failed`]
    /// follows.
    KeyRefused {
        ssid: Ssid,
        asked: bool,
    },
    /// The answer to a refused [`Cmd::RenameProfile`].
    RenameRefused {
        device: String,
        why: String,
    },
    /// [`Cmd::DeleteVpn`] deleted the connection but not these files: a line each, with why.
    FilesLeft(String),
    /// [`Cmd::SaveWifi`]'s answer: None once saved, else why not, empty for a dismissed password
    /// prompt. The sheet waits open for it.
    WifiSaved {
        uuid: String,
        why: Option<String>,
        /// Saved, with where the key went when that was not where it was asked to go.
        note: Option<String>,
    },
    /// [`Cmd::SaveIp4`]'s answer, `why` as in [`NmMsg::WifiSaved`].
    Ip4Saved {
        uuid: String,
        why: Option<String>,
    },
    /// The answer to [`Cmd::SaveWireGuard`] or [`Cmd::SavePluginVpn`], `why` and `note` as in
    /// [`NmMsg::WifiSaved`]; `name` is the connection's.
    VpnSaved {
        sheet: u64,
        name: String,
        why: Option<String>,
        note: Option<String>,
    },
    /// `why`: a [`Cmd::RemoveKeys`] failed, empty for a dismissed password prompt.
    Keys {
        list: Result<KeptList, KeysWhy>,
        why: Option<String>,
    },
}

/// `mac` is what NetworkManager matches `802-11-wireless.mac-address` against.
#[derive(Debug)]
pub struct Radio {
    pub iface: String,
    pub mac: Option<[u8; 6]>,
}

impl Radio {
    /// `PermHwAddress` is empty when NetworkManager can't read it; it then matches the address the
    /// radio had when it appeared, so the current one stands in.
    pub fn of(device: &Props, wireless: &Props) -> Radio {
        Radio {
            iface: text(device, "Interface"),
            mac: ["PermHwAddress", "HwAddress"]
                .into_iter()
                .find_map(|key| parse_mac(&text(wireless, key))),
        }
    }
}

fn parse_mac(text: &str) -> Option<[u8; 6]> {
    let mut out = [0; 6];
    let mut parts = text.split(':');
    for byte in &mut out {
        *byte = u8::from_str_radix(parts.next()?, 16).ok()?;
    }
    parts.next().is_none().then_some(out)
}

/// NetworkManager's rule: a `mac-address` must be the radio's, and the radio must be on no deny
/// list (`mac-address-blacklist` on the bus, `mac-address-denylist` its newer name).
fn mac_allows(w: &Props, mac: Option<[u8; 6]>) -> bool {
    let bound: Vec<u8> = prop(w, "mac-address").unwrap_or_default();
    let Some(mac) = mac else {
        return bound.is_empty();
    };
    let denied = ["mac-address-denylist", "mac-address-blacklist"]
        .into_iter()
        .flat_map(|key| strings(w, key))
        .any(|entry| parse_mac(&entry) == Some(mac));
    (bound.is_empty() || bound == mac) && !denied
}

/// NetworkManager starts a profile bound to another radio on none but that one.
fn bound_here(s: &HashMap<String, Props>, radio: &Radio) -> bool {
    let bound = (s.get("connection")).map(|c| text(c, "interface-name")).unwrap_or_default();
    (bound.is_empty() || bound == radio.iface)
        && (s.get("802-11-wireless")).is_none_or(|w| mac_allows(w, radio.mac))
}

/// None for a hotspot, ad-hoc or mesh profile, or one bound to another radio.
fn client_ssid(s: &HashMap<String, Props>, radio: &Radio) -> Option<Ssid> {
    let w = s.get("802-11-wireless")?;
    let mode = text(w, "mode");
    let client = mode.is_empty() || mode == "infrastructure";
    let here = bound_here(s, radio);
    // A profile for a hidden network can carry no SSID at all; an empty one would match every
    // hidden AP.
    Some(ssid_of(w, "ssid")).filter(|ssid| client && here && !ssid.is_empty())
}

/// Of several profiles for one SSID the first, which a join activates, gives `has_key`; the
/// network is manual only when every profile is, since NetworkManager autoconnects any of them.
pub fn known_on(
    saved: &[(String, HashMap<String, Props>)],
    radio: &Radio,
    me: Option<&str>,
) -> HashMap<Ssid, Saved> {
    let mut known: HashMap<Ssid, Saved> = HashMap::new();
    for (_, s) in saved {
        let wifi = (s.get("connection")).is_some_and(|c| text(c, "type") == "802-11-wireless");
        let Some(ssid) = client_ssid(s, radio).filter(|_| wifi) else {
            continue;
        };
        let has_key = s.get("802-11-wireless-security").is_none_or(psk_in_profile);
        let connection = s.get("connection");
        let manual = connection.and_then(|c| prop(c, "autoconnect")) == Some(false);
        let security = s.get("802-11-wireless-security");
        let profile = SavedProfile {
            uuid: uuid_of(s),
            autoconnect: !manual,
            key_mgmt: security.map(|s| text(s, "key-mgmt")).unwrap_or_default(),
            remembered: security
                .is_none_or(|s| uint(s, "psk-flags") & crate::rules::NOT_SAVED == 0)
                && s.get("802-1x").is_none_or(|d| {
                    [LoginSecret::Password, LoginSecret::KeyPassword]
                        .iter()
                        .all(|k| uint(d, k.flags_key()) & crate::rules::NOT_SAVED == 0)
                }),
            agent_login: s.get("802-1x").map(AgentLogin::of).unwrap_or_default(),
            login: Enterprise::read(s).map(Box::new),
            id: connection.map(|c| text(c, "id")).unwrap_or_default(),
            shared: shared(s),
            mine: me.is_some_and(|me| owned(s, me)),
        };
        let k = known.entry(ssid).or_insert(Saved { has_key, manual, profiles: Vec::new() });
        k.manual &= manual;
        k.profiles.push(profile);
    }
    known
}

pub fn shared(settings: &HashMap<String, Props>) -> bool {
    permissions(settings).is_empty()
}

pub fn owned(settings: &HashMap<String, Props>, me: &str) -> bool {
    crate::rules::owned_by(&permissions(settings), me)
}

pub fn client_profiles(
    saved: &[(String, HashMap<String, Props>)],
    radio: &Radio,
    ssid: &Ssid,
) -> Vec<String> {
    saved
        .iter()
        .filter(|(_, s)| client_ssid(s, radio).as_ref() == Some(ssid))
        .map(|(path, _)| path.clone())
        .collect()
}

/// The profile a join activates.
pub fn client_profile(
    saved: &[(String, HashMap<String, Props>)],
    radio: &Radio,
    ssid: &Ssid,
) -> Option<String> {
    saved
        .iter()
        .find(|(_, s)| client_ssid(s, radio).as_ref() == Some(ssid))
        .map(|(path, _)| path.clone())
}

/// Whether the active connection `active` holds the default IPv6 route and is no tunnel.
pub fn holds_ip6_route(active: &Props) -> bool {
    flag(active, "Default6") && !matches!(text(active, "Type").as_str(), "vpn" | "wireguard")
}

/// `ip6_route`: an active connection [`holds_ip6_route`].
pub fn saved_vpns(saved: &[(String, HashMap<String, Props>)], ip6_route: bool) -> Vec<Vpn> {
    let mut vpns = vec![];
    let named: Vec<(&String, Vec<PathBuf>)> =
        saved.iter().map(|(path, s)| (path, named_paths(s))).collect();
    for (path, s) in saved {
        let meta = s.get("connection").cloned().unwrap_or_default();
        let kind = match text(&meta, "type").as_str() {
            // NM names the VPN plugin by its bus name; the last component
            // is the kind ("org.freedesktop.NetworkManager.openvpn").
            "vpn" => s
                .get("vpn")
                .map(|v| {
                    let service = text(v, "service-type");
                    service.rsplit('.').next().unwrap_or_default().to_string()
                })
                .unwrap_or_default(),
            "wireguard" => "wireguard".to_string(),
            _ => continue,
        };
        let mut files = match kind.as_str() {
            "openvpn" => crate::ovpn::named_files(&vpn_data(s)),
            _ => BTreeSet::new(),
        };
        files.retain(|f| !named.iter().any(|(other, paths)| *other != path && paths.contains(f)));
        vpns.push(Vpn {
            conn_path: path.clone(),
            uuid: text(&meta, "uuid"),
            name: text(&meta, "id"),
            kind,
            iface: text(&meta, "interface-name"),
            state: VpnState::Down,
            ip6_outside: crate::wg::ip6_outside(s, ip6_route),
            files,
        });
    }
    vpns.sort_by_cached_key(|v| reprisekit::names::natural_key(&v.name));
    vpns
}

pub fn hotspot_profiles(saved: &[(String, HashMap<String, Props>)]) -> HashMap<String, String> {
    saved
        .iter()
        .filter_map(|(path, s)| {
            let w = s.get("802-11-wireless")?;
            (text(w, "mode") == "ap").then(|| (path.clone(), ssid_of(w, "ssid").to_string()))
        })
        .collect()
}

/// A device's [`Device::profile`] and [`Device::active_wifi`]. A radio's is only the profile it
/// runs, never one it could run.
pub fn device_profiles(
    wifi: bool,
    running: Option<&str>,
    available: &[String],
    saved: &[(String, HashMap<String, Props>)],
) -> (Option<Profile>, Option<Profile>) {
    match wifi {
        false => (wired_profile(running, available, saved), None),
        true => (None, running.and_then(|r| saved_profile(r, saved))),
    }
}

/// The profile `running` on it, else the only `available` one.
pub fn wired_profile(
    running: Option<&str>,
    available: &[String],
    saved: &[(String, HashMap<String, Props>)],
) -> Option<Profile> {
    let path = match (running, available) {
        (Some(p), _) => p,
        (None, [only]) => only.as_str(),
        _ => return None,
    };
    saved_profile(path, saved)
}

pub fn saved_profile(path: &str, saved: &[(String, HashMap<String, Props>)]) -> Option<Profile> {
    let (_, settings) = saved.iter().find(|(p, _)| p == path)?;
    Some(Profile {
        uuid: uuid_of(settings),
        id: settings.get("connection").map(|c| text(c, "id"))?,
        transient: false,
        ip4: ProfileIp4::read(settings),
        generated: false,
    })
}

/// `current` holds no secrets, so NetworkManager keeps the stored ones.
pub fn renamed(current: HashMap<String, Props>, name: &str) -> crate::wg::Settings {
    let mut out = owned_to_values(current);
    out.entry("connection".into()).or_default().insert("id".into(), name.trim().to_string().into());
    out
}

pub fn uuid_of(settings: &HashMap<String, Props>) -> String {
    settings.get("connection").map(|c| text(c, "uuid")).unwrap_or_default()
}

pub fn plugin_vpn(s: &HashMap<String, Props>) -> VpnEdit {
    let empty = Props::new();
    let vpn = s.get("vpn").unwrap_or(&empty);
    let mut data: Vec<(String, String)> = vpn_data(s).into_iter().collect();
    data.sort();
    VpnEdit::Plugin {
        uuid: uuid_of(s),
        name: s.get("connection").map(|c| text(c, "id")).unwrap_or_default(),
        kind: text(vpn, "service-type").rsplit('.').next().unwrap_or_default().to_string(),
        data,
        held: None,
    }
}

pub fn owned_to_values(current: HashMap<String, Props>) -> crate::wg::Settings {
    current
        .into_iter()
        .map(|(group, entries)| {
            let entries = entries.into_iter().map(|(k, v)| (k, zbus::Variant::from(v))).collect();
            (group, entries)
        })
        .collect()
}

/// `fresh`'s groups replace `current`'s, except `connection`, which is merged so the UUID stays.
pub fn merge_groups(
    current: HashMap<String, Props>,
    fresh: crate::wg::Settings,
) -> crate::wg::Settings {
    let mut out = owned_to_values(current);
    for (group, entries) in fresh {
        if group == "connection" {
            out.entry(group).or_default().extend(entries);
        } else {
            out.insert(group, entries);
        }
    }
    out
}

/// With no `secrets` NetworkManager keeps the stored ones; else they are the whole `vpn.secrets`.
/// Only a secret the user `typed` may move out of an agent's hands ([`keep_vpn_flags`]).
pub fn plugin_update(
    current: HashMap<String, Props>,
    name: &str,
    data: &[(String, String)],
    typed: &[&str],
    secrets: HashMap<String, String>,
) -> crate::wg::Settings {
    let mut dict: HashMap<String, String> = data.iter().cloned().collect();
    keep_vpn_flags(&vpn_data(&current), &mut dict, typed);
    let mut out = owned_to_values(current);
    out.entry("connection".into()).or_default().insert("id".into(), name.trim().to_string().into());
    let vpn = out.entry("vpn".into()).or_default();
    vpn.insert("data".into(), dict.into());
    if !secrets.is_empty() {
        vpn.insert("secrets".into(), secrets.into());
    }
    out
}

/// The secrets in `typed` whose `<key>-flags` in `data` say an agent keeps them.
pub fn vpn_agent_keys<'a>(data: &[(String, String)], typed: &[&'a str]) -> Vec<&'a str> {
    let agent_owned = |k: &str| {
        data.iter().any(|(key, value)| {
            let flags = value.trim().parse::<u32>();
            key.strip_suffix("-flags") == Some(k)
                && flags.is_ok_and(|n| n & AGENT_FLAGS == crate::rules::AGENT_OWNED)
        })
    };
    typed.iter().copied().filter(|k| agent_owned(k)).collect()
}

/// Clears the agent bits of each `<key>-flags`, so the profile keeps the secret.
pub fn vpn_in_profile(mut data: Vec<(String, String)>, keys: &[&str]) -> Vec<(String, String)> {
    for (key, value) in &mut data {
        if let Some(flags) = (key.strip_suffix("-flags"))
            .filter(|k| keys.contains(k))
            .and_then(|_| value.trim().parse::<u32>().ok())
        {
            *value = (flags & !AGENT_FLAGS).to_string();
        }
    }
    data
}

/// Puts back the `*-flags` that leave an untyped secret to an agent: NetworkManager would write
/// the secret it holds into the keyfile.
fn keep_vpn_flags(
    was: &HashMap<String, String>,
    data: &mut HashMap<String, String>,
    typed: &[&str],
) {
    let agents = |v: &str| {
        let n = v.trim().parse::<u32>();
        n.is_ok_and(|n| n <= 0x7 && n & AGENT_FLAGS != 0)
    };
    for (key, value) in was {
        let untyped = key.strip_suffix("-flags").is_some_and(|s| !typed.contains(&s));
        if untyped && agents(value) && !data.get(key).is_some_and(|v| agents(v)) {
            data.insert(key.clone(), value.clone());
        }
    }
}

/// NetworkManager asks a secret agent for a secret with one of these flags at each connect. This
/// program refuses a connect that needs one while reprise-netagent can't open a box in the session.
pub const AGENT_FLAGS: u32 = crate::rules::AGENT_FLAGS;

/// For a secret left to an agent that can't ask in this session.
pub fn wifi_secret_unasked(password: bool) -> String {
    let secret = if password { "password" } else { "key" };
    tr!("wifi-secret-unasked", secret = secret)
}

/// `flags` when they leave their secret to a secret agent, else 0.
pub fn agent_flags(flags: u32) -> u32 {
    if flags & AGENT_FLAGS != 0 { flags } else { 0 }
}

/// False for a PSK profile whose flags leave the key to an agent.
pub fn psk_in_profile(security: &Props) -> bool {
    match text(security, "key-mgmt").as_str() {
        "wpa-psk" | "sae" => agent_flags(uint(security, "psk-flags")) == 0,
        _ => true,
    }
}

/// Whether a passphrase or a LEAP password is left to a secret agent.
pub fn agent_key(security: &Props) -> bool {
    let flags = match (text(security, "key-mgmt").as_str(), text(security, "auth-alg")) {
        ("wpa-psk" | "sae", _) => "psk-flags",
        ("ieee8021x", alg) if alg == "leap" => "leap-password-flags",
        _ => return false,
    };
    agent_flags(uint(security, flags)) != 0
}

/// The secret of each of the group's EAP methods.
fn login_secrets(dot1x: &Props) -> Vec<LoginSecret> {
    let phase2 = match text(dot1x, "phase2-auth") {
        auth if auth.is_empty() => text(dot1x, "phase2-autheap"),
        auth => auth,
    };
    strings(dot1x, "eap").iter().map(|m| LoginSecret::of(m, &phase2)).collect()
}

/// Whether one of them is left to a secret agent.
pub fn agent_login(dot1x: &Props) -> bool {
    login_secrets(dot1x).iter().any(|s| agent_flags(uint(dot1x, s.flags_key())) != 0)
}

/// How many required keys are never saved, so the box asks them at every connect.
pub fn wireguard_unsaved_keys(s: &HashMap<String, Props>) -> usize {
    use crate::rules::{NOT_REQUIRED, NOT_SAVED};
    let typed = |g: &Props, key: &str| uint(g, key) & (NOT_SAVED | NOT_REQUIRED) == NOT_SAVED;
    s.get("wireguard").map_or(0, |wg| {
        usize::from(typed(wg, "private-key-flags"))
            + (dicts(wg, "peers").iter()).filter(|p| typed(p, "preshared-key-flags")).count()
    })
}

/// For more unsaved keys than the box holds ([`crate::rules::BOX_KEYS_MAX`]).
pub fn wireguard_too_many_keys(count: usize) -> String {
    tr!("wireguard-too-many-keys", count = count, max = crate::rules::BOX_KEYS_MAX)
}

/// Whether its private key or a peer's preshared key is left to a secret agent.
pub fn wireguard_agent_key(s: &HashMap<String, Props>) -> bool {
    let asked = |g: &Props, key: &str| agent_flags(uint(g, key)) != 0;
    s.get("wireguard").is_some_and(|wg| {
        asked(wg, "private-key-flags")
            || dicts(wg, "peers").iter().any(|p| asked(p, "preshared-key-flags"))
    })
}

/// An OpenVPN key's password is left out: the plugin asks for one only when the key file is
/// encrypted.
pub fn vpn_agent_secret(s: &HashMap<String, Props>) -> bool {
    let Some(vpn) = s.get("vpn") else {
        return false;
    };
    let data: Vec<(String, String)> = vpn_data(s).into_iter().collect();
    if text(vpn, "service-type").ends_with(".openvpn") {
        let c = crate::ovpn::from_data("", &data);
        return c.auth.user() && c.asked("password-flags");
    }
    data.iter().any(|(k, v)| {
        k.ends_with("-flags") && v.trim().parse().is_ok_and(|f: u32| agent_flags(f) != 0)
    })
}

/// A saved profile is never duplicated: a key typed for one rewrites its key instead. The plan
/// borrows the key, so the `Cmd`'s copy is the only one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectPlan<'a> {
    Activate(String),
    Rekey { conn_path: String, key: &'a Key },
    Add { key: Option<&'a Key> },
}

/// `known` is the saved profile for the SSID.
pub fn connect_plan<'a>(known: Option<&str>, key: Option<&'a Key>) -> ConnectPlan<'a> {
    match (known, key) {
        (Some(conn_path), Some(key)) => {
            ConnectPlan::Rekey { conn_path: conn_path.to_string(), key }
        }
        (Some(conn_path), None) => ConnectPlan::Activate(conn_path.to_string()),
        (None, key) => ConnectPlan::Add { key },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Variant;

    #[test]
    fn logged_connect_does_not_carry_the_passphrase() {
        let cmd = Cmd::Connect {
            device: "/dev/0".into(),
            ap: "/ap/1".into(),
            ssid: "home".into(),
            key: Some(Key::Psk(Psk::new("hunter2"))),
            hidden: false,
            unsaved: false,
        };
        let logged = format!("{cmd:?}");
        assert!(!logged.contains("hunter2"), "{logged}");
        assert!(logged.contains("home"));
        assert_eq!(&*Psk::new("hunter2"), "hunter2");
    }

    #[test]
    fn logged_connect_carries_no_enterprise_login() {
        let cmd = Cmd::Connect {
            device: "/dev/0".into(),
            ap: "/ap/1".into(),
            ssid: "campus".into(),
            key: Some(Key::Enterprise(Box::new(Enterprise {
                identity: "alice".into(),
                anonymous_identity: "anon@uni.example".into(),
                password: Psk::new("hunter2"),
                private_key_password: Psk::new("swordfish"),
                ..Enterprise::default()
            }))),
            hidden: false,
            unsaved: false,
        };
        let logged = format!("{cmd:?}");
        for said in ["hunter2", "swordfish", "alice", "anon@"] {
            assert!(!logged.contains(said), "{logged}");
        }
        assert!(logged.contains("Peap"), "{logged}");
    }

    fn on(iface: &str) -> Radio {
        Radio { iface: iface.into(), mac: None }
    }

    pub(super) fn props(entries: Vec<(&str, Variant<'static>)>) -> Props {
        entries.into_iter().map(|(k, v)| (k.to_string(), v.try_to_owned().unwrap())).collect()
    }

    /// Each key stands behind its group and a dot.
    pub(super) fn profile(keys: Vec<(&str, Variant<'static>)>) -> HashMap<String, Props> {
        let mut groups = HashMap::<String, Props>::new();
        for (key, value) in keys {
            let (group, key) = key.split_once('.').unwrap();
            groups.entry(group.into()).or_default().extend(props(vec![(key, value)]));
        }
        groups
    }

    #[test]
    fn state_codes_map() {
        assert_eq!(State::from_code(10), State::Unmanaged);
        assert_eq!(State::from_code(30), State::Disconnected);
        assert_eq!(State::from_code(50), State::Connecting);
        assert_eq!(State::from_code(100), State::Connected);
        assert_eq!(State::from_code(120), State::Failed);
        assert_eq!(State::from_code(110), State::Connecting);
    }

    #[test]
    fn security_from_flags() {
        for (what, flags, wpa, rsn, security) in [
            ("no privacy", 0, 0, 0, Security::Open),
            ("PSK", 1, 0, 0x100, Security::Psk),
            ("SAE", 1, 0, 0x400, Security::Sae),
            ("PSK beside SAE", 1, 0, 0x500, Security::Psk),
            ("WPA1 PSK beside SAE", 1, 0x100, 0x400, Security::Psk),
            ("802.1X", 1, 0, 0x200, Security::Enterprise),
            ("privacy alone", 1, 0, 0, Security::Wep),
            ("OWE", 1, 0, 0x800, Security::Owe),
            ("the open half of a transition pair", 0, 0, 0x1000, Security::Owe),
            ("PSK beside OWE", 1, 0, 0x900, Security::Psk),
            ("Suite B", 1, 0, 0x2000, Security::Enterprise),
            ("Suite B beside 802.1X", 1, 0, 0x2200, Security::Enterprise),
        ] {
            assert_eq!(Security::from_flags(flags, wpa, rsn), security, "{what}");
        }
    }

    #[test]
    fn shell_names_number_per_kind() {
        assert_eq!(
            shell_names(&[Kind::Wired, Kind::Wifi, Kind::Wired]),
            vec![
                "Local Area Connection".to_string(),
                "Wireless Network Connection".to_string(),
                "Local Area Connection 2".to_string(),
            ]
        );
    }

    #[test]
    fn subnet_mask_from_prefix() {
        assert_eq!(subnet_mask(24), "255.255.255.0");
        assert_eq!(subnet_mask(16), "255.255.0.0");
        assert_eq!(subnet_mask(22), "255.255.252.0");
        assert_eq!(subnet_mask(0), "0.0.0.0");
        assert_eq!(subnet_mask(32), "255.255.255.255");
    }

    #[test]
    fn fold_device_reads_a_wired_device() {
        let address =
            props(vec![("address", Variant::from("10.0.0.5")), ("prefix", Variant::from(24u32))]);
        let d = fold_device(&DeviceProps {
            path: "/org/freedesktop/NetworkManager/Devices/2".into(),
            device: props(vec![
                ("Interface", Variant::from("enp3s0")),
                ("DeviceType", Variant::from(1u32)),
                ("State", Variant::from(100u32)),
                ("Managed", Variant::from(true)),
                ("Driver", Variant::from("e1000e")),
                ("HwAddress", Variant::from("52:54:00:12:34:56")),
            ]),
            link: props(vec![("Speed", Variant::from(1000u32)), ("Carrier", Variant::from(true))]),
            ip4: Some(props(vec![
                ("AddressData", Variant::from(vec![address])),
                ("Gateway", Variant::from("10.0.0.1")),
            ])),
            ip6: Some(props(vec![(
                "AddressData",
                Variant::from(vec![props(vec![
                    ("address", Variant::from("fe80::5054:ff:fe12:3456")),
                    ("prefix", Variant::from(64u32)),
                ])]),
            )])),
            dhcp4: Some(props(vec![
                ("expiry", Variant::from("1765620000")),
                ("dhcp_lease_time", Variant::from("86400")),
                ("dhcp_server_identifier", Variant::from("10.0.0.1")),
            ])),
            dhcp: true,
            ..DeviceProps::default()
        });
        assert_eq!(d.iface, "enp3s0");
        assert_eq!(d.kind, Kind::Wired);
        assert_eq!(d.state, State::Connected);
        assert_eq!(d.product, "e1000e (enp3s0)");
        assert!(d.managed);
        assert!(d.carrier);
        assert_eq!(d.speed_mbit, 1000);
        assert_eq!(
            d.ip4,
            Some(Ip4 {
                addr: "10.0.0.5".into(),
                prefix: 24,
                gateway: "10.0.0.1".into(),
                dns: vec![],
                dhcp: true,
                lease: Some(Lease {
                    obtained: 1_765_533_600,
                    expires: 1_765_620_000,
                    server: "10.0.0.1".into(),
                }),
            })
        );
        assert_eq!(d.mac, "52:54:00:12:34:56");
        assert_eq!(d.ip6, ["fe80::5054:ff:fe12:3456"]);
        assert_eq!(d.wifi, None);
    }

    #[test]
    fn fold_device_reads_wifi_aps() {
        let ap = |ssid: &str, strength: u8, rsn: u32| {
            props(vec![
                ("Ssid", Variant::from(ssid.as_bytes().to_vec())),
                ("Strength", Variant::from(strength)),
                ("Flags", Variant::from(1u32)),
                ("WpaFlags", Variant::from(0u32)),
                ("RsnFlags", Variant::from(rsn)),
            ])
        };
        let d = fold_device(&DeviceProps {
            path: "/org/freedesktop/NetworkManager/Devices/3".into(),
            device: props(vec![
                ("Interface", Variant::from("wlan0")),
                ("DeviceType", Variant::from(2u32)),
                ("State", Variant::from(100u32)),
                ("Managed", Variant::from(true)),
                ("Driver", Variant::from("iwlwifi")),
            ]),
            link: props(vec![("Bitrate", Variant::from(130000u32))]),
            aps: vec![
                ("/ap/1".to_string(), ap("weak", 30, 0x100)),
                ("/ap/2".to_string(), ap("str\u{202e}ong", 80, 0x200)),
            ],
            known_ssids: HashMap::from([(
                "weak".into(),
                Saved { has_key: false, manual: true, profiles: vec![SavedProfile::default()] },
            )]),
            active_ap: Some("/ap/2".to_string()),
            hotspot: Some("Desk".into()),
            ..DeviceProps::default()
        });
        assert_eq!(d.kind, Kind::Wifi);
        assert!(d.carrier);
        assert_eq!(d.speed_mbit, 130);
        assert_eq!(d.hotspot.as_deref(), Some("Desk"));
        let wifi = d.wifi.expect("a Wi-Fi device has a Wifi block");
        assert_eq!(wifi.active_ssid.as_deref(), Some("strong"));
        assert_eq!(wifi.strength, 80);
        assert_eq!(
            wifi.aps,
            vec![
                AccessPoint {
                    path: "/ap/2".into(),
                    ssid: "str\u{202e}ong".into(),
                    strength: 80,
                    security: Security::Enterprise,
                    known: false,
                    keyless: false,
                    manual: false,
                    profiles: vec![],
                    active: true,
                },
                AccessPoint {
                    path: "/ap/1".into(),
                    ssid: "weak".into(),
                    strength: 30,
                    security: Security::Psk,
                    known: true,
                    keyless: true,
                    manual: true,
                    profiles: vec![SavedProfile::default()],
                    active: false,
                },
            ]
        );
    }

    #[test]
    fn the_hotspot_line_counts_its_devices_when_known() {
        let mut d = Device::default();
        assert_eq!(d.hotspot_line(), None);
        d.hotspot = Some("Desk".into());
        assert_eq!(d.hotspot_line().as_deref(), Some("Hotspot: Desk"));
        let mut line = |n| {
            d.hotspot_clients = Some(n);
            d.hotspot_line().unwrap()
        };
        assert_eq!(line(0), "Hotspot: Desk (no devices)");
        assert_eq!(line(1), "Hotspot: Desk (1 device)");
        assert_eq!(line(3), "Hotspot: Desk (3 devices)");
    }

    #[test]
    fn an_unknown_vpn_kind_is_its_own_label() {
        assert_eq!(vpn_kind_label("someplugin"), "someplugin");
        assert_eq!(vpn_kind_label("openswan"), "IPsec (Libreswan)", "its older name");
    }

    fn client(ssid: &str, autoconnect: bool, psk_flags: Option<u32>) -> HashMap<String, Props> {
        let mut s = profile(vec![
            ("connection.type", "802-11-wireless".into()),
            ("connection.id", ssid.to_string().into()),
            ("connection.autoconnect", autoconnect.into()),
            ("802-11-wireless.ssid", ssid.as_bytes().to_vec().into()),
        ]);
        if let Some(flags) = psk_flags {
            s.extend(profile(vec![
                ("802-11-wireless-security.key-mgmt", "wpa-psk".into()),
                ("802-11-wireless-security.psk-flags", flags.into()),
            ]));
        }
        s
    }

    #[test]
    fn a_network_saved_twice_is_manual_only_when_both_profiles_are() {
        let saved = |second_auto| {
            vec![
                ("/Settings/1".to_string(), client("Cafe", false, Some(1))),
                ("/Settings/2".to_string(), client("Cafe", second_auto, Some(0))),
            ]
        };
        let cafe = |second_auto| {
            let mut known = known_on(&saved(second_auto), &on("wlan0"), None);
            known.remove(&"Cafe".into()).unwrap()
        };
        let both = cafe(true);
        assert!(!both.has_key, "the first profile gives the key");
        assert!(!both.manual, "the second profile autoconnects");
        assert!(cafe(false).manual, "neither profile autoconnects");
        assert_eq!(both.profiles.len(), 2, "Forget deletes both");
        assert_eq!(
            client_profiles(&saved(true), &on("wlan0"), &"Cafe".into()),
            ["/Settings/1", "/Settings/2"]
        );
    }

    #[test]
    fn the_saved_connections_give_the_known_networks_and_the_vpns() {
        let work = [
            ("ca", "/c/work-ca.pem"),
            ("cert", "/c/work.p12"),
            ("key", "/c/work.p12"),
            ("ta", "/c/work-tls-auth.pem"),
            ("remote", "vpn.example.org"),
        ];
        let work: HashMap<String, String> = work.map(|(k, v)| (k.into(), v.into())).into();
        let saved = vec![
            (
                "/Settings/1".to_string(),
                profile(vec![
                    ("connection.type", "802-11-wireless".into()),
                    ("connection.id", "Intrepid 5".into()),
                    ("connection.uuid", "uuid-1".into()),
                    ("802-11-wireless.ssid", b"Intrepid 5".to_vec().into()),
                    ("802-11-wireless-security.key-mgmt", "wpa-psk".into()),
                    ("802-11-wireless-security.psk-flags", 0u32.into()),
                ]),
            ),
            (
                // Another desktop's profile: its applet keeps the key in
                // a wallet and NetworkManager never sees it.
                "/Settings/6".to_string(),
                profile(vec![
                    ("connection.type", "802-11-wireless".into()),
                    ("connection.id", "Office".into()),
                    ("connection.uuid", "uuid-6".into()),
                    ("connection.autoconnect", false.into()),
                    ("802-11-wireless.ssid", b"Office".to_vec().into()),
                    ("802-11-wireless-security.key-mgmt", "wpa-psk".into()),
                    ("802-11-wireless-security.psk-flags", 1u32.into()),
                ]),
            ),
            (
                "/Settings/2".to_string(),
                profile(vec![("connection.type", "802-11-wireless".into())]),
            ),
            (
                "/Settings/3".to_string(),
                profile(vec![
                    ("connection.type", "vpn".into()),
                    ("connection.id", "Work".into()),
                    ("vpn.service-type", "org.freedesktop.NetworkManager.openvpn".into()),
                    ("vpn.data", work.into()),
                ]),
            ),
            (
                "/Settings/4".to_string(),
                profile(vec![
                    ("connection.type", "wireguard".into()),
                    ("connection.id", "Away".into()),
                    ("connection.uuid", "uuid-4".into()),
                    ("connection.interface-name", "wg0".into()),
                ]),
            ),
            (
                "/Settings/5".to_string(),
                profile(vec![
                    ("connection.type", "802-3-ethernet".into()),
                    ("802-1x.ca-cert", cert_path("/c/work-ca.pem".as_ref()).into()),
                ]),
            ),
        ];
        assert_eq!(
            known_on(&saved, &on("wlan0"), None),
            HashMap::from([
                (
                    "Intrepid 5".into(),
                    Saved {
                        has_key: true,
                        manual: false,
                        profiles: vec![SavedProfile {
                            uuid: "uuid-1".into(),
                            id: "Intrepid 5".into(),
                            shared: true,
                            autoconnect: true,
                            key_mgmt: "wpa-psk".into(),
                            remembered: true,
                            mine: false,
                            login: None,
                            agent_login: AgentLogin::default(),
                        }]
                    }
                ),
                (
                    "Office".into(),
                    Saved {
                        has_key: false,
                        manual: true,
                        profiles: vec![SavedProfile {
                            uuid: "uuid-6".into(),
                            id: "Office".into(),
                            shared: true,
                            autoconnect: false,
                            key_mgmt: "wpa-psk".into(),
                            remembered: true,
                            mine: false,
                            login: None,
                            agent_login: AgentLogin::default(),
                        }]
                    }
                ),
            ]),
            "a profile with autoconnect off joins only when picked"
        );
        assert_eq!(
            saved_vpns(&saved, true),
            vec![
                Vpn {
                    conn_path: "/Settings/4".into(),
                    uuid: "uuid-4".into(),
                    name: "Away".into(),
                    kind: "wireguard".into(),
                    iface: "wg0".into(),
                    state: VpnState::Down,
                    ip6_outside: None,
                    files: BTreeSet::new(),
                },
                Vpn {
                    conn_path: "/Settings/3".into(),
                    uuid: String::new(),
                    name: "Work".into(),
                    kind: "openvpn".into(),
                    iface: String::new(),
                    state: VpnState::Down,
                    ip6_outside: None,
                    files: ["/c/work-tls-auth.pem", "/c/work.p12"].map(PathBuf::from).into(),
                },
            ]
        );
    }

    #[test]
    fn the_default_ipv6_route_of_another_tunnel_is_none_outside() {
        let holds = |kind: &str, default: bool| {
            let v = |x: Variant<'static>| x.try_to_owned().unwrap();
            let kind = v(Variant::from(kind.to_string()));
            holds_ip6_route(&Props::from([
                ("Type".to_string(), kind),
                ("Default6".to_string(), v(Variant::from(default))),
            ]))
        };
        assert!(holds("802-11-wireless", true) && !holds("802-11-wireless", false));
        assert!(!holds("wireguard", true) && !holds("vpn", true));
    }

    #[test]
    fn a_wpa_or_leap_key_can_be_left_to_an_agent() {
        let cases = [
            ("wpa-psk", "", "psk-flags"),
            ("sae", "", "psk-flags"),
            ("ieee8021x", "leap", "leap-password-flags"),
        ];
        for (mgmt, alg, key) in cases {
            for (flags, held) in [(0u32, false), (1, true), (2, true)] {
                let s = props(vec![
                    ("key-mgmt", Variant::from(mgmt)),
                    ("auth-alg", Variant::from(alg)),
                    (key, Variant::from(flags)),
                ]);
                assert_eq!(agent_key(&s), held, "{mgmt} {key} {flags}");
            }
        }
        let eap =
            props(vec![("key-mgmt", Variant::from("wpa-eap")), ("psk-flags", Variant::from(2u32))]);
        assert!(!agent_key(&eap), "an 802.1X password is not a Wi-Fi key");
    }

    #[test]
    fn a_login_names_each_secret_its_flags_leave_to_the_agent() {
        let of = |entries: Vec<(&str, u32)>| {
            let entries = entries.into_iter().map(|(k, f)| (k, Variant::from(f)));
            AgentLogin::of(&props(entries.collect()))
        };
        assert_eq!(
            of(vec![("password-flags", 1), ("private-key-password-flags", 0)]),
            AgentLogin { password: true, key_password: false }
        );
        assert_eq!(
            of(vec![("private-key-password-flags", 2)]),
            AgentLogin { password: false, key_password: true },
            "asked at each connect"
        );
        assert_eq!(of(vec![("password-flags", 4)]), AgentLogin::default(), "not required");
    }

    #[test]
    fn a_profile_leaves_a_login_vpn_or_wireguard_secret_to_the_agent_by_its_flags() {
        let dot1x = |eap: &str, key: &str, flags: u32| {
            let key = format!("802-1x.{key}");
            profile(vec![("802-1x.eap", vec![eap.to_string()].into()), (&key, flags.into())])
        };
        let login = dot1x("peap", "password-flags", 2);
        assert!(agent_login(&login["802-1x"]));
        assert!(!agent_login(&dot1x("tls", "password-flags", 2)["802-1x"]));
        assert!(agent_login(&dot1x("tls", "private-key-password-flags", 1)["802-1x"]));
        assert!(!agent_login(&dot1x("peap", "password-flags", 0)["802-1x"]));
        let inner_tls = profile(vec![
            ("802-1x.eap", vec!["ttls"].into()),
            ("802-1x.phase2-autheap", "tls".into()),
            ("802-1x.phase2-private-key-password-flags", 1u32.into()),
        ]);
        assert!(agent_login(&inner_tls["802-1x"]), "a phase 2 TLS key's password");
        let openvpn = |ty: &str, flags: &str| {
            let data = HashMap::from([
                ("connection-type".to_string(), ty.to_string()),
                ("password-flags".to_string(), flags.to_string()),
            ]);
            profile(vec![
                ("connection.type", "vpn".into()),
                ("vpn.service-type", "org.freedesktop.NetworkManager.openvpn".into()),
                ("vpn.data", data.into()),
            ])
        };
        assert!(vpn_agent_secret(&openvpn("password", "1")));
        assert!(vpn_agent_secret(&openvpn("password", "2")));
        assert!(!vpn_agent_secret(&openvpn("password", "0")));
        assert!(!vpn_agent_secret(&openvpn("tls", "2")), "a certificate login asks no password");
        let mut vpnc = openvpn("password", "0");
        let data = HashMap::from([("Xauth password-flags".to_string(), "2".to_string())]);
        let vpn = vpnc.get_mut("vpn").unwrap();
        vpn.insert(
            "service-type".into(),
            Variant::from("org.freedesktop.NetworkManager.vpnc").try_into().unwrap(),
        );
        vpn.insert("data".into(), Variant::from(data).try_into().unwrap());
        assert!(vpn_agent_secret(&vpnc), "another plugin's secret by its flags");
        let wireguard = |key: u32, psk: u32| {
            let peer = HashMap::from([("preshared-key-flags".to_string(), Variant::from(psk))]);
            profile(vec![
                ("connection.type", "wireguard".into()),
                ("wireguard.private-key-flags", key.into()),
                ("wireguard.peers", vec![peer].into()),
            ])
        };
        assert!(!wireguard_agent_key(&wireguard(0, 4)));
        assert!(wireguard_agent_key(&wireguard(1, 4)));
        assert!(wireguard_agent_key(&wireguard(0, 2)));
        assert_eq!(wireguard_unsaved_keys(&wireguard(2, 2)), 2);
        assert_eq!(wireguard_unsaved_keys(&wireguard(1, 6)), 0, "kept or not required");
    }

    #[test]
    fn connectivity_codes_map() {
        assert_eq!(Connectivity::from_code(0), Connectivity::Unknown);
        assert_eq!(Connectivity::from_code(1), Connectivity::None);
        assert_eq!(Connectivity::from_code(2), Connectivity::Portal);
        assert_eq!(Connectivity::from_code(3), Connectivity::Limited);
        assert_eq!(Connectivity::from_code(4), Connectivity::Full);
    }

    #[test]
    fn hotspot_profiles_are_the_access_point_ones() {
        let wifi = |mode: &str, ssid: &str| {
            profile(vec![
                ("802-11-wireless.mode", mode.to_string().into()),
                ("802-11-wireless.ssid", ssid.as_bytes().to_vec().into()),
            ])
        };
        let saved = vec![
            ("/Settings/1".to_string(), wifi("infrastructure", "Home")),
            ("/Settings/2".to_string(), wifi("ap", "Desk")),
        ];
        assert_eq!(
            hotspot_profiles(&saved),
            HashMap::from([("/Settings/2".to_string(), "Desk".to_string())])
        );
    }

    #[test]
    fn a_hotspot_or_a_profile_bound_to_another_radio_is_no_known_network_on_a_radio() {
        let wifi = |iface: &str, mode: &str, ssid: &str| {
            profile(vec![
                ("connection.type", "802-11-wireless".into()),
                ("connection.interface-name", iface.to_string().into()),
                ("802-11-wireless.mode", mode.to_string().into()),
                ("802-11-wireless.ssid", ssid.as_bytes().to_vec().into()),
            ])
        };
        let saved = vec![
            ("/Settings/1".to_string(), wifi("", "", "Home")),
            ("/Settings/2".to_string(), wifi("wlan0", "ap", "Desk")),
            ("/Settings/3".to_string(), wifi("", "adhoc", "Party")),
            ("/Settings/4".to_string(), wifi("", "mesh", "Mesh")),
            ("/Settings/5".to_string(), wifi("wlan0", "infrastructure", "Office")),
        ];
        let known = |iface| {
            let mut ssids: Vec<String> =
                (known_on(&saved, &on(iface), None).into_keys()).map(|s| s.to_string()).collect();
            ssids.sort();
            ssids
        };
        assert_eq!(known("wlan0"), ["Home", "Office"]);
        assert_eq!(known("wlan1"), ["Home"]);
        let profile = |iface, ssid: &str| client_profile(&saved, &on(iface), &ssid.into());
        assert_eq!(profile("wlan1", "Desk"), None, "a hotspot is never joined");
        assert_eq!(profile("wlan0", "Desk"), None, "not even on its own radio");
        assert_eq!(profile("wlan1", "Office"), None, "bound to wlan0");
        assert_eq!(profile("wlan0", "Office").as_deref(), Some("/Settings/5"));
        assert_eq!(profile("wlan1", "Home").as_deref(), Some("/Settings/1"));
    }

    #[test]
    fn a_profile_bound_by_mac_address_is_known_only_on_the_radio_with_that_permanent_address() {
        let wlan0 = [2, 0, 0, 0, 0, 0];
        let wlan1 = [2, 0, 0, 0, 1, 0];
        let wifi = |ssid: &str, key: &str, value: Variant<'static>| {
            profile(vec![
                ("connection.type", "802-11-wireless".into()),
                ("802-11-wireless.ssid", ssid.as_bytes().to_vec().into()),
                (&format!("802-11-wireless.{key}"), value),
            ])
        };
        let saved = vec![
            ("/Settings/1".to_string(), wifi("Lab", "mac-address", Variant::from(wlan1.to_vec()))),
            (
                "/Settings/2".to_string(),
                wifi(
                    "Cafe",
                    "mac-address-blacklist",
                    Variant::from(vec!["02:00:00:00:00:00".to_string()]),
                ),
            ),
            (
                "/Settings/3".to_string(),
                wifi(
                    "Park",
                    "mac-address-denylist",
                    Variant::from(vec!["02:00:00:00:01:00".to_string()]),
                ),
            ),
        ];
        let known = |mac| {
            let radio = Radio { iface: "wlan9".into(), mac };
            let mut ssids: Vec<String> =
                (known_on(&saved, &radio, None).into_keys()).map(|s| s.to_string()).collect();
            ssids.sort();
            ssids
        };
        assert_eq!(known(Some(wlan0)), ["Park"]);
        assert_eq!(known(Some(wlan1)), ["Cafe", "Lab"]);
        assert_eq!(
            known(None),
            ["Cafe", "Park"],
            "a radio with no address joins no profile bound by one and is on no deny list"
        );
        let lab = |mac| {
            let radio = Radio { iface: "wlan9".into(), mac: Some(mac) };
            client_profile(&saved, &radio, &"Lab".into())
        };
        assert_eq!(lab(wlan0), None);
        assert_eq!(lab(wlan1).as_deref(), Some("/Settings/1"));

        let device = props(vec![("Interface", Variant::from("wlan1"))]);
        let radio = |perm: &str| {
            let wireless = props(vec![
                ("PermHwAddress", Variant::from(perm.to_string())),
                ("HwAddress", Variant::from("02:00:00:00:01:00")),
            ]);
            Radio::of(&device, &wireless).mac
        };
        assert_eq!(radio("02:00:00:00:00:00"), Some(wlan0), "the permanent address");
        assert_eq!(radio(""), Some(wlan1), "no permanent address: the current one");
    }

    fn wired_saved(path: &str, id: &str) -> (String, HashMap<String, Props>) {
        let saved = profile(vec![
            ("connection.id", id.to_string().into()),
            ("connection.uuid", path.replace("/S/", "uuid-").into()),
            ("connection.type", "802-3-ethernet".into()),
            ("ipv4.method", "auto".into()),
        ]);
        (path.to_string(), saved)
    }

    #[test]
    fn a_wired_row_is_named_by_the_profile_it_runs_else_by_its_only_one() {
        let saved = [wired_saved("/S/1", "Wired connection 1"), wired_saved("/S/2", "Office")];
        let id = |running, available: &[&str]| {
            let available: Vec<String> = available.iter().map(|s| s.to_string()).collect();
            wired_profile(running, &available, &saved).map(|p| (p.uuid, p.id))
        };
        assert_eq!(id(Some("/S/2"), &["/S/1", "/S/2"]), Some(("uuid-2".into(), "Office".into())));
        assert_eq!(id(None, &["/S/1"]), Some(("uuid-1".into(), "Wired connection 1".into())));
        assert_eq!(id(None, &["/S/1", "/S/2"]), None, "two to pick from, none running");
        assert_eq!(id(None, &[]), None);
        assert_eq!(id(Some("/S/9"), &[]), None, "a profile not saved");
        let mut d = Device { shell_name: "Local Area Connection".into(), ..Device::default() };
        assert_eq!(d.name(), "Local Area Connection");
        d.profile = Some(Profile {
            uuid: "uuid-2".into(),
            id: "Office".into(),
            transient: false,
            ..Default::default()
        });
        assert_eq!(d.name(), "Office");
    }

    #[test]
    fn a_radio_keeps_only_the_profile_it_runs_for_properties() {
        let saved = [wired_saved("/S/1", "Home"), wired_saved("/S/2", "Cafe")];
        let available = ["/S/1".to_string()];
        let uuid = |p: Option<Profile>| p.map(|p| p.uuid);
        let (row, running) = device_profiles(true, Some("/S/2"), &available, &saved);
        assert_eq!((uuid(row), uuid(running)), (None, Some("uuid-2".into())));
        let (row, running) = device_profiles(true, None, &available, &saved);
        assert_eq!(
            (uuid(row), uuid(running)),
            (None, None),
            "a profile it could run is not the one it runs"
        );
        let (row, running) = device_profiles(false, None, &available, &saved);
        assert_eq!((uuid(row), uuid(running)), (Some("uuid-1".into()), None));
    }

    #[test]
    fn a_profile_netplan_generated_names_no_row() {
        let run = "/run/NetworkManager/system-connections/netplan-ens18.nmconnection";
        assert!(generated("netplan-ens18", run));
        assert!(
            !generated(
                "netplan-ens18",
                "/etc/NetworkManager/system-connections/netplan-ens18.nmconnection"
            ),
            "a keyfile in /etc is the user's own"
        );
        assert!(!generated("Office", run), "a renamed profile keeps its name");
        let mut d = Device {
            shell_name: "Local Area Connection".into(),
            profile: Some(Profile {
                id: "netplan-ens18".into(),
                generated: true,
                ..Default::default()
            }),
            ..Device::default()
        };
        assert_eq!(d.name(), "Local Area Connection");
        assert!(d.renamable().is_some(), "Rename still gives it a name");
        d.profile.as_mut().unwrap().generated = false;
        assert_eq!(d.name(), "netplan-ens18");
    }

    #[test]
    fn a_rename_sets_the_id_alone_and_sends_no_secrets() {
        let (_, current) = wired_saved("/S/1", "Wired connection 1");
        let s = renamed(current, "  Office  ");
        assert_eq!(s["connection"]["id"], Variant::from("Office"));
        assert_eq!(s["connection"]["uuid"], Variant::from("uuid-1"));
        assert_eq!(s["ipv4"]["method"], Variant::from("auto"));
        assert_eq!(s.len(), 2, "no group is added");
    }

    fn static_ipv4() -> HashMap<String, Props> {
        let (_, mut s) = wired_saved("/S/1", "Office");
        let addr = props(vec![
            ("address", Variant::from("192.168.1.50")),
            ("prefix", Variant::from(24u32)),
        ]);
        let ns = |a: [u8; 4]| u32::from_ne_bytes(a);
        s.extend(profile(vec![
            ("ipv4.method", "manual".into()),
            ("ipv4.address-data", vec![addr].into()),
            ("ipv4.addresses", vec![vec![1u32, 24, 2]].into()),
            ("ipv4.gateway", "192.168.1.1".into()),
            ("ipv4.dns", vec![ns([192, 168, 1, 1]), ns([9, 9, 9, 9])].into()),
            ("ipv4.dns-data", vec!["192.168.1.1", "9.9.9.9"].into()),
            ("ipv4.route-metric", 100i64.into()),
        ]));
        s
    }

    #[test]
    fn a_profiles_ipv4_reads_as_the_tcp_ip_sheet_shows_it() {
        assert_eq!(
            ProfileIp4::read(&static_ipv4()),
            Some(ProfileIp4 {
                manual: true,
                addr: "192.168.1.50".into(),
                prefix: 24,
                gateway: "192.168.1.1".into(),
                dns: vec!["192.168.1.1".into(), "9.9.9.9".into()],
                own_dns: true,
            })
        );
        let (_, dhcp) = wired_saved("/S/1", "Office");
        assert_eq!(ProfileIp4::read(&dhcp), Some(ProfileIp4::default()));
        let mut shared = dhcp.clone();
        shared.extend(profile(vec![("ipv4.method", "shared".into())]));
        assert_eq!(ProfileIp4::read(&shared), None, "shared is not edited");
        let mut ignoring = dhcp;
        ignoring.extend(profile(vec![
            ("ipv4.method", "auto".into()),
            ("ipv4.ignore-auto-dns", true.into()),
            ("ipv4.dns-data", vec!["1.1.1.1"].into()),
        ]));
        let read = ProfileIp4::read(&ignoring).unwrap();
        assert!(read.own_dns && !read.manual);
        assert_eq!(read.dns, ["1.1.1.1"], "dns-data stands in for dns");
    }

    #[test]
    fn going_back_to_dhcp_drops_the_address_and_keeps_other_settings() {
        let s = with_ip4(static_ipv4(), &ProfileIp4::default());
        let g = &s["ipv4"];
        assert_eq!(g["method"], Variant::from("auto"));
        for gone in ["address-data", "addresses", "gateway", "dns"] {
            assert!(!g.contains_key(gone), "{gone} is dropped");
        }
        assert_eq!(g["dns-data"], Variant::from(Vec::<String>::new()));
        assert_eq!(g["ignore-auto-dns"], Variant::from(false));
        assert_eq!(g["route-metric"], Variant::from(100i64), "routes stay");
        assert_eq!(s["connection"]["uuid"], Variant::from("uuid-1"));
    }

    #[test]
    fn a_typed_address_writes_address_data_gateway_and_name_servers() {
        let (_, dhcp) = wired_saved("/S/1", "Office");
        let ip4 = ProfileIp4 {
            manual: true,
            addr: "10.0.0.5".into(),
            prefix: 16,
            gateway: "10.0.0.1".into(),
            dns: vec!["1.1.1.1".into()],
            own_dns: true,
        };
        let s = with_ip4(dhcp, &ip4);
        let g = &s["ipv4"];
        assert_eq!(g["method"], Variant::from("manual"));
        let addr = HashMap::from([
            ("address".to_string(), Variant::from("10.0.0.5")),
            ("prefix".to_string(), Variant::from(16u32)),
        ]);
        assert_eq!(g["address-data"], Variant::from(vec![addr]));
        assert_eq!(g["gateway"], Variant::from("10.0.0.1"));
        assert_eq!(g["dns"], Variant::from(vec![u32::from_ne_bytes([1, 1, 1, 1])]));
        let back: HashMap<String, Props> = (s.into_iter())
            .map(|(k, v)| {
                let v = v.into_iter().map(|(k, v)| (k, v.try_to_owned().unwrap()));
                (k, v.collect())
            })
            .collect();
        assert_eq!(ProfileIp4::read(&back), Some(ip4));
    }

    #[test]
    fn a_typed_address_replaces_the_first_and_keeps_later_addresses() {
        let mut current = static_ipv4();
        let addr = |a: &str, p: u32| {
            props(vec![("address", Variant::from(a.to_string())), ("prefix", Variant::from(p))])
        };
        current.get_mut("ipv4").unwrap().insert(
            "address-data".into(),
            Variant::from(vec![addr("192.168.1.50", 24), addr("10.0.0.5", 8)])
                .try_to_owned()
                .unwrap(),
        );
        let mut ip4 = ProfileIp4::read(&current).unwrap();
        ip4.addr = "192.168.1.60".into();
        let s = with_ip4(current, &ip4);
        let want = |a: &'static str, p: u32| {
            HashMap::from([
                ("address".to_string(), Variant::from(a)),
                ("prefix".to_string(), Variant::from(p)),
            ])
        };
        assert_eq!(
            s["ipv4"]["address-data"],
            Variant::from(vec![want("192.168.1.60", 24), want("10.0.0.5", 8)])
        );
    }

    fn owned(s: crate::wg::Settings) -> HashMap<String, Props> {
        (s.into_iter())
            .map(|(k, v)| {
                let v = v.into_iter().map(|(k, v)| (k, v.try_to_owned().unwrap()));
                (k, v.collect())
            })
            .collect()
    }

    #[test]
    fn a_dhcp_profile_keeps_its_extra_address_and_gateway() {
        let (_, mut current) = wired_saved("/S/1", "Office");
        let extra =
            props(vec![("address", Variant::from("10.1.1.1")), ("prefix", Variant::from(24u32))]);
        current.extend(profile(vec![
            ("ipv4.method", "auto".into()),
            ("ipv4.address-data", vec![extra].into()),
            ("ipv4.gateway", "10.1.1.254".into()),
        ]));
        let read = ProfileIp4::read(&current).unwrap();
        assert_eq!(read, ProfileIp4::default(), "the sheet shows DHCP");
        let mut ip4 = read.clone();
        ip4.dns = vec!["9.9.9.9".into()];
        ip4.own_dns = true;
        let g = owned(with_ip4(current.clone(), &ip4)).remove("ipv4").unwrap();
        assert_eq!(g["address-data"], current["ipv4"]["address-data"]);
        assert_eq!(g["gateway"], current["ipv4"]["gateway"]);
        let typed =
            ProfileIp4 { manual: true, addr: "10.0.0.5".into(), prefix: 16, own_dns: true, ..read };
        let s = with_ip4(current, &typed);
        let want = |a: &'static str, p: u32| {
            HashMap::from([
                ("address".to_string(), Variant::from(a)),
                ("prefix".to_string(), Variant::from(p)),
            ])
        };
        assert_eq!(
            s["ipv4"]["address-data"],
            Variant::from(vec![want("10.0.0.5", 16), want("10.1.1.1", 24)]),
            "a typed address goes first and the profile's stays"
        );
        assert!(!s["ipv4"].contains_key("gateway"));
    }

    #[test]
    fn name_servers_a_dns_entry_cannot_hold_stay() {
        let mut current = static_ipv4();
        let servers = vec!["1.1.1.1#dns.example", "9.9.9.9", "10.0.0.53#home.example"];
        current
            .get_mut("ipv4")
            .unwrap()
            .insert("dns-data".into(), Variant::from(servers.clone()).try_to_owned().unwrap());
        let mut ip4 = ProfileIp4::read(&current).unwrap();
        assert_eq!(ip4.dns, servers);
        ip4.addr = "192.168.1.60".into();
        let g = owned(with_ip4(current, &ip4)).remove("ipv4").unwrap();
        assert_eq!(g["dns-data"], Variant::from(servers).try_to_owned().unwrap());
        assert!(!g.contains_key("dns"), "dns-data stands for dns");
    }

    #[test]
    fn a_plugin_vpn_edit_renames_and_rewrites_its_data_only() {
        let data = HashMap::from([
            ("remote".to_string(), "vpn.example.org".to_string()),
            ("dev".to_string(), "tun".to_string()),
        ]);
        let current = profile(vec![
            ("connection.id", "Work".into()),
            ("connection.uuid", "abcd".into()),
            ("vpn.service-type", "org.freedesktop.NetworkManager.openvpn".into()),
            ("vpn.data", data.into()),
        ]);
        assert_eq!(
            plugin_vpn(&current),
            VpnEdit::Plugin {
                uuid: "abcd".into(),
                name: "Work".into(),
                kind: "openvpn".into(),
                data: vec![
                    ("dev".into(), "tun".into()),
                    ("remote".into(), "vpn.example.org".into()),
                ],
                held: None,
            }
        );
        let s = plugin_update(
            current,
            "Office",
            &[("remote".into(), "b.example".into())],
            &[],
            HashMap::new(),
        );
        assert!(!s["vpn"].contains_key("secrets"));
        assert_eq!(s["connection"]["id"], Variant::from("Office"));
        assert_eq!(s["connection"]["uuid"], Variant::from("abcd"));
        assert_eq!(
            s["vpn"]["data"],
            Variant::from(HashMap::from([("remote".to_string(), "b.example".to_string())]))
        );
        assert_eq!(
            s["vpn"]["service-type"],
            Variant::from("org.freedesktop.NetworkManager.openvpn")
        );
    }

    #[test]
    fn a_plugin_vpn_edit_keeps_each_secret_not_typed_out_of_the_keyfile() {
        let entries = |e: &[(&str, &str)]| -> HashMap<String, String> {
            e.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
        };
        let was = entries(&[
            ("remote", "vpn.example.org"),
            ("password-flags", "1"),
            ("cert-pass-flags", "2"),
            ("proxy-password-flags", "1"),
            ("http-proxy-password-flags", "1"),
            ("tls-key-flags", "4"),
        ]);
        let current = || profile(vec![("vpn.data", was.clone().into())]);
        let edited = [
            ("remote", "vpn.example.org"),
            ("cert-pass-flags", "0"),
            ("proxy-password-flags", "x"),
            ("http-proxy-password-flags", "3"),
        ];
        let edited_data: Vec<(String, String)> =
            (edited.iter()).map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        let s = plugin_update(current(), "Work", &edited_data, &[], HashMap::new());
        assert_eq!(
            s["vpn"]["data"],
            Variant::from(entries(&[
                ("remote", "vpn.example.org"),
                ("password-flags", "1"),
                ("cert-pass-flags", "2"),
                ("proxy-password-flags", "1"),
                ("http-proxy-password-flags", "3"),
            ])),
            "a secret left to the agent stays the agent's; one in the keyfile may go"
        );
        let secrets = HashMap::from([
            ("password".to_string(), "hunter2".to_string()),
            ("cert-pass".to_string(), "from the keyring".to_string()),
        ]);
        let s = plugin_update(current(), "Work", &edited_data, &["password"], secrets);
        assert_eq!(
            s["vpn"]["data"],
            Variant::from(entries(&[
                ("remote", "vpn.example.org"),
                ("cert-pass-flags", "2"),
                ("proxy-password-flags", "1"),
                ("http-proxy-password-flags", "3"),
            ])),
            "only the typed password may leave the agent"
        );
    }

    #[test]
    fn a_typed_vpn_secret_is_the_agents_to_keep_only_when_its_flags_save_it_there() {
        let data = |flags: &str| vec![("password-flags".to_string(), flags.to_string())];
        let keys = vpn_agent_keys;
        assert_eq!(keys(&data("1"), &["password", "cert-pass"]), ["password"]);
        assert_eq!(keys(&data("5"), &["password"]), ["password"], "not required");
        assert!(keys(&data("0"), &["password"]).is_empty(), "in the profile");
        assert!(keys(&data("3"), &["password"]).is_empty(), "never saved");
        assert!(keys(&data("1"), &["cert-pass"]).is_empty(), "not typed");
        assert!(keys(&data("1"), &[]).is_empty());
    }

    #[test]
    fn a_vpn_secret_kept_in_the_profile_goes_into_vpn_secrets_with_its_flags_cleared() {
        let entries = |e: &[(&str, &str)]| -> HashMap<String, String> {
            e.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
        };
        let data = vec![
            ("remote".to_string(), "vpn.example.org".to_string()),
            ("password-flags".to_string(), "1".to_string()),
            ("cert-pass-flags".to_string(), "1".to_string()),
            ("proxy-password-flags".to_string(), "5".to_string()),
        ];
        let kept = vpn_in_profile(data, &["password", "proxy-password"]);
        let current = profile(vec![("vpn.data", entries(&[("remote", "old")]).into())]);
        let secrets = HashMap::from([
            ("password".to_string(), "typed".to_string()),
            ("cert-pass".to_string(), "held".to_string()),
        ]);
        let typed = ["password", "proxy-password"];
        let s = plugin_update(current, "Office", &kept, &typed, secrets.clone());
        assert_eq!(
            s["vpn"]["data"],
            Variant::from(entries(&[
                ("remote", "vpn.example.org"),
                ("password-flags", "0"),
                ("cert-pass-flags", "1"),
                ("proxy-password-flags", "4"),
            ])),
            "only the named secrets leave the agent, other bits kept"
        );
        assert_eq!(s["vpn"]["secrets"], Variant::from(secrets));
    }
}
