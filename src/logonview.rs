//! A login screen's host glue, shared by the greeter and the lock. The screen covers one output, a
//! backdrop the rest.

use std::time::Instant;

use reprisekit::compose::Press;
use reprisekit::interface::Interface;
use reprisekit::interfaces::logon::{
    Drawn, Transition, draw_spinner, logon_changed, logon_column, logon_fit_media, logon_region,
    redraw_logon_within, spin_elapsed, spin_step, spinner_rect,
};
use reprisekit::logon::{self, Logon, LogonAction, LogonKey, LogonLayout, Motion, Moves, Part};
use reprisekit::pointer::Interaction;
use reprisekit::raster::{Canvas, Rect, Target};
use reprisekit::text::TextRenderer;
use reprisekit::textedit::{EditKey, key_for};
use reprisekit::theme::Theme;
use reprisescene::{BufferId, RectId, TreeId};
use smithay::backend::input::InputTime;
use smithay::input::keyboard::{Keycode, KeysymHandle, ModifiersState, xkb};
use smithay::input::pointer::AxisFrame;
use smithay::output::Output;
use smithay::utils::{Logical, Point, Rectangle};
use zeroize::Zeroizing;

use crate::compose::Compose;
use crate::compositor::State;
use crate::editkeys::KeyText;
use crate::keys;
use crate::menuview::{MenuFrom, MenuKind};
use crate::startmenu::{MenuItem, MenuStyle};

/// In device px: the largest tile any interface draws, at scale 2.
pub const USER_PICTURE: i32 = 256;

/// One host of a login screen. The view comes with the text renderer, borrowed apart from it.
pub struct Host {
    pub view: fn(&mut State) -> Option<(&mut LogonView, &TextRenderer)>,
    pub act: fn(&mut State, LogonAction),
    pub caps_lock: fn(&State) -> bool,
    pub moves: fn(&State) -> Moves,
}

pub fn moves(state: &State) -> Moves {
    match state.config.effects.logon_animation {
        true => Moves::Full,
        false => Moves::Off,
    }
}

pub struct LogonView {
    pub model: Logon,
    pub covers: Vec<Cover>,
    /// In layout coordinates.
    pub layout: Option<LogonLayout>,
    pub compose: Option<Compose>,
    /// The part that had the keyboard at the last press `compose` heard.
    composing: Part,
    /// Drawn but not shown, and takes no pointer.
    pub hidden: bool,
    wheel: reprisekit::pointer::WheelCarry,
    /// The last press was a key, not a click.
    keyed: bool,
    /// The change playing. Its frames draw into `shown`, so it ends by settling there or with a
    /// whole draw.
    pub play: Option<Play>,
    /// The canvas last on the screen's buffer, which frames draw into.
    pub shown: Option<Canvas>,
    /// When the busy ring would have been at step 0 had it turned since; None while still.
    pub ring: Option<Instant>,
    /// What the canvas shown was last painted for: the model as [`Logon::drawn`], the theme at its
    /// scale, the output's target and whether the screen was hidden.
    painted: Option<(Logon, Theme, Target, bool)>,
}

/// `since`: when its first frame showed with no session fade's black over it.
pub struct Play {
    pub t: Transition,
    pub since: Option<Instant>,
    /// Builds the change again over a new layout.
    motion: Motion,
    /// After a refit: the next draw builds it again at the same point.
    relaid: bool,
}

impl Play {
    /// In ms; 0 until its first frame.
    pub fn at(&self, now: Instant) -> u32 {
        (self.since).map_or(0, |s| now.saturating_duration_since(s).as_millis() as u32)
    }
}

impl LogonView {
    pub fn new(model: Logon, compose: Option<Compose>) -> LogonView {
        LogonView {
            composing: model.focus,
            model,
            covers: Vec::new(),
            layout: None,
            compose,
            hidden: false,
            wheel: Default::default(),
            keyed: false,
            play: None,
            shown: None,
            ring: None,
            painted: None,
        }
    }

    /// Forgets a dead key or Compose sequence.
    fn end_sequence(&mut self) {
        if let Some(c) = self.compose.as_mut() {
            c.end();
        }
    }

    /// None while hidden.
    pub fn part_at(&self, pos: Point<f64, Logical>) -> Option<Part> {
        let l = self.layout.as_ref().filter(|_| !self.hidden)?;
        logon::hit(l, pos.x.floor() as i32, pos.y.floor() as i32)
    }

    /// A window over the output holding [`logon::access`]'s nodes. None while hidden or before its
    /// first layout.
    pub fn access(&self) -> Option<reprisekit::access::Tree> {
        use reprisekit::access::{self as ax, accesskit::Role};
        let l = self.layout.as_ref().filter(|_| !self.hidden)?;
        let mut root = ax::node(Role::Window, l.output);
        root.set_label(self.model.title());
        let mut tree = ax::Tree::new(root);
        logon::access(&self.model, l, &mut tree);
        Some(tree)
    }

    /// On the dialog, the now-playing strip or a part; never while hidden.
    pub fn covers_point(&self, pos: Point<f64, Logical>) -> bool {
        let (x, y) = (pos.x.floor() as i32, pos.y.floor() as i32);
        self.part_at(pos).is_some()
            || (self.layout.as_ref())
                .filter(|_| !self.hidden)
                .is_some_and(|l| [l.dialog, l.media].iter().flatten().any(|d| d.contains(x, y)))
    }
}

/// The backdrop, a wall for a picture over it when asked for, and on the screen's output the login
/// screen on top.
pub struct Cover {
    pub output: Output,
    pub tree: TreeId,
    pub rect: RectId,
    pub wall: Option<BufferId>,
    pub screen: Option<BufferId>,
}

impl Cover {
    /// Without a size until [`fit_cover`].
    pub fn new(state: &mut State, layer: TreeId, output: &Output) -> Cover {
        let tree = state.scene.tree_create(layer);
        let rect = state.scene.rect_create(tree, (0, 0), [0.0; 4]);
        Cover { output: output.clone(), tree, rect, wall: None, screen: None }
    }
}

pub fn fit_cover(state: &mut State, c: &mut Cover, color: Option<[f32; 4]>, wall: bool) {
    let b = state.layout_box(Some(&c.output));
    let scene = &mut state.scene;
    scene.set_position(c.tree, b.x, b.y);
    scene.rect_set_size(c.rect, (b.width, b.height));
    scene.rect_set_color(c.rect, color.unwrap_or([0.0; 4]));
    scene.set_enabled(c.rect, color.is_some());
    match (wall, c.wall) {
        (true, None) => {
            let wall = scene.buffer_create(c.tree);
            scene.buffer_set_opaque(wall);
            if let Some(screen) = c.screen {
                scene.place_below(wall, screen);
            }
            c.wall = Some(wall);
        }
        (false, Some(wall)) => {
            scene.destroy(wall);
            c.wall = None;
        }
        _ => {}
    }
}

/// Text stays in a buffer zeroed on drop.
pub enum Typed {
    /// Never `EditKey::Insert`: text comes as `Text`.
    Key(LogonKey<'static>),
    Text(KeyText),
    /// Text of a compose sequence, finished or given up.
    Composed(Zeroizing<String>),
    /// Alone.
    PowerKey,
}

/// Runs inside the keyboard's filter: only xkb and the compose state are read, so nothing here
/// reaches the keyboard's focus.
pub fn decode(state: &mut State, host: &Host, h: &KeysymHandle<'_>) -> Vec<Typed> {
    let mods = state.keyboard().modifier_state();
    let Ok(guard) = h.xkb().lock() else {
        return Vec::new();
    };
    // SAFETY: the state reference does not outlive the lock guard.
    let xkb = unsafe { guard.state() };
    decode_with(state, host, &mods, xkb, h.raw_code())
}

/// What the key composes comes first, then the key itself.
pub fn decode_with(
    state: &mut State,
    host: &Host,
    mods: &ModifiersState,
    xkb: &xkb::State,
    code: Keycode,
) -> Vec<Typed> {
    let Some((v, _)) = (host.view)(state) else {
        return Vec::new();
    };
    let busy = v.model.busy && !v.model.typing_ahead();
    if busy || v.composing != v.model.focus {
        v.composing = v.model.focus;
        v.end_sequence();
    }
    let press = match v.compose.as_mut() {
        Some(c) if !(busy || mods.alt || mods.ctrl || mods.logo) => {
            c.press(xkb.key_get_one_sym(code).raw())
        }
        _ => Press::default(),
    };
    let mut typed = Vec::with_capacity(2);
    if !press.text.is_empty() {
        typed.push(Typed::Composed(press.text));
    }
    if !press.took {
        typed.extend(plain_key(mods, xkb, code));
    }
    typed
}

/// The key `code` by itself.
fn plain_key(mods: &ModifiersState, xkb: &xkb::State, code: Keycode) -> Option<Typed> {
    let syms: Vec<u32> = xkb.key_get_syms(code).iter().map(|s| s.raw()).collect();
    if syms.iter().any(|s| matches!(*s, keys::KEY_Alt_L | keys::KEY_Alt_R)) {
        return Some(Typed::Key(LogonKey::Alt));
    }
    let chord = mods.ctrl || mods.alt;
    let latin = chord.then(|| keys::layouts(xkb).latin(code.raw(), &syms)).flatten();
    for sym in syms.into_iter().chain(latin) {
        return Some(match sym {
            keys::KEY_Return | keys::KEY_KP_Enter => Typed::Key(LogonKey::Enter),
            keys::KEY_Escape => Typed::Key(LogonKey::Escape),
            keys::KEY_Tab => Typed::Key(LogonKey::Tab { back: mods.shift }),
            keys::KEY_ISO_Left_Tab => Typed::Key(LogonKey::Tab { back: true }),
            keys::KEY_Up | keys::KEY_KP_Up => Typed::Key(LogonKey::Up),
            keys::KEY_Down | keys::KEY_KP_Down => Typed::Key(LogonKey::Down),
            keys::KEY_XF86PowerOff => Typed::PowerKey,
            s => match key_for(s, mods.ctrl, mods.shift, None) {
                Some(k) => Typed::Key(LogonKey::Edit(k)),
                None => continue,
            },
        });
    }
    if mods.ctrl || mods.logo {
        return None;
    }
    let t = KeyText::of_key(xkb, code)?;
    if t.as_str().chars().any(char::is_control) {
        return None;
    }
    // AltGr is xkb's level 3, not Alt, so its characters still type.
    if mods.alt {
        let typed = t.as_str().chars().next()?;
        let key = latin.and_then(keys::key_char).unwrap_or(typed).to_lowercase().next()?;
        return Some(Typed::Key(LogonKey::Access(key)));
    }
    Some(Typed::Text(t))
}

/// Empty `typed` (from [`decode`]) is a release: Caps Lock is followed either way.
pub fn keys(state: &mut State, host: &Host, typed: Vec<Typed>) {
    if typed.is_empty() {
        key(state, host, None);
    }
    for t in typed {
        key(state, host, Some(t));
    }
}

/// The power key asks, as the screen's own power button does.
pub fn key(state: &mut State, host: &Host, typed: Option<Typed>) {
    let caps = (host.caps_lock)(state);
    let Some((v, _)) = (host.view)(state) else {
        return;
    };
    let Some(t) = typed else {
        if v.model.caps_lock != caps {
            update(state, host);
        }
        return;
    };
    v.keyed = true;
    let m = &mut v.model;
    let action = match t {
        Typed::PowerKey if !m.offers_power() => None,
        Typed::PowerKey => Some(match m.interface {
            Interface::Glass => LogonAction::PowerMenu,
            _ => LogonAction::Power,
        }),
        Typed::Key(k) => m.key(k),
        Typed::Text(text) => m.key(LogonKey::Text(text.as_str())),
        Typed::Composed(text) => m.key(LogonKey::Text(&text)),
    };
    act(state, host, action);
    update(state, host);
}

/// From an input method or a remote keyboard, into the focused field.
pub fn type_text(state: &mut State, host: &Host, text: &str) {
    if text.chars().any(char::is_control) {
        return;
    }
    let Some((v, _)) = (host.view)(state) else {
        return;
    };
    let action = v.model.key(LogonKey::Text(text));
    act(state, host, action);
    update(state, host);
}

/// No other key repeats, so no typed character is kept.
pub fn repeat_backspace(state: &mut State, host: &Host) {
    let Some((v, _)) = (host.view)(state) else {
        return;
    };
    v.model.key(LogonKey::Edit(EditKey::Backspace { word: false }));
    update(state, host);
}

pub fn click(state: &mut State, host: &Host, pos: Point<f64, Logical>) {
    let Some((v, _)) = (host.view)(state) else {
        return;
    };
    let Some(part) = v.part_at(pos) else {
        return;
    };
    v.keyed = false;
    v.end_sequence();
    let action = v.model.click(part);
    act(state, host, action);
    update(state, host);
}

/// No client has the pointer; the part under it lights.
pub fn motion(state: &mut State, host: &Host, pos: Point<f64, Logical>, time: InputTime) {
    state.pointer_motion(None, pos, time);
    state.set_cursor("default");
    let Some((v, _)) = (host.view)(state) else {
        return;
    };
    let lit = v.part_at(pos).map(|p| (p, Interaction::Hot));
    if v.model.lit != lit {
        v.model.lit = lit;
        update(state, host);
    }
}

/// Over the user tiles: steps through them, as Up and Down do.
pub fn wheel(state: &mut State, host: &Host, frame: &AxisFrame) {
    let pos = state.pointer_location();
    let Some((v, _)) = (host.view)(state) else {
        return;
    };
    let over = (v.layout.as_ref()).is_some_and(|l| {
        (l.parts.iter())
            .filter(|(p, _)| matches!(p, Part::Tile(_)))
            .any(|(_, r)| r.contains(pos.x as i32, pos.y as i32))
    });
    if !over {
        return;
    }
    let notches = v.wheel.notches(frame.v120.map_or(0, |v| v.1), frame.axis.1);
    if notches == 0 {
        return;
    }
    let key = if notches < 0 { LogonKey::Up } else { LogonKey::Down };
    v.end_sequence();
    for _ in 0..notches.unsigned_abs() {
        v.model.key(key.clone());
    }
    update(state, host);
}

fn act(state: &mut State, host: &Host, action: Option<LogonAction>) {
    if let Some(action) = action {
        (host.act)(state, action);
    }
}

/// Over the screen's power button, and named as it is. Opened from the keyboard, the menu starts on
/// its first row.
pub fn open_power_menu(state: &mut State, host: &Host, items: Vec<MenuItem>, kind: MenuKind) {
    let Some((v, _)) = (host.view)(state) else {
        return;
    };
    let keyed = v.keyed;
    let Some(output) = (v.covers.iter()).find(|c| c.screen.is_some()).map(|c| c.output.clone())
    else {
        return;
    };
    let button = [Part::PowerMenu, Part::Power]
        .into_iter()
        .find_map(|p| Some((p, v.layout.as_ref()?.rect(p)?)));
    let name = v.model.name_of(button.map_or(Part::Power, |(p, _)| p));
    let anchor = button.map(|(_, r)| r);
    let usable = state.layout_box(Some(&output));
    let anchor = anchor.unwrap_or(usable);
    let layout = MenuStyle::context_for(&state.config.theme, &items)
        .at_scale(state.draw_scale_at(Some(&output)))
        .layout_in(&state.config.theme, &state.text, &items, usable);
    let x = (anchor.right() - layout.width).max(usable.x);
    let y = (anchor.y - layout.height).max(usable.y);
    if !state.menus.is_empty() {
        state.close_menu();
    }
    state.push_menu(0, (x, y), layout, items, output, kind, MenuFrom::Elsewhere);
    state.menus[0].name = Some(name);
    if keyed {
        state.enter_menu_keys();
        state.light_first_row(0);
    }
    state.redraw_menu(0);
}

/// Left to right, then top to bottom. A copy shows what is on the output it copies, whose place it
/// has: a cover of its own would lie over that one's.
pub fn shown_outputs(state: &State) -> Vec<Output> {
    let mut shown = state.own_outputs();
    shown.sort_by_key(|o| {
        let b = state.layout_box(Some(o));
        (b.x, b.y)
    });
    shown
}

/// For a lock or a security page that went; a lock still up keeps its backdrop.
pub fn forget_art(state: &State) {
    if state.lock.console.is_none() && state.lock.remote.is_none() {
        reprisekit::blue::logon::forget_art();
    }
}

/// None on Glass, where a picture shows, unless a High Contrast scheme is worn.
pub fn backdrop(state: &State) -> Option<[f32; 4]> {
    let theme = &state.config.theme;
    match state.config.interface {
        _ if over_wallpaper(state) => None,
        Interface::Blue => {
            let scheme = reprisekit::blue::Tone::of(&theme.look).scheme();
            Some(scheme.welcome_field.as_f32())
        }
        Interface::Classic | Interface::Glass => Some(theme.colors.background.as_f32()),
    }
}

pub fn over_wallpaper(state: &State) -> bool {
    state.config.interface == Interface::Glass
        && !reprisekit::schemes::is_high_contrast(&state.config.theme.colors)
}

/// `outputs` each get a cover under `layer`, `color` behind (none leaves it clear), a wall over it
/// when `wall`, and the screen on `screen_on`.
pub struct Fit<'a> {
    pub layer: TreeId,
    pub outputs: Vec<Output>,
    pub screen_on: Option<&'a Output>,
    pub color: Option<[f32; 4]>,
    pub wall: bool,
}

/// The outputs that got covers and those that lost them.
#[derive(Default)]
pub struct Refit {
    pub added: Vec<Output>,
    pub removed: Vec<Output>,
}

/// Covers `fit.outputs` and only those. A change playing carries on over the new layout from where
/// it was.
pub fn refit(state: &mut State, host: &Host, fit: Fit<'_>) -> Refit {
    let mut changed = Refit::default();
    let Some((v, _)) = (host.view)(state) else {
        return changed;
    };
    if let Some(p) = v.play.as_mut() {
        p.relaid = true;
    }
    v.model.take_motion();
    let mut covers = std::mem::take(&mut v.covers);
    covers.retain(|c| {
        let kept = fit.outputs.contains(&c.output);
        if !kept {
            state.scene.destroy(c.tree);
            changed.removed.push(c.output.clone());
        }
        kept
    });
    for output in &fit.outputs {
        let at = match covers.iter().position(|c| c.output == *output) {
            Some(at) => at,
            None => {
                covers.push(Cover::new(state, fit.layer, output));
                changed.added.push(output.clone());
                covers.len() - 1
            }
        };
        let c = &mut covers[at];
        fit_cover(state, c, fit.color, fit.wall);
        match (fit.screen_on == Some(output), c.screen) {
            (true, None) => c.screen = Some(state.scene.buffer_create(c.tree)),
            (false, Some(screen)) => {
                state.scene.destroy(screen);
                c.screen = None;
            }
            _ => {}
        }
    }
    if let Some((v, _)) = (host.view)(state) {
        v.covers = covers;
    }
    redraw(state, host);
    changed
}

pub fn seat_caps_lock(state: &State) -> bool {
    state.keyboard().modifier_state().caps_lock
}

#[cfg(test)]
thread_local! {
    /// As a painter's bug would.
    pub static DRAW_PANICS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The rects compared so far for canvases shown in part.
    pub static UPLOADS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub fn redraw(state: &mut State, host: &Host) {
    if draw(state, host) {
        state.redraw_all();
    }
    crate::access::touch(state);
}

/// For a change to the model, Caps Lock or the layout: only what it can change repaints, and only
/// the screen's output is asked for a frame. A new theme or target draws whole; a change to the
/// covers takes [`redraw`].
pub fn update(state: &mut State, host: &Host) {
    if !state.redraw_changed(|s| draw_touched(s, host)) {
        redraw(state, host);
    }
    crate::access::touch(state);
}

/// With the model brought up to the keyboard and the host's say on motion. The rect is the output's
/// layout box.
fn screen_at(state: &mut State, host: &Host) -> Option<(Output, BufferId, Rect, Target, Theme)> {
    let caps = (host.caps_lock)(state);
    let layout = state.layout_badge();
    let moves = (host.moves)(state);
    let (v, _) = (host.view)(state)?;
    v.model.caps_lock = caps;
    v.model.layout = layout;
    v.model.moves = moves;
    let (output, buffer) = (v.covers.iter()).find_map(|c| Some((c.output.clone(), c.screen?)))?;
    let b = state.layout_box(Some(&output));
    let target = state.target_at(Some(&output));
    let theme = state.config.theme.scaled(target.scale());
    Some((output, buffer, b, target, theme))
}

/// Asks for no frame; false when there is no screen to draw. A change the model noted starts
/// playing, or carries on from the one playing.
fn draw(state: &mut State, host: &Host) -> bool {
    let Some((_, buffer, b, target, theme)) = screen_at(state, host) else {
        return false;
    };
    let Some((v, text)) = (host.view)(state) else {
        return false;
    };
    let (scale, text) = (target.scale(), text.for_target(target));
    #[cfg(test)]
    if DRAW_PANICS.get() {
        panic!("draw_logon");
    }
    v.model.column = logon_column(&v.model, &theme, b);
    let l = logon_fit_media(&mut v.model, &theme, text, b);
    let canvas = play(v, &l, (&theme, text, scale), crate::animclock::now());
    v.layout = Some(l);
    v.painted = Some((v.model.drawn(), theme.clone(), target, v.hidden));
    let shown = !v.hidden;
    crate::output::upload_scaled(&mut state.scene, buffer, &canvas, scale);
    state.scene.set_enabled(buffer, shown);
    if let Some((v, _)) = (host.view)(state) {
        v.shown = Some(canvas);
    }
    true
}

/// Repaints what changed over the canvas shown, or begins the change noted there. False, drawing
/// nothing, when the kit cannot tell where it lies.
fn draw_touched(state: &mut State, host: &Host) -> bool {
    let Some((output, buffer, b, target, theme)) = screen_at(state, host) else {
        return false;
    };
    let Some((v, text)) = (host.view)(state) else {
        return false;
    };
    let (scale, text) = (target.scale(), text.for_target(target));
    v.model.column = logon_column(&v.model, &theme, b);
    let l = logon_fit_media(&mut v.model, &theme, text, b);
    let hidden = v.hidden;
    let Some(painted) =
        (v.painted.as_ref()).filter(|p| p.1 == theme && p.2 == target && p.3 == hidden)
    else {
        return false;
    };
    if hidden || v.model.moves != Moves::Full {
        v.model.take_motion();
    }
    let size = ((b.width * scale) as u32, (b.height * scale) as u32);
    let now = crate::animclock::now();
    // What plays carries on here unless a refit rebuilds it, or a frame that flew has yet to
    // settle.
    let playing = v.play.as_ref().map(|p| {
        let done = p.at(now) >= p.t.ms() && p.t.carried_at(0).is_some();
        !hidden && !p.relaid && !done
    });
    if playing == Some(false) {
        return false;
    }
    let rects = v.layout.as_ref().and_then(|was| match v.model.motion {
        None => logon_changed(&v.model, &l, &painted.0, was, &theme),
        Some(_) => logon_region(&v.model, &l, &painted.0, was, &theme),
    });
    let Some(rects) = rects else {
        return false;
    };
    let Some(mut c) = v.shown.take().filter(|c| (c.width, c.height) == size) else {
        return false;
    };
    let motion = v.model.take_motion();
    let mut settled = Rect::default();
    let prev = match v.play.take() {
        Some(p) if p.at(now) >= p.t.ms() => {
            settled = p.t.settle(&mut c, &v.model);
            None
        }
        p => p,
    };
    let d = Drawn { m: &v.model, l: &l, theme: &theme, text, s: scale };
    let (play, mut drawn) = carry(&mut c, &d, &rects, (prev, motion), now);
    drawn.push(settled);
    drawn.retain(|r| !r.is_empty());
    if play.is_some() || !v.model.busy {
        v.ring = None;
    }
    if !v.model.busy {
        v.model.spin = 0;
    }
    v.layout = Some(l);
    v.painted = Some((v.model.drawn(), theme, target, v.hidden));
    v.play = play;
    let plays = v.play.is_some();
    if drawn.is_empty() {
        v.shown = Some(c);
    } else {
        show_within(state, host, buffer, c, &drawn);
    }
    if plays {
        crate::backend::schedule(state, &output);
    }
    true
}

/// Brings `c`, which shows the screen before, to what `d` draws; only `rects` (design px) differ.
/// `prev` plays there. Returns what plays on and the device rects drawn.
fn carry(
    c: &mut Canvas,
    d: &Drawn,
    rects: &[Rect],
    (prev, motion): (Option<Play>, Option<Motion>),
    now: Instant,
) -> (Option<Play>, Vec<Rect>) {
    let fresh = |(t, drawn): (Option<Transition>, _), motion| {
        (t.map(|t| Play { t, since: None, motion, relaid: false }), drawn)
    };
    match (motion, prev) {
        (None, None) => {
            let drawn = (d.theme, d.text.for_output(d.s), d.s);
            (None, redraw_logon_within(c, d.m, d.l, drawn, rects))
        }
        (Some(m), None) => fresh(Transition::begin_within(&m, d, rects, c), m),
        (Some(m), Some(p)) => fresh(Transition::then_within(&p.t, p.at(now), &m, d, rects, c), m),
        (None, Some(mut p)) => {
            let drawn = p.t.refresh_within(c, d, rects);
            let r = p.t.frame(c, d.m, p.at(now));
            (Some(p), vec![drawn.join(&r)])
        }
    }
}

/// Returns the whole screen as it stands at `now`. A screen no longer busy has its ring back at
/// step 0.
fn play(
    v: &mut LogonView,
    l: &LogonLayout,
    (theme, text, s): (&Theme, &TextRenderer, i32),
    now: Instant,
) -> Canvas {
    let size = ((l.output.width * s) as u32, (l.output.height * s) as u32);
    let moves = !v.hidden && v.model.moves == Moves::Full;
    let mut motion = v.model.take_motion().filter(|_| moves);
    let mut prev = v.play.take().filter(|p| moves && p.at(now) < p.t.ms());
    let mut shown = v.shown.take().filter(|c| (c.width, c.height) == size);
    // After a refit or a resize a change begins again over the new layout, at the same point.
    let mut since = None;
    if let Some(p) = prev.take_if(|p| p.relaid || shown.is_none())
        && motion.is_none()
    {
        (motion, since, shown) = (Some(p.motion), p.since, None);
    }
    let d = Drawn { m: &v.model, l, theme, text, s };
    let mut c = match (shown, &motion) {
        (Some(c), _) => c,
        (None, Some(m)) => d.old_screen(m),
        (None, None) => Canvas::new(size.0, size.1),
    };
    (v.play, _) = carry(&mut c, &d, &[l.output], (prev, motion), now);
    if let Some(p) = v.play.as_mut().filter(|_| since.is_some()) {
        p.since = since;
        p.t.frame(&mut c, &v.model, p.at(now));
    }
    if v.play.is_some() || !v.model.busy {
        v.ring = None;
    }
    if !v.model.busy {
        v.model.spin = 0;
    }
    c
}

/// Before `output` renders. The change playing waits for the session fade to show the output;
/// Glass's busy ring turns paced to its steps.
pub fn frame(state: &mut State, host: &Host, output: &Output) {
    let now = crate::animclock::now();
    let dark = crate::sessionfade::hides(state, output);
    let Some((v, _)) = (host.view)(state) else {
        return;
    };
    let Some(buffer) = (v.covers.iter()).find(|c| c.output == *output).and_then(|c| c.screen)
    else {
        return;
    };
    if v.hidden {
        return;
    }
    if let Some(p) = v.play.as_mut() {
        if p.since.is_none() && dark {
            return;
        }
        p.since.get_or_insert(now);
        let at = p.at(now);
        let Some(mut c) = v.shown.take() else {
            return;
        };
        if at >= p.t.ms() {
            let r = p.t.settle(&mut c, &v.model);
            v.play = None;
            show_within(state, host, buffer, c, &[r]);
            return turn(state, host, output, buffer, now);
        }
        let r = p.t.frame(&mut c, &v.model, at);
        show_within(state, host, buffer, c, &[r]);
        crate::backend::schedule(state, output);
        return;
    }
    turn(state, host, output, buffer, now);
}

/// `c` differs from the canvas shown only inside `rects`.
fn show_within(state: &mut State, host: &Host, buffer: BufferId, c: Canvas, rects: &[Rect]) {
    let (w, h) = (c.width as i32, c.height as i32);
    let within: Vec<_> = (rects.iter())
        .map(|r| Rectangle::new((r.x, r.y).into(), (r.width, r.height).into()))
        .collect();
    state.scene.buffer_set_canvas_in(buffer, &c.pixels, w, h, &within);
    #[cfg(test)]
    UPLOADS.set(UPLOADS.get() + within.len() as u64);
    if let Some((v, _)) = (host.view)(state) {
        v.shown = Some(c);
    }
}

/// Also asks for the frame of the next step.
fn turn(state: &mut State, host: &Host, output: &Output, buffer: BufferId, now: Instant) {
    let target = state.target_at(Some(output));
    let scale = target.scale();
    let theme = state.config.theme.scaled(scale);
    let Some((v, text)) = (host.view)(state) else {
        return;
    };
    let m = &mut v.model;
    if !m.busy || m.moves != Moves::Full {
        return;
    }
    let Some(l) = v.layout.as_ref() else {
        return;
    };
    let scaled = text.for_target(target);
    let Some(r) = spinner_rect(m, l, &theme, scaled, scale) else {
        return;
    };
    let since = *(v.ring).get_or_insert_with(|| now - spin_elapsed(m.spin));
    let (step, next) = spin_step(now.saturating_duration_since(since));
    if step != m.spin
        && let Some(mut c) = v.shown.take()
    {
        m.spin = step;
        draw_spinner(&mut c, m, l, &theme, scaled, scale);
        show_within(state, host, buffer, c, &[r]);
    }
    crate::backend::schedule_step(state, output, since + next);
}

/// `output` is in layout coordinates; the canvas covers it.
#[cfg(test)]
pub fn screen(
    m: &mut Logon,
    theme: &Theme,
    text: &TextRenderer,
    output: Rect,
    scale: i32,
) -> (LogonLayout, Canvas) {
    m.column = logon_column(m, theme, output);
    let l = logon_fit_media(m, theme, text, output);
    let mut c = Canvas::new((output.width * scale) as u32, (output.height * scale) as u32);
    reprisekit::interfaces::logon::draw_logon(&mut c, m, &l, theme, text.for_output(scale), scale);
    (l, c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_on_the_russian_layout_read_the_latin_letters() {
        let state = crate::editkeys::tests::russian();
        let key = |ctrl, alt| {
            let mods = ModifiersState { ctrl, alt, ..Default::default() };
            match plain_key(&mods, &state, Keycode::new(30 + 8)) {
                Some(Typed::Key(key)) => Some(key),
                _ => None,
            }
        };
        assert_eq!(key(true, false), Some(LogonKey::Edit(EditKey::SelectAll)), "Ctrl+A");
        assert_eq!(key(false, true), Some(LogonKey::Access('a')), "Alt+A");
        assert_eq!(key(false, false), None, "text");
    }
}
