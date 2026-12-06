use super::act::{Write, once_more, read_versioned, update_at};
use super::call::{Failure, proxy_on};
use super::snapshot::{get_all, saved};
use super::*;
use crate::rules::{AGENT_OWNED, NOT_REQUIRED, NOT_SAVED};
use zbus::Variant;

/// A fresh Wi-Fi profile `uuid` for `ssid`, secured by `key` when one was typed under `key_mgmt`
/// ([`new_key_mgmt`]), its secrets at `flags` ([`new_flags`]). With no key, a `key_mgmt` of "owe"
/// ([`keyless_mgmt`]) is the only security setting. A `hidden` network is probed for by name, as
/// it beacons none. With an `owner` it is that login's own profile (`settings.modify.own`), else
/// system-wide.
pub(super) fn wifi_settings<'a>(
    uuid: &str,
    ssid: &Ssid,
    key: Option<&'a Key>,
    key_mgmt: &'static str,
    hidden: bool,
    owner: Option<&str>,
    flags: u32,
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
    match key {
        Some(key) => secure(&mut out, key, key_mgmt, Keep::New(flags)),
        None if key_mgmt == "owe" => {
            let security = HashMap::from([("key-mgmt".to_string(), Variant::from(key_mgmt))]);
            out.insert("802-11-wireless-security".into(), security);
        }
        None => {}
    }
    out
}

/// A saved profile's secret flags that leave a secret to an agent ([`agent_flags`]); 0 where
/// NetworkManager keeps the secret, for a new profile, and for a secret the profile's `key-mgmt`
/// and EAP methods don't use, whose flags [`keep_left_out`] may have kept.
#[derive(Clone, Copy, Default)]
struct Held {
    psk: u32,
    wep: u32,
    password: u32,
    key_password: u32,
    phase2_key_password: u32,
}

impl Held {
    fn of(current: &HashMap<String, Props>) -> Held {
        let security = current.get("802-11-wireless-security");
        let key_mgmt = security.map(|s| text(s, "key-mgmt")).unwrap_or_default();
        let flags = |g: &Props, key: &str| agent_flags(uint(g, key));
        let mut held = Held::default();
        match (key_mgmt.as_str(), security) {
            ("wpa-psk" | "sae", Some(s)) => held.psk = flags(s, "psk-flags"),
            ("none", Some(s)) => held.wep = flags(s, "wep-key-flags"),
            ("wpa-eap" | "wpa-eap-suite-b-192" | "ieee8021x", _) => {
                let Some(dot1x) = current.get("802-1x") else {
                    return held;
                };
                let phase2 = match text(dot1x, "phase2-auth") {
                    auth if auth.is_empty() => text(dot1x, "phase2-autheap"),
                    auth => auth,
                };
                let eap = (dot1x.get("eap"))
                    .and_then(|v| Vec::<String>::try_from(v.clone()).ok())
                    .unwrap_or_default();
                for m in eap {
                    let secret = LoginSecret::of(&m, &phase2);
                    let f = flags(dot1x, secret.flags_key());
                    match secret {
                        LoginSecret::Password => held.password = f,
                        LoginSecret::KeyPassword => held.key_password = f,
                        LoginSecret::Phase2KeyPassword => held.phase2_key_password = f,
                    }
                }
            }
            _ => {}
        }
        held
    }

    /// The agent flags of `key`'s secret.
    fn of_key(self, key: &Key) -> u32 {
        match key {
            Key::Psk(_) | Key::Sae(_) => self.psk,
            Key::Wep(_) => self.wep,
            Key::Enterprise(e) => match e.secret() {
                LoginSecret::Password => self.password,
                LoginSecret::KeyPassword => self.key_password,
                LoginSecret::Phase2KeyPassword => self.phase2_key_password,
            },
        }
    }

    /// Whether `key` would join with a secret an agent holds: typing it here can't connect.
    fn leaves(self, key: &Key) -> bool {
        self.of_key(key) != 0
    }
}

/// Whether rekeying `current` (`GetSettings`) with `key` would need a secret agent.
pub(super) fn agent_held(current: &HashMap<String, Props>, key: &Key) -> bool {
    Held::of(current).leaves(key)
}

/// The flags a new profile's secrets take: NOT_SAVED when `unsaved`, else AGENT_OWNED with an
/// unlocked `keyring` and 0 (the root-only keyfile) without one (docs/security.md).
pub(super) fn new_flags(unsaved: bool, keyring: bool) -> u32 {
    match (unsaved, keyring) {
        (true, _) => NOT_SAVED,
        (false, true) => AGENT_OWNED,
        (false, false) => 0,
    }
}

/// The flags a key retyped in a saved network's Properties is written at, from the kept key's
/// `kept` flags: one asked at each connect, or one the profile keeps of a profile this user's
/// alone (`mine`), takes a new profile's flags ([`new_flags`]), so it moves into the keyring;
/// any other keeps its flags.
pub(super) fn retyped_flags(kept: u32, mine: bool) -> u32 {
    match kept {
        f if f & NOT_SAVED != 0 || (f == 0 && mine) => new_flags(false, mine),
        f => f,
    }
}

/// How [`secure`] writes a key's secrets.
#[derive(Clone, Copy)]
enum Keep {
    /// A saved profile's flags: a secret an agent holds goes in as its flags alone, any other
    /// as the profile's own (flags 0), or AGENT_OWNED with its value `to_agent`. `unsaved`
    /// (Remember off) makes it NOT_SAVED with no value.
    Saved {
        held: Held,
        unsaved: bool,
        to_agent: bool,
    },
    /// A new profile's flags ([`new_flags`]): the value goes in beside them unless NOT_SAVED.
    New(u32),
}

impl Keep {
    /// A secret's flags, and whether its value goes in. `held` reads a saved profile's flags
    /// for it.
    fn secret(self, held: impl Fn(Held) -> u32) -> (u32, bool) {
        match self {
            Keep::Saved { unsaved: true, .. } | Keep::New(NOT_SAVED) => (NOT_SAVED, false),
            Keep::Saved {
                held: h, to_agent, ..
            } => match held(h) {
                0 if to_agent => (AGENT_OWNED, true),
                f => (f, f == 0),
            },
            Keep::New(flags) => (flags, true),
        }
    }
}

/// Put `key` into `settings`' security groups: a passphrase under `key_mgmt`, a WEP key under
/// "none" into the slot `wep-tx-keyidx` names, its `wep-key-type` kept unless unset, or an
/// 802.1X login as `wpa-eap` (`wpa-eap-suite-b-192` when `key_mgmt` is) with its own `802-1x`
/// group, its secrets as `keep` says.
fn secure<'a>(
    settings: &mut HashMap<String, HashMap<String, Variant<'a>>>,
    key: &'a Key,
    key_mgmt: &str,
    keep: Keep,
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
            let (flags, value) = keep.secret(|h| h.psk);
            if value {
                security.insert("psk".into(), Variant::from(&**psk));
            } else {
                security.remove("psk");
            }
            security.insert("psk-flags".into(), Variant::from(flags));
        }
        Key::Wep(wep) => {
            security.insert("key-mgmt".into(), Variant::from("none"));
            let slot = crate::nm::WEP_KEYS[match security.get("wep-tx-keyidx") {
                Some(Variant::U32(n @ 0..=3)) => *n as usize,
                _ => 0,
            }];
            let (flags, value) = keep.secret(|h| h.wep);
            if value {
                if !matches!(security.get("wep-key-type"), Some(Variant::U32(1 | 2))) {
                    let kind = match crate::rules::wep_valid(wep, crate::rules::WEP_KEY) {
                        true => crate::rules::WEP_KEY,
                        false => crate::rules::WEP_PASSPHRASE,
                    };
                    security.insert("wep-key-type".into(), Variant::from(kind));
                }
                security.insert(slot.into(), Variant::from(&**wep));
            } else {
                security.remove(slot);
            }
            security.insert("wep-key-flags".into(), Variant::from(flags));
        }
        Key::Enterprise(e) => {
            let key_mgmt = match key_mgmt {
                SUITE_B => SUITE_B,
                _ => "wpa-eap",
            };
            security.insert("key-mgmt".into(), Variant::from(key_mgmt));
            security.remove("psk");
            security.remove("psk-flags");
            settings.insert("802-1x".into(), dot1x(e, keep));
        }
    }
}

/// The `802-1x` group for `e`, its secrets as `keep` says; an empty private-key password is
/// marked not required whatever `keep` says, as an unencrypted key needs none.
fn dot1x(e: &Enterprise, keep: Keep) -> HashMap<String, Variant<'_>> {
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
            let (flags, value) = keep.secret(|h| h.password);
            if value {
                g.insert("password".into(), Variant::from(&*e.password));
            }
            g.insert("password-flags".into(), Variant::from(flags));
        }
        Eap::Tls => {
            if let Some(cert) = &e.client_cert {
                g.insert("client-cert".into(), Variant::from(cert_path(cert)));
            }
            if let Some(key) = &e.private_key {
                g.insert("private-key".into(), Variant::from(cert_path(key)));
            }
            let held = matches!(keep, Keep::Saved { held, .. } if held.key_password != 0);
            let (flags, value) = match e.private_key_password.is_empty() && !held {
                true => (NOT_REQUIRED, false),
                false => keep.secret(|h| h.key_password),
            };
            if value {
                g.insert(
                    "private-key-password".into(),
                    Variant::from(&*e.private_key_password),
                );
            }
            g.insert("private-key-password-flags".into(), Variant::from(flags));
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

/// The `key-mgmt` of 802.1X in Suite-B 192 mode.
const SUITE_B: &str = "wpa-eap-suite-b-192";

/// The `key-mgmt` for an 802.1X login: [`SUITE_B`] when the AP's RSN offers 802.1X only in that
/// mode, as NetworkManager won't join it with plain "wpa-eap", else "wpa-eap".
pub(super) fn eap_mgmt_for(rsn: u32) -> &'static str {
    match rsn & (0x200 | 0x2000) {
        0x2000 => SUITE_B,
        _ => "wpa-eap",
    }
}

/// The `key-mgmt` for a new profile joined with no key: "owe" on an Enhanced Open network, so
/// NetworkManager never completes it as open; None leaves the profile without security.
pub(super) fn keyless_mgmt(wpa: u32, rsn: u32) -> Option<&'static str> {
    (Security::from_flags(0, wpa, rsn) == Security::Owe).then_some("owe")
}

/// `ap`'s `WpaFlags` and `RsnFlags`; None for no access point ("/") or one gone.
pub(super) async fn ap_flags(conn: &Connection, ap: &str) -> Option<(u32, u32)> {
    if ap == "/" {
        return None;
    }
    let p = get_all(conn, ap, AP_IFACE).await?;
    Some((uint(&p, "WpaFlags"), uint(&p, "RsnFlags")))
}

/// The `key-mgmt` a new profile for `ap` takes with `key` ([`mgmt_for`]).
pub(super) async fn new_key_mgmt(conn: &Connection, ap: &str, key: Option<&Key>) -> &'static str {
    let (wpa, rsn) = ap_flags(conn, ap).await.unwrap_or_default();
    mgmt_for(key, wpa, rsn)
}

/// The `key-mgmt` a rekey with `key` offers a profile under `current`, on an AP offering `ap`
/// ([`ap_flags`]): [`mgmt_for`], but a Suite-B 192 profile keeps that mode for a login unless the
/// AP is known to offer none.
pub(super) fn rekey_offered(key: &Key, current: &str, ap: Option<(u32, u32)>) -> &'static str {
    let (wpa, rsn) = ap.unwrap_or_default();
    let suite_b = ap.is_none_or(|(_, rsn)| rsn & 0x2000 != 0);
    match key {
        Key::Enterprise(_) if current == SUITE_B && suite_b => SUITE_B,
        _ => mgmt_for(Some(key), wpa, rsn),
    }
}

/// The `key-mgmt` for `key` on an AP offering `wpa` and `rsn`: [`eap_mgmt_for`] for an 802.1X
/// login, [`key_mgmt_for`] for a passphrase, else [`keyless_mgmt`], "" for none.
pub(super) fn mgmt_for(key: Option<&Key>, wpa: u32, rsn: u32) -> &'static str {
    match key {
        Some(Key::Enterprise(_)) => eap_mgmt_for(rsn),
        Some(Key::Wep(_)) => "none",
        Some(_) => key_mgmt_for(wpa, rsn),
        None => keyless_mgmt(wpa, rsn).unwrap_or_default(),
    }
}

pub(super) fn rekey_mgmt<'a>(current: &'a str, offered: &'a str) -> &'a str {
    match current {
        "wpa-psk" | "sae" => current,
        _ => offered,
    }
}

/// The login a new hotspot, WireGuard or imported VPN profile belongs to (`user:<login>`), as a
/// joined network does; refused without one.
pub(super) async fn new_owner(conn: &Connection) -> Result<String, Failure> {
    login_name(conn).await.ok_or_else(|| {
        log::warn!("logind has no name for this user; the profile is not saved");
        reprisekit::tr!("nm-no-login-profile").into()
    })
}

/// This user's login name, from logind.
pub(super) async fn login_name(conn: &Connection) -> Option<String> {
    match proxy_on(
        conn,
        LOGIND,
        "/org/freedesktop/login1/user/self",
        "org.freedesktop.login1.User",
    )
    .await
    {
        Ok(user) => user.get_property::<String>("Name").await.ok(),
        Err(_) => None,
    }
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

/// Write a new key into a saved connection ([`rekeyed`]); its uuid, whether the agent asks for
/// the key (one an agent holds, or any secret under `unsaved`: Remember off), and whether a key
/// the profile of this user's alone kept moved to the agent, which `keyring` allows (the agent
/// runs and the keyring is unlocked). Remember off on a profile not this user's alone is refused
/// ([`forgets`]), and so is an empty secret the profile would keep itself, as the agent no longer
/// asks for it. The write is at the profile's `VersionId`, read again once when it changed; its
/// `key-mgmt` follows the AP's flags `ap` ([`rekey_offered`]). Last comes the WEP key slot the
/// profile sends with ([`crate::nm::wep_index`]); a WEP key on another kind of profile is
/// refused.
pub(super) async fn rekey(
    conn: &Connection,
    conn_path: &str,
    key: &Key,
    ap: Option<(u32, u32)>,
    unsaved: bool,
    keyring: bool,
) -> Result<(String, bool, bool, usize), Failure> {
    once_more(|| rekey_once(conn, conn_path, key, ap, unsaved, keyring)).await
}

async fn rekey_once(
    conn: &Connection,
    conn_path: &str,
    key: &Key,
    ap: Option<(u32, u32)>,
    unsaved: bool,
    keyring: bool,
) -> Result<(String, bool, bool, usize), Write> {
    let wep_keys = match (key, unsaved) {
        (Key::Wep(_), false) => kept_wep_keys(conn, conn_path).await?,
        _ => Props::new(),
    };
    let (version, current) = read_versioned(conn, conn_path).await?;
    let security = current.get("802-11-wireless-security");
    let key_mgmt = security.map(|s| text(s, "key-mgmt")).unwrap_or_default();
    // A WEP key retypes only a static WEP profile, never a LEAP or dynamic WEP one.
    if matches!(key, Key::Wep(_)) && key_mgmt != "none" {
        return Err(Failure::from(reprisekit::tr!("nm-settings-changed")).into());
    }
    let wep_index = security.map_or(0, crate::nm::wep_index);
    let offered = rekey_offered(key, &key_mgmt, ap);
    let uuid = uuid_of(&current);
    let held = agent_held(&current, key);
    let mine = match login_name(conn).await {
        Some(me) => crate::nm::owned(&current, &me),
        None => false,
    };
    let asked_each_time = Held::of(&current).of_key(key) & NOT_SAVED != 0;
    let unsaved = forgets(
        unsaved,
        !asked_each_time && (held || key.has_secret()),
        mine,
    )
    .ok_or_else(|| Failure::from(reprisekit::tr!("nm-remember-shared")))?;
    if !held && !unsaved && key.has_secret() && key.secret_slot(wep_index).2.is_empty() {
        return Err(Failure::from(reprisekit::tr!("nm-settings-changed")).into());
    }
    if held && !unsaved && !matches!(key, Key::Enterprise(_)) {
        return Ok((uuid, true, false, wep_index));
    }
    let moved =
        keyring && mine && !held && key.has_secret() && !other_wep_keys(&wep_keys, wep_index);
    log::info!("a retyped key moves into the keyring: {moved}");
    let current = with_wep_keys(current, wep_keys);
    let settings = rekeyed(current, key, offered, unsaved, moved);
    let told: Vec<_> = key
        .has_secret()
        .then(|| key.secret_slot(wep_index))
        .into_iter()
        .collect();
    let update = update_at(conn, conn_path, settings, version);
    super::act::typed_update(&uuid, &told, update).await?;
    Ok((uuid, held || unsaved, moved, wep_index))
}

/// The WEP keys a static WEP profile's keyfile keeps (`wep-key-flags` 0), read with
/// `GetSecrets`; none for another profile or when unreadable. NetworkManager folds its own
/// copies only into an `Update` that carries no secret, so one carrying a retyped key passes
/// these back ([`with_wep_keys`]). Read before the profile's `VersionId`, as `GetSecrets` moves
/// it, so another client's write landing between the two reads is overwritten with these copies.
/// An unreadable or refused read fails the save, rather than dropping the other keys.
pub(super) async fn kept_wep_keys(conn: &Connection, conn_path: &str) -> Result<Props, Failure> {
    const WIFI: &str = "802-11-wireless-security";
    let (_, current) = read_versioned(conn, conn_path).await?;
    if !current.get(WIFI).is_some_and(static_wep_kept) {
        return Ok(Props::new());
    }
    let p = super::call::proxy(conn, conn_path, CONNECTION_IFACE).await?;
    let s = super::call::call_auth::<_, HashMap<String, Props>>(&p, "GetSecrets", &(WIFI,))
        .await
        .inspect_err(|e| log::warn!("the WEP keys of {conn_path} are not readable: {e}"))?;
    let mut got = s.and_then(|mut s| s.remove(WIFI)).unwrap_or_default();
    got.retain(|k, _| crate::nm::WEP_KEYS.contains(&k.as_str()));
    Ok(got)
}

/// Whether `keys` ([`kept_wep_keys`]) hold a key in a slot other than `wep_index`. Such a
/// profile's keys stay in its keyfile: the agent would be told of the typed one alone.
pub(super) fn other_wep_keys(keys: &Props, wep_index: usize) -> bool {
    keys.keys().any(|k| k != crate::nm::WEP_KEYS[wep_index & 3])
}

/// A static WEP profile whose keyfile keeps its keys.
fn static_wep_kept(security: &Props) -> bool {
    text(security, "key-mgmt") == "none" && uint(security, "wep-key-flags") == 0
}

/// `current` with `keys` ([`kept_wep_keys`]) in, while it is still a static WEP profile whose
/// keyfile keeps them.
pub(super) fn with_wep_keys(
    mut current: HashMap<String, Props>,
    keys: Props,
) -> HashMap<String, Props> {
    if let Some(security) =
        (current.get_mut("802-11-wireless-security")).filter(|s| static_wep_kept(s))
    {
        security.extend(keys);
    }
    current
}

/// Whether a retyped key's Remember off (`unsaved`) makes its `secret` NOT_SAVED, where one isn't
/// NOT_SAVED already. A profile not
/// this user's alone (`mine`) keeps its flags, as they are every user's, so Remember off on its
/// secret is refused (None) rather than writing the secret it was asked not to keep.
pub(super) fn forgets(unsaved: bool, secret: bool, mine: bool) -> Option<bool> {
    match (unsaved && secret, mine) {
        (true, false) => None,
        (forget, _) => Some(forget),
    }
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

/// A saved profile's flags of its passphrase or WEP key ([`crate::nm::key_flags`]), 0 for one
/// with neither.
pub(super) fn key_flags(current: &HashMap<String, Props>) -> u32 {
    current
        .get("802-11-wireless-security")
        .map_or(0, crate::nm::key_flags)
}

/// A saved network's Properties written into its settings `current` for `Update`:
/// `connection.autoconnect`, and the passphrase or WEP keys. Not `remember`ed, they go NOT_SAVED
/// with no value; else a typed `key` replaces its slot at `flags`, which NetworkManager hands on
/// to the agent when AGENT_OWNED. No key keeps the kept ones.
pub(super) fn with_props<'a>(
    current: HashMap<String, Props>,
    autoconnect: bool,
    remember: bool,
    key: Option<&'a Key>,
    offered: &'static str,
    flags: u32,
) -> HashMap<String, HashMap<String, Variant<'a>>> {
    let current_mgmt = current
        .get("802-11-wireless-security")
        .map(|s| text(s, "key-mgmt"))
        .unwrap_or_default();
    let key_mgmt = rekey_mgmt(&current_mgmt, offered).to_string();
    let mut settings = crate::nm::owned_to_values(current);
    if !remember {
        if let Some(security) = settings.get_mut("802-11-wireless-security") {
            let (flags, secrets): (_, &[_]) = match current_mgmt.as_str() {
                "none" => (
                    "wep-key-flags",
                    &["wep-key0", "wep-key1", "wep-key2", "wep-key3"],
                ),
                _ => ("psk-flags", &["psk"]),
            };
            for s in secrets {
                security.remove(*s);
            }
            security.insert(flags.into(), Variant::from(NOT_SAVED));
        }
    } else if let Some(key) = key {
        secure(&mut settings, key, &key_mgmt, Keep::New(flags));
    }
    settings
        .entry("connection".into())
        .or_default()
        .insert("autoconnect".into(), Variant::from(autoconnect));
    settings
}

/// `current` with `key` in place of its key. A passphrase keeps a PSK profile's own
/// `key-mgmt`, else takes `offered`; an 802.1X login replaces the whole `802-1x` group. Secret
/// flags that leave a secret to an agent stay, and that secret is left out; `unsaved` makes it
/// NOT_SAVED. `to_agent` makes a secret the profile keeps itself AGENT_OWNED, its value going to
/// the agent. A write with no secret keeps the flags of those it leaves out ([`keep_left_out`]).
pub(super) fn rekeyed<'a>(
    current: HashMap<String, Props>,
    key: &'a Key,
    offered: &'static str,
    unsaved: bool,
    to_agent: bool,
) -> HashMap<String, HashMap<String, Variant<'a>>> {
    let key_mgmt = current
        .get("802-11-wireless-security")
        .map(|s| text(s, "key-mgmt"))
        .unwrap_or_default();
    let key_mgmt = rekey_mgmt(&key_mgmt, offered).to_string();
    let held = Held::of(&current);
    let was = secret_flags(&current);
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
    let keep = Keep::Saved {
        held,
        unsaved,
        to_agent,
    };
    secure(&mut settings, key, &key_mgmt, keep);
    keep_left_out(&was, &mut settings);
    settings
}

/// Each secret flags key of the Wi-Fi security and 802.1X groups, and the secrets it covers.
const SECRET_FLAGS: [(&str, &str, &[&str]); 12] = [
    ("802-11-wireless-security", "psk-flags", &["psk"]),
    (
        "802-11-wireless-security",
        "wep-key-flags",
        &["wep-key0", "wep-key1", "wep-key2", "wep-key3"],
    ),
    (
        "802-11-wireless-security",
        "leap-password-flags",
        &["leap-password"],
    ),
    ("802-1x", "password-flags", &["password"]),
    ("802-1x", "password-raw-flags", &["password-raw"]),
    ("802-1x", "pin-flags", &["pin"]),
    (
        "802-1x",
        "private-key-password-flags",
        &["private-key-password"],
    ),
    (
        "802-1x",
        "phase2-private-key-password-flags",
        &["phase2-private-key-password"],
    ),
    ("802-1x", "ca-cert-password-flags", &["ca-cert-password"]),
    (
        "802-1x",
        "client-cert-password-flags",
        &["client-cert-password"],
    ),
    (
        "802-1x",
        "phase2-ca-cert-password-flags",
        &["phase2-ca-cert-password"],
    ),
    (
        "802-1x",
        "phase2-client-cert-password-flags",
        &["phase2-client-cert-password"],
    ),
];

/// A profile's flags of each secret in [`SECRET_FLAGS`].
fn secret_flags(current: &HashMap<String, Props>) -> [u32; SECRET_FLAGS.len()] {
    SECRET_FLAGS.map(|(group, flags, _)| current.get(group).map_or(0, |g| uint(g, flags)))
}

/// Puts back the old non-zero flags (`was`) of each secret a write with no secret leaves at 0:
/// NetworkManager folds its in-memory secrets into such a write and keyfiles those at flags 0.
fn keep_left_out(
    was: &[u32; SECRET_FLAGS.len()],
    settings: &mut HashMap<String, HashMap<String, Variant<'_>>>,
) {
    let carries = SECRET_FLAGS.iter().any(|(group, _, secrets)| {
        (settings.get(*group)).is_some_and(|g| secrets.iter().any(|s| g.contains_key(*s)))
    });
    if carries {
        return;
    }
    for (&was, (group, flags, _)) in was.iter().zip(SECRET_FLAGS) {
        let Some(g) = settings.get_mut(group).filter(|_| was != 0) else {
            continue;
        };
        if !matches!(g.get(flags), Some(Variant::U32(n)) if *n != 0) {
            g.insert(flags.into(), Variant::from(was));
        }
    }
}
