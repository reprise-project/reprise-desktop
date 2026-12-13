use super::*;
use futures_util::future::join_all;
use zbus::{ObjectPath, Proxy};

/// One object's properties, None when gone or refused; a failed read leaves its part out of the
/// snapshot and is logged.
pub(super) async fn get_all(conn: &Connection, path: &str, iface: &str) -> Option<Props> {
    let p = match Proxy::new(conn, NAME, path.to_string(), PROPERTIES).await {
        Ok(p) => p,
        Err(e) => {
            log::debug!("no properties proxy for {path}: {e}");
            return None;
        }
    };
    match p.call_method("GetAll", &(iface,)).await {
        Ok(reply) => match reply.body().deserialize() {
            Ok(props) => Some(props),
            Err(e) => {
                log::debug!("GetAll({iface}) on {path} did not deserialize: {e}");
                None
            }
        },
        Err(e) => {
            log::debug!("GetAll({iface}) on {path} failed: {e}");
            None
        }
    }
}

pub(super) fn object(props: &Props, key: &str) -> Option<String> {
    let path = props
        .get(key)
        .and_then(|v| ObjectPath::try_from(v.clone()).ok())?
        .to_string();
    (path != "/").then_some(path)
}

async fn paths(conn: &Connection, path: &str, iface: &str, method: &str) -> Vec<String> {
    let p = match Proxy::new(conn, NAME, path.to_string(), iface).await {
        Ok(p) => p,
        Err(e) => {
            log::debug!("no {iface} proxy for {path}: {e}");
            return vec![];
        }
    };
    match p.call_method(method, &()).await {
        Ok(reply) => match reply.body().deserialize::<Vec<zbus::OwnedObjectPath>>() {
            Ok(v) => v.iter().map(|p| p.as_str().to_string()).collect(),
            Err(e) => {
                log::debug!("{method} on {path} did not deserialize: {e}");
                vec![]
            }
        },
        Err(e) => {
            log::debug!("{method} on {path} failed: {e}");
            vec![]
        }
    }
}

/// Every saved connection by object path; the `GetSettings` reads go out together so a rebuild
/// waits one round trip.
pub(super) async fn saved(conn: &Connection) -> Vec<(String, HashMap<String, Props>)> {
    let list = paths(conn, SETTINGS_PATH, SETTINGS_IFACE, "ListConnections").await;
    join_all(list.into_iter().map(|path| async move {
        let p = match Proxy::new(conn, NAME, path.clone(), CONNECTION_IFACE).await {
            Ok(p) => p,
            Err(e) => {
                log::debug!("no connection proxy for {path}: {e}");
                return None;
            }
        };
        match p.call_method("GetSettings", &()).await {
            Ok(reply) => match reply.body().deserialize::<HashMap<String, Props>>() {
                Ok(s) => Some((path, s)),
                Err(e) => {
                    log::debug!("the settings of {path} did not deserialize: {e}");
                    None
                }
            },
            Err(e) => {
                log::debug!("GetSettings on {path} failed: {e}");
                None
            }
        }
    }))
    .await
    .into_iter()
    .flatten()
    .collect()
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
    let active_paths = manager_props
        .get("ActiveConnections")
        .and_then(|v| Vec::<zbus::OwnedObjectPath>::try_from(v.clone()).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.as_str().to_string())
        .collect();
    let (devices, actives) = futures_util::join!(
        paths(conn, MANAGER_PATH, NAME, "GetDevices"),
        get_all_of(conn, active_paths, ACTIVE_IFACE),
    );
    let mut vpns = saved_vpns(saved);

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
            // A profile going down while it comes up again has two active connections.
            let seen: &mut VpnState = vpn_states.entry(conn_path).or_default();
            *seen = (*seen).max(state);
        }
        if primary_active.as_deref() == Some(path.as_str()) {
            primary = props
                .get("Devices")
                .and_then(|v| Vec::<zbus::OwnedObjectPath>::try_from(v.clone()).ok())
                .and_then(|d| d.first().map(|p| p.as_str().to_string()));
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
        let active_ap = wifi
            .then(|| link.as_ref().and_then(|p| object(p, "ActiveAccessPoint")))
            .flatten();
        let dhcp = dhcp4_path.is_some();
        let dhcp4 = dhcp4.and_then(|d| {
            d.get("Options")
                .and_then(|v| Props::try_from(v.clone()).ok())
        });
        let radio = Radio::of(&props, link.as_ref().unwrap_or(&Props::new()));
        let known_ssids = known_on(saved, &radio, me);
        let hotspot = object(&props, "ActiveConnection")
            .and_then(|a| profile_of.get(&a))
            .and_then(|c| hotspots.get(c))
            .cloned();
        let running = object(&props, "ActiveConnection").and_then(|a| profile_of.get(&a).cloned());
        let available: Vec<String> = props
            .get("AvailableConnections")
            .and_then(|v| Vec::<zbus::OwnedObjectPath>::try_from(v.clone()).ok())
            .unwrap_or_default()
            .iter()
            .map(|p| p.as_str().to_string())
            .collect();
        let (mut profile, mut active_wifi) =
            device_profiles(wifi, running.as_deref(), &available, saved);
        for p in profile.iter_mut().chain(active_wifi.iter_mut()) {
            let own = get_all(conn, &p.path, CONNECTION_IFACE)
                .await
                .unwrap_or_default();
            p.transient = transient(uint(&own, "Flags"));
            p.generated = generated(&p.id, &text(&own, "Filename"));
        }
        let mut device = fold_device(&DeviceProps {
            path: path.clone(),
            device: props,
            wired: (!wifi).then(|| link.clone().unwrap_or_default()),
            wireless: wifi.then(|| link.clone().unwrap_or_default()),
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
    let airplane = reprisebus::airplane::mode(
        flag(&manager_props, reprisebus::airplane::WIFI_KEY),
        flag(&manager_props, reprisebus::airplane::WWAN_KEY),
        (manager_props.get(reprisebus::airplane::RADIO_FLAGS_KEY))
            .and_then(|v| u32::try_from(v.clone()).ok()),
        reprisebus::rfkill::switches(),
    );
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
