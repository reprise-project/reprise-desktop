//! One connection's graphics pipeline channel (MS-RDPEGFX), which carries the H.264 frames: one
//! surface per shared screen, the size of its target and mapped at it.

use crate::encode::avc444::AuxLayout;
use crate::layout::{Layout, Rect16};
use crate::stream::Rect;
use ironrdp_egfx::pdu::{
    Avc420Region, CacheImportOfferPdu, CapabilitiesAdvertisePdu, CapabilitiesV10Flags,
    CapabilitiesV81Flags, CapabilitiesV103Flags, CapabilitiesV104Flags, CapabilitiesV107Flags,
    CapabilitySet, Encoding,
};
use ironrdp_egfx::server::{GraphicsPipelineHandler, GraphicsPipelineServer};
use ironrdp_server::{
    EgfxServerMessage, GfxContext, GfxDvcBridge, GfxServerFactory, GfxServerHandle, ServerEvent,
    ServerEventSender,
};
use std::mem;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::{Notify, watch};

/// Frames per surface sent and not yet acknowledged before the display waits.
const MAX_IN_FLIGHT: u32 = 3;
/// How long a client may acknowledge nothing while frames wait before the display stops waiting
/// for them: one that never acknowledges would otherwise hold every screen's picture for good.
const ACK_DEADLINE: Duration = Duration::from_secs(5);
/// How long after the channel is offered a resize waits for the client to open it: a
/// reactivation then drops the client's channel replies, which leaves the connection on bitmaps.
pub const NEGOTIATION: Duration = Duration::from_secs(2);

/// Shared between the connection's server, which opens the channel, and its display, which
/// sends on it.
#[derive(Clone, Default)]
pub struct Gfx {
    link: Arc<Mutex<Link>>,
    /// Told when the client has opened the pipeline or it was declined.
    ready: Arc<Notify>,
    /// The client's last advertisement was declined: it stays on bitmaps.
    declined: Arc<AtomicBool>,
    /// Counts the client's capability advertisements: each one after the first drops every
    /// surface on both sides.
    advertised: Arc<AtomicU32>,
    /// Counts the pipeline's openings, one per advertisement it confirms.
    opens: Arc<watch::Sender<u64>>,
}

pub enum Prepared {
    /// The screen's surface takes the frame, and a place is kept for it until `send` or
    /// `release`; a `new` one needs a whole picture. `avc444` when the client takes AVC444 too.
    Ready { new: bool, avc444: bool },
    /// The client is frames behind; try again later.
    Behind,
    /// The client takes no AVC420 (yet), or the screen has no place in the layout.
    Unavailable,
}

struct Link {
    server: Option<GfxServerHandle>,
    events: Option<UnboundedSender<ServerEvent>>,
    surfaces: Option<Surfaces>,
    start: Instant,
    /// When the channel was offered to the client.
    offered: Option<tokio::time::Instant>,
    /// Frames in flight when last looked at: fewer later means the client acknowledged some.
    waiting: u32,
    /// When the client last acknowledged a frame or had none to acknowledge; None makes the next
    /// `prepare` count one at its `now`.
    acked_at: Option<Instant>,
    /// The last frame was refused: the warning is logged once until a frame goes again.
    refused: bool,
    /// Why `prepare` last turned each screen's frame away, logged at debug when it changes.
    held: Vec<(usize, &'static str)>,
}

impl Default for Link {
    fn default() -> Link {
        Link {
            server: None,
            events: None,
            surfaces: None,
            start: Instant::now(),
            offered: None,
            waiting: 0,
            acked_at: None,
            refused: false,
            held: Vec::new(),
        }
    }
}

impl Gfx {
    /// What the connection's server opens the channel with.
    pub fn factory(&self) -> Box<dyn GfxServerFactory> {
        Box::new(Factory(self.clone()))
    }

    /// A new pipeline server for the connection, offered to the client now.
    pub fn open(&self) -> (GfxDvcBridge, GfxServerHandle) {
        let mut server = GraphicsPipelineServer::new(self.handler());
        server.set_max_frames_in_flight(MAX_IN_FLIGHT);
        let server = Arc::new(Mutex::new(server));
        let mut link = self.link.lock().unwrap();
        link.server = Some(server.clone());
        link.surfaces = None;
        link.offered = Some(tokio::time::Instant::now());
        link.waiting = 0;
        link.acked_at = None;
        self.declined.store(false, Ordering::Relaxed);
        (GfxDvcBridge::new(server.clone()), server)
    }

    /// The client is still opening the pipeline, at most [`NEGOTIATION`] after it was offered.
    pub fn negotiating(&self) -> bool {
        let link = self.link.lock().unwrap();
        match (&link.server, link.offered) {
            (Some(server), Some(at)) => {
                !server.lock().unwrap().is_ready()
                    && !self.declined.load(Ordering::Relaxed)
                    && at.elapsed() < NEGOTIATION
            }
            _ => false,
        }
    }

    /// Resolves once the pipeline is open or declined, or [`NEGOTIATION`] after it was offered.
    pub async fn negotiated(&self) {
        let Some(at) = self.link.lock().unwrap().offered else {
            return;
        };
        let ready = self.ready.notified();
        tokio::pin!(ready);
        // Registered before the check, so an opening between the two still wakes it.
        ready.as_mut().enable();
        if self.open_now() || self.declined.load(Ordering::Relaxed) {
            return;
        }
        let _ = tokio::time::timeout_at(at + NEGOTIATION, ready).await;
    }

    /// Changes each time the client opens the pipeline, the first time or on advertising again.
    pub fn opens(&self) -> watch::Receiver<u64> {
        self.opens.subscribe()
    }

    fn handler(&self) -> Box<dyn GraphicsPipelineHandler> {
        Box::new(Handler {
            ready: self.ready.clone(),
            opens: self.opens.clone(),
            declined: self.declined.clone(),
            advertised: self.advertised.clone(),
            client: Vec::new(),
        })
    }

    fn open_now(&self) -> bool {
        let server = self.link.lock().unwrap().server.clone();
        server.is_some_and(|s| s.lock().unwrap().is_ready())
    }

    /// Ready `screen`'s surface for an H.264 frame at its target in `layout`. A desktop or
    /// monitors other than the surfaces', or a new advertisement, reset the client's graphics
    /// first. Once the client has acknowledged nothing for [`ACK_DEADLINE`] at `now`, frames
    /// older than that are no longer waited for.
    pub fn prepare(&self, layout: &Layout, screen: usize, now: Instant) -> Prepared {
        let mut link = self.link.lock().unwrap();
        let Some(server) = link.server.clone() else {
            link.hold(screen, Some("the pipeline is not offered"));
            return Prepared::Unavailable;
        };
        let mut s = server.lock().unwrap();
        if !s.is_ready() {
            link.hold(screen, Some("the client has not opened the pipeline"));
            return Prepared::Unavailable;
        }
        if !s.supports_avc420() {
            link.hold(screen, Some("the client takes no AVC420"));
            return Prepared::Unavailable;
        }
        let Some(target) = layout.target(screen).filter(|t| t.w > 0 && t.h > 0) else {
            link.hold(screen, Some("the screen has no place in the layout"));
            return Prepared::Unavailable;
        };
        let advertised = self.advertised.load(Ordering::Relaxed);
        let reset = (link.surfaces.as_ref()).is_none_or(|u| {
            (u.desktop, &u.monitors, u.advertised) != (layout.desktop, &layout.monitors, advertised)
        });
        if reset {
            link.reset(&mut s, layout, advertised);
        }
        let waiting = s.frames_in_flight();
        if waiting == 0 || waiting < link.waiting || link.acked_at.is_none() {
            link.acked_at = Some(now);
        }
        let stalled =
            (link.acked_at).is_some_and(|at| ACK_DEADLINE <= now.saturating_duration_since(at));
        if let Some(before) = now.checked_sub(ACK_DEADLINE).filter(|_| stalled) {
            let expired = s.expire_frames(before).len();
            if expired > 0 {
                log::info!(
                    "graphics pipeline: no acknowledgement for {ACK_DEADLINE:?}; {expired} frames given up"
                );
            }
        }
        link.waiting = s.frames_in_flight();
        let made = &mut link.surfaces.as_mut().expect("set above").made;
        let at = match made.iter().position(|m| m.screen == screen) {
            Some(at) => at,
            None => {
                made.push(Surface {
                    screen,
                    made: None,
                    reserved: false,
                });
                made.len() - 1
            }
        };
        // The screen asks only once its last frame is sent or given up, so its own place is
        // stale; the other screens' places hold frames still being coded.
        made[at].reserved = false;
        let reserved = made.iter().filter(|m| m.reserved).count() as u32;
        let max = s.max_frames_in_flight();
        if max != 0 && s.frames_in_flight() + reserved >= max {
            const BEHIND: &str = "frames the client has not acknowledged";
            if link.held(screen) != Some(BEHIND) {
                log::debug!(
                    "graphics pipeline: {} frames in flight and {reserved} being coded of {max}, client queue depth {:#x}",
                    s.frames_in_flight(),
                    s.client_queue_depth()
                );
            }
            link.hold(screen, Some(BEHIND));
            flush(&link, &mut s);
            return Prepared::Behind;
        }
        let new = match made[at].made {
            Some((_, was)) if was == target => false,
            old => {
                if let Some((id, _)) = old {
                    s.delete_surface(id);
                }
                made[at].made = s.create_surface(target.w, target.h).map(|id| (id, target));
                let Some((id, _)) = made[at].made else {
                    link.hold(screen, Some("no surface could be made"));
                    flush(&link, &mut s);
                    return Prepared::Unavailable;
                };
                s.map_surface_to_output(id, target.x.into(), target.y.into());
                log::debug!(
                    "graphics pipeline: surface {id} of {}x{} at {},{} for screen {screen}",
                    target.w,
                    target.h,
                    target.x,
                    target.y
                );
                true
            }
        };
        made[at].reserved = true;
        link.hold(screen, None);
        flush(&link, &mut s);
        Prepared::Ready {
            new,
            avc444: s.supports_avc444(),
        }
    }

    /// Send coded `video` that changes `regions` of `screen`'s surface, in the place `prepare`
    /// kept for it; false if the channel would not take it.
    pub fn send(&self, screen: usize, video: Video<'_>, regions: &[Rect], qp: u8) -> bool {
        let mut link = self.link.lock().unwrap();
        link.release(screen);
        let (Some(server), Some(surface_id)) = (link.server.clone(), link.surface(screen)) else {
            return false;
        };
        let mut s = server.lock().unwrap();
        if regions.is_empty() || s.channel_id().is_none() || link.events.is_none() {
            return false;
        }
        // An acknowledgement since `prepare` would cancel out against this frame: the next
        // `prepare` takes it as one at its `now`.
        if s.frames_in_flight() < link.waiting {
            link.acked_at = None;
        }
        let region = [bounds(regions, qp)];
        let ms = link.start.elapsed().as_millis() as u32;
        let queued = match video {
            Video::Avc420(data) => s.try_send_avc420_frame(surface_id, data, &region, ms),
            Video::Avc444 { main, aux, layout } => {
                let aux_region = aux.map(|_| &region[..]);
                match layout {
                    AuxLayout::V1 => {
                        s.try_send_avc444_frame(surface_id, main, &region, aux, aux_region, ms)
                    }
                    AuxLayout::V2 => {
                        let lc = match aux {
                            Some(_) => Encoding::LUMA_AND_CHROMA,
                            None => Encoding::LUMA,
                        };
                        s.try_send_avc444v2_frame(
                            surface_id, lc, main, &region, aux, aux_region, ms,
                        )
                    }
                }
            }
        };
        link.waiting = s.frames_in_flight();
        if let Err(e) = &queued
            && !link.refused
        {
            log::warn!("graphics pipeline refused a frame: {e}");
        }
        link.refused = queued.is_err();
        queued.is_ok() && flush(&link, &mut s)
    }

    /// Reset the client's graphics to `layout` when the pipeline is open, dropping every surface;
    /// true once the reset is handed to the connection, which then needs no reactivation.
    pub fn reset(&self, layout: &Layout) -> bool {
        let mut link = self.link.lock().unwrap();
        let Some(server) = link.server.clone() else {
            return false;
        };
        let mut s = server.lock().unwrap();
        if !s.is_ready() {
            return false;
        }
        let advertised = self.advertised.load(Ordering::Relaxed);
        link.reset(&mut s, layout, advertised);
        s.output_dimensions() == layout.desktop && flush(&link, &mut s)
    }

    /// Give back the place `prepare` kept for `screen`'s frame, which is not sent.
    pub fn release(&self, screen: usize) {
        self.link.lock().unwrap().release(screen);
    }

    /// Delete `screen`'s surface, so the bitmap updates show there again.
    pub fn close(&self, screen: usize) {
        let mut link = self.link.lock().unwrap();
        let server = link.server.clone();
        let surface = (link.surfaces.as_mut())
            .and_then(|u| u.made.iter_mut().find(|m| m.screen == screen))
            .and_then(|m| m.made.take());
        let (Some(server), Some((id, _))) = (server, surface) else {
            return;
        };
        let mut s = server.lock().unwrap();
        s.delete_surface(id);
        flush(&link, &mut s);
    }

    /// Delete every surface, the screens shared having changed; the next frame resets the
    /// client's graphics and makes each screen's surface again.
    pub fn drop_surfaces(&self) {
        let mut link = self.link.lock().unwrap();
        let (Some(server), Some(surfaces)) = (link.server.clone(), link.surfaces.take()) else {
            return;
        };
        let mut s = server.lock().unwrap();
        for (id, _) in surfaces.made.into_iter().filter_map(|m| m.made) {
            s.delete_surface(id);
        }
        flush(&link, &mut s);
    }
}

/// The client's graphics as last reset, and the surfaces made since.
struct Surfaces {
    desktop: (u16, u16),
    monitors: Vec<ironrdp_pdu::gcc::Monitor>,
    /// [`Gfx::advertised`] at the reset.
    advertised: u32,
    made: Vec<Surface>,
}

/// `screen`'s surface id and the target it was made for; None until made, and once closed.
struct Surface {
    screen: usize,
    made: Option<(u16, Rect16)>,
    /// A frame was answered Ready and is not sent yet: it holds a place in the window shared
    /// by every surface, so another screen's frame cannot take it in between.
    reserved: bool,
}

impl Link {
    /// Reset the client's graphics to `layout`; the surfaces are made again as frames come.
    fn reset(&mut self, s: &mut GraphicsPipelineServer, layout: &Layout, advertised: u32) {
        let (w, h) = layout.desktop;
        log::debug!(
            "graphics pipeline: graphics reset to {w}x{h} with {} monitors, advertisement {advertised}",
            layout.monitors.len()
        );
        s.resize_with_monitors(w, h, layout.monitors.clone());
        let surfaces = layout.placed.len().max(1) as u32;
        s.set_max_frames_in_flight(MAX_IN_FLIGHT * surfaces);
        self.surfaces = Some(Surfaces {
            desktop: layout.desktop,
            monitors: layout.monitors.clone(),
            advertised,
            made: Vec::new(),
        });
    }

    /// Log at debug when the reason `prepare` turns `screen`'s frames away changes; `why` is None
    /// once a frame is taken.
    fn hold(&mut self, screen: usize, why: Option<&'static str>) {
        let was = self.held(screen);
        if was == why {
            return;
        }
        self.held.retain(|&(s, _)| s != screen);
        match (was, why) {
            (_, Some(why)) => {
                log::debug!("graphics pipeline: screen {screen} waits: {why}");
                self.held.push((screen, why));
            }
            (Some(was), None) => {
                log::debug!("graphics pipeline: screen {screen} goes on after: {was}")
            }
            (None, None) => {}
        }
    }

    fn held(&self, screen: usize) -> Option<&'static str> {
        self.held
            .iter()
            .find(|&&(s, _)| s == screen)
            .map(|&(_, why)| why)
    }

    fn surface(&self, screen: usize) -> Option<u16> {
        let surfaces = self.surfaces.as_ref()?;
        let surface = surfaces.made.iter().find(|m| m.screen == screen)?;
        surface.made.map(|(id, _)| id)
    }

    fn release(&mut self, screen: usize) {
        let mut surfaces = self.surfaces.iter_mut().flat_map(|u| u.made.iter_mut());
        if let Some(surface) = surfaces.find(|m| m.screen == screen) {
            surface.reserved = false;
        }
    }
}

/// H.264 for the surface: one AVC420 access unit, or a picture's AVC444 views, sent as AVC444v2
/// in the v2 layout. Every capability set that allows AVC444 allows AVC444v2 too.
#[derive(Clone, Copy)]
pub enum Video<'a> {
    Avc420(&'a [u8]),
    Avc444 {
        main: &'a [u8],
        aux: Option<&'a [u8]>,
        layout: AuxLayout,
    },
}

/// The one region a frame updates: the bounds of `regions`, as clients refuse overlapping
/// rectangles.
fn bounds(regions: &[Rect], qp: u8) -> Avc420Region {
    let edge = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
    Avc420Region::new(
        edge(regions.iter().map(|r| r.x).min().unwrap_or(0)),
        edge(regions.iter().map(|r| r.y).min().unwrap_or(0)),
        edge(regions.iter().map(|r| r.x + r.width).max().unwrap_or(0)),
        edge(regions.iter().map(|r| r.y + r.height).max().unwrap_or(0)),
        qp,
        100,
    )
}

/// Hand what the pipeline queued to the connection's event loop; false if it was dropped.
fn flush(link: &Link, server: &mut GraphicsPipelineServer) -> bool {
    let messages = server.drain_output();
    if messages.is_empty() {
        return true;
    }
    let (Some(channel), Some(events)) = (server.channel_id(), &link.events) else {
        return false;
    };
    match ironrdp_dvc::encode_dvc_messages(
        channel,
        messages,
        ironrdp_svc::ChannelFlags::SHOW_PROTOCOL,
    ) {
        Ok(messages) => events
            .send(ServerEvent::Egfx(EgfxServerMessage::SendMessages {
                messages,
            }))
            .is_ok(),
        Err(e) => {
            log::warn!("graphics pipeline: {e}");
            false
        }
    }
}

struct Factory(Gfx);

impl ServerEventSender for Factory {
    fn set_sender(&mut self, sender: UnboundedSender<ServerEvent>) {
        self.0.link.lock().unwrap().events = Some(sender);
    }
}

impl GfxServerFactory for Factory {
    fn build_gfx_handler(&self, _: GfxContext) -> Box<dyn GraphicsPipelineHandler> {
        self.0.handler()
    }

    fn build_server_with_handle(&self, _: GfxContext) -> Option<(GfxDvcBridge, GfxServerHandle)> {
        Some(self.0.open())
    }
}

/// The bytes of a capability set IronRDP doesn't model that [`offered`] writes out.
const UNKNOWN_DATA_SHOWN: usize = 64;

/// The journal line naming every capability set in `pdu`: its version, its first four bytes as
/// flags, its length and, for a version IronRDP doesn't model, its bytes.
fn offered(pdu: &CapabilitiesAdvertisePdu) -> String {
    let sets: Vec<String> = (pdu.0.iter().chain(&pdu.1))
        .map(|set| {
            let flags = match set.data.first_chunk::<4>() {
                Some(flags) => format!("{:#010x}", u32::from_le_bytes(*flags)),
                None => "-".into(),
            };
            let mut line = format!(
                "{:#010x} flags {flags} len {}",
                u32::from(set.version),
                set.data.len()
            );
            if !set.version.is_known() {
                line.push_str(" data ");
                for byte in set.data.iter().take(UNKNOWN_DATA_SHOWN) {
                    line.push_str(&format!("{byte:02x}"));
                }
                if set.data.len() > UNKNOWN_DATA_SHOWN {
                    line.push_str("...");
                }
            }
            line
        })
        .collect();
    format!("client offers graphics capabilities: {}", sets.join("; "))
}

/// Logs the negotiation, counts advertisements and tells the display it is done. Runs with the
/// pipeline server locked, so it never takes [`Gfx::link`].
struct Handler {
    ready: Arc<Notify>,
    opens: Arc<watch::Sender<u64>>,
    declined: Arc<AtomicBool>,
    advertised: Arc<AtomicU32>,
    /// The sets of the client's last advertisement that IronRDP models.
    client: Vec<CapabilitySet>,
}

impl GraphicsPipelineHandler for Handler {
    fn capabilities_advertise(&mut self, pdu: &CapabilitiesAdvertisePdu) {
        log::info!("{}", offered(pdu));
        self.advertised.fetch_add(1, Ordering::Relaxed);
        self.declined.store(false, Ordering::Relaxed);
        self.client = pdu
            .0
            .iter()
            .filter_map(|raw| raw.parsed().ok().flatten())
            .collect();
    }

    /// The default sets less the versions the client advertised without H.264, so a client that
    /// disables AVC on its newest sets negotiates an older one that has it. With no such set
    /// left, all of them, and [`Self::accept_capabilities`] declines.
    fn preferred_capabilities(&self) -> Vec<CapabilitySet> {
        let all = Defaults.preferred_capabilities();
        let h264: Vec<CapabilitySet> = (all.iter())
            .filter(|ours| {
                // 10.1 has no flags to disable AVC with, and clients send it next to 10.x sets
                // that do, so it says nothing about H.264.
                !matches!(ours, CapabilitySet::V10_1)
                // Negotiation takes the client's first set of a version.
                && (self.client.iter())
                    .find(|theirs| mem::discriminant(*theirs) == mem::discriminant(*ours))
                    .is_some_and(decodes_h264)
            })
            .cloned()
            .collect();
        if h264.is_empty() { all } else { h264 }
    }

    fn accept_capabilities(&mut self, negotiated: &CapabilitySet) -> bool {
        let h264 = decodes_h264(negotiated);
        if !h264 {
            log::info!("graphics pipeline declined, the client decodes no H.264: {negotiated:?}");
            self.declined.store(true, Ordering::Relaxed);
            self.ready.notify_waiters();
        }
        h264
    }

    fn on_ready(&mut self, negotiated: &CapabilitySet) {
        log::info!("graphics pipeline ready: {negotiated:?}");
        self.ready.notify_waiters();
        self.opens.send_modify(|n| *n += 1);
    }

    fn on_cache_import_offer(&mut self, offer: &CacheImportOfferPdu) -> Vec<u16> {
        log::debug!(
            "graphics pipeline: the client offers {} cached bitmaps; none are imported",
            offer.cache_entries.len()
        );
        Vec::new()
    }

    fn on_close(&mut self) {
        log::debug!("graphics pipeline: the client closed the channel");
    }
}

/// IronRDP's handler defaults, for [`Handler::preferred_capabilities`] to filter.
struct Defaults;

impl GraphicsPipelineHandler for Defaults {
    fn capabilities_advertise(&mut self, _: &CapabilitiesAdvertisePdu) {}
    fn on_ready(&mut self, _: &CapabilitySet) {}
}

/// Whether a client with the set `caps` decodes AVC420, the only codec sent on the pipeline.
/// A client that does not gets bitmap updates, and some clients drop a confirmed pipeline that
/// carries none of its frames, so it is not confirmed (MS-RDPEGFX has no decline PDU).
fn decodes_h264(caps: &CapabilitySet) -> bool {
    match caps {
        CapabilitySet::V8 { .. } => false,
        CapabilitySet::V8_1 { flags } => flags.contains(CapabilitiesV81Flags::AVC420_ENABLED),
        CapabilitySet::V10 { flags } | CapabilitySet::V10_2 { flags } => {
            !flags.contains(CapabilitiesV10Flags::AVC_DISABLED)
        }
        CapabilitySet::V10_1 => true,
        CapabilitySet::V10_3 { flags } => !flags.contains(CapabilitiesV103Flags::AVC_DISABLED),
        CapabilitySet::V10_4 { flags }
        | CapabilitySet::V10_5 { flags }
        | CapabilitySet::V10_6 { flags }
        | CapabilitySet::V10_6Err { flags } => !flags.contains(CapabilitiesV104Flags::AVC_DISABLED),
        CapabilitySet::V10_7 { flags } => !flags.contains(CapabilitiesV107Flags::AVC_DISABLED),
        // IronRDP never prefers these and takes a confirmed one as no AVC.
        CapabilitySet::V12_1 { .. } | CapabilitySet::V12_2 { .. } => false,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ironrdp_dvc::DvcProcessor;
    use ironrdp_egfx::pdu::{
        CapabilitiesV8Flags, CapabilityVersion, Codec1Type, FrameAcknowledgePdu, GfxPdu,
        QueueDepth, RawCapabilitySet, WireToSurface1Pdu, encode_avc420_bitmap_stream,
    };
    use ironrdp_pdu::gcc::{Monitor, MonitorFlags};
    use ironrdp_pdu::geometry::ExclusiveRectangle;
    use tokio::sync::mpsc::UnboundedReceiver;

    const AU: &[u8] = &[0, 0, 0, 1, 0x65];

    /// The layout of one `size` screen and no client monitors.
    fn one(size: (u32, u32)) -> Layout {
        Layout::new(
            &[crate::layout::ScreenRect {
                position: (0, 0),
                logical: size,
                pixels: size,
            }],
            &[],
        )
    }

    /// A pipeline the client opened with `caps`, and the events its PDUs go out on.
    fn opened_with(caps: CapabilitySet) -> (Gfx, GfxServerHandle, UnboundedReceiver<ServerEvent>) {
        advertised(&[caps])
    }

    /// A pipeline the client advertised `sets` on, and the events its PDUs go out on.
    fn advertised(
        sets: &[CapabilitySet],
    ) -> (Gfx, GfxServerHandle, UnboundedReceiver<ServerEvent>) {
        let gfx = Gfx::default();
        let (events, events_rx) = tokio::sync::mpsc::unbounded_channel();
        gfx.factory().set_sender(events);
        let (_bridge, server) = gfx.open();
        server.lock().unwrap().start(0).unwrap();
        client_sends(
            &server,
            GfxPdu::CapabilitiesAdvertise(CapabilitiesAdvertisePdu::from_typed(sets)),
        );
        (gfx, server, events_rx)
    }

    fn opened() -> (Gfx, GfxServerHandle, UnboundedReceiver<ServerEvent>) {
        opened_with(CapabilitySet::V8_1 {
            flags: CapabilitiesV81Flags::AVC420_ENABLED,
        })
    }

    /// The client opens `server`'s pipeline with AVC420.
    pub(crate) fn client_opens(server: &GfxServerHandle) {
        client_sends(
            server,
            GfxPdu::CapabilitiesAdvertise(CapabilitiesAdvertisePdu::from_typed(&[
                CapabilitySet::V8_1 {
                    flags: CapabilitiesV81Flags::AVC420_ENABLED,
                },
            ])),
        );
    }

    #[tokio::test(start_paused = true)]
    async fn every_screen_waiting_for_the_pipeline_goes_on_once_it_opens() {
        let gfx = Gfx::default();
        let (_bridge, server) = gfx.open();
        let start = tokio::time::Instant::now();
        let opening = async {
            tokio::task::yield_now().await;
            client_opens(&server);
        };
        tokio::join!(gfx.negotiated(), gfx.negotiated(), opening);
        gfx.negotiated().await;
        assert!(
            start.elapsed() < NEGOTIATION,
            "both waiting and later screens go on at the opening"
        );
    }

    fn client_sends(server: &GfxServerHandle, pdu: GfxPdu) {
        let payload = ironrdp_core::encode_vec(&pdu).unwrap();
        server.lock().unwrap().process(0, &payload).unwrap();
    }

    pub(crate) fn acknowledge(server: &GfxServerHandle, frame_id: u32, queue_depth: u32) {
        client_sends(
            server,
            GfxPdu::FrameAcknowledge(FrameAcknowledgePdu {
                queue_depth: QueueDepth::from_u32(queue_depth),
                frame_id,
                total_frames_decoded: 0,
            }),
        );
    }

    /// The graphics PDUs the connection was handed so far.
    pub(crate) fn sent(events: &mut UnboundedReceiver<ServerEvent>) -> Vec<GfxPdu> {
        use ironrdp_dvc::pdu::{DrdynvcDataPdu, DrdynvcServerPdu};
        let mut zgfx = ironrdp_graphics::zgfx::Decompressor::new();
        let mut pdus = Vec::new();
        // A message split over a DVC first PDU and data PDUs: its length and the bytes so far.
        let mut partial: Option<(usize, Vec<u8>)> = None;
        while let Ok(ServerEvent::Egfx(EgfxServerMessage::SendMessages { messages })) =
            events.try_recv()
        {
            for message in messages {
                let bytes = message.encode_unframed_pdu().unwrap();
                let DrdynvcServerPdu::Data(pdu) = ironrdp_core::decode(&bytes).unwrap() else {
                    panic!("each message is a DVC data PDU");
                };
                let (total, mut data) = match (pdu, partial.take()) {
                    (DrdynvcDataPdu::DataFirst(first), None) => {
                        (first.length() as usize, first.into_data())
                    }
                    (DrdynvcDataPdu::Data(data), Some((total, mut so_far))) => {
                        so_far.extend_from_slice(data.data());
                        (total, so_far)
                    }
                    (DrdynvcDataPdu::Data(data), None) => (data.data().len(), data.data().to_vec()),
                    _ => panic!("a first PDU while a message is unfinished"),
                };
                if data.len() < total {
                    partial = Some((total, std::mem::take(&mut data)));
                    continue;
                }
                let mut gfx = Vec::new();
                zgfx.decompress(&data, &mut gfx).unwrap();
                pdus.push(ironrdp_core::decode(&gfx).unwrap());
            }
        }
        assert!(partial.is_none(), "every message sent is whole");
        pdus
    }

    /// The ids of the frames in `pdus`.
    pub(crate) fn frame_ids(pdus: &[GfxPdu]) -> Vec<u32> {
        (pdus.iter())
            .filter_map(|pdu| match pdu {
                GfxPdu::StartFrame(start) => Some(start.frame_id),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_client_without_h264_is_not_confirmed_a_pipeline() {
        for caps in [
            CapabilitySet::V8 {
                flags: CapabilitiesV8Flags::empty(),
            },
            CapabilitySet::V8_1 {
                flags: CapabilitiesV81Flags::SMALL_CACHE,
            },
            CapabilitySet::V10_7 {
                flags: CapabilitiesV107Flags::AVC_DISABLED,
            },
        ] {
            let (gfx, _server, mut events) = opened_with(caps.clone());
            assert!(!gfx.open_now(), "{caps:?} leaves the pipeline unconfirmed");
            assert!(sent(&mut events).is_empty(), "{caps:?} is sent no confirm");
        }
    }

    #[test]
    fn a_client_with_h264_is_confirmed_a_pipeline() {
        for caps in [
            CapabilitySet::V8_1 {
                flags: CapabilitiesV81Flags::AVC420_ENABLED,
            },
            CapabilitySet::V10_1,
            CapabilitySet::V10_7 {
                flags: CapabilitiesV107Flags::SMALL_CACHE,
            },
        ] {
            let (gfx, _server, _events) = opened_with(caps.clone());
            assert!(gfx.open_now(), "{caps:?} opens the pipeline");
        }
    }

    #[test]
    fn a_client_disabling_avc_next_to_a_10_1_set_is_not_confirmed_a_pipeline() {
        let (gfx, _server, mut events) = advertised(&[
            CapabilitySet::V8_1 {
                flags: CapabilitiesV81Flags::SMALL_CACHE,
            },
            CapabilitySet::V10_1,
            CapabilitySet::V10_7 {
                flags: CapabilitiesV107Flags::AVC_DISABLED,
            },
        ]);
        assert!(!gfx.open_now(), "the pipeline stays unconfirmed");
        assert!(sent(&mut events).is_empty(), "no confirm is sent");
    }

    #[test]
    fn a_client_with_h264_only_on_an_older_set_is_confirmed_that_set() {
        let (gfx, server, _events) = advertised(&[
            CapabilitySet::V10_7 {
                flags: CapabilitiesV107Flags::AVC_DISABLED,
            },
            CapabilitySet::V8_1 {
                flags: CapabilitiesV81Flags::AVC420_ENABLED,
            },
        ]);
        assert!(gfx.open_now(), "the pipeline opens");
        assert!(
            server.lock().unwrap().supports_avc420(),
            "on V8.1 with AVC420"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_declined_pipeline_ends_the_negotiation_at_once() {
        let gfx = Gfx::default();
        let (_bridge, server) = gfx.open();
        let start = tokio::time::Instant::now();
        let declining = async {
            tokio::task::yield_now().await;
            client_sends(
                &server,
                GfxPdu::CapabilitiesAdvertise(CapabilitiesAdvertisePdu::from_typed(&[
                    CapabilitySet::V10_7 {
                        flags: CapabilitiesV107Flags::AVC_DISABLED,
                    },
                ])),
            );
        };
        tokio::join!(gfx.negotiated(), declining);
        gfx.negotiated().await;
        assert!(
            start.elapsed() < NEGOTIATION,
            "waiting screens go on at the decline"
        );
        assert!(!gfx.negotiating(), "a declined pipeline is not negotiating");
    }

    #[test]
    fn the_offered_line_names_each_set_extended_ones_last_and_the_bytes_of_an_unknown_one() {
        let mut pdu = CapabilitiesAdvertisePdu::from_typed(&[CapabilitySet::V10_7 {
            flags: CapabilitiesV107Flags::SMALL_CACHE,
        }]);
        let hevc = [0x00, 0x04, 0x00, 0x00];
        pdu.0.push(RawCapabilitySet::new(
            CapabilityVersion(0x000B_0200),
            hevc.to_vec(),
        ));
        pdu.1.push(RawCapabilitySet::new(
            CapabilityVersion(0x0001_0000),
            vec![0x02, 0x00, 0x00, 0x10, 0xab],
        ));
        assert_eq!(
            offered(&pdu),
            "client offers graphics capabilities: \
             0x000a0701 flags 0x00000002 len 4; \
             0x000b0200 flags 0x00000400 len 4 data 00040000; \
             0x00010000 flags 0x10000002 len 5 data 02000010ab"
        );
    }

    #[test]
    fn the_offered_line_cuts_unknown_data_at_64_bytes() {
        let mut pdu = CapabilitiesAdvertisePdu(Vec::new(), Vec::new());
        pdu.0.push(RawCapabilitySet::new(
            CapabilityVersion(0x0001_0000),
            vec![0xee; 70],
        ));
        let line = offered(&pdu);
        assert!(
            line.ends_with(&format!("len 70 data {}...", "ee".repeat(64))),
            "{line}"
        );
    }

    #[test]
    fn three_frames_the_client_has_not_acknowledged_hold_the_next() {
        let (gfx, server, mut events) = opened();
        assert!(matches!(
            gfx.prepare(&one((64, 64)), 0, Instant::now()),
            Prepared::Ready { new: true, .. }
        ));
        let whole = [Rect::full((64, 64))];
        for _ in 0..3 {
            assert!(gfx.send(0, Video::Avc420(AU), &whole, 22));
        }
        assert!(matches!(
            gfx.prepare(&one((64, 64)), 0, Instant::now()),
            Prepared::Behind
        ));
        let ids = frame_ids(&sent(&mut events));
        assert_eq!(ids.len(), 3);
        acknowledge(&server, ids[0], 1);
        assert!(
            matches!(
                gfx.prepare(&one((64, 64)), 0, Instant::now()),
                Prepared::Ready { new: false, .. }
            ),
            "an acknowledgement frees a place"
        );
    }

    #[test]
    fn frames_are_given_up_once_the_client_acknowledges_nothing_for_the_deadline() {
        let (gfx, server, _events) = opened();
        let start = Instant::now();
        gfx.prepare(&one((64, 64)), 0, start);
        let whole = [Rect::full((64, 64))];
        for _ in 0..MAX_IN_FLIGHT {
            assert!(gfx.send(0, Video::Avc420(AU), &whole, 22));
        }
        assert!(
            matches!(
                gfx.prepare(&one((64, 64)), 0, start + ACK_DEADLINE / 2),
                Prepared::Behind
            ),
            "a client silent for less than the deadline is waited for"
        );
        assert!(matches!(
            gfx.prepare(&one((64, 64)), 0, Instant::now() + ACK_DEADLINE),
            Prepared::Ready { new: false, .. }
        ));
        assert_eq!(server.lock().unwrap().frames_in_flight(), 0);
    }

    #[test]
    fn an_acknowledgement_while_a_frame_encodes_keeps_the_client_live() {
        let (gfx, server, mut events) = opened();
        let start = Instant::now();
        gfx.prepare(&one((64, 64)), 0, start);
        let whole = [Rect::full((64, 64))];
        assert!(gfx.send(0, Video::Avc420(AU), &whole, 22));
        acknowledge(&server, frame_ids(&sent(&mut events))[0], 0);
        assert!(gfx.send(0, Video::Avc420(AU), &whole, 22));
        gfx.prepare(&one((64, 64)), 0, start + ACK_DEADLINE * 6 / 5);
        assert_eq!(server.lock().unwrap().frames_in_flight(), 1);
    }

    #[test]
    fn a_client_acknowledging_every_few_seconds_keeps_its_frames_in_flight() {
        let (gfx, server, mut events) = opened();
        let start = Instant::now();
        gfx.prepare(&one((64, 64)), 0, start);
        let whole = [Rect::full((64, 64))];
        for _ in 0..MAX_IN_FLIGHT {
            assert!(gfx.send(0, Video::Avc420(AU), &whole, 22));
        }
        let ids = frame_ids(&sent(&mut events));
        let every = ACK_DEADLINE * 4 / 5;
        acknowledge(&server, ids[0], 0);
        assert!(matches!(
            gfx.prepare(&one((64, 64)), 0, start + every),
            Prepared::Ready { new: false, .. }
        ));
        assert!(gfx.send(0, Video::Avc420(AU), &whole, 22));
        acknowledge(&server, ids[1], 0);
        for at in [start + 2 * every, start + 3 * every] {
            assert!(matches!(
                gfx.prepare(&one((64, 64)), 0, at),
                Prepared::Ready { new: false, .. }
            ));
            assert_eq!(
                server.lock().unwrap().frames_in_flight(),
                2,
                "frames older than the deadline still wait while acknowledgements come"
            );
        }
    }

    #[test]
    fn a_client_advertising_again_gets_its_graphics_reset_and_new_surfaces() {
        let (gfx, server, mut events) = opened();
        let whole = [Rect::full((64, 64))];
        gfx.prepare(&one((64, 64)), 0, Instant::now());
        assert!(gfx.send(0, Video::Avc420(AU), &whole, 22));
        sent(&mut events);
        client_opens(&server);
        assert!(matches!(
            gfx.prepare(&one((64, 64)), 0, Instant::now()),
            Prepared::Ready { new: true, .. }
        ));
        let pdus = sent(&mut events);
        assert!(
            matches!(
                &pdus[..],
                [
                    GfxPdu::ResetGraphics(_),
                    GfxPdu::CreateSurface(c),
                    GfxPdu::MapSurfaceToOutput(_),
                ] if c.surface_id == 0
            ),
            "{pdus:?}"
        );
        assert!(gfx.send(0, Video::Avc420(AU), &whole, 22));
        assert_eq!(last_frame(&sent(&mut events)).surface_id, 0);
    }

    #[test]
    fn the_reset_lists_the_picture_as_one_primary_monitor() {
        let (gfx, _server, mut events) = opened();
        gfx.prepare(&one((1920, 1080)), 0, Instant::now());
        let [GfxPdu::ResetGraphics(reset), ..] = &sent(&mut events)[..] else {
            panic!("the first PDU is a reset");
        };
        assert_eq!((reset.width, reset.height), (1920, 1080));
        assert_eq!(
            reset.monitors,
            vec![Monitor {
                left: 0,
                top: 0,
                right: 1919,
                bottom: 1079,
                flags: MonitorFlags::PRIMARY,
            }]
        );
    }

    fn screen(x: i32, y: i32, w: u32, h: u32) -> crate::layout::ScreenRect {
        crate::layout::ScreenRect {
            position: (x, y),
            logical: (w, h),
            pixels: (w, h),
        }
    }

    fn monitor(left: i32, right: i32, bottom: i32, primary: bool) -> Monitor {
        let flags = match primary {
            true => MonitorFlags::PRIMARY,
            false => MonitorFlags::empty(),
        };
        Monitor {
            left,
            top: 0,
            right,
            bottom,
            flags,
        }
    }

    /// The reset, then each surface made as (id, width, height) with where it is mapped.
    type Made = (u32, u32, Vec<Monitor>, Vec<((u16, u16, u16), (u32, u32))>);

    fn made(pdus: &[GfxPdu]) -> Made {
        let mut resets = pdus.iter().filter_map(|pdu| match pdu {
            GfxPdu::ResetGraphics(r) => Some(r),
            _ => None,
        });
        let reset = resets.next().expect("a reset");
        assert!(resets.next().is_none(), "one reset");
        let mut surfaces = Vec::new();
        for pair in pdus.windows(2) {
            if let [GfxPdu::CreateSurface(c), GfxPdu::MapSurfaceToOutput(m)] = pair {
                assert_eq!(c.surface_id, m.surface_id);
                surfaces.push((
                    (c.surface_id, c.width, c.height),
                    (m.output_origin_x, m.output_origin_y),
                ));
            }
        }
        (reset.width, reset.height, reset.monitors.clone(), surfaces)
    }

    #[test]
    fn two_screens_open_two_surfaces_mapped_at_their_targets() {
        let (gfx, _server, mut events) = opened();
        let client = [
            monitor(0, 2559, 1439, true),
            monitor(2560, 4479, 1079, false),
        ];
        let layout = Layout::new(
            &[screen(0, 0, 1920, 1200), screen(1920, 0, 1920, 1080)],
            &client,
        );
        for screen in [0, 1] {
            assert!(
                matches!(
                    gfx.prepare(&layout, screen, Instant::now()),
                    Prepared::Ready { new: true, .. }
                ),
                "screen {screen} gets a new surface"
            );
        }
        assert!(matches!(
            gfx.prepare(&layout, 0, Instant::now()),
            Prepared::Ready { new: false, .. }
        ));
        assert_eq!(
            made(&sent(&mut events)),
            (
                4480,
                1440,
                client.to_vec(),
                vec![((0, 2304, 1440), (128, 0)), ((1, 1920, 1080), (2560, 0))]
            )
        );
        let whole = [Rect::full((1920, 1080))];
        assert!(gfx.send(1, Video::Avc420(AU), &whole, 22));
        assert_eq!(last_frame(&sent(&mut events)).surface_id, 1);
    }

    #[test]
    fn a_secondary_at_negative_x_is_reset_where_the_client_has_it_and_mapped_in_the_desktop() {
        let (gfx, _server, mut events) = opened();
        let client = [
            monitor(-1920, -1, 1079, false),
            monitor(0, 2559, 1439, true),
        ];
        let layout = Layout::new(
            &[screen(0, 0, 1920, 1200), screen(1920, 0, 1920, 1080)],
            &client,
        );
        gfx.prepare(&layout, 0, Instant::now());
        gfx.prepare(&layout, 1, Instant::now());
        assert_eq!(
            made(&sent(&mut events)),
            (
                4480,
                1440,
                client.to_vec(),
                vec![((0, 2304, 1440), (2048, 0)), ((1, 1920, 1080), (0, 0))]
            ),
            "the monitors as the client sent them, the surfaces from the desktop's top left"
        );
    }

    #[test]
    fn a_moved_target_makes_only_its_own_surface_again() {
        let (gfx, _server, mut events) = opened();
        let client = [
            monitor(0, 1919, 1079, true),
            monitor(1920, 3839, 1079, false),
        ];
        let screens = [screen(0, 0, 1920, 1080), screen(1920, 0, 1920, 1080)];
        let before = Layout::new(&screens, &client);
        gfx.prepare(&before, 0, Instant::now());
        gfx.prepare(&before, 1, Instant::now());
        sent(&mut events);
        let after = Layout::new(&[screens[0], screen(1920, 0, 1920, 1200)], &client);
        assert!(matches!(
            gfx.prepare(&after, 0, Instant::now()),
            Prepared::Ready { new: false, .. }
        ));
        assert!(matches!(
            gfx.prepare(&after, 1, Instant::now()),
            Prepared::Ready { new: true, .. }
        ));
        let pdus = sent(&mut events);
        assert!(
            matches!(
                &pdus[..],
                [
                    GfxPdu::DeleteSurface(d),
                    GfxPdu::CreateSurface(c),
                    GfxPdu::MapSurfaceToOutput(m),
                ] if d.surface_id == 1
                    && (c.surface_id, c.width, c.height) == (2, 1728, 1080)
                    && (m.output_origin_x, m.output_origin_y) == (1920 + 96, 0)
            ),
            "{pdus:?}"
        );
    }

    #[test]
    fn dropped_surfaces_go_and_the_next_frame_resets_the_graphics() {
        let (gfx, _server, mut events) = opened();
        let client = [
            monitor(0, 1919, 1079, true),
            monitor(1920, 3839, 1079, false),
        ];
        let two = [screen(0, 0, 1920, 1080), screen(1920, 0, 1920, 1080)];
        let before = Layout::new(&two, &client);
        gfx.prepare(&before, 0, Instant::now());
        gfx.prepare(&before, 1, Instant::now());
        sent(&mut events);
        gfx.drop_surfaces();
        let deleted: Vec<u16> = (sent(&mut events).iter())
            .filter_map(|pdu| match pdu {
                GfxPdu::DeleteSurface(d) => Some(d.surface_id),
                _ => None,
            })
            .collect();
        assert_eq!(deleted, [0, 1]);
        let after = Layout::new(&two[..1], &client);
        assert!(matches!(
            gfx.prepare(&after, 0, Instant::now()),
            Prepared::Ready { new: true, .. }
        ));
        assert_eq!(
            made(&sent(&mut events)),
            (3840, 1080, client.to_vec(), vec![((2, 1920, 1080), (0, 0))]),
            "the client's monitors reset, one surface for the screen left"
        );
        assert!(!gfx.send(1, Video::Avc420(AU), &[Rect::full((8, 8))], 22));
    }

    /// The WireToSurface1 of the frame `pdus` end with.
    fn last_frame(pdus: &[GfxPdu]) -> &WireToSurface1Pdu {
        let [
            ..,
            GfxPdu::StartFrame(start),
            GfxPdu::WireToSurface1(w),
            GfxPdu::EndFrame(end),
        ] = pdus
        else {
            panic!("a frame is StartFrame, WireToSurface1 and EndFrame");
        };
        assert_eq!(start.frame_id, end.frame_id);
        w
    }

    #[test]
    fn a_one_pixel_column_has_exclusive_edges() {
        let (gfx, _server, mut events) = opened();
        gfx.prepare(&one((1920, 1080)), 0, Instant::now());
        let column = Rect {
            x: 1047,
            y: 10,
            width: 1,
            height: 5,
        };
        assert!(gfx.send(0, Video::Avc420(AU), &[column], 22));
        let pdus = sent(&mut events);
        let w = last_frame(&pdus);
        assert_eq!(w.codec_id, Codec1Type::Avc420);
        let region = Avc420Region::new(1047, 10, 1048, 15, 22, 100);
        assert_eq!(w.bitmap_data, encode_avc420_bitmap_stream(&[region], AU));
        assert_eq!(
            w.destination_rectangle,
            ExclusiveRectangle {
                left: 1047,
                top: 10,
                right: 1048,
                bottom: 15,
            }
        );
    }

    #[test]
    fn overlapping_damage_goes_as_its_bounds_up_to_the_pictures_edge() {
        let (gfx, _server, mut events) = opened();
        gfx.prepare(&one((1920, 1080)), 0, Instant::now());
        let column = Rect {
            x: 1047,
            y: 10,
            width: 1,
            height: 5,
        };
        let edge = Rect {
            x: 1900,
            y: 1070,
            width: 20,
            height: 10,
        };
        assert!(gfx.send(0, Video::Avc420(AU), &[column, edge, column], 22));
        let pdus = sent(&mut events);
        let w = last_frame(&pdus);
        let bounds = ExclusiveRectangle {
            left: 1047,
            top: 10,
            right: 1920,
            bottom: 1080,
        };
        assert_eq!(w.destination_rectangle, bounds);
        let region = Avc420Region::new(1047, 10, 1920, 1080, 22, 100);
        assert_eq!(
            w.bitmap_data,
            encode_avc420_bitmap_stream(&[region], AU),
            "one region, the bounds"
        );
    }

    #[test]
    fn an_avc444_frame_carries_lc_and_its_views() {
        use ironrdp_egfx::pdu::{Avc444BitmapStream, CapabilitiesV107Flags};
        let layouts = [
            (AuxLayout::V1, Codec1Type::Avc444),
            (AuxLayout::V2, Codec1Type::Avc444v2),
        ];
        for (layout, codec) in layouts {
            let (gfx, _server, mut events) = opened_with(CapabilitySet::V10_7 {
                flags: CapabilitiesV107Flags::empty(),
            });
            assert!(matches!(
                gfx.prepare(&one((64, 64)), 0, Instant::now()),
                Prepared::Ready { avc444: true, .. }
            ));
            let block = Rect {
                x: 16,
                y: 32,
                width: 16,
                height: 16,
            };
            let (main, aux) = ([0, 0, 0, 1, 0x65], [0, 0, 0, 1, 0x41]);
            let region = Avc420Region::new(16, 32, 32, 48, 22, 100);
            let first = encode_avc420_bitmap_stream(std::slice::from_ref(&region), &main);
            for (views, lc) in [(Some(&aux[..]), 0), (None, 1)] {
                let video = Video::Avc444 {
                    main: &main,
                    aux: views,
                    layout,
                };
                assert!(gfx.send(0, video, &[block], 22));
                let pdus = sent(&mut events);
                let w = last_frame(&pdus);
                assert_eq!(w.codec_id, codec, "the {layout:?} layout's codec");
                let data = &w.bitmap_data;
                let word = u32::from_le_bytes(data[..4].try_into().unwrap());
                assert_eq!(word >> 30, lc, "LC");
                assert_eq!(word & 0x3FFF_FFFF, first.len() as u32);
                assert_eq!(data[4..4 + first.len()], first, "the main view first");
                let rest = views
                    .map(|aux| encode_avc420_bitmap_stream(std::slice::from_ref(&region), aux));
                assert_eq!(data[4 + first.len()..], rest.unwrap_or_default());
                let stream: Avc444BitmapStream<'_> = ironrdp_core::decode(data).unwrap();
                let encoding = match lc {
                    0 => Encoding::LUMA_AND_CHROMA,
                    _ => Encoding::LUMA,
                };
                assert_eq!(stream.encoding, encoding);
                assert_eq!(stream.stream1.data, main);
                assert_eq!(stream.stream2.map(|s| s.data), views);
            }
        }
    }

    #[test]
    fn a_frame_the_channel_drops_awaits_no_acknowledgement() {
        let gfx = Gfx::default();
        let (_bridge, server) = gfx.open();
        let advertise = GfxPdu::CapabilitiesAdvertise(CapabilitiesAdvertisePdu::from_typed(&[
            CapabilitySet::V8_1 {
                flags: CapabilitiesV81Flags::AVC420_ENABLED,
            },
        ]));
        let payload = ironrdp_core::encode_vec(&advertise).unwrap();
        server.lock().unwrap().process(0, &payload).unwrap();
        assert!(matches!(
            gfx.prepare(&one((64, 64)), 0, Instant::now()),
            Prepared::Ready { new: true, .. }
        ));
        let whole = [Rect::full((64, 64))];
        for _ in 0..MAX_IN_FLIGHT {
            let au = Video::Avc420(&[0, 0, 0, 1, 0x65]);
            assert!(!gfx.send(0, au, &whole, 22), "the channel is not started");
        }
        assert!(
            matches!(
                gfx.prepare(&one((64, 64)), 0, Instant::now()),
                Prepared::Ready { new: false, .. }
            ),
            "not behind"
        );
    }

    #[test]
    fn frames_flow_again_when_acknowledgements_resume_after_a_suspension() {
        const SUSPEND: u32 = 0xFFFF_FFFF;
        let (gfx, server, mut events) = opened();
        gfx.prepare(&one((64, 64)), 0, Instant::now());
        let whole = [Rect::full((64, 64))];
        let send = || assert!(gfx.send(0, Video::Avc420(AU), &whole, 22));
        let ready = || {
            matches!(
                gfx.prepare(&one((64, 64)), 0, Instant::now()),
                Prepared::Ready { new: false, .. }
            )
        };
        (0..3).for_each(|_| send());
        let first = frame_ids(&sent(&mut events))[0];
        acknowledge(&server, first, SUSPEND);
        assert!(ready(), "suspended acknowledgements never hold frames");
        (0..1000).for_each(|_| send());
        assert!(ready(), "nothing is counted while suspended");
        let last = *frame_ids(&sent(&mut events)).last().unwrap();
        acknowledge(&server, last, 0);
        (0..2).for_each(|_| send());
        assert!(ready());
        send();
        assert!(!ready(), "counting resumes with the acknowledgements");
    }

    #[test]
    fn a_suspension_outlasts_closing_and_reopening_the_surface() {
        const SUSPEND: u32 = 0xFFFF_FFFF;
        let (gfx, server, mut events) = opened();
        gfx.prepare(&one((64, 64)), 0, Instant::now());
        assert!(gfx.send(0, Video::Avc420(AU), &[Rect::full((64, 64))], 22));
        let first = frame_ids(&sent(&mut events))[0];
        acknowledge(&server, first, SUSPEND);
        for size in [(64, 64), (128, 96)] {
            gfx.close(0);
            assert!(matches!(
                gfx.prepare(&one(size), 0, Instant::now()),
                Prepared::Ready { new: true, .. }
            ));
            for _ in 0..4 {
                assert!(gfx.send(0, Video::Avc420(AU), &[Rect::full(size)], 22));
                assert!(
                    matches!(
                        gfx.prepare(&one(size), 0, Instant::now()),
                        Prepared::Ready { new: false, .. }
                    ),
                    "no acknowledgement is awaited at {size:?}"
                );
            }
        }
    }

    /// Two screens side by side, the client showing each on its own monitor.
    fn two() -> Layout {
        Layout::new(
            &[screen(0, 0, 1920, 1080), screen(1920, 0, 1920, 1080)],
            &[
                monitor(0, 1919, 1079, true),
                monitor(1920, 3839, 1079, false),
            ],
        )
    }

    #[test]
    fn the_second_screen_is_behind_at_one_free_slot() {
        let (gfx, server, _events) = opened();
        let layout = two();
        gfx.prepare(&layout, 0, Instant::now());
        gfx.prepare(&layout, 1, Instant::now());
        let whole = [Rect::full((1920, 1080))];
        for screen in [0, 1, 0, 1, 0] {
            assert!(gfx.send(screen, Video::Avc420(AU), &whole, 22));
        }
        assert!(matches!(
            gfx.prepare(&layout, 0, Instant::now()),
            Prepared::Ready { new: false, .. }
        ));
        assert!(
            matches!(gfx.prepare(&layout, 1, Instant::now()), Prepared::Behind),
            "the one free slot is screen 0's"
        );
        assert!(gfx.send(0, Video::Avc420(AU), &whole, 22));
        assert_eq!(server.lock().unwrap().frames_in_flight(), 2 * MAX_IN_FLIGHT);
    }

    #[test]
    fn a_frame_given_up_before_sending_frees_its_slot() {
        let (gfx, _server, _events) = opened();
        let layout = two();
        gfx.prepare(&layout, 0, Instant::now());
        gfx.prepare(&layout, 1, Instant::now());
        let whole = [Rect::full((1920, 1080))];
        for _ in 0..2 * MAX_IN_FLIGHT - 1 {
            assert!(gfx.send(0, Video::Avc420(AU), &whole, 22));
        }
        gfx.prepare(&layout, 0, Instant::now());
        gfx.release(0);
        assert!(matches!(
            gfx.prepare(&layout, 1, Instant::now()),
            Prepared::Ready { new: false, .. }
        ));
    }

    #[test]
    fn a_surface_made_again_waits_for_a_free_slot() {
        let (gfx, server, mut events) = opened();
        let client = [
            monitor(0, 1919, 1079, true),
            monitor(1920, 3839, 1079, false),
        ];
        let screens = [screen(0, 0, 1920, 1080), screen(1920, 0, 1920, 1080)];
        let before = Layout::new(&screens, &client);
        gfx.prepare(&before, 0, Instant::now());
        gfx.prepare(&before, 1, Instant::now());
        let whole = [Rect::full((1920, 1080))];
        for _ in 0..2 * MAX_IN_FLIGHT {
            assert!(gfx.send(0, Video::Avc420(AU), &whole, 22));
        }
        let ids = frame_ids(&sent(&mut events));
        let after = Layout::new(&[screens[0], screen(1920, 0, 1920, 1200)], &client);
        assert!(matches!(
            gfx.prepare(&after, 1, Instant::now()),
            Prepared::Behind
        ));
        assert!(sent(&mut events).is_empty(), "the old surface stays");
        acknowledge(&server, ids[0], 0);
        assert!(matches!(
            gfx.prepare(&after, 1, Instant::now()),
            Prepared::Ready { new: true, .. }
        ));
    }
}
