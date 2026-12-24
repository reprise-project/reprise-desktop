//! NetworkManager state folded into the model the windows draw: a pure fold of the property maps `bus` collected, testable without a daemon.
//! `bus` holds the thread, subscriptions and commands; its `watch` and `NmHandle` are re-exported here.

mod bus;

pub use bus::{NmHandle, watch};

use reprisekit::tr;
use std::collections::HashMap;
use std::time::Instant;
use zbus::OwnedVariant;
use zeroize::Zeroizing;

pub type Props = HashMap<String, OwnedVariant>;

/// The two device kinds the applet shows; everything else NM manages
/// (bridges, tunnels, loopback) is left out of the snapshot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Wired,
    Wifi,
}

/// A device's state, the folder's vocabulary rather than NM's twelve codes.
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
    /// NM's `NM_DEVICE_STATE`: 10 unmanaged, 20 unavailable, 30
    /// disconnected, 40..=90 the connecting steps, 100 activated, 110
    /// deactivating (still busy, so connecting), 120 failed.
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
    /// The DHCP lease the address came with, when the client reported one.
    pub lease: Option<Lease>,
}

/// A DHCP lease from the device's `Dhcp4Config` options: when it was obtained and expires, in
/// seconds since the epoch, and the server that gave it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lease {
    pub obtained: i64,
    pub expires: i64,
    pub server: String,
}

/// One address from the device's `IP6Config`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ip6 {
    pub addr: String,
    pub prefix: u8,
}

impl Ip6 {
    /// An address in fe80::/10.
    pub fn link_local(&self) -> bool {
        self.addr
            .parse::<std::net::Ipv6Addr>()
            .is_ok_and(|a| a.segments()[0] & 0xffc0 == 0xfe80)
    }
}

pub fn subnet_mask(prefix: u8) -> String {
    let bits: u32 = match prefix {
        0 => 0,
        p if p >= 32 => u32::MAX,
        p => u32::MAX << (32 - p),
    };
    format!(
        "{}.{}.{}.{}",
        bits >> 24,
        (bits >> 16) & 0xff,
        (bits >> 8) & 0xff,
        bits & 0xff
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Security {
    #[default]
    Open,
    Psk,
    Sae,
    Enterprise,
    Wep,
    /// Opportunistic Wireless Encryption (Enhanced Open): encrypted, but joined like an open
    /// network, with no key.
    Owe,
}

impl Security {
    /// `Flags` (bit 0 privacy), `WpaFlags` and `RsnFlags` (0x100 PSK, 0x200 802.1X, 0x400 SAE,
    /// 0x800 OWE, 0x1000 OWE transition, 0x2000 802.1X Suite-B 192). WEP is privacy with no
    /// key management at all.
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

/// A network's name as NetworkManager keeps it: raw bytes, which need not
/// be UTF-8. Two SSIDs are the same network only when their bytes are;
/// `Display` is a lossy rendering for the windows, `Debug` an escaped one
/// for the log.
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
    /// The saved connection has no key NetworkManager can use on its
    /// own: its `psk-flags` leave the passphrase to a secret agent, the
    /// way plasma-nm and nm-applet keep it in a wallet. It joins without
    /// a key, and reprise-netagent asks.
    pub keyless: bool,
    /// Saved with `connection.autoconnect` off: it joins only when picked.
    pub manual: bool,
    /// The saved profiles for its SSID on this radio, which Forget deletes.
    pub profiles: Vec<SavedProfile>,
    pub active: bool,
}

/// A network saved for a client join: whether its profile holds the key
/// ([`AccessPoint::keyless`]) and joins only when picked ([`AccessPoint::manual`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    pub has_key: bool,
    pub manual: bool,
    pub profiles: Vec<SavedProfile>,
}

/// One saved profile of a network: its name, and whether every user of the computer shares it
/// (no `connection.permissions`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedProfile {
    pub path: String,
    pub id: String,
    pub shared: bool,
    /// `connection.autoconnect`, which NetworkManager defaults to true.
    pub autoconnect: bool,
    /// `802-11-wireless-security.key-mgmt`, empty for an open network.
    pub key_mgmt: String,
    /// `wep-key-type`, 0 when unset ([`crate::rules::wep_valid`]).
    pub wep_key_type: u32,
    /// The passphrase or 802.1X secret is kept, by NetworkManager or a secret agent; false when
    /// its flags say NOT_SAVED and it is asked at each connect.
    pub remembered: bool,
    /// This user's alone ([`crate::rules::owned_by`]), so whether its key is kept may change.
    pub mine: bool,
    pub agent_login: AgentLogin,
}

/// The 802.1X secrets a profile's flags leave to a secret agent ([`agent_flags`]), which the
/// agent asks for as it connects.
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
    /// The networks saved for a client join on this radio ([`known_on`]).
    pub saved: HashMap<Ssid, Saved>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub path: String,
    pub iface: String,
    pub kind: Kind,
    /// The fallback name, "Local Area Connection", "Wireless Network Connection 2", ...,
    /// for a device [`Device::name`] finds no profile id for.
    pub shell_name: String,
    /// NM publishes no vendor string, so this is the driver and the
    /// interface: "e1000e (enp3s0)".
    pub product: String,
    pub state: State,
    pub managed: bool,
    pub carrier: bool,
    pub speed_mbit: u32,
    /// When the device last entered `Connected`, as its oldest global address dates it; the
    /// status window's Duration counts from here and is blank when it is None.
    pub connected_since: Option<Instant>,
    /// `HwAddress`: the address the device uses now.
    pub mac: String,
    pub ip4: Option<Ip4>,
    pub ip6: Vec<Ip6>,
    pub wifi: Option<Wifi>,
    pub hotspot: Option<String>,
    /// Devices joined to the hotspot; None when that is not known.
    pub hotspot_clients: Option<usize>,
    /// The saved connection a wired device's row is named by and renames ([`wired_profile`]).
    pub profile: Option<Profile>,
    /// The saved connection a radio runs now, which TCP/IP Properties edits; it never names the
    /// row, as a radio joins many networks.
    pub active_wifi: Option<Profile>,
}

/// A saved connection: its settings object and its `connection.id`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub path: String,
    pub id: String,
    /// NetworkManager holds it in memory for an externally configured device or as a volatile
    /// profile ([`transient`]); a rename would save it to disk, so Rename is greyed.
    pub transient: bool,
    /// Its `ipv4` setting, None when the method is neither `auto` nor `manual`.
    pub ip4: Option<ProfileIp4>,
    /// netplan wrote it at boot ([`generated`]): its id is netplan's, not a name anyone gave it.
    pub generated: bool,
}

/// A profile's IPv4 setting as the TCP/IP Properties sheet edits it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileIp4 {
    /// `method` is `manual`, else `auto`.
    pub manual: bool,
    /// The first of `address-data`, empty under `auto`; [`with_ip4`] keeps the later ones.
    pub addr: String,
    pub prefix: u8,
    /// Empty under `auto`, where [`with_ip4`] keeps the profile's own.
    pub gateway: String,
    /// The name servers the profile names itself; under `auto` with `own_dns` off they are
    /// added to the ones DHCP gives.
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
        let first = dicts(g, "address-data")
            .into_iter()
            .next()
            .filter(|_| manual);
        // `dns-data` also holds servers `dns` cannot, such as one with a DoT server name.
        let dns = match g.get("dns-data") {
            Some(v) => Vec::<String>::try_from(v.clone()).unwrap_or_default(),
            None => (g.get("dns"))
                .and_then(|v| Vec::<u32>::try_from(v.clone()).ok())
                .unwrap_or_default()
                .iter()
                .map(|n| std::net::Ipv4Addr::from(n.to_ne_bytes()).to_string())
                .collect(),
        };
        Some(ProfileIp4 {
            manual,
            addr: first
                .as_ref()
                .map(|a| text(a, "address"))
                .unwrap_or_default(),
            prefix: first
                .as_ref()
                .map_or(0, |a| uint(a, "prefix").min(32) as u8),
            gateway: if manual {
                text(g, "gateway")
            } else {
                String::new()
            },
            dns,
            own_dns: manual || flag(g, "ignore-auto-dns"),
        })
    }
}

/// `current` (a profile's `GetSettings`) with its `ipv4` method and name servers set from `ip4`;
/// routes and every other setting stay. Under `manual` the typed address and gateway replace the
/// first of `address-data` and the gateway, and the later addresses stay. An `auto` profile keeps
/// its addresses and gateway; going from `manual` to `auto` drops them. The name servers are
/// written in the form the profile holds them, `dns-data` when it has one, else `dns`.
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
            (a.into_iter())
                .map(|(k, v)| (k, Variant::from(v)))
                .collect::<HashMap<_, _>>()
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
    g.insert(
        "ignore-auto-dns".into(),
        Variant::from(!ip4.manual && ip4.own_dns),
    );
    out
}

/// Whether a profile's `Flags` mark it VOLATILE (0x4) or EXTERNAL (0x8).
pub fn transient(flags: u32) -> bool {
    flags & (0x4 | 0x8) != 0
}

/// Whether a profile with id `id`, kept in keyfile `filename`, is one netplan generates at each
/// boot: netplan names it `netplan-<interface>` and writes it under NetworkManager's `/run` folder.
/// A renamed one no longer starts with `netplan-`, so its new name shows.
pub fn generated(id: &str, filename: &str) -> bool {
    id.starts_with("netplan-") && filename.starts_with("/run/NetworkManager/system-connections/")
}

impl Device {
    /// The profile Rename sets the name of: none for a transient one.
    pub fn renamable(&self) -> Option<&Profile> {
        self.profile.as_ref().filter(|p| !p.transient)
    }

    /// The row's name: its profile's id, else [`Device::shell_name`], as for a profile netplan
    /// generated.
    pub fn name(&self) -> &str {
        match &self.profile {
            Some(p) if !p.generated && !p.id.trim().is_empty() => &p.id,
            _ => &self.shell_name,
        }
    }

    /// "Hotspot: Desk (2 devices)" while the hotspot is up, without the count when it is not
    /// known.
    pub fn hotspot_line(&self) -> Option<String> {
        self.hotspot_summary()
            .map(|h| tr!("hotspot-line", summary = h))
    }

    /// [`Device::hotspot_line`] without its "Hotspot: " label.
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
    pub conn_path: String,
    pub name: String,
    pub kind: String,
    pub state: VpnState,
}

/// Where a saved VPN's active connection is: `NMActiveConnectionState` 1 is Connecting, 2 Up.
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

    /// Up or on its way: Disconnect ends it, and Connect would only start it again.
    pub fn live(&self) -> bool {
        self.state != VpnState::Down
    }
}

/// The name shown for a VPN kind: NM's plugin service name without its
/// `org.freedesktop.NetworkManager.` prefix, or `wireguard`.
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
    /// NM's `NMConnectivityState`: 0 unknown, 1 none, 2 portal, 3
    /// limited, 4 full.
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
    /// The address NetworkManager's connectivity check fetches; empty when
    /// it has none. A browser sent there on a network with a sign-in page
    /// is redirected to that page.
    pub check_uri: String,
    /// None on a machine with no radio switch.
    pub airplane: Option<reprisebus::airplane::Mode>,
}

/// The display names shown in the folder ("Local Area Connection",
/// "Wireless Network Connection"), numbered per kind, the first one
/// unnumbered.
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
            if n == 1 {
                stem
            } else {
                tr!("device-numbered", name = stem, number = n.to_string())
            }
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceProps {
    pub path: String,
    pub device: Props,
    pub wired: Option<Props>,
    pub wireless: Option<Props>,
    pub ip4: Option<Props>,
    pub ip6: Option<Props>,
    /// The `Options` of the device's `Dhcp4Config`.
    pub dhcp4: Option<Props>,
    pub aps: Vec<(String, Props)>,
    pub known_ssids: HashMap<Ssid, Saved>,
    pub active_ap: Option<String>,
    /// The device's `Dhcp4Config` is a real object, so the address came
    /// from DHCP rather than from a static profile.
    pub dhcp: bool,
    pub hotspot: Option<String>,
    pub profile: Option<Profile>,
}

fn text(props: &Props, key: &str) -> String {
    props
        .get(key)
        .and_then(|v| String::try_from(v.clone()).ok())
        .unwrap_or_default()
}

fn uint(props: &Props, key: &str) -> u32 {
    props
        .get(key)
        .and_then(|v| u32::try_from(v.clone()).ok())
        .unwrap_or(0)
}

fn flag(props: &Props, key: &str) -> bool {
    props
        .get(key)
        .and_then(|v| bool::try_from(v.clone()).ok())
        .unwrap_or(false)
}

/// An `aa{sv}` property: NM's `AddressData` and `NameserverData`.
fn dicts(props: &Props, key: &str) -> Vec<Props> {
    props
        .get(key)
        .and_then(|v| Vec::<Props>::try_from(v.clone()).ok())
        .unwrap_or_default()
}

fn ssid_of(props: &Props, key: &str) -> Ssid {
    Ssid(
        props
            .get(key)
            .and_then(|v| Vec::<u8>::try_from(v.clone()).ok())
            .unwrap_or_default(),
    )
}

/// One device's property maps folded into a `Device`. `shell_name` is left
/// empty: the numbering needs every device, so the caller fills it in
/// from `shell_names`, as it fills `connected_since` from the device's last
/// state.
pub fn fold_device(props: &DeviceProps) -> Device {
    let iface = text(&props.device, "Interface");
    let kind = if uint(&props.device, "DeviceType") == 2 {
        Kind::Wifi
    } else {
        Kind::Wired
    };
    let driver = text(&props.device, "Driver");
    let product = if driver.is_empty() {
        iface.clone()
    } else {
        format!("{driver} ({iface})")
    };
    let wired = props.wired.clone().unwrap_or_default();
    let wireless = props.wireless.clone().unwrap_or_default();
    let speed_mbit = match kind {
        Kind::Wired => uint(&wired, "Speed"),
        Kind::Wifi => uint(&wireless, "Bitrate") / 1000,
    };
    Device {
        path: props.path.clone(),
        iface,
        kind,
        shell_name: String::new(),
        product,
        state: State::from_code(uint(&props.device, "State")),
        managed: flag(&props.device, "Managed"),
        carrier: kind == Kind::Wifi || flag(&wired, "Carrier"),
        speed_mbit,
        connected_since: None,
        mac: text(&props.device, "HwAddress"),
        ip4: (props.ip4.as_ref()).and_then(|m| fold_ip4(m, props.dhcp, props.dhcp4.as_ref())),
        ip6: (props.ip6.as_ref())
            .map(|m| {
                (dicts(m, "AddressData").iter())
                    .map(|a| Ip6 {
                        addr: text(a, "address"),
                        prefix: uint(a, "prefix").min(128) as u8,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        wifi: (kind == Kind::Wifi).then(|| fold_wifi(props)),
        hotspot: props.hotspot.clone(),
        hotspot_clients: None,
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
        dns: dicts(props, "NameserverData")
            .iter()
            .map(|d| text(d, "address"))
            .collect(),
        dhcp,
        lease: options.and_then(lease),
    })
}

/// The lease in a `Dhcp4Config`'s `Options`, whose values are all strings: `expiry` in seconds
/// since the epoch, `dhcp_lease_time` in seconds.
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
            let saved = (!ssid.is_empty())
                .then(|| props.known_ssids.get(&ssid))
                .flatten();
            AccessPoint {
                known: saved.is_some(),
                keyless: saved.is_some_and(|s| !s.has_key),
                manual: saved.is_some_and(|s| s.manual),
                profiles: saved.map(|s| s.profiles.clone()).unwrap_or_default(),
                active: props.active_ap.as_deref() == Some(path.as_str()),
                path: path.clone(),
                ssid,
                strength: ap
                    .get("Strength")
                    .and_then(|v| u8::try_from(v.clone()).ok())
                    .unwrap_or(0),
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
        active_ssid: active.map(|a| a.ssid.to_string()),
        strength: active.map(|a| a.strength).unwrap_or(0),
        aps,
        last_scan: (props.wireless.as_ref())
            .and_then(|w| w.get("LastScan"))
            .and_then(|v| i64::try_from(v.clone()).ok())
            .unwrap_or(-1),
        saved: props.known_ssids.clone(),
    }
}

pub fn sort_aps(aps: &mut [AccessPoint]) {
    aps.sort_by(|a, b| b.strength.cmp(&a.strength).then(a.ssid.cmp(&b.ssid)));
}

/// A secret: a Wi-Fi passphrase or login password or a WireGuard key, zeroized on drop.
/// `Debug` redacts it so a logged `Cmd` never carries it into the session
/// log.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Psk(Zeroizing<String>);

impl Psk {
    pub fn new(key: &str) -> Psk {
        Psk(Zeroizing::new(key.to_string()))
    }
}

impl std::fmt::Debug for Psk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Psk(<redacted>)")
    }
}

impl std::ops::Deref for Psk {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

/// An 802.1X network's outer EAP method.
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

/// The method PEAP or TTLS authenticates with inside its tunnel.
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
}

/// Where the server's certificate chain is checked against.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CaSource {
    /// "No CA certificate is required": any server is accepted.
    #[default]
    None,
    File(std::path::PathBuf),
    System,
}

/// What an 802.1X network is joined with. `domain` is the suffix the server certificate's
/// name must end in; the paths are absolute. `Debug` shows the EAP method only, so a logged
/// `Cmd` names no login.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Enterprise {
    pub eap: Eap,
    pub anonymous_identity: String,
    pub ca: CaSource,
    pub domain: String,
    pub inner: Inner,
    pub identity: String,
    pub password: Psk,
    pub client_cert: Option<std::path::PathBuf>,
    pub private_key: Option<std::path::PathBuf>,
    pub private_key_password: Psk,
}

impl Enterprise {
    /// The secret the login connects with.
    pub fn secret(&self) -> LoginSecret {
        let name = |label: &str| label.to_lowercase();
        LoginSecret::of(&name(self.eap.label()), &name(self.inner.label()))
    }
}

/// The secret an 802.1X login connects with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginSecret {
    Password,
    KeyPassword,
    Phase2KeyPassword,
}

impl LoginSecret {
    /// The secret of EAP method `eap` (an `802-1x.eap` entry) under phase 2 method `phase2`.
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
    /// The setting and key that hold the secret this key joins with, and its value. A WEP key
    /// goes into slot `wep_index` ([`wep_index`]).
    pub fn secret_slot(&self, wep_index: usize) -> (&'static str, &'static str, &str) {
        match self {
            Key::Psk(psk) | Key::Sae(psk) => ("802-11-wireless-security", "psk", &**psk),
            Key::Wep(key) => ("802-11-wireless-security", WEP_KEYS[wep_index & 3], &**key),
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

    /// Whether joining leaves a secret to keep: all but a TLS login whose key has no password.
    pub fn has_secret(&self) -> bool {
        match self {
            Key::Enterprise(e) => e.eap != Eap::Tls || !e.private_key_password.is_empty(),
            Key::Psk(_) | Key::Sae(_) | Key::Wep(_) => true,
        }
    }
}

impl std::fmt::Debug for Enterprise {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Enterprise")
            .field("eap", &self.eap)
            .finish_non_exhaustive()
    }
}

/// The secret a network is joined with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Psk(Psk),
    /// A WPA3 passphrase, joined as `sae` whatever the access point says: a hidden network has
    /// none to ask.
    Sae(Psk),
    /// A WEP key or passphrase ([`crate::rules::wep_valid`]), written into the slot the profile
    /// sends with.
    Wep(Psk),
    Enterprise(Box<Enterprise>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// Join `ssid` on `device` through access point `ap` ("/" for one in
    /// no scan: `hidden`, or dropped since); `key` is what the user
    /// typed, None for an open or already saved network. `unsaved`: the
    /// prompt's Remember was off, so the key's secret is never saved and
    /// the secret agent asks for it at each connect, the first included.
    Connect {
        device: String,
        ap: String,
        ssid: Ssid,
        key: Option<Key>,
        hidden: bool,
        unsaved: bool,
    },
    Disconnect(String),
    /// A saved network's Properties: profile `conn_path`, listed on radio `device`, joins on its
    /// own when `autoconnect`, and takes `key` when one was typed. `remember` off leaves the key
    /// to be asked at each connect.
    SaveWifi {
        device: String,
        conn_path: String,
        autoconnect: bool,
        remember: bool,
        key: Option<Key>,
    },
    /// A wired profile's TCP/IP Properties: write `ip4` to profile `conn_path`, then have
    /// `device` take it without dropping the link.
    SaveIp4 {
        device: String,
        conn_path: String,
        ip4: ProfileIp4,
    },
    Disable(String),
    Enable(String),
    Repair(String),
    VpnUp(String),
    VpnDown(String),
    LoadVpn(String),
    SaveWireGuard {
        conn_path: Option<String>,
        cfg: Box<crate::wg::Config>,
    },
    /// `secrets` are new `vpn.secrets` values; the saved ones not named stay.
    SavePluginVpn {
        conn_path: String,
        name: String,
        data: Vec<(String, String)>,
        secrets: Vec<(String, Psk)>,
    },
    DeleteVpn(String),
    /// Delete every profile `device` joins `ssid` with. NetworkManager has the secret agent
    /// delete the keys it keeps for them.
    Forget {
        device: String,
        ssid: Ssid,
    },
    /// Set the `connection.id` of saved connection `conn_path`, the profile of `device`'s row.
    RenameProfile {
        device: String,
        conn_path: String,
        name: String,
    },
    Import {
        path: std::path::PathBuf,
        kinds: Vec<String>,
    },
    Hotspot {
        device: String,
        ssid: String,
        psk: Psk,
        wpa3: bool,
        band: Band,
    },
    /// Deactivate the hotspot running on this device, so the radio's saved networks may
    /// autoconnect again (`Disconnect` would block that until the user picks one).
    StopHotspot(String),
    Rescan(String),
    /// A scan the chooser starts as it opens; a refusal is only logged.
    Scan(String),
    Airplane(bool),
    /// Read every device and saved connection afresh.
    Refresh,
    /// List the networks whose keys the keyring keeps, unlocking it first ([`NmMsg::Keys`]).
    LoadKeys,
    /// Set the keys the keyring keeps for profile `uuid` to be asked at each connect, delete their
    /// items, then list again.
    RemoveKeys(String),
    Quit,
}

/// A network whose keys reprise-netagent keeps in this user's keyring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptKey {
    pub uuid: String,
    /// The profile's name, a Wi-Fi one's as [`crate::rules::network_name`] gives it; None once
    /// the profile is gone.
    pub name: Option<String>,
    pub kind: NetType,
    /// The profile isn't this user's alone, so Remove leaves its flags.
    pub shared: bool,
    pub what: KeptWhat,
}

/// What a network's kept secrets are, as Remove's question names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeptWhat {
    Key,
    Password,
    Pin,
    /// A WireGuard private key, which may exist nowhere else; among others, it alone is named.
    PrivateKey,
    /// Secrets of more than one kind.
    Mixed,
}

/// [`Cmd::LoadKeys`]'s list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptList {
    pub keys: Vec<KeptKey>,
    /// Some items stayed locked, in a keyring other than the one unlocked, so they are left out.
    pub partly_locked: bool,
}

/// What kind of network a profile is, by its `connection.type`.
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
    /// The type of a profile of `connection.type` `kind`, or of an item of setting `kind` when
    /// its profile is gone.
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

/// Why [`Cmd::LoadKeys`] listed nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeysWhy {
    /// No Secret Service runs or can be started.
    NoKeyring,
    /// The keyring stayed locked: its prompt was cancelled or not answered.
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

#[derive(Clone, Debug, PartialEq)]
pub enum VpnEdit {
    WireGuard {
        conn_path: String,
        cfg: Box<crate::wg::Config>,
    },
    Plugin {
        conn_path: String,
        name: String,
        kind: String,
        data: Vec<(String, String)>,
        /// The `vpn.secrets` names NetworkManager gave out; read for OpenVPN only, `None` when
        /// unread.
        held: Option<Vec<String>>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum NmMsg {
    Snapshot(Snapshot),
    Vpn(VpnEdit),
    Failed {
        title: String,
        body: String,
    },
    /// A join of this saved network failed on its key; a [`NmMsg::Failed`] that says so follows.
    KeyRefused(Ssid),
    /// NetworkManager refused [`Cmd::RenameProfile`] on `device`'s row, for reason `why`; told in
    /// a box, as the folder asked it.
    RenameRefused {
        device: String,
        why: String,
    },
    /// [`Cmd::SaveWifi`]'s answer for profile `conn_path`: None once saved, else why not, empty
    /// for a dismissed password prompt. The sheet waits open for it.
    WifiSaved {
        conn_path: String,
        why: Option<String>,
        /// Saved, with where the key went when that was not where it was asked to go.
        note: Option<String>,
    },
    /// [`Cmd::SaveIp4`]'s answer for profile `conn_path`: None once saved, else why not, empty for
    /// a dismissed password prompt. The sheet waits open for it.
    Ip4Saved {
        conn_path: String,
        why: Option<String>,
    },
    /// A [`Cmd::SaveWireGuard`] or [`Cmd::SavePluginVpn`] of connection `name` that kept a
    /// typed secret elsewhere than asked, with where (`note`).
    VpnSaved {
        name: String,
        note: String,
    },
    /// [`Cmd::LoadKeys`]'s list, or the list after a [`Cmd::RemoveKeys`] with why it failed, if
    /// it did (empty for a dismissed password prompt).
    Keys {
        list: Result<KeptList, KeysWhy>,
        why: Option<String>,
    },
}

/// A radio as a profile's binding sees it: its interface name and the address NetworkManager
/// matches `802-11-wireless.mac-address` against.
#[derive(Debug)]
pub struct Radio {
    pub iface: String,
    pub mac: Option<[u8; 6]>,
}

impl Radio {
    /// From the radio's `Device` and `Device.Wireless` properties. NetworkManager matches the
    /// permanent address, and where it cannot read one, the address the radio had when it
    /// appeared; `PermHwAddress` is empty then, so the current address stands in.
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

/// NetworkManager's address rule for a Wi-Fi profile `w`: a `mac-address` must be the radio's,
/// and the radio must be on no deny list (`mac-address-blacklist` on the bus,
/// `mac-address-denylist` its newer name). A radio with no address takes only a profile with
/// no `mac-address`.
fn mac_allows(w: &Props, mac: Option<[u8; 6]>) -> bool {
    let bound = (w.get("mac-address"))
        .and_then(|v| Vec::<u8>::try_from(v.clone()).ok())
        .unwrap_or_default();
    let Some(mac) = mac else {
        return bound.is_empty();
    };
    let denied = ["mac-address-denylist", "mac-address-blacklist"]
        .into_iter()
        .filter_map(|key| w.get(key))
        .filter_map(|v| Vec::<String>::try_from(v.clone()).ok())
        .flatten()
        .any(|entry| parse_mac(&entry) == Some(mac));
    (bound.is_empty() || bound == mac) && !denied
}

/// The SSID profile `s` joins as a client on `radio`: none for a hotspot, ad-hoc or mesh
/// profile, one bound to another radio, or one with no SSID.
fn client_ssid(s: &HashMap<String, Props>, radio: &Radio) -> Option<Ssid> {
    let w = s.get("802-11-wireless")?;
    let mode = text(w, "mode");
    let bound = (s.get("connection"))
        .map(|c| text(c, "interface-name"))
        .unwrap_or_default();
    let client = mode.is_empty() || mode == "infrastructure";
    let here = (bound.is_empty() || bound == radio.iface) && mac_allows(w, radio.mac);
    // A profile for a hidden network can carry no SSID at all; an empty one would match every
    // hidden AP.
    Some(ssid_of(w, "ssid")).filter(|ssid| client && here && !ssid.is_empty())
}

/// The networks saved for a client join on `radio`. Of several profiles for one SSID, the first
/// is the one a join activates ([`client_profile`]) and gives `has_key`; the network is manual
/// only when every profile is, since NetworkManager autoconnects any of them. NetworkManager
/// leaves out an `autoconnect` that is on.
pub fn known_on(
    saved: &[(String, HashMap<String, Props>)],
    radio: &Radio,
    me: Option<&str>,
) -> HashMap<Ssid, Saved> {
    let mut known: HashMap<Ssid, Saved> = HashMap::new();
    for (path, s) in saved {
        let wifi = (s.get("connection")).is_some_and(|c| text(c, "type") == "802-11-wireless");
        let Some(ssid) = client_ssid(s, radio).filter(|_| wifi) else {
            continue;
        };
        let has_key = s.get("802-11-wireless-security").is_none_or(psk_in_profile);
        let connection = s.get("connection");
        let manual = (connection.and_then(|c| c.get("autoconnect")))
            .and_then(|v| bool::try_from(v.clone()).ok())
            == Some(false);
        let security = s.get("802-11-wireless-security");
        let profile = SavedProfile {
            path: path.clone(),
            autoconnect: !manual,
            key_mgmt: security.map(|s| text(s, "key-mgmt")).unwrap_or_default(),
            wep_key_type: security.map_or(0, |s| uint(s, "wep-key-type")),
            remembered: security.is_none_or(|s| key_flags(s) & crate::rules::NOT_SAVED == 0)
                && s.get("802-1x").is_none_or(|d| {
                    [LoginSecret::Password, LoginSecret::KeyPassword]
                        .iter()
                        .all(|k| uint(d, k.flags_key()) & crate::rules::NOT_SAVED == 0)
                }),
            agent_login: s.get("802-1x").map(AgentLogin::of).unwrap_or_default(),
            id: connection.map(|c| text(c, "id")).unwrap_or_default(),
            shared: shared(s),
            mine: me.is_some_and(|me| owned(s, me)),
        };
        let k = known.entry(ssid).or_insert(Saved {
            has_key,
            manual,
            profiles: Vec::new(),
        });
        k.manual &= manual;
        k.profiles.push(profile);
    }
    known
}

/// Whether a profile's settings leave it to every user of the computer: no `connection.permissions`.
pub fn shared(settings: &HashMap<String, Props>) -> bool {
    (settings
        .get("connection")
        .and_then(|c| c.get("permissions")))
    .and_then(|v| Vec::<String>::try_from(v.clone()).ok())
    .is_none_or(|p| p.is_empty())
}

/// Whether a profile's settings make it `me`'s alone ([`crate::rules::owned_by`]).
pub fn owned(settings: &HashMap<String, Props>, me: &str) -> bool {
    let permissions = (settings
        .get("connection")
        .and_then(|c| c.get("permissions")))
    .and_then(|v| Vec::<String>::try_from(v.clone()).ok())
    .unwrap_or_default();
    crate::rules::owned_by(&permissions, me)
}

/// Every saved profile for a client join of `ssid` on `radio`.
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

/// The saved profile a client join of `ssid` on `radio` activates.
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

pub fn saved_vpns(saved: &[(String, HashMap<String, Props>)]) -> Vec<Vpn> {
    let mut vpns = vec![];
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
        vpns.push(Vpn {
            conn_path: path.clone(),
            name: text(&meta, "id"),
            kind,
            state: VpnState::Down,
        });
    }
    vpns.sort_by(|a, b| a.name.cmp(&b.name));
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

/// A device's ([`Device::profile`], [`Device::active_wifi`]): a radio's is only the profile it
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

/// The saved connection a wired device's row names: the one `running` on it, else the device's
/// one `available` connection. With several and none running, the row keeps its shell name.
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

/// Saved connection `path`, None when `saved` lacks it or its `connection` setting.
pub fn saved_profile(path: &str, saved: &[(String, HashMap<String, Props>)]) -> Option<Profile> {
    let (_, settings) = saved.iter().find(|(p, _)| p == path)?;
    Some(Profile {
        path: path.to_string(),
        id: settings.get("connection").map(|c| text(c, "id"))?,
        transient: false,
        ip4: ProfileIp4::read(settings),
        generated: false,
    })
}

/// `current` (a profile's `GetSettings`) with `connection.id` set to `name`; every other setting
/// stays. It holds no secrets, so NetworkManager keeps the stored ones.
pub fn renamed(current: HashMap<String, Props>, name: &str) -> crate::wg::Settings {
    let mut out = owned_to_values(current);
    out.entry("connection".into())
        .or_default()
        .insert("id".into(), name.trim().to_string().into());
    out
}

pub fn plugin_vpn(conn_path: &str, s: &HashMap<String, Props>) -> VpnEdit {
    let empty = Props::new();
    let vpn = s.get("vpn").unwrap_or(&empty);
    let mut data: Vec<(String, String)> = vpn
        .get("data")
        .and_then(|v| HashMap::<String, String>::try_from(v.clone()).ok())
        .unwrap_or_default()
        .into_iter()
        .collect();
    data.sort();
    VpnEdit::Plugin {
        conn_path: conn_path.to_string(),
        name: s
            .get("connection")
            .map(|c| text(c, "id"))
            .unwrap_or_default(),
        kind: text(vpn, "service-type")
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_string(),
        data,
        held: None,
    }
}

pub fn owned_to_values(current: HashMap<String, Props>) -> crate::wg::Settings {
    current
        .into_iter()
        .map(|(group, entries)| {
            let entries = entries
                .into_iter()
                .map(|(k, v)| (k, zbus::Variant::from(v)))
                .collect();
            (group, entries)
        })
        .collect()
}

/// `current` with every group of `fresh` in place of its own, except
/// `connection`, which takes `fresh`'s keys over its own so the UUID
/// stays.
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

/// `current` (a plugin VPN's `GetSettings`) renamed to `name` with its
/// `vpn.data` replaced by `data`; every other setting stays. With no
/// `secrets` none goes back, so NetworkManager keeps the stored ones; else
/// `secrets` is the whole `vpn.secrets`. Only the secrets the user `typed` may
/// move out of an agent's hands ([`keep_vpn_flags`]).
pub fn plugin_update(
    current: HashMap<String, Props>,
    name: &str,
    data: &[(String, String)],
    typed: &[&str],
    secrets: HashMap<String, String>,
) -> crate::wg::Settings {
    let mut dict: HashMap<String, String> = data.iter().cloned().collect();
    let was = (current.get("vpn").and_then(|v| v.get("data")))
        .and_then(|v| HashMap::<String, String>::try_from(v.clone()).ok())
        .unwrap_or_default();
    keep_vpn_flags(&was, &mut dict, typed);
    let mut out = owned_to_values(current);
    out.entry("connection".into())
        .or_default()
        .insert("id".into(), name.trim().to_string().into());
    let vpn = out.entry("vpn".into()).or_default();
    vpn.insert("data".into(), dict.into());
    if !secrets.is_empty() {
        vpn.insert("secrets".into(), secrets.into());
    }
    out
}

/// The secrets in `typed` that go to NetworkManager agent-owned by their `<key>-flags` in `data`,
/// for an agent to keep.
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

/// `data` with each secret in `keys` kept in the profile: the agent bits of its `<key>-flags`
/// cleared.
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

/// Puts back each old `*-flags` entry (`was`) leaving a secret the user didn't type (`typed`) to
/// an agent, where `data` drops it or gives one that doesn't. NetworkManager keyfiles the secret
/// it folds into a write with none, or the agent's value of it that the write carries.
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
        let untyped = key
            .strip_suffix("-flags")
            .is_some_and(|s| !typed.contains(&s));
        if untyped && agents(value) && !data.get(key).is_some_and(|v| agents(v)) {
            data.insert(key.clone(), value.clone());
        }
    }
}

/// Secret flags agent-owned (0x1) and not saved (0x2): NetworkManager asks a secret agent for
/// the secret each time it connects. The network program writes such a secret into a profile only
/// from the Properties sheet, and NetworkManager hands it on to the agent. reprise-netagent asks
/// for a Wi-Fi key, an 802.1X password, WireGuard keys and a VPN plugin's secrets; a connect that
/// needs one is refused while the agent can't open a box in this session.
pub const AGENT_FLAGS: u32 = crate::rules::AGENT_FLAGS;

/// The message for a Wi-Fi network whose key, or 802.1X password when `password`, [`AGENT_FLAGS`]
/// leave to a secret agent while this session's agent can't ask for it.
pub fn wifi_secret_unasked(password: bool) -> String {
    let secret = if password { "password" } else { "key" };
    tr!("wifi-secret-unasked", secret = secret)
}

/// The message for a VPN whose secrets [`AGENT_FLAGS`] leave to a secret agent while this
/// session's agent can't ask for them.
pub fn vpn_secret_unasked() -> String {
    tr!("vpn-secret-unasked")
}

/// The message for a WireGuard connection whose keys [`AGENT_FLAGS`] leave to a secret agent
/// while this session's agent can't ask for them.
pub fn wireguard_key_unasked() -> String {
    tr!("wireguard-key-unasked")
}

/// `flags` when they leave their secret to a secret agent, else 0.
pub fn agent_flags(flags: u32) -> u32 {
    if flags & AGENT_FLAGS != 0 { flags } else { 0 }
}

/// The secret flags of the key a profile's security group joins with: `wep-key-flags` for WEP
/// (`key-mgmt` "none"), else `psk-flags`.
pub fn key_flags(security: &Props) -> u32 {
    match text(security, "key-mgmt").as_str() {
        "none" => uint(security, "wep-key-flags"),
        _ => uint(security, "psk-flags"),
    }
}

/// Whether a profile's security group leaves NetworkManager a key it can
/// dial with: an open profile, or a PSK or WEP one whose `psk-flags` or
/// `wep-key-flags` keep the key in the profile.
pub fn psk_in_profile(security: &Props) -> bool {
    match text(security, "key-mgmt").as_str() {
        "wpa-psk" | "sae" => agent_flags(uint(security, "psk-flags")) == 0,
        "none" => agent_flags(uint(security, "wep-key-flags")) == 0,
        _ => true,
    }
}

/// The four WEP key slots of a profile's security group.
pub const WEP_KEYS: [&str; 4] = ["wep-key0", "wep-key1", "wep-key2", "wep-key3"];

/// The WEP key slot a profile sends with (`wep-tx-keyidx`), 0 when unset or out of range.
pub fn wep_index(security: &Props) -> usize {
    match uint(security, "wep-tx-keyidx") {
        n @ 0..=3 => n as usize,
        _ => 0,
    }
}

/// Whether a profile's security group leaves its Wi-Fi key to a secret agent: a WPA or SAE
/// passphrase, WEP keys or a LEAP password whose flags say so.
pub fn agent_key(security: &Props) -> bool {
    let flags = match (
        text(security, "key-mgmt").as_str(),
        text(security, "auth-alg"),
    ) {
        ("wpa-psk" | "sae", _) => "psk-flags",
        ("none", _) => "wep-key-flags",
        ("ieee8021x", alg) if alg == "leap" => "leap-password-flags",
        _ => return false,
    };
    agent_flags(uint(security, flags)) != 0
}

/// Whether a profile's `802-1x` group leaves the secret of one of its EAP methods
/// ([`LoginSecret::of`]) to a secret agent.
pub fn agent_login(dot1x: &Props) -> bool {
    let eap = dot1x
        .get("eap")
        .and_then(|v| Vec::<String>::try_from(v.clone()).ok())
        .unwrap_or_default();
    let phase2 = match text(dot1x, "phase2-auth") {
        auth if auth.is_empty() => text(dot1x, "phase2-autheap"),
        auth => auth,
    };
    eap.iter()
        .any(|m| agent_flags(uint(dot1x, LoginSecret::of(m, &phase2).flags_key())) != 0)
}

/// How many of a WireGuard profile's required keys are never saved, so the box asks them on every
/// connect.
pub fn wireguard_unsaved_keys(s: &HashMap<String, Props>) -> usize {
    use crate::rules::{NOT_REQUIRED, NOT_SAVED};
    let typed = |g: &Props, key: &str| uint(g, key) & (NOT_SAVED | NOT_REQUIRED) == NOT_SAVED;
    s.get("wireguard").map_or(0, |wg| {
        usize::from(typed(wg, "private-key-flags"))
            + (dicts(wg, "peers").iter())
                .filter(|p| typed(p, "preshared-key-flags"))
                .count()
    })
}

/// The message for a WireGuard connection asking `count` keys on every connect, more than the
/// box holds.
pub fn wireguard_too_many_keys(count: usize) -> String {
    tr!(
        "wireguard-too-many-keys",
        count = count,
        max = crate::rules::BOX_KEYS_MAX
    )
}

/// Whether a WireGuard profile's settings leave its private key or a peer's preshared key to a
/// secret agent.
pub fn wireguard_agent_key(s: &HashMap<String, Props>) -> bool {
    let asked = |g: &Props, key: &str| agent_flags(uint(g, key)) != 0;
    s.get("wireguard").is_some_and(|wg| {
        asked(wg, "private-key-flags")
            || dicts(wg, "peers")
                .iter()
                .any(|p| asked(p, "preshared-key-flags"))
    })
}

/// Whether connecting the VPN profile `s` (`GetSettings`) takes a secret its flags leave to
/// reprise-netagent: an OpenVPN password, or any `vpn.data` secret of another plugin whose
/// `*-flags` say so. An OpenVPN key's password is left out: the plugin asks for one only when the
/// key file is encrypted.
pub fn vpn_agent_secret(s: &HashMap<String, Props>) -> bool {
    let Some(vpn) = s.get("vpn") else {
        return false;
    };
    let data: Vec<(String, String)> = vpn
        .get("data")
        .and_then(|v| HashMap::<String, String>::try_from(v.clone()).ok())
        .unwrap_or_default()
        .into_iter()
        .collect();
    if text(vpn, "service-type").ends_with(".openvpn") {
        let c = crate::ovpn::from_data("", &data);
        return c.auth.user() && c.asked("password-flags");
    }
    data.iter().any(|(k, v)| {
        k.ends_with("-flags") && v.trim().parse().is_ok_and(|f: u32| agent_flags(f) != 0)
    })
}

/// What `Cmd::Connect` should do about the profile, decided before any
/// call goes out. A saved profile is never duplicated: a key typed for
/// one that already exists rewrites its key instead. The plan borrows the
/// key, so the `Cmd`'s copy is the only one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectPlan<'a> {
    Activate(String),
    Rekey { conn_path: String, key: &'a Key },
    Add { key: Option<&'a Key> },
}

/// The plan for an SSID: `known` is the saved connection carrying it, if
/// there is one, and `key` what the user typed, if anything.
pub fn connect_plan<'a>(known: Option<&str>, key: Option<&'a Key>) -> ConnectPlan<'a> {
    match (known, key) {
        (Some(conn_path), Some(key)) => ConnectPlan::Rekey {
            conn_path: conn_path.to_string(),
            key,
        },
        (Some(conn_path), None) => ConnectPlan::Activate(conn_path.to_string()),
        (None, key) => ConnectPlan::Add { key },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Variant;

    /// The daemon logs a failed `Cmd` with `{:?}`; the key must not be in it.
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

    #[test]
    fn peap_and_ttls_offer_their_own_inner_methods() {
        assert_eq!(Eap::Peap.inner(), [Inner::Mschapv2, Inner::Gtc]);
        assert_eq!(Eap::Ttls.inner(), [Inner::Mschapv2, Inner::Pap, Inner::Gtc]);
        assert!(Eap::Tls.inner().is_empty(), "TLS has no tunnel");
    }

    fn on(iface: &str) -> Radio {
        Radio {
            iface: iface.into(),
            mac: None,
        }
    }

    fn props(entries: Vec<(&str, Variant<'static>)>) -> Props {
        entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.try_to_owned().unwrap()))
            .collect()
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
        assert_eq!(Security::from_flags(0, 0, 0), Security::Open);
        assert_eq!(Security::from_flags(1, 0, 0x100), Security::Psk);
        assert_eq!(Security::from_flags(1, 0, 0x400), Security::Sae);
        assert_eq!(
            Security::from_flags(1, 0, 0x500),
            Security::Psk,
            "PSK beside SAE is Psk"
        );
        assert_eq!(
            Security::from_flags(1, 0x100, 0x400),
            Security::Psk,
            "WPA1 PSK beside SAE is Psk"
        );
        assert_eq!(Security::from_flags(1, 0, 0x200), Security::Enterprise);
        assert_eq!(Security::from_flags(1, 0, 0), Security::Wep);
    }

    #[test]
    fn owe_reads_as_enhanced_open_and_suite_b_as_8021x() {
        assert_eq!(Security::from_flags(1, 0, 0x800), Security::Owe);
        assert_eq!(
            Security::from_flags(0, 0, 0x1000),
            Security::Owe,
            "the open half of a transition pair"
        );
        assert_eq!(
            Security::from_flags(1, 0, 0x900),
            Security::Psk,
            "PSK beside OWE is Psk"
        );
        assert_eq!(Security::from_flags(1, 0, 0x2000), Security::Enterprise);
        assert_eq!(Security::from_flags(1, 0, 0x2200), Security::Enterprise);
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
    }

    #[test]
    fn fold_device_reads_a_wired_device() {
        let address = props(vec![
            ("address", Variant::from("10.0.0.5")),
            ("prefix", Variant::from(24u32)),
        ]);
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
            wired: Some(props(vec![
                ("Speed", Variant::from(1000u32)),
                ("Carrier", Variant::from(true)),
            ])),
            wireless: None,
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
            aps: vec![],
            known_ssids: HashMap::new(),
            active_ap: None,
            dhcp: true,
            hotspot: None,
            profile: None,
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
        assert_eq!(
            d.ip6,
            vec![Ip6 {
                addr: "fe80::5054:ff:fe12:3456".into(),
                prefix: 64,
            }]
        );
        assert!(d.ip6[0].link_local());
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
            wired: None,
            wireless: Some(props(vec![("Bitrate", Variant::from(130000u32))])),
            ip4: None,
            ip6: None,
            dhcp4: None,
            aps: vec![
                ("/ap/1".to_string(), ap("weak", 30, 0x100)),
                ("/ap/2".to_string(), ap("strong", 80, 0x200)),
            ],
            known_ssids: HashMap::from([(
                "weak".into(),
                Saved {
                    has_key: false,
                    manual: true,
                    profiles: vec![SavedProfile::default()],
                },
            )]),
            active_ap: Some("/ap/2".to_string()),
            dhcp: false,
            hotspot: Some("Desk".into()),
            profile: None,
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
                    ssid: "strong".into(),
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
    fn vpn_kind_labels() {
        assert_eq!(vpn_kind_label("openvpn"), "OpenVPN");
        assert_eq!(vpn_kind_label("wireguard"), "WireGuard");
        assert_eq!(vpn_kind_label("openconnect"), "OpenConnect");
        assert_eq!(vpn_kind_label("vpnc"), "Cisco VPN (vpnc)");
        assert_eq!(vpn_kind_label("l2tp"), "L2TP");
        assert_eq!(vpn_kind_label("pptp"), "PPTP");
        assert_eq!(vpn_kind_label("sstp"), "SSTP");
        assert_eq!(vpn_kind_label("fortisslvpn"), "Fortinet SSL VPN");
        assert_eq!(vpn_kind_label("strongswan"), "IPsec (strongSwan)");
        assert_eq!(vpn_kind_label("libreswan"), "IPsec (Libreswan)");
        assert_eq!(vpn_kind_label("someplugin"), "someplugin");
    }

    /// A client profile for `ssid` with `autoconnect` set, and `psk-flags` when given.
    fn client(ssid: &str, autoconnect: bool, psk_flags: Option<u32>) -> HashMap<String, Props> {
        let mut s = HashMap::from([
            (
                "connection".to_string(),
                props(vec![
                    ("type", Variant::from("802-11-wireless")),
                    ("id", Variant::from(ssid.to_string())),
                    ("autoconnect", Variant::from(autoconnect)),
                ]),
            ),
            (
                "802-11-wireless".to_string(),
                props(vec![("ssid", Variant::from(ssid.as_bytes().to_vec()))]),
            ),
        ]);
        if let Some(flags) = psk_flags {
            s.insert(
                "802-11-wireless-security".to_string(),
                props(vec![
                    ("key-mgmt", Variant::from("wpa-psk")),
                    ("psk-flags", Variant::from(flags)),
                ]),
            );
        }
        s
    }

    #[test]
    fn a_network_saved_twice_is_manual_only_when_both_profiles_are() {
        let saved = |second_auto| {
            vec![
                ("/Settings/1".to_string(), client("Cafe", false, Some(1))),
                (
                    "/Settings/2".to_string(),
                    client("Cafe", second_auto, Some(0)),
                ),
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
        let saved = vec![
            (
                "/Settings/1".to_string(),
                HashMap::from([
                    (
                        "connection".to_string(),
                        props(vec![
                            ("type", Variant::from("802-11-wireless")),
                            ("id", Variant::from("Intrepid 5")),
                        ]),
                    ),
                    (
                        "802-11-wireless".to_string(),
                        props(vec![("ssid", Variant::from(b"Intrepid 5".to_vec()))]),
                    ),
                    (
                        "802-11-wireless-security".to_string(),
                        props(vec![
                            ("key-mgmt", Variant::from("wpa-psk")),
                            ("psk-flags", Variant::from(0u32)),
                        ]),
                    ),
                ]),
            ),
            (
                // Another desktop's profile: its applet keeps the key in
                // a wallet and NetworkManager never sees it.
                "/Settings/6".to_string(),
                HashMap::from([
                    (
                        "connection".to_string(),
                        props(vec![
                            ("type", Variant::from("802-11-wireless")),
                            ("id", Variant::from("Office")),
                            ("autoconnect", Variant::from(false)),
                        ]),
                    ),
                    (
                        "802-11-wireless".to_string(),
                        props(vec![("ssid", Variant::from(b"Office".to_vec()))]),
                    ),
                    (
                        "802-11-wireless-security".to_string(),
                        props(vec![
                            ("key-mgmt", Variant::from("wpa-psk")),
                            ("psk-flags", Variant::from(1u32)),
                        ]),
                    ),
                ]),
            ),
            (
                "/Settings/2".to_string(),
                HashMap::from([(
                    "connection".to_string(),
                    props(vec![("type", Variant::from("802-11-wireless"))]),
                )]),
            ),
            (
                "/Settings/3".to_string(),
                HashMap::from([
                    (
                        "connection".to_string(),
                        props(vec![
                            ("type", Variant::from("vpn")),
                            ("id", Variant::from("Work")),
                        ]),
                    ),
                    (
                        "vpn".to_string(),
                        props(vec![(
                            "service-type",
                            Variant::from("org.freedesktop.NetworkManager.openvpn"),
                        )]),
                    ),
                ]),
            ),
            (
                "/Settings/4".to_string(),
                HashMap::from([(
                    "connection".to_string(),
                    props(vec![
                        ("type", Variant::from("wireguard")),
                        ("id", Variant::from("Away")),
                    ]),
                )]),
            ),
            (
                "/Settings/5".to_string(),
                HashMap::from([(
                    "connection".to_string(),
                    props(vec![("type", Variant::from("802-3-ethernet"))]),
                )]),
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
                            path: "/Settings/1".into(),
                            id: "Intrepid 5".into(),
                            shared: true,
                            autoconnect: true,
                            key_mgmt: "wpa-psk".into(),
                            wep_key_type: 0,
                            remembered: true,
                            mine: false,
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
                            path: "/Settings/6".into(),
                            id: "Office".into(),
                            shared: true,
                            autoconnect: false,
                            key_mgmt: "wpa-psk".into(),
                            wep_key_type: 0,
                            remembered: true,
                            mine: false,
                            agent_login: AgentLogin::default(),
                        }]
                    }
                ),
            ]),
            "a profile with autoconnect off joins only when picked"
        );
        assert_eq!(
            saved_vpns(&saved),
            vec![
                Vpn {
                    conn_path: "/Settings/4".into(),
                    name: "Away".into(),
                    kind: "wireguard".into(),
                    state: VpnState::Down,
                },
                Vpn {
                    conn_path: "/Settings/3".into(),
                    name: "Work".into(),
                    kind: "openvpn".into(),
                    state: VpnState::Down,
                },
            ]
        );
    }

    #[test]
    fn a_wpa_wep_or_leap_key_can_be_left_to_an_agent() {
        let security = |entries: Vec<(&str, Variant<'static>)>| props(entries);
        let cases = [
            ("wpa-psk", "", "psk-flags"),
            ("sae", "", "psk-flags"),
            ("none", "", "wep-key-flags"),
            ("ieee8021x", "leap", "leap-password-flags"),
        ];
        for (mgmt, alg, key) in cases {
            for (flags, held) in [(0u32, false), (1, true), (2, true)] {
                let s = security(vec![
                    ("key-mgmt", Variant::from(mgmt)),
                    ("auth-alg", Variant::from(alg)),
                    (key, Variant::from(flags)),
                ]);
                assert_eq!(agent_key(&s), held, "{mgmt} {key} {flags}");
            }
        }
        let eap = security(vec![
            ("key-mgmt", Variant::from("wpa-eap")),
            ("psk-flags", Variant::from(2u32)),
        ]);
        assert!(!agent_key(&eap), "an 802.1X password is not a Wi-Fi key");
    }

    #[test]
    fn a_login_names_each_secret_its_flags_leave_to_the_agent() {
        let of = |entries: Vec<(&str, u32)>| {
            let entries = entries.into_iter().map(|(k, f)| (k, Variant::from(f)));
            AgentLogin::of(&props(entries.collect()))
        };
        assert_eq!(
            of(vec![
                ("password-flags", 1),
                ("private-key-password-flags", 0)
            ]),
            AgentLogin {
                password: true,
                key_password: false
            }
        );
        assert_eq!(
            of(vec![("private-key-password-flags", 2)]),
            AgentLogin {
                password: false,
                key_password: true
            },
            "asked at each connect"
        );
        assert_eq!(
            of(vec![("password-flags", 4)]),
            AgentLogin::default(),
            "not required"
        );
    }

    #[test]
    fn a_profile_leaves_a_login_vpn_or_wireguard_secret_to_the_agent_by_its_flags() {
        let group = |name: &str, entries: Vec<(&str, Variant<'static>)>| {
            HashMap::from([(name.to_string(), props(entries))])
        };
        let dot1x = |eap: &str, key: &str, flags: u32| {
            group(
                "802-1x",
                vec![
                    ("eap", Variant::from(vec![eap.to_string()])),
                    (key, Variant::from(flags)),
                ],
            )
        };
        let login = dot1x("peap", "password-flags", 2);
        assert!(agent_login(&login["802-1x"]));
        assert!(!agent_login(&dot1x("tls", "password-flags", 2)["802-1x"]));
        assert!(agent_login(
            &dot1x("tls", "private-key-password-flags", 1)["802-1x"]
        ));
        assert!(!agent_login(&dot1x("peap", "password-flags", 0)["802-1x"]));
        let inner_tls = group(
            "802-1x",
            vec![
                ("eap", Variant::from(vec!["ttls".to_string()])),
                ("phase2-autheap", Variant::from("tls")),
                ("phase2-private-key-password-flags", Variant::from(1u32)),
            ],
        );
        assert!(
            agent_login(&inner_tls["802-1x"]),
            "a phase 2 TLS key's password"
        );
        let openvpn = |ty: &str, flags: &str| {
            let mut s = group("connection", vec![("type", Variant::from("vpn"))]);
            s.extend(group(
                "vpn",
                vec![
                    (
                        "service-type",
                        Variant::from("org.freedesktop.NetworkManager.openvpn"),
                    ),
                    (
                        "data",
                        Variant::from(HashMap::from([
                            ("connection-type".to_string(), ty.to_string()),
                            ("password-flags".to_string(), flags.to_string()),
                        ])),
                    ),
                ],
            ));
            s
        };
        assert!(vpn_agent_secret(&openvpn("password", "1")));
        assert!(vpn_agent_secret(&openvpn("password", "2")));
        assert!(!vpn_agent_secret(&openvpn("password", "0")));
        assert!(
            !vpn_agent_secret(&openvpn("tls", "2")),
            "a certificate login asks no password"
        );
        let mut vpnc = openvpn("password", "0");
        let data = HashMap::from([("Xauth password-flags".to_string(), "2".to_string())]);
        let vpn = vpnc.get_mut("vpn").unwrap();
        vpn.insert(
            "service-type".into(),
            Variant::from("org.freedesktop.NetworkManager.vpnc")
                .try_into()
                .unwrap(),
        );
        vpn.insert("data".into(), Variant::from(data).try_into().unwrap());
        assert!(
            vpn_agent_secret(&vpnc),
            "another plugin's secret by its flags"
        );
        let wireguard = |key: u32, psk: u32| {
            let mut s = group("connection", vec![("type", Variant::from("wireguard"))]);
            let peer = HashMap::from([("preshared-key-flags".to_string(), Variant::from(psk))]);
            s.extend(group(
                "wireguard",
                vec![
                    ("private-key-flags", Variant::from(key)),
                    ("peers", Variant::from(vec![peer])),
                ],
            ));
            s
        };
        assert!(!wireguard_agent_key(&wireguard(0, 4)));
        assert!(wireguard_agent_key(&wireguard(1, 4)));
        assert!(wireguard_agent_key(&wireguard(0, 2)));
        assert_eq!(wireguard_unsaved_keys(&wireguard(2, 2)), 2);
        assert_eq!(
            wireguard_unsaved_keys(&wireguard(1, 6)),
            0,
            "kept or not required"
        );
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
            HashMap::from([(
                "802-11-wireless".to_string(),
                props(vec![
                    ("mode", Variant::from(mode.to_string())),
                    ("ssid", Variant::from(ssid.as_bytes().to_vec())),
                ]),
            )])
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
            HashMap::from([
                (
                    "connection".to_string(),
                    props(vec![
                        ("type", Variant::from("802-11-wireless")),
                        ("interface-name", Variant::from(iface.to_string())),
                    ]),
                ),
                (
                    "802-11-wireless".to_string(),
                    props(vec![
                        ("mode", Variant::from(mode.to_string())),
                        ("ssid", Variant::from(ssid.as_bytes().to_vec())),
                    ]),
                ),
            ])
        };
        let saved = vec![
            ("/Settings/1".to_string(), wifi("", "", "Home")),
            ("/Settings/2".to_string(), wifi("wlan0", "ap", "Desk")),
            ("/Settings/3".to_string(), wifi("", "adhoc", "Party")),
            ("/Settings/4".to_string(), wifi("", "mesh", "Mesh")),
            (
                "/Settings/5".to_string(),
                wifi("wlan0", "infrastructure", "Office"),
            ),
        ];
        let known = |iface| {
            let mut ssids: Vec<String> = (known_on(&saved, &on(iface), None).into_keys())
                .map(|s| s.to_string())
                .collect();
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
            HashMap::from([
                (
                    "connection".to_string(),
                    props(vec![("type", Variant::from("802-11-wireless"))]),
                ),
                (
                    "802-11-wireless".to_string(),
                    props(vec![
                        ("ssid", Variant::from(ssid.as_bytes().to_vec())),
                        (key, value),
                    ]),
                ),
            ])
        };
        let saved = vec![
            (
                "/Settings/1".to_string(),
                wifi("Lab", "mac-address", Variant::from(wlan1.to_vec())),
            ),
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
            let radio = Radio {
                iface: "wlan9".into(),
                mac,
            };
            let mut ssids: Vec<String> = (known_on(&saved, &radio, None).into_keys())
                .map(|s| s.to_string())
                .collect();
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
            let radio = Radio {
                iface: "wlan9".into(),
                mac: Some(mac),
            };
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
        assert_eq!(
            radio("02:00:00:00:00:00"),
            Some(wlan0),
            "the permanent address"
        );
        assert_eq!(
            radio(""),
            Some(wlan1),
            "no permanent address: the current one"
        );
    }

    fn wired_saved(path: &str, id: &str) -> (String, HashMap<String, Props>) {
        let connection = props(vec![
            ("id", Variant::from(id.to_string())),
            ("uuid", Variant::from("abcd")),
            ("type", Variant::from("802-3-ethernet")),
        ]);
        let ipv4 = props(vec![("method", Variant::from("auto"))]);
        (
            path.to_string(),
            HashMap::from([
                ("connection".to_string(), connection),
                ("ipv4".to_string(), ipv4),
            ]),
        )
    }

    #[test]
    fn a_wired_row_is_named_by_the_profile_it_runs_else_by_its_only_one() {
        let saved = [
            wired_saved("/S/1", "Wired connection 1"),
            wired_saved("/S/2", "Office"),
        ];
        let id = |running, available: &[&str]| {
            let available: Vec<String> = available.iter().map(|s| s.to_string()).collect();
            wired_profile(running, &available, &saved).map(|p| (p.path, p.id))
        };
        assert_eq!(
            id(Some("/S/2"), &["/S/1", "/S/2"]),
            Some(("/S/2".into(), "Office".into()))
        );
        assert_eq!(
            id(None, &["/S/1"]),
            Some(("/S/1".into(), "Wired connection 1".into()))
        );
        assert_eq!(
            id(None, &["/S/1", "/S/2"]),
            None,
            "two to pick from, none running"
        );
        assert_eq!(id(None, &[]), None);
        assert_eq!(id(Some("/S/9"), &[]), None, "a profile not saved");
        let mut d = Device {
            shell_name: "Local Area Connection".into(),
            ..Device::default()
        };
        assert_eq!(d.name(), "Local Area Connection");
        d.profile = Some(Profile {
            path: "/S/2".into(),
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
        let path = |p: Option<Profile>| p.map(|p| p.path);
        let (row, running) = device_profiles(true, Some("/S/2"), &available, &saved);
        assert_eq!((path(row), path(running)), (None, Some("/S/2".into())));
        let (row, running) = device_profiles(true, None, &available, &saved);
        assert_eq!(
            (path(row), path(running)),
            (None, None),
            "a profile it could run is not the one it runs"
        );
        let (row, running) = device_profiles(false, None, &available, &saved);
        assert_eq!((path(row), path(running)), (Some("/S/1".into()), None));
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
        assert!(
            !generated("Office", run),
            "a renamed profile keeps its name"
        );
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
        assert_eq!(s["connection"]["uuid"], Variant::from("abcd"));
        assert_eq!(s["ipv4"]["method"], Variant::from("auto"));
        assert_eq!(s.len(), 2, "no group is added");
    }

    /// A static profile as NetworkManager reads it back, old forms included.
    fn static_ipv4() -> HashMap<String, Props> {
        let (_, mut s) = wired_saved("/S/1", "Office");
        let addr = props(vec![
            ("address", Variant::from("192.168.1.50")),
            ("prefix", Variant::from(24u32)),
        ]);
        let ns = |a: [u8; 4]| u32::from_ne_bytes(a);
        s.insert(
            "ipv4".into(),
            props(vec![
                ("method", Variant::from("manual")),
                ("address-data", Variant::from(vec![addr])),
                ("addresses", Variant::from(vec![vec![1u32, 24, 2]])),
                ("gateway", Variant::from("192.168.1.1")),
                (
                    "dns",
                    Variant::from(vec![ns([192, 168, 1, 1]), ns([9, 9, 9, 9])]),
                ),
                ("dns-data", Variant::from(vec!["192.168.1.1", "9.9.9.9"])),
                ("route-metric", Variant::from(100i64)),
            ]),
        );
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
        shared.insert(
            "ipv4".into(),
            props(vec![("method", Variant::from("shared"))]),
        );
        assert_eq!(ProfileIp4::read(&shared), None, "shared is not edited");
        let mut ignoring = dhcp;
        ignoring.insert(
            "ipv4".into(),
            props(vec![
                ("method", Variant::from("auto")),
                ("ignore-auto-dns", Variant::from(true)),
                ("dns-data", Variant::from(vec!["1.1.1.1"])),
            ]),
        );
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
        assert_eq!(s["connection"]["uuid"], Variant::from("abcd"));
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
        assert_eq!(
            g["dns"],
            Variant::from(vec![u32::from_ne_bytes([1, 1, 1, 1])])
        );
        let back: HashMap<String, Props> = (s.into_iter())
            .map(|(k, v)| {
                let v = v.into_iter().map(|(k, v)| (k, v.try_to_owned().unwrap()));
                (k, v.collect())
            })
            .collect();
        assert_eq!(ProfileIp4::read(&back), Some(ip4), "reads back as written");
    }

    #[test]
    fn a_typed_address_replaces_the_first_and_keeps_later_addresses() {
        let mut current = static_ipv4();
        let addr = |a: &str, p: u32| {
            props(vec![
                ("address", Variant::from(a.to_string())),
                ("prefix", Variant::from(p)),
            ])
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
        let extra = props(vec![
            ("address", Variant::from("10.1.1.1")),
            ("prefix", Variant::from(24u32)),
        ]);
        current.insert(
            "ipv4".into(),
            props(vec![
                ("method", Variant::from("auto")),
                ("address-data", Variant::from(vec![extra])),
                ("gateway", Variant::from("10.1.1.254")),
            ]),
        );
        let read = ProfileIp4::read(&current).unwrap();
        assert_eq!(read, ProfileIp4::default(), "the sheet shows DHCP");
        let mut ip4 = read.clone();
        ip4.dns = vec!["9.9.9.9".into()];
        ip4.own_dns = true;
        let g = owned(with_ip4(current.clone(), &ip4))
            .remove("ipv4")
            .unwrap();
        assert_eq!(g["address-data"], current["ipv4"]["address-data"]);
        assert_eq!(g["gateway"], current["ipv4"]["gateway"]);
        let typed = ProfileIp4 {
            manual: true,
            addr: "10.0.0.5".into(),
            prefix: 16,
            own_dns: true,
            ..read
        };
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
        current.get_mut("ipv4").unwrap().insert(
            "dns-data".into(),
            Variant::from(servers.clone()).try_to_owned().unwrap(),
        );
        let mut ip4 = ProfileIp4::read(&current).unwrap();
        assert_eq!(ip4.dns, servers);
        ip4.addr = "192.168.1.60".into();
        let g = owned(with_ip4(current, &ip4)).remove("ipv4").unwrap();
        assert_eq!(
            g["dns-data"],
            Variant::from(servers).try_to_owned().unwrap()
        );
        assert!(!g.contains_key("dns"), "dns-data stands for dns");
    }

    #[test]
    fn a_plugin_vpn_edit_renames_and_rewrites_its_data_only() {
        let data = HashMap::from([
            ("remote".to_string(), "vpn.example.org".to_string()),
            ("dev".to_string(), "tun".to_string()),
        ]);
        let current = HashMap::from([
            (
                "connection".to_string(),
                props(vec![
                    ("id", Variant::from("Work")),
                    ("uuid", Variant::from("abcd")),
                ]),
            ),
            (
                "vpn".to_string(),
                props(vec![
                    (
                        "service-type",
                        Variant::from("org.freedesktop.NetworkManager.openvpn"),
                    ),
                    ("data", Variant::from(data)),
                ]),
            ),
        ]);
        assert_eq!(
            plugin_vpn("/Settings/3", &current),
            VpnEdit::Plugin {
                conn_path: "/Settings/3".into(),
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
        assert!(!s["vpn"].contains_key("secrets"), "no secret goes back");
        assert_eq!(s["connection"]["id"], Variant::from("Office"));
        assert_eq!(s["connection"]["uuid"], Variant::from("abcd"));
        assert_eq!(
            s["vpn"]["data"],
            Variant::from(HashMap::from([(
                "remote".to_string(),
                "b.example".to_string()
            )]))
        );
        assert_eq!(
            s["vpn"]["service-type"],
            Variant::from("org.freedesktop.NetworkManager.openvpn")
        );
    }

    #[test]
    fn a_plugin_vpn_edit_keeps_each_secret_not_typed_out_of_the_keyfile() {
        let entries = |e: &[(&str, &str)]| -> HashMap<String, String> {
            e.iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect()
        };
        let was = entries(&[
            ("remote", "vpn.example.org"),
            ("password-flags", "1"),
            ("cert-pass-flags", "2"),
            ("proxy-password-flags", "1"),
            ("http-proxy-password-flags", "1"),
            ("tls-key-flags", "4"),
        ]);
        let current = || {
            HashMap::from([(
                "vpn".to_string(),
                props(vec![("data", Variant::from(was.clone()))]),
            )])
        };
        let edited = [
            ("remote", "vpn.example.org"),
            ("cert-pass-flags", "0"),
            ("proxy-password-flags", "x"),
            ("http-proxy-password-flags", "3"),
        ];
        let edited_data: Vec<(String, String)> = (edited.iter())
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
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
        assert_eq!(
            keys(&data("5"), &["password"]),
            ["password"],
            "not required"
        );
        assert!(keys(&data("0"), &["password"]).is_empty(), "in the profile");
        assert!(keys(&data("3"), &["password"]).is_empty(), "never saved");
        assert!(keys(&data("1"), &["cert-pass"]).is_empty(), "not typed");
        assert!(keys(&data("1"), &[]).is_empty());
    }

    #[test]
    fn a_vpn_secret_kept_in_the_profile_goes_into_vpn_secrets_with_its_flags_cleared() {
        let entries = |e: &[(&str, &str)]| -> HashMap<String, String> {
            e.iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect()
        };
        let data = vec![
            ("remote".to_string(), "vpn.example.org".to_string()),
            ("password-flags".to_string(), "1".to_string()),
            ("cert-pass-flags".to_string(), "1".to_string()),
            ("proxy-password-flags".to_string(), "5".to_string()),
        ];
        let kept = vpn_in_profile(data, &["password", "proxy-password"]);
        let current = HashMap::from([(
            "vpn".to_string(),
            props(vec![("data", Variant::from(entries(&[("remote", "old")])))]),
        )]);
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

    #[test]
    fn connect_never_duplicates_a_saved_profile() {
        let key = Key::Psk(Psk::new("hunter2"));
        assert_eq!(
            connect_plan(Some("/Settings/1"), None),
            ConnectPlan::Activate("/Settings/1".into())
        );
        assert_eq!(
            connect_plan(Some("/Settings/1"), Some(&key)),
            ConnectPlan::Rekey {
                conn_path: "/Settings/1".into(),
                key: &key,
            }
        );
        assert_eq!(
            connect_plan(None, Some(&key)),
            ConnectPlan::Add { key: Some(&key) }
        );
        assert_eq!(connect_plan(None, None), ConnectPlan::Add { key: None });
    }
}
