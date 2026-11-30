//! Network adapters: every interface but loopback, what kind each is, and whether it is up.
//! Unlike the taskbar's meter ([`reprisefs::netspeed::counts`]), bridge ports, tunnels and
//! adapters that are down are listed too.

use std::path::Path;

use super::disk::read_trim;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ethernet,
    WiFi,
    Bridge,
    /// A tunnel or VPN: tun, WireGuard, IP-in-IP, GRE.
    Tunnel,
    Other,
}

impl Kind {
    pub fn label(self) -> String {
        match self {
            Kind::Ethernet => reprisekit::tr!("kind-ethernet"),
            Kind::WiFi => reprisekit::tr!("kind-wifi"),
            Kind::Bridge => reprisekit::tr!("kind-bridge"),
            Kind::Tunnel => reprisekit::tr!("kind-tunnel"),
            Kind::Other => reprisekit::tr!("kind-other"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub name: String,
    pub kind: Kind,
    /// It has a `device` link: a NIC, not a bridge, tunnel or veth.
    pub physical: bool,
}

/// `ARPHRD_*` types of IP tunnels: none (tun, WireGuard), IP-in-IP, IPv6-in-IPv6, SIT, GRE and
/// IPv6 GRE.
const TUNNEL_TYPES: [&str; 6] = ["65534", "768", "769", "776", "778", "823"];

/// What kind interface `name` under `root` is: Wi-Fi with a wireless phy, a bridge with its
/// `bridge` directory, a tunnel by its type, tun flags or WireGuard device type, Ethernet with
/// `ARPHRD_ETHER`, else something else (a modem, a CAN bus).
pub fn kind(root: &Path, name: &str) -> Kind {
    let at = root.join("sys/class/net").join(name);
    if at.join("wireless").exists() || at.join("phy80211").exists() {
        return Kind::WiFi;
    }
    if at.join("bridge").exists() {
        return Kind::Bridge;
    }
    let ty = read_trim(&at.join("type")).unwrap_or_default();
    let wireguard = std::fs::read_to_string(at.join("uevent"))
        .is_ok_and(|u| u.lines().any(|l| l == "DEVTYPE=wireguard"));
    if wireguard || at.join("tun_flags").exists() || TUNNEL_TYPES.contains(&ty.as_str()) {
        return Kind::Tunnel;
    }
    match ty.as_str() {
        "1" => Kind::Ethernet,
        _ => Kind::Other,
    }
}

/// Whether interface `name` under `root` carries traffic: its operstate is up, or unknown as a
/// tun's is.
pub fn up(root: &Path, name: &str) -> bool {
    let state = read_trim(&root.join("sys/class/net").join(name).join("operstate"));
    matches!(state.as_deref(), Some("up" | "unknown"))
}

/// Where an adapter goes on the list: physical ones first, then bridges, tunnels and the rest.
pub fn rank(a: &Adapter) -> u8 {
    match a.kind {
        _ if a.physical => 0,
        Kind::Bridge => 1,
        Kind::Tunnel => 2,
        _ => 3,
    }
}

/// Every interface under `root` but loopback, by [`rank`] then name.
pub fn scan(root: &Path) -> Vec<Adapter> {
    let net = root.join("sys/class/net");
    let Ok(dir) = std::fs::read_dir(&net) else {
        return Vec::new();
    };
    let mut out: Vec<Adapter> = dir
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            (name != "lo").then(|| Adapter {
                kind: kind(root, &name),
                physical: net.join(&name).join("device").exists(),
                name,
            })
        })
        .collect();
    out.sort_by(|a, b| (rank(a), &a.name).cmp(&(rank(b), &b.name)));
    out
}

/// Interface `name`'s link speed in Mb/s, while it reports one.
pub fn speed(root: &Path, name: &str) -> Option<u64> {
    let v: i64 = read_trim(&root.join("sys/class/net").join(name).join("speed"))?
        .parse()
        .ok()?;
    u64::try_from(v).ok().filter(|v| *v > 0)
}

/// Interface `name`'s hardware address, None for one without (a tun).
pub fn hw_address(root: &Path, name: &str) -> Option<String> {
    let a = read_trim(&root.join("sys/class/net").join(name).join("address"))?;
    (!a.is_empty() && a.bytes().any(|b| b.is_ascii_hexdigit() && b != b'0'))
        .then(|| a.to_uppercase())
}

/// An interface's addresses: the first IPv4, and the first IPv6 that is not link-local, else
/// the first link-local one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Addresses {
    pub v4: Option<std::net::Ipv4Addr>,
    pub v6: Option<std::net::Ipv6Addr>,
}

/// `found`'s addresses per interface, picked as [`Addresses`] says.
pub fn pick(found: &[(String, std::net::IpAddr)]) -> std::collections::HashMap<String, Addresses> {
    let mut out: std::collections::HashMap<String, Addresses> = Default::default();
    for (name, ip) in found {
        let a = out.entry(name.clone()).or_default();
        match ip {
            std::net::IpAddr::V4(v4) => {
                a.v4.get_or_insert(*v4);
            }
            std::net::IpAddr::V6(v6) => {
                let link_local = |v: &std::net::Ipv6Addr| v.is_unicast_link_local();
                if a.v6.is_none_or(|old| link_local(&old) && !link_local(v6)) {
                    a.v6 = Some(*v6);
                }
            }
        }
    }
    out
}

/// Every interface's IP addresses on this machine, from `getifaddrs`.
pub fn addresses() -> Vec<(String, std::net::IpAddr)> {
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: head is a valid out pointer; on success the list is freed below.
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut at = head;
    while !at.is_null() {
        // SAFETY: at is a node of the list getifaddrs returned, not yet freed.
        let ifa = unsafe { &*at };
        at = ifa.ifa_next;
        if ifa.ifa_addr.is_null() || ifa.ifa_name.is_null() {
            continue;
        }
        // SAFETY: ifa_name is a NUL-terminated interface name.
        let name = unsafe { std::ffi::CStr::from_ptr(ifa.ifa_name) }.to_string_lossy();
        // SAFETY: ifa_addr is non-null and points at a sockaddr of the family it names, so
        // each cast below reads a struct of the right type.
        let ip = unsafe {
            match i32::from((*ifa.ifa_addr).sa_family) {
                libc::AF_INET => {
                    let a = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                    std::net::IpAddr::from(a.sin_addr.s_addr.to_ne_bytes())
                }
                libc::AF_INET6 => {
                    let a = &*(ifa.ifa_addr as *const libc::sockaddr_in6);
                    std::net::IpAddr::from(a.sin6_addr.s6_addr)
                }
                _ => continue,
            }
        };
        out.push((name.into_owned(), ip));
    }
    // SAFETY: head came from getifaddrs and nothing points into it any more.
    unsafe { libc::freeifaddrs(head) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Interface `name` under `root`: its type, operstate and the files that mark its kind.
    fn iface(root: &Path, name: &str, ty: &str, state: &str, marks: &[&str]) {
        let d = root.join("sys/class/net").join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("type"), format!("{ty}\n")).unwrap();
        std::fs::write(d.join("operstate"), format!("{state}\n")).unwrap();
        for m in marks {
            match *m {
                "uevent-wireguard" => {
                    std::fs::write(d.join("uevent"), "DEVTYPE=wireguard\nINTERFACE=wg0\n").unwrap()
                }
                "tun_flags" => std::fs::write(d.join("tun_flags"), "0x1002\n").unwrap(),
                dir => std::fs::create_dir(d.join(dir)).unwrap(),
            }
        }
    }

    #[test]
    fn an_adapter_is_told_by_its_phy_bridge_tun_flags_device_type_or_arp_type() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        iface(r, "wlan0", "1", "down", &["wireless", "device"]);
        iface(r, "enp4s0", "1", "up", &["device"]);
        iface(r, "br0", "1", "up", &["bridge"]);
        iface(r, "wg0", "65534", "unknown", &["uevent-wireguard"]);
        iface(r, "tailscale0", "65534", "unknown", &["tun_flags"]);
        iface(r, "tap0", "1", "down", &["tun_flags"]);
        iface(r, "gre1", "778", "up", &[]);
        iface(r, "veth1", "1", "up", &[]);
        iface(r, "wwan0", "519", "up", &["device"]);
        let kinds = [
            ("wlan0", Kind::WiFi),
            ("enp4s0", Kind::Ethernet),
            ("br0", Kind::Bridge),
            ("wg0", Kind::Tunnel),
            ("tailscale0", Kind::Tunnel),
            ("tap0", Kind::Tunnel),
            ("gre1", Kind::Tunnel),
            ("veth1", Kind::Ethernet),
            ("wwan0", Kind::Other),
        ];
        for (name, want) in kinds {
            assert_eq!(kind(r, name), want, "{name}");
        }
        assert!(up(r, "enp4s0"));
        assert!(up(r, "wg0"), "a tun's operstate is unknown");
        assert!(!up(r, "wlan0"));
        assert!(!up(r, "missing"));
    }

    #[test]
    fn every_interface_but_loopback_is_listed_physical_first_then_bridges_and_tunnels() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        iface(r, "lo", "772", "unknown", &[]);
        iface(r, "wg0", "65534", "unknown", &["uevent-wireguard"]);
        iface(r, "br0", "1", "up", &["bridge"]);
        iface(r, "veth1", "1", "up", &[]);
        iface(r, "eno1", "1", "up", &["device", "master"]);
        iface(r, "wlan0", "1", "down", &["wireless", "device"]);
        let names: Vec<String> = scan(r).into_iter().map(|a| a.name).collect();
        assert_eq!(
            names,
            ["eno1", "wlan0", "br0", "wg0", "veth1"],
            "a bridge port and a down adapter are listed too"
        );
    }

    #[test]
    fn an_adapter_reads_its_speed_and_hardware_address_and_picks_one_address_a_family() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        iface(r, "eno1", "1", "up", &["device"]);
        iface(r, "wg0", "65534", "unknown", &[]);
        let d = r.join("sys/class/net");
        std::fs::write(d.join("eno1/speed"), "2500\n").unwrap();
        std::fs::write(d.join("eno1/address"), "84:47:09:80:49:1e\n").unwrap();
        std::fs::write(d.join("wg0/speed"), "-1\n").unwrap();
        std::fs::write(d.join("wg0/address"), "\n").unwrap();
        assert_eq!(speed(r, "eno1"), Some(2500));
        assert_eq!(speed(r, "wg0"), None, "-1 is no speed");
        assert_eq!(hw_address(r, "eno1").as_deref(), Some("84:47:09:80:49:1E"));
        assert_eq!(hw_address(r, "wg0"), None);
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
        let got = pick(&[
            ("eno1".into(), ip("fe80::65f7:5b87:7617:f336")),
            ("eno1".into(), ip("192.168.1.20")),
            ("eno1".into(), ip("2001:db8::20")),
            ("eno1".into(), ip("192.168.1.21")),
            ("wg0".into(), ip("fe80::1")),
        ]);
        assert_eq!(got["eno1"].v4, Some("192.168.1.20".parse().unwrap()));
        assert_eq!(
            got["eno1"].v6,
            Some("2001:db8::20".parse().unwrap()),
            "a global address before a link-local one"
        );
        assert_eq!(got["wg0"].v6, Some("fe80::1".parse().unwrap()));
    }
}
