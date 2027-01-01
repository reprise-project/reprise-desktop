//! Output and window capture for ext-image-copy-capture-v1 and wlr-screencopy-v1, rendered into the
//! client's shm or dmabuf buffer. A session's frame is filled at once when its source changed since
//! the last delivered one; otherwise it waits for the next change, so an idle source costs a
//! screencast nothing once each of its buffers holds a picture.
//!
//! An ext frame reports what changed since the session's previous frame and draws its buffer's own
//! damage. A wlr client may touch the buffer between copies and has no request to say so: its frame
//! is drawn whole and reports its buffer's own damage, so two consumers sharing a manager never
//! take each other's.
//!
//! The shm copy follows niri's `render_to_shm` in
//! `src/render_helpers/mod.rs` (GPL-3.0-or-later).

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use smithay::{
    backend::{
        allocator::{Fourcc, Modifier, dmabuf::Dmabuf},
        renderer::{
            Bind, Color32F, Frame as _, ImportMem, Renderer,
            damage::OutputDamageTracker,
            element::{
                Element, Id, Kind, RenderElement,
                texture::TextureRenderElement,
                utils::{Relocate, RelocateRenderElement},
            },
            gles::{GlesRenderer, GlesTarget, GlesTexture},
            sync::SyncPoint,
        },
    },
    output::{Output, WeakOutput},
    reexports::{
        calloop::timer::TimeoutAction,
        wayland_protocols::ext::{
            foreign_toplevel_list::v1::server::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
            image_capture_source::v1::server::ext_image_capture_source_v1::ExtImageCaptureSourceV1,
        },
        wayland_protocols_wlr::screencopy::v1::server::{
            zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1,
            zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
        },
        wayland_server::{
            Client, DataInit, New, Resource,
            backend::{ClientData, ClientId},
            protocol::{wl_buffer::WlBuffer, wl_pointer::WlPointer, wl_shm},
        },
    },
    utils::{Buffer, Physical, Point, Rectangle, Scale, Size, Transform},
    wayland::{
        dmabuf::get_dmabuf,
        foreign_toplevel_list::ForeignToplevelHandle,
        image_capture_source::{
            ImageCaptureSource, ImageCaptureSourceData, ImageCaptureSourceHandler,
            OutputCaptureSourceHandler, OutputCaptureSourceState, ToplevelCaptureSourceHandler,
            ToplevelCaptureSourceState,
        },
        image_copy_capture::{
            BufferConstraints, CaptureFailureReason, CursorSession, CursorSessionRef,
            DmabufConstraints, Frame, FrameRef, ImageCopyCaptureHandler, ImageCopyCaptureState,
            Session, SessionRef,
        },
        shm,
    },
};

use crate::{
    captureborder::{Captured, WlrKey},
    compositor::{ClientState, State},
    mirror::CopyFrame,
    readback::{Readbacks, Slot},
    render::{OutputElement, Parts, clear_color, cursor_image, output_elements, untinted_elements},
    screencopy::{FrameInfo, Screencopy, ScreencopyBuffer, ScreencopyHandler},
    window::WindowId,
};

/// The side of a cursor session's buffer in logical pixels: the largest pointer image the themes
/// ship.
const CURSOR_BOX: i32 = 64;

/// Buffer size, scale and transform.
type View = (Size<i32, Physical>, f64, Transform);

/// The open ext sessions and the frames waiting for an output's next frame.
#[derive(Default)]
pub struct Captures {
    sessions: Vec<Session>,
    cursor_sessions: Vec<CursorSession>,
    waiting: Vec<Waiting>,
    /// Ext frames whose render is in flight; one destroyed meanwhile never reaches its client.
    drawing: Vec<(FrameRef, SessionRef)>,
    readbacks: Readbacks,
    /// Windows with a [`State::wake_window_soon`] timer armed.
    waking: Vec<WindowId>,
    /// The captured windows blanked at the last [`locks_changed`].
    locked: Vec<WindowId>,
    /// The least recent first.
    wlr_streams: Vec<(WlrView, Rc<RefCell<SessionDamage>>)>,
    /// The glass caches of the ext sessions copied lately, the least recent first.
    effects: Vec<(SessionRef, Rc<RefCell<crate::glass::Effects>>)>,
    /// A test has no backend to draw with.
    #[cfg(test)]
    pub renderer: Option<GlesRenderer>,
}

/// With the pool that shm frames are read back through.
fn capture_renderer<'a>(
    backend: &'a mut Option<crate::backend::Backend>,
    captures: &'a mut Captures,
) -> Result<(&'a mut GlesRenderer, &'a mut Readbacks), String> {
    #[cfg(test)]
    if backend.is_none()
        && let Some(r) = captures.renderer.as_mut()
    {
        return Ok((r, &mut captures.readbacks));
    }
    let b = backend.as_mut().ok_or("no backend")?;
    Ok((&mut b.renderer, &mut captures.readbacks))
}

/// The most ext sessions whose glass caches (GPU textures) live from one frame to the next.
const CACHED_SESSIONS: usize = 4;

const WLR_VIEWS: usize = 8;

/// One manager's copies of one region of an output, with or without the pointer.
#[derive(PartialEq)]
struct WlrView {
    manager: ZwlrScreencopyManagerV1,
    output: Output,
    at: Point<i32, Physical>,
    size: Size<i32, Physical>,
    cursor: bool,
}

impl WlrView {
    fn of(info: &FrameInfo) -> WlrView {
        WlrView {
            manager: info.manager.clone(),
            output: info.output.clone(),
            at: info.region_loc,
            size: info.buffer_size,
            cursor: info.overlay_cursor,
        }
    }
}

enum Waiting {
    Ext { session: SessionRef, frame: Frame },
    Wlr(Screencopy),
}

impl Waiting {
    fn shows(&self) -> Option<Shown> {
        match self {
            Waiting::Ext { session, .. } => shown(&session.source()),
            Waiting::Wlr(s) => Some(Shown::Output(s.info.output.clone())),
        }
    }

    fn sees(&self, drew: Drew) -> bool {
        match self {
            Waiting::Ext { session, .. } => drew.seen(session.draw_cursor()),
            Waiting::Wlr(s) => drew.seen(s.info.overlay_cursor),
        }
    }
}

#[derive(Clone, PartialEq)]
enum Shown {
    Output(Output),
    Window(WindowId),
}

/// Marks a window's capture source as showing its frame too.
struct Framed;

fn framed(source: &ImageCaptureSource) -> bool {
    source.user_data().get::<Framed>().is_some()
}

/// Whether `session` records the window picked on the overlay. Its buffers keep the size the
/// window had first.
fn records_window(session: &SessionRef) -> bool {
    framed(&session.source()) && for_recorder(session)
}

pub fn framed_source(
    state: &mut State,
    source: New<ExtImageCaptureSourceV1>,
    toplevel: &ExtForeignToplevelHandleV1,
    data_init: &mut DataInit<'_, State>,
) {
    let capture = ImageCaptureSource::new();
    let resource = data_init.init(source, ImageCaptureSourceData { source: capture.clone() });
    capture.add_instance(&resource);
    capture.user_data().insert_if_missing(|| Framed);
    if let Some(toplevel) = ForeignToplevelHandle::from_resource(toplevel) {
        state.toplevel_source_created(capture, toplevel);
    }
}

fn shown(source: &ImageCaptureSource) -> Option<Shown> {
    let data = source.user_data();
    if let Some(o) = data.get::<WeakOutput>() {
        return o.upgrade().map(Shown::Output);
    }
    data.get::<WindowId>().map(|w| Shown::Window(*w))
}

impl Captures {
    /// Captured windows stay awake while hidden.
    pub fn shows_window(&self, w: WindowId) -> bool {
        let w = Some(Shown::Window(w));
        self.sessions.iter().any(|s| shown(&s.source()) == w)
    }

    pub fn output_gone(&mut self, output: &Output) {
        let gone = Some(Shown::Output(output.clone()));
        self.stop(|s| s.is_none() || *s == gone);
        self.wlr_streams.retain(|(v, _)| v.output != *output);
    }

    /// `buffer` now holds a frame of `holder`, or of a capture of no stream: the other streams
    /// forget it.
    fn held(&self, buffer: &WlBuffer, holder: Option<&RefCell<SessionDamage>>) {
        let ext = self.sessions.iter().map(|s| &kept(s).damage);
        let wlr = self.wlr_streams.iter().map(|(_, d)| &**d);
        held_by(ext.chain(wlr), holder, buffer);
    }

    pub fn buffer_gone(&self, buffer: &WlBuffer) {
        let ext = self.sessions.iter().map(|s| &kept(s).damage);
        let wlr = self.wlr_streams.iter().map(|(_, d)| &**d);
        for s in ext.chain(wlr) {
            s.borrow_mut().gone(buffer);
        }
    }

    /// Fails the waiting frames and frees the buffers and caches of every session `stops` holds
    /// for.
    fn stop(&mut self, stops: impl Fn(&Option<Shown>) -> bool) {
        self.waiting.retain(|w| !stops(&w.shows()));
        let stopped = self.take_sessions(|s| stops(&shown(&s.source())));
        self.let_go(&stopped);
        self.cursor_sessions.retain(|s| !stops(&shown(&s.source())));
    }

    fn take_sessions(&mut self, taken: impl Fn(&Session) -> bool) -> Vec<Session> {
        let (stopped, kept) = std::mem::take(&mut self.sessions).into_iter().partition(taken);
        self.sessions = kept;
        stopped
    }

    /// Dropping a session then tells its client.
    fn let_go(&mut self, stopped: &[Session]) {
        // smithay keeps a stopped session, with what its user data holds, until its client destroys it.
        for s in stopped {
            kept(s).damage.borrow_mut().forget();
        }
        self.effects.retain(|(s, _)| !stopped.iter().any(|x| x == s));
    }

    /// Stops the sessions of the connections sharing with `sharer`; whether one shared. Its other
    /// connections (one-shot captures) go on.
    fn stop_ext_sharer(&mut self, sharer: &Sharer) -> bool {
        let sharing: Vec<ClientId> = (self.sessions.iter())
            .filter(|s| ongoing(s) && sharer_of(s).as_ref() == Some(sharer))
            .filter_map(|s| s.client().map(|c| c.id()))
            .collect();
        if sharing.is_empty() {
            return false;
        }
        let of_sharing = |c: Option<Client>| c.is_some_and(|c| sharing.contains(&c.id()));
        let stopped = self.take_sessions(|s| of_sharing(s.client()));
        self.waiting.retain(|w| match w {
            Waiting::Ext { session, .. } => !stopped.iter().any(|s| s == session),
            Waiting::Wlr(_) => true,
        });
        self.let_go(&stopped);
        self.cursor_sessions.retain(|s| !of_sharing(s.client()));
        true
    }

    /// The next frames of the sessions on `on` that show what `drew` says are filled at once.
    fn changed(&self, on: &Option<Shown>, drew: Drew) {
        for s in self.sessions.iter().filter(|s| shown(&s.source()) == *on) {
            if drew.seen(s.draw_cursor()) {
                kept(s).shown.set(false);
            }
        }
    }

    pub fn shows_output(&self, output: &Output) -> bool {
        let on = Some(Shown::Output(output.clone()));
        self.sessions.iter().any(|s| shown(&s.source()) == on)
            || self.waiting.iter().any(|w| w.shows() == on)
    }

    /// Whether the remote desktop server captures `output`.
    pub fn streams_remotely(&self, output: &Output) -> bool {
        let on = Some(Shown::Output(output.clone()));
        (self.sessions.iter()).any(|s| for_remote_desktop(s) && shown(&s.source()) == on)
    }

    /// What the ongoing ext sessions show. The remote desktop server's count only `with_remote`,
    /// the screen recorder's `with_recorder`.
    pub fn targets(
        &self,
        with_remote: bool,
        with_recorder: bool,
    ) -> Vec<Captured<Output, WindowId>> {
        self.sessions
            .iter()
            .filter(|s| ongoing(s))
            .filter(|s| with_remote || !for_remote_desktop(s))
            .filter(|s| with_recorder || !for_recorder(s))
            .filter_map(|s| match shown(&s.source())? {
                Shown::Output(o) => Some(Captured::Output(o)),
                Shown::Window(w) => Some(Captured::Window(w)),
            })
            .collect()
    }

    /// Those with a `copy_with_damage` frame waiting.
    pub fn wlr_waiting(&self) -> Vec<WlrKey> {
        self.waiting
            .iter()
            .filter_map(|w| match w {
                Waiting::Wlr(s) if s.with_damage && s.is_alive() => Some(wlr_key(s)),
                _ => None,
            })
            .collect()
    }
}

/// `output` has a new mode or transform.
pub fn constraints_changed(state: &mut State, output: &Output) {
    let sessions: Vec<SessionRef> = state
        .captures
        .sessions
        .iter()
        .filter(|s| matches!(shown(&s.source()), Some(Shown::Output(o)) if &o == output))
        .map(|s| (**s).clone())
        .collect();
    for s in sessions {
        if let Some(c) = state.capture_constraints(&s.source()) {
            s.update_constraints(c);
        }
    }
}

/// What a drawn frame of an output may show new.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drew {
    /// Only the pointer moved or changed.
    Pointer,
    Scene,
}

impl Drew {
    /// Whether a capture, drawing the pointer `with_cursor`, may see the change.
    fn seen(self, with_cursor: bool) -> bool {
        self == Drew::Scene || with_cursor
    }
}

/// How a monitor's frame ended: on the screen, drawn with nothing new for the screen, or lost on
/// its way (a render error, a send or flip that failed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Shown(Drew),
    Empty(Drew),
    Lost,
}

/// An empty frame fills the waiting captures too: a zoomed screen shows less than they do. A lost
/// one is drawn again.
pub fn frame_ended(state: &mut State, output: &Output, ended: Ended) {
    if let Ended::Shown(drew) | Ended::Empty(drew) = ended {
        output_drawn(state, output, drew);
    }
}

pub fn output_drawn(state: &mut State, output: &Output, drew: Drew) {
    recorded_windows_drawn(state, output, drew);
    let on = Some(Shown::Output(output.clone()));
    state.captures.changed(&on, drew);
    for w in take_waiting(state, |w| w.shows() == on && w.sees(drew)) {
        match w {
            Waiting::Ext { session, frame } => fill_ext(state, output, &session, frame),
            Waiting::Wlr(s) => {
                let key = (s.with_damage && s.is_alive()).then(|| wlr_key(&s));
                match fill_wlr(state, s) {
                    Some(waits) => state.captures.waiting.push(Waiting::Wlr(waits)),
                    None => {
                        if let Some(key) = key {
                            crate::captureborder::wlr_filled(state, &key);
                        }
                    }
                }
            }
        }
    }
}

/// Fills the recorder's waiting frames of the windows on `output`: a title bar, a popup or the
/// pointer over a window changes without a commit of its surface.
fn recorded_windows_drawn(state: &mut State, output: &Output, drew: Drew) {
    let screen = state.layout_box(Some(output));
    let of_a_window = |w: &Waiting| match w {
        Waiting::Ext { session, .. } => records_window(session) && w.sees(drew),
        Waiting::Wlr(_) => false,
    };
    for waiting in take_waiting(state, of_a_window) {
        match (waiting.shows(), waiting) {
            (Some(Shown::Window(w)), Waiting::Ext { session, frame })
                if state.win(w).is_some_and(|w| w.frame_rect().intersects(screen)) =>
            {
                fill_window(state, w, &session, frame)
            }
            (_, waiting) => state.captures.waiting.push(waiting),
        }
    }
}

/// `drew`: the commit showed something new. `applied`: the window's whole state applied (any commit
/// but a synchronized subsurface's); only then a new size goes to its sessions and due frames are
/// filled.
pub fn window_committed(state: &mut State, w: WindowId, drew: bool, applied: bool) {
    if state.captures.sessions.is_empty() {
        return;
    }
    let on = Some(Shown::Window(w));
    if drew {
        state.captures.changed(&on, Drew::Scene);
    }
    if !applied {
        return;
    }
    for s in &state.captures.sessions {
        if shown(&s.source()) == on
            && let Some(size) = window_size(state, w, framed(&s.source()))
        {
            advertise(state, s, size);
        }
    }
    let (due, unchanged): (Vec<Waiting>, Vec<Waiting>) = take_waiting(state, |x| x.shows() == on)
        .into_iter()
        .partition(|w| matches!(w, Waiting::Ext { session, .. } if !kept(session).shown.get()));
    if !unchanged.is_empty() {
        state.captures.waiting.extend(unchanged);
        state.wake_window_soon(w);
    }
    for waiting in due {
        if let Waiting::Ext { session, frame } = waiting {
            fill_window(state, w, &session, frame);
        }
    }
}

/// A lock went up or down, or a window came under another side's. The windows it blanks or bares
/// have a new picture, which their waiting frames get without a commit.
pub fn locks_changed(state: &mut State) {
    let mut shown_now: Vec<WindowId> = Vec::new();
    for s in &state.captures.sessions {
        if let Some(Shown::Window(w)) = shown(&s.source())
            && !shown_now.contains(&w)
        {
            shown_now.push(w);
        }
    }
    let locked: Vec<WindowId> =
        (shown_now.iter().copied()).filter(|&w| state.window_locked(w)).collect();
    let was = std::mem::replace(&mut state.captures.locked, locked.clone());
    for w in shown_now {
        if was.contains(&w) != locked.contains(&w) {
            window_committed(state, w, true, true);
        }
    }
}

pub fn window_gone(state: &mut State, w: WindowId) {
    let on = Some(Shown::Window(w));
    state.captures.stop(|s| *s == on);
    crate::privacy::captures_changed(state);
    crate::captureborder::refresh(state);
}

/// A monitor is asked for nothing: what changes it asks for the frame that fills the capture.
fn wait_on(state: &mut State, output: &Output) {
    if crate::backend::is_virtual(output) {
        crate::virtualout::capture_waits(state, output);
    }
}

/// Whether `session` never filled the buffer of `frame`.
fn is_new(session: &SessionRef, frame: &Frame) -> bool {
    let buffer = frame.buffer();
    !kept(session).damage.borrow().buffers.iter().any(|(b, _)| *b == buffer)
}

/// Fills the new buffer that `session` waits with, as a still source brings no change that would.
/// One refresh from now: some clients make a buffer for each frame.
fn fill_new_soon(state: &mut State, session: &SessionRef, on: Shown) {
    if kept(session).filling.replace(true) {
        return;
    }
    let output = match &on {
        Shown::Output(o) => Some(o.clone()),
        Shown::Window(w) => window_output(state, *w),
    };
    let wait = match output {
        Some(o) if crate::backend::is_virtual(&o) => {
            crate::virtualout::interval(true, state.config.remote_desktop.frame_rate)
        }
        o => crate::framepace::interval(o.map_or(0, |o| reprisescene::mode(&o).refresh)),
    };
    let own = session.clone();
    crate::timers::once(&state.handle, wait, move |state| {
        kept(&own).filling.set(false);
        let new = |w: &Waiting| matches!(w, Waiting::Ext { session, frame } if *session == own && is_new(session, frame));
        if let Some(Waiting::Ext { frame, .. }) = take_waiting(state, new).pop() {
            match &on {
                Shown::Output(o) => fill_ext(state, o, &own, frame),
                Shown::Window(w) => fill_window(state, *w, &own, frame),
            }
        }
    });
}

fn take_waiting(state: &mut State, taken: impl Fn(&Waiting) -> bool) -> Vec<Waiting> {
    let (now, rest): (Vec<Waiting>, Vec<Waiting>) =
        std::mem::take(&mut state.captures.waiting).into_iter().partition(taken);
    state.captures.waiting = rest;
    now
}

/// Tells each cursor session where the pointer is on its output, or that it left.
pub fn pointer_moved(state: &mut State) {
    if state.captures.cursor_sessions.is_empty() {
        return;
    }
    let pointer = state.pointer_location();
    for s in &state.captures.cursor_sessions {
        let Some(Shown::Output(output)) = shown(&s.source()) else {
            continue;
        };
        let r = reprisescene::output_rect(&output).to_f64();
        let at = r.contains(pointer).then(|| {
            let scale = output.current_scale().fractional_scale();
            let p = (pointer - r.loc).to_physical(scale).to_i32_round();
            (p.x, p.y).into()
        });
        s.set_cursor_pos(at);
    }
}

enum Target<'a> {
    Shm(&'a WlBuffer),
    Dmabuf(Dmabuf),
}

impl<'a> Target<'a> {
    fn of(buffer: &'a WlBuffer) -> Target<'a> {
        match get_dmabuf(buffer) {
            Ok(d) => Target::Dmabuf(d.clone()),
            Err(_) => Target::Shm(buffer),
        }
    }
}

struct Stream<'a> {
    damage: &'a RefCell<SessionDamage>,
    buffer: &'a WlBuffer,
    ask: Ask,
}

enum Ask {
    /// `asked` is what the client says it damaged in its buffer.
    Ext { asked: Vec<Rectangle<i32, Buffer>>, effects: Rc<RefCell<crate::glass::Effects>> },
    /// `waits` (`copy_with_damage`): not drawn while its buffer holds the latest picture.
    Wlr { waits: bool },
}

/// Renders `output`'s picture from `origin` (physical pixels from its top-left) into a `size`
/// buffer. `transform` turns it from the layout. None when the frame waits, as its buffer holds the
/// latest picture.
fn render_into(
    state: &mut State,
    output: &Output,
    origin: Point<i32, Physical>,
    buffer: (Size<i32, Physical>, Transform),
    with_cursor: bool,
    target: Target<'_>,
    stream: Stream<'_>,
) -> Result<Option<Drawn>, String> {
    let shown = state.config.debug.overlay_in_captures;
    state.without_debug_panels(shown, |state| {
        render_scene_into(state, output, origin, buffer, with_cursor, target, stream)
    })
}

fn render_scene_into(
    state: &mut State,
    output: &Output,
    origin: Point<i32, Physical>,
    (size, transform): (Size<i32, Physical>, Transform),
    with_cursor: bool,
    target: Target<'_>,
    stream: Stream<'_>,
) -> Result<Option<Drawn>, String> {
    let pointer = state.pointer_location();
    let fitted = state.fitted_source(output);
    let drawn_from = fitted.as_ref().unwrap_or(output);
    let under = crate::backend::under_glass(state, drawn_from);
    let State {
        backend,
        scene,
        cursor,
        saver,
        cursors,
        config,
        glass,
        interaction,
        captures,
        copy_frames,
        ..
    } = state;
    let cursor = crate::saverview::cursor(saver, cursor);
    let (renderer, readbacks) = capture_renderer(backend, captures)?;
    crate::gpufence::ready(renderer)?;
    // A capture shows the blur its screen shows, also one held for `[glass] blur_rate`.
    glass.begin(
        drawn_from,
        config.glass,
        crate::glass::quality(interaction, &config.glass),
        glass.capture_hold(drawn_from),
    );
    let clear = clear_color(&config.theme.colors);
    let wanted = crate::glass::wanted(config);
    glass.update_copy_backdrop(renderer, scene, drawn_from, clear, wanted, under);
    let parts = Parts { scene, cursor, cursors, pointer, scanout: false, marks: &[] };
    let shown = (output, fitted.as_ref());
    let (elements, clear) =
        scene_elements(renderer, copy_frames, parts, shown, origin, with_cursor, clear);
    let scale = output.current_scale().fractional_scale();
    let at = (size, scale, transform);
    let drawn = draw_stream(renderer, readbacks, at, (&elements, clear), target, stream)?;
    if drawn.is_some() {
        crate::virtualout::glass_drawn(state, drawn_from);
    }
    Ok(drawn)
}

/// Draws as much of `elements` as `stream` needs and reports what changed. None when the frame
/// waits, as [`render_into`] says.
fn draw_stream(
    renderer: &mut GlesRenderer,
    readbacks: &mut Readbacks,
    at: View,
    (elements, clear): (&[OutputElement], Color32F),
    target: Target<'_>,
    stream: Stream<'_>,
) -> Result<Option<Drawn>, String> {
    let mut damage = stream.damage.borrow_mut();
    let changed = damage.changed(at, clear, elements);
    let (drawn, reported) = match stream.ask {
        Ask::Ext { asked, effects } => {
            let mut region = damage.take(at, stream.buffer, &asked);
            if region.is_empty() {
                return Ok(None);
            }
            grow_over_effects(&mut region, elements, at.1);
            let mut effects = effects.borrow_mut();
            let ids: HashSet<&Id> = elements.iter().map(Element::id).collect();
            effects.retain(|id, _| ids.contains(id));
            let drawn = draw_region(
                renderer,
                readbacks,
                at,
                elements,
                clear,
                target,
                (&region, &mut effects),
            );
            (drawn, changed)
        }
        Ask::Wlr { waits } => {
            let Some(since) = damage.wlr_frame(at, stream.buffer, waits) else {
                return Ok(None);
            };
            (draw(renderer, readbacks, at, elements, clear, target), since)
        }
    };
    let mut drawn = drawn?;
    drawn.damage = reported.into_iter().map(|r| to_buffer(at, r)).collect();
    Ok(Some(drawn))
}

/// Grows `region` to cover whole each framebuffer effect it reaches: such an effect reads
/// everything beneath it.
fn grow_over_effects<E: Element>(
    region: &mut Vec<Rectangle<i32, Physical>>,
    elements: &[E],
    scale: f64,
) {
    loop {
        let mut grew = false;
        for e in elements.iter().filter(|e| e.is_framebuffer_effect()) {
            let geometry = e.geometry(Scale::from(scale));
            let reached = region.iter().any(|r| r.overlaps(geometry));
            let whole =
                Rectangle::subtract_rects_many([geometry], region.iter().copied()).is_empty();
            if reached && !whole {
                region.push(geometry);
                grew = true;
            }
        }
        if !grew {
            return;
        }
    }
}

/// What a capture of `output` draws from `origin`, and the colour around it. `fitted` is the output
/// it copies at another size, shown fitted on black.
pub(crate) fn scene_elements(
    renderer: &mut GlesRenderer,
    frames: &mut crate::mirror::CopyFrames,
    parts: Parts<'_>,
    (output, fitted): (&Output, Option<&Output>),
    origin: Point<i32, Physical>,
    with_cursor: bool,
    clear: Color32F,
) -> (Vec<OutputElement>, Color32F) {
    match fitted {
        Some(source) => {
            let start = (0, 0).into();
            let picture = untinted_elements(renderer, parts, source, start, with_cursor);
            let shown = (source, output);
            let elements = crate::mirror::elements(renderer, frames, picture, shown, origin, clear);
            (elements, Color32F::BLACK)
        }
        None => {
            let elements = output_elements(renderer, parts, output, origin, with_cursor);
            (elements, clear)
        }
    }
}

/// Rendered, waiting for the GPU to finish; an shm buffer is filled after that.
struct Drawn {
    sync: SyncPoint,
    shm: Option<ShmCopy>,
    /// What the frame reports, in buffer pixels.
    damage: Vec<Rectangle<i32, Buffer>>,
}

struct ShmCopy {
    buffer: WlBuffer,
    slot: Slot,
    size: Size<i32, Physical>,
    /// The parts of the picture the client's buffer lacks.
    copied: Vec<Rectangle<i32, Buffer>>,
    /// The read of the slot is queued.
    queued: bool,
}

fn rows_of(rects: &[Rectangle<i32, Buffer>], size: Size<i32, Physical>) -> Range<i32> {
    let area = Rectangle::from_size((size.w, size.h).into());
    let reached = rects.iter().filter_map(|r| r.intersection(area));
    let (top, bottom) =
        reached.fold((size.h, 0), |(t, b), r| (t.min(r.loc.y), b.max(r.loc.y + r.size.h)));
    top..bottom.max(top)
}

/// The whole picture, all of it reported as damage.
fn draw<E: RenderElement<GlesRenderer>>(
    renderer: &mut GlesRenderer,
    readbacks: &mut Readbacks,
    view: View,
    elements: &[E],
    clear: Color32F,
    target: Target<'_>,
) -> Result<Drawn, String> {
    let region = (&[output_rect(view)][..], &mut crate::glass::Effects::default());
    let drawn = draw_region(renderer, readbacks, view, elements, clear, target, region)?;
    Ok(Drawn { damage: vec![whole(view.0)], ..drawn })
}

/// Draws `elements` where `region` (output pixels) lies. An shm buffer's frame is drawn into a
/// pooled texture and only `region` copied out, so the texture's other pixels are never read. A
/// framebuffer effect does read past its own place, so then the texture is drawn whole.
fn draw_region<E: RenderElement<GlesRenderer>>(
    renderer: &mut GlesRenderer,
    readbacks: &mut Readbacks,
    view: View,
    elements: &[E],
    clear: Color32F,
    target: Target<'_>,
    (region, effects): (&[Rectangle<i32, Physical>], &mut crate::glass::Effects),
) -> Result<Drawn, String> {
    let size = view.0;
    let drawing = (elements, clear);
    match target {
        Target::Dmabuf(mut dmabuf) => {
            let mut fb = renderer.bind(&mut dmabuf).map_err(|e| e.to_string())?;
            let sync = paint(renderer, &mut fb, view, drawing, region, effects)?;
            crate::gpufence::issued(renderer, &sync);
            Ok(Drawn { sync, shm: None, damage: Vec::new() })
        }
        Target::Shm(buffer) => {
            check_shm(buffer, size)?;
            let mut slot = readbacks.slot(renderer, size)?;
            let mut fb = renderer.bind(slot.texture()).map_err(|e| e.to_string())?;
            let whole = [output_rect(view)];
            let drawn = match elements.iter().any(|e| e.is_framebuffer_effect()) {
                true => &whole[..],
                false => region,
            };
            let _ = paint(renderer, &mut fb, view, drawing, drawn, effects)?;
            drop(fb);
            let copy = ShmCopy {
                buffer: buffer.clone(),
                slot,
                size,
                copied: region.iter().map(|r| to_buffer(view, *r)).collect(),
                queued: false,
            };
            shm_drawn(renderer, copy)
        }
    }
}

/// Queues the read behind the render, or leaves it for `when_done` on a renderer that reads only
/// once the render is done.
fn shm_drawn(renderer: &mut GlesRenderer, mut copy: ShmCopy) -> Result<Drawn, String> {
    if !crate::readback::after_render(renderer) {
        copy.read(renderer)?;
    }
    let sync = crate::gpufence::sync_now(renderer)?;
    crate::gpufence::issued(renderer, &sync);
    Ok(Drawn { sync, shm: Some(copy), damage: Vec::new() })
}

/// Draws each pixel of `region` (output pixels) once, however many of its rectangles cover it.
fn paint<E: RenderElement<GlesRenderer>>(
    renderer: &mut GlesRenderer,
    fb: &mut GlesTarget<'_>,
    (size, scale, transform): View,
    (elements, clear): (&[E], Color32F),
    region: &[Rectangle<i32, Physical>],
    effects: &mut crate::glass::Effects,
) -> Result<SyncPoint, String> {
    let mut frame = renderer.render(fb, size, transform.invert()).map_err(|e| e.to_string())?;
    let scale = Scale::from(scale);
    let region = disjoint(region);
    crate::glass::draw_damaged(&mut frame, elements, scale, &region, clear, Some(effects))
        .map_err(|e| e.to_string())?;
    frame.finish().map_err(|e| e.to_string())
}

/// The same pixels without overlaps: a translucent element drawn twice over a pixel darkens it.
fn disjoint(rects: &[Rectangle<i32, Physical>]) -> Vec<Rectangle<i32, Physical>> {
    let mut out: Vec<Rectangle<i32, Physical>> = Vec::new();
    for r in rects {
        let new = Rectangle::subtract_rects_many([*r], out.iter().copied());
        out.extend(new);
    }
    out
}

/// Fails when `buffer` is not `size` or not of an offered format.
fn check_shm(buffer: &WlBuffer, size: Size<i32, Physical>) -> Result<(), String> {
    shm::with_buffer_contents(buffer, |_, _, data| {
        if data.width != size.w || data.height != size.h {
            return Err("shm buffer of the wrong size".to_string());
        }
        match data.format {
            wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888 => Ok(()),
            f => Err(format!("shm format {f:?} not offered")),
        }
    })
    .map_err(|e| format!("{e:?}"))?
}

impl ShmCopy {
    fn read(&mut self, renderer: &mut GlesRenderer) -> Result<(), String> {
        self.slot.read(renderer, rows_of(&self.copied, self.size))?;
        self.queued = true;
        Ok(())
    }

    fn fill(&self, renderer: &mut GlesRenderer) -> Result<(), String> {
        let rows = rows_of(&self.copied, self.size);
        let first = rows.start;
        self.slot.bytes(renderer, rows, |bytes| self.copy(bytes, first))?
    }

    /// `bytes` holds the picture's rows from `first` on.
    fn copy(&self, bytes: &[u8], first: i32) -> Result<(), String> {
        let row = self.size.w as usize * 4;
        let rows = self.size.h as usize;
        let read = rows_of(&self.copied, self.size);
        if bytes.len() < read.len() * row {
            return Err("short texture read".into());
        }
        shm::with_buffer_contents_mut(&self.buffer, |pool, pool_len, data| {
            let offset = usize::try_from(data.offset).map_err(|_| "negative offset")?;
            let stride = usize::try_from(data.stride).map_err(|_| "negative stride")?;
            let end = stride
                .checked_mul(rows.saturating_sub(1))
                .and_then(|n| n.checked_add(row))
                .and_then(|n| n.checked_add(offset));
            if stride < row || end.is_none_or(|end| end > pool_len) {
                return Err("buffer does not fit its pool".to_string());
            }
            // SAFETY: `pool` is the client's mapped pool of `pool_len`
            // bytes, and the check above keeps every row from `offset` inside it.
            unsafe {
                copy_rects((bytes, first), pool.add(offset), stride, self.size, &self.copied)
            };
            Ok(())
        })
        .map_err(|e| format!("{e:?}"))?
    }
}

/// Copies the parts of a `size` picture of 4-byte pixels that `rects` cover into `out`, whose rows
/// are `stride` bytes apart; `picture` holds its rows from `first` on.
///
/// # Safety
/// `picture` holds every row from `first` that `rects` reach; `out` is valid for writes of
/// `size.h` rows of `size.w` pixels, `stride` apart, and `stride` is at least a row.
unsafe fn copy_rects(
    (picture, first): (&[u8], i32),
    out: *mut u8,
    stride: usize,
    size: Size<i32, Physical>,
    rects: &[Rectangle<i32, Buffer>],
) {
    let row = size.w as usize * 4;
    let area = Rectangle::from_size((size.w, size.h).into());
    for r in rects.iter().filter_map(|r| r.intersection(area)) {
        let (x, w) = (r.loc.x as usize * 4, r.size.w as usize * 4);
        for y in r.loc.y as usize..(r.loc.y + r.size.h) as usize {
            let from = &picture[(y - first as usize) * row + x..][..w];
            // SAFETY: `r` lies inside the picture, so the row's part lies inside `out`.
            unsafe { std::ptr::copy_nonoverlapping(from.as_ptr(), out.add(y * stride + x), w) };
        }
    }
}

/// Runs `done` once the GPU has finished `drawn` and an shm buffer holds it, or with an error at
/// the deadline. The loop goes on meanwhile.
fn when_done<F>(state: &mut State, drawn: Drawn, done: F)
where
    F: FnOnce(&mut State, Result<(), String>) + 'static,
{
    let sync = drawn.sync.clone();
    let deadline = crate::gpufence::CAPTURE_DEADLINE;
    crate::gpufence::when_reached(&state.handle, sync, deadline, move |state, reached| {
        let mut drawn = drawn;
        if reached && let Some(copy) = drawn.shm.as_mut().filter(|c| !c.queued) {
            match read_after_render(state, copy) {
                Ok(sync) => {
                    drawn.sync = sync;
                    return when_done(state, drawn, done);
                }
                Err(e) => {
                    if let Some(copy) = drawn.shm {
                        keep(state, copy.slot);
                    }
                    return done(state, Err(e));
                }
            }
        }
        let filled = match (reached, &drawn.shm) {
            (false, _) => Err(format!("the render did not finish in {deadline:?}")),
            (true, None) => Ok(()),
            (true, Some(copy)) => capture_renderer(&mut state.backend, &mut state.captures)
                .and_then(|(renderer, _)| copy.fill(renderer)),
        };
        // A slot whose render was not reached may still be in flight: dropped, never reused.
        if let (true, Some(copy)) = (reached, drawn.shm) {
            keep(state, copy.slot);
        }
        done(state, filled);
    });
}

/// Returns the fence the read is done at.
fn read_after_render(state: &mut State, copy: &mut ShmCopy) -> Result<SyncPoint, String> {
    let (renderer, _) = capture_renderer(&mut state.backend, &mut state.captures)?;
    copy.read(renderer)?;
    let sync = crate::gpufence::sync_now(renderer)?;
    crate::gpufence::issued(renderer, &sync);
    Ok(sync)
}

/// Returns `slot` to the pool and frees the pool's slots once idle.
fn keep(state: &mut State, slot: Slot) {
    let readbacks = &mut state.captures.readbacks;
    readbacks.give(slot, Instant::now());
    if !readbacks.arm() {
        return;
    }
    crate::timers::every(&state.handle, crate::readback::IDLE, |state| {
        match expire(state, Instant::now()) {
            Some(at) => TimeoutAction::ToInstant(at),
            None => TimeoutAction::Drop,
        }
    });
}

/// Returns when the next slot is due. Once the last is gone the driver gives its memory back too,
/// but not under a recording or share, whose next frame takes a new slot.
fn expire(state: &mut State, now: Instant) -> Option<Instant> {
    let next = match capture_renderer(&mut state.backend, &mut state.captures) {
        Ok((renderer, readbacks)) => readbacks.expire(renderer, now),
        Err(_) => None,
    };
    if next.is_none() {
        state.captures.readbacks.disarm();
        if crate::captureborder::ongoing(state).is_empty() {
            state.free_textures();
        }
    }
    next
}

/// The output under `w`'s frame's centre, which its captures take their scale and glass from.
pub fn window_output(state: &State, w: WindowId) -> Option<smithay::output::Output> {
    let r = state.win(w).map(crate::window::Window::frame_rect)?;
    state.output_at((r.x + r.width / 2) as f64, (r.y + r.height / 2) as f64)
}

fn window_scale(state: &State, w: WindowId) -> f64 {
    window_output(state, w).map_or(1.0, |o| o.current_scale().fractional_scale())
}

/// The client area's size, or with `framed` that of its [`crate::window::Window::visible_frame`].
pub fn window_size(state: &State, w: WindowId, framed: bool) -> Option<Size<i32, Physical>> {
    let win = state.win(w).filter(|w| w.mapped)?;
    let (cw, ch) = match framed {
        true => {
            let f = win.visible_frame();
            (f.width, f.height)
        }
        false => win.client_size(),
    };
    let size = Size::<i32, smithay::utils::Logical>::from((cw, ch))
        .to_f64()
        .to_physical(window_scale(state, w))
        .to_i32_round();
    (size.w > 0 && size.h > 0).then_some(size)
}

/// Renders the client surface tree, frame and popups left out. Blank under its side's lock, as the
/// screen shows the lock and not the window.
fn render_window(
    state: &mut State,
    w: WindowId,
    target: Target<'_>,
    stream: Stream<'_>,
) -> Result<Option<Drawn>, String> {
    let size = window_size(state, w, false).ok_or("the window is not mapped")?;
    let scale = window_scale(state, w);
    let locked = state.window_locked(w);
    let win = state.win(w).ok_or("the window is gone")?;
    let surface = win.wl_surface().clone();
    let (sx, sy) = win.surface_origin();
    let (cx, cy) = win.client_origin();
    let at = Point::<i32, smithay::utils::Logical>::from((sx - cx, sy - cy))
        .to_f64()
        .to_physical(scale)
        .to_i32_round();
    let (renderer, readbacks) = capture_renderer(&mut state.backend, &mut state.captures)?;
    crate::gpufence::ready(renderer)?;
    let elements: Vec<OutputElement> = if locked {
        // Blanked whole, whatever the damage says.
        stream.damage.borrow_mut().tracked = None;
        Vec::new()
    } else {
        reprisescene::surface_elements(
            renderer,
            &surface,
            at,
            Scale::from(scale),
            1.0,
            Kind::Unspecified,
        )
        .into_iter()
        .map(OutputElement::Surface)
        .collect()
    };
    let at = (size, scale, Transform::Normal);
    let drawing = (&elements[..], Color32F::TRANSPARENT);
    draw_stream(renderer, readbacks, at, drawing, target, stream)
}

/// `w`'s scene tree over its [`crate::window::Window::visible_frame`] as the screen draws it alone,
/// with opaque glass and no shadow. None under its side's lock.
fn framed_elements(state: &mut State, w: WindowId) -> Result<Vec<OutputElement>, String> {
    let scale = window_scale(state, w);
    let locked = state.window_locked(w);
    let output = window_output(state, w).or_else(|| state.scene.outputs().first().cloned());
    let win = state.win(w).ok_or("the window is gone")?;
    let (tree, frame) = (win.tree, win.visible_frame());
    let shadow = win.shadow.map(reprisescene::NodeId::from);
    let State { backend, captures, scene, glass, config, .. } = state;
    let (renderer, _) = capture_renderer(backend, captures)?;
    crate::gpufence::ready(renderer)?;
    Ok(if let Some(o) = output.filter(|_| !locked) {
        // No blur of what lies behind, which would show what the window covers.
        let settings = reprisekit::glass::Settings { transparency: false, ..config.glass };
        glass.begin(&o, settings, reprisefx::Quality::default(), crate::glass::Hold::No);
        let view = reprisescene::View::new(
            Rectangle::new((frame.x, frame.y).into(), (frame.width, frame.height).into()),
            scale,
        );
        (scene.render_elements_of_without(renderer, tree, &view, &shadow))
            .into_iter()
            .map(|e| {
                OutputElement::Scene(RelocateRenderElement::from_element(
                    e,
                    Point::default(),
                    Relocate::Relative,
                ))
            })
            .collect()
    } else {
        Vec::new()
    })
}

/// [`framed_elements`] with clear corners.
fn render_framed(state: &mut State, w: WindowId, target: Target<'_>) -> Result<Drawn, String> {
    let size = window_size(state, w, true).ok_or("the window is not mapped")?;
    let scale = window_scale(state, w);
    let elements = framed_elements(state, w)?;
    let under = state.glass_under(w);
    let (renderer, readbacks) = capture_renderer(&mut state.backend, &mut state.captures)?;
    let clear = Color32F::TRANSPARENT;
    if let Some(under) = under.filter(|_| !elements.is_empty()) {
        let picture = [over_colour(renderer, &elements, (size, scale), under)?];
        let at = (size, 1.0, Transform::Normal);
        return draw(renderer, readbacks, at, &picture, clear, target);
    }
    let at = (size, scale, Transform::Normal);
    draw(renderer, readbacks, at, &elements, clear, target)
}

/// [`framed_elements`] on black, fitted into a buffer of `size`, with the pointer over the window.
fn render_recorded(
    state: &mut State,
    w: WindowId,
    session: &SessionRef,
    size: Size<i32, Physical>,
    target: Target<'_>,
    stream: Stream<'_>,
) -> Result<Option<Drawn>, String> {
    let own = window_size(state, w, true).ok_or("the window is not mapped")?;
    let scale = window_scale(state, w);
    let frame =
        state.win(w).map(crate::window::Window::visible_frame).ok_or("the window is gone")?;
    let locked = state.window_locked(w);
    let under = state.glass_under(w).filter(|_| !locked);
    let pointer = state.pointer_location();
    let pointed = session.draw_cursor() && !locked && state.window_at(pointer) == Some(w);
    let on = window_output(state, w).filter(|_| pointed);
    let window = framed_elements(state, w)?;
    let State { backend, captures, scene, cursor, cursors, .. } = state;
    let (renderer, readbacks) = capture_renderer(backend, captures)?;
    let mut picture = match on {
        Some(o) => {
            let parts = Parts { scene, cursor, cursors, pointer, scanout: false, marks: &[] };
            let corner = Point::from((f64::from(frame.x), f64::from(frame.y)));
            crate::render::pointer_elements(renderer, parts, &o, pointer - corner)
        }
        None => Vec::new(),
    };
    picture.extend(window);
    let back = under.map_or(Color32F::BLACK, |c| {
        let [r, g, b] = c.map(|v| f32::from(v) / 255.0);
        Color32F::new(r, g, b, 1.0)
    });
    let kept = &kept(session).picture;
    let drawn = CopyFrame::draw(kept.take(), renderer, &picture, (own, scale), back)?;
    let shown = [drawn.element(renderer, size, 1.0, Point::default())];
    kept.replace(Some(drawn));
    let at = (size, 1.0, Transform::Normal);
    draw_stream(renderer, readbacks, at, (&shown, Color32F::BLACK), target, stream)
}

/// One element for a view at scale 1: `elements` drawn at `scale` over the colour `under`, what
/// they leave clear left clear.
fn over_colour(
    renderer: &mut GlesRenderer,
    elements: &[OutputElement],
    (size, scale): (Size<i32, Physical>, f64),
    under: [u8; 3],
) -> Result<TextureRenderElement<GlesTexture>, String> {
    let mut target = crate::offscreen::Target::new(renderer, size, scale)?;
    target.render(renderer, elements)?;
    let mut still = target.read(renderer)?;
    let whole = crate::raster::Rect::new(0, 0, size.w, size.h);
    crate::screenshot::lay_over(&mut still, whole, 1.0, whole, under);
    let bytes: Vec<u8> = still.pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
    let texture = renderer
        .import_memory(&bytes, Fourcc::Argb8888, (size.w, size.h).into(), false)
        .map_err(|e| e.to_string())?;
    Ok(TextureRenderElement::from_static_texture(
        Id::new(),
        renderer.context_id(),
        (0.0, 0.0),
        texture,
        1,
        Transform::Normal,
        None,
        None,
        None,
        None,
        Kind::Unspecified,
    ))
}

/// The size a window's session was last sent, as reading it off the session copies every buffer
/// format.
struct Told(Cell<Option<Size<i32, smithay::utils::Buffer>>>);

/// Sends `size` unless it is the one last sent.
fn advertise(state: &State, session: &SessionRef, size: Size<i32, Physical>) {
    if records_window(session) {
        return;
    }
    let told = session
        .user_data()
        .get_or_insert(|| Told(Cell::new(session.current_constraints().map(|c| c.size))));
    let c = (size.w, size.h).into();
    if told.0.replace(Some(c)) != Some(c) {
        session.update_constraints(constraints(state, size));
    }
}

fn fill_window(state: &mut State, w: WindowId, session: &SessionRef, frame: Frame) {
    if records_window(session) {
        return fill_recorded(state, w, session, frame);
    }
    let buffer = frame.buffer();
    let framed = framed(&session.source());
    if let Some(size) = window_size(state, w, framed).filter(|s| !fits(&buffer, *s)) {
        // A move onto an output of another scale resizes the capture without a commit.
        advertise(state, session, size);
        return frame.fail(CaptureFailureReason::BufferConstraints);
    }
    // A framed source is for single frames, each drawn whole.
    let (drawn, holder) = match framed {
        true => (render_framed(state, w, Target::of(&buffer)).map(Some), None),
        false => {
            let damage = &kept(session).damage;
            let stream = Stream {
                damage,
                buffer: &buffer,
                ask: Ask::Ext { asked: frame.damage(), effects: Rc::default() },
            };
            let drawn = render_window(state, w, Target::of(&buffer), stream);
            (drawn, Some(damage))
        }
    };
    let what = format!("capture of window {w:?}");
    if !deliver(state, session, frame, holder, drawn, what) {
        state.wake_window_soon(w);
    }
}

/// A minimized window's frame waits, so the video keeps its last picture. The first one never does.
fn fill_recorded(state: &mut State, w: WindowId, session: &SessionRef, frame: Frame) {
    if state.minimized_along_chain(w) && kept(session).picture.borrow().is_some() {
        return state.captures.waiting.push(Waiting::Ext { session: session.clone(), frame });
    }
    let buffer = frame.buffer();
    let Some(size) = smithay::backend::renderer::buffer_dimensions(&buffer) else {
        return frame.fail(CaptureFailureReason::BufferConstraints);
    };
    let damage = &kept(session).damage;
    let stream = Stream {
        damage,
        buffer: &buffer,
        ask: Ask::Ext { asked: frame.damage(), effects: Rc::default() },
    };
    let size = (size.w, size.h).into();
    let drawn = render_recorded(state, w, session, size, Target::of(&buffer), stream);
    if !deliver(state, session, frame, Some(damage), drawn, format!("recording of window {w:?}")) {
        state.wake_window_soon(w);
    }
}

/// Ends a frame of an ext session: its copy goes out once done, or it waits for a change of the
/// source (false). `holder` is the damage its buffer is kept in.
fn deliver(
    state: &mut State,
    session: &SessionRef,
    frame: Frame,
    holder: Option<&RefCell<SessionDamage>>,
    drawn: Result<Option<Drawn>, String>,
    what: String,
) -> bool {
    if drawn.is_ok() {
        kept(session).shown.set(true);
    }
    let session = session.clone();
    let Some(drawn) = drawn.transpose() else {
        state.captures.waiting.push(Waiting::Ext { session, frame });
        return false;
    };
    state.captures.held(&frame.buffer(), holder);
    let frame_ref = FrameRef::clone(&frame);
    if drawn.is_ok() {
        state.captures.drawing.push((frame_ref.clone(), session.clone()));
    }
    complete(state, drawn, frame, Transform::Normal, what, move |state, ready| {
        state.captures.drawing.retain(|(f, _)| *f != frame_ref);
        if !ready {
            unseen(&session);
        }
    });
    true
}

/// Sends `frame` ready once `drawn` is done, or fails it. `then` runs first, told whether it went
/// ready.
fn complete(
    state: &mut State,
    drawn: Result<Drawn, String>,
    frame: Frame,
    transform: Transform,
    what: String,
    then: impl FnOnce(&mut State, bool) + 'static,
) {
    let now = state.now();
    let drawn = match drawn {
        Ok(d) => d,
        Err(e) => {
            log::warn!("{what}: {e}");
            then(state, false);
            return frame.fail(CaptureFailureReason::Unknown);
        }
    };
    let damage = drawn.damage.clone();
    when_done(state, drawn, move |state, done| match done {
        Ok(()) => {
            then(state, true);
            frame.success(transform, damage, now);
        }
        Err(e) => {
            log::warn!("{what}: {e}");
            then(state, false);
            frame.fail(CaptureFailureReason::Unknown);
        }
    });
}

/// In shm, or in a dmabuf on the render node once there is one.
fn constraints(state: &State, size: Size<i32, Physical>) -> BufferConstraints {
    BufferConstraints {
        size: (size.w, size.h).into(),
        shm: vec![wl_shm::Format::Xrgb8888, wl_shm::Format::Argb8888],
        dma: state.backend.as_ref().map(|b| DmabufConstraints {
            node: b.render_node,
            formats: dmabuf_formats(&b.renderer),
        }),
    }
}

/// Copy the pointer's image, its top-left at the buffer's, into the
/// cursor session's frame, and send its hotspot.
fn fill_cursor(state: &mut State, session: &CursorSessionRef, frame: Frame) {
    // At the size the session was told: the client keeps its buffer when the scale changes.
    let (Some(Shown::Output(output)), Some(told)) =
        (shown(&session.source()), session.current_constraints())
    else {
        return frame.fail(CaptureFailureReason::Stopped);
    };
    let buffer = frame.buffer();
    state.captures.held(&buffer, None);
    let scale = output.current_scale().fractional_scale();
    let pointer = state.pointer_location();
    let State { backend, scene, cursor, saver, cursors, captures, .. } = state;
    let cursor = crate::saverview::cursor(saver, cursor);
    let Ok((renderer, readbacks)) = capture_renderer(backend, captures) else {
        return frame.fail(CaptureFailureReason::Unknown);
    };
    if let Err(e) = crate::gpufence::ready(renderer) {
        log::warn!("cursor capture on {}: {e}", output.name());
        return frame.fail(CaptureFailureReason::Unknown);
    }
    let parts = Parts { scene, cursor, cursors, pointer, scanout: false, marks: &[] };
    let (elements, hotspot) = cursor_image(renderer, parts, Scale::from(scale));
    let at = ((told.size.w, told.size.h).into(), scale, Transform::Normal);
    let drawn =
        draw(renderer, readbacks, at, &elements, Color32F::TRANSPARENT, Target::of(&buffer));
    let what = format!("cursor capture on {}", output.name());
    let session = session.clone();
    complete(state, drawn, frame, Transform::Normal, what, move |_, ready| {
        if ready {
            session.set_cursor_hotspot((hotspot.x, hotspot.y));
        }
    });
}

/// A frame asked before its source resized keeps the old size, which smithay lets through when it
/// is larger.
fn fits(buffer: &WlBuffer, size: Size<i32, Physical>) -> bool {
    smithay::backend::renderer::buffer_dimensions(buffer)
        .is_none_or(|b| (b.w, b.h) == (size.w, size.h))
}

fn cursor_side(output: &Output) -> i32 {
    CURSOR_BOX * output.current_scale().fractional_scale().ceil() as i32
}

/// Upright, as laid out, so a consumer needs no transform. wlr-screencopy keeps the panel's.
fn fill_ext(state: &mut State, output: &Output, session: &SessionRef, frame: Frame) {
    let size = reprisescene::shown_size(output);
    let buffer = frame.buffer();
    if !fits(&buffer, size) {
        return frame.fail(CaptureFailureReason::BufferConstraints);
    }
    let effects = recent(&mut state.captures.effects, session.clone(), CACHED_SESSIONS);
    let stream = Stream {
        damage: &kept(session).damage,
        buffer: &buffer,
        ask: Ask::Ext { asked: frame.damage(), effects },
    };
    let drawn = render_into(
        state,
        output,
        (0, 0).into(),
        (size, Transform::Normal),
        session.draw_cursor(),
        Target::of(&buffer),
        stream,
    );
    let what = format!("capture of {}", output.name());
    deliver(state, session, frame, Some(&kept(session).damage), drawn, what);
}

/// Hands `screencopy` back when it waits for a change.
fn fill_wlr(state: &mut State, screencopy: Screencopy) -> Option<Screencopy> {
    if !screencopy.is_alive() {
        return None;
    }
    let info = screencopy.info.clone();
    let buffer = match &screencopy.buffer {
        ScreencopyBuffer::Shm(b) => Target::Shm(b),
        ScreencopyBuffer::Dmabuf(d) => Target::Dmabuf(d.clone()),
    };
    let damage = wlr_stream(state, &info);
    let stream = Stream {
        damage: &damage,
        buffer: &screencopy.wl_buffer,
        ask: Ask::Wlr { waits: screencopy.with_damage },
    };
    let drawn = render_into(
        state,
        &info.output,
        info.region_loc,
        (info.buffer_size, info.output.current_transform()),
        info.overlay_cursor,
        buffer,
        stream,
    );
    let name = info.output.name();
    let now = state.now();
    let buffer = screencopy.wl_buffer.clone();
    if !matches!(drawn, Ok(None)) {
        state.captures.held(&buffer, Some(&damage));
    }
    // Dropping the screencopy fails its frame.
    match drawn {
        Ok(Some(drawn)) => {
            damage.borrow_mut().copying(&buffer);
            let changed = drawn.damage.clone();
            when_done(state, drawn, move |_, done| {
                let sent = done.is_ok() && screencopy.is_alive();
                damage.borrow_mut().landed(&buffer, sent);
                match done {
                    Ok(()) if sent => screencopy.submit(now, &changed),
                    Ok(()) => {}
                    Err(e) => log::warn!("screencopy of {name}: {e}"),
                }
            })
        }
        Ok(None) => return Some(screencopy),
        Err(e) => {
            damage.borrow_mut().lost(&buffer);
            log::warn!("screencopy of {name}: {e}");
        }
    }
    None
}

/// The damage of the wlr client's copies of `info`'s view.
fn wlr_stream(state: &mut State, info: &FrameInfo) -> Rc<RefCell<SessionDamage>> {
    let streams = &mut state.captures.wlr_streams;
    streams.retain(|(v, _)| v.manager.is_alive());
    recent(streams, WlrView::of(info), WLR_VIEWS)
}

/// The value for `key`, made if missing and moved last; past `cap` entries the first goes.
fn recent<K: PartialEq, V: Clone + Default>(kept: &mut Vec<(K, V)>, key: K, cap: usize) -> V {
    let entry = match kept.iter().position(|(k, _)| *k == key) {
        Some(i) => kept.remove(i),
        None => (key, V::default()),
    };
    let value = entry.1.clone();
    kept.push(entry);
    if kept.len() > cap {
        kept.remove(0);
    }
    value
}

impl State {
    /// Asks `w`'s client for the commit a capture waits on; minimized, covered or off screen it
    /// gets no frame callbacks otherwise.
    fn wake_window(&mut self, w: WindowId) {
        let Some(output) = window_output(self, w) else {
            return;
        };
        let Some(win) = self.win(w) else {
            return;
        };
        smithay::desktop::utils::send_frames_surface_tree(
            win.wl_surface(),
            &output,
            self.now(),
            Some(std::time::Duration::ZERO),
            |_, _| Some(output.clone()),
        );
    }

    /// [`State::wake_window`] one refresh from now: a client that committed nothing new would,
    /// asked again at once, commit again at once.
    fn wake_window_soon(&mut self, w: WindowId) {
        let Some(output) = window_output(self, w) else {
            return;
        };
        if self.captures.waking.contains(&w) {
            return;
        }
        let refresh = reprisescene::mode(&output).refresh;
        crate::timers::once(&self.handle, crate::framepace::interval(refresh), move |state| {
            state.captures.waking.retain(|x| *x != w);
            let on = Some(Shown::Window(w));
            if state.captures.waiting.iter().any(|x| x.shows() == on) {
                state.wake_window(w);
            }
        });
        self.captures.waking.push(w);
    }
}

/// What a session keeps from one frame to the next.
#[derive(Default)]
struct SessionState {
    /// The last delivered frame holds the source as it is, so the next one waits for a change.
    shown: Cell<bool>,
    /// How many frames it asked for; the second makes it ongoing.
    frames: Cell<u8>,
    /// The portal captures on it for an app (`ClientState::serves`).
    app_cast: Cell<bool>,
    damage: RefCell<SessionDamage>,
    /// The timer of [`fill_new_soon`] is armed.
    filling: Cell<bool>,
    /// The recorded window as last drawn, at its own size.
    picture: RefCell<Option<CopyFrame>>,
}

fn kept(session: &SessionRef) -> &SessionState {
    session.user_data().get_or_insert(SessionState::default)
}

fn is_app_cast(session: &SessionRef) -> bool {
    serves(session, |to| matches!(to, Some(Sharer::App(_))))
}

/// Whether the portal named `session`'s client, and one that serves whom `is` takes.
fn serves(session: &SessionRef, is: impl FnOnce(&Option<Sharer>) -> bool) -> bool {
    session
        .client()
        .is_some_and(|c| c.get_data::<ClientState>().and_then(|d| d.serves.get()).is_some_and(is))
}

/// Whether `session` is a share rather than a screenshot. The portal's cast for an app is one from
/// its start, or an app could take one frame per session unseen.
fn ongoing(session: &SessionRef) -> bool {
    kept(session).app_cast.get() || kept(session).frames.get() >= 2
}

/// Whom a capture session shares the screen with.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sharer {
    /// By the app id the portal named (`reprise_input_v1.app_capture`); empty for an app without
    /// one and for a client the portal did not name.
    App(String),
    RemoteDesktop,
}

/// `screen` (whole or an area) and `window` are what the sharer's sessions show. Whether it
/// controls this computer is left to `privacy::shares`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Share {
    pub sharer: Sharer,
    pub screen: bool,
    pub window: bool,
    pub control: bool,
    /// A client the portal did not name is among its captures; only an app without an app id has
    /// one.
    pub direct: bool,
}

fn sharer_of(session: &SessionRef) -> Option<Sharer> {
    sharer_of_client(session.client()?.get_data()?)
}

/// None for the screen recorder's connection, which the tray's recording cell stops.
fn sharer_of_client(d: &ClientState) -> Option<Sharer> {
    d.serves.get().cloned().unwrap_or_else(|| Some(Sharer::App(String::new())))
}

/// Whether this client captures without the portal.
fn is_direct(d: &ClientState) -> bool {
    d.serves.get().is_none()
}

/// Hands `each` the client of every ongoing ext session and wlr recording; `true` for a window.
fn each_ongoing(state: &State, mut each: impl FnMut(&ClientState, bool)) {
    for s in state.captures.sessions.iter().filter(|s| ongoing(s)) {
        if let Some(client) = s.client()
            && let Some(d) = client.get_data()
            && let Some(shown) = shown(&s.source())
        {
            each(d, matches!(shown, Shown::Window(_)));
        }
    }
    for (_, d) in wlr_recorders(state) {
        if let Some(d) = d.downcast_ref() {
            each(d, false);
        }
    }
}

/// Whether the ongoing captures show a screen and a window: those through the portal, then those of
/// clients it did not name.
pub fn shown_by(state: &State) -> [(bool, bool); 2] {
    let mut by = [(false, false); 2];
    each_ongoing(state, |d, window| {
        let (screen, win) = &mut by[usize::from(is_direct(d))];
        *screen |= !window;
        *win |= window;
    });
    by
}

/// Each sharer once, sorted.
pub fn sharers(state: &State) -> Vec<Share> {
    let mut out: Vec<Share> = Vec::new();
    each_ongoing(state, |d, window| {
        let Some(sharer) = sharer_of_client(d) else {
            return;
        };
        let at = match out.iter().position(|x| x.sharer == sharer) {
            Some(i) => i,
            None => {
                out.push(Share {
                    sharer,
                    screen: false,
                    window: false,
                    control: false,
                    direct: false,
                });
                out.len() - 1
            }
        };
        out[at].direct |= is_direct(d);
        out[at].screen |= !window;
        out[at].window |= window;
    });
    out.sort_by(|a, b| a.sharer.cmp(&b.sharer));
    out
}

/// Whether one shared. The waiting frames of its wlr recordings fail, as every later one of their
/// connections does.
pub fn stop_sharer(state: &mut State, sharer: &Sharer) -> bool {
    let mut stopped = state.captures.stop_ext_sharer(sharer);
    for (id, d) in wlr_recorders(state) {
        let Some(d) = (d.downcast_ref::<ClientState>())
            .filter(|d| sharer_of_client(d).as_ref() == Some(sharer))
        else {
            continue;
        };
        d.screencopy_stopped.store(true, Ordering::Relaxed);
        // Dropping a waiting screencopy fails its frame.
        (state.captures.waiting)
            .retain(|w| !matches!(w, Waiting::Wlr(s) if s.client().as_ref() == Some(&id)));
        crate::captureborder::wlr_forget(state, &id);
        stopped = true;
    }
    stopped
}

/// The connections of the wlr recordings live now, each once.
fn wlr_recorders(state: &State) -> Vec<(ClientId, Arc<dyn ClientData>)> {
    let mut ids: Vec<ClientId> = Vec::new();
    for id in crate::captureborder::recorded_wlr(state).into_iter().filter_map(|k| k.2) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let handle = state.dh.backend_handle();
    (ids.into_iter())
        .filter_map(|id| Some((id.clone(), handle.get_client_data(id).ok()?)))
        .collect()
}

fn screencopy_stopped(client: &Client) -> bool {
    client.get_data::<ClientState>().is_some_and(|d| d.screencopy_stopped.load(Ordering::Relaxed))
}

fn for_remote_desktop(session: &SessionRef) -> bool {
    serves(session, |to| *to == Some(Sharer::RemoteDesktop))
}

fn for_recorder(session: &SessionRef) -> bool {
    serves(session, Option::is_none)
}

fn wlr_key(screencopy: &Screencopy) -> WlrKey {
    let info = &screencopy.info;
    (info.output.clone(), info.region, screencopy.client())
}

/// The most buffers a stream keeps damage for.
const STREAM_BUFFERS: usize = 8;
/// The most rectangles a buffer's damage keeps; past it, their bounding box.
const BUFFER_RECTS: usize = 16;

/// The damage of a stream, kept from one frame to the next.
struct SessionDamage<B = WlBuffer> {
    tracked: Option<(View, Color32F, OutputDamageTracker)>,
    /// Least recently filled first, each with what changed since, in output pixels.
    buffers: Vec<(B, Vec<Rectangle<i32, Physical>>)>,
    /// The buffers of wlr copies not yet landed, one entry per copy.
    in_flight: Vec<B>,
}

impl<B> Default for SessionDamage<B> {
    fn default() -> Self {
        SessionDamage { tracked: None, buffers: Vec::new(), in_flight: Vec::new() }
    }
}

/// `WlBuffer`, or a number in tests.
trait Kept: PartialEq + Clone {
    fn alive(&self) -> bool;
}

impl Kept for WlBuffer {
    fn alive(&self) -> bool {
        self.is_alive()
    }
}

impl<B: Kept> SessionDamage<B> {
    /// What `elements` changed since the last call, in output pixels, which every buffer seen
    /// takes too: all of it on the first call and after `view` or `clear` changed.
    fn changed<E: Element>(
        &mut self,
        view: View,
        clear: Color32F,
        elements: &[E],
    ) -> Vec<Rectangle<i32, Physical>> {
        let (size, scale, transform) = view;
        if self.tracked.as_ref().is_none_or(|(v, c, _)| *v != view || *c != clear) {
            let tracker = OutputDamageTracker::new(size, scale, transform);
            self.tracked = Some((view, clear, tracker));
            // Rectangles of a larger view would reach past this one.
            self.buffers.iter_mut().for_each(|(_, stale)| stale.clear());
        }
        let (_, _, tracker) = self.tracked.as_mut().expect("set above");
        let changed = match tracker.damage_output(1, elements) {
            Ok((damage, _)) => damage.cloned().unwrap_or_default(),
            Err(_) => vec![output_rect(view)],
        };
        self.buffers.retain(|(b, _)| b.alive());
        for (_, stale) in &mut self.buffers {
            add(stale, &changed);
        }
        changed
    }

    /// Where a frame into `buffer` draws: its damage (all of it for a buffer not seen) and `asked`,
    /// what the client says changed in it. The buffer then counts as holding the latest frame.
    fn take(
        &mut self,
        view: View,
        buffer: &B,
        asked: &[Rectangle<i32, Buffer>],
    ) -> Vec<Rectangle<i32, Physical>> {
        let mut region = match self.buffers.iter().position(|(b, _)| b == buffer) {
            Some(i) => self.buffers.remove(i).1,
            None => vec![output_rect(view)],
        };
        let mut cut = Vec::new();
        add(&mut cut, &within(asked, view.0));
        // Only a session's client says so, and the view of a session is upright.
        let upright = |r: Rectangle<i32, Buffer>| {
            Rectangle::new((r.loc.x, r.loc.y).into(), (r.size.w, r.size.h).into())
        };
        region.extend(cut.into_iter().map(upright));
        if self.buffers.len() >= STREAM_BUFFERS {
            self.buffers.remove(0);
        }
        self.buffers.push((buffer.clone(), Vec::new()));
        region
    }

    /// What a wlr frame into `buffer` reports: whole while an earlier copy into it may yet fail.
    /// None, with nothing taken, when the frame `waits` and the buffer holds the latest picture.
    fn wlr_frame(
        &mut self,
        view: View,
        buffer: &B,
        waits: bool,
    ) -> Option<Vec<Rectangle<i32, Physical>>> {
        let in_flight = self.in_flight.contains(buffer);
        let current =
            !in_flight && (self.buffers.iter()).any(|(b, stale)| b == buffer && stale.is_empty());
        if waits && current {
            return None;
        }
        let since = self.take(view, buffer, &[]);
        Some(match in_flight {
            true => vec![output_rect(view)],
            false => since,
        })
    }

    /// The copy goes out once the GPU is done.
    fn copying(&mut self, buffer: &B) {
        self.in_flight.push(buffer.clone());
    }

    /// `sent`: the copy reached its client.
    fn landed(&mut self, buffer: &B, sent: bool) {
        if let Some(i) = self.in_flight.iter().position(|b| b == buffer) {
            self.in_flight.remove(i);
        }
        if !sent {
            self.lost(buffer);
        }
    }

    /// The next frame into `buffer` is drawn whole.
    fn lost(&mut self, buffer: &B) {
        self.buffers.retain(|(b, _)| b != buffer);
    }

    fn gone(&mut self, buffer: &B) {
        self.lost(buffer);
        self.in_flight.retain(|b| b != buffer);
    }

    /// The next frame is all damaged, in every buffer.
    fn forget(&mut self) {
        self.tracked = None;
        self.buffers.clear();
    }
}

/// `buffer` now holds a frame of `holder`, or of no stream: the others forget it.
fn held_by<'a, B: Kept + 'a>(
    streams: impl IntoIterator<Item = &'a RefCell<SessionDamage<B>>>,
    holder: Option<&RefCell<SessionDamage<B>>>,
    buffer: &B,
) {
    for s in streams {
        if holder.is_none_or(|h| !std::ptr::eq(s, h)) {
            s.borrow_mut().lost(buffer);
        }
    }
}

fn within(
    rects: &[Rectangle<i32, Buffer>],
    size: Size<i32, Physical>,
) -> Vec<Rectangle<i32, Buffer>> {
    let cut = |r: &Rectangle<i32, Buffer>| {
        let (x, y) = (r.loc.x.clamp(0, size.w), r.loc.y.clamp(0, size.h));
        let right = r.loc.x.saturating_add(r.size.w).clamp(0, size.w);
        let bottom = r.loc.y.saturating_add(r.size.h).clamp(0, size.h);
        (right > x && bottom > y)
            .then(|| Rectangle::new((x, y).into(), (right - x, bottom - y).into()))
    };
    rects.iter().filter_map(cut).collect()
}

/// Past [`BUFFER_RECTS`] rectangles, their bounding box.
fn add<K>(stale: &mut Vec<Rectangle<i32, K>>, changed: &[Rectangle<i32, K>]) {
    stale.extend_from_slice(changed);
    if stale.len() > BUFFER_RECTS {
        let bounds = stale.iter().copied().reduce(|a, b| a.merge(b));
        stale.clear();
        stale.extend(bounds);
    }
}

fn output_rect((size, _, transform): View) -> Rectangle<i32, Physical> {
    Rectangle::from_size(transform.transform_size(size))
}

/// From output pixels to the buffer's, as DrmCompositor maps element geometry.
fn to_buffer(view: View, r: Rectangle<i32, Physical>) -> Rectangle<i32, Buffer> {
    let (size, _, transform) = view;
    let to_buffer = transform.invert();
    let r = to_buffer.transform_rect_in(r, &to_buffer.transform_size(size));
    Rectangle::new((r.loc.x, r.loc.y).into(), (r.size.w, r.size.h).into())
}

fn whole(size: Size<i32, Physical>) -> Rectangle<i32, Buffer> {
    Rectangle::from_size((size.w, size.h).into())
}

/// The frame drawn last never reached its client: the next is filled at once, and whole.
fn unseen(session: &SessionRef) {
    kept(session).damage.borrow_mut().forget();
    kept(session).shown.set(false);
}

impl ScreencopyHandler for State {
    fn screencopy_frame(&mut self, screencopy: Screencopy) {
        // Dropping it fails the frame.
        if screencopy.wl_client().is_some_and(|c| screencopy_stopped(&c)) {
            return;
        }
        let key = wlr_key(&screencopy);
        let was_live = crate::captureborder::wlr_live(self, &key);
        let client = screencopy.wl_client();
        if let Some(waits) = fill_wlr(self, screencopy) {
            let output = waits.info.output.clone();
            self.captures.waiting.push(Waiting::Wlr(waits));
            // Only the request asks: a retry that asked again would ask after every frame.
            wait_on(self, &output);
        }
        crate::captureborder::wlr_frame(self, key.clone());
        // A recording already bordered and lighting the dot changes neither with its frames.
        if was_live && crate::captureborder::wlr_live(self, &key) {
            return;
        }
        crate::privacy::frame_taken(self, client.as_ref(), false);
        crate::captureborder::refresh(self);
        crate::privacy::captures_changed(self);
    }

    fn screencopy_gone(&mut self, frame: &ZwlrScreencopyFrameV1) {
        (self.captures.waiting).retain(|w| !matches!(w, Waiting::Wlr(s) if s.is(frame)));
    }
}

impl ImageCaptureSourceHandler for State {}

impl OutputCaptureSourceHandler for State {
    fn output_capture_source_state(&mut self) -> &mut OutputCaptureSourceState {
        &mut self.output_capture_source_state
    }

    fn output_source_created(&mut self, source: ImageCaptureSource, output: &Output) {
        source.user_data().insert_if_missing(|| output.downgrade());
    }
}

impl ToplevelCaptureSourceHandler for State {
    fn toplevel_capture_source_state(&mut self) -> &mut ToplevelCaptureSourceState {
        &mut self.toplevels.capture
    }

    /// A source for a handle no longer listed stays untagged, so its sessions stop at once.
    fn toplevel_source_created(
        &mut self,
        source: ImageCaptureSource,
        toplevel: ForeignToplevelHandle,
    ) {
        if let Some(w) = self.toplevels.window_of(&toplevel) {
            source.user_data().insert_if_missing(|| w);
        }
    }
}

impl ImageCopyCaptureHandler for State {
    fn image_copy_capture_state(&mut self) -> &mut ImageCopyCaptureState {
        &mut self.image_copy_capture_state
    }

    fn capture_constraints(&mut self, source: &ImageCaptureSource) -> Option<BufferConstraints> {
        let size = match shown(source)? {
            Shown::Output(o) => reprisescene::shown_size(&o),
            Shown::Window(w) => window_size(self, w, framed(source))?,
        };
        Some(constraints(self, size))
    }

    fn new_session(&mut self, session: Session) {
        let shows = shown(&session.source());
        let is_app_cast = is_app_cast(&session);
        kept(&session).app_cast.set(is_app_cast);
        self.captures.sessions.push(session);
        if is_app_cast {
            crate::privacy::captures_changed(self);
            crate::captureborder::refresh(self);
        }
        self.sync_grey_text();
        if let Some(Shown::Window(w)) = shows {
            if self.mark_suspended(w) {
                self.send_configure(w);
            }
            // One that starts under a lock is bared by the unlock.
            locks_changed(self);
        }
    }

    fn cursor_capture_constraints(
        &mut self,
        source: &ImageCaptureSource,
        _pointer: &WlPointer,
    ) -> Option<BufferConstraints> {
        // A window's capture carries no pointer.
        let Shown::Output(output) = shown(source)? else {
            return None;
        };
        let side = cursor_side(&output);
        Some(BufferConstraints {
            size: (side, side).into(),
            shm: vec![wl_shm::Format::Argb8888],
            dma: None,
        })
    }

    fn new_cursor_session(&mut self, session: CursorSession) {
        self.captures.cursor_sessions.push(session);
        pointer_moved(self);
    }

    fn cursor_frame(&mut self, session: &CursorSessionRef, frame: Frame) {
        fill_cursor(self, session, frame);
    }

    fn cursor_session_destroyed(&mut self, session: CursorSessionRef) {
        self.captures.cursor_sessions.retain(|s| *s != session);
        self.image_copy_capture_state.cleanup();
    }

    fn frame(&mut self, session: &SessionRef, frame: Frame) {
        let frames = &kept(session).frames;
        frames.set(frames.get().saturating_add(1));
        if frames.get() == 2 {
            crate::privacy::captures_changed(self);
            crate::captureborder::refresh(self);
        }
        let shows = shown(&session.source());
        let window = matches!(shows, Some(Shown::Window(_)));
        let taken = shows.is_some();
        let changed = !kept(session).shown.get();
        match shows {
            None => frame.fail(CaptureFailureReason::Stopped),
            Some(Shown::Output(o)) if changed => fill_ext(self, &o, session, frame),
            // A framed source is for single frames, which render at once with no wait for a commit,
            // or for a recording, where [`fill_recorded`] tells whether anything changed.
            Some(Shown::Window(w)) if changed || framed(&session.source()) => {
                fill_window(self, w, session, frame)
            }
            Some(on) => {
                let new = is_new(session, &frame);
                self.captures.waiting.push(Waiting::Ext { session: session.clone(), frame });
                match &on {
                    Shown::Output(o) => wait_on(self, o),
                    Shown::Window(w) => self.wake_window(*w),
                }
                if new {
                    fill_new_soon(self, session, on);
                }
            }
        }
        // An ongoing session already lights the sharing dot; only its first frame is a still.
        if taken && !ongoing(session) {
            crate::privacy::frame_taken(self, session.client().as_ref(), window);
        }
    }

    fn frame_aborted(&mut self, frame: FrameRef) {
        // A client that withdraws a frame waiting for a change wants the picture as it is now.
        let mut withdrawn = None;
        self.captures.waiting.retain(|w| match w {
            Waiting::Ext { frame: f, session } if *f == frame => {
                withdrawn = Some(session.clone());
                false
            }
            _ => true,
        });
        if let Some(session) = withdrawn {
            kept(&session).shown.set(false);
        }
        let drawing = &mut self.captures.drawing;
        if let Some(i) = drawing.iter().position(|(f, _)| *f == frame) {
            let (_, session) = drawing.swap_remove(i);
            unseen(&session);
        }
    }

    fn session_destroyed(&mut self, session: SessionRef) {
        let shows = shown(&session.source());
        self.captures.sessions.retain(|s| *s != session);
        self.captures.effects.retain(|(s, _)| *s != session);
        // smithay keeps every session, with what its user data holds, until told to let go.
        self.image_copy_capture_state.cleanup();
        crate::privacy::captures_changed(self);
        self.captures
            .waiting
            .retain(|w| !matches!(w, Waiting::Ext { session: s, .. } if *s == session));
        crate::captureborder::refresh(self);
        self.sync_grey_text();
        if let Some(Shown::Window(w)) = shows
            && self.mark_suspended(w)
        {
            self.send_configure(w);
        }
    }
}

fn dmabuf_formats(renderer: &GlesRenderer) -> Vec<(Fourcc, Vec<Modifier>)> {
    let mut out: Vec<(Fourcc, Vec<Modifier>)> = Vec::new();
    for f in renderer.egl_context().dmabuf_render_formats().iter() {
        match out.iter_mut().find(|(code, _)| *code == f.code) {
            Some((_, mods)) => mods.push(f.modifier),
            None => out.push((f.code, vec![f.modifier])),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use smithay::{
        backend::renderer::{
            Bind, Color32F, ExportMem, Offscreen,
            element::{Element, Id, Kind, solid::SolidColorRenderElement},
            gles::GlesTexture,
        },
        utils::{Buffer, Physical, Point, Rectangle, Scale, Size, Transform},
    };

    use std::cell::RefCell;
    use std::rc::Rc;

    use super::{Instant, Kept, SessionDamage, View, expire};
    use crate::harness::{CaptureClient, ExtSession, Harness, Presented, descriptors_of};
    use crate::render::{OutputElement, Parts, output_elements};
    use smithay::backend::renderer::{Frame, Renderer};

    impl Kept for u32 {
        fn alive(&self) -> bool {
            true
        }
    }

    type Rects = Vec<Rectangle<i32, Physical>>;

    fn hd() -> View {
        (Size::new(1280, 720), 1.0, Transform::Normal)
    }
    const CLEAR: Color32F = Color32F::new(0.0, 0.0, 0.0, 1.0);

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Physical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    fn whole(w: i32, h: i32) -> Rects {
        vec![rect(0, 0, w, h)]
    }

    fn solid(id: &Id, (x, y, w, h): (i32, i32, i32, i32)) -> SolidColorRenderElement {
        SolidColorRenderElement::new(
            id.clone(),
            rect(x, y, w, h),
            0,
            [1.0, 0.0, 0.0, 1.0],
            Kind::Unspecified,
        )
    }

    fn covers(damage: &[Rectangle<i32, Physical>], r: Rectangle<i32, Physical>) -> bool {
        Rectangle::subtract_rects_many([r], damage.iter().copied()).is_empty()
    }

    /// Each pixel counted once.
    fn area(damage: &[Rectangle<i32, Physical>]) -> i32 {
        let mut seen: Rects = Vec::new();
        let mut n = 0;
        for r in damage {
            for part in Rectangle::subtract_rects_many([*r], seen.iter().copied()) {
                n += part.size.w * part.size.h;
            }
            seen.push(*r);
        }
        n
    }

    fn physical(r: crate::raster::Rect) -> Rectangle<i32, Physical> {
        rect(r.x, r.y, r.width, r.height)
    }

    /// What the frame reports and what it draws.
    fn frame(
        d: &mut SessionDamage<u32>,
        view: View,
        buffer: u32,
        elements: &[SolidColorRenderElement],
    ) -> (Rects, Rects) {
        let changed = d.changed(view, CLEAR, elements);
        (changed, d.take(view, &buffer, &[]))
    }

    #[test]
    fn a_second_frame_into_the_same_buffer_after_a_small_change_draws_and_reports_only_it() {
        let (a, b) = (Id::new(), Id::new());
        let mut d = SessionDamage::<u32>::default();
        let still = solid(&a, (500, 300, 200, 100));
        frame(&mut d, hd(), 1, &[solid(&b, (10, 10, 2, 16)), still.clone()]);
        let (changed, drawn) = frame(&mut d, hd(), 1, &[solid(&b, (12, 10, 2, 16)), still]);
        assert!(
            covers(&changed, rect(10, 10, 4, 16)),
            "the caret's old and new place: {changed:?}"
        );
        assert!(area(&changed) <= 4 * 16, "and nothing else: {changed:?}");
        assert_eq!(area(&drawn), area(&changed), "the frame draws what it reports: {drawn:?}");
        assert!(covers(&changed, rect(12, 10, 2, 16)) && covers(&drawn, rect(10, 10, 4, 16)));
    }

    #[test]
    fn a_buffer_reused_after_other_frames_draws_the_union_of_their_changes() {
        let id = Id::new();
        let caret = |x| [solid(&id, (x, 10, 2, 16))];
        let mut d = SessionDamage::<u32>::default();
        for buffer in [1, 2, 3] {
            frame(&mut d, hd(), buffer, &caret(0));
        }
        let (changed, drawn) = frame(&mut d, hd(), 1, &caret(100));
        assert_eq!(area(&changed), 2 * 2 * 16, "one move");
        assert_eq!(area(&drawn), area(&changed), "buffer 1 missed nothing else: {drawn:?}");
        frame(&mut d, hd(), 2, &caret(200));
        frame(&mut d, hd(), 3, &caret(300));
        let (changed, drawn) = frame(&mut d, hd(), 1, &caret(300));
        assert_eq!(changed, Rects::new(), "nothing moved since the last frame");
        for x in [100, 200] {
            assert!(covers(&drawn, rect(x, 10, 2, 16)), "the caret left {x}: {drawn:?}");
        }
        assert!(covers(&drawn, rect(300, 10, 2, 16)), "and reached 300: {drawn:?}");
        assert_eq!(area(&drawn), 3 * 2 * 16, "the two frames into buffers 2 and 3, no more");
    }

    #[test]
    fn a_buffer_not_seen_is_drawn_whole() {
        let id = Id::new();
        let mut d = SessionDamage::<u32>::default();
        let first = frame(&mut d, hd(), 1, &[solid(&id, (10, 10, 20, 20))]);
        assert_eq!(first, (whole(1280, 720), whole(1280, 720)), "the first frame changed it all");
        let (changed, drawn) = frame(&mut d, hd(), 2, &[solid(&id, (10, 10, 20, 20))]);
        assert_eq!(changed, Rects::new(), "nothing changed");
        assert_eq!(drawn, whole(1280, 720));
    }

    #[test]
    fn a_new_size_scale_or_transform_draws_every_buffer_whole() {
        let id = Id::new();
        let at = |d: &mut SessionDamage<u32>, view: View, buffer| {
            frame(d, view, buffer, &[solid(&id, (10, 10, 20, 20))])
        };
        let fhd = (Size::new(1920, 1080), 1.0, Transform::Normal);
        let scaled = (Size::new(1920, 1080), 2.0, Transform::Normal);
        let turned = (Size::new(1920, 1080), 2.0, Transform::_90);
        let mut d = SessionDamage::<u32>::default();
        at(&mut d, hd(), 1);
        at(&mut d, hd(), 2);
        for (view, what, w, h) in [
            (fhd, "a new size", 1920, 1080),
            (scaled, "a new scale", 1920, 1080),
            (turned, "a new transform, in output pixels", 1080, 1920),
        ] {
            for buffer in [1, 2] {
                let (changed, drawn) = at(&mut d, view, buffer);
                if buffer == 1 {
                    assert_eq!(changed, whole(w, h), "{what} reports it all");
                }
                assert_eq!(drawn, whole(w, h), "{what} draws buffer {buffer} whole");
            }
        }
        at(&mut d, fhd, 1);
        at(&mut d, hd(), 1);
        assert_eq!(at(&mut d, hd(), 2).1, whole(1280, 720), "and no larger than it is");
    }

    #[test]
    fn a_frame_that_never_reached_the_client_leaves_every_buffer_drawn_whole() {
        let id = Id::new();
        let mut d = SessionDamage::<u32>::default();
        frame(&mut d, hd(), 1, &[solid(&id, (10, 10, 20, 20))]);
        frame(&mut d, hd(), 2, &[solid(&id, (10, 10, 20, 20))]);
        d.forget();
        for buffer in [1, 2] {
            let (_, drawn) = frame(&mut d, hd(), buffer, &[solid(&id, (10, 10, 20, 20))]);
            assert_eq!(drawn, whole(1280, 720), "buffer {buffer} is drawn whole");
        }
    }

    #[test]
    fn what_the_client_says_it_damaged_is_drawn_too() {
        let id = Id::new();
        let mut d = SessionDamage::<u32>::default();
        frame(&mut d, hd(), 1, &[solid(&id, (10, 10, 20, 20))]);
        d.changed(hd(), CLEAR, &[solid(&id, (10, 10, 20, 20))]);
        let asked = Rectangle::<i32, Buffer>::new((600, 400).into(), (8, 8).into());
        let drawn = d.take(hd(), &1, &[asked]);
        assert_eq!(drawn, vec![rect(600, 400, 8, 8)], "the client's rectangle");
    }

    #[test]
    fn a_buffer_keeps_at_most_sixteen_rectangles_then_their_bounds() {
        let id = Id::new();
        let mut d = SessionDamage::<u32>::default();
        frame(&mut d, hd(), 1, &[solid(&id, (0, 0, 2, 2))]);
        frame(&mut d, hd(), 2, &[solid(&id, (0, 0, 2, 2))]);
        for i in 1..=20 {
            frame(&mut d, hd(), 2, &[solid(&id, (i * 10, i * 10, 2, 2))]);
        }
        let (_, drawn) = frame(&mut d, hd(), 1, &[solid(&id, (200, 200, 2, 2))]);
        assert!(drawn.len() <= 16, "{} rectangles", drawn.len());
        assert!(covers(&drawn, rect(0, 0, 2, 2)) && covers(&drawn, rect(200, 200, 2, 2)));
    }

    fn capture_elements(
        renderer: &mut smithay::backend::renderer::gles::GlesRenderer,
        h: &mut Harness,
        output: &smithay::output::Output,
        pointer: Option<Point<f64, smithay::utils::Logical>>,
    ) -> Vec<OutputElement> {
        let s = &mut h.state;
        let parts = Parts {
            scene: &s.scene,
            cursor: &s.cursor,
            cursors: &mut s.cursors,
            pointer: pointer.unwrap_or_default(),
            scanout: false,
            marks: &[],
        };
        output_elements(renderer, parts, output, Point::default(), pointer.is_some())
    }

    #[test]
    fn moving_a_window_damages_only_its_old_and_new_place() {
        let mut renderer = reprisefx::headless::renderer();
        let mut h = Harness::new();
        let output = h.output("TEST-1", 1280, 720);
        let (_c, t) = h.client("test.app", 200, 100);
        h.state.move_to(t.id, 100, 100);
        h.dispatch();
        let mut d = SessionDamage::<u32>::default();
        let before = h.state.win(t.id).unwrap().frame_rect();
        let elements = capture_elements(&mut renderer, &mut h, &output, None);
        d.changed(hd(), CLEAR, &elements);
        h.state.move_to(t.id, 400, 300);
        h.dispatch();
        let after = h.state.win(t.id).unwrap().frame_rect();
        let elements = capture_elements(&mut renderer, &mut h, &output, None);
        let damage = d.changed(hd(), CLEAR, &elements);
        assert!(covers(&damage, physical(before)), "the old place {before:?}: {damage:?}");
        assert!(covers(&damage, physical(after)), "the new place {after:?}: {damage:?}");
        assert!(
            !damage.iter().any(|r| r.overlaps(rect(0, 0, 50, 50))),
            "(0,0)-(50,50) is untouched: {damage:?}"
        );
    }

    #[test]
    fn a_menu_the_compositor_opens_is_damage() {
        let mut renderer = reprisefx::headless::renderer();
        let mut h = Harness::new();
        let output = h.output("TEST-1", 1280, 720);
        h.dispatch();
        let mut d = SessionDamage::<u32>::default();
        let elements = capture_elements(&mut renderer, &mut h, &output, None);
        d.changed(hd(), CLEAR, &elements);
        let bar = h.state.bars[0].tree;
        h.state.toggle_start(bar);
        h.state.menu_open_step(std::time::Instant::now() + std::time::Duration::from_secs(5));
        h.dispatch();
        let m = h.state.menus.last().expect("the start menu is open");
        let menu = rect(m.x, m.y, m.layout.width, m.layout.height);
        let elements = capture_elements(&mut renderer, &mut h, &output, None);
        let damage = d.changed(hd(), CLEAR, &elements);
        assert!(covers(&damage, menu), "the menu at {menu:?}: {damage:?}");
    }

    #[test]
    fn a_pointer_drawn_in_damages_where_it_was_and_where_it_is() {
        let mut renderer = reprisefx::headless::renderer();
        let mut h = Harness::new();
        let output = h.output("TEST-1", 1280, 720);
        h.dispatch();
        let mut d = SessionDamage::<u32>::default();
        let at = |x, y| Some(Point::from((x, y)));
        let elements = capture_elements(&mut renderer, &mut h, &output, at(300.0, 300.0));
        d.changed(hd(), CLEAR, &elements);
        let elements = capture_elements(&mut renderer, &mut h, &output, at(900.0, 500.0));
        let damage = d.changed(hd(), CLEAR, &elements);
        assert!(!damage.is_empty(), "the pointer moved");
        for p in [(300, 300), (900, 500)] {
            assert!(damage.iter().any(|r| r.contains(p)), "the pointer's place {p:?}: {damage:?}");
        }
        assert!(area(&damage) < 2 * 128 * 128, "and little else: {damage:?}");
    }

    fn filled(
        renderer: &mut smithay::backend::renderer::gles::GlesRenderer,
        (w, h): (i32, i32),
        colour: Color32F,
    ) -> GlesTexture {
        let mut texture: GlesTexture = renderer
            .create_buffer(smithay::backend::allocator::Fourcc::Abgr8888, (w, h).into())
            .expect("a texture");
        let mut fb = renderer.bind(&mut texture).expect("bound");
        let mut frame =
            renderer.render(&mut fb, (w, h).into(), Transform::Normal).expect("a frame");
        frame.clear(colour, &[rect(0, 0, w, h)]).expect("cleared");
        let _ = frame.finish().expect("finished");
        drop(fb);
        texture
    }

    fn pixels(
        renderer: &mut smithay::backend::renderer::gles::GlesRenderer,
        texture: &mut GlesTexture,
        (w, h): (i32, i32),
    ) -> Vec<u8> {
        let fb = renderer.bind(texture).expect("bound");
        let mapping = renderer
            .copy_framebuffer(
                &fb,
                Rectangle::from_size((w, h).into()),
                smithay::backend::allocator::Fourcc::Abgr8888,
            )
            .expect("read");
        drop(fb);
        renderer.map_texture(&mapping).expect("mapped").to_vec()
    }

    #[test]
    fn a_frame_draws_only_its_region_and_leaves_the_rest_of_the_buffer() {
        let mut renderer = reprisefx::headless::renderer();
        let size = (64, 48);
        let view: View = (Size::new(64, 48), 1.0, Transform::Normal);
        let stale = Color32F::new(0.0, 0.0, 1.0, 1.0);
        let mut texture = filled(&mut renderer, size, stale);
        let id = Id::new();
        let elements = [OutputElement::Border(solid(&id, (0, 0, 64, 48)))];
        let region = [rect(8, 8, 4, 4)];
        let mut fb = renderer.bind(&mut texture).expect("bound");
        let mut effects = Default::default();
        let _ =
            super::paint(&mut renderer, &mut fb, view, (&elements, CLEAR), &region, &mut effects)
                .expect("drawn");
        drop(fb);
        let px = pixels(&mut renderer, &mut texture, size);
        let at = |x: usize, y: usize| px[(y * 64 + x) * 4..][..3].to_vec();
        assert_eq!(at(9, 9), [255, 0, 0], "inside the region the frame is drawn");
        for (x, y) in [(0, 0), (7, 9), (12, 9), (9, 12), (63, 47)] {
            assert_eq!(at(x, y), [0, 0, 255], "({x},{y}) keeps what the buffer held");
        }
    }

    #[test]
    fn overlapping_parts_of_the_region_blend_a_translucent_element_once() {
        let mut renderer = reprisefx::headless::renderer();
        let size = (32, 32);
        let view: View = (Size::new(32, 32), 1.0, Transform::Normal);
        let mut texture = filled(&mut renderer, size, CLEAR);
        let id = Id::new();
        let half = SolidColorRenderElement::new(
            id,
            rect(0, 0, 32, 32),
            0,
            [0.5, 0.0, 0.0, 0.5],
            Kind::Unspecified,
        );
        let elements = [OutputElement::Border(half)];
        let region = [rect(0, 0, 16, 16), rect(8, 8, 16, 16), rect(8, 8, 4, 4)];
        let mut fb = renderer.bind(&mut texture).expect("bound");
        let mut effects = Default::default();
        let _ =
            super::paint(&mut renderer, &mut fb, view, (&elements, CLEAR), &region, &mut effects)
                .expect("drawn");
        drop(fb);
        let px = pixels(&mut renderer, &mut texture, size);
        let at = |x: usize, y: usize| px[(y * 32 + x) * 4..][..3].to_vec();
        assert_eq!(at(10, 10), at(2, 2), "where the parts overlap, as where one lies");
        assert_eq!(at(20, 20), at(2, 2));
    }

    #[test]
    fn an_shm_buffer_takes_only_the_drawn_region() {
        let size = Size::new(4, 3);
        let picture: Vec<u8> = (0..4 * 3 * 4).map(|i| i as u8 + 1).collect();
        let stride = 4 * 4 + 8;
        let mut out = vec![0u8; stride * 3];
        let region = [Rectangle::<i32, Buffer>::new((1, 1).into(), (2, 5).into())];
        // SAFETY: `out` holds 3 rows `stride` apart, each wider than the picture's.
        unsafe {
            super::copy_rects((&picture[4 * 4..], 1), out.as_mut_ptr(), stride, size, &region)
        };
        for y in 0..3 {
            for x in 0..4 {
                let got = &out[y * stride + x * 4..][..4];
                let want: &[u8] = if (1..3).contains(&x) && y >= 1 {
                    &picture[(y * 4 + x) * 4..][..4]
                } else {
                    &[0; 4]
                };
                assert_eq!(got, want, "pixel ({x},{y})");
            }
        }
        assert!(out[16..stride].iter().all(|&b| b == 0), "the stride's padding is left");
    }

    #[test]
    fn only_the_rows_the_drawn_region_reaches_are_read_back() {
        let size = Size::new(1280, 720);
        let r = |x, y, w, h| Rectangle::<i32, Buffer>::new((x, y).into(), (w, h).into());
        assert_eq!(super::rows_of(&[r(10, 100, 2, 16)], size), 100..116);
        assert_eq!(super::rows_of(&[r(10, 100, 2, 16), r(500, 40, 9, 9)], size), 40..116);
        assert_eq!(super::rows_of(&[r(0, 700, 5, 50)], size), 700..720, "cut at the bottom");
        assert!(super::rows_of(&[], size).is_empty());
    }

    #[test]
    fn a_frame_destroyed_while_drawn_leaves_the_next_whole_and_filled_at_once() {
        let mut h = drawing();
        h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let mut s = client.ext_session(&mut h);
        client.ext_frame(&mut h, &mut s);
        land(&mut h);
        client.ext_frame(&mut h, &mut s);
        let Some(super::Waiting::Ext { frame, session }) = h.state.captures.waiting.first() else {
            panic!("the frame waits for the output");
        };
        let drawn = (super::FrameRef::clone(frame), session.clone());
        h.state.captures.waiting.clear();
        h.state.captures.drawing.push(drawn);
        client.ext_frame(&mut h, &mut s);
        assert!(
            h.state.captures.waiting.is_empty(),
            "the client never got the picture drawn, so the next frame does not wait for a change"
        );
        land(&mut h);
        client.roundtrip(&mut h);
        assert_eq!(client.ext_ready(&s), Some(&[(0, 0, 64, 48)][..]));
    }

    #[test]
    fn a_copy_with_damage_into_a_buffer_without_the_latest_picture_does_not_wait() {
        let mut h = Harness::new();
        h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let _first = client.wlr_copy_with_damage(&mut h);
        let _second = client.wlr_copy_with_damage(&mut h);
        assert!(
            h.state.captures.waiting.is_empty(),
            "a buffer that never held a frame is filled at once"
        );
    }

    #[test]
    fn a_buffer_a_window_or_pointer_capture_fills_is_whole_back_in_an_output_session() {
        let mut h = drawing();
        h.output("TEST-1", 64, 64);
        let mut c = h.connect();
        // It draws 64x64 at least, whatever fit of the work area it is asked.
        let t = h.map_toplevel_after(&mut c, "test.app", 64, 64, |_, c, t| {
            c.side.shells[t.shell].floor = (64, 64);
        });
        let size = super::window_size(&h.state, t.id, false).expect("mapped");
        assert_eq!((size.w, size.h), (64, 64), "a window the output's size");
        let mut client = h.connect_capture((64, 64));
        let mut output = client.ext_session(&mut h);
        let session = h.state.captures.sessions[0].as_ref();
        let held = || super::kept(&session).damage.borrow().buffers.len();
        let mut others = [client.window_session(&mut h), client.cursor_session(&mut h)];
        for (other, what) in others.iter_mut().zip(["window", "pointer"]) {
            let (buffer, _) = client.argb_buffer();
            super::kept(&session).shown.set(false);
            client.ext_frame_into(&mut h, &mut output, &buffer);
            land(&mut h);
            assert_eq!(held(), 1, "the output session's picture is in the buffer");
            client.ext_frame_into(&mut h, other, &buffer);
            assert_eq!(held(), 0, "a {what} capture into it draws over that picture");
        }
    }

    #[test]
    fn a_capture_client_that_goes_leaves_none_of_its_buffers_held() {
        let mut h = drawing();
        h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let mut s = client.ext_session(&mut h);
        let session = h.state.captures.sessions[0].as_ref();
        let buffer = client.buffer();
        client.ext_frame_into(&mut h, &mut s, &buffer);
        land(&mut h);
        assert_eq!(super::kept(&session).damage.borrow().buffers.len(), 1);
        buffer.destroy();
        client.roundtrip(&mut h);
        assert!(super::kept(&session).damage.borrow().buffers.is_empty());
        client.ext_end(&mut h, s);
        assert!(
            h.state.image_copy_capture_state.sessions().is_empty(),
            "a destroyed session is let go, with all it keeps"
        );
    }

    #[test]
    fn only_the_ext_sessions_copied_last_keep_their_glass_caches() {
        let mut h = Harness::new();
        h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let mut sessions: Vec<_> =
            (0..=super::CACHED_SESSIONS).map(|_| client.ext_session(&mut h)).collect();
        for s in &mut sessions {
            client.ext_frame(&mut h, s);
        }
        let refs: Vec<super::SessionRef> =
            (h.state.captures.sessions.iter()).map(|s| s.as_ref()).collect();
        let cached = |h: &Harness| -> Vec<usize> {
            (h.state.captures.effects.iter())
                .map(|(s, _)| refs.iter().position(|r| r == s).expect("a session"))
                .collect()
        };
        assert_eq!(cached(&h), [1, 2, 3, 4], "0 copied least lately");
        client.ext_frame(&mut h, &mut sessions[0]);
        assert_eq!(cached(&h), [2, 3, 4, 0], "0 copied again, 1 the least lately");
        let three = sessions.remove(3);
        client.ext_end(&mut h, three);
        assert_eq!(cached(&h), [2, 4, 0]);
    }

    fn drawing() -> Harness {
        let renderer = reprisefx::headless::renderer();
        let mut h = Harness::new();
        h.state.captures.renderer = Some(renderer);
        h
    }

    #[test]
    fn an_shm_copy_comes_ready_read_behind_its_render_or_after_it() {
        const UNWRITTEN: u32 = 0xdead_beef;
        let mut pictures = Vec::new();
        for after in [false, true] {
            let mut h = drawing();
            let renderer = h.state.captures.renderer.as_mut().expect("drawing");
            crate::readback::set_after_render(renderer, after);
            assert_eq!(
                crate::readback::after_render(renderer),
                after,
                "the read is forced {after}"
            );
            h.output("TEST-1", 64, 48);
            let mut client = h.connect_capture((64, 48));
            let (buffer, memory) = client.filled_buffer(UNWRITTEN);
            let copy = client.wlr_copy_with_damage_into(&mut h, &buffer);
            land(&mut h);
            client.roundtrip(&mut h);
            assert!(client.wlr_ready(&copy).is_some(), "read after the render: {after}");
            let picture = crate::harness::CaptureClient::pixels(&memory);
            assert!(
                !picture.contains(&UNWRITTEN),
                "read after the render {after}: every pixel copied"
            );
            let c = h.state.config.theme.colors.background;
            let desktop = 0xff00_0000 | u32::from_be_bytes([0, c.r, c.g, c.b]);
            assert_eq!(
                picture[..64],
                [desktop; 64],
                "read after the render {after}: the top row is the desktop's colour"
            );
            let renderer = h.state.captures.renderer.as_ref().expect("drawing");
            assert_eq!(
                crate::gpufence::held(renderer),
                1 + usize::from(after),
                "read after the render {after}: a fence for the render, one more for the read after it"
            );
            pictures.push(picture);
        }
        assert_eq!(pictures[0], pictures[1], "both ways copy the same picture");
    }

    #[test]
    fn a_screenshots_memory_is_given_back_once_its_buffers_expire_but_not_under_a_share() {
        let later = || Instant::now() + crate::readback::IDLE;
        let mut h = drawing();
        h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let mut session = client.ext_session(&mut h);
        client.ext_frame(&mut h, &mut session);
        land(&mut h);
        assert!(expire(&mut h.state, Instant::now()).is_some(), "still kept");
        assert!(h.state.freeing.is_none());
        crate::backend::take_asked_outputs();
        assert_eq!(expire(&mut h.state, later()), None);
        assert!(h.state.freeing.is_some(), "a single frame is a screenshot");
        assert!(crate::backend::take_asked_outputs().is_empty(), "no output draws for it");

        h.state.keep_textures();
        client.ext_frame(&mut h, &mut session);
        land(&mut h);
        assert_eq!(expire(&mut h.state, later()), None);
        assert!(h.state.freeing.is_none(), "a second frame is a share");
    }

    #[test]
    fn a_waiting_copy_with_damage_retried_with_nothing_new_asks_for_no_frame() {
        let mut h = drawing();
        let output = h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let buffer = client.buffer();
        let first = client.wlr_copy_with_damage_into(&mut h, &buffer);
        land(&mut h);
        client.roundtrip(&mut h);
        assert!(client.wlr_ready(&first).is_some());
        let _second = client.wlr_copy_with_damage_into(&mut h, &buffer);
        assert_eq!(
            h.state.captures.waiting.len(),
            1,
            "a copy into the buffer holding the latest picture waits"
        );
        // The copy that waits borders the recording, which asks for a frame of its own.
        let asks = crate::backend::take_asks();
        assert!(asks.iter().all(|(_, a)| *a == crate::backend::Ask::Scene), "{asks:?}");
        super::output_drawn(&mut h.state, &output, super::Drew::Scene);
        assert_eq!(h.state.captures.waiting.len(), 1, "nothing changed: it waits on");
        assert_eq!(
            crate::backend::take_asks(),
            [],
            "and asks for no frame, which would retry it again"
        );
    }

    fn land(h: &mut Harness) {
        h.until("the captures drawn land", |s| {
            s.captures.drawing.is_empty()
                && (s.captures.wlr_streams.iter()).all(|(_, d)| d.borrow().in_flight.is_empty())
        });
    }

    #[test]
    fn a_frame_only_the_pointer_changed_fills_only_captures_that_draw_the_pointer() {
        let mut h = drawing();
        let output = h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let mut bare = client.ext_session(&mut h);
        let mut with = client.ext_session_with_pointer(&mut h);
        for s in [&mut bare, &mut with] {
            client.ext_frame(&mut h, s);
        }
        land(&mut h);
        for s in [&mut bare, &mut with] {
            client.ext_frame(&mut h, s);
        }
        assert_eq!(h.state.captures.waiting.len(), 2, "both second frames wait for a change");
        let bare_session = h.state.captures.sessions[0].as_ref();
        super::output_drawn(&mut h.state, &output, super::Drew::Pointer);
        let waiting: Vec<bool> = (h.state.captures.waiting.iter())
            .map(|w| matches!(w, super::Waiting::Ext { session, .. } if *session == bare_session))
            .collect();
        assert_eq!(waiting, [true], "the capture without the pointer has nothing new and waits on");
        assert!(super::kept(&bare_session).shown.get());
        super::output_drawn(&mut h.state, &output, super::Drew::Scene);
        assert!(h.state.captures.waiting.is_empty(), "a frame anything else asked for fills it");
    }

    #[test]
    fn an_empty_frame_fills_the_captures_waiting_on_its_monitor_and_a_lost_one_leaves_them_waiting()
    {
        // A change outside a zoomed monitor's view draws an empty frame; a capture shows it all.
        use super::{Drew, Ended, frame_ended};
        let mut h = drawing();
        let output = h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let mut s = client.ext_session(&mut h);
        client.ext_frame(&mut h, &mut s);
        land(&mut h);
        client.ext_frame(&mut h, &mut s);
        assert_eq!(h.state.captures.waiting.len(), 1);
        let (_c, _) = h.client("test.app", 20, 20);
        frame_ended(&mut h.state, &output, Ended::Lost);
        assert_eq!(h.state.captures.waiting.len(), 1);
        frame_ended(&mut h.state, &output, Ended::Empty(Drew::Scene));
        assert!(
            h.state.captures.waiting.is_empty(),
            "an empty scene frame fills it with the window"
        );
    }

    #[test]
    fn a_frame_with_nothing_new_for_its_buffer_waits_for_a_change() {
        let mut h = drawing();
        let output = h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let mut s = client.ext_session(&mut h);
        let buffer = client.buffer();
        client.ext_frame_into(&mut h, &mut s, &buffer);
        land(&mut h);
        client.ext_frame_clean_into(&mut h, &mut s, &buffer);
        super::output_drawn(&mut h.state, &output, super::Drew::Scene);
        assert_eq!(
            h.state.captures.waiting.len(),
            1,
            "the output drew nothing the capture shows, and its buffer holds the latest picture"
        );
        assert!(h.state.captures.drawing.is_empty());
        let (_c, _) = h.client("test.app", 20, 20);
        super::output_drawn(&mut h.state, &output, super::Drew::Scene);
        assert!(h.state.captures.waiting.is_empty(), "a change it shows fills it");
    }

    #[test]
    fn a_tick_only_the_pointer_asked_for_shows_a_virtual_screens_captures_nothing_new() {
        let mut h = drawing();
        let o = remote_screen(&mut h);
        let mut client = h.connect_capture((64, 48));
        let mut s = client.ext_session(&mut h);
        client.ext_frame(&mut h, &mut s);
        let session = h.state.captures.sessions[0].as_ref();
        assert!(super::kept(&session).shown.get(), "the first frame is filled");
        crate::virtualout::ask(&mut h.state, &o, crate::backend::Ask::Pointer);
        h.run_for(100);
        assert!(
            super::kept(&session).shown.get(),
            "the pointer is not in the capture: its next frame waits for a change"
        );
        crate::virtualout::ask(&mut h.state, &o, crate::backend::Ask::Scene);
        h.run_for(100);
        assert!(!super::kept(&session).shown.get(), "a change fills it at once");
    }

    #[test]
    fn a_scene_edit_that_asked_no_frame_shows_on_a_virtual_screens_next_pointer_tick() {
        let mut h = drawing();
        let o = remote_screen(&mut h);
        let mut client = h.connect_capture((64, 48));
        let mut s = client.ext_session(&mut h);
        client.ext_frame(&mut h, &mut s);
        let session = h.state.captures.sessions[0].as_ref();
        assert!(super::kept(&session).shown.get(), "the first frame is filled");
        let root = h.state.scene.root();
        h.state.scene.rect_create(root, (4, 4), [1.0, 0.0, 0.0, 1.0]);
        crate::virtualout::ask(&mut h.state, &o, crate::backend::Ask::Pointer);
        h.run_for(100);
        assert!(
            !super::kept(&session).shown.get(),
            "the pointer tick shows the scene edit to captures that leave the pointer out"
        );
    }

    #[test]
    fn a_fifo_commit_a_pointer_tick_lets_through_shows_to_captures_without_the_pointer() {
        use wayland_protocols::wp::fifo::v1::client::{
            wp_fifo_manager_v1::WpFifoManagerV1, wp_fifo_v1::WpFifoV1,
        };
        let mut h = drawing();
        h.state.config.remote_desktop.frame_rate = 1;
        let o = remote_screen(&mut h);
        let (mut c, t) = h.client("fifo", 20, 20);
        let mut client = h.connect_capture((64, 48));
        let mut s = client.ext_session(&mut h);
        for _ in 0..3 {
            crate::virtualout::tick_now(&mut h.state, &o);
            land(&mut h);
            client.ext_frame(&mut h, &mut s);
        }
        assert_eq!(h.state.captures.waiting.len(), 1);
        crate::virtualout::ask(&mut h.state, &o, crate::backend::Ask::Pointer);
        let surface = c.side.shells[t.shell].surface.clone();
        let manager: WpFifoManagerV1 = c.bind("wp_fifo_manager_v1", 1);
        let fifo: WpFifoV1 = manager.get_fifo(&surface, &c.qh(), ());
        fifo.set_barrier();
        surface.commit();
        fifo.wait_barrier();
        h.draw_self(&mut c, t, 0xff00_ff00);
        assert_eq!(
            h.state.captures.waiting.len(),
            1,
            "the window's new colour waits on the barrier"
        );
        crate::virtualout::tick_now(&mut h.state, &o);
        assert!(
            h.state.captures.waiting.is_empty(),
            "the pointer tick whose frame callbacks pass the barrier shows the new colour"
        );
    }

    #[test]
    fn a_virtual_screens_glass_blurs_in_the_first_capture_after_a_change_beneath_it_and_in_no_other()
     {
        const SIZE: (i32, i32) = (640, 480);
        let mut h = Harness::with_toml(
            "[appearance]\ninterface = \"glass\"\n[effects]\nreduce_motion = true\n",
        );
        h.state.captures.renderer = Some(reprisefx::headless::renderer());
        let o = remote_screen_of(&mut h, SIZE);
        let (mut below, lower) = h.client("below", 400, 300);
        let (mut above, upper) = h.client("above", 100, 60);
        h.state.move_to(lower.id, 40, 40);
        h.state.move_to(upper.id, 140, 140);
        let frame = h.state.win(upper.id).unwrap().frame_rect();
        let border = ((frame.y + frame.height / 2) * SIZE.0 + frame.x + 3) as usize;
        let mut client = h.connect_capture(SIZE);
        let mut s = client.ext_session(&mut h);
        let shown = |h: &mut Harness, client: &mut CaptureClient, s: &mut ExtSession| {
            let (buffer, memory) = client.filled_buffer(0);
            client.ext_frame_into(h, s, &buffer);
            crate::virtualout::tick_now(&mut h.state, &o);
            land(h);
            CaptureClient::pixels(&memory)[border] & 0xff
        };
        let [_, first, last] = [1, 2, 3].map(|drawn| {
            // The second frame makes a share of the capture, which the tray shows.
            h.draw_self(&mut above, upper, 0xff12_3450 + drawn);
            (shown(&mut h, &mut client, &mut s), h.state.glass.blur())
        });
        assert_eq!(last, first, "a window drew inside its own frame");

        let mut before = None;
        for (i, since) in ["nothing", "a tick", "a capture that failed"].into_iter().enumerate() {
            let bright = i % 2 == 0;
            h.draw_self(&mut below, lower, if bright { 0xffff_ffff } else { 0xff00_0000 });
            match since {
                "a tick" => crate::virtualout::tick_now(&mut h.state, &o),
                "a capture that failed" => {
                    let renderer = h.state.captures.renderer.take();
                    client.ext_frame(&mut h, &mut s);
                    crate::virtualout::tick_now(&mut h.state, &o);
                    h.state.captures.renderer = renderer;
                }
                _ => {}
            }
            let now = shown(&mut h, &mut client, &mut s);
            if let Some(before) = before.replace(now) {
                let (dark, light) = if bright { (before, now) } else { (now, before) };
                assert!(light > dark + 60, "{now:x} after {before:x}: {since} since the change");
            }
        }
    }

    #[test]
    fn a_waiting_copy_is_let_go_once_its_frame_or_its_client_goes() {
        let mut h = drawing();
        h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let buffer = client.buffer();
        let first = client.wlr_copy_with_damage_into(&mut h, &buffer);
        land(&mut h);
        client.roundtrip(&mut h);
        assert!(client.wlr_ready(&first).is_some());
        for _ in 0..3 {
            let waits = client.wlr_copy_with_damage_into(&mut h, &buffer);
            assert_eq!(h.state.captures.waiting.len(), 1, "a copy waits");
            waits.destroy();
            client.roundtrip(&mut h);
        }
        assert!(h.state.captures.waiting.is_empty());
        let _last = client.wlr_copy_with_damage_into(&mut h, &buffer);
        let Some(super::Waiting::Wlr(s)) = h.state.captures.waiting.first() else {
            panic!("the copy waits");
        };
        let id = s.client().expect("its client");
        h.state.drop_client(id);
        h.dispatch();
        assert!(h.state.captures.waiting.is_empty());
    }

    /// 64x48, its first frames over.
    fn remote_screen(h: &mut Harness) -> smithay::output::Output {
        remote_screen_of(h, (64, 48))
    }

    fn remote_screen_of(h: &mut Harness, size: (i32, i32)) -> smithay::output::Output {
        let spec = crate::virtualout::Spec {
            size,
            refresh: 60_000,
            scale: 1.0,
            transform: Transform::Normal,
            position: (0, 0),
        };
        let kind = crate::virtualout::Kind::Remote;
        let o = crate::virtualout::create(&mut h.state, "REMOTE-1", spec, kind);
        h.state.update_layout();
        h.until("the wallpaper shows", |s| s.wallpaper_ready(&o));
        h.run_for(1100);
        o
    }

    /// The refresh a frame of `t` filled with `argb` reports when `o` ticks now.
    fn refresh_shown(
        h: &mut Harness,
        c: &mut crate::harness::TestClient,
        (t, argb): (crate::harness::Toplevel, u32),
        o: &smithay::output::Output,
    ) -> Option<Presented> {
        let surface = c.side.shells[t.shell].surface.clone();
        let feedback = c.presentation_feedback(&surface);
        h.draw_self(c, t, argb);
        crate::virtualout::tick_now(&mut h.state, o);
        h.roundtrip(c);
        *feedback.lock().unwrap()
    }

    /// Two copies that land at once, as a recorder's do.
    fn record_twice(h: &mut Harness, client: &mut crate::harness::CaptureClient) {
        for _ in 0..2 {
            let copy = client.wlr_copy_with_damage(h);
            land(h);
            client.roundtrip(h);
            assert!(client.wlr_ready(&copy).is_some(), "the copy comes ready");
        }
        assert!(h.state.captures.waiting.is_empty(), "no copy waits");
    }

    const CAPTURED: Option<Presented> = Some(Presented::Shown { refresh_ns: 33_333_333 });
    const UNCAPTURED: Option<Presented> = Some(Presented::Shown { refresh_ns: 1_000_000_000 });

    fn run_past_hold(h: &mut Harness) {
        h.run_for(crate::captureborder::HOLD.as_millis() as u64 + 50);
    }

    #[test]
    fn a_frame_between_a_wlr_recorders_copies_reports_the_capture_rate_until_the_hold_runs_out() {
        let mut h = drawing();
        h.state.config.remote_desktop.frame_rate = 30;
        let o = remote_screen(&mut h);
        let (mut c, t) = h.client("timed", 20, 20);
        let mut client = h.connect_capture((64, 48));
        for attempt in 0.. {
            assert!(attempt < 10, "a tick within the hold of the recorder's copy");
            record_twice(&mut h, &mut client);
            let copied = crate::captureborder::last_recorded(&h.state).expect("a recording");
            let shown = refresh_shown(&mut h, &mut c, (t, 0xff00_8000 + attempt), &o);
            // A stall that outlasts the hold between the copy and the tick proves nothing.
            if copied.elapsed() < crate::captureborder::HOLD {
                assert_eq!(
                    shown, CAPTURED,
                    "a frame before the recorder's next copy shows at 30 frames a second"
                );
                break;
            }
        }
        run_past_hold(&mut h);
        assert_eq!(
            refresh_shown(&mut h, &mut c, (t, 0xff80_0000), &o),
            UNCAPTURED,
            "a recorder that stopped copying but keeps its manager leaves the screen at one a second"
        );
    }

    #[test]
    fn stopping_a_wlr_recorder_fails_its_waiting_copy_and_ends_the_recording_at_once() {
        let mut h = drawing();
        h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        record_twice(&mut h, &mut client);
        let buffer = client.buffer();
        let _latest = client.wlr_copy_with_damage_into(&mut h, &buffer);
        land(&mut h);
        client.roundtrip(&mut h);
        let waiting = client.wlr_copy_with_damage_into(&mut h, &buffer);
        assert_eq!(h.state.captures.waiting.len(), 1);
        assert!(super::stop_sharer(&mut h.state, &super::Sharer::App(String::new())));
        client.roundtrip(&mut h);
        assert!(client.wlr_failed(&waiting));
        assert!(crate::captureborder::recorded_wlr(&h.state).is_empty());
    }

    #[test]
    fn a_wlr_recording_stays_bordered_while_its_copy_waits_out_a_still_spell_and_after_it_fills() {
        let mut h = drawing();
        let o = remote_screen(&mut h);
        let (mut c, t) = h.client("still", 20, 20);
        let mut client = h.connect_capture((64, 48));
        record_twice(&mut h, &mut client);
        let buffer = client.buffer();
        let latest = client.wlr_copy_with_damage_into(&mut h, &buffer);
        land(&mut h);
        client.roundtrip(&mut h);
        assert!(client.wlr_ready(&latest).is_some(), "a copy into a new buffer comes ready");
        let resumed = client.wlr_copy_with_damage_into(&mut h, &buffer);
        assert_eq!(h.state.captures.waiting.len(), 1);
        run_past_hold(&mut h);
        let recorded = |h: &Harness| crate::captureborder::recorded_wlr(&h.state).len();
        assert_eq!(recorded(&h), 1, "recorded while the copy waits");
        let _ = refresh_shown(&mut h, &mut c, (t, 0xff00_8000), &o);
        land(&mut h);
        client.roundtrip(&mut h);
        assert!(client.wlr_ready(&resumed).is_some());
        assert_eq!(recorded(&h), 1, "recorded between the filled copy and the recorder's next");
        run_past_hold(&mut h);
        assert_eq!(recorded(&h), 0);
    }

    #[test]
    fn a_single_wlr_copy_whose_client_keeps_its_manager_leaves_a_virtual_screen_at_one_a_second() {
        let mut h = drawing();
        h.state.config.remote_desktop.frame_rate = 30;
        let o = remote_screen(&mut h);
        let (mut c, t) = h.client("timed", 20, 20);
        let mut client = h.connect_capture((64, 48));
        client.wlr_shot(&mut h);
        assert_eq!(
            refresh_shown(&mut h, &mut c, (t, 0xff00_8000), &o),
            UNCAPTURED,
            "a screenshot is not a recording"
        );
        run_past_hold(&mut h);
        assert_eq!(
            refresh_shown(&mut h, &mut c, (t, 0xff80_0000), &o),
            UNCAPTURED,
            "nor is it past the hold"
        );
    }

    #[test]
    fn a_wlr_recorder_that_destroys_its_manager_leaves_a_virtual_screen_at_one_a_second_past_the_hold()
     {
        let mut h = drawing();
        h.state.config.remote_desktop.frame_rate = 30;
        let o = remote_screen(&mut h);
        let (mut c, t) = h.client("timed", 20, 20);
        let mut client = h.connect_capture((64, 48));
        record_twice(&mut h, &mut client);
        client.wlr_destroy_manager(&mut h);
        run_past_hold(&mut h);
        assert_eq!(
            refresh_shown(&mut h, &mut c, (t, 0xff00_8000), &o),
            UNCAPTURED,
            "past the hold, its connection kept, the screen is at one a second"
        );
    }

    #[test]
    fn captures_waiting_on_an_idle_virtual_screen_ask_for_no_tick_and_a_change_fills_them() {
        let mut h = drawing();
        let _o = remote_screen(&mut h);
        let mut client = h.connect_capture((64, 48));
        let mut ext = client.ext_session(&mut h);
        let buffer = client.buffer();
        let ext_waits = |h: &Harness| {
            (h.state.captures.waiting.iter()).any(|w| matches!(w, super::Waiting::Ext { .. }))
        };
        // The first frames light the sharing dot, which the screen shows at a later tick. A frame
        // that waits is kept: one asked after it is filled at once.
        client.ext_frame(&mut h, &mut ext);
        let mut copy = client.wlr_copy_with_damage_into(&mut h, &buffer);
        for _ in 0..3 {
            h.run_for(300);
            crate::backend::take_asks();
            if !ext_waits(&h) {
                client.ext_frame(&mut h, &mut ext);
            }
            copy = client.wlr_copy_with_damage_into(&mut h, &buffer);
        }
        assert!(ext_waits(&h) && client.wlr_ready(&copy).is_none());
        assert_eq!(
            crate::backend::take_asks(),
            [],
            "and ask the virtual screen for no tick, which would show them nothing new"
        );
        h.run_for(200);
        client.roundtrip(&mut h);
        assert!(ext_waits(&h) && client.wlr_ready(&copy).is_none());
        let (_c, _) = h.client("test.app", 20, 20);
        h.run_for(100);
        land(&mut h);
        client.roundtrip(&mut h);
        assert!(
            !ext_waits(&h) && client.wlr_ready(&copy).is_some(),
            "a window mapped fills both at the next tick"
        );
    }

    #[test]
    fn a_frame_asked_after_one_withdrawn_while_it_waited_is_filled_at_once() {
        let mut h = drawing();
        let _o = remote_screen(&mut h);
        let mut client = h.connect_capture((64, 48));
        let mut ext = client.ext_session(&mut h);
        let buffer = client.buffer();
        let other = client.buffer();
        let waits = |h: &Harness| {
            (h.state.captures.waiting.iter()).any(|w| matches!(w, super::Waiting::Ext { .. }))
        };
        client.ext_frame_into(&mut h, &mut ext, &other);
        land(&mut h);
        client.ext_frame_into(&mut h, &mut ext, &buffer);
        // The first frames light the sharing dot, which the screen shows at a later tick.
        for _ in 0..3 {
            h.run_for(300);
            land(&mut h);
            client.ext_frame_clean_into(&mut h, &mut ext, &buffer);
        }
        assert!(waits(&h), "on a still screen a frame waits for a change");
        client.ext_frame_into(&mut h, &mut ext, &buffer);
        assert!(!waits(&h));
        let session = h.state.captures.sessions[0].as_ref();
        assert_eq!(
            super::kept(&session).damage.borrow().buffers.len(),
            2,
            "the withdraw keeps the session's damage for its other buffer"
        );
        land(&mut h);
        client.ext_frame_clean_into(&mut h, &mut ext, &buffer);
        assert!(waits(&h));
    }

    #[test]
    fn a_still_screen_fills_one_new_buffer_a_refresh_and_a_monitor_is_asked_for_no_frame() {
        for remote in [false, true] {
            let mut h = drawing();
            h.state.config.remote_desktop.frame_rate = 10;
            let output = if remote {
                remote_screen(&mut h)
            } else {
                let output = h.output("TEST-1", 64, 48);
                let mode = smithay::output::Mode { refresh: 10_000, ..reprisescene::mode(&output) };
                output.change_current_state(Some(mode), None, None, None);
                output
            };
            let mut client = h.connect_capture((64, 48));
            let mut s = client.ext_session(&mut h);
            let buffers = [0; 5].map(|_| client.buffer());
            let mut start = Instant::now();
            for (n, buffer) in buffers.iter().enumerate() {
                if n == 1 {
                    start = Instant::now();
                }
                client.ext_frame_into(&mut h, &mut s, buffer);
                if n == 1 {
                    // The screen fills it before its timer does, which then serves the third: a
                    // remote one with the frame that the border of the recording asks for.
                    if !remote {
                        h.run_for(50);
                        super::output_drawn(&mut h.state, &output, super::Drew::Scene);
                    }
                    crate::backend::take_asks();
                }
                h.until("a new buffer is filled", |s| s.captures.waiting.is_empty());
                land(&mut h);
            }
            let took = start.elapsed();
            assert!(took >= std::time::Duration::from_millis(300), "remote {remote}: {took:?}");
            client.ext_frame_into(&mut h, &mut s, &buffers[0]);
            assert_eq!(h.state.captures.waiting.len(), 1);
            assert_eq!(crate::backend::take_asks(), [], "remote {remote}");
        }
    }

    #[test]
    fn a_copy_with_damage_into_a_buffer_whose_copy_is_on_its_way_comes_whole_at_once() {
        let mut h = drawing();
        h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let buffer = client.buffer();
        let first = client.wlr_send_copy_with_damage(&buffer);
        let second = client.wlr_send_copy_with_damage(&buffer);
        client.roundtrip(&mut h);
        land(&mut h);
        client.roundtrip(&mut h);
        let whole = Some(&[(0, 0, 64, 48)][..]);
        assert_eq!(client.wlr_ready(&first), whole, "a buffer not seen comes whole");
        assert_eq!(
            client.wlr_ready(&second),
            whole,
            "a copy asked while the first was on its way does not wait, and comes whole"
        );
    }

    #[test]
    fn a_destroyed_buffer_a_wlr_copy_filled_is_let_go() {
        let mut h = drawing();
        h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let buffer = client.buffer();
        let first = client.wlr_copy_with_damage_into(&mut h, &buffer);
        land(&mut h);
        client.roundtrip(&mut h);
        assert!(client.wlr_ready(&first).is_some());
        let held = |h: &Harness| -> usize {
            (h.state.captures.wlr_streams.iter()).map(|(_, d)| d.borrow().buffers.len()).sum()
        };
        assert_eq!(held(&h), 1, "the view keeps the buffer it filled");
        buffer.destroy();
        client.roundtrip(&mut h);
        assert_eq!(held(&h), 0);
    }

    #[test]
    fn a_captured_window_on_another_desktop_stays_awake_until_the_lock_or_the_capture_ends() {
        let (mut h, mut c, t) = Harness::new().screen_and_window("test.app", 200, 100);
        let size = super::window_size(&h.state, t.id, false).expect("mapped");
        let mut client = h.connect_capture((size.w, size.h));
        let s = client.window_session(&mut h);
        h.state.set_desktop_count(2);
        h.state.move_to_desktop(&[t.id], 1);
        h.roundtrip(&mut c);
        assert!(!c.heard_suspended(t), "its capture needs the client drawing");
        crate::lockview::lock(&mut h.state);
        h.roundtrip(&mut c);
        assert!(c.heard_suspended(t), "the lock wins");
        crate::lockview::unlock(&mut h.state);
        h.roundtrip(&mut c);
        assert!(!c.heard_suspended(t));
        client.ext_end(&mut h, s);
        h.roundtrip(&mut c);
        assert!(c.heard_suspended(t));
        let s = client.window_session(&mut h);
        h.roundtrip(&mut c);
        assert!(!c.heard_suspended(t), "a new capture wakes it");
        client.ext_end(&mut h, s);
    }

    #[test]
    fn a_window_frame_destroyed_while_drawn_leaves_the_next_filled_at_once() {
        let mut h = drawing();
        h.output("TEST-1", 1024, 768);
        let (mut c, t) = h.client("test.app", 200, 100);
        let size = super::window_size(&h.state, t.id, false).expect("mapped");
        let mut client = h.connect_capture((size.w, size.h));
        let mut s = client.window_session(&mut h);
        let session = h.state.captures.sessions[0].as_ref();
        client.ext_frame(&mut h, &mut s);
        assert!(h.state.captures.waiting.is_empty());
        assert!(super::kept(&session).shown.get(), "and the next waits for a change");

        h.draw_self(&mut c, t, 0xff20_4060);
        let buffer = client.buffer();
        client.ext_frame_dropped(&mut h, &mut s, &buffer);
        assert!(h.state.captures.drawing.is_empty());
        client.ext_frame(&mut h, &mut s);
        assert!(
            h.state.captures.waiting.is_empty(),
            "the client never got the change drawn, so the next frame does not wait for another"
        );
    }

    #[test]
    fn a_frame_whose_render_fails_leaves_the_next_whole_and_filled_at_once() {
        let mut h = Harness::new();
        h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let mut s = client.ext_session(&mut h);
        let session = h.state.captures.sessions[0].as_ref();
        let none: &[SolidColorRenderElement] = &[];
        super::kept(&session).damage.borrow_mut().changed(hd(), CLEAR, none);
        client.ext_frame(&mut h, &mut s);
        assert!(
            super::kept(&session).damage.borrow().tracked.is_none(),
            "a render with no backend fails, and the next frame is whole"
        );
        assert!(!super::kept(&session).shown.get(), "and filled at once");
    }

    #[test]
    fn a_stopped_session_lets_go_of_its_buffers_and_glass_caches() {
        let mut h = drawing();
        let output = h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let mut s = client.ext_session(&mut h);
        let session = h.state.captures.sessions[0].as_ref();
        client.ext_frame(&mut h, &mut s);
        land(&mut h);
        assert_eq!(h.state.captures.effects.len(), 1);
        assert_eq!(super::kept(&session).damage.borrow().buffers.len(), 1);
        h.state.captures.output_gone(&output);
        assert!(
            super::kept(&session).damage.borrow().buffers.is_empty(),
            "a session stopped and not yet destroyed keeps no buffer"
        );
        assert!(h.state.captures.effects.is_empty(), "nor glass caches");
    }

    #[test]
    fn a_pointer_session_keeps_its_picture_through_a_change_of_scale() {
        for (side, from, to) in [(64, 1.0, 2.0), (128, 2.0, 1.0)] {
            let mut h = drawing();
            let out = h.output("TEST-1", 640, 480);
            h.rescale(&out, from);
            let mut client = h.connect_capture((side, side));
            let mut s = client.cursor_session(&mut h);
            for scale in [from, to, from] {
                h.rescale(&out, scale);
                let (buffer, _) = client.argb_buffer();
                client.ext_frame_into(&mut h, &mut s, &buffer);
                // `land` counts no capture of the pointer.
                let end = std::time::Instant::now() + crate::harness::CEILING;
                while client.ext_ready(&s).is_none() {
                    assert!(std::time::Instant::now() < end, "told at {from}, drawn at {scale}");
                    h.run_for(5);
                    client.roundtrip(&mut h);
                }
            }
        }
    }

    #[test]
    fn a_closed_pointer_session_is_let_go() {
        for client_goes in [false, true] {
            let mut h = Harness::new();
            h.output("TEST-1", 64, 48);
            let mut client = h.connect_capture((64, 64));
            let mut s = client.cursor_session(&mut h);
            assert_eq!(h.state.image_copy_capture_state.cursor_sessions().len(), 1);
            // Made after the session, its frame has a higher id, by which a gone client's objects go.
            let (buffer, memory) = client.argb_buffer();
            client.ext_frame_into(&mut h, &mut s, &buffer);
            let file = memory.metadata().unwrap();
            drop(memory);
            assert_eq!(descriptors_of(&file), 1, "the desktop's");
            if client_goes {
                drop((client, s, buffer));
                h.dispatch();
            } else {
                buffer.destroy();
                client.ext_end(&mut h, s);
            }
            assert!(
                h.state.image_copy_capture_state.cursor_sessions().is_empty(),
                "a destroyed pointer session is let go, with all it keeps"
            );
            h.until("the file of its buffer is closed", |_| descriptors_of(&file) == 0);
        }
    }

    #[test]
    fn a_pointer_session_captured_twice_ends_its_program_and_not_the_desktop() {
        let mut h = Harness::new();
        h.output("TEST-1", 64, 48);
        let mut client = h.connect_capture((64, 48));
        let s = client.cursor_session(&mut h);
        client.capture_again(&mut h, &s);
        assert!(h.state.image_copy_capture_state.cursor_sessions().is_empty());
        h.connect();
    }

    #[test]
    fn a_window_moved_onto_a_scale_2_output_needs_a_buffer_twice_its_size_without_a_commit() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let b = h.output("TEST-2", 2048, 1536);
        h.rescale(&b, 2.0);
        let (_c, t) = h.client("test.app", 200, 100);
        h.state.move_to(t.id, 100, 100);
        let on_1 = super::window_size(&h.state, t.id, false).expect("mapped");
        let b_at = reprisescene::output_rect(&b).loc;
        h.state.move_to(t.id, b_at.x + 100, b_at.y + 100);
        let on_2 = super::window_size(&h.state, t.id, false).expect("mapped");
        assert_eq!(
            (on_2.w, on_2.h),
            (2 * on_1.w, 2 * on_1.h),
            "{on_1:?} at scale 1 doubles at scale 2"
        );
    }

    /// Frames of one window into one buffer; the test overwrites pixels in it to see which ones a
    /// frame draws.
    struct WindowStream {
        h: Harness,
        app: crate::harness::TestClient,
        window: crate::harness::Toplevel,
        client: crate::harness::CaptureClient,
        session: crate::harness::ExtSession,
        buffer: wayland_client::protocol::wl_buffer::WlBuffer,
        memory: std::fs::File,
        width: i32,
    }

    const MARK: u32 = 0xdead_beef;

    impl WindowStream {
        /// A 200x100 window in 0x204060.
        fn new() -> Option<WindowStream> {
            let mut h = drawing();
            h.output("TEST-1", 1024, 768);
            Some(WindowStream::on(h))
        }

        fn on(mut h: Harness) -> WindowStream {
            let (mut app, window) = h.client("test.app", 200, 100);
            h.draw_self(&mut app, window, 0xff20_4060);
            let size = super::window_size(&h.state, window.id, false).expect("mapped");
            let mut client = h.connect_capture((size.w, size.h));
            let session = client.window_session(&mut h);
            let (buffer, memory) = client.filled_buffer(MARK);
            let mut s =
                WindowStream { h, app, window, client, session, buffer, memory, width: size.w };
            assert_eq!(s.frame(), Some(vec![(0, 0, size.w, size.h)]));
            assert!(s.pixels().iter().all(|&p| p == 0x0020_4060));
            s
        }

        /// The damage the next frame reports, or None when it waits.
        fn frame(&mut self) -> Option<Vec<(i32, i32, i32, i32)>> {
            self.client.ext_frame_clean_into(&mut self.h, &mut self.session, &self.buffer);
            self.landed()
        }

        fn landed(&mut self) -> Option<Vec<(i32, i32, i32, i32)>> {
            land(&mut self.h);
            self.client.roundtrip(&mut self.h);
            self.client.ext_ready(&self.session).map(<[_]>::to_vec)
        }

        fn mark(&self, (x, y): (i32, i32)) {
            use std::os::unix::fs::FileExt;
            let at = (y * self.width + x) as u64 * 4;
            (self.memory.write_all_at(&MARK.to_ne_bytes(), at)).expect("marked");
        }

        fn pixels(&self) -> Vec<u32> {
            let marked = |p: u32| if p == MARK { p } else { p & 0x00ff_ffff };
            let px = crate::harness::CaptureClient::pixels(&self.memory);
            px.into_iter().map(marked).collect()
        }

        fn at(&self, (x, y): (i32, i32)) -> u32 {
            self.pixels()[(y * self.width + x) as usize]
        }
    }

    #[test]
    fn a_window_frame_draws_and_reports_only_what_its_client_changed() {
        let Some(mut s) = WindowStream::new() else {
            return;
        };
        s.mark((100, 50));
        s.h.draw_part(&mut s.app, s.window, 0xff80_1010, (10, 20, 30, 8));
        assert_eq!(s.frame(), Some(vec![(10, 20, 30, 8)]));
        assert_eq!(s.at((10, 20)), 0x0080_1010, "the change");
        assert_eq!(s.at((39, 27)), 0x0080_1010, "to its last pixel");
        assert_eq!(s.at((40, 27)), 0x0020_4060, "and no further");
        assert_eq!(s.at((100, 50)), MARK, "the rest is not written again");
    }

    #[test]
    fn a_window_frame_due_with_nothing_changed_waits_for_a_change() {
        let Some(mut s) = WindowStream::new() else {
            return;
        };
        (s.buffer, s.memory) = s.client.filled_buffer(MARK);
        s.client.ext_frame_clean_into(&mut s.h, &mut s.session, &s.buffer);
        s.h.until("a new buffer is filled", |s| s.captures.waiting.is_empty());
        assert_eq!(s.landed(), Some(vec![]));
        assert!(s.pixels().iter().all(|&p| p == 0x0020_4060));
        let session = s.h.state.captures.sessions[0].as_ref();
        super::kept(&session).shown.set(false);
        assert_eq!(s.frame(), None);
        assert_eq!(s.h.state.captures.waiting.len(), 1);
        assert_eq!(s.h.state.captures.waking, [s.window.id], "its client is asked to draw");
        s.h.draw_part(&mut s.app, s.window, 0xff80_1010, (10, 20, 30, 8));
        assert_eq!(s.landed(), Some(vec![(10, 20, 30, 8)]));
    }

    #[test]
    fn a_locked_windows_frame_is_blank_whole_and_the_next_unlocked_one_whole_again() {
        let Some(mut s) = WindowStream::new() else {
            return;
        };
        crate::lockview::lock(&mut s.h.state);
        s.mark((100, 50));
        for argb in [0xff80_1010, 0xff10_8010] {
            s.h.draw_part(&mut s.app, s.window, argb, (10, 20, 30, 8));
            assert!(s.frame().is_some());
            assert!(s.pixels().iter().all(|&p| p == 0), "blank to the last pixel");
            s.mark((100, 50));
        }
        crate::lockview::unlock(&mut s.h.state);
        s.h.draw_part(&mut s.app, s.window, 0xff80_1010, (0, 0, 4, 4));
        assert!(s.frame().is_some());
        assert_eq!(s.at((0, 0)), 0x0080_1010);
        assert_eq!(s.at((100, 50)), 0x0020_4060);
        assert!(!s.pixels().contains(&0));
    }

    #[test]
    fn a_still_windows_waiting_frame_goes_blank_as_it_locks_and_shows_it_again_as_it_unlocks() {
        let Some(mut s) = WindowStream::new() else {
            return;
        };
        let height = s.pixels().len() as i32 / s.width;
        let whole = Some(vec![(0, 0, s.width, height)]);
        assert_eq!(s.frame(), None, "still");
        crate::lockview::lock(&mut s.h.state);
        assert_eq!(s.landed(), whole);
        assert!(s.pixels().iter().all(|&p| p == 0), "blank");
        assert_eq!(s.frame(), None, "still under the lock");
        crate::idle::inhibition_changed(&mut s.h.state);
        assert_eq!(s.landed(), None, "the same lock wakes nothing");
        crate::lockview::unlock(&mut s.h.state);
        assert_eq!(s.landed(), whole);
        assert!(s.pixels().iter().all(|&p| p == 0x0020_4060));
    }

    #[test]
    fn a_window_locked_on_the_remote_side_stays_blank_as_lock_mode_ends() {
        let renderer = reprisefx::headless::renderer();
        let (mut h, mut portal, lock) = crate::console::tests::in_lock_mode();
        h.state.captures.renderer = Some(renderer);
        let mut s = WindowStream::on(h);
        assert_eq!(s.frame(), None, "still");
        crate::lockview::lock_remote(&mut s.h.state);
        assert!(s.landed().is_some());
        assert!(s.pixels().iter().all(|&p| p == 0), "blank");
        assert_eq!(s.frame(), None, "still under the remote side's lock");
        lock.object.destroy();
        s.h.roundtrip(&mut portal);
        assert!(!crate::console::remote_side(&s.h.state));
        assert!(s.h.state.window_locked(s.window.id), "the console's lock");
        s.landed();
        assert!(s.pixels().iter().all(|&p| p == 0), "never bared between");
    }

    #[test]
    fn a_window_capture_that_starts_under_the_lock_shows_the_window_as_it_unlocks() {
        let mut h = drawing();
        h.output("TEST-1", 1024, 768);
        let (mut app, window) = h.client("test.app", 200, 100);
        h.draw_self(&mut app, window, 0xff20_4060);
        crate::lockview::lock(&mut h.state);
        let size = super::window_size(&h.state, window.id, false).expect("mapped");
        let mut client = h.connect_capture((size.w, size.h));
        let mut session = client.window_session(&mut h);
        let buffers = [0; 2].map(|_| client.filled_buffer(MARK));
        for (buffer, memory) in &buffers {
            client.ext_frame_into(&mut h, &mut session, buffer);
            h.until("a new buffer is filled", |s| s.captures.waiting.is_empty());
            land(&mut h);
            let px = crate::harness::CaptureClient::pixels(memory);
            assert!(px.iter().all(|&p| p == 0), "blank");
        }
        let (buffer, memory) = &buffers[0];
        client.ext_frame_into(&mut h, &mut session, buffer);
        assert_eq!(h.state.captures.waiting.len(), 1);
        assert!(
            !super::kept(&h.state.captures.sessions[0]).filling.get(),
            "a buffer that was blanked is not new"
        );
        crate::lockview::unlock(&mut h.state);
        land(&mut h);
        client.roundtrip(&mut h);
        let px = crate::harness::CaptureClient::pixels(memory);
        assert!(px.iter().all(|p| p & 0x00ff_ffff == 0x0020_4060));
    }

    #[test]
    fn a_new_buffer_on_a_locked_screen_that_draws_no_frame_shows_none_of_its_windows() {
        let mut h = drawing();
        h.output("TEST-1", 1024, 768);
        let (mut app, window) = h.client("test.app", 200, 100);
        h.draw_self(&mut app, window, 0xff20_4060);
        let mut client = h.connect_capture((1024, 768));
        let mut session = client.ext_session(&mut h);
        for locked in [false, true] {
            if locked {
                crate::lockview::lock(&mut h.state);
            }
            let (buffer, memory) = client.filled_buffer(MARK);
            client.ext_frame_into(&mut h, &mut session, &buffer);
            h.until("a new buffer is filled", |s| s.captures.waiting.is_empty());
            land(&mut h);
            let px = crate::harness::CaptureClient::pixels(&memory);
            assert!(!px.contains(&MARK));
            let of_window = px.iter().any(|p| p & 0x00ff_ffff == 0x0020_4060);
            assert_eq!(of_window, !locked);
        }
    }

    #[test]
    fn a_window_commit_without_a_new_buffer_leaves_its_capture_frame_waiting() {
        let (mut h, mut c, t) = drawing().screen_and_window("test.app", 200, 100);
        let size = super::window_size(&h.state, t.id, false).expect("mapped");
        let mut client = h.connect_capture((size.w, size.h));
        let mut s = client.window_session(&mut h);
        let session = h.state.captures.sessions[0].as_ref();
        client.ext_frame(&mut h, &mut s);
        land(&mut h);
        client.ext_frame(&mut h, &mut s);
        assert_eq!(h.state.captures.waiting.len(), 1);

        c.side.shells[t.shell].surface.commit();
        h.roundtrip(&mut c);
        assert_eq!(h.state.captures.waiting.len(), 1, "a bare commit leaves it waiting");
        assert!(super::kept(&session).shown.get(), "and the next frame not due");

        h.draw_self(&mut c, t, 0xff20_4060);
        assert!(h.state.captures.waiting.is_empty(), "a new buffer fills it");
    }

    #[test]
    fn only_the_portal_gets_framed_sources_and_one_is_the_frames_size() {
        let (mut h, _c, t) = Harness::new().screen_and_window("test.app", 200, 100);
        let framed = super::window_size(&h.state, t.id, true).expect("mapped");
        let client = super::window_size(&h.state, t.id, false).expect("mapped");
        assert!(
            framed.w > client.w && framed.h > client.h,
            "{framed:?} holds the frame around {client:?}"
        );
        let other = h.connect_capture((framed.w, framed.h));
        assert!(!other.offers_framed(), "a client but the portal cannot bind it");
        let mut portal = h.connect_portal_capture((framed.w, framed.h));
        assert!(portal.offers_framed());
        let s = portal.framed_session(&mut h);
        let f = h.state.win(t.id).expect("mapped").visible_frame();
        assert_eq!(portal.buffer_sizes(), [(f.width as u32, f.height as u32)]);
        portal.ext_end(&mut h, s);
    }

    #[test]
    fn a_framed_window_capture_draws_the_frame_around_the_client() {
        const UNWRITTEN: u32 = 0xdead_beef;
        let mut h = drawing();
        h.output("TEST-1", 1024, 768);
        let (mut c, t) = h.client("test.app", 200, 100);
        h.draw_self(&mut c, t, 0xff20_4060);
        let size = super::window_size(&h.state, t.id, true).expect("mapped");
        let win = h.state.win(t.id).expect("mapped");
        let (f, (cx, cy)) = (win.visible_frame(), win.client_origin());
        let mut client = h.connect_portal_capture((size.w, size.h));
        let mut s = client.framed_session(&mut h);
        let (buffer, memory) = client.filled_buffer(UNWRITTEN);
        client.ext_frame_into(&mut h, &mut s, &buffer);
        land(&mut h);
        client.roundtrip(&mut h);
        let picture = crate::harness::CaptureClient::pixels(&memory);
        let at = |x: i32, y: i32| picture[(y * size.w + x) as usize] & 0x00ff_ffff;
        assert_eq!(at(cx - f.x + 10, cy - f.y + 10), 0x0020_4060, "the client inside");
        assert_ne!(at(f.width / 2, (cy - f.y) / 2), 0x0020_4060, "the title bar above it");
        assert!(!picture.contains(&UNWRITTEN), "every pixel drawn");
        assert_eq!(client.ext_ready(&s), Some(&[(0, 0, size.w, size.h)][..]), "reported whole");
        client.ext_end(&mut h, s);
    }

    /// A recorder of a 200x100 window in 0x204060 at 100,100, before its first frame, and its output.
    fn recording() -> (WindowStream, smithay::output::Output) {
        let mut h = drawing();
        let output = h.output("TEST-1", 1024, 768);
        let (mut app, window) = h.client("test.app", 200, 100);
        h.state.move_to(window.id, 100, 100);
        h.pointer_to(900.0, 700.0);
        h.draw_self(&mut app, window, 0xff20_4060);
        let size = super::window_size(&h.state, window.id, true).expect("mapped");
        let mut client = h.connect_recorder_capture((size.w, size.h));
        let session = client.recorded_session(&mut h);
        let (buffer, memory) = client.filled_buffer(MARK);
        let s = WindowStream { h, app, window, client, session, buffer, memory, width: size.w };
        (s, output)
    }

    /// [`recording`], its first frame drawn.
    fn recorded() -> (WindowStream, smithay::output::Output) {
        let (mut s, output) = recording();
        let size = super::window_size(&s.h.state, s.window.id, true).expect("mapped");
        assert_eq!(s.frame(), Some(vec![(0, 0, size.w, size.h)]));
        assert!(s.pixels().contains(&0x0020_4060) && !s.pixels().contains(&MARK));
        assert_eq!(s.frame(), None, "still");
        (s, output)
    }

    /// Whether a drawn frame of `output` gave the recorder a new picture; asks for the next.
    fn draws(s: &mut WindowStream, output: &smithay::output::Output, drew: super::Drew) -> bool {
        super::output_drawn(&mut s.h.state, output, drew);
        let new = s.landed().is_some();
        if new {
            assert_eq!(s.frame(), None, "one picture a change");
        }
        new
    }

    #[test]
    fn a_recorded_window_keeps_its_picture_as_it_moves_under_another_window() {
        let (mut s, output) = recorded();
        let before = s.pixels();
        let mut other = s.h.connect();
        let top = s.h.map_toplevel(&mut other, "top.app", 300, 200);
        s.h.state.move_to(top.id, 300, 300);
        s.h.state.move_to(s.window.id, 320, 320);
        draws(&mut s, &output, super::Drew::Scene);
        let client = |p: &[u32]| p.iter().filter(|&&p| p == 0x0020_4060).count();
        assert_eq!(client(&s.pixels()), client(&before), "the client area whole, uncovered");
        s.h.draw_self(&mut s.app, s.window, 0xff80_1010);
        assert!(s.landed().is_some(), "a covered window goes on");
        assert_eq!(s.pixels().iter().filter(|&&p| p == 0x0080_1010).count(), client(&before));
    }

    #[test]
    fn a_recorded_window_that_grows_is_scaled_into_the_first_size_with_its_shape_kept() {
        let (mut s, _) = recorded();
        let first = s.client.buffer_sizes().to_vec();
        s.h.resize_self(&mut s.app, s.window, 200, 600);
        assert!(s.landed().is_some());
        assert_eq!(s.frame(), None);
        s.h.draw_self(&mut s.app, s.window, 0xff20_4060);
        assert!(s.landed().is_some());
        assert_eq!(s.client.buffer_sizes(), first, "no new size");
        let own = super::window_size(&s.h.state, s.window.id, true).expect("mapped");
        let whole: Size<i32, Physical> = (first[0].0 as i32, first[0].1 as i32).into();
        let at = crate::mirror::fit(own, whole);
        assert!(at.size.w < whole.w && at.size.h == whole.h, "{at:?}");
        let middle = whole.h / 2;
        assert_eq!(s.at((0, middle)), 0, "black beside it");
        assert_eq!(s.at((whole.w - 1, middle)), 0);
        assert_eq!(s.at((whole.w / 2, middle)), 0x0020_4060);
    }

    #[test]
    fn a_minimized_window_leaves_its_last_picture_in_the_recording() {
        let (mut s, output) = recorded();
        s.h.state.set_minimized(s.window.id, true);
        s.h.draw_self(&mut s.app, s.window, 0xff80_1010);
        assert!(!draws(&mut s, &output, super::Drew::Scene));
        s.h.state.set_minimized(s.window.id, false);
        assert!(draws(&mut s, &output, super::Drew::Scene));
        assert!(s.pixels().contains(&0x0080_1010));

        let (mut s, _) = recording();
        s.h.state.set_minimized(s.window.id, true);
        assert!(s.frame().is_some(), "minimized before the first picture");
        assert!(s.pixels().contains(&0x0020_4060));
    }

    #[test]
    fn a_recorded_window_goes_black_under_the_lock() {
        let (mut s, _) = recorded();
        crate::lockview::lock(&mut s.h.state);
        assert!(s.landed().is_some());
        assert!(s.pixels().iter().all(|&p| p == 0));
        crate::lockview::unlock(&mut s.h.state);
        assert!(s.frame().is_some());
        assert!(s.pixels().contains(&0x0020_4060));
    }

    #[test]
    fn a_recording_shows_the_pointer_while_it_is_over_the_window_itself() {
        let (mut s, output) = recorded();
        let bare = s.pixels();
        let win = s.h.state.win(s.window.id).expect("mapped");
        let (x, y) = win.client_origin();
        s.h.pointer_to(f64::from(x + 50), f64::from(y + 40));
        assert!(draws(&mut s, &output, super::Drew::Pointer));
        assert_ne!(s.pixels(), bare, "over the window");
        let mut other = s.h.connect();
        let top = s.h.map_toplevel(&mut other, "top.app", 300, 200);
        s.h.state.move_to(top.id, x, y);
        assert!(draws(&mut s, &output, super::Drew::Scene));
        let client = |p: &[u32]| p.iter().filter(|&&p| p == 0x0020_4060).count();
        assert_eq!(client(&s.pixels()), client(&bare), "over what covers it");
    }

    #[test]
    fn a_framed_glass_window_capture_is_opaque_with_clear_corners() {
        let mut h = drawing();
        h.state.config =
            crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
        h.output("TEST-1", 1024, 768);
        let (mut c, t) = h.client("test.app", 200, 100);
        h.draw_self(&mut c, t, 0xff20_4060);
        assert!(h.state.glass_under(t.id).is_some(), "a see-through frame");
        let size = super::window_size(&h.state, t.id, true).expect("mapped");
        let mut client = h.connect_portal_capture((size.w, size.h));
        let mut s = client.framed_session(&mut h);
        let (buffer, memory) = client.filled_buffer(0xdead_beef);
        client.ext_frame_into(&mut h, &mut s, &buffer);
        land(&mut h);
        client.roundtrip(&mut h);
        let picture = crate::harness::CaptureClient::pixels(&memory);
        let at = |x: i32, y: i32| picture[(y * size.w + x) as usize];
        assert_eq!(at(0, 0), 0, "outside the round corner");
        for (x, y) in [(size.w / 2, 4), (3, size.h / 2), (size.w / 2, size.h / 2)] {
            assert_eq!(at(x, y) >> 24, 0xff, "{x},{y}");
        }
        client.ext_end(&mut h, s);
    }

    #[test]
    fn an_x11_window_shows_and_takes_clicks_only_inside_its_shape() {
        use crate::input::Hit;
        use x11rb::protocol::xproto::Rectangle as XRect;
        const WHITE: u32 = 0x00ff_ffff;
        let (w, hgt) = (400, 300);
        let mut h = drawing();
        let _o = remote_screen_of(&mut h, (w, hgt));
        let x = h.connect_x11();
        let id = Harness::create_x11_override(&x, (10, 10), (200, 200), None);
        let part = |x, width| XRect { x, y: 0, width, height: 200 };
        x.cut_out(id, Some(&[part(0, 100)]));
        h.show_x11(&x, id);

        let mut client = h.connect_capture((w, hgt));
        let mut s = client.ext_session(&mut h);
        let (buffer, memory) = client.filled_buffer(0xdead_beef);
        // `want`: the first, last and number of columns of row 60 that the window shows in.
        let mut shows = |h: &mut Harness, want: (i32, i32, usize)| loop {
            client.ext_frame_into(h, &mut s, &buffer);
            h.until(&format!("the screen shows {want:?}"), |s| s.captures.waiting.is_empty());
            land(h);
            client.roundtrip(h);
            let picture = crate::harness::CaptureClient::pixels(&memory);
            let drawn = |x: i32| picture[(60 * w + x) as usize] & WHITE == WHITE;
            let hit = |x: i32| {
                let at = (f64::from(x) + 0.5, 60.5).into();
                matches!(h.state.scene_hit(at), Hit::Surface { .. })
            };
            let ends = |on: &dyn Fn(i32) -> bool| {
                let on: Vec<i32> = (0..w).filter(|&x| on(x)).collect();
                (on.first().map_or(0, |x| *x), on.last().map_or(0, |x| *x), on.len())
            };
            if [ends(&drawn), ends(&hit)] == [want; 2] {
                break;
            }
        };
        let (left, whole) = ((10, 109, 100), (10, 209, 200));
        shows(&mut h, left);
        // No new picture comes with this.
        x.cut_out(id, Some(&[part(50, 20), part(150, 50)]));
        shows(&mut h, (60, 209, 70));
        x.cut_out(id, None);
        shows(&mut h, whole);

        x.cut_out(id, Some(&[part(0, 100)]));
        shows(&mut h, left);
        let many = (0..100i16).flat_map(|y| (0..100).map(move |x| (2 * x, 2 * y)));
        let many: Vec<XRect> = many.map(|(x, y)| XRect { x, y, width: 1, height: 1 }).collect();
        for _ in 0..7 {
            x.cut_out(id, Some(&many));
            shows(&mut h, whole);
            x.cut_out(id, Some(&[part(0, 100)]));
            shows(&mut h, left);
        }
        x.cut_out(id, Some(&many));
        shows(&mut h, whole);
        // After eight of those no shape is read, of a new window neither.
        let late = Harness::create_x11_override(&x, (220, 10), (100, 100), None);
        x.cut_out(late, Some(&[part(0, 50)]));
        h.show_x11(&x, late);
        h.until("the new window takes clicks beside its shape", |s| {
            matches!(s.scene_hit((300.5, 60.5).into()), Hit::Surface { .. })
        });
    }

    #[test]
    fn an_output_capture_is_the_turned_output_upright_at_any_scale() {
        let mut h = Harness::new();
        let output = h.output("TEST-1", 1920, 1080);
        let mut client = h.connect_capture((1920, 1080));
        let _session = client.ext_session(&mut h);
        assert_eq!(client.buffer_sizes(), [(1920, 1080)]);
        for (transform, scale, size) in [
            (Transform::_90, 1.0, (1080, 1920)),
            (Transform::_180, 1.0, (1920, 1080)),
            (Transform::_270, 2.0, (1080, 1920)),
            (Transform::Flipped270, 1.5, (1080, 1920)),
            (Transform::Normal, 1.0, (1920, 1080)),
        ] {
            let req = crate::output::HeadRequest {
                position: None,
                transform,
                ..crate::harness::head_at((0, 0), scale)
            };
            assert!(h.state.apply_head(&output, &req), "{transform:?} applies");
            client.roundtrip(&mut h);
            assert_eq!(
                client.buffer_sizes().last(),
                Some(&size),
                "{transform:?} at scale {scale}: a {size:?} buffer"
            );
        }
    }

    /// What the frame reports, None while it waits.
    fn wlr(
        d: &mut SessionDamage<u32>,
        buffer: u32,
        waits: bool,
        elements: &[SolidColorRenderElement],
    ) -> Option<Rects> {
        d.changed(hd(), CLEAR, elements);
        d.wlr_frame(hd(), &buffer, waits)
    }

    #[test]
    fn two_wlr_consumers_of_one_view_both_take_a_change_on_an_idle_screen() {
        let id = Id::new();
        let caret = |x| [solid(&id, (x, 10, 2, 16))];
        let mut d = SessionDamage::<u32>::default();
        for buffer in [1, 2] {
            wlr(&mut d, buffer, true, &caret(0));
        }
        assert_eq!(wlr(&mut d, 1, true, &caret(0)), None, "1 waits while idle");
        assert_eq!(wlr(&mut d, 2, true, &caret(0)), None);
        let first = wlr(&mut d, 1, true, &caret(100)).expect("the change reaches 1");
        let second = wlr(&mut d, 2, true, &caret(100)).expect("and 2");
        assert_eq!(area(&first), 2 * 2 * 16, "the caret's two places: {first:?}");
        assert_eq!(second, first, "2 measured from its own last frame");
    }

    #[test]
    fn a_wlr_copy_into_a_buffer_whose_last_copy_is_in_flight_reports_it_whole() {
        let id = Id::new();
        let caret = |x| [solid(&id, (x, 10, 2, 16))];
        let mut d = SessionDamage::<u32>::default();
        wlr(&mut d, 1, false, &caret(0));
        d.copying(&1);
        d.landed(&1, true);
        wlr(&mut d, 1, false, &caret(100));
        d.copying(&1);
        assert_eq!(
            wlr(&mut d, 1, true, &caret(200)),
            Some(whole(1280, 720)),
            "the copy before may yet fail"
        );
        d.copying(&1);
        d.landed(&1, true);
        d.landed(&1, true);
        let since = wlr(&mut d, 1, true, &caret(300)).expect("a change");
        assert_eq!(area(&since), 2 * 2 * 16, "both landed: {since:?}");
    }

    #[test]
    fn a_wlr_frame_reports_what_changed_since_its_buffer_last_held_a_frame() {
        let id = Id::new();
        let caret = |x| [solid(&id, (x, 10, 2, 16))];
        let mut d = SessionDamage::<u32>::default();
        wlr(&mut d, 1, false, &caret(0));
        wlr(&mut d, 2, false, &caret(0));
        wlr(&mut d, 1, false, &caret(100));
        let into_2 = wlr(&mut d, 2, false, &caret(200)).expect("drawn");
        for x in [0, 100, 200] {
            assert!(
                covers(&into_2, rect(x, 10, 2, 16)),
                "the frame into 1 may yet be lost, so {x} too: {into_2:?}"
            );
        }
        d.lost(&1);
        assert_eq!(wlr(&mut d, 1, true, &caret(200)), Some(whole(1280, 720)));
        assert_eq!(wlr(&mut d, 2, true, &caret(200)), None);
    }

    #[test]
    fn a_buffer_filled_under_another_wlr_view_is_whole_back_under_the_first() {
        let id = Id::new();
        let still = [solid(&id, (10, 10, 20, 20))];
        let (a, b) = (RefCell::default(), RefCell::default());
        let views: [&RefCell<SessionDamage<u32>>; 2] = [&a, &b];
        let copy = |view: &RefCell<SessionDamage<u32>>| {
            let reported = wlr(&mut view.borrow_mut(), 1, true, &still);
            if reported.is_some() {
                super::held_by(views, Some(view), &1);
            }
            reported
        };
        assert_eq!(copy(&a), Some(whole(1280, 720)), "a first copy");
        assert_eq!(copy(&a), None, "an unchanged view waits");
        assert_eq!(copy(&b), Some(whole(1280, 720)), "the buffer is new to b");
        assert_eq!(copy(&a), Some(whole(1280, 720)), "the buffer holds b's picture");
    }

    #[test]
    fn a_stream_keeps_eight_buffers_and_draws_one_filled_nine_frames_ago_whole() {
        let id = Id::new();
        let still = [solid(&id, (10, 10, 20, 20))];
        let mut d = SessionDamage::<u32>::default();
        for buffer in 1..=9 {
            frame(&mut d, hd(), buffer, &still);
        }
        let (_, drawn) = frame(&mut d, hd(), 2, &still);
        assert_eq!(drawn, Rects::new(), "2 is among the last eight");
        let (_, drawn) = frame(&mut d, hd(), 1, &still);
        assert_eq!(drawn, whole(1280, 720), "1 was dropped for 9");
    }

    #[test]
    fn a_flood_of_client_damage_is_drawn_as_its_bounds() {
        let id = Id::new();
        let still = [solid(&id, (10, 10, 20, 20))];
        let mut d = SessionDamage::<u32>::default();
        frame(&mut d, hd(), 1, &still);
        d.changed(hd(), CLEAR, &still);
        let flood: Vec<Rectangle<i32, Buffer>> = (0..100_000)
            .map(|i| Rectangle::new((i % 1000, i / 1000).into(), (1, 1).into()))
            .collect();
        let drawn = d.take(hd(), &1, &flood);
        assert_eq!(drawn, vec![rect(0, 0, 1000, 100)], "their bounding box");
    }

    #[test]
    fn client_damage_past_its_buffer_is_cut_to_it() {
        let id = Id::new();
        let still = [solid(&id, (10, 10, 20, 20))];
        let mut d = SessionDamage::<u32>::default();
        frame(&mut d, hd(), 1, &still);
        d.changed(hd(), CLEAR, &still);
        let r = |x, y, w, h| Rectangle::<i32, Buffer>::new((x, y).into(), (w, h).into());
        let asked = [r(1, 0, i32::MAX, 1), r(-5, -5, 10, 10), r(1290, 5, 3, 4)];
        let drawn = d.take(hd(), &1, &asked);
        assert_eq!(drawn, vec![rect(1, 0, 1279, 1), rect(0, 0, 5, 5)]);
    }

    #[test]
    fn past_eight_wlr_views_the_one_copied_least_lately_goes() {
        let mut kept: Vec<(u32, Rc<RefCell<SessionDamage<u32>>>)> = Vec::new();
        for view in 0..8 {
            super::recent(&mut kept, view, super::WLR_VIEWS);
        }
        let zero = super::recent(&mut kept, 0, super::WLR_VIEWS);
        super::recent(&mut kept, 8, super::WLR_VIEWS);
        let views: Vec<u32> = kept.iter().map(|(v, _)| *v).collect();
        assert_eq!(views, [2, 3, 4, 5, 6, 7, 0, 8], "1 went, 0 was copied again");
        assert!(Rc::ptr_eq(&zero, &kept[6].1), "0 kept its damage");
    }

    fn red_bounds(px: &[u8], (w, h): (i32, i32)) -> Rectangle<i32, Buffer> {
        let mut bounds: Option<Rectangle<i32, Buffer>> = None;
        for y in 0..h {
            for x in 0..w {
                if px[((y * w + x) * 4) as usize..][..3] == [255, 0, 0] {
                    let p = Rectangle::new((x, y).into(), (1, 1).into());
                    bounds = Some(bounds.map_or(p, |b| b.merge(p)));
                }
            }
        }
        bounds.expect("red pixels")
    }

    #[test]
    fn output_pixels_land_in_the_buffer_where_to_buffer_puts_them_under_every_transform() {
        use smithay::backend::renderer::damage::OutputDamageTracker;
        let mut renderer = reprisefx::headless::renderer();
        let id = Id::new();
        let r = rect(5, 3, 7, 4);
        let elements = [OutputElement::Border(solid(&id, (5, 3, 7, 4)))];
        for transform in [
            Transform::Normal,
            Transform::_90,
            Transform::_180,
            Transform::_270,
            Transform::Flipped,
            Transform::Flipped90,
            Transform::Flipped180,
            Transform::Flipped270,
        ] {
            let view: View = (Size::new(64, 48), 1.0, transform);
            let mut texture = filled(&mut renderer, (64, 48), CLEAR);
            let mut fb = renderer.bind(&mut texture).expect("bound");
            OutputDamageTracker::new(view.0, 1.0, transform)
                .render_output(&mut renderer, &mut fb, 0, &elements, CLEAR)
                .expect("drawn whole");
            drop(fb);
            let px = pixels(&mut renderer, &mut texture, (64, 48));
            let found = red_bounds(&px, (64, 48));
            assert_eq!(super::to_buffer(view, r), found, "{transform:?}, drawn whole");

            let mut texture = filled(&mut renderer, (64, 48), CLEAR);
            let mut fb = renderer.bind(&mut texture).expect("bound");
            let mut effects = Default::default();
            let drawing = (&elements[..], CLEAR);
            let _ = super::paint(&mut renderer, &mut fb, view, drawing, &[r], &mut effects)
                .expect("drawn in its region");
            drop(fb);
            let px = pixels(&mut renderer, &mut texture, (64, 48));
            let found = red_bounds(&px, (64, 48));
            assert_eq!(super::to_buffer(view, r), found, "{transform:?}, in a region");
        }
    }

    smithay::render_elements! {
        Glazed<=smithay::backend::renderer::gles::GlesRenderer>;
        Glass=reprisefx::GlassElement,
        Solid=SolidColorRenderElement,
    }

    #[test]
    fn glass_in_a_partial_capture_draws_as_a_whole_capture_does() {
        glass_drawn_in_part_as_whole(true);
    }

    #[test]
    fn a_session_past_the_glass_cache_cap_draws_glass_in_part_as_a_whole_capture_does() {
        glass_drawn_in_part_as_whole(false);
    }

    /// `kept`: the glass caches last from frame to frame, as for an ext session among those copied
    /// last.
    fn glass_drawn_in_part_as_whole(kept: bool) {
        let mut renderer = reprisefx::headless::renderer();
        let fx = reprisefx::GlassFx::new(&mut renderer).expect("the glass shaders compile");
        let size = (320, 200);
        let view: View = (Size::new(320, 200), 1.0, Transform::Normal);
        let settings = reprisekit::glass::Settings {
            material: reprisekit::glass::Material::Frosted,
            streaks: false,
            ..Default::default()
        };
        let shapes = [reprisefx::Shape::rect(rect(120, 70, 80, 60))];
        let glass = reprisefx::Glass::new();
        let (patch, back) = (Id::new(), Id::new());
        let elements = |at: (i32, i32)| -> Vec<Glazed> {
            let f = reprisefx::GlassFrame {
                shapes: &shapes,
                holes: &[],
                settings: &settings,
                surface: None,
                output: view.0,
                screen: 0,
                scale: 1.0,
                alpha: 1.0,
                under: 0.0,
                quality: reprisefx::Quality::Full,
                source: None,
                downscale: 1,
            };
            let solid = |id: &Id, r, colour| {
                SolidColorRenderElement::new(id.clone(), r, 0, colour, Kind::Unspecified)
            };
            vec![
                Glazed::Glass(glass.element(&fx, &f).expect("glass")),
                Glazed::Solid(solid(&patch, rect(at.0, at.1, 12, 12), [0.0, 0.0, 0.0, 1.0])),
                Glazed::Solid(solid(&back, rect(0, 0, 320, 200), [1.0, 1.0, 1.0, 1.0])),
            ]
        };
        let mut d = SessionDamage::<u32>::default();
        let mut effects = crate::glass::Effects::default();
        let mut target = filled(&mut renderer, size, CLEAR);
        let scribble = rect(166, 108, 4, 4);
        for (at, asked) in [((140, 90), None), ((170, 105), None), ((170, 105), Some(scribble))] {
            let shown = elements(at);
            d.changed(view, CLEAR, &shown);
            let asked: Vec<Rectangle<i32, Buffer>> = asked
                .into_iter()
                .map(|r| {
                    let mut fb = renderer.bind(&mut target).expect("bound");
                    let mut frame =
                        renderer.render(&mut fb, view.0, Transform::Normal).expect("a frame");
                    frame.clear(Color32F::new(1.0, 0.0, 0.0, 1.0), &[r]).expect("scribbled");
                    let _ = frame.finish().expect("finished");
                    Rectangle::new((r.loc.x, r.loc.y).into(), (r.size.w, r.size.h).into())
                })
                .collect();
            let mut region = d.take(view, &1, &asked);
            super::grow_over_effects(&mut region, &shown, 1.0);
            let geometry = shown[0].geometry(Scale::from(1.0));
            assert!(covers(&region, geometry), "{region:?} over the glass");
            if at != (140, 90) {
                assert!(area(&region) < 320 * 200, "{region:?} is part of the frame");
            }
            if !kept {
                effects = Default::default();
            }
            let mut fb = renderer.bind(&mut target).expect("bound");
            let drawing = (&shown[..], CLEAR);
            let _ = super::paint(&mut renderer, &mut fb, view, drawing, &region, &mut effects)
                .expect("drawn");
            drop(fb);
        }
        let partial = pixels(&mut renderer, &mut target, size);
        let shown = elements((170, 105));
        let mut fresh = filled(&mut renderer, size, CLEAR);
        let mut fb = renderer.bind(&mut fresh).expect("bound");
        smithay::backend::renderer::damage::OutputDamageTracker::new(view.0, 1.0, view.2)
            .render_output(&mut renderer, &mut fb, 0, &shown, CLEAR)
            .expect("drawn whole as the screen is");
        drop(fb);
        let fresh = pixels(&mut renderer, &mut fresh, size);
        let differ = partial.chunks(4).zip(fresh.chunks(4)).filter(|(a, b)| a != b);
        assert_eq!(differ.count(), 0, "pixels unlike a whole capture's");
    }
}
