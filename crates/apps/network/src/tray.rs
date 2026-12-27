//! What the network icon in the notification area shows, and what its clicks and menu mean.

use reprisebus::airplane::Mode;
use reprisetray::{Config, Msg, Node, Raise, Rows, Shown};

use reprisekit::tr;

use crate::nm;
use crate::wg::Ip6Outside;
use reprisekit::trayart::{NetIcon, TrayArt};

pub const BUS_NAME: &str = "reprise.network";

pub const TAG_PORTAL: u32 = 1;
pub const TAG_IP6: u32 = 2;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum TrayMsg {
    /// By [`vpn_key`]: connect, or disconnect when up.
    Vpn(u64),
    Hotspot,
    SignIn,
    KeepIp6,
    /// The primary device, by its path, as the menu showed it.
    Disable(String),
    Enable(String),
    Status,
    Repair,
    Wireless,
    /// Turn Wi-Fi on or off, as the menu offered it.
    Wifi(bool),
    Airplane,
    Folder,
}

pub fn translate(msg: Msg, shape: &MenuShape) -> Option<TrayMsg> {
    match msg {
        Msg::Activate(..) | Msg::SecondaryActivate => Some(TrayMsg::Status),
        Msg::BalloonClicked(TAG_PORTAL) => Some(TrayMsg::SignIn),
        Msg::BalloonClicked(TAG_IP6) => Some(TrayMsg::KeepIp6),
        msg => menu(shape).translate(msg),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuShape {
    /// The primary device's path, and whether NetworkManager manages it.
    pub device: Option<(String, bool)>,
    /// Whether Wi-Fi is on; None without a radio.
    pub wifi: Option<bool>,
    pub hotspot_on: bool,
    /// [`vpn_key`], name, whether it is up.
    pub vpns: Vec<(u64, String, bool)>,
    /// None hides the row: the machine has no radio switch.
    pub airplane: Option<Mode>,
}

/// Rows and their separators go together, so two separators never meet.
pub fn menu(shape: &MenuShape) -> Rows<TrayMsg> {
    let mut rows = Rows::default();
    let row = |label: String| move |id| Node::row(id, label).marked();
    if let Some((path, managed)) = &shape.device {
        match managed {
            true => rows.add(TrayMsg::Disable(path.clone()), row(tr!("status-disable"))),
            false => rows.add(TrayMsg::Enable(path.clone()), row(tr!("tray-enable"))),
        };
        rows.add(TrayMsg::Status, |id| Node::row(id, tr!("tray-status")).marked().as_default())
            .add(TrayMsg::Repair, row(tr!("tray-repair")))
            .separator();
    }
    if shape.wifi.is_some() {
        let hotspot = if shape.hotspot_on {
            tr!("folder-stop-hotspot")
        } else {
            tr!("folder-create-hotspot")
        };
        rows.add(TrayMsg::Wireless, row(tr!("folder-view-wireless")))
            .add(TrayMsg::Hotspot, row(hotspot))
            .separator();
    }
    if !shape.vpns.is_empty() {
        for (key, name, up) in &shape.vpns {
            rows.add(TrayMsg::Vpn(*key), |id| Node::toggle(id, name.clone(), *up));
        }
        rows.separator();
    }
    if let Some(on) = shape.wifi {
        let enabled = shape.airplane != Some(Mode::Killed);
        rows.add(TrayMsg::Wifi(!on), |id| Node {
            enabled,
            ..Node::toggle(id, tr!("tray-wifi"), on).marked()
        });
    }
    if let Some(mode) = shape.airplane {
        rows.airplane(
            TrayMsg::Airplane,
            mode,
            &reprisekit::kit_tr!("airplane-mode"),
            &reprisekit::kit_tr!("airplane-killed"),
        );
    }
    if shape.wifi.is_some() || shape.airplane.is_some() {
        rows.separator();
    }
    rows.add(TrayMsg::Folder, row(tr!("tray-open-folder")));
    rows
}

/// A click on a menu opened before VPNs were added, removed or renamed still toggles the VPN it
/// showed.
pub fn vpn_key(conn_path: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    conn_path.hash(&mut h);
    h.finish()
}

pub fn menu_nodes(shape: &MenuShape) -> Vec<Node> {
    menu(shape).into_nodes()
}

/// The per-device rows go with the primary device, the wireless row with any radio.
pub fn menu_shape(s: &nm::Snapshot) -> MenuShape {
    let radio = wifi_device(s);
    MenuShape {
        device: primary(s).map(|d| (d.path.clone(), d.managed)),
        wifi: radio.map(|d| d.off().is_none()),
        hotspot_on: radio.is_some_and(|d| d.hotspot.is_some()),
        vpns: (s.vpns.iter()).map(|v| (vpn_key(&v.conn_path), v.name.clone(), v.live())).collect(),
        airplane: s.airplane,
    }
}

/// Whether the icon wears the limited badge.
pub fn limited(s: &nm::Snapshot) -> bool {
    match s.connectivity {
        nm::Connectivity::Portal | nm::Connectivity::Limited => true,
        nm::Connectivity::None => primary(s).is_some_and(|d| d.state == nm::State::Connected),
        nm::Connectivity::Unknown | nm::Connectivity::Full => false,
    }
}

/// The primary device if it is a radio, else the first one. A managed radio wins: an unmanaged one
/// can list nothing.
pub fn wifi_device(s: &nm::Snapshot) -> Option<&nm::Device> {
    let radio = |d: &nm::Device| d.kind == nm::Kind::Wifi;
    primary(s)
        .filter(|d| radio(d) && d.managed)
        .or_else(|| s.devices.iter().find(|d| radio(d) && d.managed))
        .or_else(|| primary(s).filter(|d| radio(d)))
        .or_else(|| s.devices.iter().find(|d| radio(d)))
}

/// The device the icon and tooltip speak for. An unmanaged device is the last resort of each step:
/// its icon would only read "disabled".
pub fn primary(s: &nm::Snapshot) -> Option<&nm::Device> {
    s.primary
        .as_ref()
        .and_then(|p| s.devices.iter().find(|d| &d.path == p))
        .or_else(|| s.devices.iter().find(|d| d.state == nm::State::Connected))
        .or_else(|| s.devices.iter().find(|d| d.kind == nm::Kind::Wifi && d.managed))
        .or_else(|| s.devices.iter().find(|d| d.managed))
        .or_else(|| s.devices.iter().find(|d| d.kind == nm::Kind::Wifi))
        .or_else(|| s.devices.first())
}

pub fn signal_word(strength: u8) -> String {
    match strength {
        80..=u8::MAX => tr!("tray-signal-excellent"),
        60..=79 => tr!("tray-signal-very-good"),
        40..=59 => tr!("tray-signal-good"),
        20..=39 => tr!("tray-signal-low"),
        _ => tr!("tray-signal-very-low"),
    }
}

/// Empty when the driver reports none.
pub fn speed_text(mbit: u32) -> String {
    match mbit {
        0 => String::new(),
        m if m >= 1000 => tr!("tray-speed-gbps", value = f64::from(m) / 1000.0),
        m => tr!("tray-speed-mbps", value = m),
    }
}

pub fn tooltip(s: &nm::Snapshot) -> String {
    let link = link_tip(s);
    match s.airplane {
        Some(Mode::On) => {
            return format!(
                "{link}
{}",
                tr!("tray-airplane-on")
            );
        }
        Some(Mode::Killed) => {
            return format!(
                "{link}
{}",
                reprisekit::kit_tr!("airplane-killed")
            );
        }
        _ => {}
    }
    if !limited(s) {
        return link;
    }
    let why = if s.connectivity == nm::Connectivity::Portal {
        tr!("tray-sign-in")
    } else {
        tr!("status-limited")
    };
    format!("{link}\n{why}")
}

fn link_tip(s: &nm::Snapshot) -> String {
    if !s.nm_running {
        return tr!("folder-nm-not-running");
    }
    let Some(d) = primary(s) else {
        return tr!("tray-no-adapters");
    };
    if let Some(line) = d.hotspot_line() {
        return format!("{}\n{line}", d.name());
    }
    if !d.managed {
        return format!("{}\n{}", d.name(), tr!("status-disabled"));
    }
    if d.kind == nm::Kind::Wired && !d.carrier {
        return format!("{}\n{}", d.name(), tr!("tray-cable-unplugged"));
    }
    let speed = speed_text(d.speed_mbit);
    let ssid = d.wifi.as_ref().and_then(|w| w.active_ssid.clone());
    match (d.kind, d.state, ssid) {
        (nm::Kind::Wired, nm::State::Connected, _) => {
            let mut lines = vec![d.name().to_owned()];
            if !speed.is_empty() {
                lines.push(tr!("tray-speed-line", speed = speed.as_str()));
            }
            lines.push(tr!("tray-status-connected"));
            lines.join("\n")
        }
        (nm::Kind::Wifi, nm::State::Connected, Some(ssid)) => {
            let strength = d.wifi.as_ref().map(|w| w.strength).unwrap_or(0);
            let mut lines = vec![tr!("tray-wifi-name", name = d.name(), ssid = ssid.to_string())];
            if !speed.is_empty() {
                lines.push(tr!("tray-speed-line", speed = speed.as_str()));
            }
            lines.push(tr!("tray-signal-line", word = signal_word(strength)));
            lines.join("\n")
        }
        _ => format!("{}\n{}", d.name(), crate::status::idle_word(d)),
    }
}

/// The icon for the primary device, and whether a padlock goes over it.
pub fn icon_for(s: &nm::Snapshot) -> (NetIcon, bool) {
    let vpn = s.vpns.iter().any(nm::Vpn::up);
    let Some(d) = primary(s).filter(|_| s.nm_running) else {
        return (NetIcon::WiredUnplugged, vpn);
    };
    let icon = match (d.kind, d.state) {
        (nm::Kind::Wired, nm::State::Connected) => NetIcon::Wired,
        (nm::Kind::Wifi, nm::State::Connected) => {
            NetIcon::wireless(d.wifi.as_ref().map_or(0, |w| w.strength))
        }
        (_, nm::State::Connecting) => NetIcon::Connecting,
        (nm::Kind::Wired, _) => NetIcon::WiredUnplugged,
        (nm::Kind::Wifi, _) => NetIcon::WirelessOff,
    };
    (icon, vpn)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Balloon {
    pub summary: String,
    pub body: String,
    pub tag: Option<u32>,
    pub art: TrayArt,
}

impl Balloon {
    fn about(d: &nm::Device, summary: String, body: String) -> Balloon {
        Balloon {
            summary,
            body,
            tag: None,
            art: TrayArt::Net { icon: crate::status::device_icon(d), vpn: false, limited: false },
        }
    }
}

struct Seen {
    path: String,
    connected: bool,
    carrier: bool,
}

/// The changes worth a balloon. No link change fires on the first snapshot, nor on the one after
/// the daemon comes back.
#[derive(Default)]
pub struct Edges {
    prev: Option<(bool, Vec<Seen>)>,
    connectivity: nm::Connectivity,
    /// The uuids of the tunnels that are up and were told to have IPv6 outside.
    ip6_told: Vec<String>,
}

impl Edges {
    /// A sign-in page and IPv6 outside a tunnel are told on the first snapshot too: they are news
    /// whenever they are found.
    pub fn feed(&mut self, s: &nm::Snapshot) -> Vec<Balloon> {
        let was = std::mem::replace(&mut self.connectivity, s.connectivity);
        let mut out = self.links(s);
        if s.connectivity == nm::Connectivity::Portal && was != nm::Connectivity::Portal {
            let (icon, vpn) = icon_for(s);
            out.push(Balloon {
                summary: tr!("tray-sign-in"),
                body: tr!("tray-sign-in-body"),
                tag: Some(TAG_PORTAL),
                art: TrayArt::Net { icon, vpn, limited: true },
            });
        }
        self.ip6_told.retain(|told| s.vpns.iter().any(|v| v.up() && v.uuid == *told));
        for v in s.vpns.iter().filter(|v| v.up()) {
            let Some(why) = v.ip6_outside.filter(|_| !self.ip6_told.contains(&v.uuid)) else {
                continue;
            };
            self.ip6_told.push(v.uuid.clone());
            let (icon, vpn) = icon_for(s);
            out.push(Balloon {
                summary: tr!("tray-ip6-outside"),
                body: match why {
                    Ip6Outside::Off => tr!("tray-ip6-outside-body", name = v.name.as_str()),
                    Ip6Outside::NotRouted => {
                        tr!("tray-ip6-not-routed-body", name = v.name.as_str())
                    }
                },
                tag: Some(TAG_IP6),
                art: TrayArt::Net { icon, vpn, limited: false },
            });
        }
        out
    }

    fn links(&mut self, s: &nm::Snapshot) -> Vec<Balloon> {
        let seen = s
            .devices
            .iter()
            .map(|d| Seen {
                path: d.path.clone(),
                connected: d.state == nm::State::Connected,
                carrier: d.carrier,
            })
            .collect();
        let Some((was_running, prev)) = self.prev.replace((s.nm_running, seen)) else {
            return vec![];
        };
        // NetworkManager restarted: every device would read as freshly connected.
        if !was_running {
            return vec![];
        }
        let mut out = vec![];
        for d in &s.devices {
            let was = prev.iter().find(|p| p.path == d.path);
            // A device that only just appeared counts as disconnected before, so a dongle says so.
            // Its carrier has no previous value: arriving with the cable out is not a cable coming
            // out.
            let was_connected = was.is_some_and(|p| p.connected);
            let was_carrier = was.is_some_and(|p| p.carrier);
            if !was_connected && d.state == nm::State::Connected {
                let body = match d.kind {
                    nm::Kind::Wired => match speed_text(d.speed_mbit) {
                        s if s.is_empty() => tr!("folder-connected"),
                        s => tr!("tray-speed-line", speed = s),
                    },
                    nm::Kind::Wifi => {
                        let w = d.wifi.clone().unwrap_or_default();
                        tr!(
                            "tray-balloon-connected-to",
                            ssid = w.active_ssid.unwrap_or_default().to_string(),
                            word = signal_word(w.strength)
                        )
                    }
                };
                out.push(Balloon::about(
                    d,
                    tr!("tray-balloon-now-connected", name = d.name()),
                    body,
                ));
            }
            // A device NetworkManager does not manage can lose its link with the cable still in.
            if d.kind == nm::Kind::Wired && d.managed && was_carrier && !d.carrier {
                out.push(Balloon::about(d, d.name().to_owned(), tr!("tray-cable-unplugged")));
            }
        }
        out
    }
}

pub fn shown(art: TrayArt, tip: String, active: bool, menu: &MenuShape) -> Shown {
    Shown { art, tip, active, nodes: menu_nodes(menu) }
}

/// Passive until the first snapshot, so a machine with no adapter never flashes the icon. A second
/// instance raises the first one's folder through the "Open Network Connections" row, since SNI
/// `Activate` means the primary connection's Status sheet.
pub fn start(waker: repriseapp::Waker) -> reprisetray::Started {
    let config = Config {
        bus_name: BUS_NAME,
        id: "reprise-network",
        title: tr!("tray-title"),
        notify_icon: "network-wired",
        raise: Raise::MenuRow(Rows::id(&TrayMsg::Folder)),
    };
    let initial = shown(
        TrayArt::Net { icon: NetIcon::WiredUnplugged, vpn: false, limited: false },
        tr!("tray-no-adapters"),
        false,
        &MenuShape::default(),
    );
    reprisetray::start(config, initial, std::sync::Arc::new(move || waker.wake()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wired(state: nm::State, carrier: bool, speed: u32) -> nm::Device {
        nm::Device {
            path: "/dev/1".into(),
            iface: "enp3s0".into(),
            kind: nm::Kind::Wired,
            shell_name: "Local Area Connection".into(),
            state,
            managed: true,
            carrier,
            speed_mbit: speed,
            ..Default::default()
        }
    }

    fn wifi(state: nm::State, ssid: Option<&str>, strength: u8) -> nm::Device {
        nm::Device {
            path: "/dev/2".into(),
            iface: "wlan0".into(),
            kind: nm::Kind::Wifi,
            shell_name: "Wireless Network Connection".into(),
            state,
            managed: true,
            carrier: true,
            speed_mbit: 54,
            wifi: Some(nm::Wifi {
                active_ssid: ssid.map(str::to_string),
                strength,
                ..nm::Wifi::default()
            }),
            ..Default::default()
        }
    }

    fn snap(devices: Vec<nm::Device>) -> nm::Snapshot {
        nm::Snapshot {
            devices,
            vpns: vec![],
            primary: None,
            nm_running: true,
            ..Default::default()
        }
    }

    #[test]
    fn the_menu_follows_the_primary_device() {
        assert_eq!(menu_shape(&snap(vec![])), MenuShape::default());
        let wire = snap(vec![wired(nm::State::Connected, true, 1000)]);
        assert_eq!(menu_shape(&wire), MenuShape { device: device(true), ..MenuShape::default() });
        assert!(wifi_device(&wire).is_none());
        let mut off = wired(nm::State::Unmanaged, true, 0);
        off.managed = false;
        assert_eq!(menu_shape(&snap(vec![off])).device, device(false));
        let both = snap(vec![
            wired(nm::State::Connected, true, 1000),
            wifi(nm::State::Disconnected, None, 0),
        ]);
        assert_eq!(menu_shape(&both).wifi, Some(true));
        assert_eq!(
            wifi_device(&both).map(|d| d.path.as_str()),
            Some("/dev/2"),
            "the first radio when the primary has none"
        );
        let mut primary_wifi = snap(vec![
            wifi(nm::State::Connected, Some("Intrepid 5"), 70),
            wired(nm::State::Disconnected, false, 0),
        ]);
        primary_wifi.primary = Some("/dev/2".into());
        assert_eq!(wifi_device(&primary_wifi).map(|d| d.path.as_str()), Some("/dev/2"));
        // An unmanaged radio still puts the row up: the list is how the radio gets turned back on.
        let mut off_radio = wifi(nm::State::Unmanaged, None, 0);
        off_radio.managed = false;
        assert!(menu_shape(&snap(vec![off_radio.clone()])).wifi.is_some());
        assert_eq!(
            wifi_device(&snap(vec![off_radio.clone()])).map(|d| d.path.as_str()),
            Some("/dev/2")
        );
        let mut managed_radio = wifi(nm::State::Disconnected, None, 0);
        managed_radio.path = "/dev/3".into();
        assert_eq!(
            wifi_device(&snap(vec![off_radio, managed_radio])).map(|d| d.path.as_str()),
            Some("/dev/3"),
            "the managed radio, even though the unmanaged one comes first"
        );
    }

    #[test]
    fn tooltip_wording() {
        assert_eq!(
            tooltip(&snap(vec![wired(nm::State::Connected, true, 1000)])),
            "Local Area Connection\nSpeed: 1.0 Gbps\nStatus: Connected"
        );
        assert_eq!(
            tooltip(&snap(vec![wifi(nm::State::Connected, Some("Intrepid 5"), 65)])),
            "Wireless Network Connection (Intrepid 5)\nSpeed: 54.0 Mbps\nSignal Strength: Very Good"
        );
        assert_eq!(
            tooltip(&snap(vec![wired(nm::State::Disconnected, false, 0)])),
            "Local Area Connection\nA network cable is unplugged."
        );
        assert_eq!(
            tooltip(&snap(vec![wired(nm::State::Disconnected, true, 0)])),
            "Local Area Connection\nNot connected"
        );
        assert_eq!(
            tooltip(&snap(vec![wifi(nm::State::Disconnected, None, 0)])),
            "Wireless Network Connection\nNot connected"
        );
        let mut disabled = wired(nm::State::Unmanaged, false, 0);
        disabled.managed = false;
        assert_eq!(
            tooltip(&snap(vec![disabled])),
            "Local Area Connection\nDisabled",
            "Disabled wins over the unplugged cable"
        );
        assert_eq!(tooltip(&snap(vec![])), "No network adapters");
        assert_eq!(tooltip(&nm::Snapshot::default()), "NetworkManager is not running");
    }

    #[test]
    fn speed_text_units() {
        assert_eq!(speed_text(0), "");
        assert_eq!(speed_text(54), "54.0 Mbps");
        assert_eq!(speed_text(100), "100.0 Mbps");
        assert_eq!(speed_text(999), "999.0 Mbps");
        assert_eq!(speed_text(1000), "1.0 Gbps");
        assert_eq!(speed_text(2500), "2.5 Gbps");
    }

    #[test]
    fn signal_words_at_boundaries() {
        assert_eq!(signal_word(80), "Excellent");
        assert_eq!(signal_word(79), "Very Good");
        assert_eq!(signal_word(60), "Very Good");
        assert_eq!(signal_word(59), "Good");
        assert_eq!(signal_word(40), "Good");
        assert_eq!(signal_word(39), "Low");
        assert_eq!(signal_word(20), "Low");
        assert_eq!(signal_word(19), "Very Low");
        assert_eq!(signal_word(0), "Very Low");
    }

    /// [`wired`]'s.
    fn device(managed: bool) -> Option<(String, bool)> {
        Some(("/dev/1".into(), managed))
    }

    fn rows(shape: MenuShape) -> Vec<(Option<TrayMsg>, String, bool)> {
        let menu = menu(&shape);
        menu.nodes()
            .iter()
            .map(|n| (menu.translate(Msg::Clicked(n.id)), n.label.clone(), n.separator))
            .collect()
    }

    fn full() -> MenuShape {
        MenuShape {
            device: device(true),
            wifi: Some(true),
            vpns: vec![(1, "Away".into(), true), (2, "Work".into(), false)],
            ..MenuShape::default()
        }
    }

    fn translate_full(msg: Msg) -> Option<TrayMsg> {
        translate(msg, &full())
    }

    #[test]
    fn clicks_map_to_the_rows() {
        assert_eq!(translate_full(Msg::Activate(0, 0)), Some(TrayMsg::Status));
        let bold: Vec<i32> =
            (menu_nodes(&full()).iter().filter(|n| n.default)).map(|n| n.id).collect();
        assert_eq!(bold, [Rows::id(&TrayMsg::Status)], "the row a double-click runs");
        let disable = Rows::clicked(&TrayMsg::Disable("/dev/1".into()));
        let disabled = MenuShape { device: device(false), ..full() };
        assert_eq!(translate(disable, &disabled), None, "disabled since");
        assert_eq!(translate_full(Msg::Scroll(1)), None);
    }

    #[test]
    fn menu_nodes_shape() {
        let row = |row, label: &str| (Some(row), label.to_string(), false);
        let sep = || (None, String::new(), true);
        assert_eq!(
            rows(MenuShape { device: device(true), wifi: Some(true), ..MenuShape::default() }),
            vec![
                row(TrayMsg::Disable("/dev/1".into()), "Disable"),
                row(TrayMsg::Status, "Status"),
                row(TrayMsg::Repair, "Repair"),
                sep(),
                row(TrayMsg::Wireless, "View Available Wireless Networks"),
                row(TrayMsg::Hotspot, "Create Hotspot..."),
                sep(),
                row(TrayMsg::Wifi(false), "Wi-Fi"),
                sep(),
                row(TrayMsg::Folder, "Open Network Connections"),
            ]
        );
        // The wireless row's separator goes with it, so two separators never meet.
        assert_eq!(
            rows(MenuShape { device: device(false), ..MenuShape::default() }),
            vec![
                row(TrayMsg::Enable("/dev/1".into()), "Enable"),
                row(TrayMsg::Status, "Status"),
                row(TrayMsg::Repair, "Repair"),
                sep(),
                row(TrayMsg::Folder, "Open Network Connections"),
            ]
        );
        assert_eq!(
            rows(MenuShape::default()),
            vec![row(TrayMsg::Folder, "Open Network Connections"),]
        );
    }

    #[test]
    fn the_menu_lists_the_hotspot_and_every_saved_vpn() {
        let row = |row, label: &str| (Some(row), label.to_string(), false);
        let sep = || (None, String::new(), true);
        let shape = MenuShape {
            wifi: Some(true),
            hotspot_on: true,
            vpns: vec![(1, "Away".into(), true), (2, "Work".into(), false)],
            ..MenuShape::default()
        };
        assert_eq!(
            rows(shape.clone()),
            vec![
                row(TrayMsg::Wireless, "View Available Wireless Networks"),
                row(TrayMsg::Hotspot, "Stop Hotspot"),
                sep(),
                row(TrayMsg::Vpn(1), "Away"),
                row(TrayMsg::Vpn(2), "Work"),
                sep(),
                row(TrayMsg::Wifi(false), "Wi-Fi"),
                sep(),
                row(TrayMsg::Folder, "Open Network Connections"),
            ]
        );
        let toggles: Vec<Option<bool>> = menu_nodes(&shape)
            .iter()
            .filter(|n| matches!(menu(&shape).translate(Msg::Clicked(n.id)), Some(TrayMsg::Vpn(_))))
            .map(|n| n.toggle)
            .collect();
        assert_eq!(toggles, [Some(true), Some(false)], "a VPN that is up is ticked");
        assert_eq!(translate_full(Msg::BalloonClicked(TAG_PORTAL)), Some(TrayMsg::SignIn));
        let mut s = snap(vec![wifi(nm::State::Connected, Some("Desk"), 0)]);
        s.devices[0].hotspot = Some("Desk".into());
        assert!(menu_shape(&s).hotspot_on);
        assert_eq!(tooltip(&s), "Wireless Network Connection\nHotspot: Desk");
        s.devices[0].hotspot_clients = Some(1);
        assert_eq!(tooltip(&s), "Wireless Network Connection\nHotspot: Desk (1 device)");
    }

    #[test]
    fn airplane_mode_is_a_check_row_above_the_folder_on_a_machine_with_a_radio() {
        let row = |row, label: &str| (Some(row), label.to_string(), false);
        let sep = || (None, String::new(), true);
        let shape = MenuShape { airplane: Some(Mode::On), ..MenuShape::default() };
        assert_eq!(
            rows(shape.clone()),
            vec![
                row(TrayMsg::Airplane, "Airplane Mode"),
                sep(),
                row(TrayMsg::Folder, "Open Network Connections"),
            ]
        );
        assert_eq!(menu_nodes(&shape)[0].toggle, Some(true));
        let off = MenuShape { airplane: Some(Mode::Off), ..MenuShape::default() };
        assert_eq!(menu_nodes(&off)[0].toggle, Some(false));
        assert_eq!(translate(Rows::clicked(&TrayMsg::Airplane), &shape), Some(TrayMsg::Airplane));

        let mut s = snap(vec![wifi(nm::State::Disconnected, None, 0)]);
        assert_eq!(menu_shape(&s).airplane, None, "no radio switch, no row");
        s.airplane = Some(Mode::On);
        assert_eq!(menu_shape(&s).airplane, Some(Mode::On));
        assert_eq!(tooltip(&s), "Wireless Network Connection\nNot connected\nAirplane mode is on");
        s.airplane = Some(Mode::Killed);
        assert_eq!(
            tooltip(&s),
            "Wireless Network Connection\nNot connected\nTurned off by a hardware switch"
        );
        s.airplane = Some(Mode::Off);
        assert_eq!(tooltip(&s), "Wireless Network Connection\nNot connected");
    }

    #[test]
    fn wifi_switched_off_alone_is_told_and_has_a_row_that_turns_it_on() {
        let mut s = snap(vec![wifi(nm::State::Unavailable, None, 0)]);
        s.airplane = Some(Mode::Off);
        let node = |s: &nm::Snapshot, turn| {
            let nodes = menu_nodes(&menu_shape(s));
            nodes.into_iter().find(|n| n.id == Rows::id(&TrayMsg::Wifi(turn))).unwrap()
        };
        assert_eq!(node(&s, false).toggle, Some(true));
        s.devices[0].wifi.as_mut().unwrap().off = Some(Mode::Off);
        let on = node(&s, true);
        assert_eq!((on.toggle, on.enabled), (Some(false), true));
        assert_eq!(tooltip(&s), "Wireless Network Connection\nWi-Fi is off");
        s.airplane = Some(Mode::Killed);
        assert!(!node(&s, true).enabled);
    }

    #[test]
    fn under_a_hardware_kill_the_airplane_row_greys_with_a_note_under_it() {
        let shape = MenuShape { airplane: Some(Mode::Killed), ..MenuShape::default() };
        let nodes = menu_nodes(&shape);
        assert_eq!(nodes[0].label, "Airplane Mode");
        assert_eq!(nodes[0].toggle, Some(true));
        assert!(!nodes[0].enabled);
        assert_eq!(nodes[1].label, "Turned off by a hardware switch");
        assert!(!nodes[1].enabled);
        assert!(nodes[2].separator);
    }

    #[test]
    fn ipv6_outside_a_tunnel_is_told_each_time_it_comes_up() {
        let mut s = snap(vec![]);
        s.vpns = vec![nm::Vpn {
            uuid: "uuid-3".into(),
            name: "Work".into(),
            state: nm::VpnState::Up,
            ip6_outside: Some(Ip6Outside::Off),
            ..nm::Vpn::default()
        }];
        let mut edges = Edges::default();
        let told = edges.feed(&s);
        assert_eq!(told.iter().map(|b| b.tag).collect::<Vec<_>>(), [Some(TAG_IP6)]);
        assert!(told[0].body.starts_with("Work is connected"), "{}", told[0].body);
        assert_eq!(edges.feed(&s), []);
        s.vpns[0].state = nm::VpnState::Connecting;
        assert_eq!(edges.feed(&s), []);
        s.vpns[0].state = nm::VpnState::Up;
        assert_eq!(edges.feed(&s).len(), 1);
        s.vpns[0].ip6_outside = None;
        assert_eq!(edges.feed(&s), []);
        s.vpns[0].ip6_outside = Some(Ip6Outside::NotRouted);
        assert_eq!(edges.feed(&s), [], "another network has IPv6 too: told already");
        let told = Edges::default().feed(&s);
        assert!(told[0].body.contains("add ::/0 to Allowed IPs"), "{}", told[0].body);
        assert_eq!(translate_full(Msg::BalloonClicked(TAG_IP6)), Some(TrayMsg::KeepIp6));
    }

    #[test]
    fn a_sign_in_page_badges_the_icon_and_says_so_once() {
        let mut s = snap(vec![wired(nm::State::Connected, true, 100)]);
        s.connectivity = nm::Connectivity::Full;
        assert!(!limited(&s));
        let mut edges = Edges::default();
        assert_eq!(edges.feed(&s), vec![]);
        s.connectivity = nm::Connectivity::Portal;
        assert!(limited(&s));
        assert_eq!(
            tooltip(&s),
            "Local Area Connection\nSpeed: 100.0 Mbps\nStatus: Connected\nSign in to the network"
        );
        let b = edges.feed(&s);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].summary, "Sign in to the network");
        assert_eq!(b[0].tag, Some(TAG_PORTAL));
        let badged = TrayArt::Net { icon: NetIcon::Wired, vpn: false, limited: true };
        assert_eq!(b[0].art, badged);
        assert_eq!(edges.feed(&s), vec![]);
        s.connectivity = nm::Connectivity::Limited;
        assert!(tooltip(&s).ends_with("\nLimited or no connectivity"));
        s.connectivity = nm::Connectivity::None;
        assert!(limited(&s), "no connectivity on a connected wire");
        s.connectivity = nm::Connectivity::Unknown;
        assert!(!limited(&s), "an unchecked network is not limited");
        let mut down = snap(vec![wired(nm::State::Disconnected, true, 0)]);
        down.connectivity = nm::Connectivity::None;
        assert!(!limited(&down), "nothing connected is the cross, not the badge");
    }

    #[test]
    fn primary_prefers_nm_primary_then_connected() {
        let devices = vec![
            wired(nm::State::Disconnected, true, 0),
            wifi(nm::State::Connected, Some("Intrepid 5"), 65),
        ];
        let mut s = snap(devices.clone());
        s.primary = Some("/dev/1".into());
        assert_eq!(primary(&s).map(|d| d.path.as_str()), Some("/dev/1"));
        assert_eq!(primary(&snap(devices.clone())).map(|d| d.path.as_str()), Some("/dev/2"));
        let idle =
            vec![wired(nm::State::Disconnected, true, 0), wifi(nm::State::Disconnected, None, 0)];
        assert_eq!(primary(&snap(idle)).map(|d| d.path.as_str()), Some("/dev/2"));
        assert_eq!(
            primary(&snap(vec![wired(nm::State::Unavailable, false, 0)])).map(|d| d.path.as_str()),
            Some("/dev/1")
        );
        let mut off_radio = wifi(nm::State::Unmanaged, None, 0);
        off_radio.managed = false;
        assert_eq!(
            primary(&snap(vec![off_radio.clone(), wired(nm::State::Disconnected, true, 0)]))
                .map(|d| d.path.as_str()),
            Some("/dev/1")
        );
        assert_eq!(primary(&snap(vec![off_radio])).map(|d| d.path.as_str()), Some("/dev/2"));
        assert_eq!(primary(&snap(vec![])), None);
    }

    #[test]
    fn icon_for_states() {
        assert_eq!(
            icon_for(&snap(vec![wired(nm::State::Connected, true, 1000)])),
            (NetIcon::Wired, false)
        );
        assert_eq!(
            icon_for(&snap(vec![wifi(nm::State::Connected, Some("a"), 65)])),
            (NetIcon::Wireless(3), false)
        );
        assert_eq!(
            icon_for(&snap(vec![wired(nm::State::Unavailable, false, 0)])),
            (NetIcon::WiredUnplugged, false)
        );
        assert_eq!(
            icon_for(&snap(vec![wired(nm::State::Connecting, true, 0)])),
            (NetIcon::Connecting, false)
        );
        assert_eq!(
            icon_for(&snap(vec![wifi(nm::State::Disconnected, None, 0)])),
            (NetIcon::WirelessOff, false)
        );
        assert_eq!(icon_for(&snap(vec![])), (NetIcon::WiredUnplugged, false));
        let mut vpn_only = snap(vec![]);
        vpn_only.vpns = vec![nm::Vpn {
            conn_path: "/Settings/3".into(),
            uuid: "uuid-3".into(),
            name: "Work".into(),
            kind: "wireguard".into(),
            state: nm::VpnState::Up,
            ..nm::Vpn::default()
        }];
        assert_eq!(
            icon_for(&vpn_only),
            (NetIcon::WiredUnplugged, true),
            "a tunnel over nothing still wears the padlock"
        );
        let mut vpn = snap(vec![wired(nm::State::Connected, true, 1000)]);
        vpn.vpns = vec![nm::Vpn {
            conn_path: "/Settings/3".into(),
            uuid: "uuid-3".into(),
            name: "Work".into(),
            kind: "openvpn".into(),
            state: nm::VpnState::Up,
            ..nm::Vpn::default()
        }];
        assert_eq!(icon_for(&vpn), (NetIcon::Wired, true));
    }

    #[test]
    fn a_vpn_row_clicked_after_the_list_moved_toggles_the_vpn_it_showed() {
        let vpn = |path: &str, name: &str| nm::Vpn {
            conn_path: path.into(),
            uuid: path.into(),
            name: name.into(),
            kind: "wireguard".into(),
            ..nm::Vpn::default()
        };
        let mut s = snap(vec![]);
        s.vpns = vec![vpn("/Settings/3", "Work")];
        let opened = menu_shape(&s);
        let work =
            menu_nodes(&opened).into_iter().find(|n| n.label == "Work").expect("the Work row");
        s.vpns.insert(0, vpn("/Settings/4", "Away"));
        assert_eq!(
            translate(Msg::Clicked(work.id), &menu_shape(&s)),
            Some(TrayMsg::Vpn(vpn_key("/Settings/3")))
        );
    }

    fn net(icon: NetIcon) -> TrayArt {
        TrayArt::Net { icon, vpn: false, limited: false }
    }

    #[test]
    fn edges_fire_once_per_transition() {
        let mut edges = Edges::default();
        let idle = snap(vec![wired(nm::State::Disconnected, true, 0)]);
        assert_eq!(edges.feed(&idle), vec![], "nothing on the first snapshot");
        let up = snap(vec![wired(nm::State::Connected, true, 100)]);
        assert_eq!(
            edges.feed(&up),
            vec![Balloon {
                summary: "Local Area Connection is now connected".into(),
                body: "Speed: 100.0 Mbps".into(),
                tag: None,
                art: net(NetIcon::Wired),
            }]
        );
        assert_eq!(edges.feed(&up), vec![], "the same snapshot is no edge");
        let out = snap(vec![wired(nm::State::Unavailable, false, 0)]);
        assert_eq!(
            edges.feed(&out),
            vec![Balloon {
                summary: "Local Area Connection".into(),
                body: "A network cable is unplugged.".into(),
                tag: None,
                art: net(NetIcon::WiredUnplugged),
            }]
        );
        edges.feed(&up);
        let disabled = nm::Device { managed: false, ..wired(nm::State::Unmanaged, false, 0) };
        assert_eq!(
            edges.feed(&snap(vec![disabled])),
            vec![],
            "a disabled connection can lose its link with the cable in"
        );
    }

    #[test]
    fn a_renamed_wired_profile_names_the_tooltip_the_balloons_and_the_status_title() {
        let named = |state, carrier, speed| nm::Device {
            profile: Some(nm::Profile {
                uuid: "uuid-1".into(),
                id: "Office".into(),
                transient: false,
                ..Default::default()
            }),
            ..wired(state, carrier, speed)
        };
        let up = snap(vec![named(nm::State::Connected, true, 100)]);
        assert_eq!(tooltip(&up), "Office\nSpeed: 100.0 Mbps\nStatus: Connected");
        assert_eq!(crate::status::Status::window_title(&up.devices[0]), "Office Status");
        let mut edges = Edges::default();
        edges.feed(&snap(vec![named(nm::State::Disconnected, true, 0)]));
        let summaries = |b: Vec<Balloon>| b.into_iter().map(|b| b.summary).collect::<Vec<_>>();
        assert_eq!(summaries(edges.feed(&up)), ["Office is now connected"]);
        let out = snap(vec![named(nm::State::Unavailable, false, 0)]);
        assert_eq!(summaries(edges.feed(&out)), ["Office"]);
    }

    #[test]
    fn edges_name_the_wifi_network() {
        let mut edges = Edges::default();
        edges.feed(&snap(vec![wifi(nm::State::Disconnected, None, 0)]));
        assert_eq!(
            edges.feed(&snap(vec![wifi(nm::State::Connected, Some("Intrepid 5"), 85)])),
            vec![Balloon {
                summary: "Wireless Network Connection is now connected".into(),
                body: "Connected to: Intrepid 5\nSignal Strength: Excellent".into(),
                tag: None,
                art: net(NetIcon::Wireless(4)),
            }]
        );
    }

    #[test]
    fn edges_ignore_a_daemon_restart() {
        let mut edges = Edges::default();
        edges.feed(&snap(vec![wired(nm::State::Connected, true, 100)]));
        let down = nm::Snapshot::default();
        assert_eq!(edges.feed(&down), vec![]);
        // It comes back with everything at once; that is not a link change.
        assert_eq!(edges.feed(&snap(vec![wired(nm::State::Connected, true, 100)])), vec![]);
    }

    #[test]
    fn edges_on_a_device_that_just_appeared() {
        let mut edges = Edges::default();
        edges.feed(&snap(vec![]));
        assert_eq!(
            edges.feed(&snap(vec![wired(nm::State::Connected, true, 0)])),
            vec![Balloon {
                summary: "Local Area Connection is now connected".into(),
                body: "Connected".into(),
                tag: None,
                art: net(NetIcon::Wired),
            }]
        );
        let mut edges = Edges::default();
        edges.feed(&snap(vec![]));
        assert_eq!(edges.feed(&snap(vec![wired(nm::State::Disconnected, false, 0)])), vec![]);
    }
}
