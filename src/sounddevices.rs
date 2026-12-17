//! The default sound devices as `repriseaudio::watch` reports them: their names on the volume and
//! mic panels, and the volume panel when the default output moves to another device. The first
//! default seen and a default announced again show nothing; neither does a new default input, a
//! switch to or from the remote client's sink, or a default taken within [`SETTLE`] of PipeWire
//! starting or going empty, while WirePlumber may pick a stand-in before the configured device is back.

use std::time::{Duration, Instant};

use repriseaudio::{Device, Snapshot};
use smithay::reexports::calloop::ping::make_ping;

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
    /// The `pw-dump` run the last snapshot came from.
    run: Option<u32>,
    /// Until when a new default output shows no panel.
    quiet_until: Option<Instant>,
}

/// The device `name` names; none when it names no listed one.
fn by_name<'a>(list: &'a [Device], name: Option<&str>) -> Option<&'a Device> {
    name.and_then(|n| list.iter().find(|d| d.name == n))
}

impl SoundDevices {
    /// Take `snap`, from `pw-dump` run `run`, at `now`; the volume report to show when its default
    /// output is another device than the last one seen.
    pub fn take(&mut self, snap: &Snapshot, run: u32, now: Instant) -> Option<Report> {
        let sink = by_name(&snap.sinks, snap.default_sink.as_deref());
        self.output_label = sink.map(|d| d.label.clone());
        self.input_label =
            by_name(&snap.sources, snap.default_source.as_deref()).map(|d| d.label.clone());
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

/// Follow PipeWire's default devices on the event loop for the life of the session.
pub fn watch_on_loop(state: &mut State) {
    let (ping, source) = match make_ping() {
        Ok(p) => p,
        Err(e) => return log::warn!("sound devices: no ping: {e}"),
    };
    let watch = repriseaudio::watch(move || ping.ping());
    let added = state.handle.insert_source(source, move |_, _, state| {
        let mut popup = None;
        while let Ok(snap) = watch.try_recv() {
            let devices = &mut state.key_input.media.devices;
            popup = devices.take(&snap, watch.run(), Instant::now()).or(popup);
        }
        if let Some(r) = popup {
            log::debug!("sound devices: {r:?}");
            state.show_osd(&r);
        }
    });
    if let Err(e) = added {
        log::warn!("sound devices: {}", e.error);
    }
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

    /// [`SoundDevices`] fed snapshots of one `pw-dump` run at times counted from its start.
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
}
