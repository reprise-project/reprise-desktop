//! The dialogs on the scene (`State::dialogs`, a stack; the top one has the keyboard), placed on the
//! output under the pointer, with key and pointer routing. Model, layout and drawing live in `dialog.rs`.
//!
//! Each dialog is one tree in `layers.menu`: `content` (the client area, the only part the glass
//! backdrop sees), the frame's `Backdrop`, then the buffer. A Welcome panel stands over a still of
//! every output (`show_grey_still`) that fades to grey.

mod browse;
mod complete;
mod draw;
mod input;
mod outcome;
mod power;
mod stack;

#[cfg(test)]
pub(crate) mod tests;

use std::collections::BTreeMap;
use std::sync::atomic::AtomicU64;

use reprisekit::cues::Cues;
use reprisekit::keys::{Key, special_key};
use reprisekit::pointer::DoubleClick;
use reprisescene::{BufferId, TreeId};
use smithay::input::keyboard::{KeysymHandle, ModifiersState};
use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;

use crate::compositor::State;
use crate::dialog::{Dialog, DialogHit, DialogLayout, Outcome, Style};
use crate::glass::{Backdrop, frame_pane};
use crate::raster::{Canvas, Rect};
use crate::textedit::EditKey;
use crate::window::keep_inside;

#[derive(Default)]
pub struct Dialogs {
    pub views: Vec<DialogView>,
    /// Boxes raised while a Welcome panel was up, oldest first; they open once no panel is.
    pub held: Vec<Dialog>,
    /// Counts blinks for the top dialog's label tip while the pointer rests on a label.
    tip_timer: Option<RegistrationToken>,
    /// The top dialog has the keyboard until a window takes the focus.
    pub active: bool,
    pub run_history: Vec<String>,
    /// The last box about a program that did not start (`startfail`).
    pub start_failed: Option<u64>,
    /// The pinned folders, for the desktop's folder menus.
    pub pins: Option<reprisefs::pins::Pins>,
    /// The file dialog children Browse... started, each over its dialog.
    pub browsing: Vec<browse::Browsing>,
    /// The line being checked of each Run box; an answer for another line starts nothing.
    pub checking: BTreeMap<u64, String>,
    /// The dialog last seen with the keyboard ([`State::follow_consent_keyboard`]).
    pub keyboard_holder: Option<u64>,
    /// The clock's start for moving parts ([`reprisekit::raster::Canvas::set_clock`]).
    epoch: Option<std::time::Instant>,
    /// The timer drawing a dialog's moving parts again, and that dialog.
    pub(crate) motion: Option<(RegistrationToken, u64)>,
}

pub struct DialogView {
    pub dialog: Dialog,
    /// Unique for the compositor's run, so deferred work finds its dialog or learns it is gone.
    pub id: u64,
    /// Creation order among task buttons with the same anchor (`taskbar::next_seq`).
    pub seq: u64,
    /// Pinned slots before its task button (`taskbar::Place`); `usize::MAX` until a drag moves it.
    pub anchor: usize,
    /// The dialog this one was opened over, which takes no input meanwhile.
    pub parent: Option<u64>,
    pub layout: DialogLayout,
    pub(crate) tree: TreeId,
    /// The client area alone: what the glass backdrop sees. Empty when no glass is translucent.
    content: BufferId,
    /// What `content` shows, so an unchanged redraw uploads nothing.
    content_shown: Option<(Canvas, Rect, i32)>,
    glass_tree: TreeId,
    backdrop: Backdrop,
    buffer: BufferId,
    /// Run's open drop list, over `buffer` and free to reach past the dialog's edges.
    list: BufferId,
    pub x: i32,
    pub y: i32,
    pub output: Output,
    /// Last press in the field, a form's edit field or list row, as (item, row), for double clicks.
    field_press: DoubleClick<(usize, Option<usize>)>,
    wheel: reprisekit::pointer::WheelCarry,
    /// Icons the last draw used, so a caret blink skips the lookups.
    icons: Option<(IconKey, DialogIcons)>,
    /// The target the last draw was for; an output's turn or scale changing draws again.
    drawn_for: Option<reprisekit::raster::Target>,
    /// Whether the last draw lit its field for typing ([`State::dialog_takes_typing`]).
    pub(crate) keyed: bool,
    /// Keyboard cues: a pointer-opened dialog starts without them ([`Cues::key`]), a key-opened one has them.
    pub cues: Cues,
    /// A Welcome panel's stills, one per output, fading in, and when the fade began.
    fade: Option<(Vec<BufferId>, std::time::Instant)>,
    /// The default button's pulse while the dialog draws with a clock; the next such draw
    /// after one without starts a new one.
    pulse: Option<reprisekit::anim::Pulse>,
    /// Its last draw had a pulse at rest, waiting for input ([`State::stir_dialog_pulse`]).
    rests: bool,
    /// The side it opened on, with that one's outputs for a Welcome panel
    /// ([`State::move_dialogs_off_scene`]).
    screens: (crate::console::Side, Vec<(Rect, f64)>),
}

impl DialogView {
    pub fn tree(&self) -> TreeId {
        self.tree
    }

    pub fn rect(&self) -> Rect {
        Rect::new(self.x, self.y, self.layout.size.0, self.layout.size.1)
    }
}

const FADE: std::time::Duration = std::time::Duration::from_millis(1000);

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// A key press the top dialog takes: keysyms, modifier mask (`keys::mask`), and its editing key if any.
#[derive(Clone, Debug, PartialEq)]
pub struct DialogKey {
    pub syms: Vec<u32>,
    pub mods: u32,
    pub edit: Option<EditKey>,
}

/// The key of a panel that `sym` is, keypad included and whatever else is held.
#[expect(non_upper_case_globals)] // xkb keysym names in patterns
pub fn panel_key(sym: u32, mods: u32) -> Option<Key> {
    use crate::keys::*;
    Some(match sym {
        KEY_Left | KEY_KP_Left => Key::Left,
        KEY_Right | KEY_KP_Right => Key::Right,
        KEY_Home | KEY_KP_Home => Key::Home,
        KEY_End | KEY_KP_End => Key::End,
        KEY_space => Key::Space,
        KEY_Menu => Key::Menu,
        KEY_F10 if mods & !(MOD_CAPS | MOD_MOD2) == MOD_SHIFT => Key::Menu,
        KEY_F4 => return None,
        _ => return special_key(sym, mods & MOD_SHIFT != 0, false),
    })
}

impl DialogKey {
    /// The first keysym's [`panel_key`] that `takes` lets by, else the edit, for the panel's field.
    pub fn panel_key(&self, takes: impl Fn(&Key) -> bool) -> Option<Key> {
        (self.syms.iter().find_map(|&s| panel_key(s, self.mods).filter(&takes)))
            .or_else(|| self.edit.clone().map(Key::Edit))
    }

    /// The press `handle` stands for under `mods`; the key route sets the editing key from xkb state.
    pub fn of(mods: &ModifiersState, handle: &KeysymHandle<'_>) -> DialogKey {
        DialogKey {
            syms: handle.modified_syms().iter().map(|s| s.raw()).collect(),
            mods: crate::keys::mask(mods),
            edit: None,
        }
    }
}

/// Take what the dialogs keep from the state file read at start; runs once after `State::new`.
pub fn setup(state: &mut State) {
    if let Some(p) = state.persisted.clone() {
        take_saved(state, &p);
    }
    state.dialogs.pins = Some(reprisefs::pins::Pins::start(|| {}));
}

/// The Run history is written back when an older build left a password in it.
pub fn take_saved(state: &mut State, p: &crate::state::Persisted) {
    let mut history = Vec::new();
    for cmd in p.run_history.iter().rev() {
        crate::dialog::remember(&mut history, cmd);
    }
    match history == p.run_history {
        true => state.dialogs.run_history = history,
        false => state.keep_run_history(history),
    }
}

impl State {
    /// `history` is Run's from here on, in the state file too.
    pub(crate) fn keep_run_history(&mut self, history: Vec<String>) {
        self.dialogs.run_history = history;
        if let Some(read) = self.state_read() {
            crate::state::save_dialogs(read, &self.dialogs.run_history);
        }
    }

    pub fn clear_run_history(&mut self) {
        self.keep_run_history(Vec::new());
    }
}

/// Hides the underlines of every dialog but the one at stack index `keyboard`; whether any were
/// out.
fn blur_cues_without_keyboard<'a>(
    cues: impl Iterator<Item = &'a mut Cues>,
    keyboard: Option<usize>,
) -> bool {
    let mut blurred = false;
    for (i, c) in cues.enumerate() {
        if Some(i) != keyboard {
            blurred |= c.blur();
        }
    }
    blurred
}

/// A reader's Focus at dialog point `at`: the control there takes the keyboard and the focus
/// rectangles come out, as a key brings them. Whether the dialog needs a redraw.
pub(crate) fn reader_focus(
    dialog: &mut Dialog,
    cues: &mut Cues,
    layout: &DialogLayout,
    at: (i32, i32),
    text: &reprisekit::text::TextRenderer,
    px: u32,
) -> bool {
    let cued = cues.key(false);
    dialog.focus_at(layout, at.0, at.1, text, px) == Outcome::Redraw || cued
}

/// The stack order after raising dialog `index`: its family (parent chain up to a root dialog, and
/// everything opened over any of them) moves to the top in current order. `links` is `(id, parent)`, bottom first.
fn raise_order(links: &[(u64, Option<u64>)], index: usize) -> Vec<usize> {
    let parent = |i: usize| links[i].1.and_then(|p| links.iter().position(|&(id, _)| id == p));
    let root = |mut i: usize| {
        while let Some(p) = parent(i) {
            i = p;
        }
        i
    };
    let top = root(index);
    let (family, rest): (Vec<usize>, Vec<usize>) = (0..links.len()).partition(|&i| root(i) == top);
    rest.into_iter().chain(family).collect()
}

/// Where a dialog of `size` at `origin` goes when its output's usable area becomes `area`: moved as
/// little as keeps it inside; `None` for no area or a Welcome panel.
fn refit_origin(
    d: &Dialog,
    origin: (i32, i32),
    size: (i32, i32),
    area: Rect,
) -> Option<(i32, i32)> {
    if area.width <= 0 || matches!(d.style, Style::Welcome(_)) {
        return None;
    }
    Some(keep_inside(origin, size, area))
}

/// Layout point in dialog pixels. Flooring keeps the pixel under the pointer left of or above the layout origin.
fn to_local(lx: f64, ly: f64, origin: (i32, i32)) -> (i32, i32) {
    (lx.floor() as i32 - origin.0, ly.floor() as i32 - origin.1)
}

/// The renderer measures text for a byte index in an edit field.
pub fn hit(
    v: &DialogView,
    lx: f64,
    ly: f64,
    text: &reprisekit::text::TextRenderer,
    theme: &crate::theme::Theme,
) -> Option<DialogHit> {
    let (x, y) = to_local(lx, ly, (v.x, v.y));
    v.layout.hit(&v.dialog, x, y, text, theme.fonts.size_px)
}

/// The glass a dialog's backdrop covers, local to the dialog: the whole frame with look-rounded outer
/// corners, client clear; nothing without glass or `wanted` (`glass::wanted`), or for a Welcome panel.
fn glass_pane(
    theme: &crate::theme::Theme,
    wanted: bool,
    layout: &DialogLayout,
) -> Option<crate::glass::Pane> {
    match (theme.glass(), &layout.frame) {
        (Some(g), Some(f)) if wanted => Some(frame_pane(f, g.corner, false)),
        _ => None,
    }
}

#[derive(Clone, PartialEq, Eq)]
struct IconKey {
    scale: i32,
    icon: Option<String>,
}

struct DialogIcons {
    icon: Option<Canvas>,
    caption: Option<Canvas>,
}

fn icon_key(d: &Dialog, scale: i32) -> IconKey {
    IconKey { scale, icon: d.icon.clone() }
}

/// The client area out of the full raster `canvas` (drawn at `scale`) and its logical rect; None without a frame.
fn client_part(canvas: &Canvas, layout: &DialogLayout, scale: i32) -> Option<(Canvas, Rect)> {
    let client = layout.frame.as_ref()?.client;
    let r = client.scaled(scale);
    let mut out = Canvas::new(r.width.max(1) as u32, r.height.max(1) as u32);
    out.blit_canvas(-r.x, -r.y, canvas);
    Some((out, client))
}
