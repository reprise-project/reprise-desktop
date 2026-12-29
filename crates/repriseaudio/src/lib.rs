//! The PipeWire side of the sound programs: a store fed by `pw-dump -m`, and the `wpctl`, `pw-cli`
//! and `pw-metadata` calls that write back.

mod channels;
pub mod meters;
mod recent;
mod scale;
pub mod sounds;

pub use channels::{Channels, Side, side};
pub use recent::{Recent, SETTLE};
pub use scale::{BOOST_TOP, Scale, percent, stepped, top};

use std::collections::{BTreeMap, BTreeSet};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use log::warn;
use reprisebus::follow::{self, Feed, Run};
use reprisefs::subprocess;
use serde_json::Value;

const NODE: &str = "PipeWire:Interface:Node";
const METADATA: &str = "PipeWire:Interface:Metadata";
const DEVICE: &str = "PipeWire:Interface:Device";
const CLIENT: &str = "PipeWire:Interface:Client";

/// Characters kept of a name, as any client of the server sets those.
pub const NAME_MAX: usize = 128;

/// reprise-rdp's sink, the default while a remote viewer listens.
pub const REMOTE_SINK: &str = "reprise-remote-client";

/// `default` metadata keys.
pub const DEFAULT_SINK: &str = "default.audio.sink";
pub const DEFAULT_SOURCE: &str = "default.audio.source";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Output,
    Input,
}

impl Direction {
    /// By the classes WirePlumber picks defaults from. A virtual source is an input; a duplex node
    /// is both.
    pub fn of_class(class: &str) -> &'static [Direction] {
        match class {
            "Audio/Sink" => &[Direction::Output],
            "Audio/Source" | "Audio/Source/Virtual" => &[Direction::Input],
            "Audio/Duplex" => &[Direction::Output, Direction::Input],
            _ => &[],
        }
    }

    /// The `default` metadata key [`set_default`] writes.
    fn configured_key(self) -> &'static str {
        match self {
            Direction::Output => "default.configured.audio.sink",
            Direction::Input => "default.configured.audio.source",
        }
    }
}

/// Sets a sink's monitor id apart from the sink's own; PipeWire ids never reach it.
const MONITOR: u32 = 1 << 31;

/// [`Snapshot::sources`] lists a sink's monitor under this id. A volume or mute written to it sets
/// `monitorVolumes` or `monitorMute`.
pub fn monitor_id(sink: u32) -> u32 {
    sink | MONITOR
}

pub fn monitored_sink(id: u32) -> Option<u32> {
    (id & MONITOR != 0).then_some(id & !MONITOR)
}

/// The id of an [`Offer`]'s device.
const NO_NODE: u32 = !MONITOR;

/// The description, else the nick, else `node.name`, as one shown line.
pub fn node_label<'a>(get: impl Fn(&str) -> Option<&'a str>) -> String {
    ["node.description", "node.nick", "node.name"]
        .iter()
        .filter_map(|key| get(key))
        .map(|s| reprisefs::names::shown_line(s, NAME_MAX))
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}

/// The cube root of the loudest of `channel_volumes` (PipeWire's are cubic), or of `volume` without
/// channels.
pub fn shown_volume(channel_volumes: &[f64], volume: Option<f64>) -> f64 {
    match channel_volumes {
        [] => volume.map_or(0.0, f64::cbrt),
        levels => levels.iter().copied().map(f64::cbrt).fold(0.0, f64::max),
    }
}

/// From a `default` metadata value, `{ "name": ... }`.
pub fn metadata_name(value: &str) -> Option<String> {
    let v: Value = serde_json::from_str(value).ok()?;
    v["name"].as_str().map(str::to_string)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: u32,
    /// `node.name`, which the default-device metadata matches on.
    pub name: String,
    /// `object.serial`, which a stream's `target.object` names.
    pub serial: Option<u64>,
    pub label: String,
    /// 0..1 linear, from the loudest channel.
    pub volume: f64,
    pub mute: bool,
    /// `device.id`; `None` for a virtual sink or filter, which cannot be switched off.
    pub card: Option<u32>,
    pub channels: Channels,
    /// `None` if the node takes its channel volumes itself.
    pub route: Option<Route>,
}

impl Device {
    /// Listed as an input; `label` is the sink's.
    pub fn is_monitor(&self) -> bool {
        monitored_sink(self.id).is_some()
    }

    /// It has no volume to set and nothing can play to it before it is the default.
    pub fn is_offer(&self) -> bool {
        self.id == NO_NODE
    }

    /// It has no card, so Disable and a card's arrival leave it alone.
    pub fn monitor_of(sink: &Device, volume: f64, mute: bool, channels: Channels) -> Device {
        Device {
            id: monitor_id(sink.id),
            volume,
            mute,
            card: None,
            channels,
            route: None,
            ..sink.clone()
        }
    }
}

/// A card's active route for one of its nodes: `device` is the `Device` object's id, `card_device`
/// the node's `card.profile.device`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub device: u32,
    pub index: u32,
    pub card_device: u32,
}

/// An output that has a sink only after its card changed to `profile` ([`Snapshot::set_default`]).
/// Its name is ours, not a `node.name`.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub device: Device,
    pub route: Route,
    pub profile: u32,
}

impl Offer {
    fn switch(&self) -> bool {
        let Route { device: card, card_device, .. } = self.route;
        let sink = move || {
            let ours = |r: Route| (r.device, r.card_device) == (card, card_device);
            (snapshot_now().sinks.into_iter()).find(|d| d.route.is_some_and(ours)).map(|d| d.name)
        };
        let done = move |took| {
            if took && let Some(name) = sink() {
                set_default(Direction::Output, &name);
            }
        };
        let write = (WPCTL, profile_args(card, self.profile));
        writer().send_checked(
            Key::Profile(card),
            write,
            Box::new(move || sink().is_some()),
            Box::new(done),
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stream {
    pub id: u32,
    /// `object.serial`, which unlike `id` is never reused.
    pub serial: Option<u64>,
    pub channels: Channels,
    /// The sink's `node.name`; `None` follows the default.
    pub target: Option<String>,
    /// The serial its `target.object` names, also one no sink has.
    pub target_serial: Option<u64>,
    /// Whether its properties name a sink (`target.object`, `node.target`), which it plays to
    /// while no `target.object` moves it.
    pub named_target: bool,
    /// `media.name` cleaned as [`App::label`] is; `None` when it only repeats the program's name.
    pub media: Option<String>,
    /// Its channels' volume, or its overall one before it has negotiated them.
    pub volume: f64,
    pub mute: bool,
    /// Plays now, where a paused or corked one idles.
    pub running: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: u32,
    /// `object.serial`: unlike `id`, a card that goes and comes back gets a new one.
    pub serial: Option<u64>,
    pub label: String,
    pub off: bool,
    /// It plays through a monitor (HDMI, DisplayPort).
    pub screen: bool,
    pub sinks: bool,
    pub sources: bool,
    pub off_index: Option<u32>,
    /// What Enable sets: the highest-priority profile but `off`, available ones first.
    pub best: Option<u32>,
}

/// A program's playback streams together, one volume per program or, split [`Snapshot::by_media`],
/// per media name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// [`App::program`]; split by media, the media name lowercased follows a U+001F.
    pub key: String,
    /// What ties a program's streams together, lowercased: the sandbox app id, else `binary/name`,
    /// else `node.name`.
    pub program: String,
    /// Without control or format characters, at most [`NAME_MAX`] long.
    pub label: String,
    /// [`Stream::media`] when split by media.
    pub media: Option<String>,
    /// Best first.
    pub icon_hints: Vec<String>,
    /// `application.process.binary`, which a `.desktop` file's `Exec` may name when nothing else matches.
    pub binary: Option<String>,
    /// Best first: each client's `pipewire.sec.pid`, then `application.process.id`.
    pub pids: Vec<u32>,
    pub streams: Vec<Stream>,
    pub volume: f64,
    pub mute: bool,
}

impl App {
    pub fn ids(&self) -> Vec<u32> {
        self.streams.iter().map(|s| s.id).collect()
    }

    /// The first stream's target; `None` follows the default.
    pub fn output(&self) -> Option<&str> {
        self.streams.first()?.target.as_deref()
    }

    /// False when the streams play to different sinks.
    pub fn settled(&self) -> bool {
        let first = self.output();
        self.streams.iter().all(|s| s.target.as_deref() == first)
    }

    /// One [`App`] per media name (without case), at its loudest stream's volume and muted when all
    /// its streams are.
    pub fn by_media(&self) -> Vec<App> {
        let mut out: Vec<App> = Vec::new();
        for s in &self.streams {
            let key = match &s.media {
                Some(m) => format!("{}\u{1f}{}", self.program, m.to_lowercase()),
                None => self.program.clone(),
            };
            match out.iter_mut().find(|a| a.key == key) {
                Some(a) => {
                    a.volume = a.volume.max(s.volume);
                    a.mute &= s.mute;
                    a.streams.push(s.clone());
                }
                None => out.push(App {
                    key,
                    media: s.media.clone(),
                    volume: s.volume,
                    mute: s.mute,
                    streams: vec![s.clone()],
                    ..self.clone()
                }),
            }
        }
        out
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub sinks: Vec<Device>,
    pub offers: Vec<Offer>,
    pub sources: Vec<Device>,
    pub default_sink: Option<String>,
    pub default_source: Option<String>,
    /// The picked default, which WirePlumber keeps even while it is gone.
    pub configured_sink: Option<String>,
    /// The picked default; WirePlumber picks `default_source` itself without one.
    pub configured_source: Option<String>,
    pub cards: Vec<Card>,
    pub apps: Vec<App>,
}

/// Every object `pw-dump` has reported, by id. `pw-dump -m` prints the full dump, then only what
/// changed, so objects are merged in.
#[derive(Debug, Default)]
pub struct Store {
    objects: BTreeMap<u32, Value>,
    /// Each node's channel shares when it was last not silent, by id.
    heard: BTreeMap<u32, Vec<f64>>,
    /// Metadata objects to read again ([`Store::reread`]): `pw-dump -m` reports a deleted entry
    /// only as `"metadata": []`, not which entries are left.
    stale: BTreeSet<u32>,
    /// Counts applied items other than clients: a one-shot dump read while this moved may be older
    /// than the store. Each one-shot `pw-dump` is itself a client that joins and leaves.
    moved: u64,
}

impl Store {
    pub fn new() -> Store {
        Store::default()
    }

    /// Merges one array from `pw-dump -m`; ignores what is not a node, device, metadata or client.
    pub fn apply(&mut self, array: &Value) {
        let Some(items) = array.as_array() else {
            return;
        };
        for item in items {
            let Some(id) = item.get("id").and_then(Value::as_u64) else {
                continue;
            };
            let id = id as u32;
            let removed = matches!(item.get("info"), Some(Value::Null));
            let moves = match self.objects.get(&id) {
                Some(stored) => stored.get("type").and_then(Value::as_str) != Some(CLIENT),
                // An unknown id's removal still runs `forget_subject`.
                None => {
                    removed
                        || matches!(
                            item.get("type").and_then(Value::as_str),
                            Some(NODE | METADATA | DEVICE)
                        )
                }
            };
            if moves {
                self.moved += 1;
            }
            if removed {
                self.objects.remove(&id);
                self.heard.remove(&id);
                self.forget_subject(id);
                continue;
            }
            match self.objects.get_mut(&id) {
                Some(stored) if stored.get("type").and_then(Value::as_str) == Some(METADATA) => {
                    merge_metadata(stored, item);
                    if stored["props"]["metadata.name"] == "default" {
                        self.stale.insert(id);
                    }
                }
                Some(stored) => merge(stored, item),
                None => {
                    let kind = item.get("type").and_then(Value::as_str);
                    if matches!(kind, Some(NODE | METADATA | DEVICE | CLIENT)) {
                        self.objects.insert(id, item.clone());
                    }
                }
            }
            self.note_heard(id);
        }
    }

    /// Since the last call.
    fn take_stale(&mut self) -> BTreeSet<u32> {
        std::mem::take(&mut self.stale)
    }

    /// `fresh` is a one-shot `pw-dump ID`'s array, which replaces the object.
    fn reread(&mut self, fresh: &Value) {
        for item in fresh.as_array().into_iter().flatten() {
            if let Some(id) = item.get("id").and_then(Value::as_u64)
                && item.get("type").and_then(Value::as_str) == Some(METADATA)
            {
                self.objects.insert(id as u32, item.clone());
            }
        }
    }

    /// Takes a one-shot `pw-dump` as the whole graph, for objects whose arrival or removal the
    /// stream never reported. False, changing nothing, when it lists no object (the run failed).
    fn resync(&mut self, arrays: &[Value]) -> bool {
        let mut fresh = Store::new();
        for array in arrays {
            fresh.apply(array);
        }
        if fresh.objects.is_empty() {
            return false;
        }
        self.objects = fresh.objects;
        let objects = &self.objects;
        self.heard.retain(|id, _| objects.contains_key(id));
        let ids: Vec<u32> = self.objects.keys().copied().collect();
        for id in ids {
            self.note_heard(id);
        }
        true
    }

    /// PipeWire drops a removed object's metadata without `pw-dump` listing it, so an id reused
    /// by the next stream would inherit its `target.object`.
    fn forget_subject(&mut self, id: u32) {
        let metadata = (self.objects.values_mut())
            .filter(|o| o.get("type").and_then(Value::as_str) == Some(METADATA))
            .filter_map(|o| o.get_mut("metadata").and_then(Value::as_array_mut));
        for entries in metadata {
            entries.retain(|e| number(&e["subject"]) != Some(id));
        }
    }

    fn note_heard(&mut self, id: u32) {
        let Some(object) = self.objects.get(&id) else {
            return;
        };
        if object.get("type").and_then(Value::as_str) != Some(NODE) {
            return;
        }
        let ch = device(id, object).channels;
        if ch.volume() > 0.0
            && let Some(shares) = ch.heard_shares()
        {
            self.heard.insert(id, shares);
        }
    }

    fn shares(&self, id: u32) -> Vec<f64> {
        self.heard.get(&id).cloned().unwrap_or_default()
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut snap = Snapshot::default();
        let mut targets = BTreeMap::new();
        for (&id, object) in &self.objects {
            match object.get("type").and_then(Value::as_str) {
                Some(NODE) => {
                    let props = &object["info"]["props"];
                    let class = props["media.class"].as_str().unwrap_or_default();
                    if class == "Stream/Output/Audio" {
                        let client = number(&props["client.id"])
                            .and_then(|c| self.objects.get(&c))
                            .filter(|c| c["type"] == CLIENT);
                        add_stream(&mut snap.apps, id, object, client, self.shares(id));
                        continue;
                    }
                    let directions = Direction::of_class(class);
                    if directions.is_empty() {
                        continue;
                    }
                    let mut d = device(id, object);
                    d.channels.shares = self.shares(id);
                    if let Some((route, port)) = self.route(object) {
                        d.route = Some(route);
                        d.label = plugged_name(port).unwrap_or(d.label);
                    }
                    for &direction in directions {
                        snap.push(direction, d.clone());
                    }
                }
                Some(DEVICE) if object["info"]["props"]["media.class"] == "Audio/Device" => {
                    let card = card(id, object);
                    snap.offers.extend(offers(&card, object));
                    snap.cards.push(card);
                }
                Some(METADATA) if object["props"]["metadata.name"] == "default" => {
                    snap.default_sink = default_name(object, DEFAULT_SINK);
                    snap.default_source = default_name(object, DEFAULT_SOURCE);
                    snap.configured_sink = default_name(object, "default.configured.audio.sink");
                    snap.configured_source =
                        default_name(object, "default.configured.audio.source");
                    targets = stream_targets(object);
                }
                _ => {}
            }
        }
        if let Some(sink) = snap.monitored_default().cloned() {
            let audio = &self.objects[&sink.id]["info"]["params"]["Props"][0];
            let (channels, raw) = channels_of(audio, "monitorVolumes");
            let mute = audio["monitorMute"].as_bool().unwrap_or(false);
            let volume = shown_volume(&raw, None);
            (snap.sources).push(Device::monitor_of(&sink, volume, mute, channels));
        }
        for s in snap.apps.iter_mut().flat_map(|a| &mut a.streams) {
            s.target_serial = targets.get(&s.id).copied();
            s.target = (s.target_serial)
                .and_then(|serial| snap.sinks.iter().find(|d| d.serial == Some(serial)))
                .map(|d| d.name.clone());
        }
        sort_apps(&mut snap.apps);
        snap
    }

    /// The active `Route` on the node's `card.profile.device`.
    fn route(&self, node: &Value) -> Option<(Route, &Value)> {
        let props = &node["info"]["props"];
        let device = number(&props["device.id"])?;
        let card_device = number(&props["card.profile.device"])?;
        let routes = self.objects.get(&device)?["info"]["params"]["Route"].as_array()?;
        let port = routes.iter().find(|r| number(&r["device"]) == Some(card_device))?;
        Some((Route { device, index: number(&port["index"])?, card_device }, port))
    }
}

/// The serial of the node each stream is moved to; `-1` (no target) is left out.
fn stream_targets(object: &Value) -> BTreeMap<u32, u64> {
    let entries = object.get("metadata").and_then(Value::as_array);
    entries
        .into_iter()
        .flatten()
        .filter(|e| e["key"] == "target.object")
        .filter_map(|e| Some((number(&e["subject"])?, serial(&e["value"])?)))
        .collect()
}

fn serial(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}

fn number(v: &Value) -> Option<u32> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok()).map(|n| n as u32)
}

impl Snapshot {
    pub fn devices(&self, direction: Direction) -> &[Device] {
        match direction {
            Direction::Output => &self.sinks,
            Direction::Input => &self.sources,
        }
    }

    pub fn push(&mut self, direction: Direction, device: Device) {
        match direction {
            Direction::Output => self.sinks.push(device),
            Direction::Input => self.sources.push(device),
        }
    }

    /// The sink `default_sink` names, else the first.
    pub fn default_output(&self) -> Option<&Device> {
        named_or_first(&self.sinks, self.default_sink.as_deref())
    }

    /// The source `default_source` names, else the first.
    pub fn default_input(&self) -> Option<&Device> {
        named_or_first(&self.sources, self.default_source.as_deref())
    }

    /// The sink `default_source` names while no source has that name; WirePlumber then records from
    /// its monitor ([`Device::monitor_of`]).
    pub fn monitored_default(&self) -> Option<&Device> {
        let name = self.default_source.as_deref()?;
        if self.sources.iter().any(|d| d.name == name) {
            return None;
        }
        self.sinks.iter().find(|d| d.name == name)
    }

    pub fn node(&self, id: u32) -> Option<(&Channels, Option<Route>)> {
        let device = self.sinks.iter().chain(&self.sources).find(|d| d.id == id);
        if let Some(d) = device {
            return Some((&d.channels, d.route));
        }
        self.apps.iter().flat_map(|a| &a.streams).find(|s| s.id == id).map(|s| (&s.channels, None))
    }

    /// The offers' devices follow the sinks.
    pub fn with_offers(mut self) -> Snapshot {
        self.sinks.extend(self.offers.iter().map(|o| o.device.clone()));
        self
    }

    /// `name` is a listed device's or an offer's, whose card changes its profile first.
    /// WirePlumber remembers both.
    pub fn set_default(&self, direction: Direction, name: &str) -> bool {
        match self.offers.iter().find(|o| o.device.name == name) {
            Some(offer) => offer.switch(),
            None => set_default(direction, name),
        }
    }

    /// One app per media name ([`App::by_media`]), so two things one program plays get a volume
    /// each.
    pub fn by_media(mut self) -> Snapshot {
        self.apps = self.apps.iter().flat_map(App::by_media).collect();
        sort_apps(&mut self.apps);
        self
    }

    /// An index into `sinks`; `None` follows the default.
    pub fn output_of(&self, app: &App) -> Option<usize> {
        let name = app.output()?;
        self.sinks.iter().position(|d| d.name == name)
    }

    /// `None` moves the streams back to the default. A sink without a serial cannot be named, so
    /// nothing moves.
    pub fn set_output(&self, app: &str, sink: Option<usize>) {
        let serial = match sink.map(|i| self.sinks.get(i).and_then(|d| d.serial)) {
            Some(None) => return,
            Some(serial) => serial,
            None => None,
        };
        for a in self.apps.iter().filter(|a| a.key == app) {
            for id in a.ids() {
                set_target(id, serial);
            }
        }
    }
}

/// Recurses into objects, so a change carrying only `info.params` leaves `info.props` alone. Arrays
/// replace wholesale, as `params.Props` always arrives complete; metadata lists do not
/// ([`merge_metadata`]).
fn merge(dst: &mut Value, src: &Value) {
    match (dst, src) {
        (Value::Object(dst), Value::Object(src)) => {
            for (key, value) in src {
                match dst.get_mut(key) {
                    Some(stored) => merge(stored, value),
                    None => {
                        dst.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (dst, src) => *dst = src.clone(),
    }
}

/// Only changed entries are reported: each replaces the one with its subject and key, and a null
/// value removes it.
fn merge_metadata(dst: &mut Value, src: &Value) {
    let mut entries = dst
        .get_mut("metadata")
        .and_then(Value::as_array_mut)
        .map(std::mem::take)
        .unwrap_or_default();
    for e in src.get("metadata").and_then(Value::as_array).into_iter().flatten() {
        entries.retain(|d| (&d["subject"], &d["key"]) != (&e["subject"], &e["key"]));
        if !e["value"].is_null() {
            entries.push(e.clone());
        }
    }
    let mut rest = src.clone();
    if let Some(o) = rest.as_object_mut() {
        o.remove("metadata");
    }
    merge(dst, &rest);
    if let Some(o) = dst.as_object_mut() {
        o.insert("metadata".into(), Value::Array(entries));
    }
}

fn named_or_first<'a>(list: &'a [Device], name: Option<&str>) -> Option<&'a Device> {
    list.get(named_index(list, name)?)
}

/// The device `name` names, else the first.
pub fn named_index(list: &[Device], name: Option<&str>) -> Option<usize> {
    name.and_then(|n| list.iter().position(|d| d.name == n))
        .or_else(|| (!list.is_empty()).then_some(0))
}

fn device(id: u32, object: &Value) -> Device {
    let props = &object["info"]["props"];
    let name = props["node.name"].as_str().unwrap_or_default();
    let label = node_label(|key| props[key].as_str());

    let audio = &object["info"]["params"]["Props"][0];
    let (channels, raw) = channels_of(audio, "channelVolumes");
    Device {
        id,
        name: name.to_string(),
        serial: serial(&props["object.serial"]),
        label,
        // A stream that has not negotiated its format reports no channels.
        volume: shown_volume(&raw, audio["volume"].as_f64()),
        mute: audio["mute"].as_bool().unwrap_or(false),
        card: number(&props["device.id"]),
        channels,
        route: None,
    }
}

/// From `Props` under `key` (`channelVolumes`, or a sink's `monitorVolumes`), with the raw volumes.
fn channels_of(audio: &Value, key: &str) -> (Channels, Vec<f64>) {
    let raw: Vec<f64> = audio[key]
        .as_array()
        .map(|channels| channels.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    let levels: Vec<f64> = raw.iter().copied().map(f64::cbrt).collect();
    let map: Vec<String> = audio["channelMap"]
        .as_array()
        .map(|m| m.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    // A map that does not name every channel names none of them.
    let map = if map.len() == levels.len() { map } else { Vec::new() };
    let channels = Channels { map, levels, shares: Vec::new() };
    (channels, raw)
}

/// Leaves out a peak meter's monitor stream, which is no program.
fn add_stream(
    apps: &mut Vec<App>,
    id: u32,
    object: &Value,
    client: Option<&Value>,
    shares: Vec<f64>,
) {
    let props = &object["info"]["props"];
    let text = |key: &str| {
        props[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
    };
    if props["stream.monitor"] == true || text("stream.monitor").as_deref() == Some("true") {
        return;
    }
    let binary = text("application.process.binary");
    let shown = |key: &str| {
        text(key).map(|s| reprisefs::names::shown_line(&s, NAME_MAX)).filter(|s| !s.is_empty())
    };
    let name = shown("application.name");
    let ids = [text("pipewire.access.portal.app_id"), text("application.id")];
    // Without an app id the executable alone would fold together programs that share an interpreter
    // (python, electron, wine).
    let program = match (ids.iter().flatten().next(), &binary, &name) {
        (Some(id), ..) => id.clone(),
        (None, None, None) => match text("node.name") {
            Some(n) => n,
            None => return,
        },
        (None, b, n) => {
            format!("{}/{}", b.as_deref().unwrap_or_default(), n.as_deref().unwrap_or_default())
        }
    }
    .to_lowercase();
    let mut v = device(id, object);
    let label = reprisefs::names::shown_line(
        name.as_deref().or(binary.as_deref()).unwrap_or(&v.label),
        NAME_MAX,
    );
    let media = shown("media.name").filter(|m| !m.eq_ignore_ascii_case(&label));
    let pids = stream_pids(props, client.map(|c| &c["info"]["props"]));
    let named_target =
        ["target.object", "node.target"].iter().any(|k| text(k).is_some_and(|t| t != "-1"));
    v.channels.shares = shares;
    let stream = Stream {
        id,
        serial: v.serial,
        channels: v.channels,
        target: None,
        target_serial: None,
        named_target,
        media,
        volume: v.volume,
        mute: v.mute,
        running: object["info"]["state"] == "running",
    };
    match apps.iter_mut().find(|a| a.key == program) {
        Some(a) => {
            a.streams.push(stream);
            for p in pids {
                if !a.pids.contains(&p) {
                    a.pids.push(p);
                }
            }
            a.volume = a.volume.max(v.volume);
            a.mute &= v.mute;
        }
        None => {
            let mut icon_hints: Vec<String> = Vec::new();
            // PipeWire spells it with a dash; pipewire-pulse passes the PulseAudio underscore through.
            let hints = [text("application.icon-name"), text("application.icon_name")]
                .into_iter()
                .chain(ids)
                .chain([binary.clone(), name.clone()]);
            // The lookup ignores case, so "Firefox" after "firefox" would only be tried twice.
            for h in hints.flatten() {
                if !icon_hints.iter().any(|o| o.eq_ignore_ascii_case(&h)) {
                    icon_hints.push(h);
                }
            }
            apps.push(App {
                key: program.clone(),
                program,
                label,
                media: None,
                icon_hints,
                binary,
                pids,
                volume: stream.volume,
                mute: stream.mute,
                streams: vec![stream],
            });
        }
    }
}

fn sort_apps(apps: &mut [App]) {
    apps.sort_by(|a, b| (a.label.to_lowercase(), &a.key).cmp(&(b.label.to_lowercase(), &b.key)));
}

/// `pipewire.sec.pid` is `pipewire-pulse` for a PulseAudio client. A sandboxed program reports its
/// pid inside the sandbox.
fn stream_pids(props: &Value, client: Option<&Value>) -> Vec<u32> {
    let reported = number(&props["application.process.id"])
        .or_else(|| client.and_then(|c| number(&c["application.process.id"])));
    let mut pids = Vec::new();
    for p in [client.and_then(|c| number(&c["pipewire.sec.pid"])), reported].into_iter().flatten() {
        if p > 0 && !pids.contains(&p) {
            pids.push(p);
        }
    }
    pids
}

fn card(id: u32, object: &Value) -> Card {
    let props = &object["info"]["props"];
    let label = ["device.description", "device.nick", "device.name"]
        .iter()
        .find_map(|key| props[*key].as_str().filter(|s| !s.is_empty()))
        .unwrap_or_default()
        .to_string();
    let params = &object["info"]["params"];
    let profiles = items(&params["EnumProfile"]);
    let is_off = |p: &Value| p["name"] == "off";
    let carries = |class: &str| {
        profiles
            .iter()
            .any(|p| p["classes"].as_array().is_some_and(|cs| cs.iter().any(|c| c[0] == class)))
    };
    let ranked = |usable: bool| {
        best_profile(profiles, |p| !is_off(p) && (!usable || p["available"] != "no"))
            .and_then(|p| number(&p["index"]))
    };
    Card {
        id,
        serial: serial(&props["object.serial"]),
        label,
        off: params["Profile"][0]["name"] == "off",
        screen: items(&params["Route"]).iter().any(|r| route_info(r, "port.type") == Some("hdmi")),
        sinks: carries("Audio/Sink"),
        sources: carries("Audio/Source"),
        off_index: profiles.iter().find(|p| is_off(p)).and_then(|p| number(&p["index"])),
        best: ranked(true).or_else(|| ranked(false)),
    }
}

fn items(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn best_profile(profiles: &[Value], usable: impl Fn(&Value) -> bool) -> Option<&Value> {
    profiles.iter().filter(|p| usable(p)).max_by_key(|p| p["priority"].as_i64().unwrap_or(0))
}

/// From `info`, which is `[COUNT, KEY, VALUE, ...]`; a DisplayPort's `port.type` is `hdmi` too.
fn route_info<'a>(route: &'a Value, key: &str) -> Option<&'a str> {
    items(&route["info"]).windows(2).find(|w| w[0] == key)?[1].as_str()
}

/// The monitor's own name and its port, as two of a kind share the name. `None` for a port that
/// does not tell.
fn plugged_name(port: &Value) -> Option<String> {
    let product = route_info(port, "device.product.name")?;
    let name = port["description"].as_str().unwrap_or_default();
    Some(reprisefs::names::shown_line(&format!("{product} ({name})"), NAME_MAX))
}

/// The ports with something plugged in, or that cannot tell, on which no sink plays yet. Only of
/// ALSA cards: the ports of a Bluetooth device are the same speakers in two qualities.
fn offers(card: &Card, object: &Value) -> Vec<Offer> {
    let info = &object["info"];
    if card.off || info["props"]["device.api"] != "alsa" {
        return Vec::new();
    }
    let params = &info["params"];
    let mut taken: Vec<&Value> = items(&params["Route"]).iter().map(|r| &r["device"]).collect();
    (items(&params["EnumRoute"]).iter())
        .filter(|r| r["direction"] == "Output" && r["available"] != "no")
        .filter_map(|port| {
            let devices = items(&port["devices"]);
            // Headphones and speakers can be two ports of one sink.
            if devices.iter().any(|d| taken.contains(&d)) {
                return None;
            }
            let profile = best_profile(items(&params["EnumProfile"]), |p| {
                items(&port["profiles"]).contains(&p["index"])
            })?;
            let sinks = items(&profile["classes"]).iter().filter(|c| c[0] == "Audio/Sink");
            let sink = sinks.flat_map(|c| items(&c[3])).find(|d| devices.contains(d))?;
            let index = number(&port["index"])?;
            taken.extend(devices);
            let name = port["description"].as_str().unwrap_or_default();
            let on_card =
                || reprisefs::names::shown_line(&format!("{} {name}", card.label), NAME_MAX);
            let device = Device {
                id: NO_NODE,
                name: format!("{}/{index}", card.id),
                serial: None,
                label: plugged_name(port).unwrap_or_else(on_card),
                volume: 0.0,
                mute: false,
                card: Some(card.id),
                channels: Channels::default(),
                route: None,
            };
            let route = Route { device: card.id, index, card_device: number(sink)? };
            Some(Offer { device, route, profile: number(&profile["index"])? })
        })
        .collect()
}

fn default_name(object: &Value, key: &str) -> Option<String> {
    object.get("metadata")?.as_array()?.iter().find(|entry| entry["key"] == key)?["value"]["name"]
        .as_str()
        .map(str::to_string)
}

/// Shared so [`Watch::stop`] can end the child at once instead of at its next write.
#[derive(Default)]
struct Pump {
    child: Mutex<Option<Child>>,
    stopped: AtomicBool,
    runs: AtomicU32,
    /// How long into a run [`Store::resync`] runs.
    resync_after: Duration,
}

pub struct Watch {
    rx: Receiver<Snapshot>,
    pump: Arc<Pump>,
}

impl Watch {
    pub fn try_recv(&self) -> Result<Snapshot, TryRecvError> {
        self.rx.try_recv()
    }

    /// Counts `pw-dump` runs: it moves when PipeWire restarts and every object is reported again.
    pub fn run(&self) -> u32 {
        self.pump.runs.load(Ordering::SeqCst)
    }

    /// The thread reaps the killed `pw-dump` and ends.
    fn stop(&self) {
        self.pump.stopped.store(true, Ordering::SeqCst);
        if let Some(c) = self.pump.child.lock().unwrap().as_mut() {
            let _ = c.kill();
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One `pw-dump` run. Empty without PipeWire.
pub fn snapshot_now() -> Snapshot {
    snapshot_within(CHILD_DEADLINE)
}

/// [`snapshot_now`], for a window that sizes itself before [`watch`] first delivers. Empty past
/// `wait`.
pub fn snapshot_within(wait: Duration) -> Snapshot {
    snapshot_of("pw-dump", wait)
}

/// A PipeWire that takes the connection and stops answering would hold its caller for good.
const CHILD_DEADLINE: Duration = Duration::from_secs(5);

fn snapshot_of(program: &str, within: Duration) -> Snapshot {
    let mut store = Store::new();
    for array in dump_once(program, within) {
        store.apply(&array);
    }
    store.snapshot()
}

/// Empty when the run fails.
fn dump_once(program: &str, within: Duration) -> Vec<Value> {
    let mut cmd = Command::new(program);
    cmd.stdout(Stdio::piped()).stderr(Stdio::null());
    let out = match subprocess::run(&mut cmd, within) {
        Ok(ran) => ran.stdout,
        Err(subprocess::Error::Spawn(_)) => return Vec::new(),
        Err(e) => {
            warn!("{program}: {e}");
            return Vec::new();
        }
    };
    serde_json::Deserializer::from_slice(out.as_bytes())
        .into_iter::<Value>()
        .map_while(Result::ok)
        .collect()
}

/// A stream that missed a node at start-up would otherwise not show it until the node changes.
const RESYNC_AFTER: Duration = Duration::from_secs(3);
/// One-shot reads tried while the stream keeps changing the store under them.
const RESYNC_TRIES: usize = 3;

/// Runs `pw-dump -m` on a thread that sends a [`Snapshot`] and wakes the loop after every array.
///
/// A `pw-dump` that exits is restarted after a pause that doubles from 2 s to a minute while runs
/// die without output. A run that prints nothing sends an empty snapshot. A missing `pw-dump` ends
/// the thread after one empty snapshot, as PipeWire is optional.
pub fn watch(waker: impl Fn() + Send + 'static) -> Watch {
    watch_program("pw-dump", RESYNC_AFTER, waker)
}

fn watch_program(
    program: &'static str,
    resync_after: Duration,
    waker: impl Fn() + Send + 'static,
) -> Watch {
    let (tx, rx) = mpsc::channel();
    let pump_state = Arc::new(Pump { resync_after, ..Pump::default() });
    let shared = pump_state.clone();
    follow::follow("reprise-pw-dump", tx, waker, move |feed| {
        match shared.stopped.load(Ordering::SeqCst) {
            true => Run::Closed,
            false => pump(program, feed, &shared),
        }
    });
    Watch { rx, pump: pump_state }
}

/// What is not UTF-8 is replaced, line by line: `pw-dump` prints a client's bytes as they are, and
/// JSON takes only UTF-8.
struct Lossy<R> {
    from: R,
    line: Vec<u8>,
    at: usize,
}

impl<R: std::io::BufRead> std::io::Read for Lossy<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.at == self.line.len() {
            let mut raw = Vec::new();
            self.from.read_until(b'\n', &mut raw)?;
            self.line = String::from_utf8_lossy(&raw).into_owned().into_bytes();
            self.at = 0;
        }
        let n = (&self.line[self.at..]).read(buf)?;
        self.at += n;
        Ok(n)
    }
}

/// The child sits in `shared` while it runs, so `stop` can kill it.
fn pump(program: &str, feed: &mut Feed<Snapshot>, shared: &Pump) -> Run {
    let mut command = Command::new(program);
    reprisefs::subprocess::die_with_thread(&mut command);
    let mut child = match command
        .arg("-m")
        .stdout(Stdio::piped())
        // Its complaints when PipeWire is down would land in the session log on every retry.
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            warn!("{program} is not installed; no audio devices");
            feed.unavailable();
            return Run::Closed;
        }
        Err(err) => {
            warn!("could not run {program}: {err}");
            return Run::Ended { delivered: false };
        }
    };
    let Some(stdout) = child.stdout.take() else {
        return Run::Ended { delivered: false };
    };
    shared.runs.fetch_add(1, Ordering::SeqCst);
    *shared.child.lock().unwrap() = Some(child);
    if shared.stopped.load(Ordering::SeqCst)
        && let Some(c) = shared.child.lock().unwrap().as_mut()
    {
        let _ = c.kill();
    }

    let store = Mutex::new(Store::new());
    let feed = Mutex::new(feed);
    let mut run = Run::Ended { delivered: false };
    let resynced = AtomicBool::new(false);
    let (ended, ending) = mpsc::channel::<()>();
    std::thread::scope(|scope| {
        let (store, feed, resynced) = (&store, &feed, &resynced);
        scope.spawn(move || {
            if ending.recv_timeout(shared.resync_after) != Err(RecvTimeoutError::Timeout) {
                return;
            }
            for _ in 0..RESYNC_TRIES {
                let before = store.lock().unwrap().moved;
                let arrays = dump_once(program, CHILD_DEADLINE);
                if matches!(ending.try_recv(), Err(TryRecvError::Disconnected)) {
                    return;
                }
                let mut store = store.lock().unwrap();
                // The one-shot may predate a change the stream applied while it ran.
                if store.moved != before {
                    continue;
                }
                if store.resync(&arrays) {
                    resynced.store(true, Ordering::SeqCst);
                    feed.lock().unwrap().send(store.snapshot());
                }
                return;
            }
        });
        let text = Lossy { from: std::io::BufReader::new(stdout), line: Vec::new(), at: 0 };
        for array in serde_json::Deserializer::from_reader(text).into_iter::<Value>() {
            match array {
                Ok(array) => {
                    let mut store = store.lock().unwrap();
                    store.apply(&array);
                    for id in store.take_stale() {
                        if let Some(fresh) = read_object(program, id) {
                            store.reread(&fresh);
                        }
                    }
                    run = Run::Ended { delivered: true };
                    feed.lock().unwrap().send(store.snapshot());
                }
                Err(err) => {
                    warn!("{program} output did not parse: {err}");
                    break;
                }
            }
        }
        drop(ended);
    });
    let feed = feed.into_inner().unwrap();

    if let Some(mut child) = shared.child.lock().unwrap().take() {
        let _ = child.kill();
        let _ = child.wait();
    }
    match run {
        Run::Ended { delivered: false } if resynced.into_inner() => Run::Ended { delivered: true },
        Run::Ended { delivered: false } if !shared.stopped.load(Ordering::SeqCst) => {
            feed.unavailable()
        }
        run => run,
    }
}

/// `None` when the run fails.
fn read_object(program: &str, id: u32) -> Option<Value> {
    let mut cmd = Command::new(program);
    cmd.arg(id.to_string()).stdout(Stdio::piped()).stderr(Stdio::null());
    match subprocess::run(&mut cmd, CHILD_DEADLINE) {
        Ok(ran) => serde_json::from_str(&ran.stdout).ok(),
        Err(e) => {
            warn!("{program} {id}: {e}");
            None
        }
    }
}

pub const WPCTL: &str = "wpctl";
pub const PW_CLI: &str = "pw-cli";
pub const PW_METADATA: &str = "pw-metadata";

/// Like every setter, queues its write and returns whether its program is installed.
pub fn set_default(direction: Direction, name: &str) -> bool {
    set_default_then(direction, name, |_| {})
}

/// [`set_default`], then `done` on the writer thread with whether the write took: `false` when the
/// `default` metadata does not name `name` within [`CONFIRM_WITHIN`], as `pw-metadata` exits 0
/// while WirePlumber has none. `done` is not called when nothing was queued, nor for a write a
/// newer one replaces.
pub fn set_default_then(
    direction: Direction,
    name: &str,
    done: impl FnOnce(bool) + Send + 'static,
) -> bool {
    let key = direction.configured_key();
    let want = name.to_string();
    let check = Box::new(move || configured(key).as_deref() == Some(want.as_str()));
    let write = (PW_METADATA, default_args(direction, name));
    writer().send_checked(Key::Default(direction), write, check, Box::new(done))
}

/// From `pw-metadata 0 KEY`.
fn configured(key: &str) -> Option<String> {
    let mut cmd = Command::new(PW_METADATA);
    cmd.args(["0", key]).stdout(Stdio::piped()).stderr(Stdio::null());
    let ran = subprocess::run(&mut cmd, CHILD_DEADLINE).ok()?;
    listed_name(&ran.stdout, key)
}

/// `out` is `pw-metadata`'s listing.
fn listed_name(out: &str, key: &str) -> Option<String> {
    let prefix = format!("key:'{key}' value:'");
    out.lines().find_map(|line| {
        let (value, _) = line.split_once(&prefix)?.1.rsplit_once("' type:")?;
        let value: Value = serde_json::from_str(value).ok()?;
        value["name"].as_str().map(str::to_string)
    })
}

/// Writes what WirePlumber writes. `wpctl set-default` would refuse a duplex node or a virtual
/// source.
fn default_args(direction: Direction, name: &str) -> Vec<String> {
    vec![
        "0".into(),
        direction.configured_key().into(),
        serde_json::json!({ "name": name }).to_string(),
        "Spa:String:JSON".into(),
    ]
}

/// `v` is linear 0..1. Each channel keeps its share of the loudest, so a balance survives.
pub fn set_volume(snap: &Snapshot, id: u32, v: f64) -> bool {
    match snap.node(id) {
        Some((ch, route)) if !ch.levels.is_empty() => write_levels(id, route, &ch.with_volume(v)),
        _ => set_flat(snap, id, v),
    }
}

/// `levels` are linear and parallel to [`Channels::levels`].
pub fn set_levels(snap: &Snapshot, id: u32, levels: &[f64]) -> bool {
    match snap.node(id) {
        Some((ch, route)) if ch.levels.len() == levels.len() && !levels.is_empty() => {
            write_levels(id, route, levels)
        }
        _ => set_flat(snap, id, levels.iter().copied().fold(0.0, f64::max)),
    }
}

/// For a node whose channels `snap` does not know. A monitor takes one level per channel of its
/// sink; with its sink gone it has nothing to set, which is no failure.
fn set_flat(snap: &Snapshot, id: u32, v: f64) -> bool {
    let Some(sink) = monitored_sink(id) else {
        return wpctl_volume(id, v);
    };
    let levels = monitor_flat_levels(snap, sink, v);
    if levels.is_empty() {
        warn!("monitor {id:#x} has no sink to set");
        return true;
    }
    write_levels(id, None, &levels)
}

/// Empty when `snap` lists no channels for the sink.
fn monitor_flat_levels(snap: &Snapshot, sink: u32, v: f64) -> Vec<f64> {
    snap.node(sink).map_or_else(Vec::new, |(ch, _)| vec![v; ch.levels.len()])
}

fn wpctl_volume(id: u32, v: f64) -> bool {
    writer().send(
        Key::Volume(id),
        WPCTL,
        vec!["set-volume".into(), id.to_string(), format!("{v:.2}")],
    )
}

/// On the card's route when the node has one.
fn write_levels(id: u32, route: Option<Route>, levels: &[f64]) -> bool {
    writer().send(Key::Volume(id), PW_CLI, levels_args(id, route, levels))
}

/// PipeWire's channel volumes are cubes of the linear levels.
fn levels_args(id: u32, route: Option<Route>, levels: &[f64]) -> Vec<String> {
    let cubes: Vec<String> = levels.iter().map(|l| format!("{:.6}", l.max(0.0).powi(3))).collect();
    if let Some(sink) = monitored_sink(id) {
        let props = format!("{{ \"monitorVolumes\": [ {} ] }}", cubes.join(", "));
        return vec!["set-param".into(), sink.to_string(), "Props".into(), props];
    }
    let props = format!("{{ \"channelVolumes\": [ {} ] }}", cubes.join(", "));
    match route {
        Some(r) => vec![
            "set-param".into(),
            r.device.to_string(),
            "Route".into(),
            format!(
                "{{ \"index\": {}, \"device\": {}, \"props\": {props}, \"save\": true }}",
                r.index, r.card_device
            ),
        ],
        None => vec!["set-param".into(), id.to_string(), "Props".into(), props],
    }
}

pub fn set_profile(card: u32, index: u32) -> bool {
    writer().send(Key::Profile(card), WPCTL, profile_args(card, index))
}

fn profile_args(card: u32, index: u32) -> Vec<String> {
    vec!["set-profile".into(), card.to_string(), index.to_string()]
}

/// `sink` is a serial; `None` goes back to the default. WirePlumber remembers the pick for the
/// program's later streams.
pub fn set_target(stream: u32, sink: Option<u64>) -> bool {
    writer().send(Key::Target(stream), PW_METADATA, target_args(stream, sink))
}

/// [`set_target`], then `done` as [`set_default_then`] calls it.
pub fn set_target_then(
    stream: u32,
    sink: Option<u64>,
    done: impl FnOnce(bool) + Send + 'static,
) -> bool {
    let args = target_args(stream, sink);
    writer().send_then(Key::Target(stream), PW_METADATA, args, Box::new(done))
}

fn target_args(stream: u32, sink: Option<u64>) -> Vec<String> {
    let (id, key) = (stream.to_string(), "target.object".to_string());
    match sink {
        Some(serial) => vec![id, key, serial.to_string(), "Spa:Id".into()],
        None => vec!["-d".into(), id, key],
    }
}

pub fn set_mute(id: u32, on: bool) -> bool {
    set_mute_then(id, on, |_| {})
}

pub fn set_mute_then(id: u32, on: bool, done: impl FnOnce(bool) + Send + 'static) -> bool {
    let (program, args) = mute_command(id, on);
    writer().send_then(Key::Mute(id), program, args, Box::new(done))
}

/// From a one-shot `pw-dump SINK`: false while its `Props` carry no `monitorMute`, None when the
/// output holds no such node.
pub fn dumped_monitor_mute(dump: &str, sink: u32) -> Option<bool> {
    let objects: Vec<Value> = serde_json::from_str(dump).ok()?;
    let node = objects.iter().find(|o| number(&o["id"]) == Some(sink))?;
    let mute = &node["info"]["params"]["Props"][0]["monitorMute"];
    Some(mute.as_bool().unwrap_or(false))
}

/// `wpctl`, or `pw-cli` setting `monitorMute` for a [`monitor_id`].
pub fn mute_command(id: u32, on: bool) -> (&'static str, Vec<String>) {
    if let Some(sink) = monitored_sink(id) {
        let props = format!("{{ \"monitorMute\": {on} }}");
        return (PW_CLI, vec!["set-param".into(), sink.to_string(), "Props".into(), props]);
    }
    let flag = if on { "1" } else { "0" };
    (WPCTL, vec!["set-mute".into(), id.to_string(), flag.into()])
}

/// A write replaces a pending one with the same key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Default(Direction),
    Volume(u32),
    Mute(u32),
    Profile(u32),
    Target(u32),
}

type Done = Box<dyn FnOnce(bool) + Send>;
/// Whether a write that exited cleanly shows in PipeWire yet.
type Check = Box<dyn Fn() -> bool + Send>;

/// How long a checked write has to show after its program exits before it counts as refused.
const CONFIRM_WITHIN: Duration = Duration::from_secs(1);
const CONFIRM_EVERY: Duration = Duration::from_millis(100);

struct Job {
    key: Key,
    program: &'static str,
    args: Vec<String>,
    check: Option<Check>,
    done: Option<Done>,
}

#[derive(Default)]
struct Queue {
    pending: Mutex<Vec<Job>>,
    ready: Condvar,
}

/// Runs one queued write at a time: of two in flight the older value could land last.
struct Writer {
    queue: Arc<Queue>,
}

impl Writer {
    /// A writer killing a program that runs past `within`.
    fn new(within: Duration) -> Writer {
        let queue = Arc::new(Queue::default());
        let shared = queue.clone();
        std::thread::spawn(move || {
            loop {
                let Job { program, args, check, done, .. } = {
                    let mut pending = shared.pending.lock().unwrap();
                    while pending.is_empty() {
                        pending = shared.ready.wait(pending).unwrap();
                    }
                    pending.remove(0)
                };
                let mut cmd = Command::new(program);
                cmd.args(&args).stdout(Stdio::null()).stderr(Stdio::null());
                let took = match subprocess::run(&mut cmd, within) {
                    Ok(ran) if !ran.status.success() => {
                        warn!("{program} {} exited with {}", args.join(" "), ran.status);
                        false
                    }
                    Ok(_) => true,
                    Err(err) => {
                        warn!("could not run {program} {}: {err}", args.join(" "));
                        false
                    }
                };
                let took = took && check.is_none_or(|c| confirmed(&*c, CONFIRM_WITHIN));
                if let Some(done) = done {
                    done(took);
                }
            }
        });
        Writer { queue }
    }

    /// Drops a pending write with the same key. Returns whether `program` is installed.
    fn send(&self, key: Key, program: &'static str, args: Vec<String>) -> bool {
        self.queue(Job { key, program, args, check: None, done: None })
    }

    fn send_then(&self, key: Key, program: &'static str, args: Vec<String>, done: Done) -> bool {
        self.queue(Job { key, program, args, check: None, done: Some(done) })
    }

    /// For a write `program` can exit 0 without making: it took once `check` holds within
    /// [`CONFIRM_WITHIN`].
    fn send_checked(
        &self,
        key: Key,
        (program, args): (&'static str, Vec<String>),
        check: Check,
        done: Done,
    ) -> bool {
        self.queue(Job { key, program, args, check: Some(check), done: Some(done) })
    }

    fn queue(&self, job: Job) -> bool {
        if !installed(job.program) {
            warn!("{} is not installed; {} not written", job.program, job.args.join(" "));
            return false;
        }
        let mut pending = self.queue.pending.lock().unwrap();
        pending.retain(|j| j.key != job.key);
        pending.push(job);
        self.queue.ready.notify_one();
        true
    }
}

fn confirmed(check: &dyn Fn() -> bool, within: Duration) -> bool {
    let until = Instant::now() + within;
    loop {
        if check() {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(CONFIRM_EVERY);
    }
}

fn writer() -> &'static Writer {
    static WRITER: OnceLock<Writer> = OnceLock::new();
    WRITER.get_or_init(|| Writer::new(CHILD_DEADLINE))
}

fn installed(program: &str) -> bool {
    match program.contains('/') {
        true => reprisexdg::program::executable(std::path::Path::new(program)),
        false => reprisexdg::program::find(program).is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus::until;

    const LONG: Duration = Duration::from_secs(60);

    const DUMP: &str = include_str!("../tests/fixtures/pw-dump.json");

    fn json(s: &str) -> Value {
        serde_json::from_str(s).expect("test json parses")
    }

    fn script(name: &str, body: &str) -> std::path::PathBuf {
        let name = format!("repriseaudio-{name}-{}", std::process::id());
        reprisebus::testbus::script(&std::env::temp_dir(), &name, body)
    }

    #[test]
    fn pump_tells_a_missing_binary_from_an_exit() {
        let (tx, rx) = mpsc::channel();
        let mut feed = Feed::new(tx, || {});
        let shared = Pump::default();
        assert_eq!(pump("reprise-no-such-pw-dump", &mut feed, &shared), Run::Closed);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [Snapshot::default()]);
        assert_eq!(pump("true", &mut feed, &shared), Run::Ended { delivered: false });
        let (tx, rx) = mpsc::channel();
        let mut feed = Feed::new(tx, || {});
        assert_eq!(pump("true", &mut feed, &shared), Run::Ended { delivered: false });
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [Snapshot::default()],
            "a run that prints nothing (PipeWire down) says there are no devices"
        );
    }

    #[test]
    fn a_run_reads_the_graph_again_after_it_starts() {
        let full = json(DUMP);
        let partial: Vec<&Value> = (full.as_array().unwrap().iter())
            .filter(|o| o["info"]["props"]["media.class"] != "Audio/Sink")
            .collect();
        let partial_path =
            std::env::temp_dir().join(format!("repriseaudio-partial-{}.json", std::process::id()));
        std::fs::write(&partial_path, serde_json::to_string(&partial).unwrap()).unwrap();
        let full_path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/pw-dump.json");
        let script = script(
            "resync",
            &format!(
                r#"if [ "$1" = -m ]; then cat {}; echo; exec sleep 30; fi; cat {full_path}"#,
                partial_path.display()
            ),
        );
        let path: &'static str = Box::leak(script.to_string_lossy().into_owned().into_boxed_str());
        let w = watch_program(path, Duration::from_millis(300), || {});
        let streamed = w.rx.recv_timeout(LONG);
        let resynced = w.rx.recv_timeout(LONG);
        let _ = std::fs::remove_file(&script);
        let _ = std::fs::remove_file(&partial_path);
        assert!(streamed.expect("the stream's dump").sinks.is_empty());
        let sinks = loaded().snapshot().sinks;
        assert!(!sinks.is_empty());
        assert_eq!(resynced.expect("the full read").sinks, sinks);
    }

    #[test]
    fn a_name_that_is_not_utf_8_leaves_the_rest_of_the_graph_in_the_list() {
        let name = "\"application.name\": \"";
        let mut odd = DUMP.replacen(name, &format!("{name}caf\u{1}"), 1).into_bytes();
        let at = odd.iter().position(|b| *b == 1).expect("a client's name");
        odd[at] = 0xe9;
        let file =
            std::env::temp_dir().join(format!("repriseaudio-odd-{}.json", std::process::id()));
        std::fs::write(&file, &odd).unwrap();
        let shown = file.display();
        let script =
            script("odd", &format!(r#"cat {shown}; if [ "$1" = -m ]; then exec sleep 30; fi"#));
        let path: &'static str = Box::leak(script.to_string_lossy().into_owned().into_boxed_str());
        let w = watch_program(path, RESYNC_AFTER, || {});
        let streamed = w.rx.recv_timeout(LONG).expect("the stream's dump");
        let mut once = Store::new();
        for array in dump_once(path, CHILD_DEADLINE) {
            once.apply(&array);
        }
        let _ = std::fs::remove_file(&script);
        let _ = std::fs::remove_file(&file);
        let sinks = loaded().snapshot().sinks;
        assert_eq!(streamed.sinks, sinks);
        assert_eq!(once.snapshot().sinks, sinks);
    }

    #[test]
    fn a_resync_lands_while_the_stream_reports_the_one_shot_client() {
        // Each one-shot `pw-dump` is a PipeWire client the stream reports coming and going.
        let full = json(DUMP);
        let partial: Vec<&Value> = (full.as_array().unwrap().iter())
            .filter(|o| o["info"]["props"]["media.class"] != "Audio/Sink")
            .collect();
        let partial_path =
            std::env::temp_dir().join(format!("repriseaudio-churn-{}.json", std::process::id()));
        std::fs::write(&partial_path, serde_json::to_string(&partial).unwrap()).unwrap();
        let full_path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/pw-dump.json");
        let client = r#"[{"id":999,"type":"PipeWire:Interface:Client","info":{"props":{"application.name":"pw-dump"}}}]"#;
        let gone = r#"[{"id":999,"info":null}]"#;
        let script = script(
            "churn",
            &format!(
                "if [ \"$1\" = -m ]; then cat {}; \
                 while :; do echo '{client}'; echo '{client}'; echo '{gone}'; sleep 0.1; done; fi\n\
                 sleep 0.25; cat {full_path}",
                partial_path.display()
            ),
        );
        let path: &'static str = Box::leak(script.to_string_lossy().into_owned().into_boxed_str());
        let w = watch_program(path, Duration::from_millis(300), || {});
        let streamed = w.rx.recv_timeout(reprisebus::testbus::CEILING);
        let resynced = w.rx.recv_timeout(reprisebus::testbus::CEILING);
        drop(w);
        let _ = std::fs::remove_file(&script);
        let _ = std::fs::remove_file(&partial_path);
        assert!(streamed.expect("the stream's dump").sinks.is_empty());
        let sinks = loaded().snapshot().sinks;
        assert!(!sinks.is_empty());
        assert_eq!(resynced.expect("the full read").sinks, sinks);
    }

    #[test]
    fn only_a_change_to_anything_but_a_client_counts_as_moved() {
        let mut store = Store::new();
        store.apply(&json(DUMP));
        let base = store.moved;
        store
            .apply(&json(r#"[{"id":999,"type":"PipeWire:Interface:Client","info":{"props":{}}}]"#));
        store.apply(&json(r#"[{"id":999,"info":{"props":{"a":"b"}}}]"#));
        store.apply(&json(r#"[{"id":999,"info":null}]"#));
        assert_eq!(store.moved, base, "client churn moves nothing");
        let stream = r#"[{"id":998,"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Stream/Input/Audio"}}}]"#;
        store.apply(&json(stream));
        assert_eq!(store.moved, base + 1, "a new stream moves the store");
        store.apply(&json(r#"[{"id":998,"info":null}]"#));
        assert_eq!(store.moved, base + 2, "its removal moves the store");
        store.apply(&json(r#"[{"id":997,"info":null}]"#));
        assert_eq!(store.moved, base + 3, "an unknown id's removal moves the store");
    }

    #[test]
    fn a_resync_whose_read_a_stream_change_overtook_reads_again() {
        let renamed = |v: &mut Value| {
            let sink = (v.as_array_mut().unwrap().iter_mut()).find(|o| o["id"] == 51).unwrap();
            sink["info"]["props"]["node.description"] = "Renamed Output".into();
        };
        let mut fresh = json(DUMP);
        renamed(&mut fresh);
        let tmp = |name: &str| {
            std::env::temp_dir().join(format!("repriseaudio-{name}-{}", std::process::id()))
        };
        let (fresh_path, mark) = (tmp("renamed.json"), tmp("renamed.mark"));
        std::fs::write(&fresh_path, fresh.to_string()).unwrap();
        let _ = std::fs::remove_file(&mark);
        let dump = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/pw-dump.json");
        let change = r#"[{"id":51,"type":"PipeWire:Interface:Node","info":{"change-mask":["props"],"props":{"node.description":"Renamed Output"}}}]"#;
        let (fresh_path_s, mark_s) = (fresh_path.display(), mark.display());
        let script = script(
            "overtaken",
            &format!(
                "if [ \"$1\" = -m ]; then cat {dump}; sleep 0.4; echo '{change}'; touch {mark_s}; exec sleep 30; fi\n\
                 if [ -e {mark_s} ]; then cat {fresh_path_s}; else sleep 0.6; cat {dump}; fi"
            ),
        );
        let path: &'static str = Box::leak(script.to_string_lossy().into_owned().into_boxed_str());
        let w = watch_program(path, Duration::from_millis(100), || {});
        let mut labels = Vec::new();
        while let Ok(snap) = w.rx.recv_timeout(Duration::from_secs(2)) {
            labels.push(snap.sinks.first().map(|d| d.label.clone()));
        }
        let _ = std::fs::remove_file(&script);
        let _ = std::fs::remove_file(&fresh_path);
        let _ = std::fs::remove_file(&mark);
        assert_eq!(
            labels.last(),
            Some(&Some("Renamed Output".to_string())),
            "the stream's rename stands, of {labels:?}"
        );
    }

    #[test]
    fn stop_kills_the_running_child() {
        let script = script("dump", "echo '[]'; exec sleep 30");
        let path: &'static str = Box::leak(script.to_string_lossy().into_owned().into_boxed_str());
        let w = watch_program(path, RESYNC_AFTER, || {});
        until("the child starts", || w.pump.child.lock().unwrap().is_some());
        w.stop();
        let end = loop {
            if let Err(e) = w.rx.recv_timeout(LONG) {
                break e;
            }
        };
        let _ = std::fs::remove_file(&script);
        assert_eq!(end, RecvTimeoutError::Disconnected, "no second run");
    }

    #[test]
    fn a_write_tells_its_caller_whether_it_took() {
        let w = Writer::new(CHILD_DEADLINE);
        let (tx, rx) = mpsc::channel();
        for (id, program) in [(1, "false"), (2, "true")] {
            let tx = tx.clone();
            assert!(w.send_then(
                Key::Volume(id),
                program,
                Vec::new(),
                Box::new(move |took| tx.send((id, took)).unwrap()),
            ));
        }
        let heard: Vec<_> = (0..2)
            .map(|_| rx.recv_timeout(Duration::from_secs(60)).expect("a write ran"))
            .collect();
        assert_eq!(heard, [(1, false), (2, true)], "a refused write says so");
    }

    #[test]
    fn writes_run_in_order_and_the_latest_value_wins() {
        let log = std::env::temp_dir().join(format!("repriseaudio-wlog-{}", std::process::id()));
        let gate = std::env::temp_dir().join(format!("repriseaudio-wgate-{}", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let _ = std::fs::remove_file(&gate);
        let script = script(
            "wpctl",
            &format!(
                r#"echo "$*" >> {}; while [ ! -e {} ]; do sleep 0.01; done"#,
                log.display(),
                gate.display()
            ),
        );
        let path: &'static str = Box::leak(script.to_string_lossy().into_owned().into_boxed_str());
        let w = Writer::new(CHILD_DEADLINE);
        let lines = || -> Vec<String> {
            std::fs::read_to_string(&log).unwrap_or_default().lines().map(str::to_string).collect()
        };
        let wait_for = |n: usize| {
            until(&format!("{n} writes ran"), || lines().len() >= n);
        };
        let volume = |v: &str| vec!["set-volume".to_string(), "51".into(), v.into()];

        assert!(w.send(Key::Volume(51), path, volume("0.55")));
        wait_for(1);
        assert!(w.send(Key::Volume(51), path, volume("0.60")));
        assert!(w.send(Key::Mute(51), path, vec!["set-mute".into(), "51".into(), "1".into()]));
        assert!(w.send(Key::Volume(51), path, volume("0.65")));
        assert!(w.send(Key::Mute(52), path, vec!["last".into()]));
        std::fs::write(&gate, "").unwrap();
        until("the last write ran", || lines().last().is_some_and(|l| l == "last"));
        assert_eq!(lines(), ["set-volume 51 0.55", "set-mute 51 1", "set-volume 51 0.65", "last"]);
        let _ = std::fs::remove_file(&script);
        let _ = std::fs::remove_file(&log);
        let _ = std::fs::remove_file(&gate);
    }

    #[test]
    fn a_pipewire_that_stops_answering_cannot_hold_a_snapshot_or_a_write() {
        let script = script("hung", "exec sleep 60");
        let path: &'static str = Box::leak(script.to_string_lossy().into_owned().into_boxed_str());
        let within = Duration::from_millis(200);
        let started = std::time::Instant::now();
        assert_eq!(snapshot_of(path, within), Snapshot::default());
        assert!(started.elapsed() < LONG / 2, "the dump was cut off");

        let w = Writer::new(within);
        let (tx, rx) = mpsc::channel();
        for id in [1, 2] {
            let tx = tx.clone();
            assert!(w.send_then(
                Key::Volume(id),
                path,
                Vec::new(),
                Box::new(move |took| tx.send((id, took)).unwrap()),
            ));
        }
        let heard: Vec<_> = (0..2).map(|_| rx.recv_timeout(LONG).expect("a write ended")).collect();
        assert_eq!(heard, [(1, false), (2, false)], "each write was cut off");
        let _ = std::fs::remove_file(&script);
    }

    #[test]
    fn a_deleted_metadata_key_goes_once_the_object_is_read_again() {
        // As PipeWire 1.6 reports `pw-metadata -d 0 default.configured.audio.sink`.
        let monitor =
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/pw-dump-m-deleted-key.json");
        let fresh =
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/pw-dump-39-after-deletion.json");
        let script = script(
            "deleted",
            &format!(
                r#"if [ "$1" = -m ]; then cat {monitor}; exec sleep 30; fi; [ "$1" = 39 ] && cat {fresh}"#
            ),
        );
        let path: &'static str = Box::leak(script.to_string_lossy().into_owned().into_boxed_str());
        let w = watch_program(path, RESYNC_AFTER, || {});
        let source = Some("alsa_input.platform-snd_aloop.0.analog-stereo".to_string());
        let after_the_deletion = (None, source);
        let mut seen = Vec::new();
        while seen.last() != Some(&after_the_deletion) {
            let Ok(snap) = w.rx.recv_timeout(LONG) else {
                panic!("(configured sink, configured source): {seen:?}");
            };
            seen.push((snap.configured_sink.clone(), snap.configured_source.clone()));
        }
        let _ = std::fs::remove_file(&script);
    }

    #[test]
    fn a_missing_writer_program_is_reported() {
        let w = Writer::new(CHILD_DEADLINE);
        assert!(!w.send(
            Key::Default(Direction::Output),
            "reprise-no-such-pw-metadata",
            default_args(Direction::Output, "speakers")
        ));
    }

    #[test]
    fn a_checked_write_took_only_once_its_check_holds() {
        let w = Writer::new(CHILD_DEADLINE);
        let (tx, rx) = mpsc::channel();
        let polls = Arc::new(AtomicU32::new(0));
        let shown_late = {
            let polls = polls.clone();
            Box::new(move || polls.fetch_add(1, Ordering::SeqCst) >= 2)
        };
        for (n, check) in [(1, shown_late as Check), (2, Box::new(|| false) as Check)] {
            let tx = tx.clone();
            let done = Box::new(move |took| tx.send((n, took)).unwrap());
            assert!(w.send_checked(Key::Volume(n), ("true", Vec::new()), check, done));
        }
        let heard: Vec<_> = (0..2)
            .map(|_| rx.recv_timeout(reprisebus::testbus::CEILING).expect("a write ended"))
            .collect();
        assert_eq!(heard, [(1, true), (2, false)], "a write that never shows counts as refused");
        assert_eq!(polls.load(Ordering::SeqCst), 3, "asked until it showed");
    }

    #[test]
    fn a_configured_default_is_read_off_the_metadata_listing() {
        let key = "default.configured.audio.sink";
        let out = "Found \"default\" metadata 38\n\
            update: id:0 key:'default.configured.audio.sink' value:'{ \"name\": \"it's\" }' type:'Spa:String:JSON'\n";
        assert_eq!(listed_name(out, key).as_deref(), Some("it's"));
        assert_eq!(listed_name(out, "default.configured.audio.source"), None);
        assert_eq!(listed_name("", key), None, "no default metadata lists nothing");
    }

    #[test]
    fn dropping_the_watch_kills_the_child() {
        let script = script("dropped", "exec sleep 600");
        let path: &'static str = Box::leak(script.to_string_lossy().into_owned().into_boxed_str());
        let w = watch_program(path, RESYNC_AFTER, || {});
        let mut pid = None;
        until("the child starts", || {
            pid = w.pump.child.lock().unwrap().as_ref().map(|c| c.id());
            pid.is_some()
        });
        let pid = pid.unwrap();
        drop(w);
        let proc = std::path::PathBuf::from(format!("/proc/{pid}"));
        until("the child is killed and reaped", || !proc.exists());
        let _ = std::fs::remove_file(&script);
    }

    fn loaded() -> Store {
        let mut store = Store::new();
        store.apply(&json(DUMP));
        store
    }

    #[test]
    fn full_dump_yields_the_dummy_sink_and_its_default() {
        let snap = loaded().snapshot();

        assert_eq!(snap.sinks.len(), 1);
        let sink = &snap.sinks[0];
        assert_eq!(sink.id, 51);
        assert_eq!(sink.name, "auto_null");
        assert_eq!(sink.label, "Dummy Output");
        assert_eq!(sink.volume, 1.0);
        assert!(!sink.mute);
        assert_eq!(sink.card, None, "a node without a device");

        assert!(snap.sources.is_empty(), "the fixture has no capture node");
        assert_eq!(snap.default_sink.as_deref(), Some("auto_null"));
        assert_eq!(snap.default_source, None);
    }

    #[test]
    fn only_nodes_devices_metadata_and_clients_are_stored() {
        let store = loaded();
        assert_eq!(store.objects.len(), 2 + 1 + 1, "the fixture's nodes, metadata and clients");
        let mut store = loaded();
        store.apply(&json(r#"[{"id": 900, "type": "PipeWire:Interface:Port", "info": {}}]"#));
        assert_eq!(store.objects.len(), 4, "a port arriving is not kept");
    }

    #[test]
    fn pump_sends_a_snapshot_only_when_it_changed() {
        let script = script("same", r"printf '[]\n[]\n'");
        let (tx, rx) = mpsc::channel();
        let mut feed = Feed::new(tx, || {});
        let run = pump(script.to_str().unwrap(), &mut feed, &Pump::default());
        assert_eq!(run, Run::Ended { delivered: true });
        assert_eq!(rx.try_iter().count(), 1);
        let _ = std::fs::remove_file(&script);
    }

    #[test]
    fn a_null_info_removes_the_object() {
        let mut store = loaded();
        store.apply(&json(r#"[{"id": 51, "info": null}]"#));

        let snap = store.snapshot();
        assert!(snap.sinks.is_empty());
        assert_eq!(snap.default_sink.as_deref(), Some("auto_null"));
    }

    #[test]
    fn a_params_only_update_keeps_the_props() {
        let mut store = loaded();
        store.apply(&json(
            r#"[{
                "id": 51,
                "type": "PipeWire:Interface:Node",
                "info": {
                    "change-mask": ["params"],
                    "params": {
                        "Props": [{ "channelVolumes": [0.262144, 0.262144], "mute": true }]
                    }
                }
            }]"#,
        ));

        let snap = store.snapshot();
        let sink = &snap.sinks[0];
        assert_eq!(sink.name, "auto_null");
        assert_eq!(sink.label, "Dummy Output");
        assert!((sink.volume - 0.64).abs() < 1e-9, "volume {}", sink.volume);
        assert!(sink.mute);
    }

    #[test]
    fn a_props_only_update_keeps_the_volumes() {
        let mut store = loaded();
        store.apply(&json(
            r#"[{
                "id": 51,
                "type": "PipeWire:Interface:Node",
                "info": {
                    "change-mask": ["props"],
                    "props": { "node.description": "Renamed Output" }
                }
            }]"#,
        ));

        let snap = store.snapshot();
        let sink = &snap.sinks[0];
        assert_eq!(sink.label, "Renamed Output");
        assert_eq!(sink.name, "auto_null", "media.class and node.name survive");
        assert_eq!(sink.volume, 1.0, "the params the update omitted survive");
    }

    #[test]
    fn metadata_updates_move_the_defaults() {
        let mut store = loaded();
        store.apply(&json(
            r#"[{
                "id": 39,
                "type": "PipeWire:Interface:Metadata",
                "props": { "metadata.name": "default" },
                "metadata": [
                    { "subject": 0, "key": "default.audio.sink", "value": { "name": "other_sink" } },
                    { "subject": 0, "key": "default.audio.source", "value": { "name": "some_mic" } },
                    { "subject": 0, "key": "default.configured.audio.sink", "value": { "name": "gone_sink" } },
                    { "subject": 0, "key": "default.configured.audio.source", "value": { "name": "some_mic" } }
                ]
            }]"#,
        ));

        let snap = store.snapshot();
        assert_eq!(snap.default_sink.as_deref(), Some("other_sink"));
        assert_eq!(snap.default_source.as_deref(), Some("some_mic"));
        assert_eq!(snap.configured_sink.as_deref(), Some("gone_sink"));
        assert_eq!(snap.configured_source.as_deref(), Some("some_mic"));
    }

    #[test]
    fn a_metadata_update_keeps_the_keys_it_does_not_name() {
        let mut store = loaded();
        store.apply(&json(
            r#"[{
                "id": 39,
                "type": "PipeWire:Interface:Metadata",
                "metadata": [
                    { "subject": 0, "key": "default.audio.source", "value": { "name": "some_mic" } }
                ]
            }]"#,
        ));
        let snap = store.snapshot();
        assert_eq!(snap.default_sink.as_deref(), Some("auto_null"));
        assert_eq!(snap.default_source.as_deref(), Some("some_mic"));

        store.apply(&json(
            r#"[{
                "id": 39,
                "type": "PipeWire:Interface:Metadata",
                "metadata": [ { "subject": 0, "key": "default.audio.source", "value": null } ]
            }]"#,
        ));
        let snap = store.snapshot();
        assert_eq!(snap.default_source, None, "a null value removes the key");
        assert_eq!(snap.default_sink.as_deref(), Some("auto_null"));
    }

    #[test]
    fn a_device_label_is_one_line_without_format_characters_and_capped() {
        let description = format!("Head\u{202e}phones\n{}", "x".repeat(4 * NAME_MAX));
        let node = serde_json::json!([{
            "id": 7,
            "type": "PipeWire:Interface:Node",
            "info": { "props": {
                "media.class": "Audio/Sink",
                "node.name": "sink",
                "node.description": description,
            } }
        }]);
        let mut store = Store::new();
        store.apply(&node);
        let label = &store.snapshot().sinks[0].label;
        assert!(label.starts_with("Headphonesxx"), "{label}");
        assert_eq!(label.chars().count(), NAME_MAX);
        let blank = serde_json::json!([{
            "id": 8,
            "type": "PipeWire:Interface:Node",
            "info": { "props": {
                "media.class": "Audio/Sink",
                "node.name": "blank",
                "node.description": "\u{200b}",
            } }
        }]);
        store.apply(&blank);
        let snap = store.snapshot();
        let blank = snap.sinks.iter().find(|d| d.id == 8).unwrap();
        assert_eq!(blank.label, "blank", "an invisible description falls back to the name");
    }

    #[test]
    fn volume_is_the_cube_root_of_the_loudest_channel() {
        let mut store = Store::new();
        store.apply(&json(
            r#"[{
                "id": 7,
                "type": "PipeWire:Interface:Node",
                "info": {
                    "props": { "media.class": "Audio/Source", "node.name": "mic" },
                    "params": {
                        "Props": [{ "channelVolumes": [0.125, 0.262144], "mute": false }]
                    }
                }
            }]"#,
        ));

        let src = &store.snapshot().sources[0];
        assert_eq!(src.label, "mic", "node.name is the last resort label");
        assert!((src.volume - 0.64).abs() < 1e-9, "volume {}", src.volume);
    }

    #[test]
    fn a_virtual_source_is_listed_and_can_be_the_default_input() {
        let mut store = Store::new();
        store.apply(&json(
            r#"[{
                "id": 7,
                "type": "PipeWire:Interface:Node",
                "info": { "props": { "media.class": "Audio/Source", "node.name": "mic" } }
            }, {
                "id": 8,
                "type": "PipeWire:Interface:Node",
                "info": { "props": { "media.class": "Audio/Source/Virtual",
                                     "node.name": "denoised", "node.description": "Noise Canceling" } }
            }, {
                "id": 39,
                "type": "PipeWire:Interface:Metadata",
                "props": { "metadata.name": "default" },
                "metadata": [{ "subject": 0, "key": "default.audio.source", "type": "Spa:String:JSON",
                               "value": { "name": "denoised" } }]
            }]"#,
        ));
        let snap = store.snapshot();
        let names: Vec<&str> = snap.sources.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["mic", "denoised"]);
        assert_eq!(snap.default_input().map(|d| d.label.as_str()), Some("Noise Canceling"));
    }

    #[test]
    fn a_duplex_node_is_listed_as_an_output_and_an_input_and_can_be_either_default() {
        let mut store = Store::new();
        store.apply(&json(
            r#"[{
                "id": 6,
                "type": "PipeWire:Interface:Node",
                "info": { "props": { "media.class": "Audio/Sink", "node.name": "speakers" } }
            }, {
                "id": 7,
                "type": "PipeWire:Interface:Node",
                "info": { "props": { "media.class": "Audio/Source", "node.name": "mic" } }
            }, {
                "id": 9,
                "type": "PipeWire:Interface:Node",
                "info": { "props": { "media.class": "Audio/Duplex", "node.name": "interface",
                                     "node.description": "Pro Interface" } }
            }, {
                "id": 39,
                "type": "PipeWire:Interface:Metadata",
                "props": { "metadata.name": "default" },
                "metadata": [{ "subject": 0, "key": "default.audio.sink", "type": "Spa:String:JSON",
                               "value": { "name": "interface" } },
                             { "subject": 0, "key": "default.audio.source", "type": "Spa:String:JSON",
                               "value": { "name": "interface" } }]
            }]"#,
        ));
        let snap = store.snapshot();
        let names = |list: &[Device]| list.iter().map(|d| d.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&snap.sinks), ["speakers", "interface"]);
        assert_eq!(names(&snap.sources), ["mic", "interface"]);
        let shown = |d: Option<&Device>| d.map(|d| (d.id, d.label.clone()));
        let interface = Some((9, "Pro Interface".to_string()));
        assert_eq!(shown(snap.default_output()), interface);
        assert_eq!(shown(snap.default_input()), interface);
    }

    fn monitored(default_source: &str) -> Snapshot {
        let mut store = Store::new();
        store.apply(&json(&format!(
            r#"[{{
                "id": 6,
                "type": "PipeWire:Interface:Node",
                "info": {{
                    "props": {{ "media.class": "Audio/Sink", "node.name": "speakers",
                               "node.description": "Speakers", "object.serial": 60,
                               "device.id": 40, "card.profile.device": 1 }},
                    "params": {{ "Props": [{{ "channelVolumes": [1.0, 1.0], "mute": false,
                                             "channelMap": ["FL", "FR"],
                                             "monitorVolumes": [0.125, 0.015625],
                                             "monitorMute": true }}] }}
                }}
            }}, {{
                "id": 7,
                "type": "PipeWire:Interface:Node",
                "info": {{ "props": {{ "media.class": "Audio/Source", "node.name": "mic" }} }}
            }}, {{
                "id": 39,
                "type": "PipeWire:Interface:Metadata",
                "props": {{ "metadata.name": "default" }},
                "metadata": [{{ "subject": 0, "key": "default.audio.source",
                               "type": "Spa:String:JSON", "value": {{ "name": "{default_source}" }} }}]
            }}]"#
        )));
        store.snapshot()
    }

    #[test]
    fn a_sink_picked_as_the_default_source_is_listed_as_its_monitor() {
        let snap = monitored("speakers");
        let names: Vec<&str> = snap.sources.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["mic", "speakers"]);
        let input = snap.default_input().unwrap();
        assert_eq!(input.id, monitor_id(6));
        assert!(input.is_monitor() && !snap.sinks[0].is_monitor());
        assert_eq!(monitored_sink(input.id), Some(6));
        assert_eq!((input.label.as_str(), input.serial), ("Speakers", Some(60)));
        assert!((input.volume - 0.5).abs() < 1e-9, "the monitor's volume, {}", input.volume);
        assert!(input.mute, "the monitor's mute");
        assert!((input.channels.levels[1] - 0.25).abs() < 1e-9);
        assert_eq!((input.card, input.route), (None, None));
        let sink = &snap.sinks[0];
        assert_eq!((sink.id, sink.volume, sink.mute), (6, 1.0, false));
        assert_eq!(snap.node(monitor_id(6)).unwrap().0, &input.channels);

        let snap = monitored("mic");
        assert_eq!(snap.sources.len(), 1, "a monitor is listed only as the default");
        assert_eq!(snap.monitored_default(), None);
    }

    #[test]
    fn a_monitors_volume_and_mute_go_to_its_sinks_monitor_props() {
        assert_eq!(
            levels_args(monitor_id(6), None, &[0.5, 0.25]),
            ["set-param", "6", "Props", r#"{ "monitorVolumes": [ 0.125000, 0.015625 ] }"#]
        );
        let (program, args) = mute_command(monitor_id(6), true);
        assert_eq!(program, PW_CLI);
        assert_eq!(args, ["set-param", "6", "Props", r#"{ "monitorMute": true }"#]);
        assert_eq!(
            mute_command(6, false),
            (WPCTL, vec!["set-mute".into(), "6".into(), "0".into()])
        );
    }

    #[test]
    fn a_monitor_without_channels_sets_one_per_sink_channel_or_nothing_once_the_sink_is_gone() {
        assert_eq!(
            monitor_flat_levels(&monitored("mic"), 6, 0.5),
            [0.5, 0.5],
            "the monitor left the snapshot; its sink has two channels"
        );
        assert_eq!(monitor_flat_levels(&Snapshot::default(), 6, 0.5), [0.0; 0]);
        let monitor = monitor_id(6);
        assert!(
            set_volume(&Snapshot::default(), monitor, 0.5),
            "a monitor whose sink is gone has nothing to set"
        );
    }

    #[test]
    fn a_sinks_monitor_mute_is_read_from_a_one_shot_dump() {
        let dump = |props: &str| {
            format!(
                r#"[{{ "id": 6, "type": "PipeWire:Interface:Node",
                       "info": {{ "params": {{ "Props": [{props}] }} }} }}]"#
            )
        };
        assert_eq!(dumped_monitor_mute(&dump(r#"{ "monitorMute": true }"#), 6), Some(true));
        assert_eq!(dumped_monitor_mute(&dump(r#"{ "mute": true }"#), 6), Some(false));
        assert_eq!(dumped_monitor_mute(&dump("{}"), 7), None, "another node");
        assert_eq!(dumped_monitor_mute("", 6), None, "pw-dump printed nothing");
    }

    #[test]
    fn a_stream_with_no_channels_yet_reports_its_overall_volume() {
        let mut store = Store::new();
        store.apply(&json(&format!(
            "[{}]",
            r#"{ "id": 90, "type": "PipeWire:Interface:Node", "info": {
                "props": { "media.class": "Stream/Output/Audio", "application.name": "Radio" },
                "params": { "Props": [{ "volume": 0.512, "channelVolumes": [], "channelMap": [] }] }
            } }"#
        )));
        let app = &store.snapshot().apps[0];
        assert!((app.volume - 0.8).abs() < 1e-9, "volume {}", app.volume);
        assert!(!app.streams[0].channels.stereo());
    }

    #[test]
    fn a_node_reports_its_channels_by_position() {
        let mut store = Store::new();
        store.apply(&json(
            r#"[{
                "id": 7,
                "type": "PipeWire:Interface:Node",
                "info": {
                    "props": { "media.class": "Audio/Sink", "node.name": "out" },
                    "params": {
                        "Props": [{ "channelVolumes": [0.512, 0.064],
                                    "channelMap": ["FL", "FR"], "mute": false }]
                    }
                }
            }, {
                "id": 8,
                "type": "PipeWire:Interface:Node",
                "info": {
                    "props": { "media.class": "Audio/Sink", "node.name": "odd" },
                    "params": {
                        "Props": [{ "channelVolumes": [0.512, 0.064],
                                    "channelMap": ["MONO"], "mute": false }]
                    }
                }
            }]"#,
        ));
        let snap = store.snapshot();
        let out = &snap.sinks[0].channels;
        assert_eq!(out.map, ["FL", "FR"]);
        assert!((out.levels[0] - 0.8).abs() < 1e-9 && (out.levels[1] - 0.4).abs() < 1e-9);
        assert!((out.balance() + 0.5).abs() < 1e-9, "the right is half the left");
        assert!(snap.sinks[1].channels.map.is_empty(), "a map short of the channels is dropped");
        assert_eq!(snap.sinks[0].route, None, "a virtual sink has no route");
    }

    #[test]
    fn a_node_turned_down_to_nothing_keeps_its_balance() {
        let node = |left: f64, right: f64| {
            json(&format!(
                r#"[{{
                    "id": 7,
                    "type": "PipeWire:Interface:Node",
                    "info": {{
                        "props": {{ "media.class": "Audio/Sink", "node.name": "out" }},
                        "params": {{
                            "Props": [{{ "channelVolumes": [{left}, {right}],
                                        "channelMap": ["FL", "FR"], "mute": false }}]
                        }}
                    }}
                }}]"#
            ))
        };
        let mut store = Store::new();
        store.apply(&node(0.512, 0.064));
        store.apply(&node(0.0, 0.0));
        let snap = store.snapshot();
        let ch = &snap.sinks[0].channels;
        assert_eq!(ch.volume(), 0.0);
        assert!((ch.balance() + 0.5).abs() < 1e-9, "the balance it had");
        let up = ch.with_volume(0.6);
        assert!(
            (up[0] - 0.6).abs() < 1e-9 && (up[1] - 0.3).abs() < 1e-9,
            "turned up, the right is half the left again: {up:?}"
        );
    }

    #[test]
    fn a_volume_write_keeps_the_balance() {
        let ch = Channels {
            map: vec!["FL".into(), "FR".into()],
            levels: vec![0.8, 0.4],
            shares: Vec::new(),
        };
        assert_eq!(
            levels_args(51, None, &ch.with_volume(0.5)),
            ["set-param", "51", "Props", r#"{ "channelVolumes": [ 0.125000, 0.015625 ] }"#]
        );
    }

    #[test]
    fn a_cards_sink_writes_its_route() {
        let mut store = Store::new();
        store.apply(&json(
            r#"[{
                "id": 54,
                "type": "PipeWire:Interface:Device",
                "info": {
                    "props": { "device.name": "alsa_card.pci", "media.class": "Audio/Device" },
                    "params": {
                        "Route": [
                            { "index": 3, "direction": "Input", "device": 2 },
                            { "index": 5, "direction": "Output", "device": 1 }
                        ]
                    }
                }
            }, {
                "id": 65,
                "type": "PipeWire:Interface:Node",
                "info": {
                    "props": { "media.class": "Audio/Sink", "node.name": "speaker",
                               "device.id": 54, "card.profile.device": 1 },
                    "params": { "Props": [{ "channelVolumes": [1.0, 1.0],
                                            "channelMap": ["FL", "FR"] }] }
                }
            }]"#,
        ));
        let snap = store.snapshot();
        let route = snap.sinks[0].route;
        assert_eq!(route, Some(Route { device: 54, index: 5, card_device: 1 }));
        assert_eq!(
            levels_args(65, route, &[0.5, 1.0]),
            [
                "set-param",
                "54",
                "Route",
                r#"{ "index": 5, "device": 1, "props": { "channelVolumes": [ 0.125000, 1.000000 ] }, "save": true }"#
            ]
        );
        let (ch, r) = snap.node(65).expect("the sink is found by id");
        assert_eq!((ch.levels.len(), r), (2, route));
    }

    const CARD: &str = r#"[{
        "id": 54,
        "type": "PipeWire:Interface:Device",
        "info": {
            "props": { "device.name": "alsa_card.pci-0000_07_00.6",
                       "device.description": "Built-in Audio",
                       "media.class": "Audio/Device", "object.serial": 71 },
            "params": {
                "EnumProfile": [
                    { "index": 0, "name": "off", "priority": 0, "available": "yes", "classes": [0] },
                    { "index": 1, "name": "HiFi (Headphones, Mic1)", "priority": 8500, "available": "no",
                      "classes": [2, ["Audio/Source", 1, "card.profile.devices", [1]],
                                     ["Audio/Sink", 1, "card.profile.devices", [3]]] },
                    { "index": 2, "name": "HiFi (Mic1, Speaker)", "priority": 8400, "available": "yes",
                      "classes": [2, ["Audio/Source", 1, "card.profile.devices", [1]],
                                     ["Audio/Sink", 1, "card.profile.devices", [0]]] },
                    { "index": 3, "name": "pro-audio", "priority": 1, "available": "unknown",
                      "classes": [1, ["Audio/Sink", 1, "card.profile.devices", [4]]] }
                ],
                "Profile": [{ "index": 2, "name": "HiFi (Mic1, Speaker)" }]
            }
        }
    }, {
        "id": 65,
        "type": "PipeWire:Interface:Node",
        "info": {
            "props": { "media.class": "Audio/Sink", "node.name": "speaker",
                       "node.description": "Speaker", "device.id": 54 },
            "params": { "Props": [{ "channelVolumes": [1.0], "mute": false }] }
        }
    }]"#;

    #[test]
    fn a_card_reports_its_state_and_its_best_profile() {
        let mut store = Store::new();
        store.apply(&json(CARD));
        let snap = store.snapshot();
        assert_eq!(snap.cards.len(), 1);
        let c = &snap.cards[0];
        assert_eq!(c.id, 54);
        assert_eq!(c.serial, Some(71));
        assert_eq!(c.label, "Built-in Audio");
        assert!(!c.off);
        assert!(c.sinks && c.sources);
        assert_eq!(c.off_index, Some(0));
        assert_eq!(c.best, Some(2));
        assert_eq!(snap.sinks[0].card, Some(54), "device.id names the card");
    }

    #[test]
    fn a_card_on_its_off_profile_is_off() {
        let mut store = Store::new();
        store.apply(&json(CARD));
        store.apply(&json(
            r#"[{ "id": 54, "info": { "params": { "Profile": [{ "index": 0, "name": "off" }] } } }]"#,
        ));
        assert!(store.snapshot().cards[0].off);
    }

    #[test]
    fn a_card_playing_through_hdmi_is_on_a_screen() {
        // Active routes as pw-dump of PipeWire 1.6.12 lists them, cut to the port.
        for (screen, info) in [
            (
                true,
                r#"[10, "port.type", "hdmi", "port.availability-group", "Legacy 3",
                    "device.icon_name", "video-display", "card.profile.port", "2",
                    "iec958.codecs.detected", "[\"PCM\"]", "audio.channels.detected", "2",
                    "audio.position.detected", "[FL,FR]", "route.hw-mute", "false",
                    "route.hw-volume", "false"]"#,
            ),
            (
                false,
                r#"[5, "port.type", "line", "port.availability-group", "Legacy 2",
                    "card.profile.port", "1", "route.hw-mute", "true",
                    "route.hw-volume", "true"]"#,
            ),
        ] {
            let mut store = Store::new();
            store.apply(&json(CARD));
            store.apply(&json(&format!(
                r#"[{{ "id": 54, "info": {{ "params": {{ "Route": [
                    {{ "index": 2, "direction": "Output", "info": {info}, "device": 8 }}] }} }} }}]"#
            )));
            assert_eq!(store.snapshot().cards[0].screen, screen, "{info}");
        }
    }

    /// The card of a computer with two monitors on HDMI, cut from a dump of PipeWire 1.6.12.
    const TWO_MONITORS: &str = include_str!("../tests/fixtures/pw-dump-two-monitors.json");

    #[test]
    fn an_output_of_a_profile_that_is_not_on_is_offered_while_something_is_plugged_in() {
        const SECOND: (&str, u32, u32) = ("HDP-V104 (HDMI / DisplayPort 2)", 5, 11);
        const HEADPHONES: (&str, u32, u32) = ("Built-in Audio Headphones", 1, 7);
        type Row = (&'static str, fn(&mut Value), &'static [(&'static str, u32, u32)]);
        let rows: [Row; 5] = [
            ("as dumped", |_| {}, &[SECOND]),
            ("unplugged", |i| i["params"]["EnumRoute"][3]["available"] = "no".into(), &[]),
            ("off", |i| i["params"]["Profile"][0]["name"] = "off".into(), &[]),
            ("bluetooth", |i| i["props"]["device.api"] = "bluez5".into(), &[]),
            (
                "headphones and a line out, two ports of one sink",
                |i| {
                    let ports = i["params"]["EnumRoute"].as_array_mut().unwrap();
                    ports[1]["available"] = "yes".into();
                    ports.push(ports[1].clone());
                },
                &[HEADPHONES, SECOND],
            ),
        ];
        for (case, change, want) in rows {
            let mut dump = json(TWO_MONITORS);
            let card = dump.as_array_mut().unwrap().iter_mut().find(|o| o["id"] == 44).unwrap();
            change(&mut card["info"]);
            let mut store = Store::new();
            store.apply(&dump);
            let snap = store.snapshot();
            assert_eq!(snap.sinks[0].label, "28E850 (HDMI / DisplayPort)", "{case}");
            let got: Vec<_> = (snap.offers.iter())
                .map(|o| (o.device.label.as_str(), o.profile, o.route.card_device))
                .collect();
            assert_eq!(got, want, "{case}");
        }
    }

    #[test]
    fn with_nothing_available_the_highest_priority_profile_is_best() {
        let mut store = Store::new();
        let none_available = CARD
            .replace(
                r#""priority": 8400, "available": "yes""#,
                r#""priority": 8400, "available": "no""#,
            )
            .replace(r#""available": "unknown""#, r#""available": "no""#);
        store.apply(&json(&none_available));
        assert_eq!(store.snapshot().cards[0].best, Some(1));
    }

    fn stream(id: u32, props: &str, volumes: &str, mute: bool) -> String {
        format!(
            r#"{{ "id": {id}, "type": "PipeWire:Interface:Node", "info": {{
                "props": {{ "media.class": "Stream/Output/Audio", {props} }},
                "params": {{ "Props": [{{ "channelVolumes": {volumes}, "mute": {mute} }}] }}
            }} }}"#
        )
    }

    #[test]
    fn playback_streams_group_into_apps() {
        let mut store = loaded();
        let firefox = r#""application.name": "Firefox", "application.process.binary": "firefox",
                         "application.icon_name": "firefox", "node.name": "Firefox""#;
        store.apply(&json(&format!(
            "[{}, {}, {}, {}]",
            stream(90, firefox, "[0.125, 0.125]", true),
            stream(91, firefox, "[0.729]", false),
            stream(
                92,
                r#""application.name": "mpv", "application.process.binary": "mpv",
                   "pipewire.access.portal.app_id": "io.mpv.Mpv""#,
                "[1.0]",
                true
            ),
            stream(93, r#""application.name": "Peak", "stream.monitor": true"#, "[1.0]", false),
        )));
        let apps = store.snapshot().apps;
        assert_eq!(apps.len(), 2, "the peak meter is left out: {apps:?}");
        let ff = &apps[0];
        assert_eq!(ff.key, "firefox/firefox");
        assert_eq!(ff.label, "Firefox");
        assert_eq!(ff.ids(), [90, 91]);
        assert!((ff.volume - 0.9).abs() < 1e-9, "the loudest: {}", ff.volume);
        assert!(!ff.mute, "one stream still plays");
        assert_eq!(ff.icon_hints, ["firefox"], "hints are not repeated");
        let mpv = &apps[1];
        assert_eq!(mpv.key, "io.mpv.mpv", "the sandbox's id comes first");
        assert_eq!(mpv.icon_hints, ["io.mpv.Mpv", "mpv"]);
        assert_eq!(mpv.binary.as_deref(), Some("mpv"));
        assert!(mpv.mute);
    }

    #[test]
    fn a_programs_streams_split_by_their_media_names() {
        let mut store = loaded();
        let play = |media: &str| {
            format!(
                r#""application.name": "pw-play", "application.process.binary": "pw-play",
                   "media.name": "{media}""#
            )
        };
        store.apply(&json(&format!(
            "[{}, {}, {}, {}]",
            stream(90, &play("I23tone"), "[1.0]", false),
            stream(91, &play("Alarm"), "[1.0]", false),
            stream(92, &play("i23TONE"), "[1.0]", false),
            stream(93, &play("PW-PLAY"), "[1.0]", false),
        )));
        let snap = store.snapshot();
        assert_eq!(snap.apps.len(), 1);
        assert_eq!(snap.apps[0].ids(), [90, 91, 92, 93]);
        let apps = snap.by_media().apps;
        let rows: Vec<(&str, Option<&str>, &str, Vec<u32>)> = (apps.iter())
            .map(|a| (a.key.as_str(), a.media.as_deref(), a.program.as_str(), a.ids()))
            .collect();
        assert_eq!(
            rows,
            [
                ("pw-play/pw-play", None, "pw-play/pw-play", vec![93]),
                ("pw-play/pw-play\u{1f}alarm", Some("Alarm"), "pw-play/pw-play", vec![91]),
                ("pw-play/pw-play\u{1f}i23tone", Some("I23tone"), "pw-play/pw-play", vec![90, 92]),
            ],
            "one name in any case is one app; the program's own name adds nothing"
        );
    }

    #[test]
    fn an_app_split_by_media_is_as_loud_as_its_loudest_stream() {
        let mut store = loaded();
        let tab =
            |media: &str| format!(r#""application.name": "Firefox", "media.name": "{media}""#);
        store.apply(&json(&format!(
            "[{}, {}, {}]",
            stream(90, &tab("Song"), "[0.125]", true),
            stream(91, &tab("Song"), "[0.729]", false),
            stream(92, &tab("News"), "[1.0]", true),
        )));
        let apps = store.snapshot().by_media().apps;
        let levels: Vec<(Option<&str>, i64, bool)> = (apps.iter())
            .map(|a| (a.media.as_deref(), (a.volume * 10.0).round() as i64, a.mute))
            .collect();
        assert_eq!(levels, [(Some("News"), 10, true), (Some("Song"), 9, false)]);
    }

    #[test]
    fn names_lose_control_and_format_characters_and_stop_at_name_max() {
        let mut store = Store::new();
        let long = "x".repeat(NAME_MAX + 40);
        store.apply(&json(&format!(
            "[{}]",
            stream(
                90,
                &format!(
                    r#""application.name": "Fire\u202efox\u0007", "media.name": "\u2066Song\ntitle\u200b{long}""#
                ),
                "[1.0]",
                false
            )
        )));
        let app = &store.snapshot().apps[0];
        assert_eq!(app.label, "Firefox");
        let media = app.streams[0].media.as_deref().unwrap();
        assert!(media.starts_with("Songtitlexx"), "{media:?}");
        assert_eq!(media.chars().count(), NAME_MAX);
    }

    fn client(id: u32, props: &str) -> String {
        format!(
            r#"{{ "id": {id}, "type": "PipeWire:Interface:Client", "info": {{ "props": {{ {props} }} }} }}"#
        )
    }

    #[test]
    fn a_stream_carries_its_clients_socket_pid_then_its_own() {
        let mut store = Store::new();
        store.apply(&json(&format!(
            "[{}, {}, {}, {}, {}]",
            client(
                40,
                r#""pipewire.sec.pid": 190459, "pipewire.sec.flatpak": true,
                   "application.process.binary": "wine-preloader", "application.process.id": "327""#
            ),
            stream(
                90,
                r#""application.name": "World of Warcraft", "client.id": 40"#,
                "[1.0]",
                false
            ),
            client(41, r#""pipewire.sec.pid": 4200"#),
            stream(
                91,
                r#""application.name": "Brave", "application.process.binary": "brave",
                   "application.process.id": "4312", "client.id": "41""#,
                "[1.0]",
                false
            ),
            stream(92, r#""application.name": "Bare""#, "[1.0]", false),
        )));
        let pids: Vec<(String, Vec<u32>)> =
            store.snapshot().apps.into_iter().map(|a| (a.label, a.pids)).collect();
        assert_eq!(
            pids,
            [
                ("Bare".into(), vec![]),
                ("Brave".into(), vec![4200, 4312]),
                ("World of Warcraft".into(), vec![190459, 327]),
            ]
        );
    }

    #[test]
    fn programs_sharing_an_executable_stay_apart() {
        let mut store = Store::new();
        let electron = |name: &str| {
            format!(r#""application.name": "{name}", "application.process.binary": "electron34""#)
        };
        store.apply(&json(&format!(
            "[{}, {}, {}]",
            stream(90, &electron("Code - OSS"), "[1.0]", false),
            stream(91, &electron("Signal"), "[1.0]", false),
            stream(92, &electron("Signal"), "[1.0]", false)
        )));
        let apps = store.snapshot().apps;
        let rows: Vec<(&str, Vec<u32>)> =
            apps.iter().map(|a| (a.label.as_str(), a.ids())).collect();
        assert_eq!(rows, [("Code - OSS", vec![90]), ("Signal", vec![91, 92])]);
    }

    #[test]
    fn a_stream_going_away_leaves_its_app() {
        let mut store = loaded();
        let props = r#""application.name": "Game""#;
        store.apply(&json(&format!(
            "[{}, {}]",
            stream(90, props, "[1.0]", false),
            stream(91, props, "[1.0]", false)
        )));
        store.apply(&json(r#"[{"id": 90, "info": null}]"#));
        assert_eq!(store.snapshot().apps[0].ids(), [91]);
        store.apply(&json(r#"[{"id": 91, "info": null}]"#));
        assert!(store.snapshot().apps.is_empty());
    }

    #[test]
    fn a_removed_streams_target_does_not_pass_to_the_next_stream_with_its_id() {
        let mut store = loaded();
        let serial = store.snapshot().sinks[0].serial.expect("the sink has a serial");
        store.apply(&json(&format!(
            "[{}]",
            stream(90, r#""application.name": "Game""#, "[1.0]", false)
        )));
        store.apply(&json(&format!(
            r#"[{{ "id": 39, "type": "PipeWire:Interface:Metadata", "metadata": [
                {{ "subject": 90, "key": "target.object", "type": "Spa:Id", "value": {serial} }}
            ] }}]"#
        )));
        assert_eq!(store.snapshot().apps[0].streams[0].target_serial, Some(serial));
        store.apply(&json(r#"[{"id": 90, "info": null}]"#));
        store.apply(&json(
            r#"[{ "id": 39, "type": "PipeWire:Interface:Metadata", "metadata": [] }]"#,
        ));
        store.apply(&json(&format!(
            "[{}]",
            stream(90, r#""application.name": "Music""#, "[1.0]", false)
        )));
        let music = &store.snapshot().apps[0];
        assert_eq!(music.label, "Music");
        assert_eq!(music.streams[0].target_serial, None);
    }

    #[test]
    fn a_stream_naming_a_sink_in_its_properties_is_told_apart() {
        let mut store = loaded();
        store.apply(&json(&format!(
            "[{}, {}, {}]",
            stream(90, r#""application.name": "a", "target.object": "speakers""#, "[1.0]", false),
            stream(91, r#""application.name": "b", "node.target": "-1""#, "[1.0]", false),
            stream(92, r#""application.name": "c""#, "[1.0]", false)
        )));
        let named: Vec<bool> =
            (store.snapshot().apps.iter()).map(|a| a.streams[0].named_target).collect();
        assert_eq!(named, [true, false, false]);
    }

    #[test]
    fn apps_sort_by_label() {
        let mut store = Store::new();
        store.apply(&json(&format!(
            "[{}, {}]",
            stream(90, r#""application.name": "zoom""#, "[1.0]", false),
            stream(91, r#""application.name": "Audacious""#, "[1.0]", false)
        )));
        let labels: Vec<String> = store.snapshot().apps.into_iter().map(|a| a.label).collect();
        assert_eq!(labels, ["Audacious", "zoom"]);
    }

    #[test]
    fn a_streams_target_object_names_its_sink() {
        // Serials arrive as numbers or strings.
        let mut store = loaded();
        let props = r#""application.name": "Game""#;
        store.apply(&json(&format!(
            "[{}, {}, {}]",
            stream(90, props, "[1.0]", false),
            stream(91, r#""application.name": "Music""#, "[1.0]", false),
            stream(92, r#""application.name": "Call""#, "[1.0]", false)
        )));
        let serial = store.snapshot().sinks[0].serial.expect("the sink has a serial");
        store.apply(&json(&format!(
            r#"[{{
                "id": 39,
                "type": "PipeWire:Interface:Metadata",
                "metadata": [
                    {{ "subject": 90, "key": "target.object", "type": "Spa:Id", "value": {serial} }},
                    {{ "subject": 91, "key": "target.object", "type": "Spa:Id", "value": "-1" }},
                    {{ "subject": 92, "key": "target.object", "type": "Spa:Id", "value": "9999" }}
                ]
            }}]"#
        )));
        let snap = store.snapshot();
        let output = |label: &str| {
            let app = snap.apps.iter().find(|a| a.label == label).expect("app");
            app.output().map(str::to_string)
        };
        assert_eq!(output("Game").as_deref(), Some("auto_null"));
        let game = snap.apps.iter().find(|a| a.label == "Game").expect("app");
        assert_eq!(snap.output_of(game), Some(0), "the first sink");
        assert_eq!(output("Music"), None);
        assert_eq!(output("Call"), None);
        let target_serial = |label: &str| {
            let app = snap.apps.iter().find(|a| a.label == label).expect("app");
            app.streams[0].target_serial
        };
        assert_eq!(target_serial("Game"), Some(serial));
        assert_eq!(target_serial("Music"), None);
        assert_eq!(target_serial("Call"), Some(9999), "kept with no sink to name");

        store.apply(&json(
            r#"[{ "id": 39, "type": "PipeWire:Interface:Metadata",
                  "metadata": [ { "subject": 90, "key": "target.object", "value": null } ] }]"#,
        ));
        assert_eq!(store.snapshot().apps[1].output(), None, "a removed target follows the default");
    }

    #[test]
    fn streams_on_different_sinks_are_not_settled() {
        let stream = |id, target: Option<&str>| Stream {
            id,
            target: target.map(String::from),
            volume: 1.0,
            ..Default::default()
        };
        let app = |streams| App {
            key: "game".into(),
            program: "game".into(),
            label: "Game".into(),
            streams,
            volume: 1.0,
            ..Default::default()
        };
        let one = app(vec![stream(90, Some("a")), stream(91, Some("a"))]);
        assert!(one.settled());
        let apart = app(vec![stream(90, Some("a")), stream(91, None)]);
        assert!(!apart.settled());
    }

    #[test]
    fn a_target_is_set_by_serial_and_removed_for_the_default() {
        assert_eq!(target_args(90, Some(57)), ["90", "target.object", "57", "Spa:Id"]);
        assert_eq!(target_args(90, None), ["-d", "90", "target.object"]);
    }

    #[test]
    fn a_default_is_configured_by_name_for_its_direction() {
        assert_eq!(
            default_args(Direction::Output, "duplex"),
            ["0", "default.configured.audio.sink", r#"{"name":"duplex"}"#, "Spa:String:JSON"]
        );
        assert_eq!(
            default_args(Direction::Input, r#"odd "name""#)[1..3],
            ["default.configured.audio.source", r#"{"name":"odd \"name\""}"#]
        );
    }
}
