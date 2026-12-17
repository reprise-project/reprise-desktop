//! Peak levels for a mixer's meters. Each metered node gets a `pw-record` that captures what the
//! node plays (a sink's monitor, a playback stream's output, or a recording device the host asked
//! for by name) as peak samples at a low rate; a thread per recorder keeps the loudest sample of
//! each slice as a level the window reads.
//!
//! A meter records a microphone only through [`Target::source`]: its stream names its target and
//! sets `node.dont-fallback`, `node.dont-reconnect` and `node.dont-move`, so WirePlumber destroys
//! it when the target is gone or not yet linkable instead of linking it to the default source,
//! and never moves it later. `pw-record` then exits and [`Meters::keep`] restarts it after a
//! backoff.

use std::collections::HashMap;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use log::{info, warn};

use crate::{App, Device, Snapshot, Stream};

const RECORDER: &str = "pw-record";
const UNBUFFER: &str = "stdbuf";
/// The capture's rate. With `resample.peaks` each sample is the loudest of the stretch it stands
/// for, so five samples a slice lose no peak.
const RATE: usize = 100;
const CHANNELS: usize = 2;
/// One level per slice: 20 a second.
const SLICE_TIME: Duration = Duration::from_millis(50);
const SLICE: usize = RATE / 20;
/// The quietest level shown, in dB: the meter spans it to full scale.
const FLOOR_DB: f64 = -60.0;
/// A level falls at most this much per slice, so a meter sinks instead of flickering.
const FALL: f64 = 0.06;
/// At most this many recorders run; [`Meters::keep`] meters only the first targets it is handed.
pub const MAX_METERS: usize = 16;
/// A recorder that ends is restarted after this, doubled for each end in a row.
const RETRY_AFTER: Duration = Duration::from_millis(250);
/// Ends in a row after which a target is no longer metered.
const RETRIES: u32 = 5;
/// A level no slice refreshed for this long (a paused stream, a suspended sink) falls as silence.
const STALE: Duration = Duration::from_millis(150);
/// A target whose recorder keeps ending logs it at most this often.
const LOG_EVERY: Duration = Duration::from_secs(60);

/// A node to meter by `object.serial`: a sink's monitor, a playback stream's output or a source.
/// Only [`Target::monitor`], [`Target::stream`] and [`Target::source`] make one, from a snapshot's
/// sinks, playback streams and sources. A bare serial makes none:
///
/// ```compile_fail
/// fn any(serial: u64) -> repriseaudio::meters::Target {
///     repriseaudio::meters::Target(serial)
/// }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Target(Kind);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Monitor(u64),
    Stream(u64),
    Source(u64),
}

impl Target {
    /// `sink`'s monitor, when it is one of `snap`'s sinks (not a source) and has a serial.
    pub fn monitor(snap: &Snapshot, sink: &Device) -> Option<Target> {
        let serial = sink.serial?;
        (snap.sinks.iter())
            .any(|d| d.id == sink.id && d.serial == Some(serial))
            .then_some(Target(Kind::Monitor(serial)))
    }

    /// `stream`'s output, when it is one of `snap`'s playback streams and has a serial.
    pub fn stream(snap: &Snapshot, stream: &Stream) -> Option<Target> {
        let serial = stream.serial?;
        (snap.apps.iter().flat_map(|a| &a.streams))
            .any(|s| s.id == stream.id && s.serial == Some(serial))
            .then_some(Target(Kind::Stream(serial)))
    }

    /// One of `app`'s streams standing for the program: a playing one before a paused one, the
    /// newer of two alike.
    pub fn app(snap: &Snapshot, app: &App) -> Option<Target> {
        let pick =
            (app.streams.iter()).max_by_key(|s| (s.serial.is_some(), s.running, s.serial))?;
        Target::stream(snap, pick)
    }

    /// `source` itself, when it is one of `snap`'s sources and has a serial (a listed monitor as
    /// [`Target::monitor`]). Recording a microphone lights the taskbar's microphone indicator.
    pub fn source(snap: &Snapshot, source: &Device) -> Option<Target> {
        let serial = source.serial?;
        let kind = match source.is_monitor() {
            true => Kind::Monitor(serial),
            false => Kind::Source(serial),
        };
        (snap.sources.iter())
            .any(|d| d.id == source.id && d.serial == Some(serial))
            .then_some(Target(kind))
    }

    fn serial(self) -> u64 {
        match self.0 {
            Kind::Monitor(s) | Kind::Stream(s) | Kind::Source(s) => s,
        }
    }
}

/// What a recorder's reader thread hands [`Meters`].
#[derive(Default)]
struct Shared {
    level: AtomicU32,
    /// When the last slice landed, in ms since [`Meters::epoch`]; 0 before the first.
    read_at: AtomicU64,
    ended: AtomicBool,
}

struct Meter {
    child: Child,
    shared: Arc<Shared>,
}

impl Meter {
    fn ended(&mut self) -> bool {
        self.shared.ended.load(Ordering::Relaxed) || !matches!(self.child.try_wait(), Ok(None))
    }

    fn stop(&mut self) -> Option<ExitStatus> {
        let _ = self.child.kill();
        self.child.wait().ok()
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        self.stop();
    }
}

enum Slot {
    /// After `tries` ends in a row.
    Running {
        meter: Meter,
        tries: u32,
    },
    Waiting {
        until: Instant,
        tries: u32,
    },
    GaveUp,
}

/// The running recorders, by target. Dropping it stops them all.
pub struct Meters {
    slots: HashMap<Target, Slot>,
    epoch: Instant,
    recorder: fn(Target, &str) -> Command,
    /// The `application.name` the recorders' streams carry; empty leaves `pw-record`'s own.
    app: String,
    /// No `pw-record` or `stdbuf` on `PATH`: nothing is metered.
    missing: bool,
    /// When each target's recorder last logged its end.
    logged: HashMap<Target, Instant>,
    /// Called from a recorder's thread when its level rises from silence or it ends.
    wake: Option<Wake>,
}

/// What a recorder's thread calls to wake the host ([`Meters::waking`]).
type Wake = Arc<dyn Fn() + Send + Sync>;

impl Default for Meters {
    fn default() -> Meters {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let lacking: Vec<&str> = [RECORDER, UNBUFFER]
            .into_iter()
            .filter(|p| !std::env::split_paths(&path).any(|d| d.join(p).is_file()))
            .collect();
        if !lacking.is_empty() {
            warn!("{} not installed; no level meters", lacking.join(" and "));
        }
        Meters {
            missing: !lacking.is_empty(),
            ..Meters::with(recorder)
        }
    }
}

impl Meters {
    fn with(recorder: fn(Target, &str) -> Command) -> Meters {
        Meters {
            slots: HashMap::new(),
            epoch: Instant::now(),
            recorder,
            app: String::new(),
            missing: false,
            logged: HashMap::new(),
            wake: None,
        }
    }

    /// These meters calling `wake` from a recorder's thread when its level rises from silence or
    /// it ends, so a host may stop its ticks while every level is silent.
    pub fn waking(self, wake: impl Fn() + Send + Sync + 'static) -> Meters {
        Meters {
            wake: Some(Arc::new(wake)),
            ..self
        }
    }

    /// Whether an ended recorder waits for its restart: [`Meters::keep`] is due again.
    pub fn retrying(&self) -> bool {
        self.slots
            .values()
            .any(|s| matches!(s, Slot::Waiting { .. }))
    }

    /// These meters with their streams named `app`, as the microphone indicator names a recorder.
    pub fn named(self, app: &str) -> Meters {
        Meters {
            app: app.to_string(),
            ..self
        }
    }

    /// No `pw-record` or `stdbuf` on `PATH`: nothing is metered.
    pub fn missing(&self) -> bool {
        self.missing
    }

    /// The targets a recorder runs or waits to restart for.
    #[cfg(test)]
    fn metered(&self) -> Vec<Target> {
        (self.slots.iter())
            .filter(|(_, s)| !matches!(s, Slot::GaveUp))
            .map(|(&t, _)| t)
            .collect()
    }

    /// Meter the first [`MAX_METERS`] of `targets` and stop the rest. A recorder that ended is
    /// reaped and restarted once its backoff is up, so a host calls this on every tick it reads
    /// levels on.
    pub fn keep(&mut self, targets: &[Target], now: Instant) {
        let targets = &targets[..targets.len().min(MAX_METERS)];
        self.slots.retain(|t, _| targets.contains(t));
        self.logged.retain(|t, _| targets.contains(t));
        for &t in targets {
            let slot = match self.slots.remove(&t) {
                None => self.run(t, 0),
                Some(Slot::Running { mut meter, tries }) => Some(match meter.ended() {
                    true => self.reaped(t, meter, tries, now),
                    false => Slot::Running { meter, tries },
                }),
                Some(Slot::Waiting { until, tries }) if now >= until => self.run(t, tries),
                kept => kept,
            };
            if let Some(s) = slot {
                self.slots.insert(t, s);
            }
        }
    }

    fn run(&mut self, t: Target, tries: u32) -> Option<Slot> {
        if self.missing {
            return None;
        }
        match start((self.recorder)(t, &self.app), self.epoch, self.wake.clone()) {
            Ok(meter) => Some(Slot::Running { meter, tries }),
            Err(e) => {
                warn!("could not run {RECORDER}: {e}");
                Some(Slot::GaveUp)
            }
        }
    }

    /// Reaps `t`'s ended recorder, which ran after `tries` ends in a row: it restarts after a
    /// backoff, or is given up past [`RETRIES`].
    fn reaped(&mut self, t: Target, mut meter: Meter, tries: u32, now: Instant) -> Slot {
        let status = meter.stop();
        // A recorder that read a slice was linked: its end starts a fresh count.
        let linked = meter.shared.read_at.load(Ordering::Relaxed) > 0;
        let tries = if linked { 1 } else { tries + 1 };
        if self.log_due(t, now) {
            info!("level meter for {t:?} ended ({status:?}); restarting it");
        }
        if tries > RETRIES {
            warn!("level meter for {t:?} ended {RETRIES} times in a row; not metered");
            return Slot::GaveUp;
        }
        let until = now + RETRY_AFTER * 2u32.pow(tries - 1);
        Slot::Waiting { until, tries }
    }

    /// Whether `t`'s end is logged at `now`: its first, then one each [`LOG_EVERY`].
    fn log_due(&mut self, t: Target, now: Instant) -> bool {
        let due = (self.logged.get(&t)).is_none_or(|&at| now.duration_since(at) >= LOG_EVERY);
        if due {
            self.logged.insert(t, now);
        }
        due
    }

    /// Whether a recorder runs or waits to restart: levels can still move.
    pub fn active(&self) -> bool {
        self.slots.values().any(|s| !matches!(s, Slot::GaveUp))
    }

    /// `t`'s level at `now`, 0 (silent) to 1 (full scale); `None` when `t` is not metered.
    pub fn level(&self, t: Target, now: Instant) -> Option<f64> {
        Some(match self.slots.get(&t)? {
            Slot::Running { meter, .. } => {
                let s = &meter.shared;
                let level = f64::from(f32::from_bits(s.level.load(Ordering::Relaxed)));
                let read = self.epoch + Duration::from_millis(s.read_at.load(Ordering::Relaxed));
                decayed(level, now.saturating_duration_since(read))
            }
            _ => 0.0,
        })
    }
}

/// The recorder for `t`: raw peak floats on stdout, its stream bound to `t` alone and named
/// `app` unless that is empty. Only a microphone's recorder wakes its node: a passive link leaves
/// a suspended source asleep, so its meter would read nothing.
fn recorder(t: Target, app: &str) -> Command {
    let named = match app.is_empty() {
        true => String::new(),
        false => {
            let quoted = app.replace('\\', "\\\\").replace('"', "\\\"");
            format!(", application.name = \"{quoted}\"")
        }
    };
    let props = format!(
        "{{ node.name = reprise-meter, stream.monitor = true, resample.peaks = true, \
         node.passive = {}, node.dont-fallback = true, node.dont-reconnect = true, \
         node.dont-move = true, stream.capture.sink = {}{named} }}",
        !matches!(t.0, Kind::Source(_)),
        matches!(t.0, Kind::Monitor(_))
    );
    // pw-record writes through a stdio buffer, which at this rate would fill only every few
    // seconds: stdbuf unbuffers it so each quantum arrives as it is captured.
    let mut cmd = Command::new(UNBUFFER);
    cmd.args(["-o0", RECORDER])
        .args(["--raw", "--format", "f32", "--latency", "50ms"])
        .args([
            "--rate",
            &RATE.to_string(),
            "--channels",
            &CHANNELS.to_string(),
        ])
        .args(["--target", &t.serial().to_string(), "-P", &props, "-"]);
    cmd
}

fn start(mut cmd: Command, epoch: Instant, wake: Option<Wake>) -> std::io::Result<Meter> {
    // SAFETY: the closure runs in the forked child before exec and only calls prctl, which is
    // async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let out = child.stdout.take().expect("stdout is piped");
    let shared = Arc::new(Shared::default());
    let mut meter = Meter {
        child,
        shared: shared.clone(),
    };
    std::thread::Builder::new()
        .name("reprise-meter".into())
        .spawn(move || follow_levels(out, &shared, epoch, wake.as_deref()))
        .inspect_err(|_| {
            meter.stop();
        })?;
    Ok(meter)
}

/// Reads slices of samples until the recorder ends, storing each slice's level and when it
/// landed in `shared`; at the end the level drops to 0 and `ended` is set. `wake` hears a level
/// rising from silence and the end. A gap over [`STALE`] (a paused stream) counts as silence, as
/// [`Meters::level`] reads it, so the first loud slice after it wakes the host again.
fn follow_levels(
    mut out: impl Read,
    shared: &Shared,
    epoch: Instant,
    wake: Option<&(dyn Fn() + Send + Sync)>,
) {
    let mut buf = vec![0u8; SLICE * CHANNELS * 4];
    let mut level = 0.0;
    let mut last: Option<Instant> = None;
    while out.read_exact(&mut buf).is_ok() {
        let now = Instant::now();
        let was = match last {
            Some(t) if now.duration_since(t) > STALE => 0.0,
            _ => level,
        };
        last = Some(now);
        level = fallen(was, slice_level(&buf));
        if was == 0.0
            && level > 0.0
            && let Some(w) = wake
        {
            w();
        }
        shared
            .level
            .store((level as f32).to_bits(), Ordering::Relaxed);
        let ms = u64::try_from(epoch.elapsed().as_millis()).unwrap_or(u64::MAX);
        shared.read_at.store(ms.max(1), Ordering::Relaxed);
    }
    shared.level.store(0f32.to_bits(), Ordering::Relaxed);
    shared.ended.store(true, Ordering::Relaxed);
    if let Some(w) = wake {
        w();
    }
}

/// The loudest sample of `buf` (native-endian floats) on the meter's scale.
fn slice_level(buf: &[u8]) -> f64 {
    let peak = buf
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&b| f32::from_ne_bytes(b).abs())
        .filter(|v| v.is_finite())
        .fold(0f32, f32::max);
    meter_scale(f64::from(peak))
}

/// A peak amplitude (1 is full scale) as a meter position: decibels from [`FLOOR_DB`] up, 0 to 1.
fn meter_scale(peak: f64) -> f64 {
    if peak <= 0.0 {
        return 0.0;
    }
    (1.0 - 20.0 * peak.log10() / FLOOR_DB).clamp(0.0, 1.0)
}

/// The level after a slice reading `now`: up at once, down no faster than [`FALL`].
fn fallen(was: f64, now: f64) -> f64 {
    now.max(was - FALL)
}

/// A level last refreshed `since` ago: kept while fresh, then falling as silent slices would.
fn decayed(level: f64, since: Duration) -> f64 {
    let Some(stale) = since.checked_sub(STALE) else {
        return level;
    };
    (level - FALL * stale.as_secs_f64() / SLICE_TIME.as_secs_f64()).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice(peak: f32) -> Vec<u8> {
        let mut v = [0f32; SLICE * CHANNELS];
        v[3] = -peak;
        v.iter().flat_map(|s| s.to_ne_bytes()).collect()
    }

    #[test]
    fn every_recorder_is_bound_to_its_target_and_only_a_microphone_is_woken() {
        for (t, sink, passive) in [
            (Target(Kind::Monitor(40)), true, true),
            (Target(Kind::Stream(1060)), false, true),
            (Target(Kind::Source(50)), false, false),
        ] {
            let cmd = recorder(t, "");
            let a: Vec<String> = (cmd.get_args())
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let after = |flag: &str| {
                let i = a.iter().position(|x| x == flag).expect(flag);
                a[i + 1].clone()
            };
            assert_eq!(
                (cmd.get_program().to_str(), &a[..2]),
                (
                    Some("stdbuf"),
                    &["-o0".to_string(), RECORDER.to_string()][..]
                ),
                "unbuffered"
            );
            assert_eq!(after("--target"), t.serial().to_string(), "{t:?}");
            let props = after("-P");
            for p in [
                "node.dont-fallback = true",
                "node.dont-reconnect = true",
                "node.dont-move = true",
                "stream.monitor = true",
                "resample.peaks = true",
                &format!("node.passive = {passive}"),
                &format!("stream.capture.sink = {sink}"),
            ] {
                assert!(props.contains(p), "{t:?}: {p} in {props}");
            }
            assert!(!props.contains("application.name"), "unnamed: {props}");
        }
    }

    #[test]
    fn a_named_recorder_carries_its_name_quoted() {
        let cmd = recorder(Target(Kind::Source(50)), r#"Sounds "and" Audio\"#);
        let a: Vec<String> = (cmd.get_args())
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let props = &a[a.iter().position(|x| x == "-P").unwrap() + 1];
        assert!(
            props.contains(r#"application.name = "Sounds \"and\" Audio\\" }"#),
            "{props}"
        );
    }

    /// A sink, a source and a playing stream, as `pw-dump` reports them.
    fn graph() -> Snapshot {
        let node = |id: u32, class: &str, state: &str| {
            format!(
                r#"{{ "id": {id}, "type": "PipeWire:Interface:Node", "info": {{ "state": "{state}",
                    "props": {{ "media.class": "{class}", "object.serial": {id},
                    "node.name": "n{id}", "application.name": "Player" }} }} }}"#
            )
        };
        let mut store = crate::Store::new();
        let dump = format!(
            "[{}, {}, {}]",
            node(40, "Audio/Sink", "idle"),
            node(50, "Audio/Source", "idle"),
            node(60, "Stream/Output/Audio", "running"),
        );
        store.apply(&serde_json::from_str(&dump).unwrap());
        store.snapshot()
    }

    #[test]
    fn a_target_is_a_listed_sinks_monitor_a_playback_stream_or_a_listed_source() {
        let snap = graph();
        let (sink, source) = (&snap.sinks[0], &snap.sources[0]);
        let stream = &snap.apps[0].streams[0];
        assert!(stream.running, "its node runs");
        assert_eq!(
            Target::monitor(&snap, sink),
            Some(Target(Kind::Monitor(40)))
        );
        assert_eq!(
            Target::stream(&snap, stream),
            Some(Target(Kind::Stream(60)))
        );
        assert_eq!(
            Target::monitor(&snap, source),
            None,
            "a source has no monitor"
        );
        assert_eq!(
            Target::source(&snap, source),
            Some(Target(Kind::Source(50)))
        );
        assert_eq!(Target::source(&snap, sink), None, "a sink is no source");
        let elsewhere = Snapshot::default();
        assert_eq!(
            Target::monitor(&elsewhere, sink),
            None,
            "not one of its sinks"
        );
        assert_eq!(
            Target::stream(&elsewhere, stream),
            None,
            "not one of its streams"
        );
        assert_eq!(
            Target::source(&elsewhere, source),
            None,
            "not one of its sources"
        );
        let mut monitored = snap.clone();
        let monitor = Device::monitor_of(sink, 1.0, false, Default::default());
        monitored.sources.push(monitor.clone());
        assert_eq!(
            Target::source(&monitored, &monitor),
            Some(Target(Kind::Monitor(40))),
            "a monitor listed as a source records the sink's monitor"
        );
    }

    #[test]
    fn a_recorder_that_keeps_ending_logs_once_a_minute() {
        let mut m = Meters::with(|_, _| Command::new("true"));
        let (t, now) = (Target(Kind::Stream(9)), Instant::now());
        assert!(m.log_due(t, now), "the first end");
        assert!(!m.log_due(t, now + Duration::from_secs(5)));
        assert!(m.log_due(t, now + LOG_EVERY));
        assert!(m.log_due(Target(Kind::Stream(10)), now), "per target");
    }

    #[test]
    fn full_scale_reads_1_and_the_floor_reads_0() {
        assert_eq!(meter_scale(1.0), 1.0);
        assert_eq!(meter_scale(2.0), 1.0, "past full scale stays full");
        assert_eq!(meter_scale(0.0), 0.0);
        assert_eq!(meter_scale(0.001), 0.0, "-60 dB");
        assert!(
            (meter_scale(0.1) - 2.0 / 3.0).abs() < 1e-9,
            "-20 dB is two thirds up"
        );
    }

    #[test]
    fn a_slice_reads_its_loudest_sample_either_sign() {
        assert!((slice_level(&slice(0.1)) - meter_scale(0.1)).abs() < 1e-6);
        assert_eq!(slice_level(&slice(0.0)), 0.0);
    }

    #[test]
    fn a_level_rises_at_once_and_falls_slowly() {
        assert_eq!(fallen(0.2, 0.9), 0.9);
        assert!((fallen(0.9, 0.0) - (0.9 - FALL)).abs() < 1e-9);
        assert_eq!(fallen(0.03, 0.0), 0.0);
    }

    #[test]
    fn a_level_no_slice_refreshes_falls_to_silence() {
        assert_eq!(decayed(0.8, STALE), 0.8, "fresh");
        let later = decayed(0.8, STALE + 2 * SLICE_TIME);
        assert!((later - (0.8 - 2.0 * FALL)).abs() < 1e-9, "{later}");
        assert_eq!(decayed(0.8, Duration::from_secs(2)), 0.0);
    }

    #[test]
    fn following_a_recorder_wakes_on_a_rise_from_silence_and_on_its_end() {
        let woke = AtomicU32::new(0);
        let wake = || {
            woke.fetch_add(1, Ordering::Relaxed);
        };
        let stream: Vec<u8> = [0.0, 0.5, 0.5, 0.0].into_iter().flat_map(slice).collect();
        let shared = Shared::default();
        follow_levels(stream.as_slice(), &shared, Instant::now(), Some(&wake));
        assert_eq!(
            woke.load(Ordering::Relaxed),
            2,
            "the rise and the end, not each loud slice"
        );
    }

    /// Sleeps for its duration once, then ends: chained between slices it stalls the stream.
    struct Stall(Duration);

    impl Read for Stall {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            std::thread::sleep(std::mem::take(&mut self.0));
            Ok(0)
        }
    }

    #[test]
    fn following_a_recorder_wakes_again_on_sound_after_a_stall() {
        let woke = AtomicU32::new(0);
        let wake = || {
            woke.fetch_add(1, Ordering::Relaxed);
        };
        let loud = slice(0.5);
        let stream = loud
            .as_slice()
            .chain(Stall(STALE + SLICE_TIME))
            .chain(loud.as_slice());
        let shared = Shared::default();
        follow_levels(stream, &shared, Instant::now(), Some(&wake));
        assert_eq!(
            woke.load(Ordering::Relaxed),
            3,
            "the first rise, the rise after the stall and the end"
        );
    }

    #[test]
    fn following_a_recorder_notes_each_slice_and_flags_its_end() {
        let stream: Vec<u8> = [0.5, 0.5].into_iter().flat_map(slice).collect();
        let shared = Shared::default();
        follow_levels(stream.as_slice(), &shared, Instant::now(), None);
        assert!(shared.ended.load(Ordering::Relaxed));
        assert!(shared.read_at.load(Ordering::Relaxed) > 0, "a slice landed");
        assert_eq!(f32::from_bits(shared.level.load(Ordering::Relaxed)), 0.0);
    }

    /// Calls `keep` until the recorder for `t` ended and was reaped into a wait.
    fn until_reaped(m: &mut Meters, t: Target, now: Instant) -> (Instant, u32) {
        let give_up = Instant::now() + Duration::from_secs(10);
        loop {
            m.keep(&[t], now);
            match m.slots.get(&t) {
                Some(Slot::Waiting { until, tries }) => return (*until, *tries),
                Some(Slot::GaveUp) => panic!("gave up early"),
                _ => assert!(Instant::now() < give_up, "the recorder never ended"),
            }
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_recorder_that_ends_is_restarted_with_a_backoff_until_the_cap() {
        let mut m = Meters::with(|_, _| Command::new("true"));
        let t = Target(Kind::Stream(9));
        let now = Instant::now();
        for n in 1..=RETRIES {
            let (until, tries) = until_reaped(&mut m, t, now);
            assert_eq!(tries, n);
            assert_eq!(until - now, RETRY_AFTER * 2u32.pow(n - 1), "end {n}");
            m.keep(&[t], until - Duration::from_millis(1));
            assert!(matches!(m.slots[&t], Slot::Waiting { .. }), "not yet");
            m.keep(&[t], until);
            assert!(matches!(m.slots[&t], Slot::Running { .. }), "restarted");
        }
        let give_up = Instant::now() + Duration::from_secs(10);
        while !matches!(m.slots[&t], Slot::GaveUp) {
            assert!(Instant::now() < give_up, "never gave up");
            m.keep(&[t], now);
            std::thread::yield_now();
        }
        assert!(!m.active());
        assert_eq!(m.level(t, now), Some(0.0));
        m.keep(&[], now);
        assert_eq!(m.level(t, now), None, "a target let go is forgotten");
    }

    #[test]
    fn at_most_max_meters_run() {
        let mut m = Meters::with(|_, _| {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        });
        let targets: Vec<Target> = (0..MAX_METERS as u64 + 4)
            .map(|s| Target(Kind::Stream(s)))
            .collect();
        let now = Instant::now();
        m.keep(&targets, now);
        assert_eq!(m.slots.len(), MAX_METERS);
        assert_eq!(m.level(targets[0], now), Some(0.0));
        assert_eq!(m.level(targets[MAX_METERS], now), None, "past the cap");
    }

    #[test]
    fn a_source_let_go_stops_its_recorder() {
        let mut m = Meters::with(|_, _| {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        });
        let (t, now) = (Target(Kind::Source(50)), Instant::now());
        m.keep(&[t], now);
        assert_eq!(m.metered(), [t]);
        let Some(Slot::Running { meter, .. }) = m.slots.get(&t) else {
            panic!("a recorder runs");
        };
        let proc = std::path::PathBuf::from(format!("/proc/{}", meter.child.id()));
        assert!(proc.exists(), "the recorder runs");
        m.keep(&[], now);
        assert_eq!(m.metered(), []);
        assert!(!proc.exists(), "the recorder is gone");
    }

    #[test]
    fn without_a_recorder_nothing_is_metered() {
        let mut m = Meters {
            missing: true,
            ..Meters::default()
        };
        let t = Target(Kind::Monitor(7));
        m.keep(&[t], Instant::now());
        assert_eq!(m.level(t, Instant::now()), None);
        assert!(!m.active());
    }
}
