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
}
