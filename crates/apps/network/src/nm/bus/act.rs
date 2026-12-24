use std::collections::HashSet;

use super::call::{Failure, activate, auth_failure, call_auth, call_auth_raw, clean, opath, proxy};
use super::follow::{Joining, follow};
use super::keys::flags_key;
use super::snapshot::{get_all, object, saved};
use super::wifi::{
    ap_flags, connection_for, connections_for, forgets, kept_wep_keys, key_flags, login_name,
    new_flags, new_key_mgmt, new_owner, new_uuid, other_wep_keys, radio_of, rekey, retyped_flags,
    uuid_of, wifi_settings, with_props, with_wep_keys, wpa3_gone,
};
use super::*;
use crate::rules::{KEYRING_KEY, KEYRING_SETTING, KEYRING_UUID};
use reprisebus::secrets::{Left, Secrets};
use reprisekit::tr;
use zbus::Variant;

/// A secret an update sends: its setting, key and value.
type Sent<'a> = (&'a str, &'a str, &'a str);

/// Disable and Repair only log its error, since a device already down refuses it.
async fn disconnect(conn: &Connection, device: &str) -> Result<(), Failure> {
    proxy(conn, device, DEVICE_IFACE)
        .await?
        .call_method("Disconnect", &())
        .await
        .map(|_| ())
        .map_err(clean)
}

/// With their `Connection.Active` properties.
async fn actives(conn: &Connection) -> Result<Vec<(String, Props)>, Failure> {
    let paths = proxy(conn, MANAGER_PATH, NAME)
        .await?
        .get_property::<Vec<zbus::OwnedObjectPath>>("ActiveConnections")
        .await
        .map_err(clean)?;
    let reads = paths.iter().map(|p| async move {
        let props = get_all(conn, p.as_str(), ACTIVE_IFACE).await?;
        Some((p.as_str().to_string(), props))
    });
    Ok(futures_util::future::join_all(reads)
        .await
        .into_iter()
        .flatten()
        .collect())
}

async fn deactivate(conn: &Connection, active: &str) -> Result<(), Failure> {
    proxy(conn, MANAGER_PATH, NAME)
        .await?
        .call_method("DeactivateConnection", &(opath(active)?,))
        .await
        .map(|_| ())
        .map_err(clean)
}

pub(super) fn hotspot_on<'a>(
    actives: &'a [(String, Props)],
    device: &str,
    hotspots: &HashMap<String, String>,
) -> Option<&'a str> {
    let on_device = |props: &Props| {
        props
            .get("Devices")
            .and_then(|v| Vec::<zbus::OwnedObjectPath>::try_from(v.clone()).ok())
            .is_some_and(|d| d.iter().any(|p| p.as_str() == device))
    };
    actives
        .iter()
        .find(|(_, props)| {
            on_device(props)
                && object(props, "Connection").is_some_and(|c| hotspots.contains_key(&c))
        })
        .map(|(path, _)| path.as_str())
}

/// Run `cmd`; a join, VPN or hotspot NetworkManager accepted is followed until it settles, and its
/// failure comes back on `wakes`.
pub(super) async fn command(
    conn: &Connection,
    cmd: &Cmd,
    wakes: &async_channel::Sender<Wake>,
) -> Result<Option<NmMsg>, Failure> {
    match cmd {
        Cmd::LoadVpn(conn_path) => load_vpn(conn, conn_path).await.map(|e| Some(NmMsg::Vpn(e))),
        Cmd::Connect { device, ssid, .. } => {
            let (active, asked, unsaved_key) = join_wifi(conn, cmd).await?;
            let joining = Joining::Wifi {
                ssid: ssid.clone(),
                asked,
            };
            follow(conn, active, Some(device.clone()), joining, wakes.clone());
            unsaved_key.map_or(Ok(None), Err)
        }
        Cmd::VpnUp(connection) => {
            let mut agent_asks = false;
            if let Ok(s) = settings_of(conn, connection).await {
                let wireguard =
                    (s.get("connection")).is_some_and(|c| text(c, "type") == "wireguard");
                let asked = match wireguard {
                    true if wireguard_agent_key(&s) => Asked::WireGuard {
                        unsaved: wireguard_unsaved_keys(&s),
                    },
                    false if vpn_agent_secret(&s) => Asked::Vpn,
                    _ => Asked::Nothing,
                };
                let boxes = expect(&uuid_of(&s), asked).await?;
                let dialog = boxes
                    && !wireguard
                    && (s.get("vpn")).is_some_and(|v| {
                        crate::vpnplugin::Plugins::default()
                            .find(&text(v, "service-type"))
                            .is_some_and(|p| p.auth_dialog.is_some())
                    });
                agent_asks = vpn_asked(asked, boxes, dialog);
            }
            let active = activate(conn, connection, "/", "/").await?;
            let joining = Joining::Vpn { asked: agent_asks };
            follow(conn, active, None, joining, wakes.clone());
            Ok(None)
        }
        Cmd::Hotspot { .. } => hotspot(conn, cmd, wakes).await.map(|()| None),
        Cmd::SaveWifi { .. } => {
            let note = save_wifi(conn, cmd).await?;
            Ok(save_answer(cmd, None, note))
        }
        Cmd::SaveWireGuard { conn_path, cfg, .. } => {
            let note = save_wireguard(conn, conn_path.as_deref(), cfg).await?;
            Ok(save_answer(cmd, None, note))
        }
        Cmd::SavePluginVpn { .. } => {
            let note = save_plugin_vpn(conn, cmd).await?;
            Ok(save_answer(cmd, None, note))
        }
        Cmd::LoadKeys | Cmd::RemoveKeys(_) => {
            super::keys::run(conn, cmd, wakes.clone());
            Ok(None)
        }
        cmd => act(conn, cmd).await.map(|()| None),
    }
}

/// The active connection's path, whether the key is the secret agent's to ask, and why the typed
/// key is kept nowhere but NetworkManager's memory. The connect doesn't wait on that.
pub(super) async fn join_wifi(
    conn: &Connection,
    cmd: &Cmd,
) -> Result<(String, bool, Option<Failure>), Failure> {
    let Cmd::Connect {
        device,
        ap,
        ssid,
        key,
        hidden,
        unsaved,
    } = cmd
    else {
        unreachable!("`command` joins only a Connect");
    };
    let known = connection_for(conn, device, ssid).await;
    let saved = match &known {
        Some(connection) => settings_of(conn, connection).await.ok(),
        None => None,
    };
    let sae = (saved.as_ref())
        .and_then(|s| s.get("802-11-wireless-security"))
        .is_some_and(|security| text(security, "key-mgmt") == "sae");
    if sae
        && let Some(offers) = ap_flags(conn, ap).await
        && wpa3_gone(offers)
    {
        return Err(tr!("nm-wpa3-gone", name = ssid.to_string()).into());
    }
    match connect_plan(known.as_deref(), key.as_ref()) {
        ConnectPlan::Activate(connection) => {
            let mut asked = Asked::Nothing;
            if let Some(s) = &saved {
                if s.get("802-11-wireless-security").is_some_and(agent_key) {
                    asked = Asked::Key;
                } else if s.get("802-1x").is_some_and(agent_login) {
                    asked = Asked::Password;
                }
                expect(&uuid_of(s), asked).await?;
            }
            let active = activate(conn, &connection, device, ap).await?;
            Ok((active, asked != Asked::Nothing, None))
        }
        ConnectPlan::Rekey { conn_path, key } => {
            let ap_offers = ap_flags(conn, ap).await;
            let keyring = !*unsaved && agent_keeps().await;
            // The agent's store after the update may show the keyring's prompt for an expected
            // connection only.
            if keyring && let Some(s) = &saved {
                expect(&uuid_of(s), Asked::Nothing).await?;
            }
            let since = now();
            let (uuid, held, moved, wep_index) =
                rekey(conn, &conn_path, key, ap_offers, *unsaved, keyring).await?;
            let mut kept = Kept::Keyfile;
            if moved {
                let slot = key.secret_slot(wep_index);
                kept = keyring_or_keyfile(conn, &conn_path, &uuid, slot, since).await;
            }
            let asked = match key {
                _ if !held => Asked::Nothing,
                Key::Enterprise(_) => Asked::Password,
                _ => Asked::Key,
            };
            expect(&uuid, asked).await?;
            let active = activate(conn, &conn_path, device, ap).await?;
            Ok((active, held || kept != Kept::Keyfile, kept.unsaved_key()))
        }
        ConnectPlan::Add { key } => {
            let Some(owner) = login_name(conn).await else {
                log::warn!("logind has no name for this user; the network is not saved");
                return Err(tr!("nm-no-login").into());
            };
            let secret = key.is_some_and(Key::has_secret);
            let keyring = secret && !*unsaved && agent_keeps().await;
            let flags = new_flags(*unsaved, keyring);
            log::info!("a new profile's secret takes flags {flags}");
            let key_mgmt = new_key_mgmt(conn, ap, key).await;
            let manager = proxy(conn, MANAGER_PATH, NAME).await?;
            let uuid = new_uuid()?;
            let asked = Asked::of_new(key, flags);
            expect(&uuid, asked).await?;
            let asked_at = std::time::Instant::now();
            let since = now();
            let (path, active) = call_auth::<_, (zbus::OwnedObjectPath, zbus::OwnedObjectPath)>(
                &manager,
                "AddAndActivateConnection",
                &(
                    wifi_settings(&uuid, ssid, key, key_mgmt, *hidden, Some(&owner), flags),
                    opath(device)?,
                    opath(ap)?,
                ),
            )
            .await?
            .ok_or_else(|| Failure::from(tr!("nm-no-active-connection")))?;
            if asked_at.elapsed() > EXPECT_AGAIN {
                expect(&uuid, asked).await?;
            }
            let mut kept = Kept::Keyring;
            if let Some(key) = key.filter(|_| flags == crate::rules::AGENT_OWNED) {
                let slot = key.secret_slot(0);
                kept = keyring_or_keyfile(conn, path.as_str(), &uuid, slot, since).await;
            }
            let active = active.as_str().to_string();
            let asked = secret && flags != 0 && kept != Kept::Keyfile;
            Ok((active, asked, kept.unsaved_key()))
        }
    }
}

/// Before the agent is told of the uuid again: half the time it keeps an expectation it hasn't seen
/// activate.
const EXPECT_AGAIN: std::time::Duration = std::time::Duration::from_secs(60);

/// The secret a connect leaves to the secret agent to ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Asked {
    Nothing,
    Key,
    /// An 802.1X password or private key password.
    Password,
    /// WireGuard private or preshared keys, `unsaved` of them never saved.
    WireGuard {
        unsaved: usize,
    },
    Vpn,
}

impl Asked {
    /// Only a NOT_SAVED secret is left to the agent ([`new_flags`]).
    pub(super) fn of_new(key: Option<&Key>, flags: u32) -> Asked {
        match key {
            Some(k) if flags != crate::rules::NOT_SAVED || !k.has_secret() => Asked::Nothing,
            None => Asked::Nothing,
            Some(Key::Enterprise(_)) => Asked::Password,
            Some(_) => Asked::Key,
        }
    }
}

/// Without a prompt ([`reprisebus::secrets::default_unlocked`]).
async fn keyring_unlocked() -> bool {
    match reprisebus::session() {
        Ok(conn) => reprisebus::secrets::default_unlocked(&conn).await,
        Err(e) => {
            log::info!("no session bus for the keyring: {e}");
            false
        }
    }
}

/// This session's agent runs and the keyring is unlocked. NetworkManager doesn't tell `Update`
/// whether the agent stored a secret.
async fn agent_keeps() -> bool {
    #[cfg(test)]
    if let Some((keeps, _)) = KEYRING.get() {
        return keeps;
    }
    let session = reprisebus::netagent::session(repriseapp::compositor_pid().ok());
    reprisebus::netagent::running(&session).await && keyring_unlocked().await
}

#[cfg(test)]
thread_local! {
    /// A test's answers for [`agent_keeps`] and [`kept_by_agent`].
    pub(super) static KEYRING: std::cell::Cell<Option<(bool, bool)>> =
        const { std::cell::Cell::new(None) };
    /// What [`drop_old`] leaves of each secret then.
    pub(super) static LEFT: std::cell::Cell<Left> = const { std::cell::Cell::new(Left::Nothing) };
}

/// Whether the agent asks the missing secret: one it keeps (`asked`), or any it may box (`boxes`)
/// through the plugin's auth dialog (`dialog`).
pub(super) fn vpn_asked(asked: Asked, boxes: bool, dialog: bool) -> bool {
    asked != Asked::Nothing || (boxes && dialog)
}

/// Tells the agent that `uuid` is about to connect, so the box for its key opens in this session
/// and takes the focus. Without an agent nothing waits. True when the agent may open a box in this
/// session.
async fn expect(uuid: &str, asked: Asked) -> Result<bool, Failure> {
    if uuid.is_empty() {
        return Ok(false);
    }
    let session = reprisebus::netagent::session(repriseapp::compositor_pid().ok());
    let answer = reprisebus::netagent::expect(&session, uuid).await;
    if let Err(e) = &answer {
        log::info!("no secret agent told of {uuid}: {e}");
    }
    let boxes = answer == Ok(true);
    told(answer, asked).map(|()| boxes)
}

/// Tells the secret agents the values typed (`typed`: setting, key and value), so a profile others
/// may change keeps them, and takes them back when the update fails.
pub(super) async fn typed_update<T, E>(
    uuid: &str,
    typed: &[Sent<'_>],
    update: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    if cfg!(test) || uuid.is_empty() || typed.is_empty() {
        return update.await;
    }
    let digests: Vec<String> = (typed.iter())
        .map(|(setting, key, value)| reprisebus::netagent::typed_digest(uuid, setting, key, value))
        .collect();
    if let Err(e) = reprisebus::netagent::typed(uuid, &digests).await {
        log::info!("no secret agent told of the values typed for {uuid}: {e}");
    }
    let out = update.await;
    if out.is_err()
        && let Err(e) = reprisebus::netagent::untyped(uuid, &digests).await
    {
        log::info!("the values typed for {uuid} not taken back: {e}");
    }
    out
}

/// Refused when a secret is the agent's to ask and it can open no box in this session, as
/// NetworkManager would fail it with no word, or when it asks more never-saved keys than a box
/// holds. With no agent to `answer`, another agent may ask.
pub(super) fn told(answer: Result<bool, String>, asked: Asked) -> Result<(), Failure> {
    let why = match asked {
        Asked::Nothing => return Ok(()),
        Asked::Key => wifi_secret_unasked(false),
        Asked::Password => wifi_secret_unasked(true),
        Asked::WireGuard { .. } => wireguard_key_unasked(),
        Asked::Vpn => vpn_secret_unasked(),
    };
    match (answer, asked) {
        (Ok(false), _) => Err(why.into()),
        (Ok(true), Asked::WireGuard { unsaved }) if unsaved > crate::rules::BOX_KEYS_MAX => {
            Err(wireguard_too_many_keys(unsaved).into())
        }
        _ => Ok(()),
    }
}

async fn delete(conn: &Connection, conn_path: &str) -> Result<(), Failure> {
    let p = proxy(conn, conn_path, CONNECTION_IFACE).await?;
    call_auth::<_, ()>(&p, "Delete", &()).await.map(|_| ())
}

async fn settings_of(
    conn: &Connection,
    conn_path: &str,
) -> Result<HashMap<String, Props>, Failure> {
    let p = proxy(conn, conn_path, CONNECTION_IFACE).await?;
    let reply = p.call_method("GetSettings", &()).await.map_err(clean)?;
    reply.body().deserialize().map_err(clean)
}

/// `Update2`'s flag: write the profile to disk, as `Update` does.
const UPDATE_TO_DISK: u32 = 0x1;
const VERSION_ID_MISMATCH: &str = "org.freedesktop.NetworkManager.Settings.VersionIdMismatch";

/// A note when the key is not in the keyring: it is in the keyfile of a profile that is the user's
/// alone, and for a shared one only in NetworkManager's memory.
pub(super) async fn save_wifi(conn: &Connection, cmd: &Cmd) -> Result<Option<String>, Failure> {
    once_more(|| save_wifi_once(conn, cmd)).await
}

/// Why a versioned write failed.
#[derive(Debug, PartialEq)]
pub(super) enum Write {
    Changed,
    Failed(Failure),
}

impl From<Failure> for Write {
    fn from(f: Failure) -> Write {
        Write::Failed(f)
    }
}

/// Tries `write` twice; a profile changed both times says so.
pub(super) async fn once_more<T, F: std::future::Future<Output = Result<T, Write>>>(
    mut write: impl FnMut() -> F,
) -> Result<T, Failure> {
    let out = match write().await {
        Err(Write::Changed) => {
            log::info!("the profile changed during the update; read again");
            write().await
        }
        out => out,
    };
    out.map_err(|e| match e {
        Write::Changed => tr!("nm-settings-changed").into(),
        Write::Failed(f) => f,
    })
}

async fn save_wifi_once(conn: &Connection, cmd: &Cmd) -> Result<Option<String>, Write> {
    let Cmd::SaveWifi {
        conn_path,
        autoconnect,
        remember,
        key,
        ..
    } = cmd
    else {
        unreachable!("save_wifi takes Cmd::SaveWifi");
    };
    let wep_keys = match (key, remember) {
        (Some(Key::Wep(_)), true) => kept_wep_keys(conn, conn_path).await?,
        _ => Props::new(),
    };
    let (version, current) = read_versioned(conn, conn_path).await?;
    let security = current.get("802-11-wireless-security");
    let wep = security.is_some_and(|s| text(s, "key-mgmt") == "none");
    if matches!(key, Some(Key::Wep(_))) && !wep {
        return Err(Write::Failed(tr!("nm-settings-changed").into()));
    }
    let wep_index = security.map_or(0, crate::nm::wep_index);
    let mine = own_profile(conn, &current).await;
    let kept = key_flags(&current);
    if forgets(!*remember, kept & crate::rules::NOT_SAVED == 0, mine).is_none() {
        return Err(Write::Failed(tr!("nm-remember-shared-kept").into()));
    }
    let typed = *remember && key.is_some();
    let mut flags = match typed {
        true if other_wep_keys(&wep_keys, wep_index) => kept,
        true => retyped_flags(kept, mine),
        false => kept,
    };
    let agent = || async {
        let session = reprisebus::netagent::session(repriseapp::compositor_pid().ok());
        reprisebus::netagent::running(&session).await
    };
    let mut note = None;
    if typed && flags == crate::rules::AGENT_OWNED && !agent_keeps().await {
        if !mine {
            return Err(Write::Failed(tr!("nm-key-not-kept").into()));
        }
        flags = 0;
        note = (kept != 0).then(|| tr!("nm-key-in-keyfile"));
    }
    if !*remember && kept == crate::rules::AGENT_OWNED && !agent().await {
        return Err(Write::Failed(tr!("nm-key-not-forgotten").into()));
    }
    log::info!("Properties write the key at flags {flags}");
    let uuid = uuid_of(&current);
    let offered = match key {
        Some(Key::Sae(_)) => "sae",
        Some(Key::Wep(_)) => "none",
        _ => "wpa-psk",
    };
    let current = match typed {
        true => with_wep_keys(current, wep_keys),
        false => current,
    };
    let settings = with_props(
        current,
        *autoconnect,
        *remember,
        key.as_ref(),
        offered,
        flags,
    );
    let told: Vec<_> = key
        .as_ref()
        .filter(|_| typed)
        .map(|k| k.secret_slot(wep_index))
        .into_iter()
        .collect();
    let since = now();
    typed_update(&uuid, &told, update_at(conn, conn_path, settings, version)).await?;
    let to_agent = typed && flags == crate::rules::AGENT_OWNED;
    if let Some(key) = key.as_ref().filter(|_| to_agent) {
        let slot = key.secret_slot(wep_index);
        let kept = keyring_or_keyfile(conn, conn_path, &uuid, slot, since).await;
        note = kept.note(|old| tr!("nm-wifi-key-unkept", old = old));
    }
    Ok(note)
}

/// Profile `conn_path`'s `VersionId` (None when NetworkManager gives none) and its settings, read
/// in that order for [`update_at`].
pub(super) async fn read_versioned(
    conn: &Connection,
    conn_path: &str,
) -> Result<(Option<u64>, HashMap<String, Props>), Failure> {
    let version = get_all(conn, conn_path, CONNECTION_IFACE)
        .await
        .and_then(|p| {
            p.get("VersionId")
                .and_then(|v| u64::try_from(v.clone()).ok())
        });
    Ok((version, settings_of(conn, conn_path).await?))
}

/// A change since [`read_versioned`] is refused as [`Write::Changed`].
pub(super) async fn update_at(
    conn: &Connection,
    conn_path: &str,
    settings: HashMap<String, HashMap<String, Variant<'_>>>,
    version: Option<u64>,
) -> Result<(), Write> {
    let p = proxy(conn, conn_path, CONNECTION_IFACE).await?;
    let args: HashMap<&str, Variant<'_>> = version
        .map(|v| ("version-id", Variant::from(v)))
        .into_iter()
        .collect();
    let body = (settings, UPDATE_TO_DISK, args);
    match call_auth_raw::<_, HashMap<String, zbus::OwnedVariant>>(&p, "Update2", &body).await {
        Err(e)
            if reprisebus::error::name(&e).is_some_and(|n| n.as_str() == VERSION_ID_MISMATCH) =>
        {
            Err(Write::Changed)
        }
        Err(e) => Err(auth_failure(e, reprisebus::polkit::dismissed).into()),
        Ok(_) => Ok(()),
    }
}

/// Also reapplied to `device`, so the address changes without a reconnect. A device that will not
/// reapply (not connected, or running another profile) takes it at its next connect.
pub(super) async fn save_ip4(
    conn: &Connection,
    device: &str,
    conn_path: &str,
    ip4: &crate::nm::ProfileIp4,
) -> Result<(), Failure> {
    once_more(|| async {
        let (version, current) = read_versioned(conn, conn_path).await?;
        update_at(conn, conn_path, crate::nm::with_ip4(current, ip4), version).await
    })
    .await?;
    let reapplied = async {
        let p = proxy(conn, device, DEVICE_IFACE).await?;
        let none: HashMap<String, HashMap<String, Variant<'_>>> = HashMap::new();
        call_auth::<_, ()>(&p, "Reapply", &(none, 0u64, 0u32)).await
    };
    if let Err(e) = reapplied.await {
        log::info!("{device} did not reapply {conn_path}: {e:?}");
    }
    Ok(())
}

/// WireGuard keys come from `GetSecrets`, which may prompt; refused, the key fields are empty.
/// OpenVPN's secrets are read without a prompt.
async fn load_vpn(conn: &Connection, conn_path: &str) -> Result<VpnEdit, Failure> {
    let settings = settings_of(conn, conn_path).await?;
    let kind = settings
        .get("connection")
        .map(|c| text(c, "type"))
        .unwrap_or_default();
    if kind != "wireguard" {
        let mut edit = plugin_vpn(conn_path, &settings);
        if let VpnEdit::Plugin { kind, held, .. } = &mut edit
            && kind == "openvpn"
        {
            *held = held_secrets(conn, conn_path).await;
        }
        return Ok(edit);
    }
    let secrets = async {
        let p = proxy(conn, conn_path, CONNECTION_IFACE).await?;
        call_auth::<_, HashMap<String, Props>>(&p, "GetSecrets", &("wireguard",))
            .await?
            .ok_or_else(|| Failure::from("no secrets in the reply"))
    }
    .await;
    let secrets = secrets
        .inspect_err(|e| log::warn!("the keys of {conn_path} are not readable: {e}"))
        .ok();
    Ok(VpnEdit::WireGuard {
        conn_path: conn_path.to_string(),
        cfg: Box::new(crate::wg::from_settings(&settings, secrets.as_ref())),
    })
}

/// Asked without an admin prompt: `None` when NetworkManager gives them only to an admin.
async fn held_secrets(conn: &Connection, conn_path: &str) -> Option<Vec<String>> {
    let all = async {
        let p = proxy(conn, conn_path, CONNECTION_IFACE).await?;
        p.call::<_, _, HashMap<String, Props>>("GetSecrets", &("vpn",))
            .await
            .map_err(clean)
    }
    .await
    .inspect_err(|e| log::info!("the secrets of {conn_path} are not readable: {e}"))
    .ok()?;
    let mut names: Vec<String> = (vpn_secrets_of(&all).into_iter())
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, _)| k)
        .collect();
    names.sort();
    Some(names)
}

fn vpn_secrets_of(all: &HashMap<String, Props>) -> HashMap<String, String> {
    all.get("vpn")
        .and_then(|v| v.get("secrets"))
        .and_then(|s| HashMap::<String, String>::try_from(s.clone()).ok())
        .unwrap_or_default()
}

/// May prompt. A changed secret goes back to `Update` with these, so the others stay as they were.
/// NoSecrets refuses: NetworkManager answers it also for a profile that keeps a secret itself.
async fn vpn_secrets(
    conn: &Connection,
    conn_path: &str,
) -> Result<HashMap<String, String>, Failure> {
    let p = proxy(conn, conn_path, CONNECTION_IFACE).await?;
    match call_auth_raw::<_, HashMap<String, Props>>(&p, "GetSecrets", &("vpn",)).await {
        Err(e) if reprisebus::error::name(&e).is_some_and(|n| n.ends_with(".NoSecrets")) => {
            log::warn!("the secrets of {conn_path} are not readable: {e}");
            Err(tr!("nm-vpn-secrets-unread").into())
        }
        Err(e) => Err(auth_failure(e, reprisebus::polkit::dismissed)),
        Ok(all) => Ok(vpn_secrets_of(&all.unwrap_or_default())),
    }
}

fn hotspot_slot(psk: &str) -> Sent<'_> {
    ("802-11-wireless-security", "psk", psk)
}

/// `flags` is 0 for a passphrase in the profile, AGENT_OWNED for the keyring.
pub(super) fn hotspot_settings(
    ssid: &str,
    psk: &str,
    wpa3: bool,
    band: Band,
    owner: Option<&str>,
    flags: u32,
) -> crate::wg::Settings {
    let mut connection: HashMap<String, Variant<'static>> = HashMap::from([
        ("id".to_string(), Variant::from("Hotspot")),
        ("type".to_string(), Variant::from("802-11-wireless")),
        ("autoconnect".to_string(), Variant::from(false)),
    ]);
    if let Some(owner) = owner {
        connection.insert(
            "permissions".to_string(),
            Variant::from(vec![format!("user:{owner}")]),
        );
    }
    let mut wireless: HashMap<String, Variant<'static>> = HashMap::from([
        ("ssid".to_string(), Variant::from(ssid.as_bytes().to_vec())),
        ("mode".to_string(), Variant::from("ap")),
    ]);
    match band {
        Band::Auto => {}
        Band::Bg => {
            wireless.insert("band".into(), Variant::from("bg"));
        }
        Band::A => {
            wireless.insert("band".into(), Variant::from("a"));
        }
    }
    let security: HashMap<String, Variant<'static>> = HashMap::from([
        (
            "key-mgmt".to_string(),
            Variant::from(if wpa3 { "sae" } else { "wpa-psk" }),
        ),
        ("proto".to_string(), Variant::from(vec!["rsn".to_string()])),
        (
            "pairwise".to_string(),
            Variant::from(vec!["ccmp".to_string()]),
        ),
        ("group".to_string(), Variant::from(vec!["ccmp".to_string()])),
        ("psk".to_string(), Variant::from(psk.to_string())),
        ("psk-flags".to_string(), Variant::from(flags)),
    ]);
    HashMap::from([
        ("connection".to_string(), connection),
        ("802-11-wireless".to_string(), wireless),
        ("802-11-wireless-security".to_string(), security),
        (
            "ipv4".to_string(),
            HashMap::from([("method".to_string(), Variant::from("shared"))]),
        ),
        (
            "ipv6".to_string(),
            HashMap::from([("method".to_string(), Variant::from("ignore"))]),
        ),
    ])
}

pub(super) fn import_error(stderr: &str) -> String {
    let line = stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map_or_else(|| tr!("nm-import-failed"), str::to_string);
    line.strip_prefix("Error: ").unwrap_or(&line).to_string()
}

/// Importers live in libnm and each VPN plugin's editor library, not on the bus. Runs on its own
/// thread, so the bus executor never waits. The uuid is the added profile's ([`added_uuid`]).
async fn nmcli_import(path: &std::path::Path, kind: &str) -> Result<Option<String>, Failure> {
    let (tx, rx) = async_channel::bounded(1);
    let (path, kind) = (path.to_path_buf(), kind.to_string());
    std::thread::Builder::new()
        .name("reprise-network-import".into())
        .spawn(move || {
            let out = std::process::Command::new("nmcli")
                .args(["connection", "import", "type", &kind, "file"])
                .arg(&path)
                .output();
            let _ = tx.send_blocking(match out {
                Ok(o) if o.status.success() => Ok(added_uuid(&String::from_utf8_lossy(&o.stdout))),
                Ok(o) => Err(import_error(&String::from_utf8_lossy(&o.stderr))),
                Err(e) => Err(tr!("nm-nmcli-failed", why = e.to_string())),
            });
        })
        .map_err(|e| e.to_string())?;
    Ok(rx.recv().await.map_err(|e| e.to_string())??)
}

/// The last uuid in nmcli's output, as the profile's name comes first and the line is translated.
pub(super) fn added_uuid(stdout: &str) -> Option<String> {
    let uuid = |w: &&str| {
        w.len() == 36
            && w.char_indices().all(|(i, c)| match i {
                8 | 13 | 18 | 23 => c == '-',
                _ => c.is_ascii_hexdigit(),
            })
    };
    (stdout.rsplit(|c: char| !c.is_ascii_hexdigit() && c != '-'))
        .find(uuid)
        .map(str::to_string)
}

/// NetworkManager never reuses a path, so a profile listed before an import can't be the one it
/// added.
async fn listed(conn: &Connection) -> Result<HashSet<String>, Failure> {
    let p = proxy(conn, SETTINGS_PATH, SETTINGS_IFACE).await?;
    let reply = p.call_method("ListConnections", &()).await.map_err(clean)?;
    let paths: Vec<zbus::OwnedObjectPath> = reply.body().deserialize().map_err(clean)?;
    Ok(paths.iter().map(|p| p.as_str().to_string()).collect())
}

/// The profile isn't among the paths `before` the import; deleted when it can't be limited.
pub(super) async fn claim_import(
    conn: &Connection,
    before: &HashSet<String>,
    uuid: Option<&str>,
    kind: &str,
    owner: &str,
) -> Result<(), Failure> {
    let Some(uuid) = uuid else {
        log::warn!("nmcli names no imported profile; it stays system-wide");
        return Err(tr!("nm-import-no-uuid").into());
    };
    let path = (by_uuid(conn, uuid).await.ok()).filter(|p| !before.contains(p));
    let picked = match path {
        Some(path) => match settings_of(conn, &path).await {
            Ok(s) if import_of(&s, kind) => Some((path, s)),
            _ => None,
        },
        None => None,
    };
    let Some((path, current)) = picked else {
        log::warn!("{uuid} is no VPN the import added; it stays system-wide");
        return Err(tr!("nm-import-unknown").into());
    };
    let name = (current.get("connection"))
        .and_then(|c| c.get("id"))
        .and_then(|v| String::try_from(v.clone()).ok())
        .unwrap_or_default();
    let Err(e) = own(conn, &path, current, owner).await else {
        return Ok(());
    };
    log::warn!("the imported {path} isn't limited to {owner} ({e:?}); deleting it");
    if let Err(e) = delete(conn, &path).await {
        log::warn!("the imported {path} stays: {e:?}");
        return Err(tr!("nm-import-shared", name = name).into());
    }
    Err(tr!("nm-import-not-own").into())
}

async fn by_uuid(conn: &Connection, uuid: &str) -> Result<String, Failure> {
    let p = proxy(conn, SETTINGS_PATH, SETTINGS_IFACE).await?;
    let reply = (p.call_method("GetConnectionByUuid", &(uuid,)).await).map_err(clean)?;
    let path: zbus::OwnedObjectPath = reply.body().deserialize().map_err(clean)?;
    Ok(path.as_str().to_string())
}

/// A VPN profile of the plugin, shared with every user. Anything else isn't the import's to limit
/// or delete.
pub(super) fn import_of(settings: &HashMap<String, Props>, kind: &str) -> bool {
    let read = |group: &str, key: &str| settings.get(group).and_then(|g| g.get(key)).cloned();
    let text = |group, key| read(group, key).and_then(|v| String::try_from(v).ok());
    let shared = read("connection", "permissions")
        .and_then(|v| Vec::<String>::try_from(v).ok())
        .is_none_or(|p| p.is_empty());
    let service = text("vpn", "service-type").unwrap_or_default();
    text("connection", "type").as_deref() == Some("vpn")
        && service.rsplit('.').next() == Some(kind)
        && shared
}

/// The one Create Hotspot rewrites. One shared with other users keeps its settings and flags, and a
/// new one is made instead, as for one bound to another radio.
pub(super) fn own_hotspot(
    saved: &[(String, HashMap<String, Props>)],
    me: Option<&str>,
    radio: &Radio,
) -> Option<String> {
    let me = me?;
    let hotspots = hotspot_profiles(saved);
    (saved.iter())
        .filter(|(path, s)| hotspots.contains_key(path) && owned(s, me) && bound_here(s, radio))
        .map(|(path, _)| path.clone())
        .min()
}

async fn hotspot(
    conn: &Connection,
    cmd: &Cmd,
    wakes: &async_channel::Sender<Wake>,
) -> Result<(), Failure> {
    let Cmd::Hotspot {
        device,
        ssid,
        psk,
        wpa3,
        band,
    } = cmd
    else {
        unreachable!("`command` starts only a Hotspot");
    };
    let followed = |active: String| {
        let joining = Joining::Hotspot { ssid: ssid.clone() };
        follow(conn, active, Some(device.clone()), joining, wakes.clone());
    };
    let (me, saved, radio) =
        futures_util::join!(login_name(conn), saved(conn), radio_of(conn, device));
    if let Some(path) = own_hotspot(&saved, me.as_deref(), &radio) {
        let current = settings_of(conn, &path).await?;
        let mine = me.as_deref().is_some_and(|me| owned(&current, me));
        if !mine {
            return Err(tr!("nm-settings-changed").into());
        }
        let flags = new_flags(false, agent_keeps().await);
        let uuid = uuid_of(&current);
        let fresh = hotspot_settings(ssid, psk, *wpa3, *band, None, flags);
        let since = now();
        update(conn, &path, merge_groups(current, fresh)).await?;
        let mut kept = Kept::Keyfile;
        if flags == crate::rules::AGENT_OWNED {
            kept = keyring_or_keyfile(conn, &path, &uuid, hotspot_slot(psk), since).await;
        }
        followed(activate(conn, &path, device, "/").await?);
        return kept.unsaved_key().map_or(Ok(()), Err);
    }
    let owner = new_owner(conn).await?;
    let flags = new_flags(false, agent_keeps().await);
    let fresh = hotspot_settings(ssid, psk, *wpa3, *band, Some(&owner), flags);
    let manager = proxy(conn, MANAGER_PATH, NAME).await?;
    let since = now();
    let (path, active) = call_auth::<_, (zbus::OwnedObjectPath, zbus::OwnedObjectPath)>(
        &manager,
        "AddAndActivateConnection",
        &(fresh, opath(device)?, opath("/")?),
    )
    .await?
    .ok_or_else(|| Failure::from(tr!("nm-no-active-connection")))?;
    // Before the wait for the keyring: the start can fail during it.
    followed(active.as_str().to_string());
    if flags == crate::rules::AGENT_OWNED {
        let uuid = uuid_of(&settings_of(conn, path.as_str()).await?);
        let kept = keyring_or_keyfile(conn, path.as_str(), &uuid, hotspot_slot(psk), since).await;
        return kept.unsaved_key().map_or(Ok(()), Err);
    }
    Ok(())
}

async fn own(
    conn: &Connection,
    path: &str,
    current: HashMap<String, Props>,
    owner: &str,
) -> Result<(), Failure> {
    let mut fresh = owned_to_values(current);
    fresh.entry("connection".into()).or_default().insert(
        "permissions".into(),
        Variant::from(vec![format!("user:{owner}")]),
    );
    update(conn, path, fresh).await
}

/// Unix seconds, the unit of a keyring item's `Modified`.
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// How long the agent's SaveSecrets may take to land in the keyring after an update.
const KEPT_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

async fn keyring() -> Option<Secrets> {
    let session = reprisebus::session().ok()?;
    (Secrets::connect(session).await)
        .inspect_err(|e| log::info!("no Secret Service: {e}"))
        .ok()
}

fn item_of<'a>(uuid: &'a str, (setting, key, _): Sent<'a>) -> HashMap<&'a str, &'a str> {
    HashMap::from([
        (KEYRING_UUID, uuid),
        (KEYRING_SETTING, setting),
        (KEYRING_KEY, key),
    ])
}

/// The keyring is searched as NetworkManager doesn't tell whether the agent stored the secret.
async fn kept_by_agent(uuid: &str, sent: Sent<'_>, since: u64) -> bool {
    #[cfg(test)]
    if let Some((_, kept)) = KEYRING.get() {
        return kept;
    }
    let Some(secrets) = keyring().await else {
        return false;
    };
    let item = item_of(uuid, sent);
    let kept = secrets.holds(&item, sent.2, since, KEPT_WAIT).await;
    secrets.close().await;
    kept
}

/// Where a secret written AGENT_OWNED ended up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kept {
    Keyring,
    Keyfile,
    /// The next connect asks for it.
    Nowhere,
    /// Nowhere, and the next connect may use the one the keyring held before.
    Old,
}

impl Kept {
    /// What a save says of it; None for the keyring. `unkept` takes the message's `$old`.
    fn note(self, unkept: impl FnOnce(&'static str) -> String) -> Option<String> {
        match self {
            Kept::Keyring => None,
            Kept::Keyfile => Some(tr!("nm-key-in-keyfile")),
            Kept::Nowhere => Some(unkept("gone")),
            Kept::Old => Some(unkept("stays")),
        }
    }

    fn unsaved_key(self) -> Option<Failure> {
        let why = self.note(|old| tr!("nm-key-unkept", old = old))?;
        (self != Kept::Keyfile).then(|| why.into())
    }
}

/// Puts the `unkept` secrets, which the agent did not keep, back at flags 0 while the profile is
/// still this user's alone. Tried twice, as the write before it just went through.
async fn into_keyfile(
    conn: &Connection,
    path: &str,
    uuid: &str,
    unkept: &[Sent<'_>],
    fresh: impl Fn(HashMap<String, Props>) -> crate::wg::Settings,
) -> Kept {
    let names: Vec<String> = (unkept.iter())
        .map(|(setting, key, _)| format!("{setting}/{key}"))
        .collect();
    let what = names.join(", ");
    log::warn!("{what} isn't in the keyring; it goes back to the profile");
    let write = || {
        once_more(|| async {
            let (version, current) = read_versioned(conn, path).await?;
            if !own_profile(conn, &current).await {
                log::warn!("{path} isn't this user's alone; it keeps {what} at flags 1");
                return Ok(false);
            }
            update_at(conn, path, fresh(current), version)
                .await
                .map(|()| true)
        })
    };
    let written = match write().await {
        Err(e) => {
            log::info!("{what} of {path} isn't back in the profile ({e:?}); again");
            write().await
        }
        written => written,
    };
    match written {
        Ok(true) => Kept::Keyfile,
        Ok(false) => drop_old(uuid, unkept).await,
        Err(e) => {
            log::error!("{path} keeps {what} at flags 1 with no keyring item ({e:?})");
            drop_old(uuid, unkept).await
        }
    }
}

/// Deletes what the keyring holds in the place of the `unkept` secrets: NetworkManager takes one at
/// flags 1 from the agent at each connect, so an old one would go on being used.
async fn drop_old(uuid: &str, unkept: &[Sent<'_>]) -> Kept {
    let left = left_of(uuid, unkept).await;
    log::info!("{uuid}: the keyring is left with {left:?}");
    if left.contains(&Left::Other) {
        Kept::Old
    } else if left.contains(&Left::Nothing) {
        Kept::Nowhere
    } else {
        Kept::Keyring
    }
}

/// The old private key of a WireGuard connection is not touched: the new one is only on the sheet,
/// as dots, and without both the peers have to be set up again.
async fn left_of(uuid: &str, unkept: &[Sent<'_>]) -> Vec<Left> {
    let (private, others): (Vec<Sent<'_>>, Vec<_>) = unkept.iter().copied().partition(private_key);
    let mut left = vec![Left::Other; private.len()];
    #[cfg(test)]
    if KEYRING.get().is_some() {
        left.resize(unkept.len(), LEFT.get());
        return left;
    }
    if others.is_empty() {
        return left;
    }
    let Some(secrets) = keyring().await else {
        return vec![Left::Other];
    };
    let drops = (others.iter())
        .map(|sent| async { secrets.drop_others(&item_of(uuid, *sent), sent.2).await });
    left.extend(futures_util::future::join_all(drops).await);
    secrets.close().await;
    left
}

fn private_key((setting, key, _): &Sent<'_>) -> bool {
    (*setting, *key) == ("wireguard", "private-key")
}

/// With the secret's flags at 0 ([`into_keyfile`]).
pub(super) fn back_in_profile(
    current: HashMap<String, Props>,
    (setting, key, value): Sent<'_>,
) -> crate::wg::Settings {
    let mut fresh = owned_to_values(current);
    let group = fresh.entry(setting.into()).or_default();
    group.insert(key.into(), Variant::from(value.to_string()));
    group.insert(flags_key(setting, key), Variant::from(0u32));
    fresh
}

/// For a secret written AGENT_OWNED by a write begun at `since` ([`now`]): one the keyring does not
/// have goes back into the profile.
async fn keyring_or_keyfile(
    conn: &Connection,
    path: &str,
    uuid: &str,
    sent: Sent<'_>,
    since: u64,
) -> Kept {
    if kept_by_agent(uuid, sent, since).await {
        return Kept::Keyring;
    }
    into_keyfile(conn, path, uuid, &[sent], |c| back_in_profile(c, sent)).await
}

/// Those of `sent` that go to the `agent` and are not in the keyring ([`kept_by_agent`]).
async fn unkept<'a>(
    uuid: &str,
    sent: Vec<Sent<'a>>,
    agent: &[impl AsRef<str>],
    since: u64,
) -> Vec<Sent<'a>> {
    let to_agent = |(_, key, _): &Sent<'a>| agent.iter().any(|a| a.as_ref() == *key);
    let sent: Vec<_> = sent.into_iter().filter(to_agent).collect();
    let kept = (sent.iter()).map(|s| kept_by_agent(uuid, *s, since));
    let kept = futures_util::future::join_all(kept).await;
    (sent.into_iter().zip(kept))
        .filter(|(_, kept)| !kept)
        .map(|(s, _)| s)
        .collect()
}

/// Whether the profile `current` is this user's alone.
async fn own_profile(conn: &Connection, current: &HashMap<String, Props>) -> bool {
    (login_name(conn).await).is_some_and(|me| owned(current, &me))
}

/// True when the `typed` secrets go into the profile at flags 0, as no agent can keep them and the
/// profile is the user's alone (`mine`); refused for another profile.
async fn in_profile_instead(typed: bool, mine: bool) -> Result<bool, Failure> {
    match typed && !agent_keeps().await {
        false => Ok(false),
        true if mine => Ok(true),
        true => Err(tr!("nm-vpn-secret-not-kept").into()),
    }
}

/// A note as in [`save_wifi`]. The write back sends every secret the save did: an update carrying
/// any secret drops each held one it leaves out.
pub(super) async fn save_wireguard(
    conn: &Connection,
    conn_path: Option<&str>,
    cfg: &crate::wg::Config,
) -> Result<Option<String>, Failure> {
    let Some(path) = conn_path else {
        let owner = new_owner(conn).await?;
        add_connection(conn, crate::wg::settings(cfg, Some(&owner))).await?;
        return Ok(None);
    };
    let keys = crate::wg::agent_keys(cfg);
    let current = settings_of(conn, path).await?;
    let uuid = uuid_of(&current);
    let mine = !keys.is_empty() && own_profile(conn, &current).await;
    let mut cfg = cfg.clone();
    let mut note = None;
    if in_profile_instead(!keys.is_empty(), mine).await? {
        cfg = crate::wg::in_profile(cfg, &keys);
        note = Some(tr!("nm-key-in-keyfile"));
    }
    let fresh = |current, cfg: &crate::wg::Config| {
        crate::wg::merge(current, crate::wg::settings(cfg, None))
    };
    let typed = crate::wg::typed_keys(&cfg);
    let sent: Vec<Sent<'_>> = (typed.iter())
        .map(|(s, k, v)| (*s, k.as_str(), *v))
        .collect();
    let since = now();
    typed_update(&uuid, &sent, update(conn, path, fresh(current, &cfg))).await?;
    let unkept = unkept(&uuid, sent, &crate::wg::agent_keys(&cfg), since).await;
    if unkept.is_empty() {
        return Ok(note);
    }
    let names: Vec<String> = unkept.iter().map(|(_, k, _)| k.to_string()).collect();
    let back = crate::wg::in_profile(cfg.clone(), &names);
    let kept = into_keyfile(conn, path, &uuid, &unkept, |c| fresh(c, &back)).await;
    // An error keeps the sheet, and the new key on it.
    if kept == Kept::Old && unkept.iter().any(private_key) {
        return Err(tr!("nm-private-key-unkept").into());
    }
    Ok(kept.note(|old| tr!("nm-vpn-secret-unkept", old = old)))
}

/// Its secrets and its note follow [`save_wireguard`].
pub(super) async fn save_plugin_vpn(
    conn: &Connection,
    cmd: &Cmd,
) -> Result<Option<String>, Failure> {
    let Cmd::SavePluginVpn {
        conn_path,
        name,
        data,
        secrets,
        ..
    } = cmd
    else {
        unreachable!("save_plugin_vpn takes Cmd::SavePluginVpn");
    };
    let current = settings_of(conn, conn_path).await?;
    let uuid = uuid_of(&current);
    let typed: Vec<&str> = secrets.iter().map(|(k, _)| k.as_str()).collect();
    let keys = crate::nm::vpn_agent_keys(data, &typed);
    let mine = !keys.is_empty() && own_profile(conn, &current).await;
    let mut data = data.clone();
    let mut note = None;
    if in_profile_instead(!keys.is_empty(), mine).await? {
        data = crate::nm::vpn_in_profile(data, &keys);
        note = Some(tr!("nm-key-in-keyfile"));
    }
    let sent: Vec<Sent<'_>> = (secrets.iter())
        .map(|(k, v)| ("vpn", k.as_str(), &**v))
        .collect();
    let all = if secrets.is_empty() {
        HashMap::new()
    } else {
        let mut all = vpn_secrets(conn, conn_path).await?;
        all.extend(secrets.iter().map(|(k, v)| (k.clone(), v.to_string())));
        all
    };
    let fresh = |current, data: &[(String, String)]| {
        plugin_update(current, name, data, &typed, all.clone())
    };
    let since = now();
    typed_update(&uuid, &sent, update(conn, conn_path, fresh(current, &data))).await?;
    let agent = crate::nm::vpn_agent_keys(&data, &typed);
    let unkept = unkept(&uuid, sent, &agent, since).await;
    if unkept.is_empty() {
        return Ok(note);
    }
    let names: Vec<&str> = unkept.iter().map(|(_, k, _)| *k).collect();
    let data = crate::nm::vpn_in_profile(data, &names);
    let kept = into_keyfile(conn, conn_path, &uuid, &unkept, |c| fresh(c, &data)).await;
    Ok(kept.note(|old| tr!("nm-vpn-secret-unkept", old = old)))
}

async fn add_connection(conn: &Connection, settings: crate::wg::Settings) -> Result<(), Failure> {
    let p = proxy(conn, SETTINGS_PATH, SETTINGS_IFACE).await?;
    call_auth::<_, zbus::OwnedObjectPath>(&p, "AddConnection", &(settings,))
        .await
        .map(|_| ())
}

pub(super) async fn update(
    conn: &Connection,
    conn_path: &str,
    settings: crate::wg::Settings,
) -> Result<(), Failure> {
    let p = proxy(conn, conn_path, CONNECTION_IFACE).await?;
    call_auth::<_, ()>(&p, "Update", &(settings,))
        .await
        .map(|_| ())
}

pub(super) async fn act(conn: &Connection, cmd: &Cmd) -> Result<(), Failure> {
    match cmd {
        Cmd::Disconnect(device) => disconnect(conn, device).await,
        Cmd::Disable(device) => {
            if let Err(e) = disconnect(conn, device).await {
                log::debug!("disconnecting {device} before disabling it: {e}");
            }
            proxy(conn, device, DEVICE_IFACE)
                .await?
                .set_property("Managed", false)
                .await
                .map_err(clean)
        }
        Cmd::Enable(device) => proxy(conn, device, DEVICE_IFACE)
            .await?
            .set_property("Managed", true)
            .await
            .map_err(clean),
        Cmd::Repair(device) => {
            if let Err(e) = disconnect(conn, device).await {
                log::debug!("disconnecting {device} before repairing it: {e}");
            }
            // NetworkManager picks the profile, so no agent expects it: a box for its key opens
            // untagged.
            activate(conn, "/", device, "/").await.map(|_| ())
        }
        Cmd::VpnDown(connection) => {
            let actives = actives(conn).await?;
            // A profile coming up again while its last activation goes down has two: end every
            // one that is activating or activated.
            let live: Vec<&String> = (actives.iter())
                .filter(|(_, props)| {
                    object(props, "Connection").as_deref() == Some(connection.as_str())
                        && uint(props, "State") < 3
                })
                .map(|(active, _)| active)
                .collect();
            if live.is_empty() {
                return Err(tr!("nm-not-active").into());
            }
            let mut first = Ok(());
            for active in live {
                let done = deactivate(conn, active).await;
                if first.is_ok() {
                    first = done;
                }
            }
            first
        }
        Cmd::StopHotspot(device) => {
            let (actives, saved) = futures_util::join!(actives(conn), saved(conn));
            match hotspot_on(&actives?, device, &hotspot_profiles(&saved)) {
                Some(active) => deactivate(conn, active).await,
                None => Err(tr!("nm-hotspot-not-running").into()),
            }
        }
        Cmd::SaveIp4 {
            device,
            conn_path,
            ip4,
        } => save_ip4(conn, device, conn_path, ip4).await,
        Cmd::RenameProfile {
            conn_path, name, ..
        } => {
            let current = settings_of(conn, conn_path).await?;
            update(conn, conn_path, renamed(current, name)).await
        }
        Cmd::DeleteVpn(conn_path) => delete(conn, conn_path).await,
        Cmd::Forget { device, ssid } => {
            for conn_path in connections_for(conn, device, ssid).await {
                delete(conn, &conn_path).await?;
            }
            Ok(())
        }
        Cmd::Import { path, kinds } => {
            let owner = new_owner(conn).await?;
            let before = listed(conn).await?;
            let mut imported = Err(tr!("nm-no-vpn-plugin").into());
            for kind in kinds {
                imported = nmcli_import(path, kind).await.map(|uuid| (kind, uuid));
                if imported.is_ok() {
                    break;
                }
            }
            let (kind, uuid) = imported?;
            claim_import(conn, &before, uuid.as_deref(), kind, &owner).await
        }
        Cmd::Rescan(device) | Cmd::Scan(device) => {
            let empty: HashMap<&str, Variant<'_>> = HashMap::new();
            proxy(conn, device, WIRELESS_IFACE)
                .await?
                .call_method("RequestScan", &(empty,))
                .await
                .map(|_| ())
                .map_err(clean)
        }
        Cmd::LoadVpn(_)
        | Cmd::Connect { .. }
        | Cmd::VpnUp(_)
        | Cmd::Hotspot { .. }
        | Cmd::SaveWifi { .. }
        | Cmd::SaveWireGuard { .. }
        | Cmd::SavePluginVpn { .. }
        | Cmd::LoadKeys
        | Cmd::RemoveKeys(_) => {
            unreachable!("`command` answers {} itself", cmd.name())
        }
        Cmd::Airplane(on) => reprisebus::airplane::set(conn, *on)
            .await
            .map_err(Failure::from),
        Cmd::Quit | Cmd::Refresh => unreachable!("`commands` turns {} into a wake", cmd.name()),
    }
}
