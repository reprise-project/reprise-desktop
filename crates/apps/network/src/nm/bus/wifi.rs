use super::call::{Failure, call_auth, clean, proxy, proxy_on};
use super::snapshot::{get_all, saved};
use super::*;
use zbus::Variant;

/// A fresh Wi-Fi profile `uuid` for `ssid`, secured by `key` when one was typed: `key_mgmt` for
/// a passphrase, `wpa-eap` for an 802.1X login. A `hidden` network is probed for by name, as it
/// beacons none. With an `owner` it is that login's own profile (`settings.modify.own`), else
/// system-wide.
pub(super) fn wifi_settings<'a>(
    uuid: &str,
    ssid: &Ssid,
    key: Option<&'a Key>,
    key_mgmt: &'static str,
    hidden: bool,
    owner: Option<&str>,
) -> HashMap<String, HashMap<String, Variant<'a>>> {
    let mut out: HashMap<String, HashMap<String, Variant<'a>>> = HashMap::new();
    let mut connection = HashMap::from([
        ("id".to_string(), Variant::from(ssid.to_string())),
        ("uuid".to_string(), Variant::from(uuid.to_string())),
        ("type".to_string(), Variant::from("802-11-wireless")),
    ]);
    if let Some(owner) = owner {
        connection.insert(
            "permissions".to_string(),
            Variant::from(vec![format!("user:{owner}")]),
        );
    }
    out.insert("connection".into(), connection);
    let mut wireless = HashMap::from([
        ("ssid".to_string(), Variant::from(ssid.0.clone())),
        ("mode".to_string(), Variant::from("infrastructure")),
    ]);
    if hidden {
        wireless.insert("hidden".to_string(), Variant::from(true));
    }
    out.insert("802-11-wireless".into(), wireless);
    if let Some(key) = key {
        secure(&mut out, key, key_mgmt, Held::default());
    }
    out
}

/// A saved profile's secret flags that leave a secret to an agent ([`agent_flags`]); 0 where
/// NetworkManager keeps the secret, and for a new profile.
#[derive(Clone, Copy, Default)]
struct Held {
    psk: u32,
    password: u32,
    key_password: u32,
    phase2_key_password: u32,
}

impl Held {
    fn of(current: &HashMap<String, Props>) -> Held {
        let flags =
            |group: &str, key: &str| current.get(group).map_or(0, |g| agent_flags(uint(g, key)));
        Held {
            psk: flags("802-11-wireless-security", "psk-flags"),
            password: flags("802-1x", "password-flags"),
            key_password: flags("802-1x", "private-key-password-flags"),
            phase2_key_password: flags("802-1x", "phase2-private-key-password-flags"),
        }
    }

    /// Whether `key` would join with a secret an agent holds: typing it here can't connect.
    fn leaves(self, key: &Key) -> bool {
        match key {
            Key::Psk(_) | Key::Sae(_) => self.psk != 0,
            Key::Enterprise(e) => match e.secret() {
                LoginSecret::Password => self.password != 0,
                LoginSecret::KeyPassword => self.key_password != 0,
                LoginSecret::Phase2KeyPassword => self.phase2_key_password != 0,
            },
        }
    }
}

/// Whether rekeying `current` (`GetSettings`) with `key` would need a secret agent.
pub(super) fn agent_held(current: &HashMap<String, Props>, key: &Key) -> bool {
    Held::of(current).leaves(key)
}

/// Put `key` into `settings`' security groups: a passphrase under `key_mgmt`, or an 802.1X
/// login as `wpa-eap` with its own `802-1x` group. A secret `held` by an agent goes in as its
/// flags alone.
fn secure<'a>(
    settings: &mut HashMap<String, HashMap<String, Variant<'a>>>,
    key: &'a Key,
    key_mgmt: &str,
    held: Held,
) {
    let security = settings
        .entry("802-11-wireless-security".into())
        .or_default();
    match key {
        Key::Psk(psk) | Key::Sae(psk) => {
            let key_mgmt = if matches!(key, Key::Sae(_)) {
                "sae"
            } else {
                key_mgmt
            };
            security.insert("key-mgmt".into(), Variant::from(key_mgmt.to_string()));
            if held.psk == 0 {
                security.insert("psk".into(), Variant::from(&**psk));
            } else {
                security.remove("psk");
            }
            security.insert("psk-flags".into(), Variant::from(held.psk));
        }
        Key::Enterprise(e) => {
            security.insert("key-mgmt".into(), Variant::from("wpa-eap"));
            security.remove("psk");
            security.remove("psk-flags");
            settings.insert("802-1x".into(), dot1x(e, held));
        }
    }
}

/// The `802-1x` group for `e`. Secrets carry flags 0 so NetworkManager stores them in the
/// profile, unless `held` keeps an agent's flags; an empty private-key password is marked not
/// required (0x4), as an unencrypted key needs none.
fn dot1x(e: &Enterprise, held: Held) -> HashMap<String, Variant<'_>> {
    let mut g = HashMap::from([
        (
            "eap".to_string(),
            Variant::from(vec![e.eap.label().to_lowercase()]),
        ),
        ("identity".to_string(), Variant::from(e.identity.as_str())),
    ]);
    match &e.ca {
        CaSource::None => {}
        CaSource::File(ca) => {
            g.insert("ca-cert".into(), Variant::from(cert_path(ca)));
        }
        CaSource::System => {
            g.insert("system-ca-certs".into(), Variant::from(true));
        }
    }
    if !e.domain.is_empty() {
        g.insert(
            "domain-suffix-match".into(),
            Variant::from(e.domain.as_str()),
        );
    }
    match e.eap {
        Eap::Peap | Eap::Ttls => {
            if !e.anonymous_identity.is_empty() {
                g.insert(
                    "anonymous-identity".into(),
                    Variant::from(e.anonymous_identity.as_str()),
                );
            }
            // TTLS names an inner EAP method (GTC) apart from its plain ones.
            let phase2 = match (e.eap, e.inner) {
                (Eap::Ttls, Inner::Gtc) => "phase2-autheap",
                _ => "phase2-auth",
            };
            g.insert(phase2.into(), Variant::from(e.inner.label().to_lowercase()));
            if held.password == 0 {
                g.insert("password".into(), Variant::from(&*e.password));
            }
            g.insert("password-flags".into(), Variant::from(held.password));
        }
        Eap::Tls => {
            if let Some(cert) = &e.client_cert {
                g.insert("client-cert".into(), Variant::from(cert_path(cert)));
            }
            if let Some(key) = &e.private_key {
                g.insert("private-key".into(), Variant::from(cert_path(key)));
            }
            if held.key_password != 0 {
                g.insert(
                    "private-key-password-flags".into(),
                    Variant::from(held.key_password),
                );
            } else if e.private_key_password.is_empty() {
                g.insert("private-key-password-flags".into(), Variant::from(4u32));
            } else {
                g.insert(
                    "private-key-password".into(),
                    Variant::from(&*e.private_key_password),
                );
                g.insert("private-key-password-flags".into(), Variant::from(0u32));
            }
        }
    }
    g
}

/// A certificate or key by path as NetworkManager's D-Bus API takes it: the bytes of
/// `file://` and the absolute path, ending in a NUL.
fn cert_path(path: &std::path::Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    let mut out = b"file://".to_vec();
    out.extend_from_slice(path.as_os_str().as_bytes());
    out.push(0);
    out
}

/// The `key-mgmt` for a passphrase profile: "sae" when the AP offers SAE and no PSK (NM will not
/// put wpa-psk on a WPA3-only network), else "wpa-psk".
pub(super) fn key_mgmt_for(wpa: u32, rsn: u32) -> &'static str {
    if rsn & 0x400 != 0 && (wpa | rsn) & 0x100 == 0 {
        "sae"
    } else {
        "wpa-psk"
    }
}

pub(super) async fn ap_key_mgmt(conn: &Connection, ap: &str) -> &'static str {
    if ap == "/" {
        return "wpa-psk";
    }
    get_all(conn, ap, AP_IFACE).await.map_or("wpa-psk", |p| {
        key_mgmt_for(uint(&p, "WpaFlags"), uint(&p, "RsnFlags"))
    })
}

pub(super) fn rekey_mgmt<'a>(current: &'a str, offered: &'a str) -> &'a str {
    match current {
        "wpa-psk" | "sae" => current,
        _ => offered,
    }
}

/// Who a new profile belongs to: nobody (system-wide) when NM allows `settings.modify.system`, else
/// `login`; a system-wide profile would cost everyone else an admin password on every join.
pub(super) fn profile_owner(
    perms: &HashMap<String, String>,
    login: Option<String>,
) -> Option<String> {
    if perms.get(MODIFY_SYSTEM).is_some_and(|r| r == "yes") {
        None
    } else {
        login
    }
}

pub(super) async fn new_profile_owner(conn: &Connection) -> Option<String> {
    let perms = async {
        let manager = proxy(conn, MANAGER_PATH, NAME).await?;
        let reply = manager
            .call_method("GetPermissions", &())
            .await
            .map_err(clean)?;
        reply
            .body()
            .deserialize::<HashMap<String, String>>()
            .map_err(clean)
    }
    .await
    .unwrap_or_else(|e| {
        log::debug!("GetPermissions: {e}");
        HashMap::new()
    });
    let login = match proxy_on(
        conn,
        LOGIND,
        "/org/freedesktop/login1/user/self",
        "org.freedesktop.login1.User",
    )
    .await
    {
        Ok(user) => user.get_property::<String>("Name").await.ok(),
        Err(_) => None,
    };
    if login.is_none() {
        log::warn!("logind has no name for this user; a new profile is system-wide");
    }
    profile_owner(&perms, login)
}

/// The saved profile a join of `ssid` on radio `device` activates ([`client_profile`]).
pub(super) async fn connection_for(conn: &Connection, device: &str, ssid: &Ssid) -> Option<String> {
    client_profile(&saved(conn).await, &radio_of(conn, device).await, ssid)
}

/// Every saved profile for a client join of `ssid` on radio `device`.
pub(super) async fn connections_for(conn: &Connection, device: &str, ssid: &Ssid) -> Vec<String> {
    client_profiles(&saved(conn).await, &radio_of(conn, device).await, ssid)
}

async fn radio_of(conn: &Connection, device: &str) -> Radio {
    let (props, wireless) = futures_util::join!(
        get_all(conn, device, DEVICE_IFACE),
        get_all(conn, device, WIRELESS_IFACE),
    );
    Radio::of(&props.unwrap_or_default(), &wireless.unwrap_or_default())
}

/// Write a new key into a saved connection; its uuid, and whether the profile leaves the key to
/// an agent. `GetSettings` omits secrets and `Update` replaces the whole profile, so the map sent
/// back is everything else plus the key. A key the profile leaves to an agent is not written:
/// saved it would land on disk; the agent asks for it as the profile activates. An 802.1X login
/// still writes the rest of the login.
pub(super) async fn rekey(
    conn: &Connection,
    conn_path: &str,
    key: &Key,
    offered: &'static str,
) -> Result<(String, bool), Failure> {
    let p = proxy(conn, conn_path, CONNECTION_IFACE).await?;
    let reply = p.call_method("GetSettings", &()).await.map_err(clean)?;
    let current: HashMap<String, Props> = reply.body().deserialize().map_err(clean)?;
    let uuid = uuid_of(&current);
    let held = agent_held(&current, key);
    if held && !matches!(key, Key::Enterprise(_)) {
        return Ok((uuid, true));
    }
    call_auth::<_, ()>(&p, "Update", &(rekeyed(current, key, offered),))
        .await
        .map(|_| (uuid, held))
}

/// `connection.uuid` of a profile's settings.
pub(super) fn uuid_of(settings: &HashMap<String, Props>) -> String {
    settings
        .get("connection")
        .map(|c| text(c, "uuid"))
        .unwrap_or_default()
}

/// A fresh random (version 4) uuid for a new profile, so the agent can be told of it before
/// NetworkManager has it.
pub(super) fn new_uuid() -> Result<String, Failure> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| Failure::from(e.to_string()))?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

/// A saved network's Properties written into its settings `current` for `Update`:
/// `connection.autoconnect`, and `key` when one was typed ([`rekeyed`]).
pub(super) fn with_props<'a>(
    current: HashMap<String, Props>,
    autoconnect: bool,
    key: Option<&'a Key>,
    offered: &'static str,
) -> HashMap<String, HashMap<String, Variant<'a>>> {
    let mut settings = match key {
        Some(key) => rekeyed(current, key, offered),
        None => crate::nm::owned_to_values(current),
    };
    settings
        .entry("connection".into())
        .or_default()
        .insert("autoconnect".into(), Variant::from(autoconnect));
    settings
}

/// `current` with `key` in place of its key. A passphrase keeps a PSK profile's own
/// `key-mgmt`, else takes `offered`; an 802.1X login replaces the whole `802-1x` group. Secret
/// flags that leave a secret to an agent stay, and that secret is left out.
pub(super) fn rekeyed<'a>(
    current: HashMap<String, Props>,
    key: &'a Key,
    offered: &'static str,
) -> HashMap<String, HashMap<String, Variant<'a>>> {
    let key_mgmt = current
        .get("802-11-wireless-security")
        .map(|s| text(s, "key-mgmt"))
        .unwrap_or_default();
    let key_mgmt = rekey_mgmt(&key_mgmt, offered).to_string();
    let held = Held::of(&current);
    let mut settings: HashMap<String, HashMap<String, Variant<'a>>> = current
        .into_iter()
        .map(|(group, entries)| {
            let entries = entries
                .into_iter()
                .map(|(k, v)| (k, Variant::from(v)))
                .collect();
            (group, entries)
        })
        .collect();
    secure(&mut settings, key, &key_mgmt, held);
    settings
}
