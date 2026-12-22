//! A screen capture client for tests: wlr-screencopy copies and ext-image-copy-capture sessions
//! of the first output, its pointer or a listed window, into shm buffers of the size the test
//! gives.

use std::fs::File;
use std::os::{
    fd::AsFd,
    unix::{fs::FileExt, net::UnixStream},
};
use std::sync::Arc;

use wayland_client::{
    self as wc, Connection, EventQueue,
    protocol::{
        wl_buffer::WlBuffer, wl_output::WlOutput, wl_pointer::WlPointer, wl_registry, wl_seat,
        wl_shm, wl_shm_pool,
    },
};
use wayland_protocols::ext::{
    foreign_toplevel_list::v1::client::{
        ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
        ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
    },
    image_capture_source::v1::client::{
        ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
        ext_image_capture_source_v1::ExtImageCaptureSourceV1,
        ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
    },
    image_copy_capture::v1::client::{
        ext_image_copy_capture_cursor_session_v1::ExtImageCopyCaptureCursorSessionV1,
        ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
        ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
        ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
    },
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

use super::Harness;
use super::input_client::reprise_input_v1::{self, RepriseInputV1};
use crate::compositor::ClientState;
use framed_client::reprise_framed_source_manager_v1::RepriseFramedSourceManagerV1;

#[allow(
    dead_code,
    non_camel_case_types,
    non_upper_case_globals,
    unused_imports,
    clippy::all
)]
pub mod framed_client {
    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_protocols::ext::foreign_toplevel_list::v1::client::__interfaces::*;
        use wayland_protocols::ext::image_capture_source::v1::client::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/reprise-framed-source-v1.xml");
    }
    use self::__interfaces::*;
    use wayland_client;
    use wayland_protocols::ext::foreign_toplevel_list::v1::client::*;
    use wayland_protocols::ext::image_capture_source::v1::client::*;
    wayland_scanner::generate_client_code!("protocols/reprise-framed-source-v1.xml");
}

/// A wlr `damage` rectangle: x, y, width, height.
type Damage = (u32, u32, u32, u32);
/// An ext frame's `damage` rectangle: x, y, width, height.
type ExtDamage = (i32, i32, i32, i32);

#[derive(Default)]
struct Side {
    globals: Vec<(u32, String, u32)>,
    /// Every ext session `buffer_size`, oldest first.
    buffer_sizes: Vec<(u32, u32)>,
    /// The listed windows, oldest first.
    toplevels: Vec<ExtForeignToplevelHandleV1>,
    /// The wlr frames that came ready, each with the damage it reported.
    wlr_ready: Vec<(ZwlrScreencopyFrameV1, Vec<Damage>)>,
    /// The damage of wlr frames not ready yet.
    wlr_damage: Vec<(ZwlrScreencopyFrameV1, Damage)>,
    /// The wlr frames that failed.
    wlr_failed: Vec<ZwlrScreencopyFrameV1>,
    /// The ext frames that came ready, each with the damage it reported.
    ext_ready: Vec<(ExtImageCopyCaptureFrameV1, Vec<ExtDamage>)>,
    /// The damage of ext frames not ready yet.
    ext_damage: Vec<(ExtImageCopyCaptureFrameV1, ExtDamage)>,
    /// The ext sessions the compositor stopped.
    stopped: Vec<ExtImageCopyCaptureSessionV1>,
    /// The app ids of `reprise_input_v1.app_stopped`.
    app_stops: Vec<String>,
}

pub struct CaptureClient {
    queue: EventQueue<Side>,
    side: Side,
    registry: wl_registry::WlRegistry,
    shm: wl_shm::WlShm,
    output: WlOutput,
    pointer: WlPointer,
    wlr: ZwlrScreencopyManagerV1,
    sources: ExtOutputImageCaptureSourceManagerV1,
    window_sources: ExtForeignToplevelImageCaptureSourceManagerV1,
    /// `reprise_framed_source_manager_v1`, when the compositor offered it.
    framed_sources: Option<RepriseFramedSourceManagerV1>,
    ext: ExtImageCopyCaptureManagerV1,
    size: (i32, i32),
}

/// An ext session and its frame in flight.
pub struct ExtSession {
    session: ExtImageCopyCaptureSessionV1,
    frame: Option<ExtImageCopyCaptureFrameV1>,
    /// The pointer cursor session a pointer capture session comes from.
    cursor: Option<ExtImageCopyCaptureCursorSessionV1>,
}

impl Harness {
    /// A trusted client capturing the first output, which is `w`x`h`.
    pub fn connect_capture(&mut self, size: (i32, i32)) -> CaptureClient {
        self.connect_capture_as(size, None)
    }

    /// The portal's capture connection for the remote desktop server, marked through
    /// `reprise_input_v1.remote_capture`.
    pub fn connect_remote_capture(&mut self, size: (i32, i32)) -> CaptureClient {
        self.connect_capture_as(size, Some(&RepriseInputV1::remote_capture))
    }

    /// The portal's capture connection for the screen recorder, marked through
    /// `reprise_input_v1.recorder_capture`.
    pub fn connect_recorder_capture(&mut self, size: (i32, i32)) -> CaptureClient {
        self.connect_capture_as(size, Some(&RepriseInputV1::recorder_capture))
    }

    /// The portal's capture connection for app `app_id`'s ScreenCast session, marked through
    /// `reprise_input_v1.app_capture`.
    pub fn connect_app_capture(&mut self, size: (i32, i32), app_id: &str) -> CaptureClient {
        self.connect_capture_as(
            size,
            Some(&|i: &RepriseInputV1| i.app_capture(app_id.into())),
        )
    }

    /// A capture connection the global filter takes for the installed reprise-portal.
    pub fn connect_portal_capture(&mut self, size: (i32, i32)) -> CaptureClient {
        self.connect_capture_as(size, Some(&|_: &RepriseInputV1| {}))
    }

    /// A capture connection, marked as the portal's with `mark` when given.
    fn connect_capture_as(
        &mut self,
        (w, h): (i32, i32),
        mark: Option<&dyn Fn(&RepriseInputV1)>,
    ) -> CaptureClient {
        let (server, client) = UnixStream::pair().expect("socket pair");
        let mut data = ClientState::of_stream(&server, None);
        if mark.is_some() {
            data.sandbox.pid = Some(crate::sandbox::TEST_PORTAL_PID);
        }
        self.state
            .dh
            .insert_client(server, Arc::new(data))
            .expect("client");
        let conn = Connection::from_socket(client).expect("connection");
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();
        let registry = conn.display().get_registry(&qh, ());
        let mut side = Side::default();
        roundtrip(self, &mut queue, &mut side);
        let global = |interface: &str, version: u32| {
            let &(name, _, v) = (side.globals.iter())
                .find(|g| g.1 == interface)
                .unwrap_or_else(|| panic!("{interface} is offered"));
            (name, v.min(version))
        };
        let (n, v) = global("wl_shm", 1);
        let shm = registry.bind(n, v, &qh, ());
        let (n, v) = global("wl_output", 1);
        let output = registry.bind(n, v, &qh, ());
        let (n, v) = global("wl_seat", 1);
        let seat: wl_seat::WlSeat = registry.bind(n, v, &qh, ());
        let pointer = seat.get_pointer(&qh, ());
        let (n, v) = global("zwlr_screencopy_manager_v1", 3);
        let wlr = registry.bind(n, v, &qh, ());
        let (n, v) = global("ext_output_image_capture_source_manager_v1", 1);
        let sources = registry.bind(n, v, &qh, ());
        let (n, v) = global("ext_image_copy_capture_manager_v1", 1);
        let ext = registry.bind(n, v, &qh, ());
        let (n, v) = global("ext_foreign_toplevel_list_v1", 1);
        let _: ExtForeignToplevelListV1 = registry.bind(n, v, &qh, ());
        let (n, v) = global("ext_foreign_toplevel_image_capture_source_manager_v1", 1);
        let window_sources = registry.bind(n, v, &qh, ());
        let framed_sources = (side.globals.iter())
            .find(|g| g.1 == crate::framedproto::GLOBAL)
            .map(|&(n, _, _)| registry.bind(n, 1, &qh, ()));
        if let Some(mark) = mark {
            let (n, v) = global("reprise_input_v1", 15);
            let input: RepriseInputV1 = registry.bind(n, v, &qh, ());
            mark(&input);
            input.destroy();
        }
        let mut c = CaptureClient {
            queue,
            side,
            registry,
            shm,
            output,
            pointer,
            wlr,
            sources,
            window_sources,
            framed_sources,
            ext,
            size: (w, h),
        };
        c.roundtrip(self);
        c
    }
}

fn roundtrip(h: &mut Harness, queue: &mut EventQueue<Side>, side: &mut Side) {
    for _ in 0..4 {
        queue.flush().expect("client flush");
        h.dispatch();
        if let Some(guard) = queue.prepare_read() {
            let _ = guard.read();
        }
        queue.dispatch_pending(side).expect("client dispatch");
    }
}

impl CaptureClient {
    pub fn roundtrip(&mut self, h: &mut Harness) {
        roundtrip(h, &mut self.queue, &mut self.side);
    }

    /// Bind `reprise_input_v1` for good, as the portal's own link does; [`CaptureClient::app_stops`]
    /// hears it.
    pub fn hear_app_stops(&mut self, h: &mut Harness) {
        let &(name, _, v) = (self.side.globals.iter())
            .find(|g| g.1 == "reprise_input_v1")
            .expect("offered to the portal");
        let qh = self.queue.handle();
        let _: RepriseInputV1 = self.registry.bind(name, v.min(17), &qh, ());
        self.roundtrip(h);
    }

    /// The app ids the compositor said the user stopped sharing with, oldest first.
    pub fn app_stops(&self) -> &[String] {
        &self.side.app_stops
    }

    /// An Xrgb8888 shm buffer the output's size.
    pub fn buffer(&self) -> WlBuffer {
        self.buffer_as(wl_shm::Format::Xrgb8888, 0).0
    }

    /// An Argb8888 shm buffer the output's size, which a pointer capture takes too.
    pub fn argb_buffer(&self) -> WlBuffer {
        self.buffer_as(wl_shm::Format::Argb8888, 0).0
    }

    /// An Xrgb8888 shm buffer the output's size with every pixel `fill`, and its memory, which
    /// [`CaptureClient::pixels`] reads.
    pub fn filled_buffer(&self, fill: u32) -> (WlBuffer, File) {
        self.buffer_as(wl_shm::Format::Xrgb8888, fill)
    }

    /// The pixels of an shm buffer's `memory`, row by row, as the client reads them.
    pub fn pixels(memory: &File) -> Vec<u32> {
        let mut bytes = vec![0; memory.metadata().expect("memfd size").len() as usize];
        memory.read_exact_at(&mut bytes, 0).expect("memfd read");
        let (pixels, _) = bytes.as_chunks::<4>();
        pixels.iter().map(|p| u32::from_ne_bytes(*p)).collect()
    }

    fn buffer_as(&self, format: wl_shm::Format, fill: u32) -> (WlBuffer, File) {
        let (w, h) = self.size;
        let size = w * h * 4;
        // SAFETY: plain syscall; the name is a valid C string.
        let raw = unsafe { libc::memfd_create(c"reprise-test".as_ptr(), libc::MFD_CLOEXEC) };
        assert!(raw >= 0, "memfd");
        // SAFETY: `raw` is a fresh fd nothing else owns.
        let fd = unsafe { <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(raw) };
        let file = File::from(fd);
        let bytes: Vec<u8> = (0..w * h).flat_map(|_| fill.to_ne_bytes()).collect();
        file.write_all_at(&bytes, 0).expect("memfd filled");
        let qh = self.queue.handle();
        let pool = self.shm.create_pool(file.as_fd(), size, &qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, format, &qh, ());
        pool.destroy();
        (buffer, file)
    }

    /// One wlr-screencopy `copy` of the whole output, as a screenshot tool takes it.
    pub fn wlr_shot(&mut self, h: &mut Harness) {
        let qh = self.queue.handle();
        let frame = self.wlr.capture_output(0, &self.output, &qh, ());
        frame.copy(&self.buffer());
        self.roundtrip(h);
        frame.destroy();
        self.roundtrip(h);
    }

    /// A wlr-screencopy `copy_with_damage` of the whole output into a new buffer, the frame kept.
    pub fn wlr_copy_with_damage(&mut self, h: &mut Harness) -> ZwlrScreencopyFrameV1 {
        let buffer = self.buffer();
        self.wlr_copy_with_damage_into(h, &buffer)
    }

    /// [`CaptureClient::wlr_copy_with_damage`] into `buffer`.
    pub fn wlr_copy_with_damage_into(
        &mut self,
        h: &mut Harness,
        buffer: &WlBuffer,
    ) -> ZwlrScreencopyFrameV1 {
        let frame = self.wlr_send_copy_with_damage(buffer);
        self.roundtrip(h);
        frame
    }

    /// A `copy_with_damage` into `buffer` queued, sent with the next requests.
    pub fn wlr_send_copy_with_damage(&mut self, buffer: &WlBuffer) -> ZwlrScreencopyFrameV1 {
        let qh = self.queue.handle();
        let frame = self.wlr.capture_output(0, &self.output, &qh, ());
        frame.copy_with_damage(buffer);
        frame
    }

    /// Destroy the wlr-screencopy manager, the connection kept.
    pub fn wlr_destroy_manager(&mut self, h: &mut Harness) {
        self.wlr.destroy();
        self.roundtrip(h);
    }

    /// The damage `frame` reported once it came ready; None while it is not.
    pub fn wlr_ready(&self, frame: &ZwlrScreencopyFrameV1) -> Option<&[Damage]> {
        (self.side.wlr_ready.iter())
            .find(|(f, _)| f == frame)
            .map(|(_, d)| d.as_slice())
    }

    /// The damage the last frame of `s` reported once it came ready; None while it is not.
    pub fn ext_ready(&self, s: &ExtSession) -> Option<&[ExtDamage]> {
        (self.side.ext_ready.iter())
            .find(|(f, _)| Some(f) == s.frame.as_ref())
            .map(|(_, d)| d.as_slice())
    }

    /// Whether `frame` failed.
    pub fn wlr_failed(&self, frame: &ZwlrScreencopyFrameV1) -> bool {
        self.side.wlr_failed.contains(frame)
    }

    /// An ext session on the output, no frame asked yet.
    pub fn ext_session(&mut self, h: &mut Harness) -> ExtSession {
        let qh = self.queue.handle();
        let source = self.sources.create_source(&self.output, &qh, ());
        self.session_of(h, source, Options::empty())
    }

    /// An ext session on the output with the pointer drawn in, no frame asked yet.
    pub fn ext_session_with_pointer(&mut self, h: &mut Harness) -> ExtSession {
        let qh = self.queue.handle();
        let source = self.sources.create_source(&self.output, &qh, ());
        self.session_of(h, source, Options::PaintCursors)
    }

    /// An ext session on the window listed last, no frame asked yet.
    pub fn window_session(&mut self, h: &mut Harness) -> ExtSession {
        self.roundtrip(h);
        let qh = self.queue.handle();
        let toplevel = self.side.toplevels.last().expect("a listed window");
        let source = self.window_sources.create_source(toplevel, &qh, ());
        self.session_of(h, source, Options::empty())
    }

    /// Whether the compositor offered the framed source global to this connection.
    pub fn offers_framed(&self) -> bool {
        self.framed_sources.is_some()
    }

    /// An ext session on the window listed last with its frame, no frame asked yet.
    pub fn framed_session(&mut self, h: &mut Harness) -> ExtSession {
        self.roundtrip(h);
        let qh = self.queue.handle();
        let toplevel = self.side.toplevels.last().expect("a listed window");
        let manager = self
            .framed_sources
            .as_ref()
            .expect("the framed source global");
        let source = manager.create_source(toplevel, &qh, ());
        self.session_of(h, source, Options::empty())
    }

    /// A session on the pointer's image over the output, no frame asked yet.
    pub fn cursor_session(&mut self, h: &mut Harness) -> ExtSession {
        let qh = self.queue.handle();
        let source = self.sources.create_source(&self.output, &qh, ());
        let cursor = (self.ext).create_pointer_cursor_session(&source, &self.pointer, &qh, ());
        let session = cursor.get_capture_session(&qh, ());
        source.destroy();
        self.roundtrip(h);
        ExtSession {
            session,
            frame: None,
            cursor: Some(cursor),
        }
    }

    fn session_of(
        &mut self,
        h: &mut Harness,
        source: ExtImageCaptureSourceV1,
        options: Options,
    ) -> ExtSession {
        let qh = self.queue.handle();
        let session = self.ext.create_session(&source, options, &qh, ());
        source.destroy();
        self.roundtrip(h);
        ExtSession {
            session,
            frame: None,
            cursor: None,
        }
    }

    /// One frame of `s` into a new buffer: the previous one goes, a new one is captured.
    pub fn ext_frame(&mut self, h: &mut Harness, s: &mut ExtSession) {
        let buffer = self.buffer();
        self.ext_frame_into(h, s, &buffer);
    }

    /// [`CaptureClient::ext_frame`] into `buffer`, which the client says it damaged whole.
    pub fn ext_frame_into(&mut self, h: &mut Harness, s: &mut ExtSession, buffer: &WlBuffer) {
        self.frame_into(h, s, buffer, true);
    }

    /// [`CaptureClient::ext_frame`] into `buffer`, which the client says it left as it was.
    pub fn ext_frame_clean_into(&mut self, h: &mut Harness, s: &mut ExtSession, buffer: &WlBuffer) {
        self.frame_into(h, s, buffer, false);
    }

    fn frame_into(
        &mut self,
        h: &mut Harness,
        s: &mut ExtSession,
        buffer: &WlBuffer,
        damaged: bool,
    ) {
        if let Some(f) = s.frame.take() {
            f.destroy();
        }
        let qh = self.queue.handle();
        let frame = s.session.create_frame(&qh, ());
        frame.attach_buffer(buffer);
        if damaged {
            let (w, hh) = self.size;
            frame.damage_buffer(0, 0, w, hh);
        }
        frame.capture();
        s.frame = Some(frame);
        self.roundtrip(h);
    }

    /// A frame of `s` into `buffer` captured and destroyed in one go, before it can come ready.
    pub fn ext_frame_dropped(&mut self, h: &mut Harness, s: &mut ExtSession, buffer: &WlBuffer) {
        if let Some(f) = s.frame.take() {
            f.destroy();
        }
        let qh = self.queue.handle();
        let frame = s.session.create_frame(&qh, ());
        frame.attach_buffer(buffer);
        let (w, hh) = self.size;
        frame.damage_buffer(0, 0, w, hh);
        frame.capture();
        frame.destroy();
        self.roundtrip(h);
    }

    /// Whether the compositor stopped `s`.
    pub fn stopped(&self, s: &ExtSession) -> bool {
        self.side.stopped.contains(&s.session)
    }

    /// The buffer sizes the ext sessions were told, oldest first.
    pub fn buffer_sizes(&self) -> &[(u32, u32)] {
        &self.side.buffer_sizes
    }

    pub fn ext_end(&mut self, h: &mut Harness, mut s: ExtSession) {
        if let Some(f) = s.frame.take() {
            f.destroy();
        }
        s.session.destroy();
        if let Some(c) = s.cursor.take() {
            c.destroy();
        }
        self.roundtrip(h);
    }
}

impl wc::Dispatch<wl_registry::WlRegistry, ()> for Side {
    fn event(
        st: &mut Self,
        _: &wl_registry::WlRegistry,
        ev: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &wc::QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = ev
        {
            st.globals.push((name, interface, version));
        }
    }
}

impl wc::Dispatch<RepriseInputV1, ()> for Side {
    fn event(
        st: &mut Side,
        _: &RepriseInputV1,
        ev: reprise_input_v1::Event,
        _: &(),
        _: &Connection,
        _: &wc::QueueHandle<Side>,
    ) {
        if let reprise_input_v1::Event::AppStopped { app_id } = ev {
            st.app_stops.push(app_id);
        }
    }
}

wc::delegate_noop!(Side: ignore wl_shm::WlShm);
wc::delegate_noop!(Side: ignore wl_shm_pool::WlShmPool);
wc::delegate_noop!(Side: ignore WlBuffer);
wc::delegate_noop!(Side: ignore WlOutput);
wc::delegate_noop!(Side: ignore wl_seat::WlSeat);
wc::delegate_noop!(Side: ignore WlPointer);
wc::delegate_noop!(Side: ignore ExtImageCopyCaptureCursorSessionV1);
wc::delegate_noop!(Side: ignore ZwlrScreencopyManagerV1);
wc::delegate_noop!(Side: ignore ExtOutputImageCaptureSourceManagerV1);
wc::delegate_noop!(Side: ignore ExtImageCaptureSourceV1);
wc::delegate_noop!(Side: ignore ExtImageCopyCaptureManagerV1);
wc::delegate_noop!(Side: ignore ExtForeignToplevelHandleV1);
wc::delegate_noop!(Side: ignore ExtForeignToplevelImageCaptureSourceManagerV1);
wc::delegate_noop!(Side: ignore RepriseFramedSourceManagerV1);

impl wc::Dispatch<ZwlrScreencopyFrameV1, ()> for Side {
    fn event(
        st: &mut Self,
        frame: &ZwlrScreencopyFrameV1,
        ev: zwlr_screencopy_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &wc::QueueHandle<Self>,
    ) {
        match ev {
            zwlr_screencopy_frame_v1::Event::Damage {
                x,
                y,
                width,
                height,
            } => st.wlr_damage.push((frame.clone(), (x, y, width, height))),
            zwlr_screencopy_frame_v1::Event::Ready { .. } => {
                let (ours, rest) = std::mem::take(&mut st.wlr_damage)
                    .into_iter()
                    .partition(|(f, _)| f == frame);
                st.wlr_damage = rest;
                let damage = ours.into_iter().map(|(_, d)| d).collect();
                st.wlr_ready.push((frame.clone(), damage));
            }
            zwlr_screencopy_frame_v1::Event::Failed => st.wlr_failed.push(frame.clone()),
            _ => {}
        }
    }
}

impl wc::Dispatch<ExtImageCopyCaptureFrameV1, ()> for Side {
    fn event(
        st: &mut Self,
        frame: &ExtImageCopyCaptureFrameV1,
        ev: ext_image_copy_capture_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &wc::QueueHandle<Self>,
    ) {
        match ev {
            ext_image_copy_capture_frame_v1::Event::Damage {
                x,
                y,
                width,
                height,
            } => st.ext_damage.push((frame.clone(), (x, y, width, height))),
            ext_image_copy_capture_frame_v1::Event::Ready => {
                let (ours, rest) = std::mem::take(&mut st.ext_damage)
                    .into_iter()
                    .partition(|(f, _)| f == frame);
                st.ext_damage = rest;
                let damage = ours.into_iter().map(|(_, d)| d).collect();
                st.ext_ready.push((frame.clone(), damage));
            }
            _ => {}
        }
    }
}

impl wc::Dispatch<ExtForeignToplevelListV1, ()> for Side {
    fn event(
        st: &mut Self,
        _: &ExtForeignToplevelListV1,
        ev: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        _: &wc::QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = ev {
            st.toplevels.push(toplevel);
        }
    }

    wc::event_created_child!(Side, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl wc::Dispatch<ExtImageCopyCaptureSessionV1, ()> for Side {
    fn event(
        st: &mut Self,
        session: &ExtImageCopyCaptureSessionV1,
        ev: ext_image_copy_capture_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &wc::QueueHandle<Self>,
    ) {
        match ev {
            ext_image_copy_capture_session_v1::Event::BufferSize { width, height } => {
                st.buffer_sizes.push((width, height))
            }
            ext_image_copy_capture_session_v1::Event::Stopped => st.stopped.push(session.clone()),
            _ => {}
        }
    }
}
