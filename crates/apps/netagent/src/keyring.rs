//! NetworkManager's agent-owned secrets in the Secret Service. Each secret is one item whose
//! attributes are `xdg:schema` [`SCHEMA`] and the profile's uuid, setting and key. A search names
//! only the uuid, and the setting for a lookup, so items stored without `xdg:schema` are found
//! too.
//!
//! An item of a profile not limited to this user also names what the secret is for: the SSID and
//! key management, the 802.1X settings, the VPN plugin and its settings ([`binding`]). Someone
//! else may repoint such a profile, so a lookup reads only items whose binding still matches, and
//! the box asks again. A save doesn't write such a profile a key another binding's item holds
//! ([`apply`]).
//!
//! A save follows the new profile's flags key by key, since NetworkManager sends with it only the
//! agent-owned secrets its update held ([`diff`]): a key no longer exactly AGENT_OWNED, or gone
//! from the profile, loses its item; an AGENT_OWNED key with a value is written; one without
//! keeps its item; an item for a key the agent doesn't know stays. A save shows the keyring's
//! prompt only for a connection the session is starting, so otherwise a locked keyring fails it.
//! A write deletes the key's older unlocked items, so a lookup reads the new one. Writes and
//! deletes of one uuid run one at a time, in the order their [`Turns`] were taken.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use reprise_network::rules::{self, AGENT_OWNED};
use reprisebus::secrets::{self, Secrets, Until};
use reprisekit::tr;
use zeroize::Zeroizing;

use crate::dict::{Group, Settings, Value};
use crate::need::{self, ADSL, CDMA, GSM, MACSEC, PPPOE, WIRELESS_SECURITY};

pub const SCHEMA: &str = rules::KEYRING_SCHEMA;
const XDG_SCHEMA: &str = rules::KEYRING_XDG_SCHEMA;
const UUID: &str = rules::KEYRING_UUID;
const SETTING: &str = rules::KEYRING_SETTING;
const KEY: &str = rules::KEYRING_KEY;
/// The SIM a kept SIM PIN is for: the profile's `gsm.sim-id`.
const SIM: &str = "sim-id";

/// The connection types whose secrets a save keeps; a save of another type fails, so the next
/// agent can keep it. A Bluetooth dial-up profile dials with its `gsm` or `cdma` setting.
const KEPT_TYPES: [&str; 10] = [
    "802-11-wireless",
    "802-3-ethernet",
    "macsec",
    "wireguard",
    "vpn",
    "pppoe",
    "adsl",
    "gsm",
    "cdma",
    "bluetooth",
];

/// The Wi-Fi security secrets and the flags key of each.
const WIFI_KEYS: [(&str, &str); 6] = [
    ("psk", "psk-flags"),
    ("wep-key0", "wep-key-flags"),
    ("wep-key1", "wep-key-flags"),
    ("wep-key2", "wep-key-flags"),
    ("wep-key3", "wep-key-flags"),
    ("leap-password", "leap-password-flags"),
];
/// The 802.1X secrets; each has its `<key>-flags`.
const EAP_KEYS: [&str; 8] = [
    "password",
    "private-key-password",
    "phase2-private-key-password",
    "pin",
    "ca-cert-password",
    "client-cert-password",
    "phase2-ca-cert-password",
    "phase2-client-cert-password",
];
const EAP: &str = "802-1x";
const WIREGUARD: &str = "wireguard";
const VPN: &str = "vpn";

/// An item attribute of a shared profile's binding ([`binding`]) and its value.
pub type Attribute = (&'static str, String);

/// What an item of a shared profile is bound to ([`binding`]).
const SSID: &str = "ssid";
const KEY_MGMT: &str = "key-mgmt";
const EAP_SETTINGS: &str = "802-1x";
const VPN_SETTINGS: &str = "vpn";
const MACSEC_SETTINGS: &str = "macsec";
const PPPOE_SETTINGS: &str = "pppoe";
const ADSL_SETTINGS: &str = "adsl";
/// Every attribute [`binding`] may give an item.
const BINDING_KEYS: [&str; 7] = [
    SSID,
    KEY_MGMT,
    EAP_SETTINGS,
    VPN_SETTINGS,
    MACSEC_SETTINGS,
    PPPOE_SETTINGS,
    ADSL_SETTINGS,
];

/// The attributes an item of profile `s` carries beside its slot's when the profile isn't limited
/// to this user: the SSID in hex and the Wi-Fi key management; a digest of every 802.1X setting
/// but the secrets and their flags, and one of every MACsec setting but its key; a digest of the
/// PPPoE or ADSL settings but the password, the interface, the card and match rules and PPP's
/// authentication choices; a digest of the VPN plugin, the VPN user name and the plugin's data
/// but its flags. Empty for a profile only this user may change.
pub fn binding(s: &Settings, owned: bool) -> Vec<Attribute> {
    if owned {
        return Vec::new();
    }
    let mut out = Vec::new();
    let ssid = s.bytes("802-11-wireless", "ssid");
    if !ssid.is_empty() {
        out.push((SSID, hex(ssid)));
    }
    if s.0.contains_key(WIRELESS_SECURITY) {
        out.push((KEY_MGMT, s.text(WIRELESS_SECURITY, "key-mgmt").to_owned()));
    }
    if let Some(g) = s.0.get(EAP) {
        let secret = |k: &str| {
            let key = k.strip_suffix("-flags").unwrap_or(k);
            need::secret_keys(EAP).contains(&key)
        };
        out.push((EAP_SETTINGS, group_digest(g, secret)));
    }
    if let Some(g) = s.0.get(MACSEC) {
        let secret = |k: &str| matches!(k, "mka-cak" | "mka-cak-flags");
        out.push((MACSEC_SETTINGS, group_digest(g, secret)));
    }
    if let Some(g) = s.0.get(PPPOE) {
        out.push((PPPOE_SETTINGS, dial_digest(s, g, PPPOE)));
    }
    if let Some(g) = s.0.get(ADSL) {
        out.push((ADSL_SETTINGS, dial_digest(s, g, ADSL)));
    }
    if s.0.contains_key(VPN) {
        let mut parts: Vec<&[u8]> = Vec::new();
        for key in ["service-type", "user-name"] {
            parts.extend([s.text(VPN, key).as_bytes(), b"\0"]);
        }
        let mut data: Vec<(&String, &Zeroizing<String>)> = (s.map(VPN, "data").into_iter())
            .flatten()
            .filter(|(k, _)| !k.ends_with("-flags"))
            .collect();
        data.sort_by_key(|(k, _)| *k);
        parts.extend(
            data.iter()
                .flat_map(|(k, v)| [k.as_bytes(), b"\0", v.as_bytes(), b"\0"]),
        );
        out.push((VPN_SETTINGS, digest(parts)));
    }
    out
}

/// A digest of dial-up group `g` of `s`, named `setting`, but its secrets and their flags, with
/// the interface it dials on, the card (`802-3-ethernet.mac-address`) and `match` rules that pick
/// the devices it may use, and the `ppp` settings, which say how the password may go out.
fn dial_digest(s: &Settings, g: &Group, setting: &str) -> String {
    let secret = |k: &str| {
        let key = k.strip_suffix("-flags").unwrap_or(k);
        need::secret_keys(setting).contains(&key)
    };
    let group = group_digest(g, secret);
    let of = |name: &str| (s.0.get(name)).map(|g| group_digest(g, |_| false));
    // Only when set, so a profile that pins neither keeps the items it has.
    let set = |name: &str| (s.0.get(name)).filter(|g| !g.is_empty()).and(of(name));
    let (ppp, card, rules) = (of("ppp"), set("802-3-ethernet"), set("match"));
    let mut parts: Vec<&[u8]> = vec![
        group.as_bytes(),
        b"\0",
        s.text("connection", "interface-name").as_bytes(),
        b"\0",
        ppp.as_deref().unwrap_or_default().as_bytes(),
    ];
    if card.is_some() || rules.is_some() {
        parts.extend([
            b"\0e".as_slice(),
            card.as_deref().unwrap_or_default().as_bytes(),
        ]);
        parts.extend([
            b"\0m".as_slice(),
            rules.as_deref().unwrap_or_default().as_bytes(),
        ]);
    }
    digest(parts)
}

/// Whether `item` is bound as `bound` is ([`binding`]): each attribute the same, or absent from both.
fn bound_as(item: &secrets::Item, bound: &[Attribute]) -> bool {
    BINDING_KEYS.iter().all(|k| {
        let theirs = item.attributes.get(*k).map(String::as_str);
        theirs == bound.iter().find(|(b, _)| b == k).map(|(_, v)| v.as_str())
    })
}

/// A digest of group `g`'s keys but those `skip` names, in key order, each value tagged with its
/// type and length so no two groups share a serialisation.
fn group_digest(g: &Group, skip: impl Fn(&str) -> bool) -> String {
    let mut keys: Vec<&String> = g.keys().filter(|k| !skip(k)).collect();
    keys.sort();
    let mut parts: Vec<Vec<u8>> = Vec::new();
    let field = |tag: u8, bytes: &[u8]| {
        let mut f = vec![tag];
        f.extend((bytes.len() as u64).to_le_bytes());
        f.extend(bytes);
        f
    };
    for k in keys {
        parts.push(field(b'k', k.as_bytes()));
        match &g[k] {
            Value::Str(v) => parts.push(field(b's', v.as_bytes())),
            Value::U32(n) => parts.push(field(b'u', &n.to_le_bytes())),
            Value::Bytes(b) => parts.push(field(b'y', b)),
            Value::List(l) => {
                parts.push(field(b'a', &(l.len() as u64).to_le_bytes()));
                parts.extend(l.iter().map(|v| field(b's', v.as_bytes())));
            }
            Value::Secret(_) | Value::Map(_) | Value::Peers(_) => parts.push(field(b'-', &[])),
        }
    }
    digest(parts.iter().map(Vec::as_slice))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The SHA-256 of `parts` one after another, in hex.
fn digest<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    for p in parts {
        h.update(p);
    }
    hex(&h.finalize())
}

/// Where a secret is kept: the setting and key its item names, and for a SIM PIN the SIM.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Slot {
    pub setting: String,
    pub key: String,
    /// The SIM a SIM PIN is for; None for every other secret, and for a PIN of a profile that
    /// names no SIM, which is never kept.
    pub sim: Option<String>,
}

impl Slot {
    pub fn new(setting: &str, key: &str) -> Slot {
        Slot {
            setting: setting.to_owned(),
            key: key.to_owned(),
            sim: None,
        }
    }

    /// The slot of `key` of `setting` in profile `s`: a SIM PIN's names `gsm.sim-id`.
    pub fn of(s: &Settings, setting: &str, key: &str) -> Slot {
        let sim = (setting == GSM && key == "pin")
            .then(|| s.text(GSM, "sim-id"))
            .filter(|sim| !sim.is_empty());
        Slot {
            sim: sim.map(str::to_owned),
            ..Slot::new(setting, key)
        }
    }

    pub fn is_sim_pin(&self) -> bool {
        self.setting == GSM && self.key == "pin"
    }

    /// Whether the keyring may keep this slot: a SIM PIN only for the SIM it names, so another
    /// SIM never gets it.
    pub fn keepable(&self) -> bool {
        !self.is_sim_pin() || self.sim.is_some()
    }
}

/// One secret key a profile defines: where it is kept, its flags, and the value the dict
/// carried, if any.
struct Held<'a> {
    slot: Slot,
    flags: u32,
    value: Option<&'a str>,
}

/// What a save does to the keyring.
#[derive(PartialEq, Eq)]
pub enum Change<'a> {
    Write(Slot, &'a str),
    Delete(Slot),
}

impl fmt::Debug for Change<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Change::Write(slot, _) => write!(f, "Write({slot:?}, <secret>)"),
            Change::Delete(slot) => write!(f, "Delete({slot:?})"),
        }
    }
}

/// Whether a save of a connection of type `kind` is this agent's to keep.
pub fn kept_type(kind: &str) -> bool {
    KEPT_TYPES.contains(&kind)
}

fn nonempty(v: Option<&str>) -> Option<&str> {
    v.filter(|v| !v.is_empty())
}

fn secret_in<'a>(g: &'a Group, key: &str) -> Option<&'a str> {
    match g.get(key) {
        Some(Value::Secret(s)) => nonempty(Some(s.as_str())),
        _ => None,
    }
}

fn uint_in(g: &Group, key: &str) -> u32 {
    match g.get(key) {
        Some(Value::U32(n)) => *n,
        _ => 0,
    }
}

fn map_in<'a>(g: &'a Group, key: &str) -> Option<&'a HashMap<String, Zeroizing<String>>> {
    match g.get(key) {
        Some(Value::Map(m)) => Some(m),
        _ => None,
    }
}

/// Every secret key `s` defines, by the groups it holds, sorted by group name.
fn held(s: &Settings) -> Vec<Held<'_>> {
    let mut groups: Vec<(&String, &Group)> = s.0.iter().collect();
    groups.sort_by_key(|(name, _)| *name);
    let mut out = Vec::new();
    for (name, g) in groups {
        match name.as_str() {
            WIRELESS_SECURITY => {
                for (key, flags) in WIFI_KEYS {
                    out.push(Held {
                        slot: Slot::new(name, key),
                        flags: uint_in(g, flags),
                        value: secret_in(g, key),
                    });
                }
            }
            EAP | PPPOE | ADSL | GSM | CDMA | MACSEC => {
                let keys = match name.as_str() {
                    EAP => &EAP_KEYS[..],
                    dial => need::secret_keys(dial),
                };
                for &key in keys {
                    let slot = Slot::of(s, name, key);
                    let flags = uint_in(g, &format!("{key}-flags"));
                    out.push(Held {
                        flags: if slot.keepable() { flags } else { 0 },
                        slot,
                        value: secret_in(g, key),
                    });
                }
            }
            WIREGUARD => {
                out.push(Held {
                    slot: Slot::new(name, "private-key"),
                    flags: uint_in(g, "private-key-flags"),
                    value: secret_in(g, "private-key"),
                });
                let peers = match g.get("peers") {
                    Some(Value::Peers(p)) => p.as_slice(),
                    _ => &[],
                };
                for peer in peers {
                    let Some(Value::Str(public)) = peer.get("public-key") else {
                        continue;
                    };
                    out.push(Held {
                        slot: Slot::new(name, &format!("peers.{public}.preshared-key")),
                        flags: uint_in(peer, "preshared-key-flags"),
                        value: secret_in(peer, "preshared-key"),
                    });
                }
            }
            VPN => {
                let data = map_in(g, "data");
                let secrets = map_in(g, "secrets");
                let flagged = data
                    .into_iter()
                    .flat_map(|d| d.keys())
                    .filter_map(|k| k.strip_suffix("-flags"));
                let valued = secrets
                    .into_iter()
                    .flat_map(|s| s.keys())
                    .map(String::as_str);
                let keys: BTreeSet<&str> = flagged.chain(valued).collect();
                for key in keys {
                    let flags = data
                        .and_then(|d| d.get(&format!("{key}-flags")))
                        .and_then(|f| f.trim().parse().ok())
                        .unwrap_or(0);
                    let value = secrets.and_then(|s| s.get(key)).map(|v| v.as_str());
                    out.push(Held {
                        slot: Slot::new(name, key),
                        flags,
                        value: nonempty(value),
                    });
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether `slot` is a key [`held`] lists when its profile defines it.
fn modeled(slot: &Slot) -> bool {
    let key = slot.key.as_str();
    match slot.setting.as_str() {
        WIRELESS_SECURITY => WIFI_KEYS.iter().any(|(k, _)| *k == key),
        EAP => EAP_KEYS.contains(&key),
        WIREGUARD => {
            key == "private-key"
                || key
                    .strip_prefix("peers.")
                    .is_some_and(|k| k.ends_with(".preshared-key"))
        }
        VPN => true,
        PPPOE | ADSL | GSM | CDMA | MACSEC => need::secret_keys(&slot.setting).contains(&key),
        _ => false,
    }
}

/// The changes a save of `s` makes to a keyring holding `stored` for its uuid.
pub fn diff<'a>(s: &'a Settings, stored: &BTreeSet<Slot>) -> Vec<Change<'a>> {
    let held = held(s);
    let owned = |slot: &Slot| {
        held.iter()
            .any(|h| h.slot == *slot && h.flags == AGENT_OWNED)
    };
    let mut out: Vec<Change<'_>> = stored
        .iter()
        .filter(|slot| modeled(slot) && !owned(slot))
        .map(|slot| Change::Delete(slot.clone()))
        .collect();
    for h in held {
        if h.flags == AGENT_OWNED
            && let Some(value) = h.value
        {
            out.push(Change::Write(h.slot, value));
        }
    }
    out
}

/// The label of `slot`'s item for the profile named `id`, of VPN plugin `service` for a VPN.
pub fn label(id: &str, service: &str, slot: &Slot) -> String {
    let key = slot.key.as_str();
    match slot.setting.as_str() {
        VPN => tr!(
            "netagent-vpn-item",
            key = key,
            id = id,
            service = service,
            setting = VPN
        ),
        setting => tr!("netagent-item", id = id, setting = setting, key = key),
    }
}

/// The attributes `slot`'s item of profile `uuid` is stored under, with its `bound` ones
/// ([`binding`]).
pub fn attributes<'a>(
    uuid: &'a str,
    slot: &'a Slot,
    bound: &'a [Attribute],
) -> HashMap<&'a str, &'a str> {
    let mut a = HashMap::from([
        (XDG_SCHEMA, SCHEMA),
        (UUID, uuid),
        (SETTING, slot.setting.as_str()),
        (KEY, slot.key.as_str()),
    ]);
    if let Some(sim) = &slot.sim {
        a.insert(SIM, sim);
    }
    a.extend(bound.iter().map(|(k, v)| (*k, v.as_str())));
    a
}

/// A search for the items of profile `uuid`, of `setting` when given, bound as `bound` is.
fn query<'a>(
    uuid: &'a str,
    setting: Option<&'a str>,
    bound: &'a [Attribute],
) -> HashMap<&'a str, &'a str> {
    let mut q = HashMap::from([(UUID, uuid)]);
    q.extend(setting.map(|s| (SETTING, s)));
    q.extend(bound.iter().map(|(k, v)| (*k, v.as_str())));
    q
}

fn slot_of(item: &secrets::Item) -> Option<Slot> {
    let a = &item.attributes;
    Some(Slot {
        sim: a.get(SIM).cloned(),
        ..Slot::new(a.get(SETTING)?, a.get(KEY)?)
    })
}

/// Whether a Secret Service answers on `conn`.
pub async fn available(conn: &zbus::Connection) -> bool {
    match open(conn).await {
        Some(s) => {
            s.close().await;
            true
        }
        None => false,
    }
}

/// Unlocks the keyring through its prompt when the network items in it are all locked; whether
/// none stays locked. The prompt ends with `stop`, or unanswered after [`secrets::PROMPT_WAIT`].
pub async fn unlock(conn: &zbus::Connection, stop: impl Future<Output = ()> + Send) -> bool {
    let Some(s) = open(conn).await else {
        return false;
    };
    let until: Until<'_> = std::pin::pin!(futures_lite::future::or(stop, secrets::prompt_wait()));
    let query = HashMap::from([(XDG_SCHEMA, SCHEMA)]);
    let found = s.search(&query, Some(until)).await;
    s.close().await;
    found.is_ok_and(|items| items.iter().all(|i| !i.locked))
}

/// The session's compositor view, asked to give each keyring prompt the keyboard.
static VIEW: OnceLock<secrets::Arming> = OnceLock::new();

/// Lets the keyring's prompts take the keyboard through the compositor, process `compositor`, at
/// view name `view` ([`Secrets::arming`]).
pub fn arm_prompts_at(view: String, compositor: u32) {
    let _ = VIEW.set(secrets::Arming::new(view, compositor));
}

/// A session with the Secret Service on `conn`; None, logged, when there is none.
async fn open(conn: &zbus::Connection) -> Option<Secrets> {
    let s = Secrets::connect(conn.clone())
        .await
        .inspect_err(|e| log::info!("no Secret Service ({e})"))
        .ok()?;
    Some(match VIEW.get() {
        Some(view) => s.arming(view.clone()),
        None => s,
    })
}

/// What a [`lookup`] found.
pub struct Lookup {
    /// A Secret Service answered.
    pub service: bool,
    /// One value per slot asked, in order.
    pub values: Vec<Option<Zeroizing<String>>>,
}

/// The stored secrets of profile `uuid` at `slots`, which name one setting, in their order, from
/// items `bound` as the profile now is ([`binding`]). Only unlocked items are read, unless
/// `unlock` is given: then a keyring holding only locked ones shows its prompt, which `unlock`
/// ends early. No values once `due` passes; the session is then closed in the background.
pub async fn lookup(
    conn: &zbus::Connection,
    (uuid, bound): (&str, &[Attribute]),
    slots: &[Slot],
    unlock: Option<Until<'_>>,
    due: Instant,
) -> Lookup {
    let none = || slots.iter().map(|_| None).collect();
    let (Some(setting), Some(s)) = (slots.first(), open(conn).await) else {
        return Lookup {
            service: false,
            values: none(),
        };
    };
    let values = read(s, (uuid, bound), &setting.setting, slots, unlock, due).await;
    Lookup {
        service: true,
        values: values.unwrap_or_else(none),
    }
}

async fn read(
    s: Secrets,
    (uuid, bound): (&str, &[Attribute]),
    setting: &str,
    slots: &[Slot],
    unlock: Option<Until<'_>>,
    due: Instant,
) -> Option<Vec<Option<Zeroizing<String>>>> {
    let query = query(uuid, Some(setting), bound);
    let read = async {
        let items = s.search(&query, unlock).await?;
        let mut out = Vec::with_capacity(slots.len());
        for slot in slots {
            let item = items
                .iter()
                .find(|i| !i.locked && slot_of(i).as_ref() == Some(slot));
            out.push(match item {
                Some(item) => Some(s.secret(item).await?),
                None => None,
            });
        }
        Ok::<_, secrets::Error>(out)
    };
    let late = async {
        async_io::Timer::at(due).await;
        None
    };
    let Some(found) = futures_lite::future::or(async { Some(read.await) }, late).await else {
        log::warn!("{uuid} {setting}: the keyring didn't answer in time");
        blocking::unblock(move || zbus::block_on(s.close())).detach();
        return None;
    };
    s.close().await;
    found
        .inspect_err(|e| log::warn!("{uuid} {setting}: cannot read the keyring: {e}"))
        .ok()
}

/// Stores `value` at `slot` for profile `uuid` named `id`, of VPN plugin `service` for a VPN,
/// `bound` as [`binding`] gives. A locked or missing keyring shows its prompt only with `prompt`,
/// which ends it early.
pub async fn store(
    conn: &zbus::Connection,
    (uuid, id, service): (&str, &str, &str),
    (slot, bound): (&Slot, &[Attribute]),
    value: &str,
    prompt: Option<Until<'_>>,
) -> Result<(), String> {
    let s = open(conn).await.ok_or("no Secret Service")?;
    let label = label(id, service, slot);
    let out = put(&s, (uuid, bound), &label, slot, value, prompt).await;
    s.close().await;
    out.map_err(|e| e.to_string())
}

/// Writes `value` at `slot` for profile `uuid`, then deletes the slot's other unlocked items,
/// which `CreateItem` replaces only when their attributes are the same: one without
/// `xdg:schema`, in another collection, or with more attributes.
async fn put(
    sec: &Secrets,
    (uuid, bound): (&str, &[Attribute]),
    label: &str,
    slot: &Slot,
    value: &str,
    prompt: Option<Until<'_>>,
) -> Result<(), secrets::Error> {
    let Some(written) = sec
        .write(label, &attributes(uuid, slot, bound), value, prompt)
        .await?
    else {
        return Ok(());
    };
    let query = HashMap::from([(UUID, uuid), (SETTING, slot.setting.as_str())]);
    let items = match sec.search(&query, None).await {
        Ok(items) => items,
        Err(e) => {
            log::info!(
                "{uuid} {}/{}: no search for older items: {e}",
                slot.setting,
                slot.key
            );
            return Ok(());
        }
    };
    // A path the search doesn't report can't be told from the older items.
    if !items.iter().any(|i| i.path == written) {
        return Ok(());
    }
    let older = items
        .iter()
        .filter(|i| !i.locked && i.path != written && slot_of(i).as_ref() == Some(slot));
    for item in older {
        match sec.delete(item).await {
            Ok(()) => log::info!(
                "{uuid} {}/{}: an older item deleted",
                slot.setting,
                slot.key
            ),
            Err(e) => log::info!(
                "{uuid} {}/{}: an older item stays: {e}",
                slot.setting,
                slot.key
            ),
        }
    }
    Ok(())
}

/// Makes the keyring follow a save of `s` ([`diff`]), only this user's when `owned`. A locked
/// keyring shows its prompt only with `prompt`, which ends it early.
pub async fn save(
    conn: &zbus::Connection,
    s: &Settings,
    owned: bool,
    prompt: Option<Until<'_>>,
) -> Result<(), String> {
    let uuid = s.text("connection", "uuid");
    let Some(sec) = open(conn).await else {
        return match diff(s, &BTreeSet::new()).is_empty() {
            true => Ok(()),
            false => Err("no Secret Service to keep the secrets".into()),
        };
    };
    let out = apply(&sec, s, uuid, (owned, &binding(s, owned)), prompt).await;
    sec.close().await;
    out
}

/// [`save`]'s changes. On a profile not limited to this user, NetworkManager folds the key it
/// holds from the last connect into a save whose update carried none, so a key equal to an item
/// kept for another binding is that item's, not one typed for the profile as it now is: it is
/// not written, and the box asks for the new target's key.
async fn apply(
    sec: &Secrets,
    s: &Settings,
    uuid: &str,
    (owned, bound): (bool, &[Attribute]),
    mut prompt: Option<Until<'_>>,
) -> Result<(), String> {
    let query = HashMap::from([(UUID, uuid)]);
    let mut items = sec.search(&query, None).await.map_err(|e| e.to_string())?;
    let writes = (diff(s, &BTreeSet::new()).iter()).any(|c| matches!(c, Change::Write(..)));
    // A shared profile's writes are checked against the items they replace, read unlocked first.
    if !owned
        && writes
        && items.iter().any(|i| i.locked)
        && let Some(unlock) = prompt.take()
    {
        items = sec
            .search(&query, Some(unlock))
            .await
            .map_err(|e| e.to_string())?;
    }
    let stored: BTreeSet<Slot> = items.iter().filter_map(slot_of).collect();
    let (id, service) = (s.text("connection", "id"), s.text(VPN, "service-type"));
    let mut failed = None;
    for change in diff(s, &stored) {
        let (slot, out) = match change {
            Change::Delete(slot) => {
                let mine = items.iter().filter(|i| slot_of(i).as_ref() == Some(&slot));
                let mut out = Ok(());
                for item in mine {
                    out = out.and(sec.delete(item).await);
                }
                (slot, out.map(|()| "deleted"))
            }
            Change::Write(slot, value) => {
                let elsewhere = match owned {
                    true => Ok(None),
                    false => kept_elsewhere(sec, &items, (&slot, bound), value).await,
                };
                let out = match elsewhere {
                    Ok(Some(why)) => Ok(why),
                    Ok(None) => {
                        let label = label(id, service, &slot);
                        // The first write's prompt unlocks the keyring for the rest.
                        let put = put(sec, (uuid, bound), &label, &slot, value, prompt.take());
                        put.await.map(|()| "written")
                    }
                    Err(e) => Err(e),
                };
                (slot, out)
            }
        };
        match out {
            Ok(done) => log::info!("{uuid} {}/{}: {done}", slot.setting, slot.key),
            Err(e) => {
                log::warn!("{uuid} {}/{}: {e}", slot.setting, slot.key);
                failed.get_or_insert(e);
            }
        }
    }
    failed.map_or(Ok(()), |e| Err(e.to_string()))
}

/// Why `value` for `slot` is not written, as it may be a key kept for another binding than
/// `bound`: an unlocked item of the slot bound otherwise holds it, or a locked item of the
/// profile can't be read to rule that out. None when it may be written.
async fn kept_elsewhere(
    sec: &Secrets,
    items: &[secrets::Item],
    (slot, bound): (&Slot, &[Attribute]),
    value: &str,
) -> Result<Option<&'static str>, secrets::Error> {
    if items.iter().any(|i| i.locked) {
        return Ok(Some(
            "not written, a locked item may hold a key kept for another target",
        ));
    }
    let others =
        (items.iter()).filter(|i| slot_of(i).as_ref() == Some(slot) && !bound_as(i, bound));
    for item in others {
        if sec.secret(item).await?.as_str() == value {
            return Ok(Some("not written, it may be a key kept for another target"));
        }
    }
    Ok(None)
}

/// Deletes every item of profile `uuid`; a locked one stays.
pub async fn forget(conn: &zbus::Connection, uuid: &str) -> Result<(), String> {
    let Some(sec) = open(conn).await else {
        return Ok(());
    };
    let out = async {
        let items = sec.search(&HashMap::from([(UUID, uuid)]), None).await?;
        let mut out = Ok(());
        for item in &items {
            out = out.and(match item.locked {
                true => Err(secrets::Error::Locked),
                false => sec.delete(item).await,
            });
        }
        log::info!("{uuid}: {} keyring items found to delete", items.len());
        out
    }
    .await;
    sec.close().await;
    out.map_err(|e| e.to_string())
}

/// Deletes the items of profile `uuid` at `slot`; a locked one stays.
pub async fn delete(conn: &zbus::Connection, uuid: &str, slot: &Slot) -> Result<(), String> {
    let sec = open(conn).await.ok_or("no Secret Service")?;
    let out = async {
        let query = HashMap::from([(UUID, uuid), (SETTING, slot.setting.as_str())]);
        let items = sec.search(&query, None).await?;
        let mut out = Ok(());
        for item in items.iter().filter(|i| slot_of(i).as_ref() == Some(slot)) {
            out = out.and(match item.locked {
                true => Err(secrets::Error::Locked),
                false => sec.delete(item).await,
            });
        }
        out
    }
    .await;
    sec.close().await;
    out.map_err(|e| e.to_string())
}

/// Keyring writes and deletes of one uuid, run one at a time in the order their turns were
/// taken. Each uuid's line holds its live turns, a turn's channel closing when it is dropped.
#[derive(Clone, Default)]
pub struct Turns(Arc<Mutex<HashMap<String, Vec<async_channel::Receiver<()>>>>>);

/// A place in a uuid's line: [`Turn::wait`] returns once every turn taken before it has been
/// dropped. It waits on each of them, so one dropped before its own wait returned lets no later
/// turn overtake those ahead of it.
pub struct Turn {
    before: Vec<async_channel::Receiver<()>>,
    mine: async_channel::Receiver<()>,
    _held: async_channel::Sender<()>,
    uuid: String,
    turns: Turns,
}

impl Turns {
    /// The next turn for `uuid`. Taken before the first await, turns follow arrival order.
    pub fn take(&self, uuid: &str) -> Turn {
        let (held, mine) = async_channel::bounded(1);
        let mut lines = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let line = lines.entry(uuid.to_owned()).or_default();
        let before = line.clone();
        line.push(mine.clone());
        Turn {
            before,
            mine,
            _held: held,
            uuid: uuid.to_owned(),
            turns: self.clone(),
        }
    }
}

impl Turn {
    pub async fn wait(&mut self) {
        while let Some(before) = self.before.first() {
            let _ = before.recv().await;
            self.before.remove(0);
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut lines = self.turns.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(line) = lines.get_mut(&self.uuid) {
            line.retain(|r| !r.same_channel(&self.mine));
            if line.is_empty() {
                lines.remove(&self.uuid);
            }
        }
    }
}

#[cfg(test)]
mod tests;
