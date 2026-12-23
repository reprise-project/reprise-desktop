//! One PipeWire `Video/Source` stream per screencast, on its own thread:
//! the thread owns a Wayland connection with a capture session and a
//! PipeWire main loop with the stream, which also watches the Wayland
//! fd. The thread keeps one buffer out with the compositor and, as soon
//! as the frame is ready, stamps the header, hands it on and asks for
//! the next; nothing blocks the loop. A source that does not change
//! keeps the buffer out, and a frame with no damage and no cursor change
//! is asked again into its buffer, so the consumer holds the last frame.
//! The consumer therefore reads frames the compositor wrote directly, no
//! copy in between.
//!
//! Timing: a driving stream starts a graph cycle per frame handed on, so frames go out as the
//! source changes and a still source starts none; asks keep to the negotiated maximum rate.
//! A stream that follows another driver queues as before.
//!
//! Buffers: when the capture session names a dma-buf device, one
//! `EnumFormat` per dma-buf format goes first with its modifiers as an
//! unfixated choice (MANDATORY | DONT_FIXATE), the shm formats after.
//! A consumer that picks a dma-buf format sends the modifier choice back
//! still unfixated; a test allocation on the GBM device picks one and
//! the format is re-sent fixated. `Buffers` then allows DmaBuf and MemFd,
//! and each buffer is a GBM bo whose planes are the PipeWire data
//! planes. A consumer that cannot import drops the modifier and
//! renegotiates; once its list is empty only the shm pods match and the
//! stream goes on over MemFd. No GBM device, or a failed test
//! allocation, means shm only.
//!
//! Cursor modes: hidden captures plainly; embedded asks the compositor
//! to paint the cursor into the frame; metadata opens a pointer cursor
//! session beside the capture and fills `SPA_META_Cursor` on each buffer
//! with the position, hotspot and (while the pointer is over the source)
//! the cursor's image as a BGRA bitmap, captured into a small shm buffer
//! of the cursor plane's size. Only outputs offer a cursor session; a
//! window falls back to hidden.

use crate::wayland::{
    Asked, CaptureBuffer, CaptureError, Constraints, CursorInfo, DmaBuffer, Gbm, Rect, ShmBuffer,
    Target, Wayland, fourcc_of_shm_format, shm_format_of_fourcc,
};
use pipewire::spa;
use pipewire::spa::pod::deserialize::PodDeserializer;
use pipewire::spa::pod::{self, Pod};
use pipewire::spa::support::system::IoFlags;
use pipewire::spa::sys as spa_sys;
use pipewire::spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Fraction, Id, Rectangle};
use pipewire::stream::{StreamFlags, StreamRc, StreamState};
use pipewire::sys as pw_sys;
use pipewire::types::ObjectType;
use std::cell::{Cell, RefCell};
use std::io::Cursor;
use std::os::fd::AsRawFd;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use wayland_client::protocol::wl_shm;
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::FailureReason;

/// Whom a cast captures for, which its Wayland connection tells the compositor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Capturer {
    /// An app the share dialog or a remembered pick granted the screen to, by its app id from
    /// xdg-desktop-portal, empty when it has none.
    App(String),
    /// Reprise's remote desktop server.
    RemoteDesktop,
    /// Reprise's screen recorder.
    Recorder,
}

/// What the capture thread reports back once PipeWire named its node.
struct Node {
    id: u32,
    serial: u64,
    width: u32,
    height: u32,
    output: Option<u32>,
}

type NodeReport = Result<Node, String>;

/// How the pointer appears in the stream (the portal's cursor_mode).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorMode {
    Hidden,
    Embedded,
    Metadata,
}

/// The largest cursor image carried in the metadata: the cursor plane
/// is 64 px on most hardware, 256 on some; the meta is sized for the
/// plane the compositor announced, capped here.
const MAX_CURSOR_PX: u32 = 256;

/// The most regions a frame's `SPA_META_VideoDamage` lists; more become
/// their bounding box.
const MAX_DAMAGE_RECTS: usize = 16;

/// The first wait of a driving stream with no free buffer before an empty graph cycle, in which
/// consumers hand released buffers back; it doubles per fruitless cycle up to the max.
const STARVED_RETRY: Duration = Duration::from_millis(5);
const STARVED_RETRY_MAX: Duration = Duration::from_millis(160);

/// When [`Flush`]'s empty cycles run, after the series starts or its first frame went out, and
/// when [`Relink`] checks for a frame after a link.
const FLUSHES: [Duration; 6] = [
    Duration::from_millis(20),
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_millis(1000),
];

/// The frame rate offered as the maximum when no output reported its refresh rate.
const FALLBACK_REFRESH_MHZ: u32 = 60_000;

/// A running stream: its PipeWire node id and the handle to stop it.
pub struct Cast {
    pub node_id: u32,
    pub target: Target,
    /// The `OutputInfo::global` of the output it captures; None for a window.
    pub output: Option<u32>,
    pub serial: u64,
    pub width: u32,
    pub height: u32,
    stop: pipewire::channel::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Errs once the capture thread is gone: its sender dies with it.
    ended: Option<std::sync::mpsc::Receiver<()>>,
}

impl Cast {
    /// Start capturing `target` for `capturer`, on a node whose `application.name` is `app`
    /// (unset when empty); returns once PipeWire assigned the node.
    pub fn start(
        target: Target,
        cursor: CursorMode,
        capturer: Capturer,
        app: String,
    ) -> Result<Cast, String> {
        let (tx, rx) = std::sync::mpsc::channel::<NodeReport>();
        let (stop, stop_rx) = pipewire::channel::channel::<()>();
        let (ended_tx, ended) = std::sync::mpsc::channel::<()>();
        let cast_target = target.clone();
        let thread = std::thread::Builder::new()
            .name("reprise-portal-cast".into())
            .spawn(move || {
                let _ended = ended_tx;
                if let Err(e) = run(cast_target, cursor, capturer, &app, tx.clone(), stop_rx) {
                    log::warn!("cast thread: {e}");
                    let _ = tx.send(Err(e));
                }
            })
            .map_err(|e| e.to_string())?;
        let report = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .map_err(|_| "the capture thread did not report a node in time".to_string())
            .and_then(|r| r);
        let node = match report {
            Ok(r) => r,
            Err(e) => {
                // The thread may still be running its loop with the capture
                // session (and the compositor's privacy indicator) open:
                // tell it to quit, but do not wait, since a thread stuck
                // before the loop would never see the message.
                let _ = stop.send(());
                drop(thread);
                return Err(e);
            }
        };
        Ok(Cast {
            node_id: node.id,
            target,
            output: node.output,
            serial: node.serial,
            width: node.width,
            height: node.height,
            stop,
            thread: Some(thread),
            ended: Some(ended),
        })
    }

    /// A cast of `target`, on output global `output`, at node `node_id` with no capture thread
    /// behind it.
    #[cfg(test)]
    pub(crate) fn idle(target: Target, output: Option<u32>, node_id: u32) -> Cast {
        Cast {
            node_id,
            target,
            output,
            serial: u64::from(node_id),
            width: 1920,
            height: 1080,
            stop: pipewire::channel::channel().0,
            thread: None,
            ended: None,
        }
    }

    /// This cast, ending by itself once the sender is dropped.
    #[cfg(test)]
    pub(crate) fn ending(self) -> (Cast, std::sync::mpsc::Sender<()>) {
        let (tx, ended) = std::sync::mpsc::channel();
        let mut cast = self;
        cast.ended = Some(ended);
        (cast, tx)
    }

    /// A receiver whose `recv` returns once the capture thread has
    /// ended, whichever way: taken once, by whoever watches for the
    /// compositor stopping the session.
    pub fn take_ended(&mut self) -> Option<std::sync::mpsc::Receiver<()>> {
        self.ended.take()
    }

    /// Stop the capture thread and wait for it to end. That can take a
    /// frame and PipeWire's teardown, so callers run it off the executor.
    pub fn stop(mut self) {
        let _ = self.stop.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Dropping a cast without `stop` tells the thread to quit and does not
/// wait for it.
impl Drop for Cast {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}

/// Per-stream state the PipeWire callbacks share.
struct Data {
    wl: Wayland,
    session: crate::wayland::CaptureSession,
    constraints: Constraints,
    format: wl_shm::Format,
    /// The GBM device dma-bufs come from; `None` keeps the stream on shm.
    gbm: Option<Gbm>,
    /// The negotiated dma-buf modifier and the plane count of a bo with
    /// it; `None` once the format is negotiated means MemFd.
    modifier: Option<(u64, u32)>,
    /// The wl_buffer behind each PipeWire buffer, keyed by the buffer's
    /// address.
    buffers: Vec<(usize, Buffer)>,
    /// Metadata cursor mode: the buffer the cursor's image is captured
    /// into and the meta's size for it.
    cursor: Option<CursorPlane>,
    /// The global of the output captured; None for a window.
    output: Option<u32>,
    reported: Option<std::sync::mpsc::Sender<NodeReport>>,
    /// The loop to quit when the compositor stops the session.
    main_loop: pipewire::main_loop::MainLoopWeak,
    /// The buffer out with the compositor, by address, and its frame.
    asked: Option<(usize, Asked)>,
    /// An unchanged frame's buffer, by address, kept one wake for the cursor image still out.
    held: Option<usize>,
    seq: u64,
    /// Frames answered so far, for the debug log of the first captures.
    calls: u64,
    damage: DamageState,
    stale: BufferDamage,
    /// The source's refresh rate in mHz, offered as the maximum frame rate.
    refresh: u32,
    pace: Pace,
    /// Wakes the loop for a paced ask or a cycle owed while starved.
    timer: Timer,
    /// When `timer` fires, if armed.
    wake_at: Option<Instant>,
    /// No buffer of the announced size is free, none is out with the compositor and none is held.
    starved: bool,
    /// How long a starved driving stream waits for its next empty cycle.
    retry: Duration,
    consumers: Consumers,
    clock: Clock,
    /// The empty cycles a driving stream owes a consumer that starts late.
    flush: Flush,
    relink: Relink,
}

/// The stream node's clock io, null until PipeWire sets it; a `Cell`, so `io_changed` sets it
/// without borrowing `Data`.
type Clock = Rc<Cell<*mut spa_sys::spa_io_clock>>;

/// A frame buffer of either kind.
enum Buffer {
    Shm(ShmBuffer),
    Dma(DmaBuffer),
}

impl Buffer {
    fn capture_buffer(&self) -> &dyn CaptureBuffer {
        match self {
            Buffer::Shm(b) => b,
            Buffer::Dma(b) => b,
        }
    }

    /// The width and height the buffer was made for.
    fn size(&self) -> (u32, u32) {
        match self {
            Buffer::Shm(b) => (b.width, b.height),
            Buffer::Dma(b) => (b.width, b.height),
        }
    }

    /// The bytes of each plane, for the chunks after a capture. An aux plane (CCS) has fewer
    /// rows than the image.
    fn sizes(&self) -> Vec<u32> {
        match self {
            Buffer::Shm(b) => vec![b.size as u32],
            Buffer::Dma(b) => (b.planes.iter())
                .map(|p| (p.stride * b.height).min(p.len))
                .collect(),
        }
    }
}

/// The cursor session's buffer and what the meta for it looks like.
struct CursorPlane {
    buf: ShmBuffer,
    /// The buffer mapped once; each frame's image is read out of it.
    map: crate::wayland::ShmMap,
    format: wl_shm::Format,
    /// The last id stamped; a new one tells the consumer the bitmap
    /// changed (the image is re-sent every frame, so it always does).
    id: u32,
    /// The cursor frame out with the compositor; `buf` is not read
    /// while it is.
    asked: Option<Asked>,
    /// The image of the last cursor frame answered, stamped until the
    /// next one comes.
    image: Option<Vec<u8>>,
    /// The position last stamped, to tell whether a frame with nothing
    /// else changed must still go out for the cursor.
    sent: Option<CursorInfo>,
}

/// Open the cursor session and a buffer for its image. Fails when the
/// compositor offers none, as for a window source, and so announces no
/// size or format.
fn cursor_plane(
    wl: &mut Wayland,
    session: &mut crate::wayland::CaptureSession,
) -> Result<CursorPlane, String> {
    wl.open_cursor_session(session)?;
    let c = wl.cursor_constraints();
    if c.width == 0 || c.height == 0 {
        return Err("the cursor session has no image (software cursor?)".into());
    }
    let (w, h) = (c.width.min(MAX_CURSOR_PX), c.height.min(MAX_CURSOR_PX));
    let format = c
        .pick_format()
        .ok_or("the cursor session offered no shm format")?;
    log::info!("cursor session: {w}x{h} {format:?}");
    let buf = wl.shm_buffer(w, h, format)?;
    let map = buf.map()?;
    Ok(CursorPlane {
        buf,
        map,
        format,
        id: 0,
        asked: None,
        image: None,
        sent: None,
    })
}

fn run(
    target: Target,
    cursor: CursorMode,
    capturer: Capturer,
    app: &str,
    report: std::sync::mpsc::Sender<NodeReport>,
    stop_rx: pipewire::channel::Receiver<()>,
) -> Result<(), String> {
    let mut wl = Wayland::connect_capture(&capturer)?;
    let mut session = wl.open_session(&target, cursor == CursorMode::Embedded)?;
    let output = wl.output_global(&target);
    let constraints = wl.constraints();
    let plane = if cursor == CursorMode::Metadata {
        match cursor_plane(&mut wl, &mut session) {
            Ok(p) => Some(p),
            Err(e) => {
                log::info!("{e}; the cursor stays hidden");
                None
            }
        }
    } else {
        None
    };
    let format = constraints
        .pick_format()
        .ok_or("the compositor offered no shm format")?;
    let refresh = match wl.refresh(&target) {
        0 => FALLBACK_REFRESH_MHZ,
        r => r,
    };
    if constraints.width == 0 || constraints.height == 0 {
        return Err("the capture source is empty".into());
    }
    let gbm = match wl.open_gbm() {
        Ok(g) => {
            log::info!("dma-buf buffers from {}", g.path.display());
            Some(g)
        }
        Err(e) => {
            log::info!("{e}; shm buffers only");
            None
        }
    };

    pipewire::init();
    let main_loop = pipewire::main_loop::MainLoopRc::new(None).map_err(|e| e.to_string())?;
    let context = pipewire::context::ContextRc::new(&main_loop, None).map_err(|e| e.to_string())?;
    let core = context.connect_rc(None).map_err(|e| e.to_string())?;
    let registry = core.get_registry_rc().map_err(|e| e.to_string())?;
    // The compositor tells an app's cast from its own programs' by the name.
    let node_name = match capturer {
        Capturer::App(_) => "reprise-screencast",
        Capturer::RemoteDesktop | Capturer::Recorder => "reprise-own-screencast",
    };
    let mut props = pipewire::properties::properties! {
        *pipewire::keys::MEDIA_CLASS => "Video/Source",
        *pipewire::keys::NODE_NAME => node_name,
        *pipewire::keys::MEDIA_ROLE => "Screen",
    };
    if !app.is_empty() {
        props.insert(*pipewire::keys::APP_NAME, app);
    }
    let stream = StreamRc::new(core, "reprise-screencast", props).map_err(|e| e.to_string())?;

    let data = Data {
        wl,
        session,
        constraints: constraints.clone(),
        format,
        gbm,
        modifier: None,
        buffers: Vec::new(),
        cursor: plane,
        output,
        reported: Some(report),
        main_loop: main_loop.downgrade(),
        asked: None,
        held: None,
        seq: 0,
        calls: 0,
        damage: DamageState::new(),
        stale: BufferDamage::default(),
        refresh,
        pace: Pace::default(),
        timer: Timer::new()?,
        wake_at: None,
        starved: false,
        retry: STARVED_RETRY,
        consumers: Consumers::default(),
        clock: Rc::new(Cell::new(std::ptr::null_mut())),
        flush: Flush::default(),
        relink: Relink::default(),
    };
    let clock = data.clock.clone();
    let data_gbm = data.gbm.is_some();
    let fd = Fd(data.wl.fd());
    let timer_fd = Fd(data.timer.0.as_raw_fd());
    // The stream's callbacks and the Wayland fd's share the state; each
    // runs from the loop on its own, so a borrow never nests.
    let data = Rc::new(RefCell::new(data));
    let _listener = stream
        .add_local_listener_with_user_data(data.clone())
        .state_changed(|stream, d, _old, new| {
            let d = &mut *d.borrow_mut();
            let streaming = matches!(new, StreamState::Streaming);
            on_state(stream, d, new);
            // A driving stream sees no process event until it triggers one: the first ask
            // starts here.
            if streaming {
                on_process(stream, d);
            }
        })
        .io_changed(move |_, _, id, area, size| {
            if id == spa_sys::SPA_IO_Clock {
                clock.set(video_clock(area.cast(), size));
            }
        })
        .param_changed(|stream, d, id, pod| on_param(stream, &mut d.borrow_mut(), id, pod))
        .add_buffer(|_stream, d, buf| {
            let d = &mut *d.borrow_mut();
            // A buffer left without memory would reach the consumer
            // unusable, so the cast ends and the session closes instead.
            if let Err(e) = on_add_buffer(d, buf) {
                log::warn!("add_buffer: {e}; ending the cast");
                d.quit();
            }
        })
        .remove_buffer(|_stream, d, buf| on_remove_buffer(&mut d.borrow_mut(), buf))
        .process(|stream, d| {
            // A driving stream's process event comes from its own trigger_process, inside
            // `on_process` with `d` borrowed; its frames go out without the event.
            if !stream.is_driving() {
                on_process(stream, &mut d.borrow_mut());
            }
        })
        .register()
        .map_err(|e| e.to_string())?;
    let replies = stream.clone();
    let replies_data = data.clone();
    let _replies = main_loop.loop_().add_io(fd, IoFlags::IN, move |_| {
        on_process(&replies, &mut replies_data.borrow_mut());
    });
    let (linked, linked_data) = (stream.clone(), data.clone());
    let (unlinked, unlinked_data) = (stream.clone(), data.clone());
    let _links = registry
        .add_listener_local()
        .global(move |g| {
            if g.type_ == ObjectType::Link
                && let Some(from) = (g.props.as_ref())
                    .and_then(|p| p.get("link.output.node"))
                    .and_then(|n| n.parse().ok())
            {
                let d = &mut *linked_data.borrow_mut();
                if from == linked.node_id() {
                    let to = (g.props.as_ref()).and_then(|p| p.get("link.input.node"));
                    let streaming = matches!(linked.state(), StreamState::Streaming);
                    log::debug!(
                        "link {} from node {from} to node {}, streaming: {streaming}",
                        g.id,
                        to.unwrap_or("?")
                    );
                    // A link made before the stream starts gets the stream's first frame.
                    if streaming {
                        d.relink.start(Instant::now());
                        if let Some(at) = d.relink.at() {
                            d.wake_by(at);
                        }
                    }
                }
                d.consumers.linked(g.id, from, linked.node_id());
            }
        })
        .global_remove(move |id| {
            let d = &mut *unlinked_data.borrow_mut();
            if d.consumers.unlinked(id) {
                log::info!("a consumer left; renewing the buffers it may still hold");
                announce_formats(&unlinked, d);
            }
        })
        .register();
    let timed = stream.clone();
    let _timer = main_loop.loop_().add_io(timer_fd, IoFlags::IN, move |_| {
        on_timer(&timed, &mut data.borrow_mut());
    });

    let params = format_params(&constraints, format, data_gbm, None, refresh);
    let mut refs: Vec<&Pod> = params.iter().map(|p| &**p).collect();
    stream
        .connect(
            spa::utils::Direction::Output,
            None,
            StreamFlags::ALLOC_BUFFERS | StreamFlags::DRIVER,
            &mut refs,
        )
        .map_err(|e| e.to_string())?;

    let weak = main_loop.downgrade();
    let _stop = stop_rx.attach(main_loop.loop_(), move |_| {
        if let Some(l) = weak.upgrade() {
            l.quit();
        }
    });
    main_loop.run();
    let _ = stream.disconnect();
    Ok(())
}

impl Data {
    fn quit(&self) {
        if let Some(l) = self.main_loop.upgrade() {
            l.quit();
        }
    }

    /// Have the timer wake the loop at `at`, unless it already wakes sooner.
    fn wake_by(&mut self, at: Instant) {
        if self.wake_at.is_some_and(|w| w <= at) {
            return;
        }
        self.timer.arm(at.saturating_duration_since(Instant::now()));
        self.wake_at = Some(at);
    }
}

/// When the next frame may be asked: asks for frames that go out are at
/// least one `period` apart. A re-ask after an unchanged frame counts once
/// its frame goes out.
#[derive(Default)]
struct Pace {
    /// One frame at the consumer's maximum rate; `None` leaves asks unpaced.
    period: Option<Duration>,
    /// When the frame out with the compositor was asked.
    asked: Option<Instant>,
    /// When the last frame that went out was asked.
    sent: Option<Instant>,
}

impl Pace {
    /// The frame last asked went out.
    fn went_out(&mut self) {
        self.sent = self.asked;
    }

    /// The earliest the next ask may go; `None` when it may go now.
    fn due(&self) -> Option<Instant> {
        Some(self.sent? + self.period?)
    }
}

/// The empty cycles a driving stream runs at [`FLUSHES`] after it starts streaming. A consumer that starts after a frame's cycle finds the frame in its link on its
/// first cycle, and an empty cycle leaves the link as it was; a still screen starts no cycle.
#[derive(Default)]
struct Flush {
    /// When the series counts from: its start, then the first frame that went out during it.
    from: Option<Instant>,
    /// The index in [`FLUSHES`] of the next cycle; None once the series ran out.
    next: Option<usize>,
    /// Whether the series counts from a frame, so later frames leave it be.
    framed: bool,
}

impl Flush {
    fn start(&mut self, now: Instant) {
        *self = Flush {
            from: Some(now),
            next: Some(0),
            framed: false,
        };
    }

    /// A frame went out at `now`; a running series starts over from its first one.
    fn went_out(&mut self, now: Instant) {
        if self.next.is_some() && !self.framed {
            self.start(now);
            self.framed = true;
        }
    }

    /// When the next cycle is due.
    fn at(&self) -> Option<Instant> {
        Some(self.from? + *FLUSHES.get(self.next?)?)
    }

    /// Whether a cycle is due at `now`: one per wake, past every offset `now` reached.
    fn due(&mut self, now: Instant) -> bool {
        let Some(from) = self.from else {
            return false;
        };
        if self.at().is_none_or(|at| at > now) {
            return false;
        }
        let passed = FLUSHES.iter().filter(|f| from + **f <= now).count();
        self.next = (passed < FLUSHES.len()).then_some(passed);
        true
    }
}

/// The whole frames owed a consumer that links while the stream runs: at each of [`FLUSHES`] after
/// the link, one unless the screen sent a frame since the check before.
#[derive(Default)]
struct Relink {
    /// When the link appeared.
    from: Option<Instant>,
    /// The index in [`FLUSHES`] of the next check; None once the series ran out.
    next: Option<usize>,
    /// The screen sent a frame since the last check.
    sent: bool,
    /// The next frame out is the one asked whole, which is not the screen's.
    own: bool,
}

impl Relink {
    fn start(&mut self, now: Instant) {
        *self = Relink {
            from: Some(now),
            next: Some(0),
            sent: false,
            own: false,
        };
    }

    fn asked_whole(&mut self) {
        self.own = true;
    }

    fn went_out(&mut self) {
        if !std::mem::take(&mut self.own) {
            self.sent = true;
        }
    }

    /// When the next check is due.
    fn at(&self) -> Option<Instant> {
        Some(self.from? + *FLUSHES.get(self.next?)?)
    }

    /// Whether a whole frame is owed at `now`: a check is due and the screen sent no frame since
    /// the one before. One per wake, past every offset `now` reached.
    fn owed(&mut self, now: Instant) -> bool {
        let Some(from) = self.from else {
            return false;
        };
        if self.at().is_none_or(|at| at > now) {
            return false;
        }
        let passed = FLUSHES.iter().filter(|f| from + **f <= now).count();
        self.next = (passed < FLUSHES.len()).then_some(passed);
        self.own = false;
        !std::mem::take(&mut self.sent)
    }
}

/// One frame at `num/denom` frames a second; `None` for no limit.
fn period(num: u32, denom: u32) -> Option<Duration> {
    (num > 0).then(|| Duration::from_nanos(u64::from(denom) * 1_000_000_000 / u64::from(num)))
}

/// A one-shot `CLOCK_MONOTONIC` timerfd the cast loop watches.
struct Timer(std::os::fd::OwnedFd);

impl Timer {
    fn new() -> Result<Timer, String> {
        // SAFETY: a plain syscall; a non-negative result is a new fd nothing else owns.
        let fd = unsafe {
            libc::timerfd_create(
                libc::CLOCK_MONOTONIC,
                libc::TFD_NONBLOCK | libc::TFD_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(format!(
                "timerfd_create: {}",
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: as above.
        Ok(Timer(unsafe {
            <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fd)
        }))
    }

    /// Fire once after `after`, at least 1 ns: a zero value disarms.
    fn arm(&self, after: Duration) {
        let after = after.max(Duration::from_nanos(1));
        let spec = libc::itimerspec {
            it_interval: libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: libc::timespec {
                tv_sec: after.as_secs() as libc::time_t,
                tv_nsec: after.subsec_nanos() as libc::c_long,
            },
        };
        // SAFETY: `spec` is a valid itimerspec; the old value is not asked for.
        unsafe { libc::timerfd_settime(self.0.as_raw_fd(), 0, &spec, std::ptr::null_mut()) };
    }

    /// Read the expiry count so the fd stops polling readable.
    fn clear(&self) {
        let mut n = 0u64;
        // SAFETY: reads at most 8 bytes into `n`.
        unsafe { libc::read(self.0.as_raw_fd(), (&raw mut n).cast(), 8) };
    }
}

fn on_state(stream: &pipewire::stream::Stream, d: &mut Data, new: StreamState) {
    // pw_stream_is_driving reads the node, which a connecting stream has not made yet.
    if matches!(new, StreamState::Streaming) {
        log::debug!("stream state {new:?}, driving: {}", stream.is_driving());
    } else {
        log::debug!("stream state {new:?}");
    }
    d.flush = Flush::default();
    if !matches!(new, StreamState::Streaming | StreamState::Paused) {
        d.relink = Relink::default();
    }
    if matches!(new, StreamState::Streaming) && stream.is_driving() {
        d.flush.start(Instant::now());
    }
    match &new {
        StreamState::Paused => {
            if let Some(tx) = d.reported.take() {
                let serial = stream_serial(stream);
                let _ = tx.send(Ok(Node {
                    id: stream.node_id(),
                    serial,
                    width: d.constraints.width,
                    height: d.constraints.height,
                    output: d.output,
                }));
            }
        }
        StreamState::Error(e) => {
            if let Some(tx) = d.reported.take() {
                let _ = tx.send(Err(format!("stream error: {e}")));
            }
        }
        _ => {}
    }
    if ends_cast(d.reported.is_none(), &new) {
        log::info!("stream {new:?}; ending the cast");
        d.quit();
    }
}

/// Whether the stream entering `new` ends the cast: an error, or a disconnect once the node was
/// reported (a PipeWire restart drops the node, and a consumer must start a new share).
fn ends_cast(reported: bool, new: &StreamState) -> bool {
    match new {
        StreamState::Error(_) => true,
        StreamState::Unconnected => reported,
        _ => false,
    }
}

/// PipeWire's `object.serial` for the stream's node, read from its
/// properties once connected (the frontend prefers it over the id).
fn stream_serial(stream: &pipewire::stream::Stream) -> u64 {
    stream
        .properties()
        .get("object.serial")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

fn on_param(stream: &pipewire::stream::Stream, d: &mut Data, id: u32, pod: Option<&Pod>) {
    if id != spa_sys::SPA_PARAM_Format {
        return;
    }
    let Some(pod) = pod else { return };
    let mut info = spa::param::video::VideoInfoRaw::new();
    if info.parse(pod).is_err() {
        log::warn!("could not parse the negotiated format");
        return;
    }
    let size = info.size();
    d.damage.invalidate();
    let rate = info.max_framerate();
    d.pace.period = period(rate.num, rate.denom);
    log::info!(
        "format negotiated: {:?} {}x{}, at most {}/{} frames/s",
        info.format(),
        size.width,
        size.height,
        rate.num,
        rate.denom
    );
    d.format = match info.format() {
        spa::param::video::VideoFormat::BGRA => wl_shm::Format::Argb8888,
        spa::param::video::VideoFormat::BGRx => wl_shm::Format::Xrgb8888,
        spa::param::video::VideoFormat::RGBA => wl_shm::Format::Abgr8888,
        spa::param::video::VideoFormat::RGBx => wl_shm::Format::Xbgr8888,
        _ => d.format,
    };
    let fourcc = fourcc_of_shm_format(d.format);
    d.modifier = None;
    match modifier_prop(pod) {
        Some(ModifierProp::Unfixated(candidates)) => {
            // The consumer left the choice to us: a test allocation
            // picks the driver's preferred modifier, and the format
            // goes back fixated. Without a device, or when nothing
            // allocates, the dma-buf pods are withdrawn and the
            // consumer falls through to shm.
            let picked = d.gbm.as_ref().and_then(|g| {
                g.allocate(size.width, size.height, fourcc, &candidates)
                    .map_err(|e| log::warn!("test allocation: {e}"))
                    .ok()
                    .map(|bo| (u64::from(bo.modifier()), bo.plane_count()))
            });
            let fixated = match picked {
                Some((m, planes)) => {
                    log::info!(
                        "modifier {m:#x} picked from {} candidates, {planes} plane(s)",
                        candidates.len()
                    );
                    Some((fourcc, m))
                }
                None => {
                    log::info!("no dma-buf modifier allocates; shm only");
                    d.gbm = None;
                    None
                }
            };
            let params = format_params(
                &d.constraints,
                d.format,
                d.gbm.is_some(),
                fixated,
                d.refresh,
            );
            let mut refs: Vec<&Pod> = params.iter().map(|p| &**p).collect();
            if let Err(e) = stream.update_params(&mut refs) {
                log::warn!("update_params: {e}");
            }
            return;
        }
        Some(ModifierProp::Fixed(m)) => {
            match d
                .gbm
                .as_ref()
                .map(|g| g.plane_count(size.width, size.height, fourcc, m))
            {
                Some(Ok(planes)) => d.modifier = Some((m, planes)),
                Some(Err(e)) => log::warn!("modifier {m:#x} negotiated: {e}"),
                None => log::warn!("modifier {m:#x} negotiated without a device"),
            }
        }
        None => {}
    }
    log::info!(
        "buffers: {}",
        match d.modifier {
            Some((m, planes)) =>
                format!("dma-buf modifier {m:#x}, {planes} plane(s), MemFd fallback"),
            None => "MemFd".to_string(),
        }
    );
    let cursor_meta = d
        .cursor
        .as_ref()
        .map(|c| cursor_meta_size(c.buf.width, c.buf.height));
    let params = buffer_params(
        size.width,
        size.height,
        d.modifier.map(|(_, p)| p),
        cursor_meta,
    );
    let mut refs: Vec<&Pod> = params.iter().map(|p| &**p).collect();
    if let Err(e) = stream.update_params(&mut refs) {
        log::warn!("update_params: {e}");
    }
}

/// Offer the formats again: every link renegotiates and PipeWire reallocates the buffers.
fn announce_formats(stream: &pipewire::stream::Stream, d: &Data) {
    let params = format_params(&d.constraints, d.format, d.gbm.is_some(), None, d.refresh);
    let mut refs: Vec<&Pod> = params.iter().map(|p| &**p).collect();
    if let Err(e) = stream.update_params(&mut refs) {
        log::warn!("update_params: {e}");
    }
}

/// The links out of the stream's node, by global id.
#[derive(Default)]
struct Consumers(Vec<u32>);

impl Consumers {
    /// A link from node `from` appeared; it counts when `from` is the stream's `node`.
    fn linked(&mut self, link: u32, from: u32, node: u32) {
        if from == node && !self.0.contains(&link) {
            self.0.push(link);
        }
    }

    /// Global `id` went. True when it was a link and another remains: PipeWire keeps the
    /// buffers then, and a consumer killed while holding some leaves them busy for good.
    fn unlinked(&mut self, id: u32) -> bool {
        let before = self.0.len();
        self.0.retain(|l| *l != id);
        self.0.len() < before && !self.0.is_empty()
    }
}

/// The modifier property of a negotiated format, if there is one.
enum ModifierProp {
    /// The consumer's choice, still to be fixated: default first.
    Unfixated(Vec<u64>),
    Fixed(u64),
}

fn modifier_prop(pod: &Pod) -> Option<ModifierProp> {
    let prop = pod
        .as_object()
        .ok()?
        .find_prop(Id(spa_sys::SPA_FORMAT_VIDEO_modifier))?;
    let (_, value) = PodDeserializer::deserialize_from::<pod::Value>(prop.value().as_bytes())
        .map_err(|e| log::warn!("modifier prop: {e:?}"))
        .ok()?;
    match value {
        pod::Value::Long(m) => Some(ModifierProp::Fixed(m as u64)),
        pod::Value::Choice(pod::ChoiceValue::Long(Choice(_, choice))) => match choice {
            ChoiceEnum::Enum {
                default,
                alternatives,
            } if prop.flags().contains(pod::PodPropFlags::DONT_FIXATE) => {
                let mut mods = vec![default as u64];
                mods.extend(alternatives.iter().map(|m| *m as u64));
                mods.dedup();
                Some(ModifierProp::Unfixated(mods))
            }
            ChoiceEnum::Enum { default, .. } | ChoiceEnum::None(default) => {
                Some(ModifierProp::Fixed(default as u64))
            }
            other => {
                log::warn!("unexpected modifier choice {other:?}");
                None
            }
        },
        other => {
            log::warn!("unexpected modifier value {other:?}");
            None
        }
    }
}

/// Back a PipeWire buffer: a dma-buf when one was negotiated and the
/// buffer allows it (`datas[0].type_` is the mask of allowed types under
/// `ALLOC_BUFFERS`), a memfd otherwise or when the allocation fails.
/// Errs when the buffer got neither.
fn on_add_buffer(d: &mut Data, buf: *mut pw_sys::pw_buffer) -> Result<(), String> {
    let (w, h) = (d.constraints.width, d.constraints.height);
    // SAFETY: PipeWire passes add_buffer a live pw_buffer whose spa_buffer
    // it owns until remove_buffer.
    let (sb, n_datas) = unsafe { ((*buf).buffer, (*(*buf).buffer).n_datas as usize) };
    if n_datas < 1 {
        return Err("the buffer has no data planes".into());
    }
    // SAFETY: `datas` has `n_datas` entries, at least one.
    let allowed = unsafe { (*(*sb).datas).type_ };
    let wants_dmabuf = allowed & (1 << spa_sys::SPA_DATA_DmaBuf) != 0;
    if let (Some((modifier, _)), Some(gbm), true) = (d.modifier, d.gbm.as_ref(), wants_dmabuf) {
        let fourcc = fourcc_of_shm_format(d.format);
        match d.wl.dmabuf_buffer(gbm, w, h, fourcc, &[modifier]) {
            Ok(dma) if dma.planes.len() <= n_datas => {
                if d.buffers.is_empty() {
                    log::info!(
                        "buffer type dmabuf: {:#x} modifier {:#x}, {} plane(s), stride {}",
                        dma.fourcc,
                        dma.modifier,
                        dma.planes.len(),
                        dma.planes[0].stride
                    );
                }
                // SAFETY: `i` stays below `planes.len() <= n_datas`, so each
                // `datas` entry exists; ALLOC_BUFFERS gives every one a chunk.
                unsafe {
                    for (i, plane) in dma.planes.iter().enumerate() {
                        let data = &mut *(*sb).datas.add(i);
                        data.type_ = spa_sys::SPA_DATA_DmaBuf;
                        data.flags = spa_sys::SPA_DATA_FLAG_READABLE;
                        data.fd = plane.fd.as_raw_fd() as i64;
                        data.data = std::ptr::null_mut();
                        data.maxsize = plane.len;
                        data.mapoffset = 0;
                        unfilled(&mut *data.chunk, plane.offset, plane.stride);
                    }
                }
                d.stale.lost(buf as usize);
                d.buffers.push((buf as usize, Buffer::Dma(dma)));
                return Ok(());
            }
            Ok(dma) => log::warn!(
                "dma-buf has {} planes, the buffer {n_datas}; using memfd",
                dma.planes.len()
            ),
            Err(e) => log::warn!("dma-buf allocation: {e}; using memfd"),
        }
    }
    if allowed & (1 << spa_sys::SPA_DATA_MemFd) == 0 {
        return Err(format!(
            "the buffer allows neither dma-buf nor memfd ({allowed:#x})"
        ));
    }
    let shm = d.wl.shm_buffer(w, h, d.format)?;
    if d.buffers.is_empty() {
        log::info!("buffer type memfd: {:?} stride {}", d.format, shm.stride);
    }
    // SAFETY: `datas` has at least one entry, and ALLOC_BUFFERS gives it a
    // chunk.
    unsafe {
        let data = &mut *(*sb).datas;
        data.type_ = spa_sys::SPA_DATA_MemFd;
        data.flags = spa_sys::SPA_DATA_FLAG_READABLE | spa_sys::SPA_DATA_FLAG_MAPPABLE;
        data.fd = shm.fd.as_raw_fd() as i64;
        data.data = std::ptr::null_mut();
        data.maxsize = shm.size as u32;
        data.mapoffset = 0;
        unfilled(&mut *data.chunk, 0, shm.stride);
    }
    d.stale.lost(buf as usize);
    d.buffers.push((buf as usize, Buffer::Shm(shm)));
    Ok(())
}

/// A new buffer's chunk: where its plane lies, and no frame until a capture fills it.
fn unfilled(chunk: &mut spa_sys::spa_chunk, offset: u32, stride: u32) {
    chunk.offset = offset;
    chunk.size = 0;
    chunk.stride = stride as i32;
    chunk.flags = spa_sys::SPA_CHUNK_FLAG_CORRUPTED as i32;
}

/// A chunk whose plane a capture just filled with `size` bytes.
fn filled(chunk: &mut spa_sys::spa_chunk, size: u32) {
    chunk.flags = 0;
    chunk.size = size;
}

fn on_remove_buffer(d: &mut Data, buf: *mut pw_sys::pw_buffer) {
    if d.asked.as_ref().is_some_and(|(k, _)| *k == buf as usize) {
        d.asked = None;
        d.damage.invalidate();
    }
    if d.held == Some(buf as usize) {
        d.held = None;
    }
    d.buffers.retain(|(k, _)| *k != buf as usize);
    d.stale.lost(buf as usize);
    // The fds belong to the buffers just dropped.
    // SAFETY: PipeWire passes remove_buffer the live pw_buffer it passed
    // add_buffer; its `datas` has `n_datas` entries.
    unsafe {
        let sb = (*buf).buffer;
        for i in 0..(*sb).n_datas as usize {
            (*(*sb).datas.add(i)).fd = -1;
        }
    }
}

/// The Wayland connection's fd, for the loop to watch.
struct Fd(std::os::fd::RawFd);

impl AsRawFd for Fd {
    fn as_raw_fd(&self) -> std::os::fd::RawFd {
        self.0
    }
}

/// Every process event, compositor reply and timer wake: hand the answered
/// buffer on, then ask for a frame into the next free one once the pace
/// allows.
fn on_process(stream: &pipewire::stream::Stream, d: &mut Data) {
    let mut queued = None;
    match wake(&mut d.wl, d.asked.is_some()) {
        Wake::Ended => {
            d.quit();
            return;
        }
        Wake::Nothing if d.asked.is_some() => {
            d.wl.flush();
            return;
        }
        Wake::Nothing => {
            if let Some(buf) = d.held.take() {
                hand_on(stream, d, buf as *mut pw_sys::pw_buffer, Ok(()), false);
                if d.asked.is_some() {
                    d.wl.flush();
                    return;
                }
                queued = Some(buf);
            }
        }
        Wake::Answered(result) => {
            let (buf, asked) = d.asked.take().expect("answered only with a frame out");
            drop(asked);
            hand_on(stream, d, buf as *mut pw_sys::pw_buffer, result, true);
            if d.asked.is_some() || d.held.is_some() {
                // The frame was unchanged and its buffer is out again or held.
                d.wl.flush();
                return;
            }
            queued = Some(buf);
        }
    }
    let now = Instant::now();
    if let Some(due) = d.pace.due().filter(|due| *due > now) {
        d.starved = false;
        d.wake_by(due);
        d.wl.flush();
        return;
    }
    // SAFETY: the buffer is kept in `d.asked` until `hand_on` queues it
    // back, or queued back here.
    let mut buf = unsafe { dequeue(stream, d.buffers.len()) };
    if !buf.is_null() && queued == Some(buf as usize) {
        // A second listing of the frame just queued, its stale io id recycled by a
        // renegotiation: dropping this listing's busy count leaves the queued one.
        log::debug!("buffer {buf:p} listed twice; dropping the second listing");
        // SAFETY: `buf` was dequeued just above, so its spa_buffer is live.
        unsafe { drop_busy((*buf).buffer) };
        // SAFETY: as above.
        buf = unsafe { dequeue(stream, d.buffers.len()) };
    }
    let mut stale = false;
    if !buf.is_null() {
        match d.buffers.iter().position(|(k, _)| *k == buf as usize) {
            Some(i) if fits(d.buffers[i].1.size(), &d.constraints) => ask(d, i, buf as usize),
            // A buffer from before the size changed waits out the renegotiation with the
            // consumers, going out empty on the retry's cycle.
            // SAFETY: `buf` was dequeued just above and is in `d.buffers`, so each data entry
            // has a chunk.
            Some(_) => unsafe {
                stale = true;
                corrupted((*buf).buffer);
                stream.queue_raw_buffer(buf);
            },
            // SAFETY: `buf` was dequeued from this stream just above.
            None => unsafe { send(stream, &d.clock, buf) },
        }
    }
    d.starved = (buf.is_null() || stale) && d.asked.is_none() && d.held.is_none();
    if !d.starved {
        d.retry = STARVED_RETRY;
    } else if stream.is_driving() {
        d.wake_by(now + d.retry);
    }
    d.wl.flush();
}

/// A free buffer, or null. A buffer a consumer still reads goes to the back
/// of the free list with EBUSY, so up to `tries` dequeues pass over those.
///
/// # Safety
/// As `dequeue_raw_buffer`: the caller queues back what it gets.
unsafe fn dequeue(stream: &pipewire::stream::Stream, tries: usize) -> *mut pw_sys::pw_buffer {
    for _ in 0..tries.max(1) {
        // SAFETY: as the caller promises.
        let buf = unsafe { stream.dequeue_raw_buffer() };
        if !buf.is_null() || std::io::Error::last_os_error().raw_os_error() != Some(libc::EBUSY) {
            return buf;
        }
    }
    std::ptr::null_mut()
}

/// The timer fired: a paced ask is due, a driving stream owes a [`Flush`] cycle or a [`Relink`]
/// check, or one with no free buffer starts an empty cycle so the consumers hand released ones
/// back.
fn on_timer(stream: &pipewire::stream::Stream, d: &mut Data) {
    d.timer.clear();
    d.wake_at = None;
    if d.starved {
        d.retry = (d.retry * 2).min(STARVED_RETRY_MAX);
    }
    // A held frame waits for its cursor image, which the Wayland wake brings.
    if d.held.is_none() {
        on_process(stream, d);
    }
    let now = Instant::now();
    let flush = d.flush.due(now);
    if flush || d.starved {
        trigger(stream, &d.clock);
    }
    if d.relink.owed(now) && matches!(stream.state(), StreamState::Streaming) {
        ask_again_whole(stream, d);
    }
    for at in [d.flush.at(), d.relink.at()].into_iter().flatten() {
        d.wake_by(at);
    }
}

/// Withdraw the frame out with the compositor and ask again with its buffer damaged whole, which
/// the compositor fills at once; with no frame out, the next check tries again.
fn ask_again_whole(stream: &pipewire::stream::Stream, d: &mut Data) {
    if d.asked.is_none() {
        return;
    }
    // An answer that came since the last read goes out as it is.
    let seq = d.seq;
    on_process(stream, d);
    if d.seq != seq {
        return;
    }
    let out = (d.asked.as_ref()).and_then(|(buf, _)| d.buffers.iter().position(|(k, _)| k == buf));
    let Some(i) = out else {
        return;
    };
    let buf = d.buffers[i].0;
    log::debug!("a consumer linked to a running stream; asking for a whole frame");
    d.damage.invalidate();
    d.stale.lost(buf);
    // The old frame is withdrawn before the new one is made: a session has one at a time.
    d.asked = None;
    ask(d, i, buf);
    d.relink.asked_whole();
    d.wl.flush();
}

/// Ask the compositor for a frame into `d.buffers[i]`, the PipeWire buffer at `buf`.
fn ask(d: &mut Data, i: usize, buf: usize) {
    let size = (d.constraints.width, d.constraints.height);
    let stale = d.stale.of(buf, size);
    let asked =
        d.wl.ask(&d.session, d.buffers[i].1.capture_buffer(), &stale);
    d.asked = Some((buf, asked));
    d.pace.asked = Some(Instant::now());
}

/// Queue `buf` for the consumers; a driving stream starts the graph cycle
/// that carries it.
///
/// # Safety
/// `buf` was dequeued from `stream` and not queued since.
unsafe fn send(stream: &pipewire::stream::Stream, clock: &Clock, buf: *mut pw_sys::pw_buffer) {
    // SAFETY: as the caller promises.
    unsafe { stream.queue_raw_buffer(buf) };
    trigger(stream, clock);
}

/// Start a graph cycle stamped now if `stream` drives its graph; a
/// follower's buffers go out on the driver's cycles.
fn trigger(stream: &pipewire::stream::Stream, clock: &Clock) {
    if !stream.is_driving() {
        return;
    }
    let clock = clock.get();
    if !clock.is_null() {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `clock` is the node's live clock io (`video_clock`); `ts` is a valid timespec.
        unsafe {
            libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts);
            (*clock).nsec = ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64;
        }
    }
    if let Err(e) = stream.trigger_process() {
        log::debug!("trigger_process: {e}");
    }
}

/// The node's clock io marked as timed by its `nsec`, or null. pipewiresrc clocks frames by it,
/// and a rate clock nobody advances jumps back when a renegotiation restarts the driver.
fn video_clock(area: *mut spa_sys::spa_io_clock, size: u32) -> *mut spa_sys::spa_io_clock {
    if area.is_null() || (size as usize) < std::mem::size_of::<spa_sys::spa_io_clock>() {
        return std::ptr::null_mut();
    }
    // SAFETY: PipeWire hands the stream a live clock io of `size` bytes, checked above.
    unsafe { (*area).flags |= spa_sys::SPA_IO_CLOCK_FLAG_NO_RATE };
    area
}

/// What a wake of the cast loop found on the compositor's side.
#[derive(Debug, PartialEq)]
enum Wake {
    /// The session or the connection ended.
    Ended,
    /// The answer to the frame out with the compositor.
    Answered(Result<(), CaptureError>),
    /// No frame is out, or its answer has not come.
    Nothing,
}

/// Read what the compositor sent and take the answer to the frame out, if `out`. Every wake
/// reads, frame out or not: the loop watches the socket level-triggered.
fn wake(wl: &mut Wayland, out: bool) -> Wake {
    let answer = wl.answer();
    if wl.stopped() || answer == Some(Err(CaptureError::Gone)) {
        return Wake::Ended;
    }
    match answer {
        Some(r) if out => Wake::Answered(r),
        _ => Wake::Nothing,
    }
}

/// Queue `buf` back on `stream` with the compositor's `result` for it:
/// the frame, or an empty or corrupted chunk. An unchanged frame is not
/// queued: `buf` goes back to the compositor for the next one, or, if
/// `may_hold`, is held in `d.held` while a cursor image is out.
fn hand_on(
    stream: &pipewire::stream::Stream,
    d: &mut Data,
    buf: *mut pw_sys::pw_buffer,
    result: Result<(), CaptureError>,
    may_hold: bool,
) {
    let Some(i) = d.buffers.iter().position(|(k, _)| *k == buf as usize) else {
        d.damage.invalidate();
        return;
    };
    let size = (d.constraints.width, d.constraints.height);
    match &result {
        Ok(()) => d.stale.filled(buf as usize, d.wl.damage(), size),
        Err(_) => {
            d.stale.lost(buf as usize);
            d.damage.invalidate();
        }
    }
    d.calls += 1;
    if d.calls <= 8 || d.calls.is_multiple_of(200) {
        log::debug!("frame #{}: {:?}", d.calls, result);
    }
    // SAFETY: `buf` was dequeued and is ours until queued back; it is in
    // `d.buffers`, so on_add_buffer saw at least one data entry, which
    // ALLOC_BUFFERS gives a chunk.
    unsafe {
        let sb = (*buf).buffer;
        match result {
            Ok(()) => {
                let damage = d.damage.answered(Some(d.wl.damage()), size);
                if damage.is_none() {
                    match unchanged(cursor_moved(sb, d), cursor_image_out(sb, d), may_hold) {
                        Unchanged::Send => {}
                        Unchanged::Hold => {
                            if d.calls <= 8 {
                                log::debug!("frame #{}: unchanged, held", d.calls);
                            }
                            d.held = Some(buf as usize);
                            return;
                        }
                        Unchanged::Ask => {
                            if d.calls <= 8 {
                                log::debug!("frame #{}: unchanged, asked again", d.calls);
                            }
                            ask(d, i, buf as usize);
                            return;
                        }
                    }
                }
                // on_add_buffer gave the buffer a data entry per plane.
                for (p, size) in d.buffers[i].1.sizes().into_iter().enumerate() {
                    filled(&mut *(*(*sb).datas.add(p)).chunk, size);
                }
                d.seq += 1;
                if d.calls <= 8 {
                    log::debug!(
                        "frame #{}: sent as seq {}, driving: {}",
                        d.calls,
                        d.seq,
                        stream.is_driving()
                    );
                }
                d.pace.went_out();
                stamp_header(sb, d.seq, 0);
                stamp_damage(sb, size, &damage.unwrap_or_default());
                stamp_cursor(sb, d);
                d.flush.went_out(Instant::now());
                d.relink.went_out();
                if let Some(at) = d.flush.at() {
                    d.wake_by(at);
                }
            }
            Err(CaptureError::Failed(FailureReason::BufferConstraints)) => {
                // The source changed size: adopt the new constraints and
                // re-announce the format; PipeWire reallocates the buffers.
                corrupted(sb);
                if adopt(&mut d.constraints, d.wl.constraints()) {
                    d.modifier = None;
                    log::info!(
                        "constraints changed: {}x{}",
                        d.constraints.width,
                        d.constraints.height
                    );
                    announce_formats(stream, d);
                } else {
                    log::debug!("a frame failed on the constraints already announced");
                }
            }
            Err(CaptureError::Failed(FailureReason::Stopped)) => {
                corrupted(sb);
                d.quit();
            }
            // wake() ends the cast on Gone before an answer gets here.
            Err(CaptureError::Failed(_) | CaptureError::Timeout | CaptureError::Gone) => {
                corrupted(sb);
            }
        }
        send(stream, &d.clock, buf);
    }
}

/// Whether a buffer made `size` takes a frame under `constraints`.
fn fits(size: (u32, u32), constraints: &Constraints) -> bool {
    size == (constraints.width, constraints.height)
}

/// Take `now` as the announced constraints; whether they changed and need announcing.
fn adopt(announced: &mut Constraints, now: Constraints) -> bool {
    if *announced == now {
        return false;
    }
    *announced = now;
    true
}

/// Mark every plane of `sb` as holding no picture.
///
/// # Safety
/// `sb` is a dequeued buffer with `n_datas` data entries, each with a chunk.
unsafe fn corrupted(sb: *mut spa_sys::spa_buffer) {
    // SAFETY: as the caller promises.
    let datas = unsafe { std::slice::from_raw_parts_mut((*sb).datas, (*sb).n_datas as usize) };
    for data in datas {
        // SAFETY: as above.
        let chunk = unsafe { &mut *data.chunk };
        chunk.flags = spa_sys::SPA_CHUNK_FLAG_CORRUPTED as i32;
        chunk.size = 0;
    }
}

/// What becomes of an answered frame with no new damage.
#[derive(Debug, PartialEq)]
enum Unchanged {
    /// The cursor moved or has a new image: the frame goes out for it.
    Send,
    /// A cursor image is still out: the buffer waits one wake for it.
    Hold,
    /// The buffer goes back to the compositor for the next change.
    Ask,
}

fn unchanged(cursor_changed: bool, image_out: bool, may_hold: bool) -> Unchanged {
    if cursor_changed {
        Unchanged::Send
    } else if image_out && may_hold {
        Unchanged::Hold
    } else {
        Unchanged::Ask
    }
}

/// Whether the cursor image asked for after the last frame sent has not come yet.
unsafe fn cursor_image_out(sb: *mut spa_sys::spa_buffer, d: &Data) -> bool {
    // SAFETY: `sb` is the buffer the caller dequeued from the stream and still holds.
    let meta = unsafe { find_meta(sb, spa_sys::SPA_META_Cursor) };
    meta.is_some()
        && d.cursor.as_ref().is_some_and(|p| p.asked.is_some())
        && !d.wl.cursor_answered()
}

/// Fill the `SPA_META_VideoDamage` with `rects` if the consumer asked
/// for one.
unsafe fn stamp_damage(sb: *mut spa_sys::spa_buffer, size: (u32, u32), rects: &[Rect]) {
    // SAFETY: `sb` is the buffer the caller dequeued from the stream and
    // still holds.
    let Some(meta) = (unsafe { find_meta(sb, spa_sys::SPA_META_VideoDamage) }) else {
        return;
    };
    // SAFETY: as in `stamp_cursor`: `data` is non-null and holds `size`
    // bytes nothing else touches while we hold the buffer.
    let out =
        unsafe { std::slice::from_raw_parts_mut((*meta).data as *mut u8, (*meta).size as usize) };
    let room = out.len() / std::mem::size_of::<spa_sys::spa_meta_region>();
    write_damage_meta(out, &damage_regions(rects, size, room));
}

/// What the consumer knows of the source, to decide each answered
/// frame's damage.
struct DamageState {
    /// The next frame sent is whole: set at start, on each format
    /// negotiation and after a frame that did not reach the consumer.
    full: bool,
}

impl DamageState {
    fn new() -> DamageState {
        DamageState { full: true }
    }

    /// The consumer's picture is new or missed a frame.
    fn invalidate(&mut self) {
        self.full = true;
    }

    /// The damage to send with a frame of `size` the compositor answered
    /// with `rects` (`None` for a source that reports no damage), or
    /// `None` when nothing changed: an ext frame without damage events.
    fn answered(&mut self, rects: Option<&[Rect]>, size: (u32, u32)) -> Option<Vec<Rect>> {
        match rects {
            _ if std::mem::take(&mut self.full) => Some(vec![full_rect(size)]),
            None => Some(vec![full_rect(size)]),
            Some([]) => None,
            Some(r) => Some(r.to_vec()),
        }
    }
}

/// What changed in each buffer since it last held a frame, which a capture into it tells the
/// compositor (`damage_buffer`): the damage of every frame answered since, into any buffer. A
/// buffer not listed holds no frame yet, or one lost to a failed capture, and is damaged whole.
#[derive(Debug, Default)]
struct BufferDamage(Vec<(usize, Vec<Rect>)>);

impl BufferDamage {
    /// The damage to send with a capture of a `size` frame into the buffer at `buf`.
    fn of(&self, buf: usize, size: (u32, u32)) -> Vec<Rect> {
        match self.0.iter().find(|(k, _)| *k == buf) {
            Some((_, rects)) => rects.clone(),
            None => vec![full_rect(size)],
        }
    }

    /// The buffer at `buf` holds a `size` frame the compositor said changed `rects` since its last.
    fn filled(&mut self, buf: usize, rects: &[Rect], size: (u32, u32)) {
        for (_, stale) in self.0.iter_mut().filter(|(k, _)| *k != buf) {
            stale.extend_from_slice(rects);
            *stale = damage_regions(stale, size, MAX_DAMAGE_RECTS);
        }
        match self.0.iter_mut().find(|(k, _)| *k == buf) {
            Some((_, stale)) => stale.clear(),
            None => self.0.push((buf, Vec::new())),
        }
    }

    /// The buffer at `buf` is new, gone or holds no frame known.
    fn lost(&mut self, buf: usize) {
        self.0.retain(|(k, _)| *k != buf);
    }
}

/// Whether the frame in `sb` must go out for its `SPA_META_Cursor`
/// alone: the cursor moved, left, or has a new image since the last.
unsafe fn cursor_moved(sb: *mut spa_sys::spa_buffer, d: &Data) -> bool {
    let Some(plane) = d.cursor.as_ref() else {
        return false;
    };
    // SAFETY: `sb` is the buffer the caller dequeued from the stream and
    // still holds.
    if unsafe { find_meta(sb, spa_sys::SPA_META_Cursor) }.is_none() {
        return false;
    }
    let image_in = plane.asked.is_some() && d.wl.cursor_answered();
    cursor_changed(plane.sent, d.wl.cursor_info(), image_in)
}

fn cursor_changed(sent: Option<CursorInfo>, now: CursorInfo, image_in: bool) -> bool {
    image_in || sent != Some(now)
}

fn full_rect((w, h): (u32, u32)) -> Rect {
    Rect {
        x: 0,
        y: 0,
        width: w.min(i32::MAX as u32) as i32,
        height: h.min(i32::MAX as u32) as i32,
    }
}

/// `rects` clamped to a frame of `size`, without the empty ones; their
/// bounding box alone when more than `max` remain.
fn damage_regions(rects: &[Rect], size: (u32, u32), max: usize) -> Vec<Rect> {
    let (w, h) = (i64::from(size.0), i64::from(size.1));
    let edges: Vec<(i64, i64, i64, i64)> = rects
        .iter()
        .map(|r| {
            let (x, y) = (i64::from(r.x), i64::from(r.y));
            (
                x.max(0),
                y.max(0),
                (x + i64::from(r.width)).min(w),
                (y + i64::from(r.height)).min(h),
            )
        })
        .filter(|(x0, y0, x1, y1)| x1 > x0 && y1 > y0)
        .collect();
    let rect = |(x0, y0, x1, y1): (i64, i64, i64, i64)| Rect {
        x: x0 as i32,
        y: y0 as i32,
        width: (x1 - x0) as i32,
        height: (y1 - y0) as i32,
    };
    if edges.len() <= max {
        return edges.into_iter().map(rect).collect();
    }
    let bounds = edges.iter().fold(
        (i64::MAX, i64::MAX, i64::MIN, i64::MIN),
        |(ax0, ay0, ax1, ay1), &(x0, y0, x1, y1)| {
            (ax0.min(x0), ay0.min(y0), ax1.max(x1), ay1.max(y1))
        },
    );
    vec![rect(bounds)]
}

/// Lay `rects` into `out` as `spa_meta_region`s, as many as fit; the
/// slots after them are zeroed, and a region of size 0 ends the list.
fn write_damage_meta(out: &mut [u8], rects: &[Rect]) {
    let len = std::mem::size_of::<spa_sys::spa_meta_region>();
    out.fill(0);
    for (slot, r) in out.chunks_exact_mut(len).zip(rects) {
        let region = spa_sys::spa_meta_region {
            region: spa_sys::spa_region {
                position: spa_sys::spa_point { x: r.x, y: r.y },
                size: spa_sys::spa_rectangle {
                    width: r.width.max(0) as u32,
                    height: r.height.max(0) as u32,
                },
            },
        };
        // SAFETY: `region` is plain C data and the view is exactly its size.
        let bytes = unsafe { std::slice::from_raw_parts(&region as *const _ as *const u8, len) };
        slot.copy_from_slice(bytes);
    }
}

/// Fill the `SPA_META_Cursor` if the consumer asked for one: the
/// pointer's position and hotspot, and its image while it is over the
/// source. The image is the last cursor frame answered; the next is
/// asked for here and read on a later frame, so nothing waits.
unsafe fn stamp_cursor(sb: *mut spa_sys::spa_buffer, d: &mut Data) {
    // SAFETY: `sb` is the buffer the caller dequeued from the stream and
    // still holds.
    let Some(meta) = (unsafe { find_meta(sb, spa_sys::SPA_META_Cursor) }) else {
        return;
    };
    let Some(plane) = d.cursor.as_mut() else {
        return;
    };
    let info = d.wl.cursor_info();
    plane.sent = Some(info);
    let answer = if plane.asked.is_some() {
        d.wl.cursor_answer()
    } else {
        None
    };
    if answer.is_some() || !info.entered {
        plane.asked = None;
    }
    keep_cursor_image(&mut plane.image, answer, info.entered, plane.map.as_slice());
    if info.entered && plane.asked.is_none() {
        plane.asked = d.wl.ask_cursor(&d.session, &plane.buf);
    }
    plane.id = plane.id.wrapping_add(1).max(1);
    let bitmap = plane.image.as_deref().map(|pixels| Bitmap {
        format: spa_video_format(plane.format),
        width: plane.buf.width,
        height: plane.buf.height,
        stride: plane.buf.stride,
        pixels,
    });
    write_cursor_meta(
        // SAFETY: `meta` is an entry of `sb`'s meta array whose `data`
        // `find_meta` checked is non-null; it holds `size` bytes that
        // nothing else touches while we hold the buffer.
        unsafe { std::slice::from_raw_parts_mut((*meta).data as *mut u8, (*meta).size as usize) },
        plane.id,
        info,
        bitmap,
    );
}

/// Update the stamped cursor image from the cursor frame's `answer`:
/// a fresh one copies `pixels`, a failed one or a pointer off the
/// source clears it, and none yet keeps the last.
fn keep_cursor_image(
    image: &mut Option<Vec<u8>>,
    answer: Option<Result<(), CaptureError>>,
    entered: bool,
    pixels: &[u8],
) {
    match answer {
        _ if !entered => *image = None,
        Some(Ok(())) => {
            let v = image.get_or_insert_with(Vec::new);
            v.clear();
            v.extend_from_slice(pixels);
        }
        Some(Err(e)) => {
            log::debug!("cursor capture: {e:?}");
            *image = None;
        }
        None => {}
    }
}

/// The first meta of `type_` in `sb` that has memory behind it.
unsafe fn find_meta(sb: *mut spa_sys::spa_buffer, type_: u32) -> Option<*mut spa_sys::spa_meta> {
    // SAFETY: relies on the caller passing a live `sb`; its `metas` array
    // has `n_metas` entries.
    unsafe {
        (0..(*sb).n_metas as usize)
            .map(|i| (*sb).metas.add(i))
            .find(|m| (**m).type_ == type_ && !(**m).data.is_null())
    }
}

/// Undo the `SPA_META_Busy` count `pw_stream_dequeue_buffer` raised on `sb`, for a dequeue
/// that is neither queued nor returned.
unsafe fn drop_busy(sb: *mut spa_sys::spa_buffer) {
    // SAFETY: relies on the caller passing a live `sb`; a busy meta at least
    // `spa_meta_busy` long holds one, which other processes update atomically.
    unsafe {
        let Some(m) = find_meta(sb, spa_sys::SPA_META_Busy) else {
            return;
        };
        if ((*m).size as usize) < std::mem::size_of::<spa_sys::spa_meta_busy>() {
            return;
        }
        let busy = (*m).data.cast::<spa_sys::spa_meta_busy>();
        AtomicU32::from_ptr(&raw mut (*busy).count).fetch_sub(1, Ordering::SeqCst);
    }
}

/// A cursor image for the meta.
struct Bitmap<'a> {
    format: u32,
    width: u32,
    height: u32,
    stride: u32,
    pixels: &'a [u8],
}

/// The bytes `SPA_META_Cursor` needs for a `w`x`h` BGRA bitmap:
/// the cursor struct, the bitmap struct, the pixels.
fn cursor_meta_size(w: u32, h: u32) -> u32 {
    (std::mem::size_of::<spa_sys::spa_meta_cursor>()
        + std::mem::size_of::<spa_sys::spa_meta_bitmap>()) as u32
        + w * h * 4
}

/// Lay a `spa_meta_cursor` into `out`: id and position always; the
/// bitmap (and hotspot) only when there is one and it fits, else the
/// bitmap offset is 0, which the consumer reads as no cursor image.
fn write_cursor_meta(out: &mut [u8], id: u32, info: CursorInfo, bitmap: Option<Bitmap>) {
    let cur_len = std::mem::size_of::<spa_sys::spa_meta_cursor>();
    let bm_len = std::mem::size_of::<spa_sys::spa_meta_bitmap>();
    if out.len() < cur_len {
        return;
    }
    let mut cur = spa_sys::spa_meta_cursor {
        id,
        flags: 0,
        position: spa_sys::spa_point {
            x: info.x,
            y: info.y,
        },
        hotspot: spa_sys::spa_point {
            x: info.hotspot.0,
            y: info.hotspot.1,
        },
        bitmap_offset: 0,
    };
    if let Some(b) = bitmap {
        let need = cur_len + bm_len + b.pixels.len();
        if out.len() >= need && b.pixels.len() >= (b.stride * b.height) as usize {
            cur.bitmap_offset = cur_len as u32;
            let bm = spa_sys::spa_meta_bitmap {
                format: b.format,
                size: spa_sys::spa_rectangle {
                    width: b.width,
                    height: b.height,
                },
                stride: b.stride as i32,
                offset: bm_len as u32,
            };
            // SAFETY: both structs are plain C data; the byte views are
            // exactly their sizes.
            let bm_bytes =
                unsafe { std::slice::from_raw_parts(&bm as *const _ as *const u8, bm_len) };
            out[cur_len..cur_len + bm_len].copy_from_slice(bm_bytes);
            out[cur_len + bm_len..need]
                .copy_from_slice(&b.pixels[..b.pixels.len().min(need - cur_len - bm_len)]);
        }
    }
    // SAFETY: `cur` is plain C data and the view is exactly its size.
    let cur_bytes = unsafe { std::slice::from_raw_parts(&cur as *const _ as *const u8, cur_len) };
    out[..cur_len].copy_from_slice(cur_bytes);
}

/// The SPA video format of a wl_shm format (BGRA for ARGB8888, as the
/// stream's own mapping).
fn spa_video_format(f: wl_shm::Format) -> u32 {
    spa_format(f).unwrap_or(spa_sys::SPA_VIDEO_FORMAT_BGRA)
}

/// Fill the `SPA_META_Header` if the consumer asked for one.
unsafe fn stamp_header(sb: *mut spa_sys::spa_buffer, seq: u64, flags: u32) {
    // SAFETY: relies on the caller passing a live `sb`.
    for i in 0..unsafe { (*sb).n_metas } as usize {
        // SAFETY: `i < n_metas`, so `m` is an entry of `sb`'s meta array; `h`
        // is only written once `size` covers a whole `spa_meta_header`.
        unsafe {
            let m = (*sb).metas.add(i);
            if (*m).type_ == spa_sys::SPA_META_Header
                && (*m).size as usize >= std::mem::size_of::<spa_sys::spa_meta_header>()
            {
                let h = (*m).data as *mut spa_sys::spa_meta_header;
                let mut ts = libc::timespec {
                    tv_sec: 0,
                    tv_nsec: 0,
                };
                libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts);
                (*h).flags = flags;
                (*h).offset = 0;
                (*h).pts = ts.tv_sec * 1_000_000_000 + ts.tv_nsec;
                (*h).dts_offset = 0;
                (*h).seq = seq;
            }
        }
    }
}

/// A serialized pod that derefs to `Pod`.
pub struct OwnedPod(Vec<u8>);

impl OwnedPod {
    fn serialize(value: &pod::Value) -> OwnedPod {
        let mut bytes = Vec::new();
        pod::serialize::PodSerializer::serialize(Cursor::new(&mut bytes), value).expect("pod");
        OwnedPod(bytes)
    }
}

impl std::ops::Deref for OwnedPod {
    type Target = Pod;
    fn deref(&self) -> &Pod {
        Pod::from_bytes(&self.0).expect("valid pod")
    }
}

/// A refresh rate in mHz as frames a second, reduced (60000 mHz is 60/1).
fn rate_fraction(mhz: u32) -> Fraction {
    let (mut a, mut b) = (mhz.max(1), 1000);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    Fraction {
        num: mhz.max(1) / a,
        denom: 1000 / a,
    }
}

fn spa_format(f: wl_shm::Format) -> Option<u32> {
    Some(match f {
        wl_shm::Format::Argb8888 => spa_sys::SPA_VIDEO_FORMAT_BGRA,
        wl_shm::Format::Xrgb8888 => spa_sys::SPA_VIDEO_FORMAT_BGRx,
        wl_shm::Format::Abgr8888 => spa_sys::SPA_VIDEO_FORMAT_RGBA,
        wl_shm::Format::Xbgr8888 => spa_sys::SPA_VIDEO_FORMAT_RGBx,
        _ => return None,
    })
}

fn prop(key: u32, value: pod::Value) -> pod::Property {
    pod::Property {
        key,
        flags: pod::PropertyFlags::empty(),
        value,
    }
}

/// The modifier property of an `EnumFormat` pod.
enum Modifiers<'a> {
    /// A fixated modifier (MANDATORY).
    Fixed(u64),
    /// The compositor's list, for the consumer to intersect with its
    /// own and send back unfixated (MANDATORY | DONT_FIXATE).
    Choice(&'a [u64]),
}

/// The `EnumFormat` pods, most wanted first: the fixated dma-buf format
/// if there is one, then (with a device) one pod per dma-buf format
/// with its explicit modifiers as a choice, then the shm formats with
/// `preferred` ahead of the rest.
fn format_params(
    c: &Constraints,
    preferred: wl_shm::Format,
    dmabuf: bool,
    fixated: Option<(u32, u64)>,
    refresh: u32,
) -> Vec<OwnedPod> {
    let rate = rate_fraction(refresh);
    let invalid: u64 = gbm::Modifier::Invalid.into();
    let mut pods = Vec::new();
    if let Some((fourcc, m)) = fixated
        && let Some(f) = shm_format_of_fourcc(fourcc)
    {
        pods.extend(format_pod(c, f, Some(Modifiers::Fixed(m)), rate));
    }
    if dmabuf {
        for df in &c.dmabuf_formats {
            let mods: Vec<u64> = df
                .modifiers
                .iter()
                .copied()
                .filter(|m| *m != invalid)
                .collect();
            let Some(f) = shm_format_of_fourcc(df.fourcc) else {
                continue;
            };
            if mods.is_empty() {
                continue;
            }
            pods.extend(format_pod(c, f, Some(Modifiers::Choice(&mods)), rate));
        }
    }
    let mut formats: Vec<wl_shm::Format> = vec![preferred];
    formats.extend(c.shm_formats.iter().copied().filter(|f| *f != preferred));
    pods.extend(
        formats
            .into_iter()
            .filter_map(|f| format_pod(c, f, None, rate)),
    );
    pods
}

/// One `EnumFormat` pod for `f` at the session's size; `None` when the
/// format has no SPA name or the modifier choice is empty.
fn format_pod(
    c: &Constraints,
    f: wl_shm::Format,
    modifiers: Option<Modifiers>,
    max_rate: Fraction,
) -> Option<OwnedPod> {
    let id = spa_format(f)?;
    let mut properties = vec![
        prop(
            spa_sys::SPA_FORMAT_mediaType,
            pod::Value::Id(Id(spa_sys::SPA_MEDIA_TYPE_video)),
        ),
        prop(
            spa_sys::SPA_FORMAT_mediaSubtype,
            pod::Value::Id(Id(spa_sys::SPA_MEDIA_SUBTYPE_raw)),
        ),
        prop(spa_sys::SPA_FORMAT_VIDEO_format, pod::Value::Id(Id(id))),
    ];
    match modifiers {
        Some(Modifiers::Fixed(m)) => properties.push(pod::Property {
            key: spa_sys::SPA_FORMAT_VIDEO_modifier,
            flags: pod::PropertyFlags::MANDATORY,
            value: pod::Value::Long(m as i64),
        }),
        Some(Modifiers::Choice(mods)) => {
            let (first, rest) = mods.split_first()?;
            let mut alternatives = vec![*first as i64];
            alternatives.extend(rest.iter().map(|m| *m as i64));
            properties.push(pod::Property {
                key: spa_sys::SPA_FORMAT_VIDEO_modifier,
                flags: pod::PropertyFlags::MANDATORY | pod::PropertyFlags::DONT_FIXATE,
                value: pod::Value::Choice(pod::ChoiceValue::Long(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Enum {
                        default: *first as i64,
                        alternatives,
                    },
                ))),
            })
        }
        None => {}
    }
    properties.extend([
        prop(
            spa_sys::SPA_FORMAT_VIDEO_size,
            pod::Value::Rectangle(Rectangle {
                width: c.width,
                height: c.height,
            }),
        ),
        prop(
            spa_sys::SPA_FORMAT_VIDEO_framerate,
            pod::Value::Fraction(Fraction { num: 0, denom: 1 }),
        ),
        prop(
            spa_sys::SPA_FORMAT_VIDEO_maxFramerate,
            pod::Value::Choice(pod::ChoiceValue::Fraction(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Range {
                    default: max_rate,
                    min: Fraction { num: 1, denom: 1 },
                    max: max_rate,
                },
            ))),
        ),
    ]);
    Some(OwnedPod::serialize(&pod::Value::Object(pod::Object {
        type_: spa_sys::SPA_TYPE_OBJECT_Format,
        id: spa_sys::SPA_PARAM_EnumFormat,
        properties,
    })))
}

/// `Buffers` (2..8 of them; DmaBuf with `dmabuf_planes` blocks and
/// MemFd when a modifier was negotiated, MemFd alone otherwise) and
/// `Meta` params: the header, the damage (1 to [`MAX_DAMAGE_RECTS`]
/// regions), and the cursor of `cursor_meta` bytes in metadata cursor
/// mode.
fn buffer_params(
    width: u32,
    height: u32,
    dmabuf_planes: Option<u32>,
    cursor_meta: Option<u32>,
) -> Vec<OwnedPod> {
    let (blocks, data_types) = match dmabuf_planes {
        Some(planes) => (
            planes.max(1) as i32,
            vec![1 << spa_sys::SPA_DATA_DmaBuf, 1 << spa_sys::SPA_DATA_MemFd],
        ),
        None => (1, vec![1 << spa_sys::SPA_DATA_MemFd]),
    };
    let buffers = OwnedPod::serialize(&pod::Value::Object(pod::Object {
        type_: spa_sys::SPA_TYPE_OBJECT_ParamBuffers,
        id: spa_sys::SPA_PARAM_Buffers,
        properties: vec![
            prop(
                spa_sys::SPA_PARAM_BUFFERS_buffers,
                pod::Value::Choice(pod::ChoiceValue::Int(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Range {
                        default: 4,
                        min: 2,
                        max: 8,
                    },
                ))),
            ),
            prop(spa_sys::SPA_PARAM_BUFFERS_blocks, pod::Value::Int(blocks)),
            prop(
                spa_sys::SPA_PARAM_BUFFERS_size,
                pod::Value::Int((width * height * 4) as i32),
            ),
            prop(
                spa_sys::SPA_PARAM_BUFFERS_stride,
                pod::Value::Int((width * 4) as i32),
            ),
            prop(spa_sys::SPA_PARAM_BUFFERS_align, pod::Value::Int(16)),
            prop(
                spa_sys::SPA_PARAM_BUFFERS_dataType,
                pod::Value::Choice(pod::ChoiceValue::Int(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Flags {
                        default: data_types[0],
                        flags: data_types,
                    },
                ))),
            ),
        ],
    }));
    let header = OwnedPod::serialize(&pod::Value::Object(pod::Object {
        type_: spa_sys::SPA_TYPE_OBJECT_ParamMeta,
        id: spa_sys::SPA_PARAM_Meta,
        properties: vec![
            prop(
                spa_sys::SPA_PARAM_META_type,
                pod::Value::Id(Id(spa_sys::SPA_META_Header)),
            ),
            prop(
                spa_sys::SPA_PARAM_META_size,
                pod::Value::Int(std::mem::size_of::<spa_sys::spa_meta_header>() as i32),
            ),
        ],
    }));
    let region = std::mem::size_of::<spa_sys::spa_meta_region>() as i32;
    let damage = OwnedPod::serialize(&pod::Value::Object(pod::Object {
        type_: spa_sys::SPA_TYPE_OBJECT_ParamMeta,
        id: spa_sys::SPA_PARAM_Meta,
        properties: vec![
            prop(
                spa_sys::SPA_PARAM_META_type,
                pod::Value::Id(Id(spa_sys::SPA_META_VideoDamage)),
            ),
            prop(
                spa_sys::SPA_PARAM_META_size,
                pod::Value::Choice(pod::ChoiceValue::Int(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Range {
                        default: region * MAX_DAMAGE_RECTS as i32,
                        min: region,
                        max: region * MAX_DAMAGE_RECTS as i32,
                    },
                ))),
            ),
        ],
    }));
    let mut params = vec![buffers, header, damage];
    if let Some(size) = cursor_meta {
        params.push(OwnedPod::serialize(&pod::Value::Object(pod::Object {
            type_: spa_sys::SPA_TYPE_OBJECT_ParamMeta,
            id: spa_sys::SPA_PARAM_Meta,
            properties: vec![
                prop(
                    spa_sys::SPA_PARAM_META_type,
                    pod::Value::Id(Id(spa_sys::SPA_META_Cursor)),
                ),
                prop(spa_sys::SPA_PARAM_META_size, pod::Value::Int(size as i32)),
            ],
        })));
    }
    params
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_u32(b: &[u8], at: usize) -> u32 {
        u32::from_ne_bytes(b[at..at + 4].try_into().unwrap())
    }

    fn readable(fd: std::os::fd::RawFd) -> bool {
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd, no wait.
        unsafe { libc::poll(&mut pfd, 1, 0) == 1 }
    }

    #[test]
    fn only_a_buffer_of_the_announced_size_is_asked_into() {
        let c = Constraints {
            width: 800,
            height: 600,
            ..Default::default()
        };
        assert!(fits((800, 600), &c));
        assert!(!fits((1024, 600), &c), "a wider buffer waits");
        assert!(!fits((800, 480), &c), "a shorter buffer waits");
    }

    #[test]
    fn a_repeated_constraints_failure_announces_once() {
        let mut announced = Constraints {
            width: 800,
            height: 600,
            ..Default::default()
        };
        let resized = Constraints {
            width: 1024,
            height: 768,
            ..Default::default()
        };
        assert!(
            adopt(&mut announced, resized.clone()),
            "the new size is announced"
        );
        assert_eq!((announced.width, announced.height), (1024, 768));
        assert!(
            !adopt(&mut announced, resized),
            "the same size again is not"
        );
    }

    #[test]
    fn an_error_or_a_disconnect_after_the_report_ends_the_cast() {
        let error = StreamState::Error("connection error".into());
        assert!(ends_cast(true, &error), "an error after the report ends it");
        assert!(
            ends_cast(false, &error),
            "an error before the report ends it"
        );
        assert!(
            ends_cast(true, &StreamState::Unconnected),
            "a disconnect ends it"
        );
        assert!(
            !ends_cast(false, &StreamState::Unconnected),
            "the unconnected start does not end it"
        );
        for live in [
            StreamState::Connecting,
            StreamState::Paused,
            StreamState::Streaming,
        ] {
            assert!(!ends_cast(true, &live), "{live:?} keeps the cast");
        }
    }

    #[test]
    fn a_wake_with_no_frame_out_reads_what_the_compositor_sent() {
        use std::io::Write;
        let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().expect("socketpair");
        let mut wl = Wayland::over(ours);
        theirs
            .write_all(&crate::wayland::sync_done())
            .expect("write");
        assert!(readable(wl.fd()));
        assert_eq!(wake(&mut wl, false), Wake::Nothing);
        assert!(!readable(wl.fd()), "the socket is read empty");
    }

    #[test]
    fn a_closed_compositor_ends_the_cast_with_no_frame_out() {
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().expect("socketpair");
        let mut wl = Wayland::over(ours);
        drop(theirs);
        assert_eq!(wake(&mut wl, false), Wake::Ended);
    }

    #[test]
    fn a_buffer_is_no_frame_until_a_capture_fills_it() {
        // SAFETY: a plain C struct, for which all zeroes is valid.
        let mut chunk: spa_sys::spa_chunk = unsafe { std::mem::zeroed() };
        chunk.size = 4096;
        unfilled(&mut chunk, 64, 256);
        assert_eq!((chunk.offset, chunk.stride), (64, 256));
        assert_eq!(chunk.size, 0, "a new buffer holds no bytes");
        assert_ne!(
            chunk.flags & spa_sys::SPA_CHUNK_FLAG_CORRUPTED as i32,
            0,
            "a new buffer is marked corrupted"
        );
        filled(&mut chunk, 4096);
        assert_eq!((chunk.size, chunk.flags), (4096, 0));
    }

    #[test]
    fn find_meta_skips_a_meta_without_data() {
        let mut bytes = [0u8; 8];
        let mut metas = [
            spa_sys::spa_meta {
                type_: spa_sys::SPA_META_Cursor,
                size: 0,
                data: std::ptr::null_mut(),
            },
            spa_sys::spa_meta {
                type_: spa_sys::SPA_META_Cursor,
                size: bytes.len() as u32,
                data: bytes.as_mut_ptr().cast(),
            },
        ];
        let mut sb = spa_sys::spa_buffer {
            n_metas: 1,
            n_datas: 0,
            metas: metas.as_mut_ptr(),
            datas: std::ptr::null_mut(),
        };
        // SAFETY: `sb` points at `metas`, which outlives both calls.
        let first = unsafe { find_meta(&mut sb, spa_sys::SPA_META_Cursor) };
        assert_eq!(first, None, "a meta with null data is not found");
        sb.n_metas = 2;
        // SAFETY: as above.
        let second = unsafe { find_meta(&mut sb, spa_sys::SPA_META_Cursor) };
        assert_eq!(second, Some(metas[1..].as_mut_ptr()));
    }

    #[test]
    fn drop_busy_takes_one_from_the_busy_count() {
        let mut busy = spa_sys::spa_meta_busy { flags: 0, count: 2 };
        let mut metas = [spa_sys::spa_meta {
            type_: spa_sys::SPA_META_Busy,
            size: std::mem::size_of::<spa_sys::spa_meta_busy>() as u32,
            data: (&raw mut busy).cast(),
        }];
        let mut sb = spa_sys::spa_buffer {
            n_metas: 1,
            n_datas: 0,
            metas: metas.as_mut_ptr(),
            datas: std::ptr::null_mut(),
        };
        // SAFETY: `sb` points at `metas`, whose data is `busy`; both outlive the call.
        unsafe { drop_busy(&mut sb) };
        assert_eq!(busy.count, 1);
    }

    #[test]
    fn cursor_meta_carries_position_and_a_bitmap_when_it_fits() {
        let info = CursorInfo {
            entered: true,
            x: 100,
            y: 200,
            hotspot: (3, 4),
        };
        let px = vec![0xAAu8; 2 * 2 * 4];
        let bm = Bitmap {
            format: spa_sys::SPA_VIDEO_FORMAT_BGRA,
            width: 2,
            height: 2,
            stride: 8,
            pixels: &px,
        };
        let mut out = vec![0u8; cursor_meta_size(2, 2) as usize];
        write_cursor_meta(&mut out, 7, info, Some(bm));
        let cur = std::mem::size_of::<spa_sys::spa_meta_cursor>();
        let bml = std::mem::size_of::<spa_sys::spa_meta_bitmap>();
        assert_eq!(read_u32(&out, 0), 7, "id");
        assert_eq!(read_u32(&out, 8) as i32, 100);
        assert_eq!(read_u32(&out, 12) as i32, 200);
        assert_eq!(read_u32(&out, 16) as i32, 3);
        assert_eq!(read_u32(&out, 24) as usize, cur, "bitmap offset");
        assert_eq!(read_u32(&out, cur), spa_sys::SPA_VIDEO_FORMAT_BGRA);
        assert_eq!(read_u32(&out, cur + 4), 2);
        assert_eq!(read_u32(&out, cur + 16) as usize, bml, "pixel offset");
        assert_eq!(&out[cur + bml..], &px[..]);
    }

    #[test]
    fn the_cursor_image_waits_for_no_answer() {
        let mut image = None;
        keep_cursor_image(&mut image, Some(Ok(())), true, &[1, 2]);
        assert_eq!(image.as_deref(), Some(&[1, 2][..]), "an answer is copied");
        keep_cursor_image(&mut image, None, true, &[9, 9]);
        assert_eq!(
            image.as_deref(),
            Some(&[1, 2][..]),
            "with the next frame out, the last image stays and the buffer is not read"
        );
        keep_cursor_image(&mut image, Some(Ok(())), true, &[3, 4]);
        assert_eq!(image.as_deref(), Some(&[3, 4][..]));
        keep_cursor_image(&mut image, None, false, &[3, 4]);
        assert_eq!(image, None, "a pointer off the source has no image");
        keep_cursor_image(&mut image, Some(Ok(())), true, &[5, 6]);
        keep_cursor_image(
            &mut image,
            Some(Err(CaptureError::Failed(FailureReason::Unknown))),
            true,
            &[5, 6],
        );
        assert_eq!(image, None, "a failed frame has no image");
    }

    #[test]
    fn a_left_pointer_or_a_small_meta_has_no_bitmap() {
        let info = CursorInfo {
            entered: false,
            x: 1,
            y: 2,
            hotspot: (0, 0),
        };
        let mut out = vec![0xFFu8; cursor_meta_size(2, 2) as usize];
        write_cursor_meta(&mut out, 1, info, None);
        assert_eq!(read_u32(&out, 24), 0);
        let px = vec![0u8; 16];
        let bm = Bitmap {
            format: 12,
            width: 2,
            height: 2,
            stride: 8,
            pixels: &px,
        };
        let mut small = vec![0u8; std::mem::size_of::<spa_sys::spa_meta_cursor>() + 4];
        write_cursor_meta(&mut small, 2, info, Some(bm));
        assert_eq!(read_u32(&small, 0), 2);
        assert_eq!(read_u32(&small, 24), 0, "does not fit: no bitmap");
    }

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn damage_is_clamped_to_the_frame() {
        let got = damage_regions(&[rect(1900, 1060, 100, 100)], (1920, 1080), 16);
        assert_eq!(got, vec![rect(1900, 1060, 20, 20)]);
        let got = damage_regions(&[rect(-10, -5, 30, 15)], (1920, 1080), 16);
        assert_eq!(got, vec![rect(0, 0, 20, 10)]);
    }

    #[test]
    fn empty_damage_is_dropped() {
        let got = damage_regions(
            &[
                rect(10, 10, 0, 5),
                rect(10, 10, 5, 0),
                rect(2000, 10, 50, 50),
                rect(5, 5, 10, 10),
            ],
            (1920, 1080),
            16,
        );
        assert_eq!(got, vec![rect(5, 5, 10, 10)]);
    }

    #[test]
    fn too_many_rects_become_their_bounding_box() {
        let rects: Vec<Rect> = (0..17).map(|i| rect(10 + i * 20, 50 + i, 10, 10)).collect();
        let got = damage_regions(&rects, (1920, 1080), 16);
        assert_eq!(got, vec![rect(10, 50, 330, 26)]);
        assert_eq!(damage_regions(&rects[..16], (1920, 1080), 16).len(), 16);
    }

    const FHD: (u32, u32) = (1920, 1080);

    #[test]
    fn a_first_frame_is_fully_damaged() {
        let full = Some(vec![rect(0, 0, 1920, 1080)]);
        let small = [rect(5, 5, 10, 10)];
        let mut d = DamageState::new();
        assert_eq!(d.answered(Some(&small), FHD), full);
        assert_eq!(d.answered(Some(&small), FHD), Some(small.to_vec()));
        assert_eq!(
            d.answered(None, FHD),
            full,
            "a source without damage reports is fully damaged"
        );
    }

    #[test]
    fn an_unchanged_frame_is_not_queued() {
        let mut d = DamageState::new();
        assert_eq!(
            d.answered(Some(&[]), FHD),
            Some(vec![rect(0, 0, 1920, 1080)]),
            "the first frame goes out whole"
        );
        assert_eq!(d.answered(Some(&[]), FHD), None);
        assert_eq!(d.answered(Some(&[]), FHD), None);
        let small = [rect(5, 5, 10, 10)];
        assert_eq!(d.answered(Some(&small), FHD), Some(small.to_vec()));
    }

    #[test]
    fn a_frame_after_a_dropped_one_is_fully_damaged() {
        let full = Some(vec![rect(0, 0, 1920, 1080)]);
        let small = [rect(5, 5, 10, 10)];
        let mut d = DamageState::new();
        d.answered(Some(&small), FHD);
        d.invalidate();
        assert_eq!(d.answered(Some(&small), FHD), full);
        d.invalidate();
        assert_eq!(
            d.answered(Some(&[]), FHD),
            full,
            "an unchanged frame after a drop is sent whole"
        );
        assert_eq!(d.answered(Some(&small), FHD), Some(small.to_vec()));
    }

    #[test]
    fn a_renegotiated_stream_starts_fully_damaged() {
        let small = [rect(5, 5, 10, 10)];
        let mut d = DamageState::new();
        d.answered(Some(&small), FHD);
        d.invalidate();
        assert_eq!(
            d.answered(Some(&small), (1280, 720)),
            Some(vec![rect(0, 0, 1280, 720)]),
            "the whole 1280x720 frame"
        );
    }

    #[test]
    fn a_buffer_that_never_held_a_frame_is_asked_for_whole() {
        let mut d = BufferDamage::default();
        assert_eq!(d.of(1, FHD), vec![rect(0, 0, 1920, 1080)]);
        d.filled(1, &[rect(0, 0, 1920, 1080)], FHD);
        assert_eq!(
            d.of(2, FHD),
            vec![rect(0, 0, 1920, 1080)],
            "nor does buffer 2"
        );
        assert_eq!(d.of(1, FHD), Vec::new(), "buffer 1 holds the latest frame");
    }

    #[test]
    fn a_buffer_is_asked_for_the_damage_of_every_frame_since_it_was_filled() {
        let mut d = BufferDamage::default();
        for buf in [1, 2, 3] {
            d.filled(buf, &[], FHD);
        }
        let (a, b, c) = (
            rect(10, 10, 2, 16),
            rect(400, 300, 8, 8),
            rect(1000, 50, 30, 20),
        );
        d.filled(1, &[a], FHD);
        d.filled(2, &[b], FHD);
        assert_eq!(
            d.of(3, FHD),
            vec![a, b],
            "both frames since buffer 3 was filled"
        );
        d.filled(3, &[c], FHD);
        assert_eq!(d.of(1, FHD), vec![b, c], "buffer 1 already holds a");
        d.filled(1, &[], FHD);
        assert_eq!(
            d.of(1, FHD),
            Vec::new(),
            "an unchanged frame leaves it current"
        );
        assert_eq!(d.of(2, FHD), vec![c]);
    }

    #[test]
    fn a_buffer_that_lost_its_frame_is_asked_for_whole_again() {
        let mut d = BufferDamage::default();
        d.filled(1, &[], FHD);
        d.filled(2, &[], FHD);
        d.lost(1);
        assert_eq!(
            d.of(1, FHD),
            vec![rect(0, 0, 1920, 1080)],
            "a failed capture"
        );
        d.filled(1, &[], FHD);
        assert_eq!(d.of(1, FHD), Vec::new());
        assert_eq!(d.of(2, FHD), Vec::new(), "the others keep what they had");
    }

    #[test]
    fn a_buffers_damage_past_the_rect_limit_is_its_bounds() {
        let mut d = BufferDamage::default();
        d.filled(1, &[], FHD);
        for i in 0..20 {
            d.filled(2, &[rect(10 * i, 10 * i, 5, 5)], FHD);
        }
        let asked = d.of(1, FHD);
        assert!(asked.len() <= MAX_DAMAGE_RECTS, "{} rects", asked.len());
        let inside = |r: Rect, o: &Rect| {
            r.x >= o.x
                && r.y >= o.y
                && r.x + r.width <= o.x + o.width
                && r.y + r.height <= o.y + o.height
        };
        for i in 0..20 {
            let r = rect(10 * i, 10 * i, 5, 5);
            assert!(asked.iter().any(|o| inside(r, o)), "{r:?} in {asked:?}");
        }
    }

    #[test]
    fn a_cursor_move_on_an_unchanged_screen_is_sent() {
        let at = |x| CursorInfo {
            entered: true,
            x,
            y: 10,
            hotspot: (0, 0),
        };
        assert!(cursor_changed(None, at(5), false), "nothing stamped yet");
        assert!(!cursor_changed(Some(at(5)), at(5), false));
        assert!(cursor_changed(Some(at(5)), at(6), false));
        assert!(cursor_changed(Some(at(5)), at(5), true), "a new image");
        let left = CursorInfo {
            entered: false,
            ..at(5)
        };
        assert!(cursor_changed(Some(at(5)), left, false));
    }

    #[test]
    fn an_unchanged_frame_waits_one_wake_for_a_cursor_image_out() {
        assert_eq!(unchanged(true, true, true), Unchanged::Send);
        assert_eq!(
            unchanged(false, true, true),
            Unchanged::Hold,
            "held while the cursor image is out"
        );
        assert_eq!(
            unchanged(false, true, false),
            Unchanged::Ask,
            "a held frame whose image did not come goes back"
        );
        assert_eq!(unchanged(false, false, true), Unchanged::Ask);
    }

    #[test]
    fn a_failed_capture_marks_every_plane_corrupted() {
        // SAFETY: plain C structs, for which all zeroes is valid.
        let mut chunks: [spa_sys::spa_chunk; 2] = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        let mut datas: [spa_sys::spa_data; 2] = unsafe { std::mem::zeroed() };
        for (data, chunk) in datas.iter_mut().zip(&mut chunks) {
            chunk.size = 4096;
            data.chunk = chunk;
        }
        // SAFETY: as above.
        let mut sb: spa_sys::spa_buffer = unsafe { std::mem::zeroed() };
        sb.n_datas = 2;
        sb.datas = datas.as_mut_ptr();
        // SAFETY: `sb` has two data entries, each with a chunk.
        unsafe { corrupted(&mut sb) };
        for chunk in &chunks {
            assert_eq!(
                (chunk.size, chunk.flags),
                (0, spa_sys::SPA_CHUNK_FLAG_CORRUPTED as i32),
                "both planes"
            );
        }
    }

    #[test]
    fn damage_meta_lists_the_rects_then_an_empty_region() {
        let region = std::mem::size_of::<spa_sys::spa_meta_region>();
        let mut out = vec![0xFFu8; 3 * region];
        write_damage_meta(&mut out, &[rect(1, 2, 3, 4)]);
        let words: Vec<u32> = (0..out.len() / 4).map(|i| read_u32(&out, i * 4)).collect();
        assert_eq!(words, vec![1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn frames_that_go_out_are_asked_one_period_apart() {
        let t = Instant::now();
        let mut pace = Pace {
            period: period(30, 1),
            ..Pace::default()
        };
        assert_eq!(pace.due(), None, "the first ask goes at once");
        pace.asked = Some(t);
        pace.went_out();
        assert_eq!(pace.due(), Some(t + Duration::from_nanos(33_333_333)));
        pace.asked = Some(t + Duration::from_millis(50));
        assert_eq!(
            pace.due(),
            Some(t + Duration::from_nanos(33_333_333)),
            "a re-ask after an unchanged frame does not move the next ask"
        );
        pace.went_out();
        assert_eq!(pace.due(), Some(t + Duration::from_nanos(83_333_333)));
    }

    /// The times `flush` runs a cycle at, waking at each due time until it runs out.
    fn flushes(flush: &mut Flush) -> Vec<Instant> {
        let mut cycles = Vec::new();
        while let Some(at) = flush.at() {
            assert!(flush.due(at));
            cycles.push(at);
        }
        cycles
    }

    #[test]
    fn a_started_flush_runs_its_series_of_empty_cycles_and_stops() {
        let t = Instant::now();
        let mut flush = Flush::default();
        assert!(!flush.due(t + FLUSHES[5]), "no series before a start");
        flush.went_out(t);
        assert_eq!(flush.at(), None, "a frame alone starts none");
        flush.start(t);
        assert!(!flush.due(t + FLUSHES[0] / 2), "not yet due");
        assert_eq!(flushes(&mut flush), FLUSHES.map(|f| t + f));
        assert!(!flush.due(t + 10 * FLUSHES[5]), "the series ran out");
        flush.went_out(t + 10 * FLUSHES[5]);
        assert_eq!(flush.at(), None, "a frame after the series starts none");
    }

    #[test]
    fn the_first_frame_during_the_flush_series_starts_it_over_and_later_ones_do_not() {
        let t = Instant::now();
        let mut flush = Flush::default();
        flush.start(t);
        assert!(flush.due(t + FLUSHES[1]));
        let frame = t + FLUSHES[2];
        flush.went_out(frame);
        flush.went_out(frame + FLUSHES[3]);
        assert_eq!(flushes(&mut flush), FLUSHES.map(|f| frame + f));
    }

    #[test]
    fn a_late_wake_runs_one_flush_cycle_for_the_offsets_it_passed() {
        let t = Instant::now();
        let mut flush = Flush::default();
        flush.start(t);
        assert!(flush.due(t + FLUSHES[3]));
        assert!(!flush.due(t + FLUSHES[3]), "one cycle for four offsets");
        assert_eq!(flush.at(), Some(t + FLUSHES[4]));
    }

    /// The checks `relink` makes, waking at each due time until it runs out, and whether each owed
    /// a whole frame; `sent` says whether a frame went out before each.
    fn checks(relink: &mut Relink, sent: impl Fn(usize) -> bool) -> Vec<bool> {
        let mut owed = Vec::new();
        while let Some(at) = relink.at() {
            if sent(owed.len()) {
                relink.went_out();
            }
            owed.push(relink.owed(at));
        }
        owed
    }

    #[test]
    fn a_link_to_a_still_screen_is_owed_a_whole_frame_at_every_check_until_the_series_ends() {
        let t = Instant::now();
        let mut relink = Relink::default();
        assert!(!relink.owed(t + FLUSHES[5]), "no series before a link");
        relink.start(t);
        assert!(!relink.owed(t + FLUSHES[0] / 2), "not yet due");
        assert_eq!(checks(&mut relink, |_| false), [true; 6]);
        assert!(!relink.owed(t + 10 * FLUSHES[5]), "the series ran out");
    }

    #[test]
    fn a_frame_that_went_out_since_the_check_before_skips_the_whole_frame() {
        let mut relink = Relink::default();
        relink.start(Instant::now());
        assert_eq!(checks(&mut relink, |_| true), [false; 6], "a busy screen");
        relink.start(Instant::now());
        assert_eq!(
            checks(&mut relink, |i| i == 0 || i == 3),
            [false, true, true, false, true, true]
        );
    }

    #[test]
    fn the_frame_asked_whole_for_a_link_is_not_the_screens() {
        let mut relink = Relink::default();
        relink.start(Instant::now());
        let mut owed = Vec::new();
        while let Some(at) = relink.at() {
            let o = relink.owed(at);
            if o {
                relink.asked_whole();
                relink.went_out();
            }
            owed.push(o);
        }
        assert_eq!(owed, [true; 6]);
    }

    #[test]
    fn a_late_wake_makes_one_relink_check_for_the_offsets_it_passed() {
        let t = Instant::now();
        let mut relink = Relink::default();
        relink.start(t);
        assert!(relink.owed(t + FLUSHES[3]));
        assert!(!relink.owed(t + FLUSHES[3]), "one check for four offsets");
        assert_eq!(relink.at(), Some(t + FLUSHES[4]));
    }

    #[test]
    fn a_rate_of_zero_leaves_asks_unpaced() {
        let mut pace = Pace {
            period: period(0, 1),
            ..Pace::default()
        };
        pace.asked = Some(Instant::now());
        pace.went_out();
        assert_eq!(pace.due(), None);
    }

    #[test]
    fn the_offered_maximum_rate_is_the_refresh_rate_reduced() {
        let f = |mhz| {
            let r = rate_fraction(mhz);
            (r.num, r.denom)
        };
        assert_eq!(f(60_000), (60, 1));
        assert_eq!(f(59_940), (2997, 50));
        assert_eq!(f(143_856), (17982, 125));
    }

    #[test]
    fn the_timer_fires_once_after_it_is_armed() {
        let timer = Timer::new().unwrap();
        let fd = timer.0.as_raw_fd();
        assert!(!readable(fd), "a new timer is disarmed");
        timer.arm(Duration::ZERO);
        std::thread::sleep(Duration::from_millis(5));
        assert!(readable(fd), "a zero wait still fires");
        timer.clear();
        assert!(!readable(fd), "a read clears it, and it does not repeat");
    }

    #[test]
    fn a_consumer_leaving_while_another_stays_renews_the_buffers() {
        let mut c = Consumers::default();
        c.linked(80, 60, 60);
        c.linked(81, 60, 60);
        assert!(c.unlinked(81), "one consumer of two left");
        assert!(!c.unlinked(80), "the last consumer leaves no one to serve");
    }

    #[test]
    fn only_links_out_of_the_stream_node_are_consumers() {
        let mut c = Consumers::default();
        c.linked(80, 60, 60);
        c.linked(81, 60, 60);
        c.linked(90, 70, 60);
        assert!(!c.unlinked(90), "a link of another node");
        assert!(!c.unlinked(60), "the node itself, not a link");
        c.linked(81, 60, 60);
        assert!(c.unlinked(81), "a link listed twice is one consumer");
        assert!(!c.unlinked(80));
    }
}
