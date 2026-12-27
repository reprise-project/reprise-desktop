use super::act::own_hotspot;
use super::wifi::key_flags;
use super::*;
use crate::rules::NOT_SAVED;
use futures_util::future::join_all;
use zbus::OwnedObjectPath;

/// None when gone or refused, which leaves that part out of the snapshot and is logged.
pub(super) async fn get_all(conn: &Connection, path: &str, iface: &str) -> Option<Props> {
    let read = reprisebus::props(conn, NAME, path, iface).await;
    read.inspect_err(|e| log::debug!("GetAll({iface}) on {path} failed: {e}")).ok()
}

pub(super) fn object(props: &Props, key: &str) -> Option<String> {
    let path = prop::<OwnedObjectPath>(props, key)?.to_string();
    (path != "/").then_some(path)
}

pub(super) fn object_paths(props: &Props, key: &str) -> Vec<String> {
    strings(reprisebus::prop(props, key).unwrap_or_default())
}

fn strings(paths: Vec<zbus::OwnedObjectPath>) -> Vec<String> {
    paths.iter().map(|p| p.as_str().to_string()).collect()
}

/// None as for [`get_all`].
async fn read<T, B>(conn: &Connection, path: &str, iface: &str, method: &str, body: &B) -> Option<T>
where
    T: for<'d> zbus::wire::DynamicDeserialize<'d>,
    B: zbus::export::serde::Serialize + zbus::DynamicType,
{
    let read = async {
        let reply = conn.call_method(Some(NAME), path, Some(iface), method, body).await?;
        reply.body().deserialize()
    };
    read.await.inspect_err(|e: &zbus::Error| log::debug!("{method} on {path} failed: {e}")).ok()
}

async fn paths(conn: &Connection, path: &str, iface: &str, method: &str) -> Vec<String> {
    strings(read(conn, path, iface, method, &()).await.unwrap_or_default())
}

/// The `GetSettings` reads go out together, so a rebuild waits one round trip.
pub(super) async fn saved(conn: &Connection) -> Vec<(String, HashMap<String, Props>)> {
    let list = paths(conn, SETTINGS_PATH, SETTINGS_IFACE, "ListConnections").await;
    join_all(list.into_iter().map(|path| async move {
        let settings = read(conn, &path, CONNECTION_IFACE, "GetSettings", &()).await?;
        Some((path, settings))
    }))
    .await
    .into_iter()
    .flatten()
    .collect()
}

/// The settings that `device` runs with, which need no permission.
async fn applied(conn: &Connection, device: &str) -> Option<HashMap<String, Props>> {
    let (settings, _version): (_, u64) =
        read(conn, device, DEVICE_IFACE, "GetAppliedConnection", &0u32).await?;
    Some(settings)
}

async fn get_all_of(conn: &Connection, paths: Vec<String>, iface: &str) -> Vec<(String, Props)> {
    join_all(paths.into_iter().map(|path| async move {
        let props = get_all(conn, &path, iface).await?;
        Some((path, props))
    }))
    .await
    .into_iter()
    .flatten()
    .collect()
}

pub(super) async fn build(
    conn: &Connection,
    prev: &Snapshot,
    saved: &[(String, HashMap<String, Props>)],
    me: Option<&str>,
) -> Snapshot {
    let Some(manager_props) = get_all(conn, MANAGER_PATH, NAME).await else {
        log::info!("NetworkManager is not answering");
        return Snapshot::default();
    };
    let active_paths = object_paths(&manager_props, "ActiveConnections");
    let (devices, actives) = futures_util::join!(
        paths(conn, MANAGER_PATH, NAME, "GetDevices"),
        get_all_of(conn, active_paths, ACTIVE_IFACE),
    );
    let ip6_route = actives.iter().any(|(_, props)| holds_ip6_route(props));
    let mut vpns = saved_vpns(saved, ip6_route);

    let mut vpn_states = HashMap::new();
    let primary_active = object(&manager_props, "PrimaryConnection");
    let mut primary = None;
    let mut profile_of = HashMap::new();
    for (path, props) in actives {
        if let Some(conn_path) = object(&props, "Connection") {
            profile_of.insert(path.clone(), conn_path.clone());
            let state = match uint(&props, "State") {
                1 => VpnState::Connecting,
                2 => VpnState::Up,
                _ => VpnState::Down,
            };
            // A change to the saved settings counts once the tunnel connects again.
            if state == VpnState::Up
                && let Some(vpn) = vpns.iter_mut().find(|v| v.conn_path == conn_path)
                && let Some(device) = object_paths(&props, "Devices").first()
                && let Some(applied) = applied(conn, device).await
            {
                vpn.ip6_outside = crate::wg::ip6_outside(&applied, ip6_route);
            }
            // A profile going down while it comes up again has two active connections.
            let seen: &mut VpnState = vpn_states.entry(conn_path).or_default();
            *seen = (*seen).max(state);
        }
        if primary_active.as_deref() == Some(path.as_str()) {
            primary = object_paths(&props, "Devices").into_iter().next();
        }
    }
    for vpn in &mut vpns {
        vpn.state = vpn_states.get(&vpn.conn_path).copied().unwrap_or_default();
    }

    let hotspots = hotspot_profiles(saved);
    let (hotspots, profile_of) = (&hotspots, &profile_of);
    let mut out: Vec<Device> = join_all(devices.into_iter().map(|path| async move {
        let props = get_all(conn, &path, DEVICE_IFACE).await?;
        let kind = uint(&props, "DeviceType");
        if kind != 1 && kind != 2 {
            return None;
        }
        let wifi = kind == 2;
        let link_iface = if wifi { WIRELESS_IFACE } else { WIRED_IFACE };
        let ip4_path = object(&props, "Ip4Config");
        let ip6_path = object(&props, "Ip6Config");
        let dhcp4_path = object(&props, "Dhcp4Config");
        let read_if = |p: Option<String>, iface| async move {
            match p {
                Some(p) => get_all(conn, &p, iface).await,
                None => None,
            }
        };
        let (link, ip4, ip6, dhcp4, ap_paths) = futures_util::join!(
            get_all(conn, &path, link_iface),
            read_if(ip4_path, IP4_IFACE),
            read_if(ip6_path, IP6_IFACE),
            read_if(dhcp4_path.clone(), DHCP4_IFACE),
            async {
                if wifi {
                    paths(conn, &path, WIRELESS_IFACE, "GetAllAccessPoints").await
                } else {
                    vec![]
                }
            },
        );
        let aps = get_all_of(conn, ap_paths, AP_IFACE).await;
        let link = link.unwrap_or_default();
        let active_ap = wifi.then(|| object(&link, "ActiveAccessPoint")).flatten();
        let dhcp = dhcp4_path.is_some();
        let dhcp4 = dhcp4.and_then(|d| prop::<Props>(&d, "Options"));
        let radio = Radio::of(&props, &link);
        let known_ssids = known_on(saved, &radio, me);
        let hotspot = object(&props, "ActiveConnection")
            .and_then(|a| profile_of.get(&a))
            .and_then(|c| hotspots.get(c))
            .cloned();
        let running = object(&props, "ActiveConnection").and_then(|a| profile_of.get(&a).cloned());
        let available = object_paths(&props, "AvailableConnections");
        let (mut profile, mut active_wifi) =
            device_profiles(wifi, running.as_deref(), &available, saved);
        for p in profile.iter_mut().chain(active_wifi.iter_mut()) {
            let Some((at, _)) = saved.iter().find(|(_, s)| uuid_of(s) == p.uuid) else {
                continue;
            };
            let own = get_all(conn, at, CONNECTION_IFACE).await.unwrap_or_default();
            p.transient = transient(uint(&own, "Flags"));
            p.generated = generated(&p.id, &text(&own, "Filename"));
        }
        let mut device = fold_device(&DeviceProps {
            path: path.clone(),
            device: props,
            link,
            ip4,
            ip6,
            dhcp4,
            aps,
            known_ssids,
            active_ap,
            dhcp,
            hotspot,
            profile,
        });
        device.active_wifi = active_wifi;
        device.saved_hotspot = own_hotspot(saved, me, &radio)
            .filter(|_| wifi)
            .map(|(_, s)| (Hotspot::read(s), key_flags(s) & NOT_SAVED == 0));
        Some(device)
    }))
    .await
    .into_iter()
    .flatten()
    .collect();
    for device in &mut out {
        let was = prev.devices.iter().find(|d| d.path == device.path);
        device.connected_since = match (device.state, was) {
            (State::Connected, Some(d)) if d.state == State::Connected => d.connected_since,
            // A link already up when first seen is dated by its address; one seen coming up
            // without an address to go by counts from now.
            (State::Connected, was) => {
                addrage::since(&device.iface).or(was.map(|_| Instant::now()))
            }
            _ => None,
        };
    }
    let names = shell_names(&out.iter().map(|d| d.kind).collect::<Vec<_>>());
    for (device, name) in out.iter_mut().zip(names) {
        device.shell_name = name;
    }
    let switches = reprisebus::rfkill::switches();
    let held = switches.iter().any(|s| s.kind == reprisebus::rfkill::Kind::Wlan && s.hard);
    let wifi_on = flag(&manager_props, reprisebus::airplane::WIFI_KEY);
    let airplane = reprisebus::airplane::mode(
        wifi_on,
        flag(&manager_props, reprisebus::airplane::WWAN_KEY),
        prop(&manager_props, reprisebus::airplane::RADIO_FLAGS_KEY),
        switches,
    );
    if !wifi_on {
        for wifi in out.iter_mut().filter_map(|d| d.wifi.as_mut()) {
            wifi.off = Some(if held { Mode::Killed } else { airplane.unwrap_or(Mode::Off) });
        }
    }
    Snapshot {
        devices: out,
        vpns,
        primary,
        nm_running: true,
        connectivity: Connectivity::from_code(uint(&manager_props, "Connectivity")),
        check_uri: text(&manager_props, "ConnectivityCheckUri"),
        airplane,
    }
}
