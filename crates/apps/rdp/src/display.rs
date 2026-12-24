//! The client's picture and pointer: each shared screen as H.264 on its own surface or as bitmaps.
//! The portal session opens on the first activation after the login.

mod regrant;
mod screens;
#[cfg(test)]
mod tests;

use crate::client::ClientLayout;
use crate::console::{self, Console, Joined};
use crate::control::Status;
use crate::encode::choice;
use crate::encode::ffmpeg::Ffmpeg;
use crate::encode::probe::Backend;
use crate::encode::{Codec, Done, Encoded, Encoder, Job, Switch, Worker};
use crate::gfx::{Gfx, Prepared, Video};
use crate::input::{self, Feed, SharedMoves};
use crate::layout::{Desk, Kind, Pairing, ScreenRect};
use crate::listen::{Ending, Shown};
use crate::portal::{self, Grant};
use crate::stream::{self, CursorImage, DRM_FORMAT_MOD_LINEAR, Frame, Offer, SizeChange};
use ironrdp_displaycontrol::pdu::DisplayControlMonitorLayout;
use ironrdp_pdu::geometry::InclusiveRectangle;
use ironrdp_pdu::pointer::PointerPositionAttribute;
use ironrdp_pdu::rdp::server_error_info::ProtocolIndependentCode;
use ironrdp_server::{
    BitmapUpdate, DesktopSize, DisplayContext, DisplayUpdate, ErrorInfo, RGBAPointer,
    RdpServerDisplay, RdpServerDisplayUpdates, ServerError, ServerErrorExt, ServerErrorKind,
    ServerResult,
};
use regrant::Again;
use repriseconf::remote::{EncoderChoice, Quality, RemoteDesktop};
use screens::{Joint, Lives, Pointer, gone_with_all};
use std::collections::VecDeque;
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;

/// The size a client is first told before any picture was shared.
pub const UNSHARED: DesktopSize = DesktopSize {
    width: 1024,
    height: 768,
};
/// What PipeWire's screen streams name the program.
const APP: &str = "Remote Desktop";
/// The most monitors a client's Display Control layout may give, as many as its Client Monitor
/// Data holds.
const MAX_MONITORS: u32 = 16;
/// The largest pointer every client takes, used until an activation gives the client's own.
const ANY_CLIENT_POINTER: usize = 32;
/// How long a frame the encoder cannot read waits before the stream is asked to negotiate
/// again, and as long again before the next encoder takes over.
const HOLD: Duration = Duration::from_secs(1);
/// How long after an activation or resize a screen logs at debug each step its frames take until
/// the first H.264 frame is sent.
const TRACE: Duration = Duration::from_secs(60);

/// A desktop size shared between the parts of the server that read it.
pub type ToldSize = Arc<Mutex<DesktopSize>>;

/// The size one connection told its client, and the size last told on any connection, which
/// the next connection starts at.
#[derive(Clone)]
struct Told {
    size: ToldSize,
    last: ToldSize,
}

impl Told {
    fn new(last: ToldSize) -> Told {
        let size = Arc::new(Mutex::new(*last.lock().unwrap()));
        Told { size, last }
    }

    fn get(&self) -> DesktopSize {
        *self.size.lock().unwrap()
    }

    fn set(&self, size: DesktopSize) {
        *self.size.lock().unwrap() = size;
        *self.last.lock().unwrap() = size;
    }

    /// The desktop a client was offered for its monitors; the next connection still starts at
    /// `last`.
    fn offered(&self, size: DesktopSize) {
        *self.size.lock().unwrap() = size;
    }
}

/// The H.264 encoders found at start.
#[derive(Default)]
pub struct Picture {
    /// The render node they code on.
    pub device: PathBuf,
    /// The backends that coded the probe's test frame, best first, each with the dma-buf
    /// modifiers it maps, LINEAR first.
    pub working: Vec<(Backend, Vec<u64>)>,
    /// The modifiers the CPU reads, for bitmaps: LINEAR, or none where only shared memory reads.
    pub cpu: Vec<u64>,
}

impl Picture {
    pub fn backends(&self) -> Vec<Backend> {
        self.working.iter().map(|(b, _)| *b).collect()
    }

    fn modifiers(&self, backend: Backend) -> &[u64] {
        (self.working.iter())
            .find(|(b, _)| *b == backend)
            .map_or(&[DRM_FORMAT_MOD_LINEAR], |(_, m)| m.as_slice())
    }
}

/// The probe's find, None while it runs.
pub type Probed = watch::Receiver<Option<Arc<Picture>>>;

/// The probe's find once it is in; nothing works if the probe thread died.
pub async fn probed(probed: &mut Probed) -> Arc<Picture> {
    let found = probed.wait_for(Option::is_some).await;
    found.ok().and_then(|p| p.clone()).unwrap_or_default()
}

/// The settings a connection follows while it runs, and the status it reports its encoder in.
#[derive(Clone)]
pub struct Links {
    pub config: watch::Receiver<RemoteDesktop>,
    pub status: watch::Sender<Status>,
    /// How many [`Live`]s run; the last to drop puts the configured encoder back in `status`.
    pub lives: Arc<AtomicUsize>,
    /// How long a portal that does not answer yet is tried again, for a session still starting.
    pub portal_wait: Duration,
}

/// What the stream offers while H.264 is sent: the tiled modifiers when there are any. LINEAR
/// stays out, as the producer keeps a format the new offer still allows.
fn h264_modifiers(importable: &[u64]) -> Vec<u64> {
    let tiled: Vec<u64> = (importable.iter())
        .copied()
        .filter(|&m| m != DRM_FORMAT_MOD_LINEAR)
        .collect();
    match tiled.is_empty() {
        true => importable.to_vec(),
        false => tiled,
    }
}

/// Sharp and balanced code AVC444 where the client takes it; speed keeps to AVC420.
fn sharp_text(quality: Quality) -> bool {
    quality != Quality::Speed
}

/// The time between two encoded frames at `frame_rate` frames per second, rounded to the
/// nanosecond.
pub fn frame_interval(frame_rate: u32) -> Duration {
    let rate = u64::from(frame_rate.max(1));
    Duration::from_nanos((1_000_000_000 + rate / 2) / rate)
}

pub struct Display {
    told: Told,
    picture: Probed,
    /// The connection's graphics pipeline, when an H.264 encoder works or the probe still runs.
    gfx: Option<Gfx>,
    /// The portal session was granted and its screens stream.
    started: bool,
    /// The picture's state between activations; out while an [`Updates`] sends from it.
    live: Arc<Mutex<Option<Lives>>>,
    /// The client's input, until the portal session it goes to is open.
    input: Option<Feed>,
    moves: SharedMoves,
    links: Links,
    /// Until the portal session is granted.
    shown: Option<Shown>,
    ending: Ending,
    client: ClientLayout,
    /// The size the client asked for on activation.
    client_size: Option<DesktopSize>,
    /// The size its Client Core Data asks for, kept by [`Display::offer_whole`]: the screens' size
    /// should this viewer come to own a lock-mode run.
    asked: Arc<Mutex<Option<DesktopSize>>>,
    console: Console,
    /// Its place in the console's run, from the first activation on.
    joined: Option<Joined>,
    /// The client's Display Control layouts, read by its run once it joins.
    layouts: UnboundedSender<Vec<console::Monitor>>,
    layouts_rx: Option<UnboundedReceiver<Vec<console::Monitor>>>,
    /// The screens' joint once granted, which takes the layouts this viewer publishes.
    published_to: Arc<Mutex<Option<Joint>>>,
}

/// What a connection tells its display: how to report the session shown and its screens gone,
/// the monitors its client sent, and the console its run of viewers is on.
pub struct Connection {
    pub shown: Shown,
    pub ending: Ending,
    pub client: ClientLayout,
    pub console: Console,
}

impl Display {
    /// A connection that starts at `last`, the size last told on any connection.
    pub fn new(
        last: ToldSize,
        input: Feed,
        picture: Probed,
        gfx: Option<Gfx>,
        links: Links,
        connection: Connection,
    ) -> Display {
        let (layouts, layouts_rx) = unbounded_channel();
        Display {
            told: Told::new(last),
            picture,
            gfx,
            links,
            started: false,
            live: Arc::default(),
            moves: input.moves.clone(),
            input: Some(input),
            shown: Some(connection.shown),
            ending: connection.ending,
            client: connection.client,
            client_size: None,
            asked: Arc::default(),
            console: connection.console,
            joined: None,
            layouts,
            layouts_rx: Some(layouts_rx),
            published_to: Arc::default(),
        }
    }

    /// The offer to a client whose monitors span no desktop: the size it asked for in lock mode,
    /// where its owner's screens are made at that size and another viewer's are fitted into it,
    /// else the size last told.
    pub fn offer_whole(&self) -> impl Fn(DesktopSize) -> DesktopSize + Send + 'static {
        let (told, console, kept) = (self.told.clone(), self.console.clone(), self.asked.clone());
        move |asked| {
            *kept.lock().unwrap() = Some(asked);
            match console.would_lock() {
                true => {
                    told.offered(asked);
                    asked
                }
                false => told.get(),
            }
        }
    }

    /// Joins the console's run once, or keeps the place its login took over. The run's owner
    /// publishes the client's monitors and Display Control layouts; any viewer's picture follows
    /// its own layouts, and the screens' size once the run passes to it.
    fn join(&mut self) -> &Joined {
        let joined = match self.joined.take() {
            Some(joined) => joined,
            None => self.first_join(),
        };
        self.joined.insert(joined)
    }

    /// The probe's find, and whether the run this viewer joined is in lock mode. Joined after the
    /// probe, as a hand-over server's seat is read only once the probe found its display.
    async fn decided(&mut self) -> (Arc<Picture>, bool) {
        let picture = probed(&mut self.picture).await;
        self.console.seat_read().await;
        (picture, self.join().lock())
    }

    fn first_join(&mut self) -> Joined {
        let monitors = self.client.console_layout(self.asked_size());
        let joined = match self.ending.taken_over() {
            Some(place) => place.take_layout(monitors),
            None => self.console.join(monitors),
        };
        let to = self.published_to.clone();
        joined.on_owning(move || {
            if let Some(joint) = to.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
                joint.unfix();
            }
        });
        if let Some(layouts) = self.layouts_rx.take() {
            let to = self.published_to.clone();
            joined.follow(layouts, move |layout| {
                if let Some(joint) = to.lock().unwrap().as_ref() {
                    joint.set_client(&console::client_monitors(layout));
                }
            });
        }
        joined
    }

    /// The size the client asked for, else the size it confirmed, else the size last told.
    fn asked_size(&self) -> DesktopSize {
        let asked = *self.asked.lock().unwrap();
        (asked.or(self.client_size)).unwrap_or_else(|| self.told.get())
    }

    /// The joint of `screens`, which this connection's Display Control layouts go to from now on.
    /// In lock mode its desk is on the kept layout, fixed while another viewer owns the screens.
    /// Made under that lock, so a layout settling meanwhile is either kept in it or applied to it.
    fn publish_joint(
        &mut self,
        screens: Vec<ScreenRect>,
        pairing: Pairing,
        lock_mode: bool,
    ) -> Joint {
        let to = self.published_to.clone();
        let mut published_to = to.lock().unwrap();
        let joined = self.join();
        let kept = console::client_monitors(&joined.layout());
        let desk = match (lock_mode, joined.owns()) {
            (true, false) => Desk::fixed(screens, &kept, pairing),
            (true, true) => Desk::new(screens, &kept, pairing),
            (false, _) => Desk::new(screens, &self.client.monitors(), pairing),
        };
        let joint = Joint::new(desk);
        *published_to = Some(joint.clone());
        joint
    }
}

/// A grant and its screens' streams, kept while they are shown.
struct Session {
    grant: Arc<Grant>,
    _streams: Vec<stream::Stream>,
    /// In lock mode, keeps the session's sound off this computer's speakers.
    silence: Option<crate::sink::Silence>,
    /// Cleared as a regrant replaces the session, so its streams' screens going end nothing.
    armed: Arc<Mutex<bool>>,
}

impl Session {
    /// Whether its screens all going ends the connection; once this returns, a stream of it
    /// that is ending has marked the end or never will.
    fn arm(&self, armed: bool) {
        *self.armed.lock().unwrap() = armed;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.arm(false);
    }
}

/// What starts a grant's streams for one connection.
#[derive(Clone)]
struct Sharing {
    picture: Arc<Picture>,
    gfx: Option<Gfx>,
    links: Links,
    told: Told,
    moves: SharedMoves,
    ending: Ending,
}

impl Sharing {
    /// `grant`'s streams started, with each screen's [`Live`] (not on a joint yet) and the
    /// session that keeps them. The connection ends as its screens gone once all of them went.
    fn start(&self, mut grant: Grant) -> ServerResult<(Session, Vec<Live>)> {
        let fds = remotes(&mut grant)?;
        let count = grant.screens.len();
        let armed = Arc::new(Mutex::new(true));
        let gone = gone_with_all(self.ending.clone(), count, armed.clone());
        let split = self.links.config.borrow().avc444_split_encoders;
        let (mut streams, mut lives) = (Vec::new(), Vec::new());
        let started = (|| -> ServerResult<()> {
            for (screen, fd) in grant.screens.iter().zip(fds) {
                let (stream, frames, sizes) = stream::spawn(
                    fd,
                    screen.node,
                    &self.picture.cpu,
                    self.links.config.borrow().frame_rate,
                    APP,
                    gone.clone(),
                )
                .map_err(|e| unshared("the screen stream did not start", e))?;
                let path = self.gfx.as_ref().map(|gfx| H264 {
                    gfx: gfx.clone(),
                    picture: self.picture.clone(),
                    modifiers: self.picture.cpu.clone(),
                    on: false,
                });
                let device = self.picture.device.clone();
                let worker = Worker::spawn(move || {
                    Switch::new(Box::new(move |backend, quality, frame_rate| {
                        let mut f = Ffmpeg::new(backend, &device, frame_rate, quality)?;
                        f.set_split_encoders(split, count);
                        Ok(Box::new(f) as Box<dyn Encoder>)
                    }))
                })
                .map_err(|e| ServerError::io("no encoding thread", e))?;
                lives.push(Live::new(
                    frames,
                    sizes,
                    self.told.clone(),
                    worker,
                    stream.offer(),
                    path,
                    self.moves.clone(),
                    self.links.clone(),
                ));
                streams.push(stream);
            }
            Ok(())
        })();
        if let Err(e) = started {
            // Disarmed before the streams already started drop, so their end marks nothing.
            *armed.lock().unwrap() = false;
            return Err(e);
        }
        let session = Session {
            grant: Arc::new(grant),
            _streams: streams,
            silence: None,
            armed,
        };
        Ok((session, lives))
    }
}

/// Where each of `screens` lies, as the portal granted it.
fn screen_rects(screens: &[portal::Screen]) -> Vec<ScreenRect> {
    (screens.iter())
        .map(|s| ScreenRect {
            position: s.position,
            logical: s.size,
            pixels: s.size,
        })
        .collect()
}

fn log_shared(screens: &[portal::Screen]) {
    for screen in screens {
        log::info!(
            "sharing {} at {:?}, {}x{} logical",
            screen.mapping_id.as_deref().unwrap_or("the screen"),
            screen.position,
            screen.size.0,
            screen.size.1
        );
    }
}

#[async_trait::async_trait]
impl RdpServerDisplay for Display {
    async fn size(&mut self) -> DesktopSize {
        self.told.get()
    }

    /// Runs on the first activation only: a client confirming the desktop its monitors span gets
    /// it, any other the size this connection told last, from [`Display::offer_whole`] or `last`
    /// on.
    async fn request_initial_size(&mut self, client_size: DesktopSize) -> DesktopSize {
        self.client_size = Some(client_size);
        let confirmed = (client_size.width, client_size.height);
        if self.client.desktop() == Some(confirmed) {
            self.told.offered(client_size);
        }
        let told = self.told.get();
        log::debug!(
            "the client confirms a {}x{} desktop and is told {}x{}",
            client_size.width,
            client_size.height,
            told.width,
            told.height
        );
        told
    }

    /// Offered to every viewer of a lock-mode run, as the channel opens only at connection: a
    /// non-owner's layouts refit its own picture, and are published once it owns the screens.
    /// Asked before the client is offered its size, so [`Display::offer_whole`] has the seat too.
    async fn offers_display_control(&mut self) -> bool {
        self.console.seat_read().await;
        self.console.would_lock()
    }

    async fn monitor_count(&mut self) -> u32 {
        MAX_MONITORS
    }

    /// Called under the server's display lock, so it only passes the layout on.
    fn request_layout(&mut self, layout: DisplayControlMonitorLayout) {
        let scale = self.client.scale();
        match console::from_display_control(&layout, MAX_MONITORS, scale) {
            Ok(monitors) => {
                log::info!(
                    "Display Control layout received: {}",
                    console::described(&monitors)
                );
                let _ = self.layouts.send(monitors);
            }
            Err(why) => log::warn!("Display Control layout ignored: {why}"),
        }
    }

    /// A Refresh Rect the server can't answer from its own copy: every screen is sent whole again.
    /// The server session paces these requests.
    fn request_redraw(&mut self, _: InclusiveRectangle) {
        log::debug!("the client asks for its picture again");
        if let Some(joint) = self.published_to.lock().unwrap().as_ref() {
            joint.redraw();
        }
    }

    async fn updates(
        &mut self,
        context: DisplayContext,
    ) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        if !self.started {
            let (picture, lock) = self.decided().await;
            // Watched from before the grant, so a monitor plugged in meanwhile is shared too once
            // the watch (started by the first connection) has listed the outputs.
            let outputs = regrant::Watched::start();
            let serving = tokio::task::spawn_blocking(crate::wayland::portal_ready).await;
            (serving.unwrap_or_else(|e| Err(e.to_string())))
                .map_err(|e| unshared("the screen is not shared", e))?;
            let opened = portal::open_when_ready(portal::open, self.links.portal_wait).await;
            let grant = opened.map_err(|e| unshared("the screen is not shared", e))?;
            log_shared(&grant.screens);
            let lock_mode = self.ending.granted(lock, &grant.screens);
            let pairing = match lock_mode {
                true => Pairing::InOrder,
                false => Pairing::ByPlace,
            };
            let screens = screen_rects(&grant.screens);
            let sharing = Sharing {
                picture,
                gfx: self.gfx.clone(),
                links: self.links.clone(),
                told: self.told.clone(),
                moves: self.moves.clone(),
                ending: self.ending.clone(),
            };
            let (mut session, lives) = sharing.start(grant)?;
            let joint = self.publish_joint(screens, pairing, lock_mode);
            let (grants, grants_rx) = watch::channel(session.grant.clone());
            if let Some(feed) = self.input.take() {
                tokio::task::spawn_local(input::serve(grants_rx, feed.events, joint.desk.clone()));
            }
            if let Some(shown) = self.shown.take() {
                shown.send();
            }
            session.silence = lock_mode.then(crate::sink::Silence::hold).and_then(|held| {
                held.inspect_err(|e| {
                    log::warn!("sound: lock mode can't silence this computer: {e}")
                })
                .ok()
            });
            let lives = (lives.into_iter().enumerate())
                .map(|(screen, live)| live.on(&joint, screen))
                .collect();
            let held = lock_mode.then(|| self.ending.clone());
            let mut lives = Lives::new(lives, held).keeping(session);
            if !lock_mode {
                let start = move |grant| sharing.start(grant).map_err(|e| e.report().to_string());
                let again = Again::new(
                    outputs,
                    Box::new(|| Box::pin(regrant::open())),
                    Box::new(start),
                    joint,
                    self.gfx.clone(),
                    self.ending.clone(),
                    grants,
                );
                lives = lives.again(again);
            }
            *self.live.lock().unwrap() = Some(lives);
            self.started = true;
        }
        let mut live = (self.live.lock().unwrap().take())
            .ok_or_else(|| ServerError::reason("display", "the picture is already being sent"))?;
        if let Some(joint) = self.published_to.lock().unwrap().as_ref() {
            joint.set_max_pointer(context.max_pointer_size);
        }
        live.activate();
        Ok(Box::new(Updates {
            live: Some(live),
            slot: self.live.clone(),
        }))
    }
}

/// Each of `grant`'s screens' PipeWire remote, one per screen.
fn remotes(grant: &mut Grant) -> ServerResult<Vec<std::os::fd::OwnedFd>> {
    let fds = grant.take_pipewire_fds();
    if fds.len() != grant.screens.len() {
        let counts = format!("{} remotes for {} screens", fds.len(), grant.screens.len());
        return Err(unshared("the screen streams did not start", counts));
    }
    Ok(fds)
}

/// The error a display that cannot share the screen ends with: the client is told the display
/// failed to start, so it does not reconnect at once to the same failure.
fn unshared(what: &str, e: impl std::fmt::Display) -> ServerError {
    log::warn!("{what}: {e}");
    let failed = ProtocolIndependentCode::CloseStackOnDriverFailure;
    ServerError::new(
        "display",
        ServerErrorKind::ErrorInfo(ErrorInfo::ProtocolIndependentCode(failed)),
    )
}

/// Sends from the [`Lives`] and puts them back when the activation ends.
struct Updates {
    live: Option<Lives>,
    slot: Arc<Mutex<Option<Lives>>>,
}

impl Drop for Updates {
    fn drop(&mut self) {
        *self.slot.lock().unwrap() = self.live.take();
    }
}

#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Updates {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        match self.live.as_mut() {
            Some(live) => Ok(live.next().await),
            None => Ok(None),
        }
    }
}

/// The H.264 path of one screen.
struct H264 {
    gfx: Gfx,
    picture: Arc<Picture>,
    /// What the stream offers while the backend in use codes.
    modifiers: Vec<u64>,
    /// H.264 is being sent: the surface is up and the stream offers `modifiers`.
    on: bool,
}

/// A pointer position held back as an echo: where the picture has it, where that is in the
/// client's pixels, and when to look at it again.
#[derive(Clone, Copy)]
struct HeldWarp {
    until: Instant,
    position: (i32, i32),
    at: (u16, u16),
}

/// How long the screen stays still after a P frame that can leave residue before the last frame
/// goes again as a refresh. A window repainting once a second, such as a graph, postpones the
/// refresh with each repaint, up to [`STILL_CAP`].
const STILL_REFRESH: Duration = Duration::from_millis(1500);

/// The longest a screen that keeps changing postpones a refresh, from the P frame that armed it.
const STILL_CAP: Duration = Duration::from_secs(10);

/// The bytes of a P frame's AVC420 picture or AVC444 aux view from which it can leave residue
/// for a refresh to clear; a list repainting its rows codes about 150.
const RESIDUE_BYTES: usize = 512;

/// The bytes of an AVC444 P frame's main view from which its aux view can leave residue however
/// few bytes that codes: a tab switch between near-grey lists codes 3-8 KB in the main view and
/// under 300 in the aux view, a status bar's repaint under 400 in the main view. Only views on
/// their own encoders take it, where the refresh codes the aux view alone and not a keyframe.
const CHANGE_BYTES: usize = 2048;

/// The least time from a still refresh sent as a keyframe to the next.
const REFRESH_GAP: Duration = Duration::from_secs(5);

/// The least time from a still refresh of the aux view, a fraction of a keyframe but for the main
/// view coded with it now and then, to the next.
const AUX_GAP: Duration = Duration::from_secs(2);

/// What a sent H.264 frame does to the still refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Still {
    /// A keyframe: nothing is left to refresh.
    Cleared,
    /// A refresh: the next one waits this long.
    Refreshed(Duration),
    /// A P frame that can leave residue: it arms or postpones the refresh.
    Changed,
    /// A P frame under [`RESIDUE_BYTES`].
    Kept,
}

/// One shared screen's picture on its way to the client.
struct Live {
    /// This screen's index in `joint`'s desk.
    screen: usize,
    joint: Joint,
    relaid: watch::Receiver<u64>,
    redraws: watch::Receiver<u64>,
    /// The stream ended; the other screens go on.
    ended: bool,
    frames: UnboundedReceiver<Frame>,
    sizes: UnboundedReceiver<SizeChange>,
    told: Told,
    worker: Worker,
    offer: Offer,
    /// None when no H.264 encoder works.
    h264: Option<H264>,
    /// The pipeline's openings, marked seen as each frame is readied for it.
    opens: watch::Receiver<u64>,
    config: watch::Receiver<RemoteDesktop>,
    status: watch::Sender<Status>,
    lives: Arc<AtomicUsize>,
    quality: Quality,
    frame_rate: u32,
    choice: EncoderChoice,
    /// Counts encoder choices, so a frame coded before the latest is told apart.
    choices: u64,
    /// The latest choice's backends, until a job takes them to the worker.
    order: Option<Vec<Backend>>,
    /// The backend that codes H.264; None while bitmaps are sent.
    using: Option<Backend>,
    interval: Duration,
    /// The newest frame, kept to repaint a client after an activation.
    last: Option<Frame>,
    /// The frame to encode next, carrying the damage of every frame merged into it.
    pending: Option<Frame>,
    /// A frame is with the worker.
    busy: bool,
    /// Since when `pending` is a buffer the encoder cannot read, and how often the stream was
    /// asked again since.
    unreadable: Option<(Instant, u32)>,
    /// When the next encode may start.
    next_at: Instant,
    /// Counts activations and resizes; an encode started before the latest is not sent.
    epoch: u64,
    queue: VecDeque<DisplayUpdate>,
    keyframe: bool,
    held: Option<HeldWarp>,
    /// The client's own pointer moves, which are not sent back to it.
    moves: SharedMoves,
    /// The last frame failed to reach the client; it is tried again, logged once.
    failing: bool,
    /// A resize held until the client opens the graphics pipeline ([`crate::gfx::NEGOTIATION`]);
    /// `last` is then of a size the client was not told and is not repainted.
    held_resize: Option<(u32, u32)>,
    /// The H.264 the client was last sent, AVC420 or AVC444, logged when it changes.
    coding: Option<&'static str>,
    /// The encoding thread ended once and a bitmap one took over.
    respawned: bool,
    /// Since when the screen waits for its first H.264 frame after an activation or resize; None
    /// once it is sent.
    awaiting: Option<Instant>,
    /// When the last frame goes again as a refresh if the screen stays still ([`STILL_REFRESH`]).
    refresh_at: Option<Instant>,
    /// When the P frame that armed the pending refresh was sent ([`STILL_CAP`]).
    armed_at: Option<Instant>,
    /// The pending frame goes as a refresh.
    refresh: bool,
    /// The soonest the next refresh may go ([`REFRESH_GAP`], [`AUX_GAP`]).
    refresh_from: Option<Instant>,
}

impl Live {
    #[allow(clippy::too_many_arguments)]
    fn new(
        frames: UnboundedReceiver<Frame>,
        sizes: UnboundedReceiver<SizeChange>,
        told: Told,
        worker: Worker,
        offer: Offer,
        h264: Option<H264>,
        moves: SharedMoves,
        links: Links,
    ) -> Live {
        let Links {
            mut config,
            status,
            lives,
            ..
        } = links;
        lives.fetch_add(1, Ordering::Relaxed);
        let cfg = *config.borrow_and_update();
        // The config may have moved on since the stream started.
        offer.max_rate(cfg.frame_rate);
        let joint = Joint::alone();
        let opens = match &h264 {
            Some(path) => path.gfx.opens(),
            None => watch::channel(0).1,
        };
        let mut live = Live {
            screen: 0,
            relaid: joint.relaid.subscribe(),
            redraws: joint.redraws.subscribe(),
            joint,
            ended: false,
            frames,
            sizes,
            told,
            worker,
            offer,
            h264,
            opens,
            config,
            status,
            lives,
            quality: cfg.quality,
            frame_rate: cfg.frame_rate,
            choice: cfg.encoder,
            choices: 0,
            order: None,
            using: None,
            interval: frame_interval(cfg.frame_rate),
            last: None,
            pending: None,
            busy: false,
            unreadable: None,
            next_at: Instant::now(),
            epoch: 0,
            queue: VecDeque::new(),
            keyframe: true,
            held: None,
            moves,
            failing: false,
            held_resize: None,
            coding: None,
            respawned: false,
            awaiting: None,
            refresh_at: None,
            armed_at: None,
            refresh: false,
            refresh_from: None,
        };
        live.choose(cfg.encoder);
        live
    }

    /// This Live as screen `screen` of the connection's `joint`.
    fn on(mut self, joint: &Joint, screen: usize) -> Live {
        self.screen = screen;
        self.joint = joint.clone();
        self.relaid = joint.relaid.subscribe();
        self.redraws = joint.redraws.subscribe();
        self
    }

    /// The client (re)started showing the desktop: everything is sent again.
    fn activate(&mut self) {
        self.queue.clear();
        self.keyframe = true;
        self.epoch += 1;
        {
            let mut seat = self.joint.seat.lock().unwrap();
            seat.pointer = Pointer::Unknown;
            seat.position = None;
        }
        self.held = None;
        self.disarm();
        if self.held_resize.is_none() {
            self.pending = self.last.clone();
        }
        self.next_at = Instant::now();
        self.awaiting = Some(self.next_at);
        let pending = match (&self.pending, self.held_resize) {
            (Some(_), _) => "the last frame goes again",
            (None, Some(_)) => "a resize is held",
            (None, None) => "no frame yet",
        };
        self.note(format_args!("activated, {pending}"));
    }

    /// Log `what` at debug while the screen waits for its first H.264 frame since an activation
    /// or resize, for at most [`TRACE`].
    fn note(&self, what: std::fmt::Arguments<'_>) {
        if self.awaiting.is_some_and(|at| at.elapsed() < TRACE) {
            log::debug!("screen {}: {what}", self.screen);
        }
    }

    /// The next update; None once the stream ended. Cancel safe: what was taken off the
    /// channels is kept in `self` before any await.
    async fn next(&mut self) -> Option<DisplayUpdate> {
        if self.ended {
            return None;
        }
        loop {
            if let Some(update) = self.queue.pop_front() {
                return Some(update);
            }
            self.start(Instant::now());
            if !self.queue.is_empty() {
                continue;
            }
            let wait = self.pending.is_some() && !self.busy;
            let at = tokio::time::Instant::from_std(self.next_at);
            let held = self.held.map(|h| tokio::time::Instant::from_std(h.until));
            let refresh = (self.refresh_at)
                .filter(|_| self.pending.is_none() && !self.busy)
                .map(tokio::time::Instant::from_std);
            let opening = self
                .held_resize
                .and(self.h264.as_ref())
                .map(|p| p.gfx.clone());
            let negotiated = async {
                if let Some(gfx) = &opening {
                    gfx.negotiated().await;
                }
            };
            tokio::select! {
                biased;
                Ok(()) = self.config.changed() => self.follow_config(),
                Ok(()) = self.relaid.changed() => self.follow_desk(),
                Ok(()) = self.redraws.changed() => {
                    self.redraws.borrow_and_update();
                    self.repaint();
                }
                size = self.sizes.recv() => match size {
                    Some(s) => {
                        self.resize(s.size);
                    }
                    None => break,
                },
                done = self.worker.done.recv() => match done {
                    Some(d) => self.finish(d),
                    None if self.respawn() => {}
                    None => {
                        self.ended = true;
                        return None;
                    }
                },
                frame = self.frames.recv() => match frame {
                    Some(f) => self.take(f),
                    None => break,
                },
                () = tokio::time::sleep_until(at), if wait => {}
                () = tokio::time::sleep_until(held.unwrap_or(at)), if held.is_some() => {
                    if let Some(h) = self.held.take() {
                        self.place_pointer(h.position, h.at);
                    }
                }
                () = tokio::time::sleep_until(refresh.unwrap_or(at)), if refresh.is_some() => {
                    self.refresh_still();
                }
                Ok(()) = self.opens.changed() => self.pipeline_opened(),
                () = negotiated, if opening.is_some() => self.opened(),
            }
        }
        log::info!("the screen stream ended");
        self.ended = true;
        None
    }

    /// The encoding thread ended (an encoder panicked): a new one sends bitmaps from the frame
    /// it lost on. False if no thread starts, or the bitmap one ended too.
    fn respawn(&mut self) -> bool {
        if std::mem::replace(&mut self.respawned, true) {
            log::warn!("the bitmap encoding thread stopped; this screen ends");
            return false;
        }
        log::warn!("the encoding thread stopped; sending bitmaps from now on");
        match Worker::spawn(Switch::bitmaps) {
            Ok(worker) => self.worker = worker,
            Err(e) => {
                log::warn!("no encoding thread: {e}");
                return false;
            }
        }
        self.busy = false;
        self.release();
        self.use_backend(None);
        self.h264 = None;
        self.order = None;
        self.keyframe = true;
        if self.pending.is_none() && self.held_resize.is_none() {
            self.pending = self.last.clone();
        }
        true
    }

    /// The client opened the graphics pipeline or ran out of time: the held resize goes now, or
    /// the frame it held back is painted, as another screen told the client the size first.
    fn opened(&mut self) {
        self.note(format_args!(
            "the client opened the pipeline or its time ran out, held resize {:?}",
            self.held_resize
        ));
        if let Some(size) = self.held_resize.take()
            && !self.resize(size)
        {
            self.repaint();
        }
    }

    /// The client opened the graphics pipeline, or advertised again and lost its surfaces, since
    /// this screen last readied a frame for it: the last frame goes again as a keyframe, as the
    /// stream sends nothing until the screen changes.
    fn pipeline_opened(&mut self) {
        self.opens.borrow_and_update();
        if self.h264.is_some() && self.using.is_some() {
            self.repaint();
            let pending = match self.pending {
                Some(_) => "a frame goes as a keyframe",
                None => "no frame yet",
            };
            self.note(format_args!("the pipeline opened, {pending}"));
        }
    }

    /// The desk changed elsewhere: the client is resized when its desktop did, else this
    /// screen is painted again.
    fn follow_desk(&mut self) {
        let pixels = self.joint.desk.lock().unwrap().layout().pixels(self.screen);
        if !pixels.is_some_and(|p| self.resize(p)) {
            self.repaint();
        }
    }

    /// The screen stayed still since its last H.264 P frame: that frame goes again as a refresh.
    fn refresh_still(&mut self) {
        self.disarm();
        if self.held_resize.is_none() {
            self.note(format_args!("the still screen goes again as a refresh"));
            self.refresh = true;
            self.pending = self.last.clone();
        }
    }

    /// Send the last frame again, whole: another screen moved this one's surface, or the client
    /// asked for its picture again.
    fn repaint(&mut self) {
        self.relaid.borrow_and_update();
        self.keyframe = true;
        if self.pending.is_none() && self.held_resize.is_none() {
            self.pending = self.last.clone();
        }
    }

    /// Change the connection's desk with `change`, telling the other screens when it moved
    /// them; the desktop it spans now.
    fn relayout(&mut self, change: impl FnOnce(&mut Desk) -> bool) -> DesktopSize {
        let mut desk = self.joint.desk.lock().unwrap();
        if change(&mut desk) {
            self.joint.relaid.send_modify(|n| *n += 1);
            self.relaid.borrow_and_update();
        }
        let (width, height) = desk.layout().desktop;
        DesktopSize { width, height }
    }

    /// Lay every screen out at its own pixels, as bitmaps are; the client is resized to it, or
    /// else this screen is painted again.
    fn go_whole(&mut self) {
        log::info!("laying the screens out whole for bitmaps");
        let want = self.relayout(Desk::whole);
        match self.told.get() == want {
            true => self.repaint(),
            false => self.tell(want),
        }
    }

    fn whole(&self) -> bool {
        self.joint.desk.lock().unwrap().layout().kind == Kind::Whole
    }

    /// Take the quality, frame rate and encoder the config now has, keeping the client. A new
    /// frame rate reopens the encoder, so the next frame is a keyframe.
    fn follow_config(&mut self) {
        let cfg = *self.config.borrow_and_update();
        let recode = (cfg.quality, cfg.frame_rate) != (self.quality, self.frame_rate);
        self.quality = cfg.quality;
        if cfg.frame_rate != self.frame_rate {
            self.offer.max_rate(cfg.frame_rate);
        }
        self.frame_rate = cfg.frame_rate;
        self.interval = frame_interval(cfg.frame_rate);
        if cfg.encoder != self.choice {
            self.choose(cfg.encoder);
        } else if recode {
            self.keyframe = true;
        } else {
            return;
        }
        if self.pending.is_none() && self.held_resize.is_none() {
            self.pending = self.last.clone();
        }
    }

    /// Code with `choice` from the next frame on, a keyframe.
    fn choose(&mut self, choice: EncoderChoice) {
        self.choice = choice;
        self.choices += 1;
        let order = match &self.h264 {
            Some(path) => choice::order(choice, &path.picture.backends()),
            None => Vec::new(),
        };
        let first = order.first().copied();
        self.order = Some(order);
        self.keyframe = true;
        self.unreadable = None;
        self.use_backend(first);
    }

    /// Follow the backend H.264 is coded with now: the stream offers what it maps, the status
    /// names it, and with none the surface closes so bitmaps show.
    fn use_backend(&mut self, backend: Option<Backend>) {
        self.using = backend;
        let Some(path) = &mut self.h264 else {
            return;
        };
        match backend {
            Some(b) => {
                path.modifiers = h264_modifiers(path.picture.modifiers(b));
                if path.on {
                    self.offer.modifiers(&path.modifiers);
                }
            }
            None if path.on => {
                log::info!("sending bitmaps");
                self.coding = None;
                path.on = false;
                path.gfx.close(self.screen);
                self.offer.modifiers(&path.picture.cpu);
                self.keyframe = true;
            }
            None => {}
        }
        show_encoder(&self.status, &choice::label(self.choice, backend));
    }

    /// Queue a resize when the client was told another size, or hold it while the client opens
    /// the graphics pipeline; true if it was either.
    fn resize(&mut self, size: (u32, u32)) -> bool {
        self.held_resize = None;
        let screen = self.screen;
        let want = self.relayout(|desk| desk.resized(screen, size));
        if self.told.get() == want {
            return false;
        }
        if self.h264.as_ref().is_some_and(|p| p.gfx.negotiating()) {
            self.note(format_args!(
                "resize to {}x{} held while the client opens the pipeline",
                size.0, size.1
            ));
            self.held_resize = Some(size);
            self.pending = None;
            return true;
        }
        if self.last.as_ref().is_some_and(|f| f.size != size) {
            self.last = None;
        }
        self.tell(want);
        true
    }

    /// Queue a resize of the client to `want`. While H.264 goes over the pipeline, its reset
    /// resizes the client and the last frame is painted again; otherwise the client reactivates.
    fn tell(&mut self, want: DesktopSize) {
        self.told.set(want);
        self.epoch += 1;
        self.keyframe = true;
        self.disarm();
        let reset = (self.h264.as_ref()).is_some_and(|path| {
            path.on && path.gfx.reset(self.joint.desk.lock().unwrap().layout())
        });
        self.awaiting = Some(Instant::now());
        let by = match reset {
            true => "a graphics reset",
            false => "a reactivation",
        };
        self.note(format_args!(
            "the client is resized to {}x{} by {by}",
            want.width, want.height
        ));
        match reset {
            true => {
                self.queue.push_back(DisplayUpdate::GraphicsResize(want));
                self.pending = self.last.clone();
            }
            false => {
                self.queue.push_back(DisplayUpdate::Resize(want));
                self.pending = None;
            }
        }
    }

    /// Take `frame`, merged with any newer ones already waiting, as the next to encode.
    fn take(&mut self, mut frame: Frame) {
        while let Ok(newer) = self.frames.try_recv() {
            frame = merge(frame, newer);
        }
        self.note(format_args!(
            "a {}x{} frame with {} damaged rectangles",
            frame.size.0,
            frame.size.1,
            frame.damage.len()
        ));
        self.last = Some(frame.clone());
        if self.resize(frame.size) {
            // Pending only after a pipeline reset, which leaves the client active.
            if self.pending.is_some() {
                self.pointer_updates(&frame);
            }
            return;
        }
        self.pointer_updates(&frame);
        self.pending = Some(match self.pending.take() {
            Some(older) => merge(older, frame),
            None => frame,
        });
    }

    /// Hand the pending frame to the worker if it is idle and the frame interval has passed.
    fn start(&mut self, now: Instant) {
        if self.busy || now < self.next_at {
            return;
        }
        let Some(frame) = self.pending.take() else {
            self.unreadable = None;
            return;
        };
        if self.refresh_at.is_some_and(|at| at <= now) {
            // The refresh is due: this frame goes as it.
            self.disarm();
            self.refresh = true;
        }
        if frame.damage.is_empty() && !self.keyframe && !self.refresh {
            self.note(format_args!("a frame with no damage is skipped"));
            self.unreadable = None;
            return;
        }
        let (mut h264, mut avc444) = (false, false);
        let desk = self.joint.desk.clone();
        let desk = desk.lock().unwrap();
        let layout = desk.layout();
        let target = layout.target(self.screen);
        if let Some(path) = &mut self.h264
            && self.using.is_some()
        {
            // An opening from here on is one this frame was not readied for.
            self.opens.borrow_and_update();
            match path.gfx.prepare(layout, self.screen, now) {
                Prepared::Ready {
                    new,
                    avc444: offered,
                } => {
                    if !path.on {
                        log::info!("sending H.264");
                        path.on = true;
                        self.offer.modifiers(&path.modifiers);
                        show_encoder(&self.status, &choice::label(self.choice, self.using));
                    }
                    self.keyframe |= new;
                    h264 = true;
                    avc444 = offered && sharp_text(self.quality);
                }
                Prepared::Behind => {
                    self.note(format_args!(
                        "the frame waits for the client's acknowledgements"
                    ));
                    self.pending = Some(frame);
                    self.next_at = now + self.interval;
                    return;
                }
                Prepared::Unavailable => {
                    if path.on {
                        log::info!("the graphics pipeline closed; sending bitmaps");
                        path.on = false;
                        self.offer.modifiers(&path.picture.cpu);
                        self.keyframe = true;
                    }
                    show_encoder(&self.status, &choice::label(self.choice, None));
                    self.note(format_args!("the graphics pipeline takes no frame"));
                }
            }
        } else if self.h264.is_some() {
            self.note(format_args!("no H.264 encoder is in use"));
        }
        let fitted = layout.kind != Kind::Whole;
        drop(desk);
        if !h264 && fitted {
            match self.h264.as_ref().is_some_and(|p| p.gfx.negotiating()) {
                true => {
                    self.note(format_args!(
                        "the frame waits while the client opens the pipeline"
                    ));
                    self.pending = Some(frame);
                    self.next_at = now + self.interval;
                }
                false => self.go_whole(),
            }
            return;
        }
        let (reader, readable) = match (&self.h264, self.using) {
            (Some(path), Some(b)) if h264 => (Some(b), path.picture.modifiers(b)),
            (Some(path), _) => (None, &path.picture.cpu[..]),
            // The stream had no offer but the CPU's.
            (None, _) => (None, &[DRM_FORMAT_MOD_LINEAR][..]),
        };
        if !crate::encode::reads_offered(reader, readable, &frame) {
            self.note(format_args!("the encoder cannot read the frame's buffer"));
            self.release();
            self.hold(frame, now, h264);
            return;
        }
        self.unreadable = None;
        // A target that only evens the frame is no scale: AVC444 codes it unscaled.
        let target = (target.filter(|_| h264))
            .map(|t| (u32::from(t.w), u32::from(t.h)))
            .filter(|&t| t != crate::encode::hwmap::even(frame.size));
        let keyframe = std::mem::take(&mut self.keyframe);
        let refresh = std::mem::take(&mut self.refresh) && h264 && !keyframe;
        self.note(format_args!(
            "the frame goes to the encoder, H.264 {h264}, keyframe {keyframe}, refresh {refresh}"
        ));
        self.worker.send(Job {
            frame,
            keyframe,
            refresh,
            h264,
            quality: self.quality,
            frame_rate: self.frame_rate,
            avc444,
            target,
            epoch: self.epoch,
            order: self.order.take(),
            choice: self.choices,
        });
        self.busy = true;
        self.next_at = now + self.interval;
    }

    /// Keep `frame`, which the encoder cannot read, for the stream's next one: renegotiate every
    /// [`HOLD`], and after two the next encoder in the order takes over (bitmaps after the last).
    fn hold(&mut self, frame: Frame, now: Instant, h264: bool) {
        let buffer = frame.buffer.describe();
        self.pending = Some(frame);
        self.next_at = now + self.interval;
        let (since, asks) = *self.unreadable.get_or_insert((now, 0));
        let held = now.saturating_duration_since(since);
        let reader = match (h264, self.using) {
            (true, Some(b)) => b.label(Codec::H264),
            _ => "The bitmap encoder",
        };
        if held >= 2 * HOLD && h264 {
            self.unreadable = None;
            self.skip_backend(&buffer);
        } else if held >= HOLD * (asks + 1) {
            self.unreadable = Some((since, asks + 1));
            if asks == 0 {
                log::warn!(
                    "{reader} cannot read the stream's buffers ({buffer}); asking the stream again"
                );
            }
            if let Some(path) = &self.h264 {
                match h264 {
                    true => self.offer.again(&path.modifiers),
                    false => self.offer.again(&path.picture.cpu),
                }
            }
        }
    }

    /// Code with the backend after the one in use, which cannot read the stream's `buffer`,
    /// from the next frame on, a keyframe; bitmaps after the last.
    fn skip_backend(&mut self, buffer: &str) {
        let (Some(stuck), Some(path)) = (self.using, &self.h264) else {
            return;
        };
        let order = choice::order(self.choice, &path.picture.backends());
        let rest: Vec<Backend> = (order.into_iter())
            .skip_while(|&b| b != stuck)
            .skip(1)
            .collect();
        let next = rest.first().copied();
        match next {
            Some(b) => log::warn!(
                "{} still cannot read {buffer}, using {} instead",
                stuck.label(Codec::H264),
                b.label(Codec::H264)
            ),
            None => log::warn!(
                "{} still cannot read {buffer}, sending bitmaps",
                stuck.label(Codec::H264)
            ),
        }
        self.order = Some(rest);
        self.keyframe = true;
        self.use_backend(next);
    }

    /// Send what the worker made of a frame.
    fn finish(&mut self, done: Done) {
        self.busy = false;
        let current = done.choice == self.choices;
        let switched = current && done.using != self.using;
        if switched && self.h264.is_some() {
            self.use_backend(done.using);
        }
        if done.epoch != self.epoch {
            self.note(format_args!(
                "a frame coded before the last activation or resize is dropped"
            ));
            self.release();
            return;
        }
        let still = |residue| match (done.keyframe, done.refresh, residue) {
            (true, ..) => Still::Cleared,
            (false, true, _) => Still::Refreshed(REFRESH_GAP),
            (false, false, true) => Still::Changed,
            (false, false, false) => Still::Kept,
        };
        let failed = match done.encoded {
            Ok(Encoded::Bitmap(updates)) => {
                self.disarm();
                match self.whole() {
                    true => {
                        let desk = self.joint.desk.lock().unwrap();
                        let layout = desk.layout();
                        let at = layout.target(self.screen).map_or((0, 0), |t| (t.x, t.y));
                        let desktop = layout.desktop;
                        drop(desk);
                        (self.queue).extend(
                            (updates.into_iter())
                                .filter_map(|u| on_desktop(u, at, desktop))
                                .map(DisplayUpdate::Bitmap),
                        );
                    }
                    false => self.go_whole(),
                }
                self.note(format_args!("bitmaps are sent"));
                false
            }
            Ok(Encoded::Avc420 { data, regions }) => {
                self.coding("AVC420");
                log::debug!("AVC420 {} B", data.len());
                let sent = self.send(Video::Avc420(&data), &regions);
                self.sent(sent, still(data.len() >= RESIDUE_BYTES));
                !sent
            }
            Ok(Encoded::Avc444 {
                main,
                aux,
                regions,
                layout,
                aux_refresh,
                split,
            }) => {
                self.coding("AVC444");
                let aux_bytes = aux.as_ref().map(Vec::len);
                log::debug!(
                    "AVC444 main {} B, aux {aux_bytes:?} B, aux refresh {aux_refresh}",
                    main.len()
                );
                let change = split && main.len() >= CHANGE_BYTES;
                let residue = aux_bytes.is_some_and(|b| b >= RESIDUE_BYTES || change);
                let still = match aux_refresh {
                    true => Still::Refreshed(AUX_GAP),
                    false => still(residue),
                };
                let video = Video::Avc444 {
                    main: &main,
                    aux: aux.as_deref(),
                    layout,
                };
                let sent = self.send(video, &regions);
                self.sent(sent, still);
                !sent
            }
            Ok(Encoded::Nothing) => false,
            Err(e) => {
                if !switched && !self.failing {
                    log::warn!("encoding a frame: {e}");
                }
                self.note(format_args!("the frame failed to encode"));
                true
            }
        };
        self.release();
        self.failing = failed;
        if failed {
            self.keyframe = true;
            if self.pending.is_none() && self.held_resize.is_none() {
                self.pending = self.last.clone();
            }
        }
    }

    /// Drops the pending still refresh and its arming, so the next change arms afresh.
    fn disarm(&mut self) {
        self.refresh_at = None;
        self.armed_at = None;
    }

    /// An H.264 frame went to the pipeline, or was refused: the first one sent ends the wait
    /// [`Self::note`] logs, and `still` cancels, arms or postpones the still refresh: to
    /// [`STILL_REFRESH`] from now but no later than [`STILL_CAP`] from the arming, and no sooner
    /// than the last refresh's gap.
    fn sent(&mut self, sent: bool, still: Still) {
        match sent {
            true => {
                self.note(format_args!("the first H.264 frame is sent"));
                self.awaiting = None;
                let now = Instant::now();
                match still {
                    Still::Cleared => self.disarm(),
                    Still::Refreshed(gap) => {
                        self.disarm();
                        self.refresh_from = Some(now + gap);
                    }
                    Still::Changed => {
                        let armed = *self.armed_at.get_or_insert(now);
                        let at = (now + STILL_REFRESH).min(armed + STILL_CAP);
                        self.refresh_at = Some(self.refresh_from.map_or(at, |from| at.max(from)));
                    }
                    Still::Kept => {}
                }
            }
            false => self.note(format_args!("the graphics pipeline refused the frame")),
        }
    }

    fn coding(&mut self, kind: &'static str) {
        if self.coding != Some(kind) {
            log::info!("sending {kind}");
            self.coding = Some(kind);
        }
    }

    fn send(&self, video: Video<'_>, regions: &[stream::Rect]) -> bool {
        let qp = self.quality.qp();
        (self.h264.as_ref()).is_some_and(|path| path.gfx.send(self.screen, video, regions, qp))
    }

    /// Give back the place the graphics pipeline kept for a frame that is not sent.
    fn release(&self) {
        if let Some(path) = &self.h264 {
            path.gfx.release(self.screen);
        }
    }

    /// The pointer as this screen's `frame` has it. A screen the pointer is not over leaves it
    /// to the screen it is over.
    fn pointer_updates(&mut self, frame: &Frame) {
        let Some(cursor) = &frame.cursor else {
            return;
        };
        let mut seat = self.joint.seat.lock().unwrap();
        let pointer = match &cursor.image {
            Some(image) => Pointer::Shown(image.clone()),
            None if seat.over.is_none_or(|s| s == self.screen) => Pointer::Hidden,
            None => return,
        };
        seat.over = cursor.image.as_ref().map(|_| self.screen);
        if pointer != seat.pointer {
            let max_pointer = self.joint.max_pointer.load(Ordering::Relaxed);
            self.queue.push_back(match &pointer {
                Pointer::Shown(image) => {
                    DisplayUpdate::RGBAPointer(rdp_pointer(image, max_pointer))
                }
                _ => DisplayUpdate::HidePointer,
            });
            seat.pointer = pointer;
        }
        self.held = None;
        if cursor.image.is_some() && seat.position != Some((self.screen, cursor.position)) {
            drop(seat);
            let clamp = |v: i32, max: u32| v.clamp(0, max.saturating_sub(1) as i32) as u32;
            let p = (
                clamp(cursor.position.0, frame.size.0),
                clamp(cursor.position.1, frame.size.1),
            );
            let layout = self.joint.desk.lock().unwrap();
            let Some(at) = layout.layout().to_client(self.screen, p) else {
                return;
            };
            drop(layout);
            self.place_pointer(cursor.position, at);
        }
    }

    /// Send the pointer's position unless it echoes the client's own moves. An echo is looked
    /// at again a frame after its window ends, as a static screen brings no frame to do it.
    fn place_pointer(&mut self, position: (i32, i32), at: (u16, u16)) {
        let mut moves = self.moves.lock().unwrap();
        if moves.is_echo(at, input::now()) {
            self.held = (moves.echo_ends(at)).map(|end| HeldWarp {
                until: end + self.interval,
                position,
                at,
            });
            return;
        }
        moves.sent();
        drop(moves);
        self.joint.seat.lock().unwrap().position = Some((self.screen, position));
        self.queue
            .push_back(DisplayUpdate::PointerPosition(PointerPositionAttribute {
                x: at.0,
                y: at.1,
            }));
    }
}

impl Drop for Live {
    /// A frame still coding gives its place back. Once the last connection ended, the status
    /// names what the config picks again.
    fn drop(&mut self) {
        self.release();
        if self.lives.fetch_sub(1, Ordering::Relaxed) > 1 {
            return;
        }
        let working = (self.h264.as_ref()).map_or_else(Vec::new, |p| p.picture.backends());
        let label = choice::configured(self.config.borrow().encoder, &working);
        show_encoder(&self.status, &label);
    }
}

fn show_encoder(status: &watch::Sender<Status>, label: &str) {
    status.send_if_modified(|s| {
        let changed = s.encoder != label;
        s.encoder = label.into();
        changed
    });
}

/// Bitmap `u` moved by `at` and cut to `desktop`; None when none of it is on the desktop.
fn on_desktop(u: BitmapUpdate, at: (u16, u16), desktop: (u16, u16)) -> Option<BitmapUpdate> {
    let x = u32::from(u.x) + u32::from(at.0);
    let y = u32::from(u.y) + u32::from(at.1);
    let left = |at: u32, side: u16, len: NonZeroU16| {
        let room = u32::from(side).checked_sub(at)?;
        NonZeroU16::new(u16::try_from(room.min(u32::from(len.get()))).ok()?)
    };
    let (width, height) = (left(x, desktop.0, u.width)?, left(y, desktop.1, u.height)?);
    let mut cut = u.sub(0, 0, width, height)?;
    (cut.x, cut.y) = (u16::try_from(x).ok()?, u16::try_from(y).ok()?);
    Some(cut)
}

/// `newer` carrying `older`'s damage too, as its bounding box past
/// [`stream::MAX_DAMAGE_RECTS`] rectangles, and its pointer when it has none.
fn merge(older: Frame, mut newer: Frame) -> Frame {
    if newer.size == older.size {
        newer.damage.extend(older.damage);
        if newer.damage.len() > stream::MAX_DAMAGE_RECTS as usize {
            newer.damage = vec![bounds(&newer.damage)];
        }
    } else {
        newer.damage = vec![stream::Rect::full(newer.size)];
    }
    if newer.cursor.is_none() {
        newer.cursor = older.cursor;
    }
    newer
}

/// The smallest rectangle holding every one of `rects`, which is not empty.
fn bounds(rects: &[stream::Rect]) -> stream::Rect {
    let x = rects.iter().map(|r| r.x).min().unwrap_or(0);
    let y = rects.iter().map(|r| r.y).min().unwrap_or(0);
    let right = rects.iter().map(|r| r.x + r.width).max().unwrap_or(0);
    let bottom = rects.iter().map(|r| r.y + r.height).max().unwrap_or(0);
    stream::Rect {
        x,
        y,
        width: right - x,
        height: bottom - y,
    }
}

/// `image` as an RDP pointer: cropped to its visible part (keeping the hotspot inside), scaled
/// down to at most `max` pixels a side when larger (see [`shrink`]), straight alpha, rows
/// bottom-up.
fn rdp_pointer(image: &CursorImage, max: usize) -> RGBAPointer {
    let (w, h) = (image.width as usize, image.height as usize);
    let pixel = |x: usize, y: usize| &image.bgra[(y * w + x) * 4..][..4];
    let hot = |v: i32, len: usize| (v.max(0) as usize).min(len.saturating_sub(1));
    let (hot_x, hot_y) = (hot(image.hotspot.0, w), hot(image.hotspot.1, h));
    let (mut right, mut bottom) = (hot_x + 1, hot_y + 1);
    for y in 0..h {
        for x in 0..w {
            if pixel(x, y)[3] != 0 {
                right = right.max(x + 1);
                bottom = bottom.max(y + 1);
            }
        }
    }
    let mut premultiplied = Vec::with_capacity(right * bottom * 4);
    for y in 0..bottom {
        for x in 0..right {
            premultiplied.extend_from_slice(pixel(x, y));
        }
    }
    let (mut width, mut height, mut hot_x, mut hot_y) = (right, bottom, hot_x, hot_y);
    let side = right.max(bottom);
    let straight = if side > max {
        let fit = |len: usize| ((len * max + side / 2) / side).clamp(1, max);
        (width, height) = (fit(right), fit(bottom));
        // The hotspot pixel's centre maps to the scaled pixel it falls in.
        let place = |v: usize, from: usize, to: usize| ((2 * v + 1) * to / (2 * from)).min(to - 1);
        (hot_x, hot_y) = (place(hot_x, right, width), place(hot_y, bottom, height));
        shrink(&premultiplied, (right, bottom), (width, height))
    } else {
        premultiplied
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let s = |i: usize| straighten(u64::from(p[i]), u64::from(p[3]));
                [s(0), s(1), s(2), p[3]]
            })
            .collect()
    };
    let data = straight
        .chunks_exact(width * 4)
        .rev()
        .flatten()
        .copied()
        .collect();
    RGBAPointer {
        cache_index: 0,
        width: width as u16,
        height: height as u16,
        hot_x: hot_x as u16,
        hot_y: hot_y as u16,
        data,
    }
}

/// Premultiplied channel `c` over alpha `a` as a straight channel.
fn straighten(c: u64, a: u64) -> u8 {
    match a {
        0 => 0,
        _ => ((c * 255 + a / 2) / a).min(255) as u8,
    }
}

/// Premultiplied `from` pixels scaled down to straight `to` pixels: each target pixel averages
/// the source area it covers, colour weighted by alpha. Past half size a one pixel stroke would
/// fade, so there a target pixel takes the highest alpha its area touches instead.
fn shrink(src: &[u8], from: (usize, usize), to: (usize, usize)) -> Vec<u8> {
    let (cols, rows) = (coverage(from.0, to.0), coverage(from.1, to.1));
    let area = (from.0 * from.1) as u64;
    let thin = from.0 > 2 * to.0 || from.1 > 2 * to.1;
    let mut out = Vec::with_capacity(to.0 * to.1 * 4);
    for row in &rows {
        for col in &cols {
            let (mut sum, mut top) = ([0u64; 4], 0u8);
            for &(y, wy) in row {
                for &(x, wx) in col {
                    let p = &src[(y * from.0 + x) * 4..][..4];
                    for (s, &c) in sum.iter_mut().zip(p) {
                        *s += wx * wy * u64::from(c);
                    }
                    top = top.max(p[3]);
                }
            }
            out.extend([0, 1, 2].map(|i| straighten(sum[i], sum[3])));
            out.push(if thin {
                top
            } else {
                ((sum[3] + area / 2) / area) as u8
            });
        }
    }
    out
}

/// Per target pixel along an axis of `from` source pixels scaled to `to`: each source pixel it
/// covers and how much of it, in 1/`to` of a pixel, so each target's weights add up to `from`.
fn coverage(from: usize, to: usize) -> Vec<Vec<(usize, u64)>> {
    (0..to)
        .map(|t| {
            let (lo, hi) = (t * from, (t + 1) * from);
            (lo / to..hi.div_ceil(to))
                .map(|x| (x, (hi.min((x + 1) * to) - lo.max(x * to)) as u64))
                .collect()
        })
        .collect()
}

/// A display that shares nothing, for tests of the connection itself.
#[cfg(test)]
pub struct Grey;

#[cfg(test)]
#[async_trait::async_trait]
impl RdpServerDisplay for Grey {
    async fn size(&mut self) -> DesktopSize {
        UNSHARED
    }

    async fn updates(
        &mut self,
        _: DisplayContext,
    ) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        struct Nothing;
        #[async_trait::async_trait]
        impl RdpServerDisplayUpdates for Nothing {
            async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
                std::future::pending().await
            }
        }
        Ok(Box::new(Nothing))
    }
}
