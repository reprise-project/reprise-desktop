//! The seat: keyboard, pointer and input method.

use crate::windowproto::reprise_window_v1;
use crate::{BTN_LEFT, Event, Host, KeyInput, MAIN, Mods, PointerInput, Shell, WinId, textinput};
use reprisekit::raster::Rect;
use reprisekit::textedit::EditKey;
use smithay_client_toolkit::reexports::protocols::wp::text_input::zv3::client::zwp_text_input_v3;
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    protocol::{wl_keyboard, wl_pointer, wl_seat, wl_surface},
};
use zeroize::Zeroize;

thread_local! {
    static CAPS_LOCK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// As the compositor last said, false while no window of the program has the keyboard. A change
/// redraws every window.
pub fn caps_lock() -> bool {
    CAPS_LOCK.with(|c| c.get())
}

/// The keysym each held key went down as, by keycode: its release reports that one even when a
/// modifier changed in between.
#[derive(Debug, Default)]
pub(crate) struct DownSyms(Vec<(u32, u32)>);

impl DownSyms {
    fn press(&mut self, code: u32, sym: u32) {
        self.0.retain(|&(c, _)| c != code);
        self.0.push((code, sym));
    }

    fn release(&mut self, code: u32, sym: u32) -> u32 {
        match self.0.iter().position(|&(c, _)| c == code) {
            Some(i) => self.0.swap_remove(i).1,
            None => sym,
        }
    }
}

/// The keys down that a password field heard, by code: a release names its key as well, and may
/// come when another field has the keyboard.
#[derive(Default)]
pub(crate) struct Withheld(Vec<u32>);

/// Whether key `sym` says something of the text it is typed into. A Shift that comes up is told
/// where its press was ([`Withheld::key`]).
fn spells(sym: u32, types: bool, pressed: bool) -> bool {
    types
        || reprisekit::compose::makes_text(sym)
        || pressed && reprisebus::keymonitor::picks_letter(sym)
}

impl Withheld {
    /// Whether key `code` is told to no one; `secret` when it types into a password field, `waits`
    /// when it waits behind a paste, whose Tab or click may still move the focus into one.
    fn key(&mut self, code: u32, pressed: bool, secret: bool, waits: bool) -> bool {
        let secret = secret || (pressed && waits);
        let held = self.0.contains(&code);
        self.0.retain(|&c| c != code);
        if pressed && secret {
            self.0.push(code);
        }
        secret || (held && !pressed)
    }

    /// What the accessibility registry is told of `event`; `secret` in a password field, where
    /// what is typed stays in the program, `pasting` while keys wait behind a paste.
    fn note(
        &mut self,
        event: &KeyEvent,
        pressed: bool,
        mods: u32,
        secret: bool,
        pasting: bool,
    ) -> Option<reprisebus::a11y::KeyNote> {
        let typed =
            event.utf8.as_deref().filter(|t| t.chars().all(|c| !c.is_control()) && !t.is_empty());
        let made = spells(event.keysym.raw(), typed.is_some(), pressed);
        if self.key(event.raw_code, pressed, secret && made, pasting && made) {
            return None;
        }
        let text = match typed {
            Some(t) => t.to_string(),
            None => event.keysym.name().unwrap_or_default().trim_start_matches("XK_").to_string(),
        };
        Some(reprisebus::a11y::KeyNote {
            pressed,
            keysym: event.keysym.raw(),
            keycode: event.raw_code + 8,
            mods,
            time: event.time,
            text: text.into(),
            is_text: typed.is_some(),
        })
    }
}

fn pressed(input: KeyInput, logo: bool) -> Event {
    if logo { Event::SuperKey(input) } else { Event::Key(input) }
}

impl Host {
    /// A key of a non-Latin layout reads as its Latin keysym; the text beside it is what it types.
    fn key_sym(&self, event: &KeyEvent) -> u32 {
        self.xkb.latin(event.raw_code, event.keysym).unwrap_or(event.keysym.raw())
    }

    fn key_input(&self, event: &KeyEvent) -> KeyInput {
        KeyInput::pressed(self.key_sym(event), event.utf8.as_deref(), self.seat_mods())
    }

    fn seat_mods(&self) -> Mods {
        Mods { ctrl: self.mods.ctrl, shift: self.mods.shift, alt: self.mods.alt }
    }

    pub(crate) fn echo_key(&mut self, event: &KeyEvent, pressed: bool) {
        let secret = self.focus.and_then(|f| self.secret_typed(f));
        let Some(echo) = &self.key_echo else {
            return;
        };
        let Some(secret) = secret else {
            return echo.withheld();
        };
        let m = &self.mods;
        let mods = u32::from(m.shift)
            | u32::from(m.caps_lock) << 1
            | u32::from(m.ctrl) << 2
            | u32::from(m.alt) << 3
            | u32::from(m.num_lock) << 4
            | u32::from(m.logo) << 6;
        let pasting = self.paste_wait.holding();
        if let Some(note) = self.withheld.note(event, pressed, mods, secret, pasting) {
            echo.send(note);
        }
    }

    /// A key press; a `repeat` while input waits on a paste is dropped.
    pub(crate) fn key(&mut self, mut event: KeyEvent, repeat: bool) {
        if repeat && self.paste_wait.holding() {
            event.utf8.zeroize();
            return;
        }
        self.echo_key(&event, true);
        let input = self.key_input(&event);
        self.ctx.before_sign = (self.xkb.before_sign(event.raw_code, event.keysym))
            .map(|place| (event.keysym.raw(), place));
        self.ctx.stands_for = self.xkb.stands_for(event.raw_code, event.keysym);
        event.utf8.zeroize();
        self.stir_caret();
        self.key_last = true;
        let win = self.focus.unwrap_or(MAIN);
        self.stir_pulse(win);
        let alt = self.mods.alt || matches!(event.keysym, Keysym::Alt_L | Keysym::Alt_R);
        if let Some(s) = self.slot_mut(win) {
            let was = s.cues.keys;
            s.cues.key(alt);
            s.dirty |= s.cues.keys != was;
        }
        self.input(win, pressed(input, self.mods.logo));
    }

    fn key_up(&mut self, mut event: KeyEvent) {
        self.echo_key(&event, false);
        let mut input = self.key_input(&event);
        input.sym = self.down_syms.release(event.raw_code, input.sym);
        event.utf8.zeroize();
        let win = self.focus.unwrap_or(MAIN);
        self.input(win, Event::KeyUp(input));
    }

    pub(crate) fn pointer(&mut self, win: WinId, input: PointerInput) {
        if matches!(input, PointerInput::Press { .. }) {
            self.caret_blink.stir();
        }
        self.input(win, Event::Pointer(input));
    }

    /// The user's `ev` for `win`, which waits behind a paste still out ([`crate::pastewait`]).
    pub(crate) fn input(&mut self, win: WinId, ev: Event) {
        if let Some(ev) = self.paste_wait.hold(win, ev) {
            self.send(win, ev);
        }
    }

    /// Once a window has shown its first frame. The compositor sends `enter` to a keyboard bound
    /// while one of the client's windows has focus.
    pub(crate) fn bind_keyboard(&mut self, conn: &Connection, qh: &QueueHandle<Self>) {
        if !self.keyboard_due || !self.slots.iter().any(|s| s.mapped) {
            return;
        }
        let Some(seat) = self.seat.clone() else {
            return;
        };
        self.keyboard_due = false;
        let _ = conn.flush();
        self.keyboard = Some(seat.get_keyboard(qh, crate::keyboard::KeyboardData));
    }

    fn lose_keyboard(&mut self, id: WinId) {
        self.kb_settle = true;
        if self.focus == Some(id) {
            self.focus = None;
        }
        if let Some(s) = self.slot_mut(id) {
            s.access.window_focus(false);
            s.dirty |= s.cues.blur();
            if matches!(s.window, Shell::Toplevel(_)) {
                s.dirty |= s.activation.left();
            }
        }
        self.redraw_if_active_shows(id);
        self.send(id, Event::Focus(false));
    }

    /// After a turn in which the keyboard left a window: the focused window lost it unless it
    /// went to one of its own surfaces.
    pub(crate) fn settle_keyboard(&mut self) {
        if !std::mem::take(&mut self.kb_settle) {
            return;
        }
        if let Some(f) = self.focus
            && self.kb_on.as_ref().map(|(_, id)| *id) != Some(f)
        {
            self.lose_keyboard(f);
        }
        // No one tells a program without the keyboard that Caps Lock went off.
        if self.focus.is_none() && CAPS_LOCK.take() {
            self.slots.iter_mut().for_each(crate::Slot::mark_dirty);
        }
    }

    /// So a flyout's default button follows the keyboard. A toplevel redraws with its `Activation`.
    fn redraw_if_active_shows(&mut self, id: WinId) {
        let flyout = self.slots.iter().any(|s| s.id == id && matches!(s.window, Shell::Layer(_)));
        if flyout {
            self.mark_dirty(id);
        }
    }

    /// An edit in `win` that comes with no key of its own: an input method's, or composed text.
    pub(crate) fn typed(&mut self, win: WinId, edit: EditKey) {
        let utf8 = match &edit {
            EditKey::Insert(s) => Some(s.clone()),
            _ => None,
        };
        let input = KeyInput { sym: 0, utf8, mods: Mods::default(), edit: Some(edit) };
        self.stir_caret();
        self.input(win, Event::Key(input));
    }

    fn text_input_event(&mut self, event: zwp_text_input_v3::Event) {
        use zwp_text_input_v3::Event as E;
        let entered = match &event {
            E::Enter { surface } => self.slot_of(surface),
            _ => None,
        };
        let Some(t) = self.text_input.as_mut() else {
            return;
        };
        match event {
            E::Enter { .. } => {
                if let Some(id) = entered {
                    t.enter(id);
                    self.mark_dirty(id);
                }
            }
            E::Leave { .. } => {
                if let Some((id, true)) = t.leave() {
                    self.mark_dirty(id);
                }
            }
            E::PreeditString { text, cursor_begin, cursor_end } => {
                t.preedit_string(text, cursor_begin, cursor_end)
            }
            E::CommitString { text } => t.commit_string(text),
            E::DeleteSurroundingText { before_length, after_length } => {
                t.delete_surrounding(before_length, after_length)
            }
            E::Done { .. } => {
                let Some(win) = t.entered else {
                    return;
                };
                let (keys, composed) = t.done();
                for key in keys {
                    self.typed(win, key);
                }
                if composed {
                    self.stir_caret();
                    self.mark_dirty(win);
                }
            }
            _ => {}
        }
    }
}

impl SeatHandler for Host {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.seat = Some(seat.clone());
            self.keyboard_due = true;
            if let Some(manager) = &self.text_input_manager
                && self.text_input.is_none()
            {
                let ti = manager.get_text_input(&seat, qh, TextInputOf);
                self.text_input = Some(textinput::TextInput::new(ti));
            }
            if let Some(manager) = &self.data_device_manager
                && self.data_device.is_none()
            {
                self.data_device = Some(manager.get_data_device(qh, &seat));
            }
            self.primary.attach(qh, &seat);
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            if let Some(p) = &self.pointer {
                self.shape.attach(p, qh);
            }
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard {
            self.keyboard_due = false;
        }
        if capability == Capability::Keyboard
            && let Some(k) = self.keyboard.take()
        {
            k.release();
            self.xkb = Default::default();
            if let Some(t) = self.text_input.take() {
                t.destroy();
            }
        }
        if capability == Capability::Pointer
            && let Some(p) = self.pointer.take()
        {
            self.shape.detach();
            p.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for Host {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        serial: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.last_serial = serial;
        let Some(id) = self.slot_of(surface).or_else(|| self.menu_owner(surface)) else {
            return;
        };
        self.kb_on = Some((surface.clone(), id));
        self.offer_landed();
        // From a window to its menu or back: the window keeps the keyboard.
        if self.focus == Some(id) {
            return;
        }
        self.focus = Some(id);
        self.focus_last = Some(id);
        self.focus_serial = serial;
        self.stir_pulse(id);
        self.caret_blink.stir();
        if let Some(s) = self.slot_mut(id) {
            s.access.window_focus(true);
            s.dirty |= s.activation.entered();
        }
        self.redraw_if_active_shows(id);
        self.send(id, Event::Focus(true));
    }
    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        // A new focus gets the keys held anew.
        self.ctx.ctrl_held = false;
        if let Some(echo) = &self.key_echo {
            echo.withheld();
        }
        let was_on = match self.kb_on.take() {
            Some((on, id)) if &on == surface => Some(id),
            other => {
                self.kb_on = other;
                None
            }
        };
        let window = self.slot_of(surface);
        // Where the keyboard went is known once the turn's events are in.
        let to_menu = window.is_some_and(|id| self.has_menu(id));
        if window.is_none() && was_on.is_some() || to_menu {
            self.kb_settle = true;
            return;
        }
        if let Some(id) = window {
            self.lose_keyboard(id);
        }
    }
    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.last_serial = serial;
        self.input_serial = serial;
        let sym = self.key_sym(&event);
        self.down_syms.press(event.raw_code, sym);
        self.key(event, false);
    }
    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key(event, true);
    }
    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key_up(event);
    }
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        if CAPS_LOCK.with(|c| c.replace(modifiers.caps_lock)) != modifiers.caps_lock {
            self.slots.iter_mut().for_each(crate::Slot::mark_dirty);
        }
        self.mods = modifiers;
        self.ctx.logo_held = modifiers.logo;
        self.ctx.ctrl_held = modifiers.ctrl;
    }
}

impl PointerHandler for Host {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            let local = (event.position.0 as i32, event.position.1 as i32);
            match event.kind {
                // A client holds no button across an enter or leave: a drag's grab took them.
                PointerEventKind::Enter { serial } => {
                    self.shape.entered(serial);
                    self.buttons_held = 0;
                    crate::tip::pointer_entered(true);
                }
                PointerEventKind::Motion { .. } => crate::tip::pointer_entered(false),
                PointerEventKind::Leave { .. } => self.buttons_held = 0,
                PointerEventKind::Press { .. } => self.buttons_held += 1,
                PointerEventKind::Release { .. } => {
                    self.buttons_held = self.buttons_held.saturating_sub(1);
                    self.pointer_released();
                }
                _ => {}
            }
            let own = self.slot_of(&event.surface).is_some();
            self.shape.on_window = own;
            let Some((id, (x, y))) = self
                .slot_of(&event.surface)
                .map(|id| (id, local))
                .or_else(|| self.menu_point(&event.surface, local))
            else {
                continue;
            };
            // A menu that opened under a resting pointer keeps the row the keys picked.
            let rested = !own
                && matches!(event.kind, PointerEventKind::Enter { .. })
                && self.pointer_pos == (x, y);
            self.pointer_pos = (x, y);
            self.fine_pointer = own.then_some(event.position);
            if !matches!(event.kind, PointerEventKind::Leave { .. }) {
                self.stir_pulse(id);
            }
            match event.kind {
                PointerEventKind::Enter { .. } => self.pointer_in = Some(id),
                PointerEventKind::Leave { .. } => {
                    self.wheel = Default::default();
                    if self.pointer_in == Some(id) {
                        self.pointer_in = None
                    }
                    if !own {
                        self.on_menu(|h| h.pointer_left());
                    }
                }
                _ => {}
            }
            if rested {
                continue;
            }
            let mut focus_click = false;
            let input = match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    PointerInput::Motion { x, y }
                }
                PointerEventKind::Leave { .. } => PointerInput::Leave,
                PointerEventKind::Press { button, serial, time } => {
                    self.last_serial = serial;
                    self.press_serial = serial;
                    self.input_serial = serial;
                    self.press_time = time;
                    self.key_last = false;
                    focus_click = self.focus == Some(id) && precedes(serial, self.focus_serial);
                    self.press_off_menu(id);
                    PointerInput::Press { x, y, button, time, mods: self.seat_mods() }
                }
                PointerEventKind::Release { button, .. } => {
                    PointerInput::Release { x, y, button, mods: self.seat_mods() }
                }
                PointerEventKind::Axis { horizontal, vertical, source, .. } => {
                    let v120 = (horizontal.value120, vertical.value120);
                    let wheel = matches!(
                        source,
                        Some(wl_pointer::AxisSource::Wheel | wl_pointer::AxisSource::WheelTilt)
                    );
                    let [h, v] = &mut self.wheel;
                    let cols = h.lines(horizontal.value120, horizontal.absolute);
                    let rows = v.lines(vertical.value120, vertical.absolute);
                    let menu_took = rows != 0 && !own && self.menu_wheel(x, y, rows);
                    let rows = if menu_took { 0 } else { rows };
                    let across = self.slots.iter().find(|s| wheel && own && s.id == id);
                    let across = across.map_or(&[][..], |s| &s.across);
                    let turned = turns_across(self.seat_mods(), across, (x, y)) && cols == 0;
                    let (v120, cols, rows) = match turned {
                        true => ((v120.1, 0), rows, 0),
                        false => (v120, cols, rows),
                    };
                    if wheel && v120 != (0, 0) {
                        let mods = self.seat_mods();
                        let lines = (cols, rows);
                        self.pointer(id, PointerInput::Wheel { x, y, v120, lines, mods });
                    }
                    if cols != 0 {
                        self.pointer(id, PointerInput::ScrollAcross { x, y, cols });
                    }
                    if rows == 0 {
                        continue;
                    }
                    PointerInput::Scroll { x, y, rows }
                }
            };
            if own && self.grip_pointer(id, &input) {
                continue;
            }
            if focus_click {
                self.input(id, Event::FocusClick);
            }
            let landed = match input {
                PointerInput::Press { x, y, button: BTN_LEFT, .. } if own => Some((x, y)),
                _ => None,
            };
            if landed.is_some() {
                self.ctx.finger = std::mem::take(&mut self.finger_presses);
            }
            self.pointer(id, input);
            if let Some(at) = landed {
                self.offer_hold(id, at);
            }
        }
        self.fine_pointer = None;
    }
}

impl Host {
    /// Whether a finger made the press only the desktop knows.
    fn offer_hold(&mut self, id: WinId, at: (i32, i32)) {
        let since = reprise_window_v1::REQ_HOLD_OPENS_MENU_SINCE;
        let Some(m) = self.window_manager.as_ref().filter(|m| m.version() >= since) else {
            return;
        };
        let Some(s) = self.slots.iter().find(|s| s.id == id) else {
            return;
        };
        let Some(w) = s.window.toplevel() else {
            return;
        };
        self.ctx.aim(s);
        if self.app.hold_opens_menu(id, at, &self.ctx) {
            m.hold_opens_menu(w.xdg_toplevel(), self.press_serial);
        }
    }
}

/// Whether a wheel at `at` scrolls sideways: Shift is down over a view above one of `bars`.
fn turns_across(mods: Mods, bars: &[Rect], (x, y): (i32, i32)) -> bool {
    let above = |b: &Rect| (b.x..b.right()).contains(&x) && y < b.bottom();
    mods.shift && !mods.ctrl && bars.iter().any(above)
}

/// Whether serial `a` was handed out before `b`, across the wrap. The compositor takes a press's
/// serial before the keyboard focus that press moves, so the click that gave a window the
/// keyboard reaches it after the keyboard did, with the older serial.
fn precedes(a: u32, b: u32) -> bool {
    (b.wrapping_sub(a) as i32) > 0
}

struct TextInputOf;

impl Dispatch2<zwp_text_input_v3::ZwpTextInputV3, Host> for TextInputOf {
    fn event(
        &self,
        host: &mut Host,
        _: &zwp_text_input_v3::ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &Connection,
        _: &QueueHandle<Host>,
    ) {
        host.text_input_event(event);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DownSyms, KeyEvent, Keysym, Rect, Withheld, precedes, pressed, spells, turns_across,
    };
    use crate::{Event, KeyInput, Mods};

    #[test]
    fn shift_turns_the_wheel_over_a_view_that_scrolls_sideways() {
        let bar = Rect::new(100, 200, 80, 16);
        let shift = Mods::SHIFT;
        for (mods, at, turns) in [
            (shift, (100, 0), true),
            (shift, (179, 215), true),
            (shift, (99, 0), false),
            (shift, (180, 0), false),
            (shift, (100, 216), false),
            (Mods::default(), (100, 0), false),
            (Mods { ctrl: true, ..shift }, (100, 0), false),
        ] {
            assert_eq!(turns_across(mods, &[bar], at), turns, "{mods:?} at {at:?}");
        }
        assert!(!turns_across(shift, &[], (100, 0)));
    }

    #[test]
    fn a_serial_precedes_the_ones_handed_out_after_it_across_the_wrap() {
        assert!(precedes(41, 42));
        assert!(!precedes(42, 42));
        assert!(!precedes(43, 42));
        assert!(precedes(u32::MAX, 1));
        assert!(!precedes(1, u32::MAX));
    }

    #[test]
    fn a_key_comes_up_as_the_keysym_it_went_down_as() {
        let (a, shift_a, b) = (0x61, 0x41, 0x62);
        let mut d = DownSyms::default();
        d.press(30, a);
        assert_eq!(d.release(30, shift_a), a, "Shift went down in between");
        assert_eq!(d.release(30, shift_a), shift_a, "a release with no press");
        d.press(48, b);
        d.press(48, b);
        assert_eq!(d.release(48, b), b);
    }

    #[test]
    fn the_release_of_a_password_letter_is_told_to_no_one_after_tab() {
        const N: u32 = 49;
        const SHIFT: u32 = 0xffe1;
        // Tab, Backspace, Left, Enter, Ctrl, Caps Lock.
        for told in [0xff09, 0xff08, 0xff51, 0xff0d, 0xffe3, 0xffe5] {
            assert!(!spells(told, false, true), "{told:x}");
        }
        let mut w = Withheld::default();
        assert!(w.key(N, true, spells(SHIFT, false, true), false));
        assert!(w.key(N, false, spells(SHIFT, false, false), false));
        assert!(!w.key(N, true, false, false), "Shift+Tab into the field");
        assert!(!w.key(N, false, spells(SHIFT, false, false), false));
        let mut w = Withheld::default();
        assert!(w.key(N, true, true, false));
        assert!(w.key(N, false, false, false), "up in a plain field");
        assert!(!w.key(N, true, false, false), "typed there");
        assert!(!w.key(N, false, false, true), "up behind a paste");
        w.key(N, true, true, false);
        assert!(!w.key(N, true, false, false), "still held, it repeats there");
        assert!(!w.key(N, false, false, false));
        assert!(w.key(N, true, false, true), "typed behind a paste");
        assert!(w.key(N, false, false, false));
        let event = |raw_code, keysym, utf8: Option<&str>| KeyEvent {
            time: 0,
            raw_code,
            keysym,
            utf8: utf8.map(Into::into),
        };
        let typed =
            [(N, Keysym::n, Some("n")), (42, Keysym::Shift_L, None), (15, Keysym::Tab, Some("\t"))];
        let told = typed.map(|(code, sym, text)| {
            w.note(&event(code, sym, text), true, 0, true, false).map(|n| n.keysym)
        });
        assert_eq!(told, [None, None, Some(0xff09)], "in a password field");
    }

    #[test]
    fn a_press_under_super_is_a_super_key() {
        let g = KeyInput { sym: 0x67, utf8: Some("g".into()), mods: Mods::default(), edit: None };
        assert!(matches!(pressed(g.clone(), true), Event::SuperKey(k) if k == g));
        assert!(matches!(pressed(g.clone(), false), Event::Key(k) if k == g));
    }
}
