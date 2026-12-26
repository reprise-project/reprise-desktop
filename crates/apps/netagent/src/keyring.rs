//! NetworkManager's agent-owned secrets in the Secret Service, one item each, with the attributes
//! `xdg:schema` [`SCHEMA`] and the profile's uuid, setting and key. A search leaves the schema out,
//! so items stored without it are found too.
//!
//! Someone else may repoint a profile not limited to this user, so its items also name what the
//! secret is for ([`binding`]): a lookup reads only items whose binding still matches, also once
//! the profile is this user's alone.
//!
//! A save follows the new profile's flags key by key ([`diff`]), since NetworkManager sends with it
//! only the agent-owned secrets its update held: a key no longer exactly AGENT_OWNED, or gone from
//! the profile, loses its item; an AGENT_OWNED key with a value is written; one without keeps its
//! item; an item for a key the agent doesn't know stays.

use reprisebus::mutex::lock;
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use reprise_network::rules::{self, AGENT_OWNED};
use reprisebus::secrets::{self, Secrets, Until};
use reprisekit::tr;
use zeroize::Zeroizing;

use crate::dict::{Group, Settings, Value};
use crate::need::{self, ADSL, DOT1X, GSM, MACSEC, PPPOE, WIRELESS_SECURITY};
use crate::{vpn, wireguard};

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

/// No WEP key is kept: no box asks for one, so a kept key that NetworkManager refuses could never
/// be replaced.
fn kept_keys(setting: &str) -> impl Iterator<Item = &'static str> {
    need::secret_keys(setting).iter().copied().filter(|key| !key.starts_with("wep-key"))
}

pub type Attribute = (&'static str, String);

const SSID: &str = "ssid";
const KEY_MGMT: &str = "key-mgmt";
/// The attributes a [`binding`] is made of.
const BOUND: [&str; 7] = [SSID, KEY_MGMT, DOT1X, MACSEC, PPPOE, ADSL, vpn::SETTING];

/// What the secret is for, as attributes beside its slot's: the SSID and key management, and
/// digests of the other methods' settings but their secrets and flags. Empty for a profile only
/// this user may change.
pub fn binding(s: &Settings, owned: bool) -> Vec<Attribute> {
    if owned {
        return Vec::new();
    }
    BOUND.iter().filter_map(|name| Some((*name, bound_to(s, name)?))).collect()
}

fn bound_to(s: &Settings, name: &str) -> Option<String> {
    match name {
        SSID => {
            let ssid = s.bytes("802-11-wireless", "ssid");
            (!ssid.is_empty()).then(|| reprisefs::checksum::hex(ssid))
        }
        KEY_MGMT => (s.0.contains_key(WIRELESS_SECURITY))
            .then(|| s.text(WIRELESS_SECURITY, "key-mgmt").to_owned()),
        PPPOE | ADSL => s.0.get(name).map(|g| dial_digest(s, g, name)),
        vpn::SETTING => s.0.contains_key(name).then(|| vpn_digest(s)),
        _ => s.0.get(name).map(|g| group_digest(g, name)),
    }
}

fn vpn_digest(s: &Settings) -> String {
    let mut parts: Vec<&[u8]> = Vec::new();
    for key in ["service-type", "user-name"] {
        parts.extend([s.text(vpn::SETTING, key).as_bytes(), b"\0"]);
    }
    let mut data: Vec<(&String, &Zeroizing<String>)> = (s.map(vpn::SETTING, "data").into_iter())
        .flatten()
        .filter(|(k, _)| !k.ends_with("-flags"))
        .collect();
    data.sort_by_key(|(k, _)| *k);
    parts.extend(data.iter().flat_map(|(k, v)| [k.as_bytes(), b"\0", v.as_bytes(), b"\0"]));
    digest(parts)
}

/// With the interface, the card and `match` rules that pick the devices it may use, and the `ppp`
/// settings, which say how the password may go out.
fn dial_digest(s: &Settings, g: &Group, setting: &str) -> String {
    let group = group_digest(g, setting);
    let of = |name: &str| (s.0.get(name)).map(|g| group_digest(g, name));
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
        parts.extend([b"\0e".as_slice(), card.as_deref().unwrap_or_default().as_bytes()]);
        parts.extend([b"\0m".as_slice(), rules.as_deref().unwrap_or_default().as_bytes()]);
    }
    digest(parts)
}

/// Of `setting` without its secrets and their flags. Each value is tagged with its type and length,
/// so no two groups share a serialisation.
fn group_digest(g: &Group, setting: &str) -> String {
    let secret =
        |k: &str| need::secret_keys(setting).contains(&k.strip_suffix("-flags").unwrap_or(k));
    let mut keys: Vec<&String> = g.keys().filter(|k| !secret(k)).collect();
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

fn digest<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    for p in parts {
        h.update(p);
    }
    reprisefs::checksum::hex(&h.finalize())
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Slot {
    pub setting: String,
    pub key: String,
    /// None for any secret but a SIM PIN, and for a PIN of a profile that names no SIM, which is
    /// never kept.
    pub sim: Option<String>,
}

impl Slot {
    pub fn new(setting: &str, key: &str) -> Slot {
        Slot { setting: setting.to_owned(), key: key.to_owned(), sim: None }
    }

    pub fn of(s: &Settings, setting: &str, key: &str) -> Slot {
        let sim = (setting == GSM && key == "pin")
            .then(|| s.text(GSM, "sim-id"))
            .filter(|sim| !sim.is_empty());
        Slot { sim: sim.map(str::to_owned), ..Slot::new(setting, key) }
    }

    pub fn is_sim_pin(&self) -> bool {
        self.setting == GSM && self.key == "pin"
    }

    /// A SIM PIN is kept only for the SIM it names, so another SIM never gets it.
    pub fn keepable(&self) -> bool {
        !self.is_sim_pin() || self.sim.is_some()
    }
}

struct Held<'a> {
    slot: Slot,
    flags: u32,
    /// Empty when the profile holds none.
    value: &'a str,
}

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

pub fn kept_type(kind: &str) -> bool {
    KEPT_TYPES.contains(&kind)
}

/// Sorted by group name.
fn held(s: &Settings) -> Vec<Held<'_>> {
    let mut settings: Vec<&String> = s.0.keys().collect();
    settings.sort();
    let mut out = Vec::new();
    let mut hold = |slot: Slot, flags, value| {
        let flags = if slot.keepable() { flags } else { 0 };
        out.push(Held { slot, flags, value });
    };
    for setting in settings {
        match setting.as_str() {
            wireguard::SETTING => {
                for (field, flags) in wireguard::fields(s) {
                    hold(Slot::new(setting, &field.key()), flags, wireguard::value(s, &field));
                }
            }
            vpn::SETTING => {
                let none = HashMap::new();
                let data = s.map(setting, "data").unwrap_or(&none);
                let secrets = s.map(setting, "secrets");
                let flagged = data.keys().filter_map(|k| k.strip_suffix("-flags"));
                let valued = secrets.into_iter().flat_map(|s| s.keys()).map(String::as_str);
                for key in flagged.chain(valued).collect::<BTreeSet<_>>() {
                    let value = secrets.and_then(|s| s.get(key)).map_or("", |v| v.as_str());
                    hold(Slot::new(setting, key), vpn::flags(data, key), value);
                }
            }
            _ => {
                for key in kept_keys(setting) {
                    let flags = s.uint(setting, &format!("{key}-flags"));
                    hold(Slot::of(s, setting, key), flags, s.text(setting, key));
                }
            }
        }
    }
    out
}

/// Whether `slot` is a key [`held`] lists when its profile defines it.
fn modeled(slot: &Slot) -> bool {
    let key = slot.key.as_str();
    match slot.setting.as_str() {
        wireguard::SETTING => key == wireguard::PRIVATE || wireguard::peer_of(key).is_some(),
        vpn::SETTING => true,
        setting => kept_keys(setting).any(|k| k == key),
    }
}

/// `stored` is what the keyring holds for the profile's uuid.
pub fn diff<'a>(s: &'a Settings, stored: &BTreeSet<Slot>) -> Vec<Change<'a>> {
    let held = held(s);
    let owned = |slot: &Slot| held.iter().any(|h| h.slot == *slot && h.flags == AGENT_OWNED);
    let mut out: Vec<Change<'_>> = stored
        .iter()
        .filter(|slot| modeled(slot) && !owned(slot))
        .map(|slot| Change::Delete(slot.clone()))
        .collect();
    for h in held {
        if h.flags == AGENT_OWNED && !h.value.is_empty() {
            out.push(Change::Write(h.slot, h.value));
        }
    }
    out
}

/// `id` is the profile's name, `service` the VPN plugin of a VPN.
pub fn label(id: &str, service: &str, slot: &Slot) -> String {
    let key = slot.key.as_str();
    match slot.setting.as_str() {
        setting @ vpn::SETTING => {
            tr!("netagent-vpn-item", key = key, id = id, service = service, setting = setting)
        }
        setting => tr!("netagent-item", id = id, setting = setting, key = key),
    }
}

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
    Some(Slot { sim: a.get(SIM).cloned(), ..Slot::new(a.get(SETTING)?, a.get(KEY)?) })
}

/// Whether the profile, whose whole binding is `now`, still is all that the item names.
fn still_for(item: &secrets::Item, now: &[Attribute]) -> bool {
    BOUND.iter().all(|name| {
        let kept = item.attributes.get(*name);
        kept.is_none_or(|kept| now.iter().any(|(n, value)| n == name && value == kept))
    })
}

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

static VIEW: OnceLock<secrets::Arming> = OnceLock::new();

/// The compositor, process `compositor`, gives the prompts the keyboard ([`Secrets::arming`]).
pub fn arm_prompts_at(view: String, compositor: u32) {
    let _ = VIEW.set(secrets::Arming::new(view, compositor));
}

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

pub struct Lookup {
    /// A Secret Service answered.
    pub service: bool,
    /// One value per slot asked, in order.
    pub values: Vec<Option<Zeroizing<String>>>,
}

/// `bound` is the profile's [`binding`], `now` the one it has when others may change it. `slots`
/// name one setting. Only unlocked items are read, unless `unlock` is given: then a keyring
/// holding only locked ones shows its prompt, which `unlock` ends early. No values once `due`
/// passes; the session is then closed in the background.
pub async fn lookup(
    conn: &zbus::Connection,
    (uuid, bound, now): (&str, &[Attribute], &[Attribute]),
    slots: &[Slot],
    unlock: Option<Until<'_>>,
    due: Instant,
) -> Lookup {
    let none = || slots.iter().map(|_| None).collect();
    let (Some(setting), Some(s)) = (slots.first(), open(conn).await) else {
        return Lookup { service: false, values: none() };
    };
    let values = read(s, (uuid, bound, now), &setting.setting, slots, unlock, due).await;
    Lookup { service: true, values: values.unwrap_or_else(none) }
}

async fn read(
    s: Secrets,
    (uuid, bound, now): (&str, &[Attribute], &[Attribute]),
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
            let item = (items.iter())
                .find(|i| !i.locked && slot_of(i).as_ref() == Some(slot) && still_for(i, now));
            out.push(match item {
                Some(item) => Some(s.secret(item).await?),
                None => None,
            });
        }
        Ok::<_, secrets::Error>(out)
    };
    let Some(found) = reprisebus::by(due, read).await else {
        log::warn!("{uuid} {setting}: the keyring didn't answer in time");
        blocking::unblock(move || zbus::block_on(s.close())).detach();
        return None;
    };
    s.close().await;
    found.inspect_err(|e| log::warn!("{uuid} {setting}: cannot read the keyring: {e}")).ok()
}

/// A locked or missing keyring shows its prompt only with `prompt`, which ends it early.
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

/// Then deletes the slot's other unlocked items: `CreateItem` replaces one only when its attributes
/// are the same, so one without `xdg:schema` or in another collection would stay.
async fn put(
    sec: &Secrets,
    (uuid, bound): (&str, &[Attribute]),
    label: &str,
    slot: &Slot,
    value: &str,
    prompt: Option<Until<'_>>,
) -> Result<(), secrets::Error> {
    let Some(written) = sec.write(label, &attributes(uuid, slot, bound), value, prompt).await?
    else {
        return Ok(());
    };
    let query = HashMap::from([(UUID, uuid), (SETTING, slot.setting.as_str())]);
    let items = match sec.search(&query, None).await {
        Ok(items) => items,
        Err(e) => {
            log::info!("{uuid} {}/{}: no search for older items: {e}", slot.setting, slot.key);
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
            Ok(()) => log::info!("{uuid} {}/{}: an older item deleted", slot.setting, slot.key),
            Err(e) => log::info!("{uuid} {}/{}: an older item stays: {e}", slot.setting, slot.key),
        }
    }
    Ok(())
}

/// The digest of each value a save of `s` writes ([`reprisebus::netagent::typed_digest`]).
pub fn written_digests(s: &Settings) -> Vec<String> {
    let uuid = s.text("connection", "uuid");
    (diff(s, &BTreeSet::new()).iter())
        .filter_map(|c| match c {
            Change::Write(slot, value) => Some(typed_digest(uuid, slot, value)),
            Change::Delete(_) => None,
        })
        .collect()
}

fn typed_digest(uuid: &str, slot: &Slot, value: &str) -> String {
    reprisebus::netagent::typed_digest(uuid, &slot.setting, &slot.key, value)
}

/// With `typed`, a profile seen shared with others, only the values whose digests it holds are
/// written ([`written_digests`]). A locked keyring shows its prompt only with `prompt`, which ends
/// it early.
pub async fn save(
    conn: &zbus::Connection,
    s: &Settings,
    (owned, typed): (bool, Option<&[String]>),
    prompt: Option<Until<'_>>,
) -> Result<(), String> {
    let uuid = s.text("connection", "uuid");
    let Some(sec) = open(conn).await else {
        return match diff(s, &BTreeSet::new()).is_empty() {
            true => Ok(()),
            false => Err("no Secret Service to keep the secrets".into()),
        };
    };
    let out = apply(&sec, s, uuid, (typed, &binding(s, owned)), prompt).await;
    sec.close().await;
    out
}

/// NetworkManager folds the key it holds from the last connect into a save whose update carried
/// none. On a profile seen shared that may be another user's key, one for another target, or one
/// Saved Network Keys removed, so only a value `typed` for it is written; the box asks for the
/// rest.
async fn apply(
    sec: &Secrets,
    s: &Settings,
    uuid: &str,
    (typed, bound): (Option<&[String]>, &[Attribute]),
    mut prompt: Option<Until<'_>>,
) -> Result<(), String> {
    let query = HashMap::from([(UUID, uuid)]);
    let items = sec.search(&query, None).await.map_err(|e| e.to_string())?;
    let stored: BTreeSet<Slot> = items.iter().filter_map(slot_of).collect();
    let (id, service) = (s.text("connection", "id"), s.text(vpn::SETTING, "service-type"));
    let typed_for = |slot: &Slot, value: &str| {
        typed.is_none_or(|typed| typed.contains(&typed_digest(uuid, slot, value)))
    };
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
            Change::Write(slot, value) if !typed_for(&slot, value) => {
                (slot, Ok("not written, not typed in Network Connections"))
            }
            Change::Write(slot, value) => {
                let label = label(id, service, &slot);
                // The first write's prompt unlocks the keyring for the rest.
                let put = put(sec, (uuid, bound), &label, &slot, value, prompt.take()).await;
                (slot, put.map(|()| "written"))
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

/// A locked item stays.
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

/// A locked item stays.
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

/// [`Turn::wait`] waits on every turn taken before it, not only the last, so one dropped before its
/// own wait returned lets no later turn overtake those ahead of it.
pub struct Turn {
    before: Vec<async_channel::Receiver<()>>,
    mine: async_channel::Receiver<()>,
    _held: async_channel::Sender<()>,
    uuid: String,
    turns: Turns,
}

impl Turns {
    /// Taken before the first await, turns follow arrival order.
    pub fn take(&self, uuid: &str) -> Turn {
        let (held, mine) = async_channel::bounded(1);
        let mut lines = lock(&self.0);
        let line = lines.entry(uuid.to_owned()).or_default();
        let before = line.clone();
        line.push(mine.clone());
        Turn { before, mine, _held: held, uuid: uuid.to_owned(), turns: self.clone() }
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
        let mut lines = lock(&self.turns.0);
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
