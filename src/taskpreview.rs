//! The task button's preview panel on the scene graph. With `[previews] taskbar` on, resting the
//! pointer on a task button for the tooltip delay opens a `reprisekit::controls::taskpreview` panel on
//! the menu layer, its edge on the taskbar's on the screen side, with each window behind the button
//! shown live (`livepreview`). It replaces the button's text tip. The panel stays while the pointer is
//! on the button, the panel or the bar between them, moves at once to another task button the
//! pointer reaches, over the bar's empty rows and the gaps between buttons too, and goes when the
//! pointer leaves them or anything is pressed. The hovered cell shows a close button: a left click on
//! it closes that window, elsewhere on a cell it activates the window. The popup is laid out and drawn
//! in the look's own way (`interfaces::task_preview_grid`, `interfaces::draw_task_preview`); under
//! glass its canvas reaches over a shadow round the panel and the panel shows the blurred backdrop
//! (`glass::Backdrop`). Resting on a cell peeks at its window (`peek`); the peek holds across the gaps
//! between cells and ends when the pointer leaves the panel. The lock hides it, and none opens while locked.
//! The taskbar's keyboard focus (`barkeys`) on a task button shows its panel after the same delay, and that panel stays
//! until the focus moves on, whatever the pointer does. Enter on a group opens the panel at once with the arrows
//! (`open_keys`): they move the hot cell, Enter brings its window up, Delete closes it, Escape goes back to the button.
//! Closing a window (its close box or Delete) keeps the panel up: it shows the button's other windows once the
//! window goes, and goes with the last one, when no one button holds the rest (`when_full` split the group), or when a
//! window of its program maps while one it closed is still here, as a save prompt does.
//! Under Onyx (`interfaces::onyx_previews`) the panel is sized to its window's picture and leaves the title out; a
//! one-window panel shows the title in a tip over it once it has stayed up `TITLE_TIP_MS`.
//! A window with a media player (`previewmedia`) gets Previous, Play or Pause, and Next under its picture, greyed where
//! the player can't; a click presses the player and the panel stays. With the arrows, Tab steps through the hot
//! cell's buttons, Enter and Space press the one focused and Escape goes back to the cell. On a one-window panel shown
//! for the bar's focus, Tab from the button steps onto its buttons (`tab_in`), and Tab past the last goes on along the
//! bar. The buttons follow the
//! players while the panel is up, and a window gaining its first player or losing its last lays the panel out again.
//! With `[effects] preview_fade` the panel fades in as it opens and out as it goes, its pictures still live. Moving to
//! another button on the same screen glides it there (`GlideFrame`): one frame moves and resizes from the drawn place and
//! size to the new panel's, the old cells fading out inside it as the new ones fade in, each centred in the frame and
//! cut to it. The new panel takes the pointer at its own place from the start. A panel going takes no input and stays
//! on the scene until it has faded (`leaving`).

use std::time::{Duration, Instant};

use reprisekit::{
    anim::{self, Ease, HoverFade, RectGlide},
    controls::taskpreview::{self, Cell, Grid, Media, PanelKey, TaskPreviewLayout},
    controls::volumepopup::{NowPlaying, Transport},
    interfaces,
    pointer::Pointer,
    taskbar::{AlongTasks, Edge},
};
use reprisescene::{BufferId, Input, RectId, TreeId};
use smithay::{
    output::Output,
    reexports::calloop::{
        RegistrationToken,
        timer::{TimeoutAction, Timer},
    },
    utils::Rectangle,
};

use crate::{
    barplace::BarPlacement,
    compositor::{SceneOwner, State},
    glass::{self, Backdrop, Pane, PaneShape},
    livepreview::{Framing, ThumbId},
    output::upload_scaled,
    peek::{self, PeekTarget},
    raster::{Canvas, Rect},
    taskbar::{TaskKey, TaskbarHit},
    window::WindowId,
};

const SHOW_MS: u64 = reprisekit::controls::tooltip::SHOW_MS as u64;
const TITLE_TIP_MS: u64 = 1500;
/// Between Onyx's title tip and the top of its panel.
const TITLE_TIP_GAP: i32 = 2;
const SMALL_ICON: i32 = 16;
const WELL_ICON: i32 = 32;
const FADE_IN_MS: u32 = 150;
const FADE_OUT_MS: u32 = 150;
/// The frame's glide to the next button's panel, and the cross-fade of the cells in it.
const GLIDE_MS: u32 = 160;
const GLIDE_EASE: Ease = Ease::OutCubic;

#[derive(Default)]
pub struct TaskPreviewView {
    timer: Option<RegistrationToken>,
    /// Shows the shown panel's title tip (`TITLE_TIP_MS`).
    tip_timer: Option<RegistrationToken>,
    /// The task button waiting for its panel: its bar and index.
    pending: Option<(TreeId, usize)>,
    shown: Option<Panel>,
    peeking: bool,
    /// The windows of the `pending` button a live picture showed when it armed (a closing overview
    /// or 3D switcher): they stay awake (`State::mark_suspended`) until the panel shows them or the
    /// wait ends.
    awake: Vec<WindowId>,
    /// The pictures `hold` took out of the panel and the windows it kept awake, until `release`.
    held: Vec<ThumbId>,
    held_awake: Vec<WindowId>,
    /// The panel tree `held` was drawn in.
    held_from: Option<TreeId>,
    /// The task button last pressed with the pointer, by its bar and key so it is followed through any
    /// change to the row: its panel waits until the pointer leaves it.
    pressed: Option<(TreeId, TaskKey<WindowId>)>,
    /// The pending or shown panel follows the taskbar's keyboard focus (`focus`): the pointer leaving
    /// takes it down no more.
    keyed: bool,
    leaving: Vec<Leaving>,
    frame: Option<GlideFrame>,
    /// Windows the panel asked to close that are still here: a box one of them maps (a save
    /// prompt) takes the panel down. Cleared when the panel goes.
    closing: Vec<WindowId>,
    /// Windows [`window_gone`] took off the shown panel, until the bars redraw ([`bars_redrawn`]).
    gone: Vec<WindowId>,
}

/// A panel taken down and fading out, its pictures live until it has faded.
struct Leaving {
    tree: TreeId,
    inner: TreeId,
    output: Output,
    rect: Rect,
    windows: Vec<WindowId>,
    fade: HoverFade,
    thumbs: Vec<ThumbId>,
    /// Its cells ride in the frame: `fade` is theirs, under the frame's.
    framed: bool,
}

/// The panel's frame while it glides between buttons: its glass and edge, drawn afresh at each
/// size and scale it passes, under the framed panels' cells. Its fade is the whole panel's.
struct GlideFrame {
    tree: TreeId,
    glass_tree: TreeId,
    glass: Backdrop,
    buffer: BufferId,
    output: Output,
    grid: Grid,
    /// Where it glides to, edge by edge, so edges two panels share hold still.
    to: Rect,
    glide: RectGlide,
    /// The rect and scale last drawn.
    drawn: Option<(Rect, i32)>,
    fade: HoverFade,
}

impl GlideFrame {
    fn at(&self, now: Instant) -> Rect {
        self.glide.rect(self.to, 1, now)
    }

    fn glided(&self, now: Instant) -> bool {
        self.glide.settled(now)
    }

    /// Glides from `from` to `to`, starting at `now`.
    fn aim(&mut self, from: Rect, to: Rect, now: Instant) {
        self.to = to;
        self.glide = RectGlide::new(anim::edges(from), now, GLIDE_MS, GLIDE_EASE);
    }
}

struct Panel {
    /// The bar (`Bar::tree`) and button it belongs to, and the bar's output.
    bar: TreeId,
    button: usize,
    output: Output,
    windows: Vec<WindowId>,
    layout: TaskPreviewLayout,
    /// In `layers.menu`, tagged `SceneOwner::TaskPreview`, at the panel's top-left: `inner`, then Onyx's title tip,
    /// or while framed the node taking the pointer (`input`).
    tree: TreeId,
    /// The glass tree (when drawn translucent), the canvas, then the pictures; offset and taking no input while
    /// framed.
    inner: TreeId,
    glass_tree: TreeId,
    buffer: BufferId,
    thumbs: Vec<Option<ThumbId>>,
    hot: Option<usize>,
    /// The panel has the arrows (`open_keys`), `hot` the keyboard's cell.
    keys: bool,
    /// The keyboard reached the one window's media buttons with Tab from its task button (`tab_in`):
    /// keys past them go back to the bar.
    media_only: bool,
    /// Each window's player by bus name, and what its buttons show.
    players: Vec<Option<(String, NowPlaying)>>,
    /// The media button the pointer is on or holds, by cell.
    ptr: Pointer<(usize, Transport)>,
    /// The hot cell's media button with the keyboard, after Tab.
    media_focus: Option<Transport>,
    /// Onyx's title tip over a one-window panel, once shown.
    tip: Option<BufferId>,
    /// The whole panel's fade, or while `framed` its cells' under the frame's.
    fade: HoverFade,
    /// Its cells ride in the gliding frame, drawn without glass or edge.
    framed: bool,
    /// While framed and shown: the node taking the pointer on the panel's own place.
    input: Option<RectId>,
}

impl Panel {
    fn now_playing(&self) -> Vec<Option<NowPlaying>> {
        (self.players.iter())
            .map(|p| p.as_ref().map(|(_, np)| np.clone()))
            .collect()
    }

    /// The media button under the pointer at `at`, in layout coordinates.
    fn media_at(&self, at: (f64, f64)) -> Option<(usize, Transport)> {
        let r = self.layout.rect;
        let (x, y) = (at.0.floor() as i32 - r.x, at.1.floor() as i32 - r.y);
        taskpreview::media_hit(&self.layout, &self.now_playing(), x, y)
    }
}

/// The pointer is over `hit` on bar `bar`. Between a shown panel and its button (`bridged`) the panel stays, whatever button the pointer crosses there. Elsewhere a task button starts the delay, or takes over a panel at once, except the one just pressed (`pressed`); anything else on the bar takes it down, but for the bar's empty rows along the task buttons (`open_along`).
pub fn hover(state: &mut State, bar: TreeId, hit: TaskbarHit) {
    arm(state, bar, hit, false);
}

/// The taskbar's keyboard focus moved to `at` on bar `bar`: a task button arms its panel as a resting
/// pointer does; anything else takes the panel down.
pub fn focus(state: &mut State, bar: TreeId, at: TaskbarHit) {
    state.task_preview.pressed = None;
    match at {
        TaskbarHit::Task(_) if state.config.previews.taskbar => arm(state, bar, at, true),
        _ => hide(state),
    }
}

/// The task button whose panel shows or waits to show.
#[cfg(test)]
pub(crate) fn armed_for(state: &State) -> Option<(TreeId, usize)> {
    let v = &state.task_preview;
    v.shown.as_ref().map(|p| (p.bar, p.button)).or(v.pending)
}

/// The window of `cell` on the shown panel.
pub(crate) fn cell_window(state: &State, cell: usize) -> Option<WindowId> {
    (state.task_preview.shown.as_ref()).and_then(|p| p.windows.get(cell).copied())
}

/// The screen point at the centre of `w`'s cell on the shown panel.
#[cfg(test)]
pub(crate) fn cell_centre(state: &State, w: WindowId) -> Option<(f64, f64)> {
    let p = state.task_preview.shown.as_ref()?;
    let k = p.windows.iter().position(|&x| x == w)?;
    let (r, c) = (p.layout.rect, p.layout.cells[k]);
    Some((
        f64::from(r.x + c.x + c.width / 2),
        f64::from(r.y + c.y + c.height / 2),
    ))
}

/// The taskbar lost the keyboard: a panel its focus armed goes.
pub fn keys_gone(state: &mut State) {
    if state.task_preview.keyed {
        hide(state);
    }
}

fn arm(state: &mut State, bar: TreeId, hit: TaskbarHit, keys: bool) {
    stop_peek(state);
    let target = match hit {
        _ if !keys && bridged(state, bar) => {
            hover_panel(state, None);
            return;
        }
        TaskbarHit::Task(i) if state.config.previews.taskbar => (bar, i),
        TaskbarHit::Nothing => match open_along(state, bar) {
            Some(AlongTasks::Button(i)) => (bar, i),
            Some(AlongTasks::Gap) => {
                hover_panel(state, None);
                return;
            }
            None => {
                leave(state);
                return;
            }
        },
        _ => {
            leave(state);
            return;
        }
    };
    let pressed = state.task_preview.pressed.filter(|&(b, _)| b == bar);
    let slots = state
        .bar(bar)
        .map(|b| b.slots.as_slice())
        .unwrap_or_default();
    if pressed.is_some_and(|(_, key)| crate::taskbar::find_task(slots, &key) == Some(target.1)) {
        return;
    }
    state.task_preview.pressed = None;
    let v = &state.task_preview;
    let shown = v.shown.as_ref().map(|p| (p.bar, p.button));
    if shown == Some(target) || v.pending == Some(target) {
        state.task_preview.keyed |= keys;
        return;
    }
    state.task_preview.keyed = keys;
    if shown.is_some() {
        show(state, target.0, target.1);
        return;
    }
    let slot = state.bar(target.0).and_then(|b| b.slots.get(target.1));
    let awake = (slot
        .map(|s| s.windows.as_slice())
        .unwrap_or_default()
        .iter())
    .copied()
    .filter(|&w| state.live_previews.shows(w))
    .collect();
    let was = std::mem::replace(&mut state.task_preview.awake, awake);
    state.task_preview.pending = Some(target);
    disarm(state);
    resuspend(state, was);
    let token = state.handle.insert_source(
        Timer::from_duration(Duration::from_millis(SHOW_MS)),
        |_, _, state| {
            state.task_preview.timer = None;
            rested(state);
            TimeoutAction::Drop
        },
    );
    match token {
        Ok(t) => state.task_preview.timer = Some(t),
        Err(e) => log::warn!("task preview timer: {}", e.error),
    }
}

/// The rest timer ran out: the pending button's panel shows.
fn rested(state: &mut State) {
    let awake = std::mem::take(&mut state.task_preview.awake);
    if let Some((bar, i)) = state.task_preview.pending.take() {
        show(state, bar, i);
    }
    resuspend(state, awake);
}

/// With a pointer's panel shown on bar `bar`, where the pointer lies along its task buttons, so the
/// pointer crossing the bar's empty rows or a gap to the next button switches the panel at once.
fn open_along(state: &State, bar: TreeId) -> Option<AlongTasks> {
    let v = &state.task_preview;
    v.shown.as_ref().filter(|p| p.bar == bar && !v.keyed)?;
    let b = state.bar(bar)?;
    let (at, o) = (state.drag_point(), state.bar_drawn(&b.output).shown);
    b.layout
        .along_tasks(at.x.floor() as i32 - o.x, at.y.floor() as i32 - o.y)
}

/// Whether the pointer is on bar `bar` between the shown panel's button and the panel
/// (`TaskPreviewLayout::bridges`), with the panel following the pointer.
pub(crate) fn bridged(state: &State, bar: TreeId) -> bool {
    let at = state.drag_point();
    let v = &state.task_preview;
    (v.shown.as_ref())
        .filter(|p| p.bar == bar && !v.keyed)
        .is_some_and(|p| p.layout.bridges(at.x.floor() as i32, at.y.floor() as i32))
}

pub fn hover_panel(state: &mut State, cell: Option<usize>) {
    let at = state.drag_point();
    let Some(p) = state.task_preview.shown.as_mut() else {
        return;
    };
    let window = cell.and_then(|i| p.windows.get(i).copied());
    let over = cell.and(p.media_at((at.x, at.y)));
    let lit = p.ptr.motion(over);
    if p.hot != cell {
        p.hot = cell;
        p.media_focus = None;
        redraw(state);
    } else if lit {
        redraw(state);
    }
    match window {
        Some(w) => {
            state.task_preview.peeking = true;
            peek::hover(state, PeekTarget::Window(w));
        }
        None if !state.peek.active() => stop_peek(state),
        None => {}
    }
}

fn stop_peek(state: &mut State) {
    if std::mem::take(&mut state.task_preview.peeking) {
        peek::leave(state);
    }
}

fn disarm(state: &mut State) {
    if let Some(t) = state.task_preview.timer.take() {
        state.handle.remove(t);
    }
}

/// Under Onyx, show the shown one-window panel's title in a tip over it after `TITLE_TIP_MS`.
fn arm_title_tip(state: &mut State) {
    let one = (state.task_preview.shown.as_ref()).is_some_and(|p| p.windows.len() == 1);
    if !one || !interfaces::onyx_previews(&state.config.theme, &state.config.glass) {
        return;
    }
    let token = state.handle.insert_source(
        Timer::from_duration(Duration::from_millis(TITLE_TIP_MS)),
        |_, _, state| {
            state.task_preview.tip_timer = None;
            draw_title_tip(state);
            TimeoutAction::Drop
        },
    );
    match token {
        Ok(t) => state.task_preview.tip_timer = Some(t),
        Err(e) => log::warn!("task preview title timer: {}", e.error),
    }
}

/// The shown panel's title tip, centred over the panel (under it below a top bar), drawn again
/// for a new title.
fn draw_title_tip(state: &mut State) {
    let Some(p) = state.task_preview.shown.as_ref() else {
        return;
    };
    let Some(title) = p
        .windows
        .first()
        .and_then(|&w| state.win(w))
        .map(|w| w.shown_title())
    else {
        return;
    };
    let target = state.target_at(Some(&p.output));
    let scale = target.scale();
    let theme = state.config.theme.scaled(scale);
    let canvas =
        reprisekit::controls::tooltip::draw_tip(&theme, state.text.for_target(target), &title);
    let (w, h) = (
        (canvas.width as i32 + scale - 1) / scale,
        (canvas.height as i32 + scale - 1) / scale,
    );
    let r = p.layout.rect;
    let y = match p.layout.edge {
        Edge::Top => r.height + TITLE_TIP_GAP,
        _ => -h - TITLE_TIP_GAP,
    };
    let (tree, tip) = (p.tree, p.tip);
    let was = state.scene.outputs_of(tree);
    let buffer = tip.unwrap_or_else(|| {
        let b = state.scene.buffer_create(tree);
        state.scene.set_input(b, Input::Passthrough);
        b
    });
    state.scene.set_position(buffer, (r.width - w) / 2, y);
    upload_scaled(&mut state.scene, buffer, &canvas, scale);
    if let Some(p) = state.task_preview.shown.as_mut() {
        p.tip = Some(buffer);
    }
    state.redraw_nodes(was, &[tree.into()]);
}

pub fn hit(state: &State, lx: f64, ly: f64) -> Option<usize> {
    let p = state.task_preview.shown.as_ref()?;
    let r = p.layout.rect;
    taskpreview::hit(&p.layout, lx.floor() as i32 - r.x, ly.floor() as i32 - r.y)
}

/// A left press on the panel, on `cell`: a media button holds until the release (`media_release`), a greyed one
/// does nothing; its close button closes its window as [`pick`] does, elsewhere activates it and the panel goes.
pub fn clicked(state: &mut State, cell: Option<usize>) {
    if media_press(state) {
        return;
    }
    let Some((i, p)) = cell.zip(state.task_preview.shown.as_ref()) else {
        hide(state);
        return;
    };
    let Some(w) = p.windows.get(i).copied() else {
        hide(state);
        return;
    };
    let r = p.layout.rect;
    let at = state.pointer_location();
    let (cx, cy) = (at.x.floor() as i32, at.y.floor() as i32);
    let on_close = taskpreview::close_hit(&p.layout, p.hot, cx - r.x, cy - r.y) == Some(i);
    pick(state, w, on_close);
}

/// A left press on a media button: true when the pointer is on one, which holds it if its player can do what it does.
fn media_press(state: &mut State) -> bool {
    let at = state.pointer_location();
    let Some(p) = state.task_preview.shown.as_mut() else {
        return false;
    };
    let Some((i, t)) = p.media_at((at.x, at.y)) else {
        return false;
    };
    if p.players[i].as_ref().is_some_and(|(_, np)| np.can(t)) && p.ptr.press(Some((i, t)), false) {
        state.interaction = crate::input::Interaction::PreviewPress;
        redraw(state);
    }
    true
}

/// The pointer moved with a media button held: it draws pushed while the pointer is on it.
pub fn media_drag(state: &mut State) {
    let at = state.pointer_location();
    let Some(p) = state.task_preview.shown.as_mut() else {
        return;
    };
    let over = p.media_at((at.x, at.y));
    if p.ptr.motion(over) {
        redraw(state);
    }
}

/// The held media button let go: over it, its player gets the press.
pub fn media_release(state: &mut State) {
    let Some(p) = state.task_preview.shown.as_mut() else {
        return;
    };
    let pressed = p.ptr.release();
    let call = pressed.and_then(|(i, t)| Some((p.players.get(i)?.as_ref()?.0.clone(), t)));
    if let Some((bus, t)) = call {
        crate::previewmedia::send(state, &bus, t);
    }
    redraw(state);
}

pub fn media_cancel(state: &mut State) {
    if let Some(p) = state.task_preview.shown.as_mut()
        && p.ptr.clear()
    {
        redraw(state);
    }
}

/// The players changed: the panel's buttons follow, and a panel whose windows gained their first player or lost
/// their last is laid out again.
pub fn players_changed(state: &mut State) {
    let Some(p) = state.task_preview.shown.as_ref() else {
        return;
    };
    let players = crate::previewmedia::players_of(state, &p.windows);
    let row = players.iter().any(Option::is_some);
    if row != p.layout.grid.media.is_some() {
        reshow(state);
        return;
    }
    let Some(p) = state.task_preview.shown.as_mut() else {
        return;
    };
    if players == p.players {
        return;
    }
    p.players = players;
    let hot_player = p.hot.and_then(|i| p.players.get(i)?.as_ref());
    let focus_kept = p
        .media_focus
        .zip(hot_player)
        .is_some_and(|(t, (_, np))| np.can(t));
    if !focus_kept {
        p.media_focus = None;
    }
    redraw(state);
}

/// Lay the shown panel out again on the same button, keeping its hot cell and keyboard; its pictures are held over
/// as `pick` holds them.
fn reshow(state: &mut State) {
    let Some(p) = state.task_preview.shown.as_ref() else {
        return;
    };
    let (bar, button, hot, keys) = (p.bar, p.button, p.hot, p.keys && !p.media_only);
    let fade = match &state.task_preview.frame {
        Some(f) if p.framed => f.fade,
        _ => p.fade,
    };
    let v = &mut state.task_preview;
    let kept = (std::mem::take(&mut v.closing), std::mem::take(&mut v.gone));
    hold(state);
    take_down(state, Down::AtOnce);
    (state.task_preview.closing, state.task_preview.gone) = kept;
    open(state, bar, button, Opening::Kept(fade));
    if let Some(p) = state.task_preview.shown.as_mut() {
        p.hot = hot.filter(|&h| h < p.windows.len());
        p.keys = keys;
    }
    redraw(state);
    release(state);
}

/// Close `w`, the panel staying up until it goes ([`window_gone`]); or take the panel down and
/// bring `w` up.
pub(crate) fn pick(state: &mut State, w: WindowId, close: bool) {
    if close {
        state.task_preview.closing.push(w);
        state.close_from_outside(&[w]);
        return;
    }
    hold(state);
    state.after_peek(|state| {
        hide(state);
        if state.task_windows().contains(&w) {
            state.bring_up(w);
        }
    });
    release(state);
}

/// Window `w` mapped: while the shown panel waits on a window it asked to close, a managed
/// window of that window's program (a save prompt) takes the panel down. An override-redirect
/// popup or another program's window leaves it up.
pub fn window_mapped(state: &mut State, w: WindowId) {
    let managed = (state.win(w)).is_some_and(|x| x.mapped && !x.override_redirect);
    if managed && closing_program(state, w) {
        hide(state);
    }
}

/// End Program opens over `w`, a window that did not answer its close: the box belongs to the
/// closing program, so it takes the panel down as its save prompt would.
pub fn end_program_opened(state: &mut State, w: WindowId) {
    if closing_program(state, w) {
        hide(state);
    }
}

/// Whether the shown panel waits on a window it asked to close of `w`'s program.
fn closing_program(state: &State, w: WindowId) -> bool {
    let v = &state.task_preview;
    v.shown.as_ref().is_some_and(|p| {
        (p.windows.iter()).any(|&c| v.closing.contains(&c) && state.same_program_as(w, c))
    })
}

/// `w` went away, inside [`State::hold_taskbars`]: a panel showing it goes with its last window,
/// else waits for the bars to redraw ([`bars_redrawn`]).
pub fn window_gone(state: &mut State, w: WindowId) {
    state.task_preview.closing.retain(|&c| c != w);
    let v = &mut state.task_preview;
    let Some(p) = v.shown.as_ref() else {
        return;
    };
    if !p.windows.contains(&w) {
        return;
    }
    v.gone.push(w);
    if p.framed || p.windows.iter().all(|x| v.gone.contains(x)) {
        hide(state);
    }
}

/// The bars redrew: a panel that lost windows ([`window_gone`]) shows the rest over the button now
/// holding them all, or goes when no one button does (`when_full` split the group).
pub fn bars_redrawn(state: &mut State) {
    let gone = std::mem::take(&mut state.task_preview.gone);
    let Some(p) = state
        .task_preview
        .shown
        .as_ref()
        .filter(|_| !gone.is_empty())
    else {
        return;
    };
    let rest: Vec<WindowId> = (p.windows.iter())
        .filter(|x| !gone.contains(x))
        .copied()
        .collect();
    let (bar, hot) = (p.bar, p.hot.map(|h| (h, p.windows.get(h).copied())));
    let button = (state.bar(bar))
        .and_then(|b| (b.slots.iter()).position(|s| rest.iter().all(|x| s.windows.contains(x))));
    let Some(button) = button.filter(|_| !rest.is_empty()) else {
        hide(state);
        return;
    };
    state.task_preview.shown.as_mut().expect("shown").button = button;
    reshow(state);
    let Some(p) = state.task_preview.shown.as_ref() else {
        return;
    };
    let cell = if p.keys {
        hot.and_then(|(at, was)| {
            let kept = was.and_then(|x| p.windows.iter().position(|&y| y == x));
            kept.or(Some(at.min(p.windows.len().saturating_sub(1))))
        })
    } else {
        let at = state.drag_point();
        hit(state, at.x, at.y)
    };
    hover_panel(state, cell);
}

/// Enter on group button `i` of bar `bar`: its panel shows at once and takes the arrows, `start`'s
/// cell hot. False when no panel shows.
pub fn open_keys(state: &mut State, bar: TreeId, i: usize, start: Option<WindowId>) -> bool {
    let shown = state.task_preview.shown.as_ref().map(|p| (p.bar, p.button));
    if shown != Some((bar, i)) {
        let awake = std::mem::take(&mut state.task_preview.awake);
        show(state, bar, i);
        resuspend(state, awake);
    }
    let v = &mut state.task_preview;
    let Some(p) = v.shown.as_mut() else {
        return false;
    };
    v.keyed = true;
    p.keys = true;
    let at = (p.windows.iter()).position(|&w| Some(w) == start);
    hover_panel(state, Some(at.unwrap_or(0)));
    crate::access::touch(state);
    true
}

/// Whether the panel has the arrows (`open_keys`).
pub fn has_keys(state: &State) -> bool {
    (state.task_preview.shown.as_ref()).is_some_and(|p| p.keys)
}

/// Tab from the taskbar's focus on a task button whose shown panel holds one window with a player: the
/// keyboard steps onto the first media button it can press. False when there is none.
pub fn tab_in(state: &mut State) -> bool {
    let v = &state.task_preview;
    let Some(p) = (v.shown.as_ref()).filter(|p| v.keyed && !p.keys && p.windows.len() == 1) else {
        return false;
    };
    let Some(t) = (p.players.first().and_then(Option::as_ref))
        .and_then(|(_, np)| taskpreview::media_step(np, None, false))
    else {
        return false;
    };
    if let Some(p) = state.task_preview.shown.as_mut() {
        p.keys = true;
        p.media_only = true;
    }
    hover_panel(state, Some(0));
    set_media_focus(state, Some(t));
    crate::access::touch(state);
    true
}

/// The keyboard leaves the media buttons `tab_in` reached for their task button.
fn tab_out(state: &mut State) {
    if let Some(p) = state.task_preview.shown.as_mut() {
        p.keys = false;
        p.media_only = false;
        p.media_focus = None;
    }
    hover_panel(state, None);
    redraw(state);
    crate::access::touch(state);
}

/// Key `sym` for the panel with the arrows; false when it has none, and the taskbar takes the key.
pub fn key(state: &mut State, sym: u32) -> bool {
    let Some(p) = state.task_preview.shown.as_ref().filter(|p| p.keys) else {
        return false;
    };
    if p.media_only {
        return media_key(state, sym);
    }
    let at = p.hot.unwrap_or(0);
    let w = p.windows.get(at).copied();
    let player = p.players.get(at).cloned().flatten();
    let focus = p.media_focus;
    match taskpreview::key(&p.layout, at, sym) {
        None => {}
        Some(PanelKey::To(n)) => {
            set_media_focus(state, None);
            hover_panel(state, Some(n));
        }
        Some(PanelKey::Activate) => match (focus, player) {
            (Some(t), Some((bus, np))) => {
                if np.can(t) {
                    crate::previewmedia::send(state, &bus, t);
                }
            }
            _ => w.into_iter().for_each(|w| pick(state, w, false)),
        },
        Some(PanelKey::Close) => w.into_iter().for_each(|w| pick(state, w, true)),
        Some(PanelKey::Back) if focus.is_some() => set_media_focus(state, None),
        Some(PanelKey::Back) => hide(state),
        Some(PanelKey::Tab { back }) => {
            if let Some((_, np)) = player {
                set_media_focus(state, taskpreview::media_step(&np, focus, back));
            }
        }
    }
    true
}

/// Key `sym` on the media buttons `tab_in` reached: Enter and Space press the one focused, Tab and
/// Shift+Tab step, Escape or Shift+Tab before the first goes back to the button. Tab past the last
/// and any other key go back to the bar, which takes the key (false).
fn media_key(state: &mut State, sym: u32) -> bool {
    let Some(p) = state.task_preview.shown.as_ref() else {
        return false;
    };
    let player = p.players.first().cloned().flatten();
    let (Some(focus), Some((bus, np))) = (p.media_focus, player) else {
        tab_out(state);
        return false;
    };
    match taskpreview::key(&p.layout, 0, sym) {
        Some(PanelKey::Activate) => {
            if np.can(focus) {
                crate::previewmedia::send(state, &bus, focus);
            }
            true
        }
        Some(PanelKey::Tab { back }) => match taskpreview::media_step(&np, Some(focus), back) {
            Some(t) => {
                set_media_focus(state, Some(t));
                true
            }
            None => {
                tab_out(state);
                back
            }
        },
        Some(PanelKey::Back) => {
            tab_out(state);
            true
        }
        _ => {
            tab_out(state);
            false
        }
    }
}

fn set_media_focus(state: &mut State, t: Option<Transport>) {
    let Some(p) = state.task_preview.shown.as_mut() else {
        return;
    };
    if p.media_focus != t {
        p.media_focus = t;
        redraw(state);
    }
}

/// Take the panel's pictures, and the windows a pending panel keeps awake, out of it before
/// something that takes it down and may bring one of its windows up; `release` drops them after,
/// so a minimized window is never suspended in between.
pub fn hold(state: &mut State) {
    release(state);
    let v = &mut state.task_preview;
    v.held_awake = std::mem::take(&mut v.awake);
    if let Some(p) = v.shown.as_mut() {
        v.held = p.thumbs.drain(..).flatten().collect();
        v.held_from = Some(p.tree);
    }
}

pub fn release(state: &mut State) {
    let v = &mut state.task_preview;
    let held = std::mem::take(&mut v.held);
    let from = v.held_from.take();
    // Held pictures drawn in a panel still fading out stay until it has faded.
    match (v.leaving.iter_mut()).find(|l| Some(l.tree) == from) {
        Some(l) => l.thumbs.extend(held),
        None => held.into_iter().for_each(|id| state.thumb_drop(id)),
    }
    let awake = std::mem::take(&mut state.task_preview.held_awake);
    resuspend(state, awake);
}

/// `windows` stopped waiting for the panel: each nothing else shows is suspended again.
fn resuspend(state: &mut State, windows: Vec<WindowId>) {
    for w in windows {
        if state.mark_suspended(w) {
            state.send_configure(w);
        }
    }
}

/// A pointer press on task button `i` of bar `bar`: its panel stays down until the pointer has
/// left the button, so a pointer resting where it clicked brings none back.
pub fn pressed(state: &mut State, bar: TreeId, i: usize) {
    let key = state
        .bar(bar)
        .and_then(|b| crate::taskbar::task_key(&b.slots, i));
    state.task_preview.pressed = key.map(|k| (bar, k));
}

/// The pointer is off the task buttons and the panel: as `hide`, and the pressed button shows its
/// panel again on the next rest. A panel the taskbar's keyboard focus armed stays.
pub fn leave(state: &mut State) {
    state.task_preview.pressed = None;
    if !state.task_preview.keyed {
        hide(state);
    } else if !has_keys(state) {
        hover_panel(state, None);
        stop_peek(state);
    }
}

/// Take the panel down and forget a button waiting for one. `leave` calls it on every pointer motion
/// off the task buttons, so with no panel, button or peek it touches nothing.
pub fn hide(state: &mut State) {
    take_down(state, Down::Fade);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Down {
    AtOnce,
    /// Fading out while `preview_fade` is on.
    Fade,
    /// Its cells fading out in the frame, which glides on to the next panel.
    Glide,
}

/// `hide`, the panel going as `down` says; on an output that is gone, at once.
fn take_down(state: &mut State, down: Down) {
    state.task_preview.closing.clear();
    state.task_preview.gone.clear();
    let v = &state.task_preview;
    if v.pending.is_none() && v.shown.is_none() && !v.peeking {
        return;
    }
    stop_peek(state);
    state.task_preview.pending = None;
    disarm(state);
    if let Some(t) = state.task_preview.tip_timer.take() {
        state.handle.remove(t);
    }
    let awake = std::mem::take(&mut state.task_preview.awake);
    resuspend(state, awake);
    let Some(p) = state.task_preview.shown.take() else {
        return;
    };
    let now = Instant::now();
    let down = match down {
        _ if !state.scene.outputs().contains(&p.output) => Down::AtOnce,
        Down::Fade if !state.config.effects.preview_fade => Down::AtOnce,
        d => d,
    };
    let framed = p.framed;
    let mut leaving = Leaving {
        tree: p.tree,
        inner: p.inner,
        output: p.output,
        rect: p.layout.rect,
        windows: p.windows,
        fade: p.fade,
        thumbs: p.thumbs.into_iter().flatten().collect(),
        framed,
    };
    match down {
        Down::AtOnce => {
            if framed {
                end_frame(state);
            }
            leaving.fade.set(false, now, 0, 0);
        }
        // The cells keep their own fade: the frame fades them out with it.
        Down::Fade if framed => match state.task_preview.frame.as_mut() {
            Some(f) => f.fade.set(false, now, FADE_IN_MS, FADE_OUT_MS),
            None => {
                debug_assert!(false, "a framed panel rides in a frame");
                leaving.fade.set(false, now, FADE_IN_MS, FADE_OUT_MS);
            }
        },
        Down::Fade => leaving.fade.set(false, now, FADE_IN_MS, FADE_OUT_MS),
        Down::Glide => leaving.fade.set(false, now, GLIDE_MS, GLIDE_MS),
    }
    if leaving.fade.settled(now) && !leaving.fade.lit() {
        drop_leaving(state, leaving);
    } else {
        state.scene.set_input(leaving.tree, Input::Passthrough);
        state.task_preview.leaving.push(leaving);
        state.animate(crate::animclock::Anim::PreviewFade);
    }
    crate::access::touch(state);
    crate::autohideview::poke(state);
}

/// (in, out) of the panel's fade: both 0, at once, while `preview_fade` is off.
fn fade_ms(state: &State) -> (u32, u32) {
    if state.config.effects.preview_fade {
        (FADE_IN_MS, FADE_OUT_MS)
    } else {
        (0, 0)
    }
}

fn drop_leaving(state: &mut State, l: Leaving) {
    for id in l.thumbs {
        state.thumb_drop(id);
    }
    state.destroy_redrawn(l.tree);
}

/// The fade of a panel opening at `rect` on `output` for `windows`, taking `ms` each way: on from
/// the same panel fading out, which it returns for the caller to drop once its own pictures exist,
/// else from nothing.
fn fade_in(
    state: &mut State,
    output: &Output,
    rect: Rect,
    windows: &[WindowId],
    (in_ms, out_ms): (u32, u32),
) -> (HoverFade, Option<Leaving>) {
    let v = &mut state.task_preview;
    let same = (v.leaving.iter())
        .position(|l| l.rect == rect && l.output == *output && l.windows == windows);
    let old = same.map(|k| v.leaving.remove(k));
    let mut fade = old.as_ref().map(|l| l.fade).unwrap_or_default();
    fade.set(true, Instant::now(), in_ms, out_ms);
    (fade, old)
}

/// Whether showing button `i` of `bar` glides the shown panel there rather than fading it out.
fn glides(state: &State, bar: TreeId, i: usize) -> bool {
    let output = state.bar(bar).map(|b| &b.output);
    let elsewhere = |p: &Panel| Some(&p.output) == output && (p.bar, p.button) != (bar, i);
    state.config.effects.preview_fade
        && (state.task_preview.shown.as_ref()).is_some_and(elsewhere)
        && output.is_some_and(|o| state.scene.outputs().contains(o))
}

/// Glides the shown panel to button `i`'s: its cells fade out in the frame, from where the frame
/// is drawn, as the new panel's fade in.
fn glide(state: &mut State, bar: TreeId, i: usize) {
    let now = Instant::now();
    let unframed = (state.task_preview.shown.as_ref()).is_some_and(|p| !p.framed);
    if unframed {
        enframe(state, now);
    }
    take_down(state, Down::Glide);
    open(state, bar, i, Opening::Framed);
    let to = (state.task_preview.shown.as_ref()).map(|p| (p.layout.rect, p.layout.grid));
    if let Some(f) = state.task_preview.frame.as_mut() {
        match to {
            Some((to, grid)) => {
                let from = f.drawn.map_or_else(|| f.at(now), |(r, _)| r);
                f.aim(from, to, now);
                f.grid = grid;
            }
            None => f.fade.set(false, now, FADE_IN_MS, FADE_OUT_MS),
        }
    }
    fade_step(state, now);
    state.animate(crate::animclock::Anim::PreviewFade);
}

/// Puts the shown panel's cells in a new frame at its place, which takes over its glass, edge and
/// fade. A frame still fading out from an earlier glide goes first.
fn enframe(state: &mut State, now: Instant) {
    end_frame(state);
    let Some(p) = state.task_preview.shown.as_mut() else {
        return;
    };
    let rect = p.layout.rect;
    let (fade, grid, output) = (p.fade, p.layout.grid, p.output.clone());
    let mut whole = HoverFade::default();
    whole.set(true, now, 0, 0);
    p.fade = whole;
    p.framed = true;
    let (old, glass_tree, tip) = (p.tree, p.glass_tree, p.tip.take());
    let scene = &mut state.scene;
    scene.destroy(glass_tree);
    if let Some(tip) = tip {
        scene.destroy(tip);
    }
    let tree = scene.tree_create(state.layers.menu);
    scene.place_below(tree, old);
    scene.set_data(tree, Some(SceneOwner::TaskPreview));
    scene.set_input(tree, Input::Passthrough);
    crate::glass::leave_out(scene, tree);
    crate::output::keep_on(scene, tree, &output);
    let glass_tree = scene.tree_create(tree);
    let buffer = scene.buffer_create(tree);
    let frame = GlideFrame {
        tree,
        glass_tree,
        glass: Backdrop::new(&state.glass),
        buffer,
        output,
        grid,
        to: rect,
        glide: RectGlide::new(anim::edges(rect), now, GLIDE_MS, GLIDE_EASE),
        drawn: None,
        fade,
    };
    state.task_preview.frame = Some(frame);
    redraw(state);
}

/// Draws the frame where its glide has reached at `now` and centres each framed panel's cells in
/// it; the frame's level, if there is one.
fn pose_frame(state: &mut State, now: Instant) -> Option<f32> {
    let mut f = state.task_preview.frame.take()?;
    let r = f.at(now);
    let scale = state.draw_scale_at(Some(&f.output)).max(1);
    if f.drawn.map(|(d, s)| (d.width, d.height, s)) != Some((r.width, r.height, scale)) {
        draw_frame(state, &mut f, r, scale);
    }
    state.scene.set_position(f.tree, r.x, r.y);
    f.drawn = Some((r, scale));
    let v = &state.task_preview;
    let shown = (v.shown.iter()).map(|p| (p.framed, p.inner, p.layout.rect));
    let leaving = (v.leaving.iter()).map(|l| (l.framed, l.inner, l.rect));
    let framed: Vec<_> = shown.chain(leaving).filter(|c| c.0).collect();
    for (_, inner, own) in framed {
        let at = (
            r.x + (r.width - own.width) / 2,
            r.y + (r.height - own.height) / 2,
        );
        let scene = &mut state.scene;
        scene.set_position(inner, at.0 - own.x, at.1 - own.y);
        let clip = Rectangle::new((r.x - at.0, r.y - at.1).into(), (r.width, r.height).into());
        scene.set_clip(inner, Some(clip));
    }
    state.redraw_nodes(vec![f.output.clone()], &[f.tree.into()]);
    let level = f.fade.level(now);
    state.task_preview.frame = Some(f);
    Some(level)
}

/// The frame's glass and edge at `r`'s size and output scale `scale`.
fn draw_frame(state: &mut State, f: &mut GlideFrame, r: Rect, scale: i32) {
    let theme = state.config.theme.scaled(scale);
    let layout = TaskPreviewLayout {
        rect: Rect::new(0, 0, r.width, r.height),
        button: Rect::new(0, 0, 0, 0),
        cells: Vec::new(),
        scale: 1,
        grid: f.grid,
        // The frame painters read no edge.
        edge: Edge::Bottom,
    };
    let area = layout.canvas();
    let device = layout.scaled(scale);
    let px = device.canvas();
    let mut canvas = Canvas::new(px.width.max(1) as u32, px.height.max(1) as u32);
    interfaces::draw_task_preview_frame(&mut canvas, &theme, &state.config.glass, &device);
    state.scene.set_position(f.buffer, area.x, area.y);
    upload_scaled(&mut state.scene, f.buffer, &canvas, scale);
    let pane = glass::wanted(&state.config).then(|| panel_pane(r.width, r.height, f.grid.corner));
    f.glass
        .set(&mut state.scene, &state.glass, f.glass_tree, pane);
}

/// Takes the frame down with every panel whose cells ride in it.
fn end_frame(state: &mut State) {
    let Some(f) = state.task_preview.frame.take() else {
        return;
    };
    let framed_shown = (state.task_preview.shown.as_ref()).is_some_and(|p| p.framed);
    debug_assert!(!framed_shown, "a framed shown panel keeps its frame");
    let (framed, rest) = (std::mem::take(&mut state.task_preview.leaving).into_iter())
        .partition::<Vec<_>, _>(|l| l.framed);
    state.task_preview.leaving = rest;
    for l in framed {
        drop_leaving(state, l);
    }
    state.destroy_redrawn(f.tree);
}

/// The glide has ended: the shown panel draws its own glass and edge again at its place, with the
/// frame's fade, and the frame goes.
fn settle(state: &mut State) {
    let fade = state.task_preview.frame.as_ref().map(|f| f.fade);
    let Some((p, fade)) = state.task_preview.shown.as_mut().zip(fade) else {
        end_frame(state);
        return;
    };
    p.framed = false;
    p.fade = fade;
    let scene = &mut state.scene;
    if let Some(r) = p.input.take() {
        scene.destroy(r);
    }
    scene.set_position(p.inner, 0, 0);
    scene.set_clip(p.inner, None);
    scene.set_input(p.inner, Input::All);
    let (r, corner, glass_tree) = (p.layout.rect, p.layout.grid.corner, p.glass_tree);
    let pane = glass::wanted(&state.config).then(|| panel_pane(r.width, r.height, corner));
    Backdrop::new(&state.glass).set(&mut state.scene, &state.glass, glass_tree, pane);
    redraw(state);
    end_frame(state);
}

/// One step of the panels' fades and of the frame's glide; whether one still moves.
pub(crate) fn fade_step(state: &mut State, now: Instant) -> bool {
    let whole = pose_frame(state, now);
    let v = &state.task_preview;
    let level = |fade: &HoverFade, framed: bool| {
        let l = fade.level(now);
        if framed { l * whole.unwrap_or(1.0) } else { l }
    };
    let shown = (v.shown.iter()).map(|p| (p.tree, p.output.clone(), level(&p.fade, p.framed)));
    let leaving = (v.leaving.iter()).map(|l| (l.tree, l.output.clone(), level(&l.fade, l.framed)));
    let frame = (v.frame.iter()).map(|f| (f.tree, f.output.clone(), f.fade.level(now)));
    let levels: Vec<_> = shown.chain(leaving).chain(frame).collect();
    crate::animclock::pose_levels(state, &levels);
    let v = &state.task_preview;
    let frame_gone = (v.frame.as_ref()).is_some_and(|f| !f.fade.lit() && f.fade.settled(now));
    let (faded, still) = (std::mem::take(&mut state.task_preview.leaving).into_iter())
        .partition(|l| (l.fade.settled(now) && !l.fade.lit()) || (l.framed && frame_gone));
    state.task_preview.leaving = still;
    for l in faded {
        drop_leaving(state, l);
    }
    let v = &state.task_preview;
    let landed = (v.frame.as_ref())
        .is_some_and(|f| f.glided(now) && f.fade.lit() && f.fade.settled(now))
        && !v.leaving.iter().any(|l| l.framed);
    if frame_gone {
        end_frame(state);
    } else if landed {
        settle(state);
    }
    let v = &state.task_preview;
    let fades = (v.shown.iter().map(|p| p.fade)).chain(v.leaving.iter().map(|l| l.fade));
    v.frame.is_some() || fades.into_iter().any(|f| !f.settled(now))
}

/// `w`'s title, app id or icon changed: a panel showing it draws it again.
pub fn retitled(state: &mut State, w: WindowId) {
    let Some(p) = state.task_preview.shown.as_ref() else {
        return;
    };
    if p.windows.contains(&w) {
        let tip = p.tip.is_some();
        redraw(state);
        if tip {
            draw_title_tip(state);
        }
    }
}

/// `w` is leaving the screen (another desktop, a minimized owner): a panel showing it goes too.
pub fn forget_window(state: &mut State, w: WindowId) {
    if state
        .task_preview
        .shown
        .as_ref()
        .is_some_and(|p| p.windows.contains(&w))
    {
        hide(state);
    }
}

/// The output the panel is on, or the one the bar of the button waiting for one is on.
pub fn open_on(state: &State) -> Option<Output> {
    let v = &state.task_preview;
    match (v.shown_on(), v.pending) {
        (Some(o), _) => Some(o.clone()),
        (None, Some((bar, _))) => state.bar(bar).map(|b| b.output.clone()),
        (None, None) => None,
    }
}

/// The glass under a panel `w` x `h`: the whole panel, its corners rounded as the grid's `corner` cuts them.
fn panel_pane(w: i32, h: i32, corner: &'static [i32]) -> Pane {
    Pane {
        shapes: vec![PaneShape {
            rect: Rect::new(0, 0, w, h),
            corner,
            square_bottom: false,
            square_top: false,
            square_left: false,
            square_right: false,
        }],
        holes: Vec::new(),
    }
}

/// The part of output box `b` on the screen side of bar `p`: where the preview panel may go.
fn preview_bounds(b: Rect, p: &BarPlacement) -> Rect {
    let edge = p.screen_side();
    match p.edge {
        Edge::Bottom => Rect::new(b.x, b.y, b.width, edge - b.y),
        Edge::Top => Rect::new(b.x, edge, b.width, b.bottom() - edge),
        Edge::Left => Rect::new(edge, b.y, b.right() - edge, b.height),
        Edge::Right => Rect::new(b.x, b.y, edge - b.x, b.height),
    }
}

/// Opens button `i`'s panel, fading in, in place of any shown, which glides there or fades out.
fn show(state: &mut State, bar: TreeId, i: usize) {
    if glides(state, bar, i) {
        glide(state, bar, i);
        return;
    }
    hide(state);
    open(state, bar, i, Opening::Fresh);
}

#[derive(Clone, Copy)]
enum Opening {
    /// Fading in, or on from the same panel fading out.
    Fresh,
    Kept(HoverFade),
    /// Its cells fading in inside the frame (`glide`).
    Framed,
}

/// Opens button `i`'s panel with no panel shown, as `how` says.
fn open(state: &mut State, bar: TreeId, i: usize, how: Opening) {
    if state.desktop_locked() {
        return;
    }
    let live = state.task_windows();
    let Some((output, mut windows, btn)) = state.bar(bar).and_then(|b| {
        Some((
            b.output.clone(),
            b.slots.get(i)?.windows.clone(),
            *b.layout.tasks.get(i)?,
        ))
    }) else {
        return;
    };
    windows.retain(|w| live.contains(w) && !state.task_preview.gone.contains(w));
    if windows.is_empty() {
        return;
    }
    let p = state.bar_placement(&output);
    let button = Rect::new(p.shown.x + btn.x, p.shown.y + btn.y, btn.width, btn.height);
    let bounds = preview_bounds(state.layout_box(Some(&output)), &p);
    let players = crate::previewmedia::players_of(state, &windows);
    let picture = match windows[..] {
        [w] => state
            .win(w)
            .map(|x| x.frame_rect())
            .map(|r| (r.width, r.height)),
        _ => None,
    };
    let grid = interfaces::task_preview_grid(&state.config.theme, &state.config.glass, picture);
    let grid = if players.iter().any(Option::is_some) {
        grid.with_media()
    } else {
        grid
    };
    let layout = TaskPreviewLayout::compute(grid, windows.len(), button, bounds, p.edge);
    let framed = matches!(how, Opening::Framed);
    let (fade, old) = match how {
        Opening::Kept(f) => (f, None),
        Opening::Fresh => fade_in(state, &output, layout.rect, &windows, fade_ms(state)),
        Opening::Framed => fade_in(state, &output, layout.rect, &windows, (GLIDE_MS, GLIDE_MS)),
    };
    let now = Instant::now();
    let scale = state.draw_scale_at(Some(&output));
    let scene = &mut state.scene;
    let tree = scene.tree_create(state.layers.menu);
    scene.set_opacity(tree, fade.level(now));
    scene.set_data(tree, Some(SceneOwner::TaskPreview));
    crate::glass::leave_out(scene, tree);
    crate::output::keep_on(scene, tree, &output);
    scene.set_position(tree, layout.rect.x, layout.rect.y);
    let inner = scene.tree_create(tree);
    let glass_tree = scene.tree_create(inner);
    let buffer = scene.buffer_create(inner);
    let area = layout.canvas();
    scene.set_position(buffer, area.x, area.y);
    let input = layout.input_area();
    let input_rect = Rectangle::new(
        (input.x, input.y).into(),
        (input.width, input.height).into(),
    );
    scene.set_input(buffer, Input::Rect(input_rect));
    let input = if framed {
        scene.set_input(inner, Input::Passthrough);
        let r = scene.rect_create(tree, input_rect.size, [0.0; 4]);
        scene.set_position(r, area.x + input_rect.loc.x, area.y + input_rect.loc.y);
        Some(r)
    } else {
        // The panel never reshapes while open, so its node keeps the glass alive without the handle.
        let pane = glass::wanted(&state.config)
            .then(|| panel_pane(layout.rect.width, layout.rect.height, grid.corner));
        Backdrop::new(&state.glass).set(&mut state.scene, &state.glass, glass_tree, pane);
        None
    };
    let thumbs = windows
        .iter()
        .enumerate()
        .map(|(k, &w)| {
            let well = layout.well(k)?;
            state.thumb_create(w, inner, well, scale, Framing::Client)
        })
        .collect();
    state.task_preview.shown = Some(Panel {
        bar,
        button: i,
        output,
        windows,
        layout,
        tree,
        inner,
        glass_tree,
        buffer,
        thumbs,
        hot: None,
        keys: false,
        media_only: false,
        players,
        ptr: Pointer::new(),
        media_focus: None,
        tip: None,
        fade,
        framed,
        input,
    });
    if let Some(l) = old {
        drop_leaving(state, l);
    }
    redraw(state);
    arm_title_tip(state);
    if !fade.settled(now) {
        state.animate(crate::animclock::Anim::PreviewFade);
    }
}

/// Icon files landed: the open preview draws its windows' icons again.
pub(crate) fn icons_landed(state: &mut State) {
    redraw(state);
}

/// The fonts changed: the open preview and its title tip draw again.
pub(crate) fn refont(state: &mut State) {
    redraw(state);
    if (state.task_preview.shown.as_ref()).is_some_and(|p| p.tip.is_some()) {
        draw_title_tip(state);
    }
}

fn redraw(state: &mut State) {
    let Some(p) = state.task_preview.shown.as_ref() else {
        return;
    };
    let target = state.target_at(Some(&p.output));
    let scale = target.scale();
    let theme = state.config.theme.scaled(scale);
    let windows = p.windows.clone();
    let has_thumb: Vec<bool> = p.thumbs.iter().map(Option::is_some).collect();
    let (layout, hot, buffer, tree) = (p.layout.scaled(scale), p.hot, p.buffer, p.tree);
    let framed = p.framed;
    let now_playing = p.now_playing();
    let lit = p.ptr.lit();
    let focus = (p.hot.zip(p.media_focus)).filter(|_| p.keys);
    let was = state.scene.outputs_of(tree);
    let mut titles = Vec::new();
    let mut active = Vec::new();
    let live = state.active_task_window();
    for &w in &windows {
        let Some(win) = state.win(w) else {
            return;
        };
        titles.push(win.shown_title());
        active.push(live == Some(w));
    }
    let icons: Vec<Option<Canvas>> = windows
        .iter()
        .map(|&w| state.window_icon(w, SMALL_ICON * scale))
        .collect();
    let pictures: Vec<Option<Canvas>> = windows
        .iter()
        .zip(&has_thumb)
        .map(|(&w, &thumb)| {
            if thumb {
                None
            } else {
                state.window_icon(w, WELL_ICON * scale)
            }
        })
        .collect();
    let cells: Vec<Cell> = (0..windows.len())
        .map(|k| Cell {
            title: &titles[k],
            icon: icons[k].as_ref(),
            active: active[k],
            picture: pictures[k].as_ref(),
        })
        .collect();
    let area = layout.canvas();
    let mut canvas = Canvas::new(area.width.max(1) as u32, area.height.max(1) as u32);
    let media = Media {
        players: &now_playing,
        lit,
        focus,
    };
    let draw = if framed {
        interfaces::draw_task_preview_cells
    } else {
        interfaces::draw_task_preview
    };
    draw(
        &mut canvas,
        &theme,
        &state.config.glass,
        state.text.for_target(target),
        &layout,
        &cells,
        hot,
        &media,
    );
    upload_scaled(&mut state.scene, buffer, &canvas, scale);
    state.redraw_nodes(was, &[tree.into()]);
    crate::access::touch(state);
}

impl TaskPreviewView {
    /// The Quick Launch pins were put in `order` (old indices in new order): a pressed pinned
    /// button keeps its mark under its new pin index.
    pub fn pins_reordered(&mut self, order: &[usize]) {
        self.pressed =
            (self.pressed).and_then(|(b, k)| Some((b, crate::taskbar::pin_renamed(k, order)?)));
    }

    /// Whether a panel taken down is still fading out, or the panel still glides.
    #[cfg(test)]
    pub fn fading(&self) -> bool {
        !self.leaving.is_empty() || self.frame.is_some()
    }

    pub fn is_shown(&self) -> bool {
        self.shown.is_some()
    }

    /// Whether `w` stays awake for a panel about to show it.
    pub fn keeps_awake(&self, w: WindowId) -> bool {
        self.awake.contains(&w) || self.held_awake.contains(&w)
    }

    pub fn shown_on(&self) -> Option<&Output> {
        self.shown.as_ref().map(|p| &p.output)
    }
}

/// The panel's tree: a button per window named by its title, the hovered one with its close button, and the media
/// buttons of a window with a player.
pub fn access(state: &State) -> Option<reprisekit::access::Tree> {
    use reprisekit::access::{ROOT, accesskit::Role};
    let p = state.task_preview.shown.as_ref()?;
    let mut tree = crate::access::root(
        Role::Window,
        &reprisekit::tr!("bar-previews-name"),
        p.layout.rect,
    );
    let titles: Vec<String> = (p.windows.iter())
        .map(|&w| state.win(w).map(|x| x.shown_title()).unwrap_or_default())
        .collect();
    let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
    let now_playing = p.now_playing();
    let media = Media {
        players: &now_playing,
        lit: None,
        focus: (p.hot.zip(p.media_focus)).filter(|_| p.keys),
    };
    taskpreview::access(&p.layout, &titles, p.hot, p.keys, &media, &mut tree, ROOT);
    Some(tree)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::mpris::Players;

    #[test]
    fn picking_a_minimized_window_in_the_preview_panel_never_suspends_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "one", 300, 200);
        h.map_toplevel(&mut c, "two", 300, 200);
        h.state.set_minimized(a.id, true);
        h.roundtrip(&mut c);
        assert_eq!(c.side.shells[a.shell].suspended.last(), Some(&true));
        let bar = &h.state.bars[0];
        let (tree, i) = (bar.tree, bar.slots.iter().position(|s| s.windows == [a.id]));
        show(&mut h.state, tree, i.expect("its task button"));
        h.roundtrip(&mut c);
        let heard = &c.side.shells[a.shell].suspended;
        assert_eq!(heard.last(), Some(&false), "its picture wakes it");
        let heard = heard.len();
        clicked(&mut h.state, Some(0));
        h.roundtrip(&mut c);
        assert!(!h.state.win(a.id).unwrap().minimized, "it came up");
        assert!(
            !c.side.shells[a.shell].suspended[heard..].contains(&true),
            "never suspended between the pictures and the restore"
        );
    }

    #[test]
    fn coming_back_to_a_minimized_windows_fading_panel_never_suspends_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "one", 300, 200);
        let b = h.map_toplevel(&mut c, "two", 300, 200);
        h.state.set_minimized(a.id, true);
        h.roundtrip(&mut c);
        let bar = &h.state.bars[0];
        let at = |w| bar.slots.iter().position(|s| s.windows == [w]);
        let (tree, ia, ib) = (bar.tree, at(a.id).unwrap(), at(b.id).unwrap());
        show(&mut h.state, tree, ia);
        h.roundtrip(&mut c);
        let heard = c.side.shells[a.shell].suspended.len();
        show(&mut h.state, tree, ib);
        show(&mut h.state, tree, ia);
        assert!(h.state.task_preview.fading(), "the second panel fades out");
        h.roundtrip(&mut c);
        assert!(
            !c.side.shells[a.shell].suspended[heard..].contains(&true),
            "the first panel's picture hands over to its new one"
        );
    }

    #[test]
    fn clicking_a_peeked_minimized_windows_thumbnail_shows_it_where_it_stands() {
        for peek in [false, true] {
            let text = format!("[appearance]\ninterface = \"glass\"\n[taskbar]\npeek = {peek}\n");
            let config = crate::config::Config::parse(&text).unwrap();
            let mut h = crate::harness::Harness::with_config(config);
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let a = h.map_toplevel(&mut c, "one", 300, 200);
            h.map_toplevel(&mut c, "two", 300, 200);
            h.state.set_minimized(a.id, true);
            h.state.finish_window_anims();
            let bar = &h.state.bars[0];
            let (tree, i) = (bar.tree, bar.slots.iter().position(|s| s.windows == [a.id]));
            show(&mut h.state, tree, i.expect("its task button"));
            hover_panel(&mut h.state, Some(0));
            h.run_for(600);
            assert_eq!(h.state.peek.active(), peek);
            clicked(&mut h.state, Some(0));
            assert!(!h.state.win(a.id).unwrap().minimized, "it came up");
            assert_eq!(
                h.state.window_anims_running(),
                usize::from(!peek),
                "peek {peek}: the restore animates only from the button"
            );
        }
    }

    #[test]
    fn pressing_a_minimized_windows_task_button_under_its_panel_never_suspends_it() {
        for pinned in [false, true] {
            let mut h = crate::harness::Harness::new();
            h.state.config.taskbar.pinned = pinned;
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let a = h.map_toplevel(&mut c, "one", 300, 200);
            h.map_toplevel(&mut c, "two", 300, 200);
            h.state.set_minimized(a.id, true);
            h.roundtrip(&mut c);
            let bar = &h.state.bars[0];
            let i = (bar.slots.iter().position(|s| s.windows == [a.id])).expect("its task button");
            let (tree, r) = (bar.tree, bar.layout.tasks[i]);
            let origin = h.state.bar_drawn(&bar.output).shown;
            show(&mut h.state, tree, i);
            h.roundtrip(&mut c);
            let heard = &c.side.shells[a.shell].suspended;
            assert_eq!(heard.last(), Some(&false), "its picture wakes it");
            let heard = heard.len();
            h.pointer_to(
                f64::from(origin.x + r.x + r.width / 2),
                f64::from(origin.y + r.y + r.height / 2),
            );
            h.button(crate::input::BTN_LEFT, true);
            h.roundtrip(&mut c);
            assert!(
                !h.state.task_preview.is_shown(),
                "the press takes the panel down"
            );
            h.button(crate::input::BTN_LEFT, false);
            h.roundtrip(&mut c);
            assert!(
                !h.state.win(a.id).unwrap().minimized,
                "it came up, pinned {pinned}"
            );
            assert!(
                !c.side.shells[a.shell].suspended[heard..].contains(&true),
                "never suspended between the pictures and the restore, pinned {pinned}"
            );
            h.state.set_minimized(a.id, true);
            h.until("the panel faded", |s| !s.task_preview.fading());
            h.roundtrip(&mut c);
            let heard = c.side.shells[a.shell].suspended.last();
            assert_eq!(
                heard,
                Some(&true),
                "no picture outlives the panel, pinned {pinned}"
            );
        }
    }

    #[test]
    fn after_a_click_on_a_task_button_its_panel_waits_for_the_pointer_to_come_back() {
        for pinned in [false, true] {
            let mut h = crate::harness::Harness::new();
            h.state.config.taskbar.pinned = pinned;
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let a = h.map_toplevel(&mut c, "one", 300, 200);
            let b = h.map_toplevel(&mut c, "two", 300, 200);
            let bar = &h.state.bars[0];
            let origin = h.state.bar_drawn(&bar.output).shown;
            let centre = |w| {
                let i = (bar.slots.iter().position(|s| s.windows == [w])).expect("a task button");
                let r = bar.layout.tasks[i];
                let x = f64::from(origin.x + r.x + r.width / 2);
                (i, x, f64::from(origin.y + r.y + r.height / 2))
            };
            let (ia, ax, ay) = centre(a.id);
            let (ib, bx, by) = centre(b.id);
            let on = |s: &State, i| (s.task_preview.shown.as_ref()).is_some_and(|p| p.button == i);
            h.pointer_to(ax, ay);
            rest(&mut h, "the panel on a rest", |s| on(s, ia));
            // Brings it up, then minimizes it.
            for _ in 0..2 {
                h.button(crate::input::BTN_LEFT, true);
                h.button(crate::input::BTN_LEFT, false);
                h.run_for(2 * SHOW_MS);
                assert!(
                    !h.state.task_preview.is_shown(),
                    "no panel while the pointer rests where it clicked, pinned {pinned}"
                );
            }
            h.pointer_to(512.0, 300.0);
            h.pointer_to(ax, ay);
            rest(&mut h, "the panel once the pointer is back", |s| on(s, ia));
            h.button(crate::input::BTN_LEFT, true);
            h.button(crate::input::BTN_LEFT, false);
            h.pointer_to(bx, by);
            rest(&mut h, "the panel on the next button", |s| on(s, ib));
        }
    }

    /// The index of `w`'s task button on the first bar and the screen point at its centre.
    fn centre(h: &crate::harness::Harness, w: WindowId) -> (usize, f64, f64) {
        let bar = &h.state.bars[0];
        let i = (bar.slots.iter().position(|s| s.windows == [w])).expect("a task button");
        let r = bar.layout.tasks[i];
        let (x, y) = on_bar(h, r.x + r.width / 2, r.y + r.height / 2);
        (i, x, y)
    }

    fn on(s: &State, i: usize) -> bool {
        (s.task_preview.shown.as_ref()).is_some_and(|p| p.button == i)
    }

    /// Ends an armed rest as its timer would, then checks `done`. A real rest runs in
    /// `the_taskbars_focus_on_a_task_button_shows_its_panel_after_the_hover_delay`.
    fn rest(h: &mut crate::harness::Harness, what: &str, done: impl Fn(&State) -> bool) {
        if let Some(t) = h.state.task_preview.timer.take() {
            h.state.handle.remove(t);
            rested(&mut h.state);
            h.state.turn_end();
        }
        assert!(done(&h.state), "{what}");
    }

    /// A turn of the loop, then no panel shows and no rest is armed to show one.
    fn no_panel_coming(h: &mut crate::harness::Harness) -> bool {
        h.dispatch();
        let v = &h.state.task_preview;
        !v.is_shown() && v.timer.is_none() && v.pending.is_none()
    }

    /// A bar of `rows` rows with 40 one-window buttons and then a group of two, the group's panel
    /// shown by a rest on its button; returns the group's button.
    fn group_panel_on_rows(
        rows: i32,
    ) -> (crate::harness::Harness, crate::harness::TestClient, usize) {
        let text = format!("[taskbar]\nbuttons = \"combine\"\nrows = {rows}\n");
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        for k in 0..40 {
            h.map_titled(&mut c, &format!("test.solo{k}"), "Solo", (300, 200));
        }
        for t in ["One", "Two"] {
            h.map_titled(&mut c, "test.app", t, (300, 200));
        }
        h.dispatch();
        let bar = &h.state.bars[0];
        let gi = (bar.slots.iter().position(|s| s.windows.len() == 2)).expect("the group's button");
        let g = bar.layout.tasks[gi];
        let (x, y) = on_bar(&h, g.x + g.width / 2, g.y + g.height / 2);
        h.pointer_to(x, y);
        rest(&mut h, "the group's panel", |s| on(s, gi));
        (h, c, gi)
    }

    /// The screen point at (`x`, `y`) in the first bar's layout.
    fn on_bar(h: &crate::harness::Harness, x: i32, y: i32) -> (f64, f64) {
        let o = h.state.bar_drawn(&h.state.bars[0].output).shown;
        (f64::from(o.x + x), f64::from(o.y + y))
    }

    #[test]
    fn a_pointer_crossing_a_button_between_a_group_and_its_panel_keeps_the_panel() {
        let (mut h, _c, gi) = group_panel_on_rows(2);
        let bar = &h.state.bars[0];
        let tree = bar.tree;
        let g = bar.layout.tasks[gi];
        let (si, s) = (bar.layout.tasks.iter().enumerate())
            .find(|(_, r)| r.y < g.y && r.x < g.right() && g.x < r.right())
            .expect("a button in the row above the group's");
        assert_eq!(bar.slots[si].windows.len(), 1, "a one-window button");
        let x = (s.x.max(g.x) + s.right().min(g.right())) / 2;
        let (x, y) = on_bar(&h, x, s.y + s.height / 2);
        let hit = h.state.scene_hit(smithay::utils::Point::from((x, y)));
        assert!(
            matches!(hit, crate::input::Hit::Taskbar { hit: TaskbarHit::Task(k), .. } if k == si),
            "the pointer crosses the one-window button"
        );
        h.pointer_to(x, y);
        assert_eq!(
            armed_for(&h.state),
            Some((tree, gi)),
            "the group's panel stays"
        );
        h.run_for(2 * SHOW_MS);
        assert_eq!(
            armed_for(&h.state),
            Some((tree, gi)),
            "a rest on the crossed button keeps it"
        );
        let w = cell_window(&h.state, 1).expect("the group's second window");
        let (cx, cy) = cell_centre(&h.state, w).expect("its thumbnail");
        h.pointer_to(cx, cy);
        let hot = h.state.task_preview.shown.as_ref().and_then(|p| p.hot);
        assert_eq!(hot, Some(1), "the thumbnail takes the pointer");
        h.pointer_to(512.0, 300.0);
        assert!(no_panel_coming(&mut h), "the panel goes off the bar");
        h.pointer_to(x, y);
        rest(&mut h, "the crossed button's own panel on a rest", |s| {
            on(s, si)
        });
    }

    #[test]
    fn on_one_row_a_group_panel_hands_over_at_once_to_the_button_beside_it() {
        let (mut h, _c, gi) = group_panel_on_rows(1);
        let r = h.state.bars[0].layout.tasks[gi - 1];
        let (x, y) = on_bar(&h, r.x + r.width / 2, r.y + r.height / 2);
        h.pointer_to(x, y);
        assert!(on(&h.state, gi - 1), "the panel of the button beside it");
    }

    #[test]
    fn under_onyx_a_panel_fits_its_window_and_shows_its_title_in_a_tip_later() {
        let onyx = "[appearance]\ninterface = \"glass\"\n[glass]\nstyle = \"onyx\"\n";
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(onyx).unwrap());
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "one", 300, 200);
        let (i, x, y) = centre(&h, a.id);
        h.pointer_to(x, y);
        rest(&mut h, "the panel on a rest", |s| on(s, i));
        let frame = h.state.win(a.id).expect("the window").frame_rect();
        let p = h.state.task_preview.shown.as_ref().expect("the panel");
        assert_eq!(
            p.layout.grid,
            reprisekit::glass::preview::onyx_grid(Some((frame.width, frame.height)))
        );
        assert!(p.tip.is_none(), "no title tip as the panel opens");
        h.run_for(TITLE_TIP_MS + 100);
        let p = h
            .state
            .task_preview
            .shown
            .as_ref()
            .expect("the panel stays");
        assert!(
            p.tip.is_some(),
            "the title tip once the panel has stayed up"
        );
    }

    #[test]
    fn a_pressed_task_buttons_panel_stays_down_wherever_a_closing_window_moves_it() {
        for next in [true, false] {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let a = h.map_toplevel(&mut c, "one", 300, 200);
            let b = h.map_toplevel(&mut c, "two", 300, 200);
            let d = h.map_toplevel(&mut c, "three", 300, 200);
            let (_, bx, by) = centre(&h, b.id);
            h.pointer_to(bx, by);
            h.button(crate::input::BTN_LEFT, true);
            h.button(crate::input::BTN_LEFT, false);
            c.destroy(a);
            h.roundtrip(&mut c);
            let (ib, bx, by) = centre(&h, b.id);
            let (id, dx, dy) = centre(&h, d.id);
            assert_eq!((ib, id), (0, 1), "the row closed up");
            if next {
                h.pointer_to(dx, dy);
                rest(&mut h, "the panel of the button that took its slot", |s| {
                    on(s, id)
                });
                continue;
            }
            h.pointer_to(bx, by);
            assert!(
                no_panel_coming(&mut h),
                "no panel for the pressed button in its new slot"
            );
            h.pointer_to(512.0, 300.0);
            h.pointer_to(bx, by);
            rest(&mut h, "its panel once the pointer is back", |s| on(s, ib));
        }
    }

    /// A Quick Launch pin whose app id is `id`, so a window of that app sits on its button.
    fn pin(id: &str) -> crate::quicklaunch::QuickItem {
        let text = format!("[Desktop Entry]\nType=Application\nName={id}\nExec=x\n");
        let file = format!("{id}.desktop");
        crate::quicklaunch::QuickItem {
            entry: crate::quicklaunch::parse(&text, &file.parse().unwrap(), "foot", false).unwrap(),
            app: reprisefs::apps::parse_desktop(&text, &file.parse().unwrap()),
            file,
        }
    }

    #[test]
    fn a_task_button_dragged_to_another_slot_keeps_its_panel_down_until_the_pointer_comes_back() {
        for pins in [false, true] {
            let mut h = crate::harness::Harness::new();
            // A task button drags only while the taskbar is pinned.
            h.state.config.taskbar.pinned = true;
            if pins {
                h.state.quicklaunch = vec![pin("one"), pin("two")];
            }
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let a = h.map_toplevel(&mut c, "one", 300, 200);
            let b = h.map_toplevel(&mut c, "two", 300, 200);
            let (ia, ax, ay) = centre(&h, a.id);
            let (ib, bx, _) = centre(&h, b.id);
            let pinned = h.state.bars[0].slots[ia].pin.is_some();
            assert_eq!(pinned, pins, "a window of a pinned app sits on its pin");
            h.pointer_to(ax, ay);
            h.button(crate::input::BTN_LEFT, true);
            for n in 1..=8 {
                h.pointer_to(ax + (bx + 10.0 - ax) * f64::from(n) / 8.0, ay);
            }
            h.button(crate::input::BTN_LEFT, false);
            let (na, ax, ay) = centre(&h, a.id);
            let (nb, bx, by) = centre(&h, b.id);
            assert_eq!((na, nb), (ib, ia), "the buttons swapped, pins {pins}");
            assert!(
                no_panel_coming(&mut h),
                "no panel while the pointer rests where it dropped it, pins {pins}"
            );
            h.pointer_to(bx, by);
            rest(&mut h, "the panel of the button in its old slot", |s| {
                on(s, nb)
            });
            h.pointer_to(512.0, 300.0);
            h.pointer_to(ax, ay);
            rest(&mut h, "its panel once the pointer is back", |s| on(s, na));
        }
    }

    /// A minimized window shown live by the overview or the 3D switcher, which then closes with
    /// the pointer resting on the window's task button; with the count of configures the window
    /// heard before the close.
    fn closed_over_its_button(
        view: &str,
    ) -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        crate::harness::Toplevel,
        usize,
    ) {
        let config = crate::config::Config::parse(
            "[appearance]\ninterface = \"glass\"\n[effects]\nreduce_motion = true\n",
        )
        .unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "one", 300, 200);
        h.map_toplevel(&mut c, "two", 300, 200);
        h.state.set_minimized(a.id, true);
        h.roundtrip(&mut c);
        let (_, x, y) = centre(&h, a.id);
        if view == "overview" {
            h.state.open_overview();
        } else {
            h.state.open_flip(crate::keys::MOD_LOGO);
            h.until("the stack", |s| {
                (s.switcher.stack.as_ref()).is_some_and(|st| st.revealed())
            });
        }
        h.roundtrip(&mut c);
        let heard = &c.side.shells[a.shell].suspended;
        assert_eq!(heard.last(), Some(&false), "the {view} shows it live");
        let heard = heard.len();
        h.pointer_to(x, y);
        if view == "overview" {
            h.state.close_overview();
        } else {
            h.state.switcher_escape();
            let output = h.state.bars[0].output.clone();
            h.state.flip_frame(&output);
            assert!(h.state.switcher.leaving.is_none(), "the cards landed");
        }
        h.roundtrip(&mut c);
        assert!(
            !h.state.live_previews.shows(a.id),
            "the {view} took its picture"
        );
        (h, c, a, heard)
    }

    #[test]
    fn a_minimized_window_handed_from_a_closing_overview_or_stack_to_its_panel_hears_nothing() {
        for view in ["overview", "stack"] {
            let (mut h, mut c, a, heard) = closed_over_its_button(view);
            h.until("its panel", |s| s.task_preview.is_shown());
            h.roundtrip(&mut c);
            assert_eq!(
                c.side.shells[a.shell].suspended[heard..],
                [false; 0],
                "the {view}'s picture hands over to the panel's with no configure"
            );
            h.pointer_to(512.0, 300.0);
            h.roundtrip(&mut c);
            assert_eq!(
                c.side.shells[a.shell].suspended[heard..],
                [true],
                "suspended once the panel goes, after the {view}"
            );
        }
    }

    #[test]
    fn a_minimized_window_waiting_for_its_panel_stays_awake_into_an_overview_opened_again() {
        let (mut h, mut c, a, heard) = closed_over_its_button("overview");
        h.state.open_overview();
        h.roundtrip(&mut c);
        assert!(h.state.live_previews.shows(a.id), "its cell shows it live");
        assert_eq!(
            c.side.shells[a.shell].suspended[heard..],
            [false; 0],
            "the wait hands over to the cell's picture with no configure"
        );
    }

    #[test]
    fn a_minimized_window_waiting_for_its_panel_is_suspended_when_the_pointer_leaves_first() {
        for view in ["overview", "stack"] {
            let (mut h, mut c, a, heard) = closed_over_its_button(view);
            h.pointer_to(512.0, 300.0);
            h.run_for(2 * SHOW_MS);
            h.roundtrip(&mut c);
            assert!(!h.state.task_preview.is_shown(), "no panel");
            assert_eq!(
                c.side.shells[a.shell].suspended[heard..],
                [true],
                "one Suspended once nothing will show it, after the {view}"
            );
        }
    }

    /// The shown panel's fade as if it had finished: the tests step ahead of the clock.
    fn faded_in(h: &mut crate::harness::Harness) {
        let mut whole = HoverFade::default();
        whole.set(true, Instant::now(), 0, 0);
        h.state.task_preview.shown.as_mut().expect("a panel").fade = whole;
    }

    fn opacity(h: &crate::harness::Harness, tree: TreeId) -> f32 {
        h.state.scene.opacity(tree).expect("on the scene")
    }

    #[test]
    fn a_panel_fades_in_and_out_with_its_picture_live_and_its_frames_stop_after() {
        use crate::animclock::{Anim, assert_steps_until, fading_in, step};
        let ms = Duration::from_millis(u64::from(FADE_IN_MS));
        let out_ms = Duration::from_millis(u64::from(FADE_OUT_MS));
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_titled(&mut c, "editor", "Alpha", (300, 200));
        h.dispatch();
        let (i, _, _) = centre(&h, a.id);
        let bar = h.state.bars[0].tree;
        show(&mut h.state, bar, i);
        let p = h.state.task_preview.shown.as_mut().expect("the panel");
        let (tree, rect) = (p.tree, p.layout.rect);
        assert!(p.thumbs.iter().any(Option::is_some), "its window's picture");
        let start = Instant::now();
        p.fade = fading_in(start, FADE_IN_MS, FADE_OUT_MS);
        assert!(opacity(&h, tree) < 0.5, "it opens unseen");
        step(&mut h.state, start + ms / 4);
        let part = opacity(&h, tree);
        assert!(part > 0.0 && part < 0.5, "a quarter in it shows {part}");
        let (from, end) = (start + ms / 2, start + ms);
        assert_steps_until(&mut h.state, Anim::PreviewFade, &["TEST-1"], from, end);
        assert_eq!(opacity(&h, tree), 1.0, "shown whole");

        faded_in(&mut h);
        let start = Instant::now();
        hide(&mut h.state);
        let hidden_at = Instant::now();
        assert!(h.state.task_preview.shown.is_none(), "it is down at once");
        let mid = smithay::utils::Point::from((
            f64::from(rect.x + rect.width / 2),
            f64::from(rect.y + rect.height / 2),
        ));
        assert!(
            !matches!(
                h.state.scene_hit(mid),
                crate::input::Hit::TaskPreview { .. }
            ),
            "and takes no input"
        );
        assert!(h.state.live_previews.shows(a.id), "its picture stays live");
        let (from, end) = (start + out_ms / 2, hidden_at + out_ms);
        assert_steps_until(&mut h.state, Anim::PreviewFade, &["TEST-1"], from, end);
        assert!(h.state.scene.extents(tree).is_none(), "gone once faded");
        assert!(!h.state.live_previews.shows(a.id), "with its picture");
    }

    /// A "test.app" button with two windows, then a "test.other" and a "test.third" button with
    /// one each, under combined buttons in `look` ("onyx" is Glass's Onyx style) on an output at
    /// `scale`; their button indices.
    fn three_buttons(
        look: &str,
        fade: bool,
        scale: i32,
    ) -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        [usize; 3],
    ) {
        let (interface, style) = match look {
            "onyx" => ("glass", "onyx"),
            l => (l, "glass"),
        };
        let text = format!(
            "[appearance]\ninterface = \"{interface}\"\n[glass]\nstyle = \"{style}\"\n\
             [taskbar]\nbuttons = \"combine\"\n[effects]\npreview_fade = {fade}\n"
        );
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
        let out = h.output("TEST-1", 1024, 768);
        out.change_current_state(
            None,
            None,
            Some(smithay::output::Scale::Integer(scale)),
            None,
        );
        let mut c = h.connect();
        h.map_titled(&mut c, "test.app", "Alpha", (300, 200));
        h.map_titled(&mut c, "test.app", "Beta", (300, 200));
        let o = h.map_titled(&mut c, "test.other", "Other", (300, 200));
        let t = h.map_titled(&mut c, "test.third", "Third", (300, 200));
        h.dispatch();
        let slots = &h.state.bars[0].slots;
        let at = |w| slots.iter().position(|s| s.windows == [w]).unwrap();
        let group = (slots.iter()).position(|s| s.windows.len() == 2).unwrap();
        let buttons = [group, at(o.id), at(t.id)];
        (h, c, buttons)
    }

    fn frame(h: &crate::harness::Harness) -> &GlideFrame {
        h.state.task_preview.frame.as_ref().expect("the frame")
    }

    fn drawn(h: &crate::harness::Harness) -> Rect {
        frame(h).drawn.expect("drawn").0
    }

    fn shown_rect(h: &crate::harness::Harness) -> Rect {
        h.state.task_preview.shown.as_ref().unwrap().layout.rect
    }

    fn ms(n: u32) -> Duration {
        Duration::from_millis(u64::from(n))
    }

    /// Where the frame glides from and to, read off its edges.
    fn aim(f: &GlideFrame, at: Instant) -> (Rect, Rect) {
        (f.at(at), f.at(at + Duration::from_secs(3600)))
    }

    /// Shows button `i` over a panel already open, the glide and the cells' fades started at
    /// `start` rather than when the call ran.
    fn glide_at(h: &mut crate::harness::Harness, i: usize, start: Instant) {
        let bar = h.state.bars[0].tree;
        show(&mut h.state, bar, i);
        let v = &mut h.state.task_preview;
        let f = v.frame.as_mut().expect("a glide");
        let (from, to) = aim(f, start);
        f.aim(from, to, start);
        v.shown.as_mut().unwrap().fade = crate::animclock::fading_in(start, GLIDE_MS, GLIDE_MS);
        for l in v.leaving.iter_mut().filter(|l| l.framed && !l.fade.lit()) {
            let mut out = crate::animclock::fading_in(start, 0, 0);
            out.set(false, start, GLIDE_MS, GLIDE_MS);
            l.fade = out;
        }
        crate::animclock::step(&mut h.state, start);
    }

    #[test]
    fn the_frame_glides_to_the_next_panels_place_and_size_and_its_redraws_stop_after() {
        use crate::animclock::{Anim, assert_steps_until, step};
        let (mut h, _c, [group, other, _]) = three_buttons("glass", true, 1);
        let bar = h.state.bars[0].tree;
        show(&mut h.state, bar, other);
        faded_in(&mut h);
        let from = shown_rect(&h);
        let start = Instant::now();
        glide_at(&mut h, group, start);
        let to = shown_rect(&h);
        assert!(to.width > from.width, "two windows make a wider panel");
        assert_eq!(drawn(&h), from, "it starts at the old panel");
        step(&mut h.state, start + ms(GLIDE_MS / 2));
        // Eased out: half the time takes each edge 7/8 of the way.
        let mix = |a: i32, b: i32| a + ((b - a) as f32 * 0.875).round() as i32;
        let (l, t) = (mix(from.x, to.x), mix(from.y, to.y));
        let (r, b) = (
            mix(from.right(), to.right()),
            mix(from.bottom(), to.bottom()),
        );
        let mid = Rect::new(l, t, r - l, b - t);
        assert_eq!(drawn(&h), mid, "midway");
        assert_eq!(
            h.state.scene.position(frame(&h).tree),
            Some((mid.x, mid.y).into())
        );
        let edge = (to.x + 4, to.y + to.height / 2);
        assert!(
            !mid.contains(edge.0, edge.1),
            "the drawn frame has not reached it yet"
        );
        let at = smithay::utils::Point::from((f64::from(edge.0), f64::from(edge.1)));
        assert!(
            matches!(h.state.scene_hit(at), crate::input::Hit::TaskPreview { .. }),
            "the new panel takes the pointer at its own place"
        );
        assert_steps_until(
            &mut h.state,
            Anim::PreviewFade,
            &["TEST-1"],
            start + ms(GLIDE_MS / 2),
            start + ms(GLIDE_MS),
        );
        assert!(
            h.state.task_preview.frame.is_none(),
            "the frame goes once it lands"
        );
        let p = h.state.task_preview.shown.as_ref().unwrap();
        assert!(!p.framed, "the panel draws its own frame again");
        assert_eq!(h.state.scene.position(p.tree), Some((to.x, to.y).into()));
        assert_eq!(opacity(&h, p.tree), 1.0);
    }

    #[test]
    fn mid_glide_a_moving_picture_outside_the_new_panels_place_takes_no_pointer() {
        let (mut h, _c, [group, _, third]) = three_buttons("glass", true, 1);
        let bar = h.state.bars[0].tree;
        show(&mut h.state, bar, group);
        faded_in(&mut h);
        glide_at(&mut h, third, Instant::now());
        let p = h.state.task_preview.shown.as_ref().unwrap();
        assert!(p.thumbs[0].is_some(), "a live picture");
        let (own, well) = (p.layout.rect, p.layout.well(0).unwrap());
        let off = h.state.scene.position(p.inner).unwrap();
        let point = (
            own.x + off.x + well.x + 2,
            own.y + off.y + well.y + well.height / 2,
        );
        assert!(!own.contains(point.0, point.1), "outside the new panel");
        assert!(
            drawn(&h).contains(point.0, point.1),
            "on the picture drawn in the frame"
        );
        let at = smithay::utils::Point::from((f64::from(point.0), f64::from(point.1)));
        assert!(
            !matches!(h.state.scene_hit(at), crate::input::Hit::TaskPreview { .. }),
            "the pointer reaches what lies under it"
        );
    }

    #[test]
    fn the_old_cells_fade_out_in_the_frame_as_the_new_ones_fade_in_centred_in_it() {
        use crate::animclock::step;
        let (mut h, _c, [group, other, _]) = three_buttons("glass", true, 1);
        let bar = h.state.bars[0].tree;
        show(&mut h.state, bar, other);
        faded_in(&mut h);
        let o = h.state.task_preview.shown.as_ref().unwrap().windows[0];
        let start = Instant::now();
        glide_at(&mut h, group, start);
        let old = &h.state.task_preview.leaving[0];
        let (old_tree, old_inner, old_rect) = (old.tree, old.inner, old.rect);
        let new = h.state.task_preview.shown.as_ref().unwrap();
        let (new_tree, new_inner, new_rect) = (new.tree, new.inner, new.layout.rect);
        assert_eq!(opacity(&h, old_tree), 1.0, "the old cells start whole");
        assert_eq!(opacity(&h, new_tree), 0.0, "the new ones unseen");
        step(&mut h.state, start + ms(GLIDE_MS / 2));
        assert_eq!(opacity(&h, old_tree), 0.5, "half way out");
        assert_eq!(
            opacity(&h, new_tree),
            0.5,
            "as the new ones are half way in"
        );
        assert!(h.state.live_previews.shows(o), "the old picture stays live");
        let r = drawn(&h);
        for (inner, own) in [(old_inner, old_rect), (new_inner, new_rect)] {
            let off = h.state.scene.position(inner).unwrap();
            let centre = (
                own.x + off.x + own.width / 2,
                own.y + off.y + own.height / 2,
            );
            assert!(
                (centre.0 - (r.x + r.width / 2)).abs() <= 1
                    && (centre.1 - (r.y + r.height / 2)).abs() <= 1,
                "cells centred in the frame {r:?}, at {centre:?}"
            );
        }
        step(&mut h.state, start + ms(GLIDE_MS));
        assert!(
            h.state.scene.extents(old_tree).is_none(),
            "the old cells go"
        );
        assert!(!h.state.live_previews.shows(o), "with their picture");
    }

    #[test]
    fn going_back_mid_glide_reverses_from_where_the_frame_and_cells_are() {
        use crate::animclock::{half_fade, step};
        let (mut h, _c, [group, other, _]) = three_buttons("classic", true, 1);
        let bar = h.state.bars[0].tree;
        show(&mut h.state, bar, other);
        faded_in(&mut h);
        let home = shown_rect(&h);
        let start = Instant::now();
        glide_at(&mut h, group, start);
        step(&mut h.state, start + ms(GLIDE_MS / 2));
        let mid = drawn(&h);
        assert_ne!(mid, home);
        h.state.task_preview.leaving[0].fade = half_fade(false, GLIDE_MS, GLIDE_MS);
        h.state.task_preview.shown.as_mut().unwrap().fade = half_fade(true, GLIDE_MS, GLIDE_MS);
        let group_tree = h.state.task_preview.shown.as_ref().unwrap().tree;
        let now = Instant::now();
        show(&mut h.state, bar, other);
        step(&mut h.state, now);
        assert_eq!(
            aim(frame(&h), now),
            (mid, home),
            "the frame turns back from where it is drawn"
        );
        let back = h.state.task_preview.shown.as_ref().unwrap().tree;
        assert_eq!(
            opacity(&h, back),
            0.5,
            "the first cells come back from half way"
        );
        assert_eq!(
            opacity(&h, group_tree),
            0.5,
            "as the second go from half way"
        );
        assert_eq!(
            h.state.task_preview.leaving.len(),
            1,
            "one panel's cells leave"
        );
        reaim(&mut h, now);
        step(&mut h.state, now + ms(GLIDE_MS));
        assert!(!h.state.task_preview.fading(), "the glide ended");
        assert_eq!(shown_rect(&h), home);
        let p = h.state.task_preview.shown.as_ref().unwrap();
        assert_eq!(h.state.scene.position(p.inner), Some((0, 0).into()));
    }

    /// The frame's glide as if it had started at `at`, before the call that started it.
    fn reaim(h: &mut crate::harness::Harness, at: Instant) {
        let f = h.state.task_preview.frame.as_mut().expect("a glide");
        let (from, to) = aim(f, at);
        f.aim(from, to, at);
    }

    #[test]
    fn a_third_button_mid_glide_retargets_the_frame_from_where_it_is_drawn() {
        use crate::animclock::step;
        let (mut h, _c, [group, other, third]) = three_buttons("glass", true, 1);
        let bar = h.state.bars[0].tree;
        show(&mut h.state, bar, other);
        faded_in(&mut h);
        let start = Instant::now();
        glide_at(&mut h, group, start);
        step(&mut h.state, start + ms(GLIDE_MS / 3));
        let mid = drawn(&h);
        let now = Instant::now();
        show(&mut h.state, bar, third);
        let to = shown_rect(&h);
        assert_eq!(aim(frame(&h), now), (mid, to));
        let framed = h.state.task_preview.leaving.iter().filter(|l| l.framed);
        assert_eq!(
            framed.count(),
            2,
            "both earlier panels' cells fade out in the frame"
        );
        h.state.task_preview.shown.as_mut().unwrap().fade =
            crate::animclock::fading_in(now, GLIDE_MS, GLIDE_MS);
        reaim(&mut h, now);
        step(&mut h.state, now + ms(GLIDE_MS));
        assert!(!h.state.task_preview.fading(), "the glide ended");
        assert_eq!(h.state.task_preview.shown.as_ref().unwrap().button, third);
    }

    #[test]
    fn hiding_mid_glide_fades_the_frame_out_with_both_panels_cells() {
        use crate::animclock::{Anim, assert_steps_until, fading_in, step};
        let (mut h, _c, [group, other, _]) = three_buttons("glass", true, 1);
        let bar = h.state.bars[0].tree;
        show(&mut h.state, bar, other);
        faded_in(&mut h);
        let start = Instant::now();
        glide_at(&mut h, group, start);
        let t = start + ms(GLIDE_MS / 2);
        step(&mut h.state, t);
        let new = h.state.task_preview.shown.as_ref().unwrap().tree;
        hide(&mut h.state);
        let f = h
            .state
            .task_preview
            .frame
            .as_mut()
            .expect("the frame stays");
        let mut out = fading_in(t, 0, 0);
        out.set(false, t, FADE_IN_MS, FADE_OUT_MS);
        f.fade = out;
        let later = t + ms(FADE_OUT_MS / 2);
        step(&mut h.state, later);
        let v = &h.state.task_preview;
        let whole = frame(&h).fade.level(later);
        assert!(whole > 0.0 && whole < 1.0, "the frame half faded: {whole}");
        assert_eq!(opacity(&h, frame(&h).tree), whole);
        assert_eq!(v.leaving.len(), 2, "both panels' cells still drawn");
        for l in &v.leaving {
            let want = l.fade.level(later) * whole;
            assert_eq!(opacity(&h, l.tree), want, "cells under the frame's fade");
        }
        let trees: Vec<_> = (v.leaving.iter().map(|l| l.tree))
            .chain([frame(&h).tree])
            .collect();
        assert!(trees.contains(&new));
        assert_steps_until(
            &mut h.state,
            Anim::PreviewFade,
            &["TEST-1"],
            later,
            t + ms(FADE_OUT_MS),
        );
        let v = &h.state.task_preview;
        assert!(v.frame.is_none() && v.leaving.is_empty(), "all gone");
        for tree in trees {
            assert!(h.state.scene.extents(tree).is_none(), "off the scene");
        }
    }

    /// Whether the shown panel takes the pointer on its first well's centre.
    fn takes_pointer(h: &crate::harness::Harness) -> bool {
        let p = h.state.task_preview.shown.as_ref().unwrap();
        let (r, w) = (p.layout.rect, p.layout.well(0).unwrap());
        let at = (r.x + w.x + w.width / 2, r.y + w.y + w.height / 2);
        let at = smithay::utils::Point::from((f64::from(at.0), f64::from(at.1)));
        matches!(h.state.scene_hit(at), crate::input::Hit::TaskPreview { .. })
    }

    #[test]
    fn a_settled_glide_draws_the_panel_the_fade_off_shows() {
        use crate::animclock::step;
        for look in ["classic", "glass", "onyx"] {
            for scale in [1, 2] {
                let drawn = |fade: bool| {
                    let (mut h, _c, [group, other, _]) = three_buttons(look, fade, scale);
                    let bar = h.state.bars[0].tree;
                    show(&mut h.state, bar, other);
                    if fade {
                        faded_in(&mut h);
                        let start = Instant::now();
                        glide_at(&mut h, group, start);
                        step(&mut h.state, start + ms(GLIDE_MS));
                    } else {
                        show(&mut h.state, bar, group);
                    }
                    let v = &h.state.task_preview;
                    assert!(
                        v.frame.is_none() && v.leaving.is_empty(),
                        "{look} {scale} {fade}: one panel"
                    );
                    let p = v.shown.as_ref().unwrap();
                    let sc = &h.state.scene;
                    (
                        sc.position(p.tree),
                        sc.opacity(p.tree),
                        sc.position(p.inner),
                        sc.clip(p.inner),
                        sc.children(p.tree).len(),
                        sc.children(p.glass_tree).len(),
                        sc.position(p.buffer),
                        sc.buffer_canvas(p.buffer),
                        takes_pointer(&h),
                    )
                };
                let (glided, shown) = (drawn(true), drawn(false));
                assert!(
                    glided.8,
                    "{look} at {scale}: the landed panel takes the pointer"
                );
                assert!(glided == shown, "{look} at {scale}");
            }
        }
    }

    #[test]
    fn with_the_fade_off_a_panel_shows_and_goes_at_once() {
        let mut config = crate::config::Config::default();
        config.effects.preview_fade = false;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_titled(&mut c, "editor", "Alpha", (300, 200));
        h.dispatch();
        let (i, _, _) = centre(&h, a.id);
        let bar = h.state.bars[0].tree;
        show(&mut h.state, bar, i);
        let tree = h.state.task_preview.shown.as_ref().unwrap().tree;
        assert_eq!(opacity(&h, tree), 1.0, "shown whole");
        let running = |h: &crate::harness::Harness| {
            h.state
                .anim_clock
                .running(crate::animclock::Anim::PreviewFade)
        };
        assert!(!running(&h), "nothing fades");
        let b = h.map_titled(&mut c, "viewer", "Beta", (300, 200));
        h.dispatch();
        let (ib, _, _) = centre(&h, b.id);
        show(&mut h.state, bar, ib);
        let v = &h.state.task_preview;
        assert!(
            v.frame.is_none() && v.leaving.is_empty(),
            "the next panel shows at once"
        );
        assert!(
            h.state.scene.extents(tree).is_none(),
            "in place of the first"
        );
        assert!(!running(&h), "nothing glides");
        let tree = v.shown.as_ref().unwrap().tree;
        hide(&mut h.state);
        assert!(h.state.scene.extents(tree).is_none(), "gone at once");
        assert!(!h.state.live_previews.shows(a.id), "with its picture");
        assert!(!running(&h), "nothing fades out");
    }

    #[test]
    fn an_open_panel_draws_a_windows_new_title() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_titled(&mut c, "editor", "Alpha", (300, 200));
        h.dispatch();
        let (i, _, _) = centre(&h, a.id);
        let tree = h.state.bars[0].tree;
        let drawn = |h: &crate::harness::Harness| {
            let p = h.state.task_preview.shown.as_ref().expect("the panel");
            h.state.scene.buffer_canvas(p.buffer).expect("its canvas")
        };
        show(&mut h.state, tree, i);
        let before = drawn(&h);
        h.until("the titles drawn", |s| s.title_draws_at_once(a.id));
        c.side.shells[a.shell]
            .toplevel
            .set_title("Evening Mist".into());
        c.side.shells[a.shell].surface.commit();
        h.roundtrip(&mut c);
        h.dispatch();
        let retitled = drawn(&h);
        assert!(retitled != before, "the panel redrew");
        show(&mut h.state, tree, i);
        assert!(retitled == drawn(&h), "as a panel opened on the new title");
    }

    #[test]
    fn a_panel_shows_the_icon_its_window_sets_over_its_app_ids() {
        let root = crate::icon::svg_theme(&["computer"], &[]);
        let green = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#0f0"/></svg>"##;
        std::fs::write(root.join("test/scalable/apps/editor.svg"), green).unwrap();
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        let theme = reprisekit::icontheme::IconTheme::load("test", std::slice::from_ref(&root));
        h.state.icons.set_theme(theme);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_titled(&mut c, "editor", "Computer", (300, 200));
        h.dispatch();
        h.state.win_mut(a.id).expect("the window").icon_name = Some("computer".into());
        let (i, _, _) = centre(&h, a.id);
        let tree = h.state.bars[0].tree;
        show(&mut h.state, tree, i);
        crate::icon::land(&mut h);
        let p = h.state.task_preview.shown.as_ref().expect("the panel");
        let drawn = h.state.scene.buffer_canvas(p.buffer).expect("its canvas");
        let count = |k: u32| drawn.iter().filter(|&&px| px == k).count();
        let (red, green) = (count(0xFFFF_0000), count(0xFF00_FF00));
        assert!(red >= 64, "the caption wears the window's icon, {red} px");
        assert_eq!(green, 0, "the app's own icon shows nowhere");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_preview_bounds_are_the_screen_side_of_the_bar() {
        use reprisekit::taskbar::Edge;
        let b = Rect::new(1920, 0, 1280, 720);
        let bottom = crate::barplace::place(b, Edge::Bottom, 30);
        assert_eq!(preview_bounds(b, &bottom), Rect::new(1920, 0, 1280, 690));
        let top = crate::barplace::place(b, Edge::Top, 30);
        assert_eq!(preview_bounds(b, &top), Rect::new(1920, 30, 1280, 690));
        let left = crate::barplace::place(b, Edge::Left, 60);
        assert_eq!(preview_bounds(b, &left), Rect::new(1980, 0, 1220, 720));
        let right = crate::barplace::place(b, Edge::Right, 60);
        assert_eq!(preview_bounds(b, &right), Rect::new(1920, 0, 1220, 720));
    }

    #[test]
    fn the_panel_glass_covers_the_panel_with_the_grid_corners() {
        let p = panel_pane(200, 150, &[3, 1, 1]);
        assert_eq!(p.shapes.len(), 1);
        assert_eq!(p.shapes[0].rect, Rect::new(0, 0, 200, 150));
        assert_eq!(p.shapes[0].corner, &[3, 1, 1], "the grid's cut");
        assert!(p.holes.is_empty(), "the pictures sit over glass");
        assert!(panel_pane(10, 10, &[]).shapes[0].corner.is_empty());
    }

    #[test]
    fn the_popups_glass_rounds_its_corners_above_scale_1_as_its_chrome_does() {
        // Above scale 1 the popup's chrome draws its corners round over 7 px; the glass under it is one shape rounded over as many.
        use reprisekit::glass::{Material, preview};
        let p = panel_pane(235, 166, preview::GRID.corner);
        let whole = vec![(Rect::new(0, 0, 235, 166), [7.0; 4])];
        for scale in [1.25, 2.0] {
            assert_eq!(
                crate::glass::drawn_shapes(&p, Material::Frosted, scale),
                whole,
                "at {scale}"
            );
        }
        assert!(crate::glass::drawn_shapes(&p, Material::Frosted, 1.0).len() > 1);
    }

    const KEY_ESC: u32 = 1;
    const KEY_ENTER: u32 = 28;
    const KEY_LEFT: u32 = 105;
    const KEY_RIGHT: u32 = 106;
    const KEY_DELETE: u32 = 111;

    fn tap(h: &mut crate::harness::Harness, code: u32) {
        h.key(code, true);
        h.key(code, false);
        h.dispatch();
    }

    /// Two "test.app" windows on one button and a "test.other" window on the next, under
    /// `[taskbar] pinned` and combined buttons, the taskbar's keyboard on the group.
    fn group_with_keys(
        previews: bool,
    ) -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        [crate::harness::Toplevel; 3],
        usize,
    ) {
        group_with_keys_as(previews, None)
    }

    /// [`group_with_keys`], its windows' client claiming `pid`.
    fn group_with_keys_as(
        previews: bool,
        pid: Option<i32>,
    ) -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        [crate::harness::Toplevel; 3],
        usize,
    ) {
        let mut config = crate::config::Config::default();
        config.taskbar.pinned = true;
        config.taskbar.buttons = crate::config::TaskbarButtons::Combine;
        config.previews.taskbar = previews;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = match pid {
            Some(pid) => h.connect_as(pid),
            None => h.connect(),
        };
        let a = h.map_titled(&mut c, "test.app", "Alpha", (300, 200));
        let b = h.map_titled(&mut c, "test.app", "Beta", (300, 200));
        let o = h.map_titled(&mut c, "test.other", "Other", (300, 200));
        h.dispatch();
        let bar = &h.state.bars[0];
        let tree = bar.tree;
        let i = (bar.slots.iter())
            .position(|s| s.windows.len() == 2)
            .expect("one button holds both windows");
        h.pointer_to(512.0, 300.0);
        h.state.focus_bar_item(tree, TaskbarHit::Task(i));
        (h, c, [a, b, o], i)
    }

    fn hot_window(s: &State) -> Option<WindowId> {
        let p = s.task_preview.shown.as_ref()?;
        p.windows.get(p.hot?).copied()
    }

    #[test]
    fn the_taskbars_focus_on_a_task_button_shows_its_panel_after_the_hover_delay() {
        let (mut h, _c, _, i) = group_with_keys(true);
        assert!(!h.state.task_preview.is_shown(), "not before the delay");
        h.until("the focused button's panel", |s| on(s, i));
        h.pointer_to(600.0, 200.0);
        assert!(on(&h.state, i), "the pointer moving elsewhere leaves it up");
        tap(&mut h, KEY_RIGHT);
        assert!(on(&h.state, i + 1), "the next button's panel at once");
        tap(&mut h, KEY_LEFT);
        tap(&mut h, KEY_LEFT);
        assert!(
            !h.state.task_preview.is_shown(),
            "off the task buttons it goes"
        );
        tap(&mut h, KEY_RIGHT);
        h.until("the panel once back on the button", |s| on(s, i));
        tap(&mut h, KEY_ESC);
        assert!(h.state.bar_shared.keys.is_none());
        assert!(
            !h.state.task_preview.is_shown(),
            "the taskbar giving the keyboard back takes it down"
        );
    }

    #[test]
    fn enter_on_a_group_opens_its_panel_and_the_arrows_pick_the_window_enter_brings_up() {
        let (mut h, _c, [a, b, _], i) = group_with_keys(true);
        tap(&mut h, KEY_ENTER);
        assert!(on(&h.state, i), "the panel opens at once");
        assert!(has_keys(&h.state));
        assert_eq!(h.state.focused, None, "no window is brought up yet");
        let first = hot_window(&h.state).expect("a hot cell");
        assert_eq!(first, b.id, "the window a click would bring up");
        tap(&mut h, KEY_RIGHT);
        assert_eq!(hot_window(&h.state), Some(a.id));
        h.pointer_to(600.0, 200.0);
        assert_eq!(
            hot_window(&h.state),
            Some(a.id),
            "the pointer takes nothing"
        );
        tap(&mut h, KEY_ENTER);
        assert_eq!(h.state.focused, Some(a.id));
        assert!(!h.state.task_preview.is_shown());
        assert!(
            h.state.bar_shared.keys.is_none(),
            "the window has the keyboard"
        );
    }

    #[test]
    fn delete_closes_the_hot_window_and_escape_goes_back_to_the_button() {
        let (mut h, mut c, [a, b, _], i) = group_with_keys(true);
        tap(&mut h, KEY_ENTER);
        assert_eq!(hot_window(&h.state), Some(b.id));
        tap(&mut h, KEY_DELETE);
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes, [b.shell], "asked to close");
        assert!(has_keys(&h.state), "the panel stays while the window goes");
        c.destroy(b);
        h.roundtrip(&mut c);
        let shown = h
            .state
            .task_preview
            .shown
            .as_ref()
            .map(|p| p.windows.clone());
        assert_eq!(shown, Some(vec![a.id]), "the rest of the group shows");
        assert_eq!(
            hot_window(&h.state),
            Some(a.id),
            "the hot cell is the one left"
        );
        assert!(has_keys(&h.state));
        tap(&mut h, KEY_ESC);
        assert!(!h.state.task_preview.is_shown());
        let at = h.state.bar_shared.keys.map(|k| k.at);
        assert_eq!(
            at,
            Some(TaskbarHit::Task(i)),
            "Escape goes back to the button"
        );
        assert_eq!(h.state.focused, None);
    }

    #[test]
    fn the_button_keeps_the_keyboard_once_the_window_delete_closed_goes() {
        let (mut h, mut c, [a, b, o], i) = group_with_keys(true);
        tap(&mut h, KEY_ENTER);
        tap(&mut h, KEY_DELETE);
        h.roundtrip(&mut c);
        c.destroy(b);
        h.roundtrip(&mut c);
        assert!(h.state.win(b.id).is_none(), "the window is gone");
        assert_eq!(
            hot_window(&h.state),
            Some(a.id),
            "the panel keeps the keyboard"
        );
        tap(&mut h, KEY_ESC);
        assert!(!h.state.task_preview.is_shown());
        assert_eq!(h.state.focused, None);
        let at = h.state.bar_shared.keys.map(|k| k.at);
        assert_eq!(at, Some(TaskbarHit::Task(i)), "the button keeps it");
        tap(&mut h, KEY_RIGHT);
        let at = h.state.bar_shared.keys.map(|k| k.at);
        assert_eq!(at, Some(TaskbarHit::Task(i + 1)), "Right moves along");
        h.roundtrip(&mut c);
        assert_eq!(c.side.keyboard_focus, None);
        assert!(c.side.keys.is_empty(), "no window hears the arrows");
        tap(&mut h, KEY_ESC);
        assert_eq!(h.state.focused, Some(o.id), "Escape gives it back");
    }

    #[test]
    fn the_panel_goes_with_the_last_window_it_closed_or_when_a_save_prompt_maps() {
        let (mut h, mut c, [a, b, _], _) = group_with_keys(true);
        tap(&mut h, KEY_ENTER);
        tap(&mut h, KEY_DELETE);
        h.roundtrip(&mut c);
        c.destroy(b);
        h.roundtrip(&mut c);
        tap(&mut h, KEY_DELETE);
        h.roundtrip(&mut c);
        c.destroy(a);
        h.roundtrip(&mut c);
        assert!(!h.state.task_preview.is_shown(), "no window left to show");

        let (mut h, mut c, [_, b, _], _) = group_with_keys(true);
        tap(&mut h, KEY_ENTER);
        tap(&mut h, KEY_DELETE);
        h.roundtrip(&mut c);
        assert!(h.state.task_preview.is_shown());
        h.map_dialog(&mut c, "test.app", Some(b), "prompt", (200, 100));
        assert!(
            !h.state.task_preview.is_shown(),
            "the window's save prompt takes the panel down"
        );
    }

    #[test]
    fn a_minimized_window_closed_from_the_panel_comes_up_with_its_save_prompt() {
        let (mut h, mut c, [_, b, _], i) = group_with_keys(true);
        let tree = h.state.bars[0].tree;
        h.state.set_minimized(b.id, true);
        h.state.focus_bar_item(tree, TaskbarHit::Task(i));
        tap(&mut h, KEY_ENTER);
        assert_eq!(hot_window(&h.state), Some(b.id));
        tap(&mut h, KEY_DELETE);
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes, [b.shell], "asked to close");
        assert!(
            h.state.win(b.id).expect("the window").minimized,
            "down until it answers"
        );
        assert!(
            h.state.task_preview.is_shown(),
            "the panel waits on the close"
        );
        let prompt = h.map_dialog(&mut c, "test.app", Some(b), "prompt", (200, 100));
        assert!(
            !h.state.win(b.id).expect("the window").minimized,
            "restored"
        );
        assert!(!h.state.task_preview.is_shown());
        let tree = h.state.win(prompt.id).expect("the prompt").tree;
        assert!(h.state.scene.enabled(tree), "the save prompt shows");
        let at = h.state.bar_shared.keys.map(|k| k.at);
        assert_eq!(
            at,
            Some(TaskbarHit::Task(i)),
            "the button keeps the keys, as with any window"
        );
    }

    #[test]
    fn a_popup_mapping_while_a_close_waits_leaves_the_panel_up() {
        let (mut h, mut c, [_, _, o], _) = group_with_keys(true);
        tap(&mut h, KEY_ENTER);
        tap(&mut h, KEY_DELETE);
        h.roundtrip(&mut c);
        let popup = |h: &mut crate::harness::Harness, on: bool| {
            if let Some(w) = h.state.win_mut(o.id) {
                w.override_redirect = on;
            }
            window_mapped(&mut h.state, o.id);
        };
        popup(&mut h, true);
        assert!(
            h.state.task_preview.is_shown(),
            "an override-redirect popup leaves the panel up"
        );
        popup(&mut h, false);
        assert!(
            !h.state.task_preview.is_shown(),
            "a managed window takes it down"
        );
    }

    #[test]
    fn another_programs_window_mapping_while_a_close_waits_leaves_the_panel_up() {
        let (mut h, mut c, [_, b, _], i) = group_with_keys(true);
        tap(&mut h, KEY_ENTER);
        tap(&mut h, KEY_DELETE);
        h.roundtrip(&mut c);
        let mut other = h.connect_as(4_000_001);
        h.map_titled(&mut other, "test.chat", "Chat", (300, 200));
        assert!(
            on(&h.state, i),
            "another program's window leaves the panel up"
        );
        h.map_titled(&mut c, "test.app", "Save changes?", (200, 100));
        assert!(
            !h.state.task_preview.is_shown(),
            "a window of the closing program takes it down"
        );
        assert!(h.state.win(b.id).is_some());
    }

    #[test]
    fn a_window_of_the_closing_programs_process_on_another_connection_takes_the_panel_down() {
        let (mut h, mut c, _, i) = group_with_keys(true);
        tap(&mut h, KEY_ENTER);
        tap(&mut h, KEY_DELETE);
        h.roundtrip(&mut c);
        assert!(on(&h.state, i));
        let pid = i32::try_from(std::process::id()).unwrap();
        let mut helper = h.connect_as(pid);
        h.map_titled(&mut helper, "test.app", "Save changes?", (200, 100));
        assert!(!h.state.task_preview.is_shown());
    }

    #[test]
    fn end_program_over_the_window_a_close_waits_on_takes_the_panel_down() {
        const PID: i32 = i32::MAX - 4_200;
        let (mut h, _c, [_, b, _], i) = group_with_keys_as(true, Some(PID));
        tap(&mut h, KEY_ENTER);
        tap(&mut h, KEY_DELETE);
        h.dispatch();
        assert!(on(&h.state, i), "the panel waits on the close");
        h.state.ping_runs_out(b.id);
        assert!(
            (h.state.dialogs.views.iter()).any(|v| v.dialog.end_program_pid() == Some(PID)),
            "End Program for the window that did not close"
        );
        assert!(!h.state.task_preview.is_shown());
    }

    #[test]
    fn a_cancelled_save_prompt_leaves_the_panel_up_when_another_window_maps() {
        let (mut h, mut c, [_, b, _], i) = group_with_keys(true);
        let tree = h.state.bars[0].tree;
        tap(&mut h, KEY_ENTER);
        tap(&mut h, KEY_DELETE);
        h.roundtrip(&mut c);
        let prompt = h.map_dialog(&mut c, "test.app", Some(b), "prompt", (200, 100));
        assert!(!h.state.task_preview.is_shown());
        c.destroy(prompt);
        h.roundtrip(&mut c);
        assert!(h.state.win(b.id).is_some(), "the close was cancelled");
        show(&mut h.state, tree, i);
        assert!(on(&h.state, i));
        h.map_titled(&mut c, "test.third", "Third", (300, 200));
        assert!(
            on(&h.state, i),
            "a window of another program leaves the panel up"
        );
    }

    /// A Combine or when_full bar with three `test.app` windows, the panel shown on the button
    /// holding them all, and `others` more programs' windows. With `rows`, the bar takes that many.
    fn group_of_three(
        buttons: crate::config::TaskbarButtons,
        rows: Option<i32>,
        others: usize,
    ) -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        [crate::harness::Toplevel; 3],
        usize,
    ) {
        let mut config = crate::config::Config::default();
        config.taskbar.buttons = buttons;
        config.previews.taskbar = true;
        if let Some(rows) = rows {
            config.taskbar.rows = rows;
        }
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let group =
            ["Alpha", "Beta", "Gamma"].map(|t| h.map_titled(&mut c, "test.app", t, (300, 200)));
        for k in 0..others {
            h.map_titled(&mut c, &format!("test.other{k}"), "Other", (300, 200));
        }
        h.dispatch();
        let bar = &h.state.bars[0];
        let tree = bar.tree;
        let i = (bar.slots.iter())
            .position(|s| s.windows.len() == 3)
            .expect("one button holds the three windows");
        show(&mut h.state, tree, i);
        assert!(on(&h.state, i));
        (h, c, group, i)
    }

    /// The fewest other programs' windows past which `rows` of a 1024 wide when_full bar group
    /// the three `test.app` windows.
    fn when_full_threshold(rows: Option<i32>) -> usize {
        (0..64)
            .find(|&others| {
                let mut config = crate::config::Config::default();
                config.taskbar.buttons = crate::config::TaskbarButtons::WhenFull;
                if let Some(rows) = rows {
                    config.taskbar.rows = rows;
                }
                let mut h = crate::harness::Harness::with_config(config);
                h.output("TEST-1", 1024, 768);
                let mut c = h.connect();
                for t in ["Alpha", "Beta", "Gamma"] {
                    h.map_titled(&mut c, "test.app", t, (300, 200));
                }
                for k in 0..others {
                    h.map_titled(&mut c, &format!("test.other{k}"), "Other", (300, 200));
                }
                h.dispatch();
                h.state.bars[0].slots.iter().any(|s| s.windows.len() == 3)
            })
            .expect("a full bar groups")
    }

    #[test]
    fn closing_a_window_that_splits_a_when_full_group_takes_its_panel_down() {
        for rows in [None, Some(2)] {
            let others = when_full_threshold(rows);
            let (mut h, mut c, [a, b, g], _) =
                group_of_three(crate::config::TaskbarButtons::WhenFull, rows, others);
            pick(&mut h.state, b.id, true);
            h.roundtrip(&mut c);
            assert!(h.state.task_preview.is_shown(), "up while the window goes");
            c.destroy(b);
            h.roundtrip(&mut c);
            let slots = &h.state.bars[0].slots;
            assert!(
                slots.iter().any(|s| s.windows == [a.id])
                    && slots.iter().any(|s| s.windows == [g.id]),
                "{rows:?} rows: one window fewer splits the group"
            );
            assert!(
                !h.state.task_preview.is_shown(),
                "{rows:?} rows: no button holds the panel's windows"
            );
        }
    }

    #[test]
    fn a_panel_follows_its_windows_to_the_button_now_holding_them() {
        let mut config = crate::config::Config::default();
        config.taskbar.buttons = crate::config::TaskbarButtons::Combine;
        config.previews.taskbar = true;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_titled(&mut c, "test.app", "Alpha", (300, 200));
        let o = h.map_titled(&mut c, "test.other", "Other", (300, 200));
        let b = h.map_titled(&mut c, "test.app", "Beta", (300, 200));
        let g = h.map_titled(&mut c, "test.app", "Gamma", (300, 200));
        h.dispatch();
        let bar = &h.state.bars[0];
        let tree = bar.tree;
        let at =
            |s: &State, w: WindowId| (s.bars[0].slots.iter()).position(|s| s.windows.contains(&w));
        let i = at(&h.state, a.id).expect("the group's button");
        assert!(
            i < at(&h.state, o.id).unwrap(),
            "the group leads with its first window"
        );
        show(&mut h.state, tree, i);
        pick(&mut h.state, a.id, true);
        h.roundtrip(&mut c);
        c.destroy(a);
        h.roundtrip(&mut c);
        let moved = at(&h.state, b.id).expect("the group's button");
        assert!(
            moved > at(&h.state, o.id).unwrap(),
            "the group moved past the other button"
        );
        assert!(on(&h.state, moved), "the panel is over the group's button");
        let p = h.state.task_preview.shown.as_ref().unwrap();
        assert_eq!(p.windows.len(), 2);
        assert!(p.windows.contains(&b.id) && p.windows.contains(&g.id));
    }

    #[test]
    fn the_bars_focus_follows_its_panel_to_the_button_now_holding_its_windows() {
        let mut config = crate::config::Config::default();
        config.taskbar.buttons = crate::config::TaskbarButtons::Combine;
        config.previews.taskbar = true;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_titled(&mut c, "test.app", "Alpha", (300, 200));
        let o = h.map_titled(&mut c, "test.other", "Other", (300, 200));
        let b = h.map_titled(&mut c, "test.app", "Beta", (300, 200));
        let g = h.map_titled(&mut c, "test.app", "Gamma", (300, 200));
        h.dispatch();
        let tree = h.state.bars[0].tree;
        let at =
            |s: &State, w: WindowId| (s.bars[0].slots.iter()).position(|s| s.windows.contains(&w));
        let i = at(&h.state, a.id).expect("the group's button");
        h.pointer_to(512.0, 300.0);
        h.state.focus_bar_item(tree, TaskbarHit::Task(i));
        h.until("the focused button's panel", |s| on(s, i));
        c.destroy(a);
        h.roundtrip(&mut c);
        let moved = at(&h.state, b.id).expect("the group's button");
        assert!(
            moved > at(&h.state, o.id).unwrap(),
            "the group moved past the other button"
        );
        assert!(on(&h.state, moved), "the panel is over the group's button");
        let p = h.state.task_preview.shown.as_ref().unwrap();
        assert!(p.windows.contains(&b.id) && p.windows.contains(&g.id));
        let keys_at = h.state.bar_shared.keys.map(|k| k.at);
        assert_eq!(
            keys_at,
            Some(TaskbarHit::Task(moved)),
            "the focus ring follows"
        );
    }

    #[test]
    fn a_click_on_a_thumbnails_close_box_keeps_the_panel_up_for_the_rest() {
        let (mut h, mut c, [a, b, g], i) =
            group_of_three(crate::config::TaskbarButtons::Combine, None, 1);
        let p = h.state.task_preview.shown.as_ref().expect("the panel");
        let k = p.windows.iter().position(|&w| w == b.id).expect("its cell");
        let (r, cell) = (p.layout.rect, p.layout.cells[k]);
        h.pointer_to(
            f64::from(r.x + cell.x + cell.width / 2),
            f64::from(r.y + cell.y + cell.height / 2),
        );
        let p = h.state.task_preview.shown.as_ref().expect("the panel");
        assert_eq!(p.hot, Some(k), "the pointer lights the cell");
        let close = p.layout.close(k).expect("the hot cell's close box");
        h.click(
            f64::from(r.x + close.x + close.width / 2),
            f64::from(r.y + close.y + close.height / 2),
        );
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes, [b.shell], "asked to close");
        assert!(on(&h.state, i), "the panel stays while the window goes");
        c.destroy(b);
        h.roundtrip(&mut c);
        let p = h
            .state
            .task_preview
            .shown
            .as_ref()
            .expect("the panel stays");
        assert_eq!(p.windows.len(), 2);
        assert!(
            p.windows.contains(&a.id) && p.windows.contains(&g.id),
            "the other two show"
        );
        assert!(!p.keys, "the pointer gave it no keys");
        let at = h.state.pointer_location();
        let under = hit(&h.state, at.x, at.y);
        assert!(under.is_some(), "a cell sits under the still pointer");
        assert_eq!(p.hot, under, "the cell under the pointer is hot");
        assert!(h.state.task_preview.peeking, "and peeked at");
    }

    #[test]
    fn the_window_the_bar_took_the_keyboard_from_closing_leaves_it_on_the_bar() {
        let (mut h, mut c, [_, b, o], i) = group_with_keys(true);
        c.destroy(o);
        h.roundtrip(&mut c);
        let at = h.state.bar_shared.keys.map(|k| k.at);
        assert_eq!(at, Some(TaskbarHit::Task(i)));
        tap(&mut h, KEY_ESC);
        assert_eq!(h.state.focused, Some(b.id), "the top window takes it");
    }

    #[test]
    fn a_reader_follows_the_hot_cell_of_the_panel_with_the_arrows() {
        let (mut h, _c, [a, _, _], _) = group_with_keys(true);
        tap(&mut h, KEY_ENTER);
        tap(&mut h, KEY_RIGHT);
        assert_eq!(hot_window(&h.state), Some(a.id));
        let tree = access(&h.state).expect("the panel's tree");
        let alpha = tree.find(reprisekit::access::accesskit::Role::Button, "Alpha");
        assert_eq!(alpha, Some(tree.focus()));
        let p = h.state.task_preview.shown.as_ref().unwrap();
        let (c, r) = (p.layout.cells[p.hot.unwrap()], p.layout.rect);
        let cell = Rect::new(r.x + c.x, r.y + c.y, c.width, c.height);
        assert_eq!(crate::access::focus_rect(&h.state), Some(cell));
    }

    const PLAYER: &str = "org.mpris.MediaPlayer2.mpv";

    /// One player, `status`, with Previous live as `previous` says.
    fn player(about: reprisebus::mpris::About, status: &str, previous: bool) -> Players {
        let mut p = Players::default();
        p.add(
            PLAYER,
            &crate::previewmedia::tests::status(status, previous),
            about,
        );
        p
    }

    fn by_pid(pid: i32) -> reprisebus::mpris::About {
        reprisebus::mpris::About {
            pid: Some(pid as u32),
            ..Default::default()
        }
    }

    /// The screen point at the middle of the shown panel's cell `i` media button `t`.
    fn media_point(h: &crate::harness::Harness, i: usize, t: Transport) -> (f64, f64) {
        let p = h.state.task_preview.shown.as_ref().expect("the panel");
        let b = taskpreview::media_button(&p.layout, i, t).expect("a media row");
        let r = p.layout.rect;
        let x = f64::from(r.x + b.x + b.width / 2);
        (x, f64::from(r.y + b.y + b.height / 2))
    }

    fn sent(h: &crate::harness::Harness) -> Vec<(String, &'static str)> {
        h.state.preview_players.sent.clone()
    }

    #[test]
    fn a_window_whose_process_plays_gets_media_buttons_a_click_presses_and_the_panel_stays() {
        const PID: i32 = 5_000_101;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect_as(PID);
        let a = h.map_toplevel(&mut c, "player", 300, 200);
        let mut o = h.connect();
        h.map_toplevel(&mut o, "other", 300, 200);
        h.state.preview_players.players = player(by_pid(PID), "Playing", false);
        let (i, _, _) = centre(&h, a.id);
        let tree = h.state.bars[0].tree;
        show(&mut h.state, tree, i);
        let p = h.state.task_preview.shown.as_ref().unwrap();
        assert!(p.layout.media(0).is_some(), "a media row");
        let np = p.players[0]
            .as_ref()
            .map(|(bus, np)| (bus.as_str(), np.playing));
        assert_eq!(np, Some((PLAYER, true)));
        let (x, y) = media_point(&h, 0, Transport::PlayPause);
        h.pointer_to(x, y);
        h.button(crate::input::BTN_LEFT, true);
        assert!(sent(&h).is_empty(), "nothing before the release");
        h.button(crate::input::BTN_LEFT, false);
        assert_eq!(sent(&h), [(PLAYER.to_string(), "PlayPause")]);
        assert!(h.state.task_preview.is_shown(), "the panel stays");
        let (x, y) = media_point(&h, 0, Transport::Previous);
        h.pointer_to(x, y);
        h.button(crate::input::BTN_LEFT, true);
        h.button(crate::input::BTN_LEFT, false);
        assert_eq!(sent(&h).len(), 1, "a greyed Previous presses nothing");
        assert!(h.state.task_preview.is_shown());
    }

    #[test]
    fn a_press_let_go_off_its_button_presses_nothing() {
        const PID: i32 = 5_000_102;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect_as(PID);
        let a = h.map_toplevel(&mut c, "player", 300, 200);
        h.state.preview_players.players = player(by_pid(PID), "Paused", true);
        let (i, _, _) = centre(&h, a.id);
        let tree = h.state.bars[0].tree;
        show(&mut h.state, tree, i);
        let (x, y) = media_point(&h, 0, Transport::Next);
        h.pointer_to(x, y);
        h.button(crate::input::BTN_LEFT, true);
        h.pointer_to(x + 40.0, y);
        h.button(crate::input::BTN_LEFT, false);
        assert!(sent(&h).is_empty());
        assert!(h.state.task_preview.is_shown());
    }

    #[test]
    fn the_buttons_follow_the_player_and_the_panel_grows_and_shrinks_its_media_row() {
        const PID: i32 = 5_000_103;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect_as(PID);
        let a = h.map_toplevel(&mut c, "player", 300, 200);
        let (i, _, _) = centre(&h, a.id);
        let tree = h.state.bars[0].tree;
        show(&mut h.state, tree, i);
        let height = |h: &crate::harness::Harness| {
            let p = h.state.task_preview.shown.as_ref().expect("the panel");
            (
                p.layout.rect.height,
                p.players[0].as_ref().map(|(_, np)| np.playing),
            )
        };
        let (plain, none) = height(&h);
        assert_eq!(none, None);
        h.state.preview_players.players = player(by_pid(PID), "Playing", true);
        players_changed(&mut h.state);
        assert_eq!(height(&h), (plain + 28, Some(true)), "a player came");
        h.state.preview_players.players = player(by_pid(PID), "Paused", true);
        players_changed(&mut h.state);
        assert_eq!(height(&h), (plain + 28, Some(false)), "it paused");
        h.state.preview_players.players = Players::default();
        players_changed(&mut h.state);
        assert_eq!(height(&h), (plain, None), "it went");
    }

    const KEY_TAB: u32 = 15;
    const KEY_SPACE: u32 = 57;

    #[test]
    fn tab_from_a_one_window_button_steps_through_its_media_buttons_and_on_along_the_bar() {
        let (mut h, _c, _, i) = group_with_keys(true);
        h.state.preview_players.players = player(
            reprisebus::mpris::About {
                pid: Some(5_000_105),
                desktop_entry: "test.other".into(),
                ..Default::default()
            },
            "Playing",
            false,
        );
        tap(&mut h, KEY_RIGHT);
        h.until("the one window's panel", |s| on(s, i + 1));
        let focus = |h: &crate::harness::Harness| {
            (h.state.task_preview.shown.as_ref()).and_then(|p| p.media_focus)
        };
        let at = |h: &crate::harness::Harness| h.state.bar_shared.keys.map(|k| k.at);
        tap(&mut h, KEY_TAB);
        assert_eq!(focus(&h), Some(Transport::PlayPause), "Previous is greyed");
        assert!(has_keys(&h.state), "the panel draws the focus");
        tap(&mut h, KEY_SPACE);
        assert_eq!(sent(&h), [(PLAYER.to_string(), "PlayPause")]);
        tap(&mut h, KEY_ESC);
        assert_eq!(focus(&h), None);
        assert!(on(&h.state, i + 1), "Escape went back to the button");
        assert_eq!(at(&h), Some(TaskbarHit::Task(i + 1)));
        tap(&mut h, KEY_TAB);
        tap(&mut h, KEY_TAB);
        assert_eq!(focus(&h), Some(Transport::Next));
        let tree = access(&h.state).expect("the panel's tree");
        let focused = tree
            .get(tree.focus())
            .and_then(|n| n.label().map(str::to_string));
        assert_eq!(focused.as_deref(), Some("Next"), "a reader follows");
        tap(&mut h, KEY_TAB);
        assert_eq!(focus(&h), None);
        assert_ne!(
            at(&h),
            Some(TaskbarHit::Task(i + 1)),
            "past the last, the bar's focus moves on"
        );
        assert_eq!(h.state.focused, None, "no window came up");
    }

    #[test]
    fn tab_takes_the_keyboard_to_the_hot_windows_media_buttons_and_escape_back() {
        let (mut h, _c, _, _) = group_with_keys(true);
        h.state.preview_players.players = player(
            reprisebus::mpris::About {
                pid: Some(5_000_104),
                desktop_entry: "test.app".into(),
                ..Default::default()
            },
            "Playing",
            false,
        );
        tap(&mut h, KEY_ENTER);
        let focus = |h: &crate::harness::Harness| {
            (h.state.task_preview.shown.as_ref()).and_then(|p| p.media_focus)
        };
        tap(&mut h, KEY_TAB);
        assert_eq!(focus(&h), Some(Transport::PlayPause), "Previous is greyed");
        tap(&mut h, KEY_SPACE);
        assert_eq!(sent(&h), [(PLAYER.to_string(), "PlayPause")]);
        tap(&mut h, KEY_TAB);
        assert_eq!(focus(&h), Some(Transport::Next));
        tap(&mut h, KEY_ENTER);
        assert_eq!(sent(&h).last(), Some(&(PLAYER.to_string(), "Next")));
        let tree = access(&h.state).expect("the panel's tree");
        let focused = tree
            .get(tree.focus())
            .and_then(|n| n.label().map(str::to_string));
        assert_eq!(
            focused.as_deref(),
            Some("Next"),
            "a reader follows the button"
        );
        tap(&mut h, KEY_TAB);
        assert_eq!(focus(&h), None, "past the last, back on the cell");
        tap(&mut h, KEY_TAB);
        tap(&mut h, KEY_ESC);
        assert_eq!(focus(&h), None);
        assert!(
            h.state.task_preview.is_shown(),
            "Escape went back to the cell"
        );
        tap(&mut h, KEY_ESC);
        assert!(!h.state.task_preview.is_shown());
        assert_eq!(h.state.focused, None, "no window came up");
    }

    #[test]
    fn with_previews_off_enter_on_a_group_lists_its_windows() {
        let (mut h, _c, _, i) = group_with_keys(false);
        tap(&mut h, KEY_ENTER);
        assert!(!h.state.task_preview.is_shown());
        assert_eq!(
            h.state.menu_root(),
            Some(crate::menuview::MenuRoot::WindowList(i))
        );
        assert_eq!(h.state.focused, None);
    }

    /// Two windows on their own task buttons on a 1920x1080 output in `look`, `text`% and `scale`,
    /// the pointer resting on the first until its panel shows; returns both buttons and the panel.
    fn resting_on_the_first_button(
        look: &str,
        text: u32,
        scale: i32,
    ) -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        [Rect; 2],
        Rect,
    ) {
        resting_on_the_first_button_at(look, text, scale, Edge::Bottom)
    }

    /// As `resting_on_the_first_button`, with the bar on `edge`.
    fn resting_on_the_first_button_at(
        look: &str,
        text: u32,
        scale: i32,
        edge: Edge,
    ) -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        [Rect; 2],
        Rect,
    ) {
        let toml =
            format!("[appearance]\ninterface = \"{look}\"\n[accessibility]\ntext_size = {text}\n");
        let mut config = crate::config::Config::parse(&toml).unwrap();
        config.taskbar.position = edge;
        let mut h = crate::harness::Harness::with_config(config);
        let out = h.output("TEST-1", 1920, 1080);
        let scale = smithay::output::Scale::Integer(scale);
        out.change_current_state(None, None, Some(scale), None);
        h.state.update_layout();
        let mut c = h.connect();
        let ws = [
            h.map_toplevel(&mut c, "one", 300, 200).id,
            h.map_toplevel(&mut c, "two", 300, 200).id,
        ];
        let buttons = ws.map(|w| {
            let (i, _, _) = centre(&h, w);
            let bar = &h.state.bars[0];
            let (o, r) = (h.state.bar_drawn(&bar.output).shown, bar.layout.tasks[i]);
            Rect::new(o.x + r.x, o.y + r.y, r.width, r.height)
        });
        let (i, x, y) = centre(&h, ws[0]);
        assert_eq!(i, 0, "the first window's button comes first");
        h.pointer_to(x, y);
        rest(&mut h, "the panel on a rest", |s| on(s, 0));
        let panel = h.state.task_preview.shown.as_ref().unwrap().layout.rect;
        (h, c, buttons, panel)
    }

    const LOOKS: [&str; 3] = ["classic", "blue", "glass"];

    #[test]
    fn a_slow_move_up_from_the_button_to_its_panel_keeps_the_panel() {
        for look in LOOKS {
            for text in [100, 200] {
                for scale in [1, 2] {
                    let (mut h, _c, [b, _], panel) = resting_on_the_first_button(look, text, scale);
                    let at = |h: &crate::harness::Harness| {
                        (look, text, scale, h.state.pointer_location())
                    };
                    let x = f64::from(b.x + b.width / 2);
                    let step = 1.0 / f64::from(scale);
                    let mut y = f64::from(b.y + b.height / 2);
                    while y >= f64::from(panel.bottom() - 4) {
                        y -= step;
                        h.pointer_to(x, y);
                        assert!(on(&h.state, 0), "{:?}: the panel stays open", at(&h));
                    }
                }
            }
        }
    }

    #[test]
    fn leaving_the_button_sideways_switches_or_closes_the_panel() {
        for look in LOOKS {
            for text in [100, 200] {
                for scale in [1, 2] {
                    let what = (look, text, scale);
                    let step = 1.0 / f64::from(scale);
                    let walk = |h: &mut crate::harness::Harness, from: (f64, f64), to_x: f64| {
                        let (mut x, y) = from;
                        while x < to_x {
                            x += step;
                            h.pointer_to(x, y);
                        }
                    };
                    let (mut h, _c, [a, b], _) = resting_on_the_first_button(look, text, scale);
                    let row = f64::from(a.y + a.height / 2);
                    walk(
                        &mut h,
                        (f64::from(a.x + a.width / 2), row),
                        f64::from(b.x + 2),
                    );
                    rest(&mut h, "the next button's panel", |s| on(s, 1));
                    let panel = h.state.task_preview.shown.as_ref().unwrap().layout.rect;
                    let past = f64::from(b.right().max(panel.right()) + 2);
                    walk(&mut h, (f64::from(b.x + b.width / 2), row), past);
                    assert!(
                        !h.state.task_preview.is_shown(),
                        "{what:?}: closed on the empty bar"
                    );

                    let (mut h, _c, [a, b], panel) = resting_on_the_first_button(look, text, scale);
                    let x = f64::from(a.x + a.width / 2);
                    let gap = f64::from(a.y) - step;
                    h.pointer_to(x, gap);
                    assert!(on(&h.state, 0), "{what:?}: open above the button");
                    // Past the gap to the next button too: a panel narrower than its button ends
                    // before the gap, which keeps the panel.
                    let past = f64::from((a.right().max(panel.right()) + 2).max(b.x + 2));
                    walk(&mut h, (x, gap), past);
                    assert!(!on(&h.state, 0), "{what:?}: off the panel past it");
                    let shown = h.state.task_preview.shown.as_ref();
                    let end = shown.map_or(b.right(), |p| p.layout.rect.right().max(b.right()));
                    walk(&mut h, (past, gap), f64::from(end + 2));
                    assert!(
                        !h.state.task_preview.is_shown(),
                        "{what:?}: closed past the last button and its panel"
                    );
                }
            }
        }
    }

    /// Walks the pointer from `from` to `to` in steps of `step`, along x then y.
    fn walk_to(h: &mut crate::harness::Harness, from: (f64, f64), to: (f64, f64), step: f64) {
        let (mut x, mut y) = from;
        let toward = |v: f64, end: f64| {
            if (end - v).abs() <= step {
                end
            } else {
                v + step.copysign(end - v)
            }
        };
        while x != to.0 {
            x = toward(x, to.0);
            h.pointer_to(x, y);
            assert!(h.state.task_preview.is_shown(), "open at {:?}", (x, y));
        }
        while y != to.1 {
            y = toward(y, to.1);
            h.pointer_to(x, y);
            assert!(h.state.task_preview.is_shown(), "open at {:?}", (x, y));
        }
    }

    #[test]
    fn moving_from_one_task_button_to_the_next_switches_the_panel_at_once() {
        for edge in [Edge::Bottom, Edge::Left] {
            for look in LOOKS {
                for text in [100, 200] {
                    for scale in [1, 2] {
                        let what = (edge, look, text, scale);
                        let step = 1.0 / f64::from(scale);
                        let mid =
                            |r: Rect| (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
                        let (mut h, _c, [a, b], _) =
                            resting_on_the_first_button_at(look, text, scale, edge);
                        walk_to(&mut h, mid(a), mid(b), step);
                        assert!(on(&h.state, 1), "{what:?}: straight across");

                        let (mut h, _c, [a, b], _) =
                            resting_on_the_first_button_at(look, text, scale, edge);
                        let off = match edge {
                            Edge::Bottom => (mid(a).0, f64::from(a.y) - step),
                            _ => (f64::from(a.right()), mid(a).1),
                        };
                        walk_to(&mut h, mid(a), off, step);
                        let beside = match edge {
                            Edge::Bottom => (mid(b).0, off.1),
                            _ => (off.0, mid(b).1),
                        };
                        walk_to(&mut h, off, beside, step);
                        walk_to(&mut h, beside, mid(b), step);
                        assert!(on(&h.state, 1), "{what:?}: over the bar's edge rows");
                    }
                }
            }
        }
    }
}
