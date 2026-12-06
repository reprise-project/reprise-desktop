//! Saved Network Keys on the bus: the networks whose keys reprise-netagent keeps in this user's
//! keyring, read from the items' attributes alone, and Remove. On a profile that is this user's
//! alone, Remove first sets each kept key's flags from AGENT_OWNED to NOT_SAVED, so a refused
//! update leaves the keyring as it was; on one shared with others the flags are theirs too and
//! stay. It then deletes the profile's items, and counts it done once a search finds none left.
//! Each runs on a task of its own, as the keyring's unlock prompt waits on the person.

use std::collections::HashMap;
use std::pin::pin;

use reprisebus::secrets::{self, Item, Secrets, Until};
use zbus::Variant;

use super::act::{once_more, read_versioned, update_at};
use super::call::Failure;
use super::*;
use crate::rules::{
    AGENT_OWNED, KEYRING_KEY, KEYRING_SCHEMA, KEYRING_SETTING, KEYRING_UUID, KEYRING_XDG_SCHEMA,
    NOT_SAVED,
};

/// A kept secret's setting and key, as its item names them.
type Slot = (String, String);

/// [`Cmd::LoadKeys`] and [`Cmd::RemoveKeys`] on a task beside the command queue, answered by a
/// [`NmMsg::Keys`] on `wakes`.
pub(super) fn run(conn: &Connection, cmd: &Cmd, wakes: async_channel::Sender<Wake>) {
    let (conn, cmd) = (conn.clone(), cmd.clone());
    zruntime::spawn(async move {
        let why = match &cmd {
            Cmd::RemoveKeys(uuid) => match remove(&conn, uuid).await {
                Ok(()) => None,
                Err(Failure::Dismissed) => Some(String::new()),
                Err(Failure::Text(why)) => {
                    log::warn!("removing the keys of {uuid}: {why}");
                    Some(why)
                }
            },
            _ => None,
        };
        let list = kept(&conn).await;
        let reply = Some(Box::new(NmMsg::Keys { list, why }));
        let _ = wakes
            .send(Wake::Ran {
                device: None,
                error: None,
                reply,
            })
            .await;
    })
    .detach();
}

/// A session with this user's Secret Service.
async fn open() -> Result<Secrets, KeysWhy> {
    let session = reprisebus::session().map_err(|e| {
        log::info!("no session bus for the keyring: {e}");
        KeysWhy::NoKeyring
    })?;
    Secrets::connect(session).await.map_err(|e| {
        log::info!("no Secret Service: {e}");
        KeysWhy::NoKeyring
    })
}

/// The unlocked items `query` finds, and whether any stayed locked. When every one is locked the
/// keyring is unlocked first: through reprise-netagent, whose prompt takes the keyboard, or
/// through a prompt of this program's when the session has no agent. [`KeysWhy::Locked`] when
/// they all stay locked.
async fn search(s: &Secrets, query: &HashMap<&str, &str>) -> Result<(Vec<Item>, bool), KeysWhy> {
    let failed = |e: secrets::Error| match e {
        secrets::Error::Bus(e) => KeysWhy::Failed(e.to_string()),
        _ => KeysWhy::Locked,
    };
    let mut items = s.search(query, None).await.map_err(failed)?;
    if !items.is_empty() && items.iter().all(|i| i.locked) {
        let session = reprisebus::netagent::session(repriseapp::compositor_pid().ok());
        let until: Until<'_> = pin!(secrets::prompt_wait());
        items = match reprisebus::netagent::unlock_keyring(&session).await {
            Ok(None) => {
                log::info!("no agent to unlock the keyring; asking here");
                s.search(query, Some(until)).await
            }
            Ok(Some(_)) => s.search(query, None).await,
            Err(e) => {
                log::info!("the agent did not unlock the keyring: {e}");
                s.search(query, None).await
            }
        }
        .map_err(failed)?;
    }
    let partly = items.iter().any(|i| i.locked);
    items.retain(|i| !i.locked);
    match items.is_empty() && partly {
        true => Err(KeysWhy::Locked),
        false => Ok((items, partly)),
    }
}

async fn kept(conn: &Connection) -> Result<KeptList, KeysWhy> {
    let s = open().await?;
    let query = HashMap::from([(KEYRING_XDG_SCHEMA, KEYRING_SCHEMA)]);
    let found = search(&s, &query).await;
    s.close().await;
    let (items, partly_locked) = found?;
    let attrs: Vec<_> = items.into_iter().map(|i| i.attributes).collect();
    let me = wifi::login_name(conn).await;
    Ok(KeptList {
        keys: listed(&attrs, &saved(conn).await, me.as_deref()),
        partly_locked,
    })
}

/// The slot an item names, None for an item that is no connection secret.
fn slot(attrs: &HashMap<String, String>) -> Option<(&str, Slot)> {
    let uuid = attrs.get(KEYRING_UUID).filter(|u| !u.is_empty())?;
    let setting = attrs.get(KEYRING_SETTING)?;
    let key = attrs.get(KEYRING_KEY)?;
    Some((uuid, (setting.clone(), key.clone())))
}

/// What the secret in `slot` is to the person who typed it.
fn what((setting, key): &Slot) -> KeptWhat {
    match (setting.as_str(), key.as_str()) {
        ("wireguard", "private-key") => KeptWhat::PrivateKey,
        ("802-11-wireless-security", "leap-password") => KeptWhat::Password,
        ("802-11-wireless-security" | "wireguard", _) => KeptWhat::Key,
        ("802-1x" | "gsm", "pin") => KeptWhat::Pin,
        _ => KeptWhat::Password,
    }
}

/// One row per profile the items in `items` keep keys for, named from the `saved` profiles, in
/// name order with the rows of gone profiles last. `me` is the login name the profiles' owner is
/// matched against.
pub(super) fn listed(
    items: &[HashMap<String, String>],
    saved: &[(String, HashMap<String, Props>)],
    me: Option<&str>,
) -> Vec<KeptKey> {
    let mut slots: Vec<(&str, Vec<Slot>)> = Vec::new();
    for (uuid, slot) in items.iter().filter_map(slot) {
        match slots.iter_mut().find(|(u, _)| *u == uuid) {
            Some((_, of)) => of.push(slot),
            None => slots.push((uuid, vec![slot])),
        }
    }
    let mut out: Vec<KeptKey> = Vec::new();
    for (uuid, of) in slots {
        let profile = (saved.iter().map(|(_, s)| s)).find(|s| wifi::uuid_of(s) == uuid);
        let (name, kind, shared) = match profile {
            Some(s) => {
                let c = s.get("connection");
                let id = c.map(|c| text(c, "id")).unwrap_or_default();
                let kind = NetType::of(&c.map(|c| text(c, "type")).unwrap_or_default());
                let name = match s.get("802-11-wireless") {
                    Some(w) => crate::rules::network_name(&ssid_of(w, "ssid").to_string(), &id),
                    None => id,
                };
                (
                    Some(name),
                    kind,
                    !me.is_some_and(|me| crate::nm::owned(s, me)),
                )
            }
            None => {
                let kinds = of.iter().map(|(setting, _)| NetType::of(setting));
                let kind = kinds.min_by_key(|k| *k == NetType::Other);
                (None, kind.unwrap_or(NetType::Other), false)
            }
        };
        let whats: Vec<KeptWhat> = of.iter().map(what).collect();
        let what = match whats.as_slice() {
            w if w.contains(&KeptWhat::PrivateKey) => KeptWhat::PrivateKey,
            [first, rest @ ..] if rest.iter().all(|w| w == first) => *first,
            _ => KeptWhat::Mixed,
        };
        out.push(KeptKey {
            uuid: uuid.to_owned(),
            name,
            kind,
            shared,
            what,
        });
    }
    out.sort_by(|a, b| match (&a.name, &b.name) {
        (Some(a), Some(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
        (a, b) => b.is_some().cmp(&a.is_some()),
    });
    out
}

async fn remove(conn: &Connection, uuid: &str) -> Result<(), Failure> {
    let s = open().await.map_err(|_| tr!("savedkeys-no-keyring"))?;
    let out = remove_with(conn, &s, uuid).await;
    s.close().await;
    out
}

async fn remove_with(conn: &Connection, s: &Secrets, uuid: &str) -> Result<(), Failure> {
    let query = HashMap::from([(KEYRING_XDG_SCHEMA, KEYRING_SCHEMA), (KEYRING_UUID, uuid)]);
    let failed = |why: KeysWhy| -> Failure {
        match why {
            KeysWhy::Failed(why) => why.into(),
            _ => tr!("savedkeys-locked").into(),
        }
    };
    let (items, _) = search(s, &query).await.map_err(failed)?;
    let slots: Vec<Slot> = (items.iter())
        .filter_map(|i| slot(&i.attributes).map(|(_, slot)| slot))
        .collect();
    let path = (saved(conn).await.into_iter()).find(|(_, s)| wifi::uuid_of(s) == uuid);
    if let Some((path, _)) = path {
        let me = wifi::login_name(conn).await;
        unflag(conn, &path, &slots, me.as_deref()).await?;
    }
    for item in items.iter().filter(|i| slot(&i.attributes).is_some()) {
        if let Err(e) = s.delete(item).await {
            log::info!("deleting {}: {e}", item.path.as_str());
        }
    }
    let left = match s.search(&query, None).await {
        Ok(left) => left,
        Err(e) => return Err(e.to_string().into()),
    };
    match left
        .iter()
        .any(|i| slot(&i.attributes).is_some() || i.locked)
    {
        true => Err(tr!("savedkeys-not-removed").into()),
        false => Ok(()),
    }
}

/// Profile `path`'s flags of `slots` set to NOT_SAVED ([`unsaved`]) when it is `me`'s alone,
/// written at its VersionId and read again once when it changed meanwhile.
async fn unflag(
    conn: &Connection,
    path: &str,
    slots: &[Slot],
    me: Option<&str>,
) -> Result<(), Failure> {
    once_more(|| async {
        let (version, current) = read_versioned(conn, path).await?;
        if !me.is_some_and(|me| crate::nm::owned(&current, me)) {
            return Ok(());
        }
        match unsaved(current, slots) {
            Some(settings) => update_at(conn, path, settings, version).await,
            None => Ok(()),
        }
    })
    .await
}

/// The Wi-Fi security secrets' flags keys; every other secret's is `<key>-flags`.
const WIFI_FLAGS: [(&str, &str); 6] = [
    ("psk", "psk-flags"),
    ("wep-key0", "wep-key-flags"),
    ("wep-key1", "wep-key-flags"),
    ("wep-key2", "wep-key-flags"),
    ("wep-key3", "wep-key-flags"),
    ("leap-password", "leap-password-flags"),
];

/// The flags key of `setting`'s secret `key`: [`WIFI_FLAGS`]'s in the Wi-Fi security group,
/// else `<key>-flags`.
pub(super) fn flags_key(setting: &str, key: &str) -> String {
    match WIFI_FLAGS.iter().find(|(k, _)| *k == key) {
        Some((_, f)) if setting == "802-11-wireless-security" => f.to_string(),
        _ => format!("{key}-flags"),
    }
}

/// `flags` asked at each connect instead of kept by an agent; None when no agent keeps it.
fn not_saved(flags: u32) -> Option<u32> {
    (flags & AGENT_OWNED != 0).then_some(flags & !AGENT_OWNED | NOT_SAVED)
}

/// `current` (a profile's `GetSettings`) with the flags of each of `slots` an agent keeps set to
/// NOT_SAVED; None when none is. A WireGuard peer's key is `peers.<public key>.preshared-key`,
/// a VPN's flags are text in `vpn.data`.
pub(super) fn unsaved(
    current: HashMap<String, Props>,
    slots: &[Slot],
) -> Option<crate::wg::Settings> {
    let mut changed: Vec<(String, String, Variant<'static>)> = Vec::new();
    let mut vpn_data = (current.get("vpn"))
        .and_then(|v| v.get("data"))
        .and_then(|v| HashMap::<String, String>::try_from(v.clone()).ok())
        .unwrap_or_default();
    let mut peers = (current.get("wireguard"))
        .map(|g| dicts(g, "peers"))
        .unwrap_or_default();
    let (mut data_changed, mut peers_changed) = (false, false);
    for (setting, key) in slots {
        let Some(group) = current.get(setting) else {
            continue;
        };
        if setting == "vpn" {
            let flags_key = format!("{key}-flags");
            let flags = vpn_data.get(&flags_key).and_then(|f| f.trim().parse().ok());
            if let Some(new) = flags.and_then(not_saved) {
                vpn_data.insert(flags_key, new.to_string());
                data_changed = true;
            }
            continue;
        }
        if setting == "wireguard"
            && let Some(public) =
                (key.strip_prefix("peers.")).and_then(|k| k.strip_suffix(".preshared-key"))
        {
            let peer = (peers.iter_mut()).find(|p| text(p, "public-key") == public);
            if let Some(peer) = peer
                && let Some(new) = not_saved(uint(peer, "preshared-key-flags"))
            {
                peer.insert("preshared-key-flags".into(), OwnedVariant::from(new));
                peers_changed = true;
            }
            continue;
        }
        let flags_key = match setting.as_str() {
            "802-11-wireless-security" => match WIFI_FLAGS.iter().find(|(k, _)| k == key) {
                Some((_, f)) => f.to_string(),
                None => continue,
            },
            _ => format!("{key}-flags"),
        };
        if let Some(new) = not_saved(uint(group, &flags_key)) {
            changed.push((setting.clone(), flags_key, Variant::from(new)));
        }
    }
    if data_changed {
        changed.push(("vpn".into(), "data".into(), Variant::from(vpn_data)));
    }
    if peers_changed {
        let peers: Vec<HashMap<String, Variant<'static>>> = (peers.into_iter())
            .map(|p| p.into_iter().map(|(k, v)| (k, Variant::from(v))).collect())
            .collect();
        changed.push(("wireguard".into(), "peers".into(), Variant::from(peers)));
    }
    if changed.is_empty() {
        return None;
    }
    let mut out = owned_to_values(current);
    for (setting, key, value) in changed {
        out.entry(setting).or_default().insert(key, value);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(pairs: &[(&str, OwnedVariant)]) -> Props {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.try_clone().unwrap()))
            .collect()
    }

    fn s(v: &str) -> OwnedVariant {
        OwnedVariant::try_from(Variant::from(v)).unwrap()
    }

    fn u(v: u32) -> OwnedVariant {
        OwnedVariant::from(v)
    }

    fn profile(uuid: &str, kind: &str, id: &str) -> HashMap<String, Props> {
        HashMap::from([(
            "connection".to_string(),
            props(&[("uuid", s(uuid)), ("type", s(kind)), ("id", s(id))]),
        )])
    }

    fn item(uuid: &str, setting: &str, key: &str) -> HashMap<String, String> {
        HashMap::from([
            (KEYRING_XDG_SCHEMA.into(), KEYRING_SCHEMA.into()),
            (KEYRING_UUID.into(), uuid.into()),
            (KEYRING_SETTING.into(), setting.into()),
            (KEYRING_KEY.into(), key.into()),
        ])
    }

    fn slots(pairs: &[(&str, &str)]) -> Vec<Slot> {
        pairs
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    fn flags(out: &crate::wg::Settings, setting: &str, key: &str) -> u32 {
        u32::try_from(out[setting][key].try_clone().unwrap()).unwrap()
    }

    #[test]
    fn a_profile_with_several_items_is_one_row_named_as_the_chooser_names_it() {
        let mut home = profile("u-home", "802-11-wireless", "home-ask");
        home.insert(
            "802-11-wireless".into(),
            props(&[(
                "ssid",
                OwnedVariant::try_from(Variant::from(b"Home".to_vec())).unwrap(),
            )]),
        );
        let perms = vec!["user:ann:".to_string()];
        home.get_mut("connection").unwrap().insert(
            "permissions".into(),
            OwnedVariant::try_from(Variant::from(perms)).unwrap(),
        );
        let saved = vec![
            ("/c/1".to_string(), home),
            ("/c/2".to_string(), profile("u-vpn", "vpn", "Office")),
            ("/c/3".to_string(), profile("u-wg", "wireguard", "Tunnel")),
        ];
        let items = [
            item("u-vpn", "vpn", "password"),
            item("u-gone", "802-1x", "password"),
            item("u-gone", "802-11-wireless-security", "psk"),
            item("u-home", "802-11-wireless-security", "psk"),
            item("u-vpn", "vpn", "cert-pass"),
            item("u-wg", "wireguard", "peers.A=.preshared-key"),
            item("u-wg", "wireguard", "private-key"),
            HashMap::from([(KEYRING_UUID.to_string(), "u-other".to_string())]),
        ];
        let rows = listed(&items, &saved, Some("ann"));
        let row = |uuid: &str, name: Option<&str>, kind, shared, what| KeptKey {
            uuid: uuid.into(),
            name: name.map(Into::into),
            kind,
            shared,
            what,
        };
        assert_eq!(
            rows,
            [
                row(
                    "u-home",
                    Some("Home (home-ask)"),
                    NetType::Wireless,
                    false,
                    KeptWhat::Key
                ),
                row(
                    "u-vpn",
                    Some("Office"),
                    NetType::Vpn,
                    true,
                    KeptWhat::Password
                ),
                row(
                    "u-wg",
                    Some("Tunnel"),
                    NetType::WireGuard,
                    true,
                    KeptWhat::PrivateKey
                ),
                row("u-gone", None, NetType::Wireless, false, KeptWhat::Mixed),
            ],
            "one row per uuid in name order, a gone profile last, an item naming no slot left out"
        );
        assert!(
            listed(&items, &saved, None)[0].shared,
            "without a login name nothing is the user's alone"
        );
    }

    #[test]
    fn remove_asks_each_agent_kept_key_at_every_connect_and_leaves_the_rest() {
        let mut p = profile("u", "802-11-wireless", "Home");
        p.insert(
            "802-11-wireless-security".into(),
            props(&[
                ("psk-flags", u(AGENT_OWNED)),
                ("wep-key-flags", u(0)),
                ("leap-password-flags", u(AGENT_OWNED | 4)),
            ]),
        );
        p.insert(
            "802-1x".into(),
            props(&[("password-flags", u(AGENT_OWNED))]),
        );
        let out = unsaved(
            p.clone(),
            &slots(&[
                ("802-11-wireless-security", "psk"),
                ("802-11-wireless-security", "wep-key0"),
                ("802-11-wireless-security", "leap-password"),
                ("802-1x", "password"),
            ]),
        )
        .expect("a change");
        let sec = "802-11-wireless-security";
        assert_eq!(flags(&out, sec, "psk-flags"), NOT_SAVED);
        assert_eq!(flags(&out, sec, "wep-key-flags"), 0, "kept in the profile");
        assert_eq!(flags(&out, sec, "leap-password-flags"), NOT_SAVED | 4);
        assert_eq!(flags(&out, "802-1x", "password-flags"), NOT_SAVED);
        assert_eq!(
            unsaved(p, &slots(&[(sec, "wep-key0")])),
            None,
            "no agent-kept key, no update"
        );
    }

    #[test]
    fn remove_sets_a_vpn_secret_and_a_wireguard_peer_key_by_their_own_flags() {
        let data: HashMap<String, String> = HashMap::from([
            ("password-flags".into(), "1".into()),
            ("cert-pass-flags".into(), "0".into()),
            ("remote".into(), "vpn.example".into()),
        ]);
        let mut p = profile("u", "vpn", "Office");
        p.insert(
            "vpn".into(),
            props(&[("data", OwnedVariant::try_from(Variant::from(data)).unwrap())]),
        );
        let out = unsaved(p, &slots(&[("vpn", "password"), ("vpn", "cert-pass")])).unwrap();
        let data =
            HashMap::<String, String>::try_from(out["vpn"]["data"].try_clone().unwrap()).unwrap();
        assert_eq!(data["password-flags"], "2");
        assert_eq!(data["cert-pass-flags"], "0");
        assert_eq!(data["remote"], "vpn.example", "the rest of the data stays");

        let peer = |public: &str| -> HashMap<String, Variant<'static>> {
            HashMap::from([
                ("public-key".to_string(), Variant::from(public.to_string())),
                (
                    "preshared-key-flags".to_string(),
                    Variant::from(AGENT_OWNED),
                ),
            ])
        };
        let peers = Variant::from(vec![peer("A="), peer("B=")]);
        let mut p = profile("u", "wireguard", "Tunnel");
        p.insert(
            "wireguard".into(),
            props(&[
                ("private-key-flags", u(0)),
                ("peers", OwnedVariant::try_from(peers).unwrap()),
            ]),
        );
        let out = unsaved(p, &slots(&[("wireguard", "peers.B=.preshared-key")])).unwrap();
        let peers = Vec::<Props>::try_from(out["wireguard"]["peers"].try_clone().unwrap()).unwrap();
        let of = |public: &str| {
            let p = peers
                .iter()
                .find(|p| text(p, "public-key") == public)
                .unwrap();
            uint(p, "preshared-key-flags")
        };
        assert_eq!((of("A="), of("B=")), (AGENT_OWNED, NOT_SAVED));
    }

    #[derive(zbus::DBusError, Debug)]
    #[zbus(prefix = "org.freedesktop.NetworkManager.Settings")]
    enum Refused {
        VersionIdMismatch(String),
    }

    /// A WPA profile whose key an agent keeps, at VersionId 7 plus each write; refuses the first
    /// `stale` writes as changed. Records each write's `version-id` and `psk-flags`.
    struct Profile {
        owner: &'static str,
        stale: u32,
        version: u64,
        writes: std::sync::Arc<std::sync::Mutex<Vec<(u64, u32)>>>,
    }

    #[zbus::interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
    impl Profile {
        fn get_settings(&self) -> HashMap<String, Props> {
            let mut p = profile("u-home", "802-11-wireless", "Home");
            let perms = vec![format!("user:{}:", self.owner)];
            let c = p.get_mut("connection").unwrap();
            c.insert(
                "permissions".into(),
                OwnedVariant::try_from(Variant::from(perms)).unwrap(),
            );
            p.insert(
                "802-11-wireless-security".into(),
                props(&[("psk-flags", u(AGENT_OWNED))]),
            );
            p
        }

        #[zbus(property)]
        fn version_id(&self) -> u64 {
            self.version
        }

        fn update2(
            &mut self,
            settings: HashMap<String, Props>,
            _flags: u32,
            args: HashMap<String, OwnedVariant>,
        ) -> Result<HashMap<String, OwnedVariant>, Refused> {
            let at = u64::try_from(args["version-id"].try_clone().unwrap()).unwrap();
            let psk = uint(&settings["802-11-wireless-security"], "psk-flags");
            self.writes.lock().unwrap().push((at, psk));
            if self.stale > 0 {
                self.stale -= 1;
                self.version += 1;
                return Err(Refused::VersionIdMismatch("changed".into()));
            }
            Ok(HashMap::new())
        }
    }

    /// Remove's flag write on a profile owned by `owner` that changes `stale` times under it,
    /// as alice: its result and each write's `(version-id, psk-flags)`.
    fn unflags(owner: &'static str, stale: u32) -> (Result<(), Failure>, Vec<(u64, u32)>) {
        let writes = std::sync::Arc::default();
        let profile = Profile {
            owner,
            stale,
            version: 7,
            writes: std::sync::Arc::clone(&writes),
        };
        let path = "/org/freedesktop/NetworkManager/Settings/1";
        let out = zbus::block_on(async move {
            let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
            let server = zbus::connection::Builder::unix_stream(a)
                .server(zbus::Guid::generate())
                .p2p()
                .serve_at(path, profile)
                .build();
            let client = zbus::connection::Builder::unix_stream(b).p2p().build();
            let (server, client) = futures_util::future::join(server, client).await;
            let (_server, client) = (server.unwrap(), client.unwrap());
            let slots = slots(&[("802-11-wireless-security", "psk")]);
            unflag(&client, path, &slots, Some("alice")).await
        });
        let writes = writes.lock().unwrap().clone();
        (out, writes)
    }

    #[test]
    fn remove_writes_the_flags_at_the_profile_s_version_and_reads_a_changed_one_once_more() {
        assert_eq!(unflags("alice", 0), (Ok(()), vec![(7, NOT_SAVED)]));
        assert_eq!(
            unflags("alice", 1),
            (Ok(()), vec![(7, NOT_SAVED), (8, NOT_SAVED)]),
            "read again at the new version"
        );
        let (out, writes) = unflags("alice", 2);
        assert_eq!(
            out,
            Err(Failure::Text(
                "The network's settings changed meanwhile. Try again.".into()
            ))
        );
        assert_eq!(writes.len(), 2, "not tried a third time");
        assert_eq!(
            unflags("bob", 0),
            (Ok(()), vec![]),
            "another's profile keeps its flags"
        );
    }
}
