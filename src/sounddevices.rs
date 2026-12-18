//! The default sound devices as the PipeWire watch thread reports them: their names
//! on the volume and mic panels, and the volume panel when the default output moves to another
//! device. The first default seen and a default announced again show nothing; neither does a new
//! default input, a switch to or from the remote client's sink, or a default taken within
//! [`SETTLE`] of PipeWire starting or going empty, while WirePlumber may pick a stand-in before the
//! configured device is back.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use pipewire::spa::pod::{Value, ValueArray};
use pipewire::spa::sys as spa_sys;
use repriseaudio::{Channels, Device, Direction, Snapshot};
use smithay::reexports::calloop::LoopHandle;
use smithay::reexports::calloop::channel::{self, Event, Sender};

use crate::compositor::State;
use crate::media::Report;

const SETTLE: Duration = Duration::from_secs(5);

/// The default devices' names as the sound programs show them, and the output last taken as the default.
#[derive(Debug, Default)]
pub struct SoundDevices {
    /// The default output's `node.name`, once one was seen.
    output: Option<String>,
    output_label: Option<String>,
    input_label: Option<String>,
    /// The default input's [`repriseaudio::monitor_id`] and mute, while it is a sink's monitor.
    input_monitor: Option<(u32, bool)>,
    /// The PipeWire connection the last snapshot came from.
    run: Option<u32>,
    /// Until when a new default output shows no panel.
    quiet_until: Option<Instant>,
}

/// The device `name` names; none when it names no listed one.
fn by_name<'a>(list: &'a [Device], name: Option<&str>) -> Option<&'a Device> {
    name.and_then(|n| list.iter().find(|d| d.name == n))
}

impl SoundDevices {
    /// Take `snap`, from PipeWire connection `run`, at `now`; the volume report to show when its
    /// default output is another device than the last one seen.
    pub fn take(&mut self, snap: &Snapshot, run: u32, now: Instant) -> Option<Report> {
        let sink = by_name(&snap.sinks, snap.default_sink.as_deref());
        self.output_label = sink.map(|d| d.label.clone());
        let source = by_name(&snap.sources, snap.default_source.as_deref());
        self.input_label = source.map(|d| match d.is_monitor() {
            true => reprisekit::tr!("osd-monitor-of", device = d.label.as_str()),
            false => d.label.clone(),
        });
        self.input_monitor = source.filter(|d| d.is_monitor()).map(|d| (d.id, d.mute));
        if self.run != Some(run) || snap.sinks.is_empty() {
            self.run = Some(run);
            self.quiet_until = Some(now + SETTLE);
        }
        // A default naming a sink not reported yet waits for it.
        let sink = sink?;
        let last = self.output.replace(sink.name.clone())?;
        let quiet = self.quiet_until.is_some_and(|t| now < t);
        let remote = last == repriseaudio::REMOTE_SINK || sink.name == repriseaudio::REMOTE_SINK;
        (last != sink.name && !quiet && !remote).then(|| Report::Volume {
            level: sink.volume,
            muted: sink.mute,
            device: Some(sink.label.clone()),
        })
    }

    /// The mic mute key's write while the default input is a sink's monitor: its id and the mute to
    /// set instead of the sink's own. The mute flips here, so a second press before PipeWire's
    /// `Props` echo unmutes.
    pub fn toggle_input_monitor(&mut self) -> Option<(u32, bool)> {
        let (id, muted) = self.input_monitor.as_mut()?;
        *muted = !*muted;
        Some((*id, *muted))
    }

    /// `r` naming the device it is about, when it names none yet.
    pub fn named(&self, r: Report) -> Report {
        match r {
            Report::Volume {
                level,
                muted,
                device: None,
            } => Report::Volume {
                level,
                muted,
                device: self.output_label.clone(),
            },
            Report::Mic {
                muted,
                device: None,
            } => Report::Mic {
                muted,
                device: self.input_label.clone(),
            },
            r => r,
        }
    }
}

/// A snapshot of the sound devices and the PipeWire connection it came from.
pub(crate) type Sent = (u32, Snapshot);

/// The sender a PipeWire watch thread reports the sound devices on; the event loop takes each.
pub(crate) fn on_loop(handle: &LoopHandle<'static, State>) -> Option<Sender<Sent>> {
    let (tx, rx) = channel::channel::<Sent>();
    let added = handle.insert_source(rx, |event, _, state| {
        let Event::Msg((run, snap)) = event else {
            return;
        };
        let devices = &mut state.key_input.media.devices;
        if let Some(r) = devices.take(&snap, run, Instant::now()) {
            log::debug!("sound devices: {r:?}");
            state.show_osd(&r);
        }
    });
    added
        .inspect_err(|e| log::warn!("sound devices: {}", e.error))
        .ok()
        .map(|_| tx)
}

/// One PipeWire connection's sinks and sources, as their node globals, info and `Props` report
/// them, and the `default` metadata's picks.
#[derive(Default)]
pub(crate) struct Nodes {
    nodes: BTreeMap<u32, Node>,
    default_sink: Option<String>,
    default_source: Option<String>,
    last: Option<Snapshot>,
}

struct Node {
    /// The lists it is shown in: both for a duplex node.
    directions: &'static [Direction],
    name: String,
    label: String,
    /// The shown volume and mute, once the node's `Props` arrived.
    level: Option<(f64, bool)>,
    /// A sink's monitor volume and mute, from the same `Props`.
    monitor: Option<(f64, bool)>,
    /// Whether everything the node sends on subscribing arrived, so one without `Props` is listed.
    settled: bool,
}

impl Nodes {
    /// Node `id`, listed in `directions`, with props `get`, from its global or its info.
    pub fn node<'a>(
        &mut self,
        id: u32,
        directions: &'static [Direction],
        get: impl Fn(&str) -> Option<&'a str>,
    ) {
        let node = self.nodes.entry(id).or_insert(Node {
            directions,
            name: String::new(),
            label: String::new(),
            level: None,
            monitor: None,
            settled: false,
        });
        node.name = get("node.name").unwrap_or_default().to_string();
        node.label = repriseaudio::node_label(get);
    }

    /// Node `id`'s `Props` param; one without a volume or mute is skipped.
    pub fn props(&mut self, id: u32, props: &Value) {
        let Some(n) = self.nodes.get_mut(&id) else {
            return;
        };
        let (level, monitor) = levels_of(props);
        if level.is_some() {
            n.level = level;
        }
        if monitor.is_some() {
            n.monitor = monitor;
        }
    }

    /// Node `id` sent all it sends on subscribing; without `Props` it is listed at volume 0, as the
    /// sound programs list it.
    pub fn settled(&mut self, id: u32) {
        if let Some(n) = self.nodes.get_mut(&id) {
            n.settled = true;
        }
    }

    pub fn remove(&mut self, id: u32) {
        self.nodes.remove(&id);
    }

    /// A `default` metadata property on subject 0; no `key` clears them all.
    pub fn metadata(&mut self, key: Option<&str>, value: Option<&str>) {
        let name = value.and_then(repriseaudio::metadata_name);
        match key {
            None => (self.default_sink, self.default_source) = (None, None),
            Some(repriseaudio::DEFAULT_SINK) => self.default_sink = name,
            Some(repriseaudio::DEFAULT_SOURCE) => self.default_source = name,
            Some(_) => {}
        }
    }

    /// The snapshot to send when it differs from the last one sent.
    pub fn changed(&mut self) -> Option<Snapshot> {
        let now = self.snapshot();
        (self.last.as_ref() != Some(&now)).then(|| {
            self.last = Some(now.clone());
            now
        })
    }

    /// The nodes whose `Props` arrived or that settled without, so a default naming one still
    /// without a volume waits for it.
    fn snapshot(&self) -> Snapshot {
        let mut snap = Snapshot {
            default_sink: self.default_sink.clone(),
            default_source: self.default_source.clone(),
            ..Snapshot::default()
        };
        for (&id, n) in &self.nodes {
            if n.level.is_none() && !n.settled {
                continue;
            }
            let (volume, mute) = n.level.unwrap_or((0.0, false));
            let device = Device {
                id,
                name: n.name.clone(),
                serial: None,
                label: n.label.clone(),
                volume,
                mute,
                card: None,
                channels: Channels::default(),
                route: None,
            };
            for &direction in n.directions {
                snap.push(direction, device.clone());
            }
        }
        if let Some(sink) = snap.monitored_default().cloned() {
            let (volume, mute) = (self.nodes.get(&sink.id))
                .and_then(|n| n.monitor)
                .unwrap_or((0.0, false));
            let monitor = Device::monitor_of(&sink, volume, mute, Channels::default());
            snap.sources.push(monitor);
        }
        snap
    }
}

/// A shown volume and mute.
type Level = (f64, bool);

/// The shown volume and mute in a node's `Props` param, and its monitor's, as `repriseaudio`
/// reads them off `pw-dump`.
fn levels_of(props: &Value) -> (Option<Level>, Option<Level>) {
    let Value::Object(o) = props else {
        return (None, None);
    };
    let (mut channels, mut volume, mut mute) = (None, None, None);
    let (mut monitor_channels, mut monitor_mute) = (None, None);
    let floats = |v: &[f32]| v.iter().map(|&c| f64::from(c)).collect::<Vec<_>>();
    for p in &o.properties {
        match (p.key, &p.value) {
            (spa_sys::SPA_PROP_channelVolumes, Value::ValueArray(ValueArray::Float(v))) => {
                channels = Some(floats(v));
            }
            (spa_sys::SPA_PROP_volume, Value::Float(v)) => volume = Some(f64::from(*v)),
            (spa_sys::SPA_PROP_mute, Value::Bool(m)) => mute = Some(*m),
            (spa_sys::SPA_PROP_monitorVolumes, Value::ValueArray(ValueArray::Float(v))) => {
                monitor_channels = Some(floats(v));
            }
            (spa_sys::SPA_PROP_monitorMute, Value::Bool(m)) => monitor_mute = Some(*m),
            _ => {}
        }
    }
    let level = |channels: Option<Vec<f64>>, volume: Option<f64>, mute: Option<bool>| {
        (channels.is_some() || volume.is_some() || mute.is_some()).then(|| {
            let shown = repriseaudio::shown_volume(channels.as_deref().unwrap_or_default(), volume);
            (shown, mute.unwrap_or(false))
        })
    };
    (
        level(channels, volume, mute),
        level(monitor_channels, None, monitor_mute),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str, label: &str, volume: f64, mute: bool) -> Device {
        Device {
            id: 0,
            name: name.into(),
            serial: None,
            label: label.into(),
            volume,
            mute,
            card: None,
            channels: Default::default(),
            route: None,
        }
    }

    fn snap(default_sink: &str, default_source: &str) -> Snapshot {
        Snapshot {
            sinks: vec![
                device("speakers", "Speakers", 0.5, false),
                device("bluez_output.headset", "WH-1000XM4", 0.3, true),
                device(repriseaudio::REMOTE_SINK, "Remote client", 1.0, false),
            ],
            sources: vec![
                device("mic", "Built-in Microphone", 1.0, false),
                device("bluez_input.headset", "WH-1000XM4", 1.0, false),
            ],
            default_sink: Some(default_sink.into()),
            default_source: Some(default_source.into()),
            ..Default::default()
        }
    }

    /// [`SoundDevices`] fed snapshots of one PipeWire connection at times counted from its start.
    struct Feed {
        devices: SoundDevices,
        start: Instant,
        run: u32,
    }

    impl Feed {
        fn new() -> Feed {
            Feed {
                devices: SoundDevices::default(),
                start: Instant::now(),
                run: 1,
            }
        }

        /// Speakers as the default, taken past the start-up window.
        fn settled() -> Feed {
            let mut f = Feed::new();
            f.take(0, &snap("speakers", "mic"));
            f
        }

        fn take(&mut self, secs: u64, snap: &Snapshot) -> Option<Report> {
            let now = self.start + Duration::from_secs(secs);
            self.devices.take(snap, self.run, now)
        }
    }

    const LATER: u64 = 6;

    fn volume(level: f64, muted: bool, device: &str) -> Option<Report> {
        Some(Report::Volume {
            level,
            muted,
            device: Some(device.into()),
        })
    }

    #[test]
    fn the_first_default_and_the_same_one_again_show_no_panel() {
        let mut f = Feed::new();
        assert_eq!(f.take(0, &Snapshot::default()), None, "PipeWire not up yet");
        assert_eq!(
            f.take(0, &snap("speakers", "mic")),
            None,
            "the session's first default"
        );
        assert_eq!(
            f.take(LATER, &snap("speakers", "mic")),
            None,
            "announced again"
        );
        let mut louder = snap("speakers", "mic");
        louder.sinks[0].volume = 0.9;
        assert_eq!(
            f.take(LATER, &louder),
            None,
            "a level change on the same output"
        );
    }

    #[test]
    fn a_new_default_output_shows_one_volume_panel_naming_it() {
        let mut f = Feed::settled();
        let headset = snap("bluez_output.headset", "bluez_input.headset");
        assert_eq!(
            f.take(LATER, &headset),
            volume(0.3, true, "WH-1000XM4"),
            "a headset taking both devices shows the output's panel"
        );
        assert_eq!(f.take(LATER, &headset), None, "once");
        assert!(
            f.take(LATER, &snap("speakers", "mic")).is_some(),
            "and back"
        );
    }

    #[test]
    fn a_new_default_input_alone_shows_no_panel() {
        let mut f = Feed::settled();
        assert_eq!(
            f.take(LATER, &snap("speakers", "bluez_input.headset")),
            None
        );
    }

    #[test]
    fn a_default_naming_a_sink_not_reported_yet_waits_for_it() {
        let mut f = Feed::settled();
        let mut early = snap("hdmi", "mic");
        assert_eq!(f.take(LATER, &early), None);
        early.sinks.push(device("hdmi", "HDMI Output", 0.7, false));
        assert_eq!(f.take(LATER, &early), volume(0.7, false, "HDMI Output"));
    }

    #[test]
    fn defaults_taken_while_pipewire_comes_back_show_no_panel() {
        let mut f = Feed::new();
        f.take(0, &snap("bluez_output.headset", "mic"));
        f.run = 2;
        let back = 60;
        assert_eq!(f.take(back, &Snapshot::default()), None, "PipeWire gone");
        assert_eq!(
            f.take(back + 1, &snap("speakers", "mic")),
            None,
            "a stand-in default"
        );
        let headset = snap("bluez_output.headset", "mic");
        assert_eq!(f.take(back + 4, &headset), None, "the headset back");
        assert_eq!(
            f.take(back + 4 + LATER, &snap("speakers", "mic")),
            volume(0.5, false, "Speakers"),
            "a switch once settled"
        );
    }

    #[test]
    fn a_new_run_alone_starts_the_quiet_window() {
        let mut f = Feed::settled();
        f.run = 2;
        assert_eq!(f.take(100, &snap("bluez_output.headset", "mic")), None);
        assert!(f.take(100 + LATER, &snap("speakers", "mic")).is_some());
    }

    #[test]
    fn the_remote_client_sink_taking_and_giving_back_the_default_shows_no_panel() {
        let mut f = Feed::settled();
        assert_eq!(f.take(LATER, &snap(repriseaudio::REMOTE_SINK, "mic")), None);
        assert_eq!(f.take(LATER + 30, &snap("speakers", "mic")), None);
        assert!(
            f.take(LATER + 30, &snap("bluez_output.headset", "mic"))
                .is_some()
        );
    }

    #[test]
    fn key_reports_name_the_exact_default_output_and_input() {
        let mut f = Feed::new();
        let unnamed = Report::Volume {
            level: 0.5,
            muted: false,
            device: None,
        };
        assert_eq!(
            f.devices.named(unnamed.clone()),
            unnamed,
            "no devices known"
        );
        f.take(0, &snap("bluez_output.headset", "mic"));
        assert_eq!(
            f.devices.named(unnamed.clone()),
            volume(0.5, false, "WH-1000XM4").unwrap()
        );
        let mic = |device: Option<&str>| Report::Mic {
            muted: true,
            device: device.map(str::to_string),
        };
        assert_eq!(f.devices.named(mic(None)), mic(Some("Built-in Microphone")));
        f.take(0, &snap("gone", "gone"));
        assert_eq!(
            f.devices.named(unnamed.clone()),
            unnamed,
            "no first-sink stand-in"
        );
        assert_eq!(f.devices.named(mic(None)), mic(None));
        let kbd = Report::Kbd { level: 0.5 };
        assert_eq!(f.devices.named(kbd.clone()), kbd);
    }

    fn props_pod(channels: &[f32], volume: Option<f32>, mute: bool) -> Value {
        use pipewire::spa::pod::{Object, Property};
        let mut properties = vec![
            Property::new(
                spa_sys::SPA_PROP_channelVolumes,
                Value::ValueArray(ValueArray::Float(channels.to_vec())),
            ),
            Property::new(spa_sys::SPA_PROP_mute, Value::Bool(mute)),
        ];
        if let Some(v) = volume {
            properties.push(Property::new(spa_sys::SPA_PROP_volume, Value::Float(v)));
        }
        Value::Object(Object {
            type_: spa_sys::SPA_TYPE_OBJECT_Props,
            id: spa_sys::SPA_PARAM_Props,
            properties,
        })
    }

    /// `props` as a `pw-dump` node of `class`, with `Props` of channel volumes `channels`.
    fn dumped(
        id: u32,
        class: &str,
        props: &[(&str, &str)],
        channels: &[f32],
        mute: bool,
    ) -> String {
        let props: Vec<String> = (props.iter())
            .map(|(k, v)| format!("{k:?}: {v:?}"))
            .chain([format!("\"media.class\": {class:?}")])
            .collect();
        format!(
            r#"{{ "id": {id}, "type": "PipeWire:Interface:Node", "info": {{
                "props": {{ {} }},
                "params": {{ "Props": [{{ "channelVolumes": {channels:?}, "mute": {mute} }}] }} }} }}"#,
            props.join(", ")
        )
    }

    #[test]
    fn the_native_watch_names_and_levels_a_device_as_the_sound_programs_do() {
        let long = "n".repeat(repriseaudio::NAME_MAX + 10);
        let cases: [&[(&str, &str)]; 4] = [
            &[
                ("node.name", "alsa_output.pci"),
                ("node.nick", "HDA"),
                ("node.description", "Built-in Audio"),
            ],
            &[
                ("node.name", "bluez_output.headset"),
                ("node.nick", "WH-1000XM4"),
                ("node.description", ""),
            ],
            &[
                ("node.name", "denoised"),
                ("node.description", "Noise\tCanceling\n"),
            ],
            &[("node.name", &long)],
        ];
        let channels = [0.125, 0.262144];
        let mut native = Nodes::default();
        let mut dump = Vec::new();
        for (id, props) in (1..).zip(cases) {
            let get = |k: &str| props.iter().find(|(key, _)| *key == k).map(|(_, v)| *v);
            native.node(id, &[Direction::Output], get);
            native.props(id, &props_pod(&channels, None, id % 2 == 0));
            dump.push(dumped(id, "Audio/Sink", props, &channels, id % 2 == 0));
        }
        let mut store = repriseaudio::Store::new();
        let dump = format!("[{}]", dump.join(","));
        store.apply(&dump.parse().expect("the dump is JSON"));
        let (native, dumped) = (native.snapshot().sinks, store.snapshot().sinks);
        assert_eq!(native.len(), 4);
        for (n, d) in native.iter().zip(&dumped) {
            assert_eq!((&n.name, &n.label, n.mute), (&d.name, &d.label, d.mute));
            assert!(
                (n.volume - d.volume).abs() < 1e-6,
                "{} against {}",
                n.volume,
                d.volume
            );
        }
        assert_eq!(
            native[1].label, "WH-1000XM4",
            "an empty description gives way to the nick"
        );
    }

    #[test]
    fn the_native_watch_lists_each_class_where_the_sound_programs_do() {
        let classes = [
            "Audio/Sink",
            "Audio/Source",
            "Audio/Source/Virtual",
            "Audio/Duplex",
            "Stream/Input/Audio",
        ];
        let mut native = Nodes::default();
        let mut dump = Vec::new();
        for (id, class) in (1..).zip(classes) {
            let name = format!("node-{id}");
            let props = [("node.name", name.as_str())];
            native.node(id, Direction::of_class(class), |k| {
                (k == "node.name").then_some(name.as_str())
            });
            native.props(id, &props_pod(&[0.125], None, false));
            dump.push(dumped(id, class, &props, &[0.125], false));
        }
        let mut store = repriseaudio::Store::new();
        let dump = format!("[{}]", dump.join(","));
        store.apply(&dump.parse().expect("the dump is JSON"));
        let lists = |s: Snapshot| {
            let names = |l: &[Device]| l.iter().map(|d| d.name.clone()).collect::<Vec<_>>();
            (names(&s.sinks), names(&s.sources))
        };
        let native = lists(native.snapshot());
        assert_eq!(
            native,
            (
                vec!["node-1".to_string(), "node-4".into()],
                vec!["node-2".to_string(), "node-3".into(), "node-4".into()]
            ),
            "the duplex node is an output and an input"
        );
        assert_eq!(native, lists(store.snapshot()));
    }

    #[test]
    fn a_sink_picked_as_the_default_source_is_the_mic_panels_monitor() {
        use pipewire::spa::pod::Property;
        let mut nodes = Nodes::default();
        let get = |k: &str| match k {
            "node.name" => Some("speakers"),
            "node.description" => Some("Speakers"),
            _ => None,
        };
        nodes.node(5, &[Direction::Output], get);
        let Value::Object(mut props) = props_pod(&[1.0, 1.0], None, false) else {
            unreachable!()
        };
        props.properties.extend([
            Property::new(
                spa_sys::SPA_PROP_monitorVolumes,
                Value::ValueArray(ValueArray::Float(vec![0.125, 0.125])),
            ),
            Property::new(spa_sys::SPA_PROP_monitorMute, Value::Bool(true)),
        ]);
        nodes.props(5, &Value::Object(props));
        nodes.metadata(
            Some("default.audio.source"),
            Some(r#"{ "name": "speakers" }"#),
        );
        let snap = nodes.changed().unwrap();
        let monitor = snap.default_input().unwrap();
        assert_eq!(monitor.id, repriseaudio::monitor_id(5));
        assert!(
            (monitor.volume - 0.5).abs() < 1e-6,
            "volume {}",
            monitor.volume
        );
        assert!(monitor.mute, "the monitor's mute");
        assert_eq!((snap.sinks[0].volume, snap.sinks[0].mute), (1.0, false));

        let mut f = Feed::new();
        f.take(0, &snap);
        let mic = Report::Mic {
            muted: true,
            device: None,
        };
        let named = Report::Mic {
            muted: true,
            device: Some("Monitor of Speakers".into()),
        };
        assert_eq!(f.devices.named(mic), named);
        let monitor = repriseaudio::monitor_id(5);
        assert_eq!(f.devices.toggle_input_monitor(), Some((monitor, false)));
        assert_eq!(
            f.devices.toggle_input_monitor(),
            Some((monitor, true)),
            "a second press before the echo mutes again"
        );
        f.take(0, &self::snap("bluez_output.headset", "mic"));
        assert_eq!(f.devices.toggle_input_monitor(), None);
    }

    #[test]
    fn a_node_without_channels_takes_its_overall_volume() {
        let level = levels_of(&props_pod(&[], Some(0.512), true)).0.unwrap();
        assert!((level.0 - 0.8).abs() < 1e-6, "volume {}", level.0);
        assert!(level.1);
    }

    #[test]
    fn a_default_waits_for_its_nodes_props_and_goes_with_the_metadata() {
        let mut nodes = Nodes::default();
        let get = |k: &str| (k == "node.name").then_some("speakers");
        nodes.node(5, &[Direction::Output], get);
        nodes.metadata(
            Some("default.audio.sink"),
            Some(r#"{ "name": "speakers" }"#),
        );
        nodes.metadata(Some("default.audio.source"), Some(r#"{ "name": "mic" }"#));
        let snap = nodes.changed().expect("the defaults are news");
        assert_eq!(snap.default_sink.as_deref(), Some("speakers"));
        assert!(snap.sinks.is_empty(), "no Props yet");
        assert_eq!(nodes.changed(), None, "nothing new");
        nodes.props(5, &props_pod(&[0.125], None, false));
        assert_eq!(nodes.changed().unwrap().sinks[0].name, "speakers");
        nodes.metadata(None, None);
        let snap = nodes.changed().expect("cleared");
        assert_eq!((snap.default_sink, snap.default_source), (None, None));
        nodes.remove(5);
        assert!(nodes.changed().unwrap().sinks.is_empty());
    }

    #[test]
    fn a_node_that_settles_without_props_is_listed_at_volume_0() {
        let mut nodes = Nodes::default();
        nodes.node(7, &[Direction::Output], |k| {
            (k == "node.name").then_some("filter")
        });
        assert!(nodes.snapshot().sinks.is_empty());
        nodes.settled(7);
        let sinks = nodes.snapshot().sinks;
        assert_eq!((sinks[0].label.as_str(), sinks[0].volume), ("filter", 0.0));
    }
}
