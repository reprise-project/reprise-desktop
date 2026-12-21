use smithay::{
    backend::session::Session as _,
    output::Output,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Point, Rectangle},
};

use crate::compositor::State;
use crate::glass::{Drawn, Under};

use super::render::render;
use super::{Head, Screen, Surface, screen_of, surface_mut};

pub fn schedule(state: &mut State, output: &Output) {
    state.toplevels.dirty = true;
    request(state, output, Ask::Scene);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Scene,
    Content,
    /// A program's commit that changed only pixels.
    Commit(Drawn),
    Pointer,
    /// A new cursor image: drawn over everything, so glass has nothing new under it.
    Cursor,
    /// Glass a held frame left behind its own window's program (`GlassCtx::owes`): blurs at once
    /// without moving `[glass] blur_rate`'s cap, also in a frame the pointer, the cursor, a
    /// capture or a timed commit asked too.
    CatchUp,
    /// The frame a timed commit shows in: the commit asks for what it changes once it applies.
    Timed,
    /// The frame that shows what a late glass update changed (`GlassCtx::update_late`): nothing
    /// new lies under glass.
    Glass,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Asked {
    pub(super) redraw: bool,
    pub(super) pointer_only: bool,
    /// `Ask::CatchUp` asked, and nothing that may change what glass shows (`backdrop`).
    pub(super) catch_up: bool,
    pub(super) scene: bool,
    /// Where the asks may have changed what glass shows: nowhere for the pointer and the cursor.
    pub(super) backdrop: Under,
}

impl Asked {
    pub(super) fn add(&mut self, ask: Ask) {
        let under = match ask {
            Ask::Scene | Ask::Content => Under::Anywhere,
            Ask::Commit(d) => Under::Within(d),
            Ask::Pointer | Ask::Cursor | Ask::CatchUp | Ask::Timed | Ask::Glass => Under::Nothing,
        };
        let quiet = (!self.redraw || self.backdrop == Under::Nothing) && under == Under::Nothing;
        self.catch_up = quiet && (ask == Ask::CatchUp || (self.redraw && self.catch_up));
        self.pointer_only = (self.pointer_only || !self.redraw) && ask == Ask::Pointer;
        self.redraw = true;
        self.scene |= ask == Ask::Scene;
        self.backdrop = self.backdrop.and(under);
    }
}

/// What asks change on a monitor's `Surface`: the asks for its next frame, and whether that frame
/// shows captures the scene.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Pending {
    pub(super) asked: Asked,
    pub(super) captures_owed: bool,
}

impl Pending {
    fn of(s: &Surface) -> Self {
        Pending {
            asked: Asked {
                redraw: s.needs_redraw,
                pointer_only: s.pointer_only,
                catch_up: s.catch_up,
                scene: s.scene_changed,
                backdrop: s.backdrop_changed,
            },
            captures_owed: s.captures_owed,
        }
    }

    fn store(self, s: &mut Surface) {
        s.needs_redraw = self.asked.redraw;
        s.pointer_only = self.asked.pointer_only;
        s.catch_up = self.asked.catch_up;
        s.scene_changed = self.asked.scene;
        s.backdrop_changed = self.asked.backdrop;
        s.captures_owed = self.captures_owed;
    }

    /// A capture waits: a pointer frame, unless something else asks, that shows captures the
    /// scene and draws nothing new for the screen.
    pub(super) fn capture(&mut self) {
        self.captures_owed = true;
        self.asked.add(Ask::Pointer);
    }
}

#[cfg(test)]
thread_local! {
    static ASKED: std::cell::RefCell<Vec<(String, Ask)>> = const { std::cell::RefCell::new(Vec::new()) };
    static STEPS: std::cell::RefCell<Vec<std::time::Instant>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// When the step frames asked on this thread since the last call start (`schedule_step`).
#[cfg(test)]
pub fn take_steps() -> Vec<std::time::Instant> {
    STEPS.with_borrow_mut(std::mem::take)
}

/// The asks made on this thread since the last call, by output name.
#[cfg(test)]
pub fn take_asks() -> Vec<(String, Ask)> {
    ASKED.with_borrow_mut(std::mem::take)
}

/// The outputs asked for any frame on this thread since the last call, sorted, each once.
#[cfg(test)]
pub fn take_asked_outputs() -> Vec<String> {
    let mut on: Vec<String> = take_asks().into_iter().map(|(o, _)| o).collect();
    on.sort();
    on.dedup();
    on
}

/// The outputs asked for a scene frame on this thread since the last call, sorted, each once.
#[cfg(test)]
pub fn take_scene_outputs() -> Vec<String> {
    let mut on: Vec<String> = (take_asks().into_iter())
        .filter(|(_, a)| *a == Ask::Scene)
        .map(|(o, _)| o)
        .collect();
    on.sort();
    on.dedup();
    on
}

pub(super) fn request(state: &mut State, output: &Output, ask: Ask) {
    ask_frame(state, output, ask, |p| p.asked.add(ask));
}

/// Make `ask` of `output`: a virtual screen takes it as is, a monitor's pending frame changes as
/// `change` says.
fn ask_frame(state: &mut State, output: &Output, ask: Ask, change: impl FnOnce(&mut Pending)) {
    #[cfg(test)]
    ASKED.with_borrow_mut(|a| a.push((output.name(), ask)));
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        Some(Screen::Virtual) => return crate::virtualout::ask(state, output, ask),
        None => return,
    };
    let Some(s) = surface_mut(state, head) else {
        return;
    };
    if !s.needs_redraw {
        s.asked_at = Some(std::time::Instant::now());
    }
    let mut pending = Pending::of(s);
    change(&mut pending);
    pending.store(s);
    queue_render(state, head);
}

/// Whether a pointer ask needs a render on the output at `geo`: `pointer` is on it or its last
/// frame `shows` it, or a zoom follows it. Any other output would render an empty frame for every
/// pointer report; a scene edit asks the outputs it changes itself.
pub(super) fn pointer_ask_renders(
    geo: Option<Rectangle<i32, Logical>>,
    pointer: Point<f64, Logical>,
    shows: bool,
    zooms: bool,
) -> bool {
    shows || zooms || geo.is_some_and(|g| g.to_f64().contains(pointer))
}

/// Render `head` from an idle callback, unless one is armed or a frame is in flight. A frame
/// asked from an idle callback renders on the next turn (`State::insert_idle_woken`).
pub(super) fn queue_render(state: &mut State, head: Head) {
    let Some(s) = surface_mut(state, head) else {
        return;
    };
    if !s.track.idle() || s.idle_scheduled {
        return;
    }
    s.idle_scheduled = true;
    state.insert_idle_woken(move |state| {
        if let Some(s) = surface_mut(state, head) {
            s.idle_scheduled = false;
        }
        render(state, head);
    });
}

/// Ask for the frame a capture waiting on monitor `output` is filled at (`Pending::capture`).
pub fn schedule_capture(state: &mut State, output: &Output) {
    ask_frame(state, output, Ask::Pointer, Pending::capture);
}

/// Ask for a desktop water step's frame on `output` that starts at or after `at`
/// (`framepace::ask_at`). Glass re-blurs the moving water at `[glass] blur_rate`, like a
/// program's content.
pub fn schedule_step(state: &mut State, output: &Output, at: std::time::Instant) {
    #[cfg(test)]
    {
        ASKED.with_borrow_mut(|a| a.push((output.name(), Ask::Content)));
        STEPS.with_borrow_mut(|s| s.push(at));
    }
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        Some(Screen::Virtual) => return crate::virtualout::ask(state, output, Ask::Content),
        None => return,
    };
    let Some(s) = surface_mut(state, head) else {
        return;
    };
    let interval = crate::framepace::interval(output.current_mode().map_or(0, |m| m.refresh));
    let now = std::time::Instant::now();
    match crate::framepace::ask_at(at, now, s.last_flip, !s.track.idle(), interval) {
        Some(wait) => arm_frame(state, head, output, now + wait, Ask::Content),
        None => request(state, output, Ask::Content),
    }
}

/// Ask for the frame on `output` that shows at the first refresh at or after `at` (monotonic,
/// `State::now`; `framepace::start_for`), or on a virtual screen the first tick at or after it
/// (`virtualout::ask_at`): a timed commit's.
pub fn schedule_shows_at(state: &mut State, output: &Output, at: std::time::Duration) {
    #[cfg(test)]
    ASKED.with_borrow_mut(|a| a.push((output.name(), Ask::Timed)));
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        Some(Screen::Virtual) => return crate::virtualout::ask_at(state, output, at),
        None => return,
    };
    // A time past what an Instant holds asks nothing; before_frame asks again.
    let Some(at) = std::time::Instant::now().checked_add(at.saturating_sub(state.now())) else {
        return;
    };
    let Some(s) = surface_mut(state, head) else {
        return;
    };
    let interval = crate::framepace::interval(output.current_mode().map_or(0, |m| m.refresh));
    let start = crate::framepace::start_for(at, s.last_flip, interval);
    if start <= std::time::Instant::now() {
        request(state, output, Ask::Timed);
    } else {
        arm_frame(state, head, output, start, Ask::Timed);
    }
}

/// Ask for a frame on `output` at `fires`; of two such asks, the earlier stands, and the
/// later's source asks again after that frame.
fn arm_frame(state: &mut State, head: Head, output: &Output, fires: std::time::Instant, ask: Ask) {
    let Some(s) = surface_mut(state, head) else {
        return;
    };
    let armed = s.frame_timer;
    match armed {
        Some((_, at, _)) if at <= fires => return,
        Some((t, _, _)) => state.handle.remove(t),
        None => {}
    }
    let wait = fires.saturating_duration_since(std::time::Instant::now());
    let token = state
        .handle
        .insert_source(Timer::from_duration(wait), move |_, _, state| {
            let output = surface_mut(state, head).map(|s| {
                s.frame_timer = None;
                s.output.clone()
            });
            if let Some(output) = output {
                request(state, &output, ask);
            }
            TimeoutAction::Drop
        });
    let Some(s) = surface_mut(state, head) else {
        return;
    };
    match token {
        Ok(t) => s.frame_timer = Some((t, fires, ask)),
        Err(e) => {
            s.frame_timer = None;
            log::warn!("frame timer: {}", e.error);
            request(state, output, ask);
        }
    }
}

/// Ask for a pointer frame (`Ask::Pointer`) on the outputs where the pointer, now at `pointer`,
/// needs one (`pointer_ask_renders`). The caller reads `pointer`: inside a pointer grab's
/// callbacks, reading it here would lock the pointer twice.
pub fn schedule_pointer(state: &mut State, pointer: Point<f64, Logical>) {
    let outputs: Vec<Output> = state.scene.outputs().to_vec();
    for o in &outputs {
        let (pointer, _) = crate::console::pointer::drawn_on(state, o, pointer);
        let shown = match screen_of(o) {
            Some(Screen::Monitor(head)) => (state.backend.as_ref())
                .and_then(|b| b.surfaces.get(&head))
                .map(|s| s.pointer_shown),
            Some(Screen::Virtual) => Some(crate::virtualout::pointer_shown(state, o)),
            None => None,
        };
        let wanted = shown.is_some_and(|shown| {
            pointer_ask_renders(
                reprisescene::output_rect(o),
                pointer,
                shown,
                state.magnifier.zooms(o),
            )
        });
        if wanted {
            request(state, o, Ask::Pointer);
        }
    }
}

/// Whether an `Ask::Pointer` on `output` brings a frame (and `State::settle_moves` with it): its
/// monitor is lit and the session's, or it is a virtual screen a capture shows.
pub fn draws_pointer_frames(state: &State, output: &Output) -> bool {
    match screen_of(output) {
        Some(Screen::Monitor(head)) => state.backend.as_ref().is_some_and(|b| {
            b.session.is_active()
                && b.devices.of(head).is_some_and(|d| !d.dead)
                && b.surfaces.get(&head).is_some_and(|s| !s.hw.off)
        }),
        Some(Screen::Virtual) => crate::virtualout::captured(state, output),
        None => false,
    }
}

/// The outputs a new cursor image changes: those whose last frame drew the cursor and those a
/// zoom follows it on. An output the pointer just reached has a pointer ask pending
/// (`schedule_pointer`), whose frame draws the image as it is by then. Reads no pointer state:
/// smithay sets the cursor from inside the pointer's lock.
pub fn cursor_outputs(state: &State) -> Vec<Output> {
    let backend = state.backend.as_ref();
    let shown = |o: &Output| match screen_of(o) {
        Some(Screen::Monitor(head)) => {
            (backend.and_then(|b| b.surfaces.get(&head))).is_some_and(|s| s.pointer_shown)
        }
        Some(Screen::Virtual) => crate::virtualout::pointer_shown(state, o),
        None => false,
    };
    let outputs = state.scene.outputs().iter();
    outputs
        .filter(|o| shown(o) || state.magnifier.zooms(o))
        .cloned()
        .collect()
}

pub fn schedule_all(state: &mut State, ask: Ask) {
    let outputs: Vec<Output> = state.scene.outputs().to_vec();
    schedule_on(state, &outputs, ask);
}

pub fn schedule_on(state: &mut State, outputs: &[Output], ask: Ask) {
    // A scene change may move, map, restate or refocus a window (`refresh_toplevels`).
    if ask == Ask::Scene {
        state.toplevels.dirty = true;
    }
    for o in outputs {
        request(state, o, ask);
    }
}
