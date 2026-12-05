//! What plays, captured from a sink's monitor, or the microphone, on a PipeWire connection of its
//! own.

use pipewire::properties::properties;
use pipewire::spa;
use pipewire::spa::param::audio::{AudioFormat, AudioInfoRaw};
use pipewire::spa::pod::Pod;
use pipewire::spa::pod::serialize::PodSerializer;
use pipewire::spa::sys as spa_sys;
use pipewire::stream::{StreamFlags, StreamRc, StreamState};
use std::cell::{Cell, RefCell};
use std::io;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Takes each chunk of captured samples, and the graph cycle that captured it.
pub type Samples = Box<dyn FnMut(&[u8], Instant) + Send>;

/// Run `body` on a new PipeWire connection whose loop quits on a stop from `stopped` or a core
/// error. `body` gets the loop, the core and whether a stop came.
pub fn on_pipewire(
    stopped: pipewire::channel::Receiver<()>,
    body: impl FnOnce(
        &pipewire::main_loop::MainLoopRc,
        &pipewire::core::CoreRc,
        &Cell<bool>,
    ) -> Result<(), String>,
) -> Result<(), String> {
    connect(stopped, log::Level::Warn, body)
}

/// [`on_pipewire`], logging an error on an object other than the core at `object_errors`.
fn connect<E: From<String>>(
    stopped: pipewire::channel::Receiver<()>,
    object_errors: log::Level,
    body: impl FnOnce(
        &pipewire::main_loop::MainLoopRc,
        &pipewire::core::CoreRc,
        &Cell<bool>,
    ) -> Result<(), E>,
) -> Result<(), E> {
    let main_loop = pipewire::main_loop::MainLoopRc::new(None).map_err(|e| e.to_string())?;
    let context = pipewire::context::ContextRc::new(&main_loop, None).map_err(|e| e.to_string())?;
    let core = context.connect_rc(None).map_err(|e| e.to_string())?;
    // Attached first, so a stop also ends a wait on a PipeWire that never answers.
    let stopping = Rc::new(Cell::new(false));
    let weak = main_loop.downgrade();
    let _stop = stopped.attach(main_loop.loop_(), {
        let stopping = stopping.clone();
        move |()| {
            stopping.set(true);
            if let Some(l) = weak.upgrade() {
                l.quit();
            }
        }
    });
    let weak = main_loop.downgrade();
    let _errors = core
        .add_listener_local()
        .error(move |id, _, res, message| {
            let core = id == pipewire::core::PW_ID_CORE;
            let level = if core {
                log::Level::Warn
            } else {
                object_errors
            };
            log::log!(level, "sound: PipeWire object {id}: {message} ({res})");
            if core && let Some(l) = weak.upgrade() {
                l.quit();
            }
        })
        .register();
    body(&main_loop, &core, &stopping)
}

/// What [`capture`] listens to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tap<'a> {
    /// The monitor of the sink of this name; the default sink, followed as it changes, for None.
    Monitor(Option<&'a str>),
    /// The default source, followed as it changes. The stream is linked from a source, so the
    /// taskbar's microphone shows while it runs.
    Microphone,
}

/// How long a stream following the default may stay unlinked after it streamed before its capture
/// ends.
const UNLINKED_FOR: Duration = Duration::from_secs(2);
/// How long the default sink's monitor may have no sink left before its capture ends: a headset
/// that is the only sink is re-created when its profile switches.
const NO_SINK_FOR: Duration = Duration::from_secs(5);

/// Why a capture ended by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The microphone's stream failed before it streamed, as WirePlumber fails it with no source.
    NoMicrophone,
    /// The microphone's source went away after it streamed, with none to follow.
    MicrophoneLost,
    /// The default sink's monitor failed before it streamed.
    NoSink,
    /// The default sink went away after the monitor streamed, with no sink left to follow.
    SinkLost,
    /// PipeWire's error, as it came.
    Failed(String),
}

impl From<String> for Ended {
    fn from(e: String) -> Ended {
        Ended::Failed(e)
    }
}

impl std::fmt::Display for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Ended::NoMicrophone => "no microphone",
            Ended::MicrophoneLost => "the microphone's source went away",
            Ended::NoSink => "no sink",
            Ended::SinkLost => "the default sink went away",
            Ended::Failed(e) => e,
        })
    }
}

/// Capture `tap` into `samples`: S16LE stereo at `rate`, in the chunks PipeWire hands over, each
/// with the time of the cycle that queued it, so chunks the thread takes late in a burst keep
/// their own times. Runs until a stop from `stopped`, a core error, a stream error, for a named
/// sink the sink going or, for the default sink and the microphone, it going with none to follow
/// ([`Ended`]). The stream is called `name` for program `app`.
pub fn capture(
    tap: Tap,
    app: &str,
    name: &str,
    rate: u32,
    samples: Samples,
    stopped: pipewire::channel::Receiver<()>,
) -> Result<(), Ended> {
    pipewire::init();
    connect(stopped, log::Level::Debug, |main_loop, core, _| {
        let mut props = properties! {
            *pipewire::keys::MEDIA_TYPE => "Audio",
            *pipewire::keys::MEDIA_CATEGORY => "Capture",
            *pipewire::keys::APP_NAME => app,
        };
        if let Tap::Monitor(target) = tap {
            props.insert("stream.capture.sink", "true");
            if let Some(target) = target {
                props.insert("target.object", target);
                props.insert("node.dont-reconnect", "true");
            }
        }
        props.insert("node.latency", format!("{}/{rate}", rate / 50));
        let stream = StreamRc::new(core.clone(), name, props).map_err(|e| e.to_string())?;
        let weak = main_loop.downgrade();
        let failed = Rc::new(RefCell::new(None));
        let unlinked = Rc::new(Cell::new(Unlinked {
            waits_for_sinks: tap == Tap::Monitor(None),
            ..Unlinked::default()
        }));
        let _sinks = match tap {
            Tap::Monitor(None) => Some(follow_sinks(core, unlinked.clone())?),
            _ => None,
        };
        let defaults = follows(tap);
        let _listener = stream
            .add_local_listener_with_user_data(samples)
            .state_changed({
                let (failed, unlinked) = (failed.clone(), unlinked.clone());
                let defaults = defaults.clone();
                move |_, _, old, new| {
                    let mut u = unlinked.get();
                    u.changed(&old, &new, Instant::now());
                    unlinked.set(u);
                    if let StreamState::Error(e) = new {
                        *failed.borrow_mut() = Some(u.ended(e, defaults.clone()));
                        if let Some(l) = weak.upgrade() {
                            l.quit();
                        }
                    }
                }
            })
            .process(|stream, samples| {
                // SAFETY: the stream's own buffer, queued back below; `Buffer` hides its `time`.
                let raw = unsafe { stream.dequeue_raw_buffer() };
                // SAFETY: null, or a dequeued buffer the stream keeps until it is queued back.
                let Some(buffer) = (unsafe { raw.as_mut() }) else {
                    return;
                };
                // SAFETY: `pw_stream_get_nsec` reads the stream's clock, the one `time` is on.
                let now = unsafe { pipewire::sys::pw_stream_get_nsec(stream.as_raw_ptr()) };
                let at = cycle_instant(buffer.time, now, Instant::now());
                if let Some(data) = first_data(buffer) {
                    let chunk = data.chunk();
                    let (offset, size) = (chunk.offset() as usize, chunk.size() as usize);
                    if let Some(bytes) = data.data().and_then(|d| d.get(offset..offset + size)) {
                        samples(bytes, at);
                    }
                }
                // SAFETY: dequeued from this stream above.
                unsafe { stream.queue_raw_buffer(raw) };
            })
            .register()
            .map_err(|e| e.to_string())?;
        let param = format_param(rate)?;
        let pod = Pod::from_bytes(&param).ok_or_else(|| "bad format pod".to_string())?;
        stream
            .connect(
                spa::utils::Direction::Input,
                None,
                StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
                &mut [pod],
            )
            .map_err(|e| e.to_string())?;
        let _gone = defaults.map(|(_, lost)| {
            let (failed, weak) = (failed.clone(), main_loop.downgrade());
            let timer = main_loop.loop_().add_timer(move |_| {
                if unlinked.get().gone(Instant::now()) {
                    log::info!("sound: {lost}");
                    *failed.borrow_mut() = Some(lost.clone());
                    if let Some(l) = weak.upgrade() {
                        l.quit();
                    }
                }
            });
            let every = UNLINKED_FOR / 4;
            if let Err(e) = timer.update_timer(Some(every), Some(every)).into_result() {
                log::warn!("sound: losing {tap:?}'s default goes unnoticed: {e}");
            }
            timer
        });
        log::info!("sound: capturing \"{name}\"");
        main_loop.run();
        let _ = stream.disconnect();
        failed.take().map_or(Ok(()), Err)
    })
}

/// What a tap following the default ends with when its stream fails before it streamed, and
/// when its default goes with none to follow; None for a named sink.
fn follows(tap: Tap) -> Option<(Ended, Ended)> {
    match tap {
        Tap::Microphone => Some((Ended::NoMicrophone, Ended::MicrophoneLost)),
        Tap::Monitor(None) => Some((Ended::NoSink, Ended::SinkLost)),
        Tap::Monitor(Some(_)) => None,
    }
}

/// Keeps `unlinked` told how many sinks there are to follow, from `core`'s registry, while the
/// returned registry and listener live.
fn follow_sinks(
    core: &pipewire::core::CoreRc,
    unlinked: Rc<Cell<Unlinked>>,
) -> Result<(pipewire::registry::RegistryRc, pipewire::registry::Listener), String> {
    let registry = core.get_registry_rc().map_err(|e| e.to_string())?;
    let sinks = Rc::new(RefCell::new(std::collections::HashSet::new()));
    let tell = move |sinks: &std::collections::HashSet<u32>| {
        let mut u = unlinked.get();
        u.sinks(sinks.len(), Instant::now());
        unlinked.set(u);
    };
    let tell = Rc::new(tell);
    let (added, removed) = (sinks.clone(), sinks);
    let (tell_added, tell_removed) = (tell.clone(), tell);
    let listener = registry
        .add_listener_local()
        .global(move |g| {
            let class = g.props.as_ref().and_then(|p| p.get("media.class"));
            if g.type_ == pipewire::types::ObjectType::Node && class == Some("Audio/Sink") {
                added.borrow_mut().insert(g.id);
                tell_added(&added.borrow());
            }
        })
        .global_remove(move |id| {
            if removed.borrow_mut().remove(&id) {
                tell_removed(&removed.borrow());
            }
        })
        .register();
    Ok((registry, listener))
}

/// WirePlumber's stream error when the stream's source went away with none to follow.
const NO_TARGET: &str = "no target node available";

/// Whether a stream has streamed, since when it has been unlinked from its source after, and for
/// the default sink's monitor since when no sink has been left to follow.
#[derive(Clone, Copy, Debug, Default)]
struct Unlinked {
    streamed: bool,
    since: Option<Instant>,
    waits_for_sinks: bool,
    no_sink: Option<Instant>,
}

impl Unlinked {
    fn changed(&mut self, old: &StreamState, new: &StreamState, now: Instant) {
        match (old, new) {
            (StreamState::Streaming, StreamState::Paused) => self.since = Some(now),
            (_, StreamState::Streaming) => {
                self.streamed = true;
                self.since = None;
            }
            _ => {}
        }
    }

    /// `left` sinks are there to follow.
    fn sinks(&mut self, left: usize, now: Instant) {
        match left {
            0 => _ = self.no_sink.get_or_insert(now),
            _ => self.no_sink = None,
        }
    }

    /// What a capture ends with for the stream error `e`, which goes to the log as it came, given
    /// its tap's [`follows`].
    fn ended(&self, e: String, defaults: Option<(Ended, Ended)>) -> Ended {
        let Some((missing, lost)) = defaults else {
            return Ended::Failed(e);
        };
        log::info!("sound: the stream following the default failed: {e}");
        match (self.streamed, e.as_str()) {
            (false, _) => missing,
            (true, NO_TARGET) => lost,
            _ => Ended::Failed(e),
        }
    }

    /// Unlinked for [`UNLINKED_FOR`], and for the default sink's monitor no sink left for
    /// [`NO_SINK_FOR`].
    fn gone(&self, now: Instant) -> bool {
        let long = |t: Option<Instant>, d| t.is_some_and(|t| now.saturating_duration_since(t) >= d);
        long(self.since, UNLINKED_FOR) && (!self.waits_for_sinks || long(self.no_sink, NO_SINK_FOR))
    }
}

/// The first data block of a dequeued `buffer`.
fn first_data(buffer: &mut pipewire::sys::pw_buffer) -> Option<&mut spa::buffer::Data> {
    // SAFETY: a dequeued buffer's spa_buffer holds `n_datas` blocks at `datas`, and `Data` is a
    // transparent `spa_data`.
    unsafe {
        let b = buffer.buffer.as_mut()?;
        if b.n_datas == 0 {
            return None;
        }
        (b.datas as *mut spa::buffer::Data).as_mut()
    }
}

/// The instant of the stream clock's `ns` when that clock reads `now_ns` at `now`; `now` when
/// PipeWire left `ns` unset.
fn cycle_instant(ns: u64, now_ns: u64, now: Instant) -> Instant {
    let ago = Duration::from_nanos(now_ns.saturating_sub(ns));
    match ns {
        0 => now,
        _ => now.checked_sub(ago).unwrap_or(now),
    }
}

fn format_param(rate: u32) -> Result<Vec<u8>, String> {
    let mut info = AudioInfoRaw::new();
    info.set_format(AudioFormat::S16LE);
    info.set_rate(rate);
    info.set_channels(2);
    let mut position = [0; spa_sys::SPA_AUDIO_MAX_CHANNELS as usize];
    position[0] = spa_sys::SPA_AUDIO_CHANNEL_FL;
    position[1] = spa_sys::SPA_AUDIO_CHANNEL_FR;
    info.set_position(position);
    let object = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    };
    PodSerializer::serialize(
        io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(object),
    )
    .map(|(cursor, _)| cursor.into_inner())
    .map_err(|e| format!("format pod: {e:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chunk_keeps_the_time_of_the_cycle_that_queued_it() {
        let now = Instant::now() + Duration::from_secs(10);
        let at = cycle_instant(5_000_000_000, 5_120_000_000, now);
        assert_eq!(now - at, Duration::from_millis(120));
        assert_eq!(cycle_instant(0, 5_120_000_000, now), now, "unset");
    }

    #[test]
    fn a_stream_unlinked_after_streaming_is_gone_unless_relinked_in_time() {
        use StreamState::{Connecting, Paused, Streaming};
        let t = Instant::now();
        let mut u = Unlinked::default();
        u.changed(&Connecting, &Paused, t);
        assert!(!u.gone(t + UNLINKED_FOR), "not yet streamed");
        u.changed(&Paused, &Streaming, t);
        u.changed(&Streaming, &Paused, t);
        assert!(!u.gone(t + UNLINKED_FOR / 2));
        assert!(u.gone(t + UNLINKED_FOR));
        u.changed(&Paused, &Streaming, t + UNLINKED_FOR / 2);
        assert!(!u.gone(t + UNLINKED_FOR * 2), "moved to another source");
    }

    #[test]
    fn the_default_sinks_monitor_waits_while_a_sink_is_left_to_follow() {
        use StreamState::{Paused, Streaming};
        let t = Instant::now();
        let w = UNLINKED_FOR;
        let mut u = Unlinked {
            waits_for_sinks: true,
            ..Unlinked::default()
        };
        u.sinks(1, t);
        u.changed(&Paused, &Streaming, t);
        u.changed(&Streaming, &Paused, t);
        u.sinks(0, t);
        u.sinks(1, t + w / 2);
        assert!(
            !u.gone(t + 3 * w),
            "a re-created sink is followed however long the relink takes"
        );
        u.sinks(0, t + 3 * w);
        assert!(
            !u.gone(t + 3 * w + NO_SINK_FOR - w / 2),
            "a sink may take a while to come back"
        );
        assert!(u.gone(t + 3 * w + NO_SINK_FOR), "no sink is left");
    }

    #[test]
    fn a_default_failing_before_it_streamed_was_not_found_and_after_was_lost() {
        use StreamState::{Connecting, Paused, Streaming};
        let unplugged = || "no target node available".to_string();
        let other = || "error alloc buffers: Invalid argument".to_string();
        for (tap, missing, lost) in [
            (Tap::Microphone, Ended::NoMicrophone, Ended::MicrophoneLost),
            (Tap::Monitor(None), Ended::NoSink, Ended::SinkLost),
        ] {
            let mut u = Unlinked::default();
            u.changed(&Connecting, &Paused, Instant::now());
            assert_eq!(u.ended(unplugged(), follows(tap)), missing);
            u.changed(&Paused, &Streaming, Instant::now());
            assert_eq!(u.ended(unplugged(), follows(tap)), lost);
            assert_eq!(u.ended(other(), follows(tap)), Ended::Failed(other()));
        }
        let named = Unlinked::default().ended(unplugged(), follows(Tap::Monitor(Some("rdp"))));
        assert_eq!(
            named,
            Ended::Failed(unplugged()),
            "a named sink is not followed"
        );
    }
}
