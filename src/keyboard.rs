//! The keyboard: every key event is decoded once into a `KeyPress`, snapshotted against the
//! compositor's modes and handed to `keyroute::route`, which says who gets it. The route either
//! forwards the key to the seat (the focused client, or whatever grab Smithay's seat holds: a
//! popup, an input method) or takes it for Reprise's own use: a bind, the menu stack, a VT switch,
//! the Super tap.
//!
//! A key is decoded as it was before it acts: its keysyms and the modifiers come from the xkb state
//! ahead of this key's own update, so a bare Super press carries no Super bit and its release still
//! does. A press taken from the client takes its release too: no client hears the release of a key
//! whose press it never saw. A key held in one of Reprise's own fields repeats at the keyboard's
//! delay and rate.

use reprisekit::classic::frame::{Edges, FrameGeometry};
use reprisekit::controls::{cliphistory::ClipHistory, emojipicker::EmojiPicker};
use smithay::{
    backend::input::{Event, InputBackend, InputTime, KeyState, KeyboardKeyEvent},
    input::keyboard::{FilterResult, KeyboardSource, Keycode, xkb},
    reexports::{
        calloop::{RegistrationToken, timer::TimeoutAction},
        wayland_server::{DisplayHandle, Resource},
    },
    utils::SERIAL_COUNTER,
    wayland::input_method::InputMethodSeat,
};
use std::time::Duration;

use reprisebus::keymonitor::Verdict;

use crate::{
    caret::Editor,
    compositor::State,
    config::Action,
    dialogview::DialogKey,
    heldkeys::{HeldKeys, Owner},
    input::Interaction,
    inputproto::InputSource,
    keyfilter::switches_group,
    keyroute::{ChordState, GlobalBind, GlobalHit, KeyPress, KeyRoute, Modes},
    keys,
    popups::Popup,
    raster::Rect,
    window::WindowId,
};

/// The keyboard's own state on `State` (`State::key_input`).
#[derive(Debug)]
pub struct KeyInput {
    /// A Super key went down on its own and nothing else has been pressed
    /// since; releasing it now toggles the Start menu (the Super key tap).
    pub super_tap_armed: bool,
    /// Where each held key's press went, so its release goes there too.
    pub held: HeldKeys,
    /// Whether the last input was a keystroke rather than a click. A dialog opens with its focus
    /// rectangles showing only when it was. Pointer motion on its own does not count.
    pub last_key_input: bool,
    /// The output of the menu or Start panel open when the last key went down
    /// ([`State::input_output`]).
    pub menu_output: Option<smithay::output::Output>,
    /// The modifier-only chords (`[[keybinds]]` on a modifier key).
    pub chord: ChordState,
    /// StickyKeys, SlowKeys and BounceKeys.
    pub aids: crate::keyfilter::KeyAids,
    /// The lone Ctrl tap that rings the pointer.
    pub ctrl_tap: crate::locatepointer::CtrlTap,
    /// MouseKeys: the keypad driving the pointer.
    pub mouse_keys: crate::mousekeys::MouseKeysHost,
    /// The keyboard layouts.
    pub layouts: crate::kblayout::Layouts,
    /// [`crate::emojiview::X11_CODES`], each with what it types in the X server's own mapping, the
    /// longest unused first.
    pub x11_keys: [(u8, char); 9],
    /// What an empty `[keyboard] layout` means.
    pub system: crate::systemlayout::SystemLayout,
    /// Clients inhibiting the compositor's shortcuts.
    pub inhibit: crate::shortcutinhibit::Inhibit,
    /// The media keys' worker and their repeat.
    pub media: crate::media::MediaState,
    /// The key held in one of Reprise's own fields, repeating.
    pub field_repeat: Option<FieldRepeat>,
    /// The letters open Start took as access keys.
    pub start_word: crate::menuview::StartWord,
}

/// A key held in a field route ([`KeyRoute::Field`]), on a surface it walks ([`steps`]) or on
/// the lock screen: what it was, whose input and where it went, so each tick runs it again while
/// the route, the focus, the dialog with the keyboard and the key itself stay.
#[derive(Debug)]
pub struct FieldRepeat {
    code: Keycode,
    press: KeyPress,
    route: KeyRoute,
    focus: Option<WindowId>,
    dialog: Option<u64>,
    /// The key the route's handler took, for a route that carries none itself.
    key: Option<DialogKey>,
    source: InputSource,
    session: Option<crate::inputproto::AppSession>,
    timer: RegistrationToken,
}

impl KeyInput {
    /// The key state of a new session, with the shortcuts-inhibit global on `dh`.
    pub fn new(dh: &DisplayHandle) -> KeyInput {
        KeyInput {
            super_tap_armed: false,
            held: HeldKeys::default(),
            last_key_input: false,
            menu_output: None,
            chord: ChordState::default(),
            aids: Default::default(),
            ctrl_tap: Default::default(),
            mouse_keys: Default::default(),
            layouts: Default::default(),
            x11_keys: crate::emojiview::X11_CODES.map(|code| (code, '\0')),
            system: Default::default(),
            inhibit: crate::shortcutinhibit::Inhibit::new(dh),
            media: Default::default(),
            field_repeat: None,
            start_word: Default::default(),
        }
    }
}

/// One key decoded from its keysyms and the modifier mask in force before
/// it: the lowercase keysyms beside them, Caps and Num Lock masked out.
pub fn key_press(syms: Vec<u32>, mods: u32, pressed: bool) -> KeyPress {
    let lower = syms.iter().map(|&s| keys::to_lower(s)).collect();
    KeyPress {
        syms,
        lower,
        mods: mods & !(keys::MOD_CAPS | keys::MOD_MOD2),
        pressed,
        place: None,
        latin: None,
    }
}

/// Key `code` under `state` before the key updates it, `mods` held. A chord that goes by its place
/// first (`Layouts::before_sign`) has it in `lower` and the typed sign in `place`.
pub fn decode(state: &xkb::State, code: Keycode, mods: u32, pressed: bool) -> KeyPress {
    let mut syms: Vec<u32> = state.key_get_syms(code).iter().map(|s| s.raw()).collect();
    if let Some(f) = keys::function_key_for(code.raw())
        && !syms.contains(&f)
    {
        syms.push(f);
    }
    let chord = mods & (keys::MOD_CTRL | keys::MOD_ALT | keys::MOD_LOGO) != 0;
    let layouts = keys::layouts(state);
    let latin = layouts.latin(code.raw(), &syms);
    let by_key = chord.then(|| layouts.stands_for(code.raw(), &syms));
    let mut k = key_press(syms, mods, pressed);
    k.latin = latin;
    k.place = (by_key.flatten())
        .or_else(|| keys::place_key_for(code.raw()))
        // Shift+Tab types ISO_Left_Tab, and Shift with a sign's key another sign.
        .or_else(|| {
            let shifted = chord && mods & keys::MOD_SHIFT != 0;
            shifted.then(|| (layouts.sym)(code.raw(), layouts.active, 0)).flatten()
        })
        .filter(|s| !k.lower.contains(s));
    if chord
        && let &[typed] = k.lower.as_slice()
        && let Some(place) = layouts.before_sign(code.raw(), typed)
    {
        (k.lower, k.place) = (vec![place], Some(typed));
    }
    k
}

/// Whether the key held on `route` moves something by a step each time: an arrow, Page Up, Page
/// Down or Tab on a surface it walks.
#[expect(non_upper_case_globals)] // xkb keysym names in patterns
fn steps(route: &KeyRoute, syms: &[u32]) -> bool {
    use keys::*;
    let walks = matches!(
        route,
        KeyRoute::Interaction(_)
            | KeyRoute::Menu(_)
            | KeyRoute::IconMove(..)
            | KeyRoute::Taskbar(_)
            | KeyRoute::SwitcherStep { .. }
            | KeyRoute::Overview
            | KeyRoute::Calendar(_)
            | KeyRoute::SnapPicker(_)
            | KeyRoute::NotifyCenter(_)
            | KeyRoute::TrayFlyout(_)
            | KeyRoute::Region(_)
    );
    walks
        && syms.iter().any(|&s| {
            let turns = matches!(
                s,
                KEY_Tab
                    | KEY_ISO_Left_Tab
                    | KEY_Page_Up
                    | KEY_Page_Down
                    | KEY_KP_Page_Up
                    | KEY_KP_Page_Down
            );
            turns || arrow_for(s).is_some()
        })
}

impl State {
    /// A key event from the backend.
    pub(crate) fn key<B: InputBackend>(&mut self, event: B::KeyboardKeyEvent) {
        let pressed = event.state() == KeyState::Pressed;
        self.handle_key(event.key_code(), pressed, Event::time(&event));
    }

    /// One key event, xkb keycode `code`, from the seat's own keyboard; in lock mode the
    /// computer's own goes to the console's lock instead (`console::keys`). A key that woke the
    /// screen reaches nothing (`wake`).
    pub(crate) fn handle_key(&mut self, code: Keycode, pressed: bool, time: InputTime) {
        if crate::wake::swallows(self, crate::wake::Press::Key(code.raw()), pressed) {
            return;
        }
        if crate::console::physical(self) {
            crate::keymonitor::console_key(self);
            crate::console::keys::key(self, code, pressed);
            return;
        }
        // A virtual keyboard's keymap gives way to the keyboard's own.
        self.vk_restore();
        self.route_key(code, pressed, time, KeyboardSource::MAIN);
    }

    /// One key event from `source`, under the keymap in force: decode it,
    /// route it, and forward it to the seat or act on it. A virtual
    /// keyboard's key skips the typing aids and the input method's grab.
    pub(crate) fn route_key(
        &mut self,
        code: Keycode,
        pressed: bool,
        time: InputTime,
        source: KeyboardSource,
    ) {
        let from_seat = source == KeyboardSource::MAIN;
        // The typing aids and mouse keys are the computer's, which in lock mode types elsewhere.
        let aided = from_seat && !crate::console::remote_side(self);
        self.settle_pointer();
        self.follow_field_keyboard();
        // A key the client takes finds it entered.
        self.follow_client_keyboard();
        let keyboard = self.keyboard();
        self.key_input.last_key_input = true;
        if pressed {
            self.key_input.menu_output = self.menu_output();
        }
        let keycode = code.raw();
        let read = |s: &mut State| {
            let mods = s.keyboard().modifier_state();
            (mods, s.with_xkb(|xkb, _| decode(xkb, code, keys::mask(&mods), pressed)))
        };
        let (mut mods_before, mut k) = read(self);
        let layout_before = self.locked_layout();
        if aided {
            if !self.aids_key(keycode, &k) {
                return;
            }
            (mods_before, k) = read(self);
            self.locate_key(keycode, &k.syms, pressed);
        }
        if aided && !self.mousekeys_key(keycode, pressed, &mods_before) {
            self.latch_taken(keycode);
            self.aids_after_key();
            return;
        }
        let mask = keys::mask(&mods_before);
        let monitored = crate::keymonitor::key(self, code, &k, mask, time.millis());
        if monitored == Verdict::Tapped {
            self.latch_passed_on(keycode);
            return;
        }
        let grabbed = monitored == Verdict::Grabbed;
        crate::access::echo_key(self, code, &k, time.millis());
        // A rename left behind when a window took the keyboard ends with
        // the name typed so far; under a layer surface it waits, as under Run.
        if k.pressed && self.is_renaming() && self.focused.is_some() {
            self.commit_rename();
        }
        let modes = self.key_modes();
        let globals = self.global_binds();
        let mut routed = {
            let binds = match self.inputproto.source {
                InputSource::Remote => crate::keyroute::remote_binds(&self.config.keybinds),
                _ => self.config.keybinds.as_slice().into(),
            };
            crate::keyroute::route(&modes, &k, &binds, &globals)
        };
        // A screen reader's command reaches neither Reprise nor a program, but for the keys
        // Reprise keeps.
        let reader_takes = grabbed && !crate::keyroute::outranks_reader(&routed.route);
        if reader_takes {
            routed = crate::keyroute::Routed {
                route: KeyRoute::Swallow,
                arm_super: pressed.then_some(false),
                fire_super: false,
            };
        }
        if k.pressed
            && self.inputproto.source == InputSource::App
            && crate::keyroute::machine_key(&k.syms)
        {
            log::info!("an app's input pressed {:?}; dropped", routed.route);
            routed.route = KeyRoute::Swallow;
        }
        if k.pressed && self.edit_menu_key(&routed.route, &k.syms, k.mods) {
            routed.route = KeyRoute::Swallow;
        }
        if self.consent_refuses_key(&routed.route, keycode, pressed) {
            routed.route = KeyRoute::Swallow;
        }
        let mut parked = false;
        let start_sym = match routed.route {
            KeyRoute::Menu(sym) => Some(sym),
            KeyRoute::Field(Editor::StartPanel) => k.syms.first().copied(),
            _ => None,
        };
        let searches = match start_sym {
            Some(sym) if k.pressed => {
                let searches = self.start_key_searches(sym);
                if !searches {
                    self.start_key_kept(sym);
                }
                searches
            }
            _ => false,
        };
        if searches {
            self.search_from_start();
            parked = self.ime_park_key(keycode - 8, time.millis());
            routed.route = match parked {
                true => KeyRoute::Swallow,
                false => KeyRoute::Field(Editor::Launcher),
            };
        } else if k.pressed
            && routed.route == KeyRoute::Field(Editor::Launcher)
            && self.ime_parking()
        {
            self.ime_park_more(keycode - 8, time.millis(), true);
            parked = true;
            routed.route = KeyRoute::Swallow;
        } else if k.pressed
            && let (KeyRoute::Menu(sym), Some(latin)) = (&routed.route, k.latin)
            && !self.top_menu_has(*sym)
        {
            routed.route = KeyRoute::Menu(latin);
        }
        // A release goes where its press went. A global shortcut's program hears deactivated,
        // whatever the modifiers are by now, and no client hears the key.
        let released = if pressed { None } else { self.key_input.held.release(keycode) };
        match &released {
            Some(Owner::Parked) => {
                self.ime_park_more(keycode - 8, time.millis(), false);
                routed.route = KeyRoute::Swallow;
            }
            Some(Owner::Global(hits)) => {
                for h in hits {
                    self.global_shortcut(h, false, time.millis());
                }
                routed.route = KeyRoute::Swallow;
            }
            _ => {}
        }
        let chord = self
            .key_input
            .chord
            .key(keycode, &k, &self.config.keybinds)
            .filter(|a| !reader_takes && crate::keyroute::chord_allowed(&modes, a));
        // During a drag a press spoils the chord held so far, and one Reprise's own keys took
        // spends the modifiers it used: the Alt of Alt+Tab picks no drop action.
        let spends = if modes.dragging && k.pressed {
            self.key_input.chord.spoil();
            crate::keyroute::drag_spends(&routed.route, k.mods)
        } else {
            0
        };
        let modifier = k.syms.iter().any(|&s| crate::keyroute::modifier_key(s).is_some());
        if k.pressed {
            self.stop_media_repeat();
            self.stop_field_repeat();
            if !modifier
                && matches!(
                    routed.route,
                    KeyRoute::Client | KeyRoute::Field(_) | KeyRoute::Greeter | KeyRoute::Lock
                )
            {
                self.magnifier_typed();
            }
        } else {
            self.media_key_up(keycode);
            crate::peek::key_up(self);
            if (self.key_input.field_repeat.as_ref()).is_some_and(|r| r.code == code) {
                self.stop_field_repeat();
            }
        }
        if let Some(arm) = routed.arm_super {
            self.key_input.super_tap_armed = arm;
            if arm {
                self.super_hold_pressed();
            } else {
                self.hide_key_sheet();
            }
        }
        let start_tap = routed.fire_super && !self.key_input.aids.filter.config().sticky_keys;
        if start_tap
            || routed.route.opens_surface()
            || chord.as_ref().is_some_and(crate::keyroute::opens_surface)
        {
            self.cancel_interaction();
        }
        if routed.fire_super {
            self.key_input.super_tap_armed = false;
            // A hold that brought up the shortcut sheet only takes it down.
            if self.super_hold_released() && start_tap {
                for p in Popup::ALL {
                    if !matches!(p, Popup::Menu | Popup::StartPanel) {
                        p.close(self);
                    }
                }
                self.toggle_start_from_keys();
            }
        }

        if pressed && !matches!(routed.route, KeyRoute::Lock | KeyRoute::Greeter) {
            self.compose_chord(code);
        }
        if pressed && routed.route == KeyRoute::Client {
            self.send_owed();
        }
        // The seat follows every key; only the client's route reaches the focused client. A release
        // goes where its press went. Under the lock, `lockview::key` decides each key: a locker's
        // own surface takes it through the seat, else the lock screen's field does.
        let composing =
            pressed && routed.route == KeyRoute::Client && self.compose_client_key(code);
        let forward = match routed.route {
            KeyRoute::Client if pressed => !composing,
            KeyRoute::Client => released.is_none(),
            // An X11 program ends its own side of its drag on Escape.
            KeyRoute::DragCancel if self.x11_drag_running() => true,
            _ => false,
        };
        if pressed && !forward && self.overview.view.is_some() {
            self.settle_kept_swipe_shown();
        }
        if pressed {
            let owner = match (parked, forward) {
                (true, _) => Owner::Parked,
                (_, true) => Owner::Client,
                _ => Owner::Taken,
            };
            self.key_input.held.press(keycode, owner);
            if forward {
                self.press_again_for_client();
            }
        } else if forward
            && (chord == Some(Action::NextLayout) || switches_group(&k.syms))
            && self.key_input.layouts.switchable()
        {
            self.let_go_for_client(keycode);
        }
        let serial = SERIAL_COUNTER.next_serial();
        let state = if pressed { KeyState::Pressed } else { KeyState::Released };
        // The lock, the dialogs and the launcher read the key through the seat's own handle, as it
        // stands after the key. A field the input method serves has its keys go to the input
        // method's grab first; what it does not use comes back through a virtual keyboard
        // (`imefield`).
        let mut field_key = None;
        let mut greeter_key = Vec::new();
        let to_ime = if pressed {
            let to = from_seat
                && matches!(routed.route, KeyRoute::Field(_))
                && self.ime_takes_field_keys();
            if to {
                self.key_input.held.press(keycode, Owner::Ime);
            }
            to
        } else {
            released == Some(Owner::Ime)
        };
        if to_ime || (pressed && self.compose_field_key(&routed.route, code)) {
            routed.route = KeyRoute::Swallow;
        }
        let repeat_route = (pressed && from_seat).then(|| routed.route.clone());
        let route = &routed.route;
        let presses = pressed && forward && !modifier;
        if presses {
            self.press_latched();
        }
        let intercepted = keyboard.input_from_source::<(), _>(
            source,
            self,
            code,
            state,
            serial,
            time,
            |st, mods, h| {
                let forward = match route {
                    _ if to_ime => true,
                    KeyRoute::Lock => crate::lockview::key(st, pressed, &h),
                    KeyRoute::Greeter => {
                        if pressed {
                            greeter_key = crate::greeterview::decode(st, &h);
                        }
                        false
                    }
                    KeyRoute::Field(Editor::Rename) => false,
                    KeyRoute::Field(_) | KeyRoute::Overview | KeyRoute::Displays => {
                        field_key = Some(crate::dialogview::DialogKey::of(mods, &h));
                        false
                    }
                    _ => forward,
                };
                if forward { FilterResult::Forward } else { FilterResult::Intercept(()) }
            },
        );
        let forward = intercepted.is_none();
        if pressed && !forward {
            self.latch_taken(keycode);
        }
        self.let_go_latched();
        if pressed {
            // A key the input method takes for Reprise's own field is no input to a client.
            let to = (self.client_hearing_keys())
                .filter(|_| (forward || composing) && !to_ime)
                .and_then(|f| f.client());
            let sym = k.syms.first().copied().unwrap_or(0);
            let types = crate::keymonitor::types_text(sym, k.mods);
            // The Remote Desktop server taps these to follow its client; a person's own press of
            // them there looks the same.
            let follows = self.inputproto.source == InputSource::Remote
                && matches!(sym, keys::KEY_Caps_Lock | keys::KEY_Num_Lock);
            if !follows {
                self.count_key(to.as_ref(), types);
            }
            if matches!(sym, keys::KEY_Return | keys::KEY_KP_Enter) {
                self.note_enter(to.as_ref());
            }
            if matches!(sym, keys::KEY_Return | keys::KEY_KP_Enter | keys::KEY_Escape)
                || k.mods & keys::MOD_ALT != 0
            {
                self.turns.answered();
            }
            if !matches!(routed.route, KeyRoute::Client | KeyRoute::Swallow) {
                self.keys_nowhere = false;
            }
        }
        if let Some(k) = field_key.as_mut() {
            k.edit = crate::editkeys::from_keyboard(&keyboard, self, code);
        }
        let repeat = repeat_route.map(|r| (r, field_key.clone()));
        // A key kept from the client still changes its modifiers, unless a
        // capture holds the keyboard.
        if !forward && !modes.captured && keyboard.modifier_state() != mods_before {
            keyboard.advertise_modifier_state(self);
        }
        // The input method's grab hears it too, unless the key told it: one made since the press
        // gets no release. A change by a key that it sent itself would come back over a newer one.
        if keyboard.modifier_state() != mods_before && !self.input_method_types() {
            self.ime_grab_modifiers();
        }
        self.follow_layout();
        if keyboard.modifier_state() != mods_before {
            self.eis_modifiers_changed();
        }
        self.show_lock_osd(&mods_before, &keyboard.modifier_state());
        if self.locked_layout() != layout_before {
            self.show_layout_osd();
        }
        self.mousekeys_num_lock(&mods_before, &keyboard.modifier_state());
        if keyboard.modifier_state().shift != mods_before.shift {
            self.dialog_shift(keyboard.modifier_state().shift);
        }
        if mods_before.shift && !keyboard.modifier_state().shift {
            self.settle_pick();
        }
        if keyboard.modifier_state().shift != mods_before.shift
            && let Some(window) = self.moving_window()
        {
            self.track_move(window);
        }
        if modes.dragging {
            let held = keys::mask(&keyboard.modifier_state());
            self.drag_modifiers(held);
        }

        // The power and sleep keys are the computer's own only from its keyboard.
        let origin = match self.inputproto.source {
            InputSource::Physical => crate::lockview::Origin::Console,
            InputSource::Remote | InputSource::App | InputSource::Other => {
                crate::lockview::Origin::Desktop
            }
        };
        match routed.route {
            KeyRoute::PowerKey => {
                let a = self.config.power.power_button;
                crate::power::run_key_action(self, a, origin, code);
            }
            KeyRoute::SleepKey => {
                let a = self.config.power.sleep_button;
                crate::power::run_key_action(self, a, origin, code);
            }
            KeyRoute::Media(a) => self.media_key_down(&a, keycode),
            KeyRoute::VtSwitch(n) => {
                // The switch pauses the keyboard with Ctrl and Alt still
                // down on a receiver: release them there first.
                self.release_capture();
                if let Some(b) = self.backend.as_mut() {
                    b.change_vt(n as i32);
                }
            }
            KeyRoute::Lock => {}
            KeyRoute::Greeter => crate::greeterview::key(self, greeter_key),
            KeyRoute::CaptureEscape => self.release_capture(),
            KeyRoute::Captured => self.capture_key(keycode - 8, pressed),
            KeyRoute::InhibitEscape => self.suspend_inhibitors(),
            KeyRoute::BarDragCancel => self.cancel_row_drag(),
            KeyRoute::MarqueeCancel => self.cancel_marquee(),
            KeyRoute::MoveCancel => self.cancel_move(),
            KeyRoute::SwitcherCancel => {
                // The window under a resting pointer takes it back.
                self.switcher_escape();
                let p = self.pointer_location();
                self.repoint(p, time);
            }
            KeyRoute::DragCancel if self.own_menu_drag() => self.cancel_interaction(),
            KeyRoute::DragCancel => self.cancel_drag(),
            KeyRoute::Swallow => {}
            r @ (KeyRoute::Interaction(_)
            | KeyRoute::Menu(_)
            | KeyRoute::IconMove(..)
            | KeyRoute::Taskbar(_)
            | KeyRoute::SwitcherStep { .. }
            | KeyRoute::Overview
            | KeyRoute::Calendar(_)
            | KeyRoute::SnapPicker(_)
            | KeyRoute::NotifyCenter(_)
            | KeyRoute::TrayFlyout(_)
            | KeyRoute::Region(_)) => self.step_key(&r, k.mods, field_key.as_ref()),
            KeyRoute::Field(Editor::Rename) => self.rename_key(code, &k.syms),
            KeyRoute::Field(editor) => {
                if let Some(k) = field_key {
                    self.editor_key(editor, &k);
                }
            }
            KeyRoute::Displays => {
                if let Some(k) = field_key {
                    crate::displaysview::key(self, &k);
                }
            }
            KeyRoute::TrayFlyoutClose => crate::trayflyout::close(self),
            KeyRoute::Projector(sym) => crate::projectorview::key(self, sym),
            KeyRoute::Security(sym) => crate::securityview::key(self, sym, k.mods),
            KeyRoute::IconToggle => self.toggle_focused_icon(),
            KeyRoute::IconType(c) => self.type_ahead_icon(c),
            KeyRoute::IconOpen(i) => self.open_selection(i),
            KeyRoute::IconProperties(i) => self.properties_key(i),
            KeyRoute::IconTrash(i) => self.trash_selection(i),
            KeyRoute::IconErase(i) => self.erase_selection(i),
            KeyRoute::IconRename(i) => self.begin_rename(i),
            KeyRoute::IconMenu(focus) => self.open_key_menu(focus),
            KeyRoute::IconSelectAll => self.select_all_icons(),
            KeyRoute::IconCut(i) => self.copy_icons(i, true),
            KeyRoute::IconCopy(i) => self.copy_icons(i, false),
            KeyRoute::IconPaste => self.paste_on_desktop(),
            KeyRoute::IconUndo => self.undo_icons_head(false),
            KeyRoute::IconRedo => self.undo_icons_head(true),
            KeyRoute::IconRefresh => self.rescan_desktop(),
            KeyRoute::Binds(actions) => {
                self.close_popups_past(&modes, &actions);
                for a in &actions {
                    self.run_action(a, k.mods);
                }
            }
            KeyRoute::Global(hits) => {
                use Popup::{Calendar, Displays, NotifyCenter, TrayFlyout};
                for popup in [Calendar, NotifyCenter, Displays, TrayFlyout] {
                    if modes.has_keys(popup) {
                        popup.close(self);
                    }
                }
                for h in &self.key_input.held.press_global(keycode, hits) {
                    self.global_shortcut(h, true, time.millis());
                }
            }
            KeyRoute::Client => {
                if pressed && let Some(w) = self.focused {
                    self.input_reached(w);
                }
            }
        }
        if let Some((route, key)) = repeat {
            self.arm_field_repeat(code, k, route, key);
        }
        if spends != 0 {
            self.drag_spend(spends);
        }
        if let Some(a) = chord {
            // Its keys went to the client holding the keyboard; the chord itself is for Reprise.
            self.input_to_reprise();
            if a != Action::NextLayout {
                self.keys_nowhere = false;
                self.close_popups_past(&modes, std::slice::from_ref(&a));
            }
            self.run_action(&a, 0);
        }
        self.aids_after_key();
        self.switcher_modifiers();
        crate::projectorview::modifiers(self);
        crate::access::touch(self);
    }

    /// A shortcut's `actions` past an open menu or key-taking popup close it, as a click elsewhere
    /// would; the popup's own action toggles it, and a capture leaves it in the picture.
    fn close_popups_past(&mut self, modes: &Modes, actions: &[Action]) {
        let shot = actions.iter().all(crate::keyroute::reads_screen);
        let past = [
            (Popup::Menu, Some(Action::StartMenu)),
            (Popup::StartPanel, Some(Action::StartMenu)),
            (Popup::Launcher, Some(Action::Launcher)),
            (Popup::ClipView, Some(Action::ClipboardHistory)),
            (Popup::EmojiView, Some(Action::EmojiPicker)),
            (Popup::NotifyCenter, Some(Action::Notifications)),
            (Popup::Displays, None),
            (Popup::Calendar, None),
            (Popup::TrayFlyout, None),
        ];
        for (popup, own) in past {
            if modes.has_keys(popup) && !shot && own.is_none_or(|o| !actions.contains(&o)) {
                popup.close(self);
            }
        }
        // Snap assist stays for a snap; a switcher closes it itself (`Action::Cycle`).
        if modes.snap_assist_open
            && !shot
            && !actions.iter().all(|a| matches!(a, Action::Snap(_)))
            && !actions.iter().any(crate::keyroute::opens_switcher)
        {
            Popup::Overview.close(self);
        }
    }

    /// A key on a surface keys walk (`steps`), run at the press and at each repeat.
    fn step_key(&mut self, route: &KeyRoute, mods: u32, key: Option<&DialogKey>) {
        match *route {
            KeyRoute::Interaction(sym) => self.interaction_key(sym),
            KeyRoute::Menu(sym) => self.redraw_changed(|s| s.menu_key(sym)),
            KeyRoute::IconMove(dir, mods) => self.navigate(dir, mods),
            KeyRoute::Taskbar(sym) => self.bar_key(sym, mods),
            KeyRoute::SwitcherStep { backwards } => self.switcher_step(backwards),
            KeyRoute::Overview => {
                if let Some(k) = key {
                    self.overview_key(k);
                }
            }
            KeyRoute::Calendar(sym) => crate::calendarview::key(self, sym),
            KeyRoute::SnapPicker(sym) => crate::snappickerview::key(self, sym),
            KeyRoute::NotifyCenter(sym) => crate::notifycenter::key(self, sym, mods),
            KeyRoute::TrayFlyout(sym) => crate::trayflyout::key(self, sym, mods),
            KeyRoute::Region(sym) if self.consent_refuses_pick(sym == keys::KEY_Escape) => {
                crate::promptnotice::show(self, crate::promptnotice::At::Pick);
            }
            KeyRoute::Region(sym) if self.panels.colorpick.is_some() => self.color_pick_key(sym),
            KeyRoute::Region(sym) => self.region_key(sym, mods),
            _ => {}
        }
    }

    /// `code` went down: it repeats in a field, on the lock and login screens and where it walks a
    /// surface ([`steps`]). A key that answers a dialog acts once.
    fn arm_field_repeat(
        &mut self,
        code: Keycode,
        press: KeyPress,
        route: KeyRoute,
        key: Option<DialogKey>,
    ) {
        // The bind that opened a switcher goes on as its step; no other bind repeats.
        let route = match route {
            KeyRoute::Binds(_) => match self.route_now(&press) {
                step @ KeyRoute::SwitcherStep { .. } => step,
                _ => return,
            },
            r => r,
        };
        let lock = matches!(route, KeyRoute::Lock | KeyRoute::Greeter);
        let field = matches!(route, KeyRoute::Field(_));
        if !(lock || field || steps(&route, &press.syms))
            || !self.key_input.held.is_taken(code.raw())
            || self.config.keyboard.repeat_rate <= 0
        {
            return;
        }
        let once = [keys::KEY_Return, keys::KEY_KP_Enter, keys::KEY_Escape];
        let typed =
            matches!(&key, Some(DialogKey { edit: Some(crate::textedit::EditKey::Insert(_)), .. }));
        let message_box =
            || self.dialogs.views.last().is_some_and(|v| !v.dialog.answers().is_empty());
        // The lock and the login screen repeat only Backspace: no password character is kept.
        if press.syms.iter().any(|s| once.contains(s))
            || (lock && !press.syms.contains(&keys::KEY_BackSpace))
            || (field && route != KeyRoute::Field(Editor::Rename) && key.is_none())
            || (route == KeyRoute::Field(Editor::Dialog)
                && (press.mods & keys::MOD_ALT != 0 || (typed && message_box())))
        {
            return;
        }
        if !self.with_xkb(|_, keymap| keymap.key_repeats(code)) {
            return;
        }
        let delay = Duration::from_millis(self.config.keyboard.repeat_delay.max(1) as u64);
        let timer = crate::timers::every(&self.handle, delay, State::field_repeat_tick);
        self.key_input.field_repeat = Some(FieldRepeat {
            code,
            press,
            route,
            focus: self.focused,
            dialog: self.active_dialog_id(),
            key,
            source: self.inputproto.source,
            session: self.inputproto.session,
            timer,
        });
    }

    pub fn stop_field_repeat(&mut self) {
        if let Some(r) = self.key_input.field_repeat.take() {
            self.handle.remove(r.timer);
        }
    }

    /// Run the held field key again, unless it was released, the focus or the dialog with the
    /// keyboard moved, the route it went to changed (a mode opened or closed) or a consent prompt
    /// refuses it; then the repeat ends.
    pub(crate) fn field_repeat_tick(&mut self) -> TimeoutAction {
        let Some(r) = self.key_input.field_repeat.as_ref() else {
            return TimeoutAction::Drop;
        };
        let (source, session) = (r.source, r.session);
        self.with_session(source, session, State::repeat_field_key)
    }

    fn route_now(&self, k: &KeyPress) -> KeyRoute {
        let globals = self.global_binds();
        crate::keyroute::route(&self.key_modes(), k, &self.config.keybinds, &globals).route
    }

    fn repeat_field_key(&mut self) -> TimeoutAction {
        let Some(r) = self.key_input.field_repeat.as_ref() else {
            return TimeoutAction::Drop;
        };
        let route = self.route_now(&r.press);
        let (code, press, key) = (r.code, r.press.clone(), r.key.clone());
        if route != r.route
            || self.focused != r.focus
            || self.active_dialog_id() != r.dialog
            || !self.key_input.held.is_taken(code.raw())
            || self.consent_refuses_key(&route, code.raw(), true)
        {
            self.key_input.field_repeat = None;
            return TimeoutAction::Drop;
        }
        match (&route, key) {
            (KeyRoute::Lock, _) => crate::lockview::repeat_backspace(self),
            (KeyRoute::Greeter, _) => crate::greeterview::repeat_backspace(self),
            (KeyRoute::Field(Editor::Rename), _) => self.rename_key(code, &press.syms),
            (route, key) if steps(route, &press.syms) => {
                self.step_key(route, press.mods, key.as_ref());
                crate::access::touch(self);
            }
            (KeyRoute::Field(editor), Some(k)) => self.editor_key(*editor, &k),
            _ => {}
        }
        let rate = self.config.keyboard.repeat_rate.max(1) as u64;
        TimeoutAction::ToDuration(Duration::from_micros(1_000_000 / rate))
    }

    /// The modes the key route reads. A host not ported yet reads as closed.
    pub fn key_modes(&self) -> Modes {
        let desktop = self.desktop.as_ref();
        Modes {
            // In lock mode only the computer's own keys switch VTs (`console::keys`).
            can_switch_vt: self.backend.is_some() && !crate::console::remote_side(self),
            greeter: self.host == crate::compositor::Host::Greeter,
            locked: self.desktop_locked(),
            captured: self.inputproto.gated(),
            saver_preview: crate::saverview::holds_keys(self),
            keyboard_interaction: self.interaction.is_keyboard(),
            bar_drag: matches!(
                self.interaction,
                Interaction::BarMove { .. }
                    | Interaction::BarSize { .. }
                    | Interaction::TrayPress { .. }
                    | Interaction::TaskPress { .. }
                    | Interaction::QuickPress { dragging: true, .. }
                    | Interaction::WidgetDrag(_)
            ),
            marquee: self.interaction == Interaction::Marquee,
            pointer_move: matches!(self.interaction, Interaction::Move { origin: None, .. })
                && self.buttons_down > 0,
            super_tap_armed: self.key_input.super_tap_armed,
            lock_menu: crate::lockpower::menu_open(self),
            dialog_has_keyboard: self.dialog_has_keyboard(),
            dialog_modal: self.dialog_is_modal(),
            dialog_takes_picks: self.dialog_takes_picks(),
            snap_assist_open: self.snap_assist_open(),
            snap_picker_keys: self.snap_picker.has_keys(),
            tray_flyout_keys: crate::trayflyout::has_keys(self),
            notify_reply_focused: crate::notifyview::reply_focused(self),
            region_open: self.panels.takes_pointer(),
            dragging: self.drag_running() || self.own_menu_drag(),
            dragging_from_menu: self.own_menu_drag()
                || self.drag_running()
                    && (self.drags.armed.as_ref()).is_some_and(|d| d.seat && d.out_of_menu()),
            taskbar_keys: self.bar_shared.keys.is_some(),
            renaming: self.is_renaming(),
            start_renaming: self.start_renaming().is_some(),
            shortcuts_inhibited: self.key_input.inhibit.active(),
            desktop_has_keyboard: self.desktop_has_keyboard(),
            has_icons: desktop.is_some_and(|d| !d.entries.is_empty()),
            icon_typing: desktop.is_some_and(|d| d.typed.under_way()),
            selected_icon: desktop.and_then(|d| d.key_icon()),
            popups: Popup::open(self).collect(),
        }
    }

    /// Whether the desktop holds the keyboard: no window and no layer surface has it.
    pub fn desktop_has_keyboard(&self) -> bool {
        self.focused.is_none()
            && self.layers_shell.focused.is_none()
            && !self.keys_nowhere
            && self.keys_rest_on().is_none()
    }

    /// The `[[global_shortcuts]]` chords whose program holds a shortcuts
    /// object; the route matches them after the binds.
    pub fn global_binds(&self) -> Vec<GlobalBind> {
        self.inputproto.shortcuts.live(&self.config.global_shortcuts)
    }

    /// Tell `hit`'s program its shortcut went active (`active`) or inactive, at `time_msec`.
    pub fn global_shortcut(&mut self, hit: &GlobalHit, active: bool, time_msec: u32) {
        self.inputproto.shortcuts.send(hit, active, time_msec);
    }

    /// A pointer button went down and was delivered: the Super tap and a modifier chord held now
    /// fire no more, the press used up the StickyKeys latch, and the next dialog opens without
    /// focus rectangles.
    pub fn keys_saw_button(&mut self) {
        self.keys_saw_pointer();
        self.aids_button();
    }

    /// [`State::keys_saw_button`] but the StickyKeys latch stays: a wheel turn short of a notch.
    pub fn keys_saw_pointer(&mut self) {
        self.key_input.super_tap_armed = false;
        self.hide_key_sheet();
        self.key_input.last_key_input = false;
        self.key_input.chord.spoil();
    }

    /// The session starts: take `[accessibility]` and the layouts the
    /// keyboard was made with, and start the media keys' worker and the system layout's reader.
    pub fn keyboard_setup(&mut self) {
        self.aids_configured();
        self.mousekeys_configured();
        self.key_input.system =
            crate::systemlayout::SystemLayout::start(&self.handle, &self.config.keyboard);
        self.layouts_configured();
        self.media_setup();
    }

    /// Run `a`, from a bind, a Start menu row, a Quick Launch button or a
    /// jump list. `bind_mods` is the matched keybind's modifier mask, or 0
    /// for an action run outside a keybind (e.g. a Start menu click).
    pub fn run_action(&mut self, a: &Action, bind_mods: u32) {
        match a {
            Action::Spawn(cmd) => {
                self.spawn_command_activated(cmd);
            }
            Action::Exec { argv, app, dir } => match argv {
                Ok(argv) => self.spawn_launcher_activated(argv, &app.app_id(), dir.as_deref()),
                Err(refused) => self.exec_refused(refused),
            },
            Action::LaunchFile(app) => self.launch_launcher((**app).clone()),
            Action::Terminal => {
                let cmd = self.config.terminal.clone();
                self.spawn_command_activated(&cmd);
            }
            Action::Browser => match self.default_program(crate::mimelists::BROWSER_TYPE) {
                Some(browser) => self.launch_entry(&browser),
                // xdg-open finds the browser of `$BROWSER` too, and starts none without an address.
                None => self.spawn_command_activated("xdg-open https://duckduckgo.com/"),
            },
            Action::Explorer | Action::Settings => {
                if let Some(program) = a.program_command("") {
                    self.spawn_argv_activated(&[program]);
                }
            }
            Action::Exit => crate::sessionend::begin(
                self,
                reprisekit::controls::endsession::Goal::LogOff,
                None,
                crate::lockview::Origin::Desktop,
            ),
            Action::Close => {
                if self.dialog_has_keyboard() {
                    self.dismiss_dialog();
                } else if let Some(w) = self.focused {
                    self.close(w);
                }
            }
            Action::Cycle | Action::CycleApp | Action::Flip => {
                // The keys reach here past an open menu, popup, overview or
                // snap picker (`keyroute::switch_bind`); it closes first.
                self.close_menu();
                self.close_start_panel();
                self.close_launcher();
                self.close_picker::<ClipHistory>();
                self.close_picker::<EmojiPicker>();
                self.close_overview();
                crate::snappickerview::hide(self);
                let backwards = crate::keyroute::shift_reverses(bind_mods, &self.config.keybinds);
                // Shift may stay down once the switcher is open: letting go of the rest picks.
                let held = if backwards { bind_mods & !keys::MOD_SHIFT } else { bind_mods };
                if *a == Action::CycleApp {
                    self.cycle_app(held, backwards);
                } else if *a == Action::Flip && held != 0 && self.flip_wanted() {
                    self.open_flip(held);
                    if backwards {
                        self.flip_step(true);
                    }
                } else if held != 0 && self.switcher_start(self.switch_entries().len()).is_some() {
                    self.open_switcher(held, backwards);
                } else {
                    self.cycle_focus();
                }
            }
            Action::Maximize => {
                if let Some(w) = self.bind_window() {
                    let maximized = self.win(w).is_some_and(|x| x.maximized);
                    self.set_maximized(w, !maximized);
                }
            }
            Action::Minimize => {
                if let Some(w) = self.focused {
                    self.set_minimized(w, true);
                }
            }
            Action::StartMenu => self.toggle_start_from_keys(),
            Action::WindowMenu => {
                if let Some(w) = self.focused {
                    self.open_window_menu_below(w);
                    // Opened from the keyboard: underline the access keys
                    // straight away and highlight the first row.
                    self.enter_menu_keys();
                    self.menu_hover(0, Some(0));
                }
            }
            Action::ShowDesktop => self.toggle_show_desktop(),
            Action::MinimizeOthers => crate::shakeview::key(self),
            Action::MinimizeAll => self.minimize_all(),
            Action::RestoreMinimized => self.restore_minimized(),
            Action::PeekDesktop => crate::peek::key_down(self),
            Action::TaskItem(n) => self.task_item_key(*n),
            Action::AlwaysOnTop => {
                if let Some(w) = self.focused
                    && let Some(win) = self.win(w)
                    && !win.is_owned()
                    && !win.override_redirect
                {
                    let on = !win.on_top;
                    self.set_on_top(w, on);
                }
            }
            Action::MiniView => {
                if let Some(w) = self.focused {
                    crate::miniview::toggle(self, w);
                }
            }
            Action::Tab(backwards) => self.step_tab(*backwards),
            Action::Center => {
                if let Some(w) = self.focused {
                    self.centre_window(w);
                }
            }
            Action::ToggleFrame => {
                if let Some(w) = self.focused
                    && let Some(on) = self.win(w).map(|x| !x.frameless)
                {
                    self.set_frameless(w, on);
                }
            }
            Action::Lock => crate::lockview::lock_desktop(self),
            Action::Run => {
                let d = crate::dialog::Dialog::run(&self.dialogs.run_history);
                self.open_run_box(d);
            }
            Action::LogOff => {
                let d = crate::dialog::Dialog::log_off(crate::console::leave_offered(self));
                self.open_dialog(d);
            }
            Action::TurnOff => {
                let d = self.turn_off_dialog();
                self.open_dialog(d);
            }
            Action::DoNotDisturb => {
                let on = !self.notify.log.dnd;
                crate::notifyview::set_dnd(self, on);
            }
            Action::Notifications => crate::notifycenter::toggle_answering(self),
            Action::NightLight => crate::nightlight::toggle_pause(self),
            Action::Snap(dir) => self.key_snap(*dir),
            Action::MoveToOutput(dir) => self.key_move_output(*dir),
            Action::Desktop(step) => {
                if !self.overview_step(*step, false) {
                    self.step_desktop(*step, false);
                }
            }
            Action::CarryToDesktop(step) => {
                if !self.overview_step(*step, true) {
                    self.step_desktop(*step, true);
                }
            }
            Action::AllDesktops => {
                if let Some(w) = self.focused
                    && let Some(win) = self.win(w)
                    && !win.is_owned()
                {
                    let on = !win.sticky;
                    self.set_all_desktops(w, on);
                }
            }
            Action::Zoom(step) => self.zoom(*step),
            Action::ColorFilter => self.toggle_color_filter(),
            Action::ScreenReader => self.toggle_screen_reader(),
            Action::Launcher => self.toggle_launcher(),
            Action::TaskManager => self.start_task_manager(),
            Action::Security => crate::securityview::open(self),
            Action::Overview => self.toggle_overview(),
            Action::SnapLayouts => crate::snappickerview::toggle(self),
            Action::DisplaySwitcher => crate::projectorview::bind(self, bind_mods),
            Action::FocusTaskbar => {
                // Shift steps back only when it is added to a chord bound without it.
                let own = (self.config.keybinds.iter())
                    .any(|b| b.action == Action::FocusTaskbar && b.mods == bind_mods);
                self.hop_taskbar(bind_mods & keys::MOD_SHIFT != 0 && !own)
            }
            Action::FocusTray => self.focus_taskbar(true),
            Action::ClipboardHistory => self.toggle_clipview(),
            Action::EmojiPicker => self.toggle_emoji(),
            Action::NextLayout => self.next_layout(),
            Action::Screenshot => self.shoot(crate::screenshot::Take::Screen),
            Action::ScreenshotWindow => self.shoot(crate::screenshot::Take::Window),
            Action::ScreenshotContent => self.shoot(crate::screenshot::Take::Content),
            Action::ScreenshotRegion => self.open_region(false),
            Action::RecordScreen => self.toggle_screen_recording(),
            Action::RecordRegion => self.open_region(true),
            Action::ColorPicker => self.open_color_pick(crate::colorpickview::Asker::Bind),
            Action::VolumeUp
            | Action::VolumeDown
            | Action::Mute
            | Action::MicMute
            | Action::BrightnessUp
            | Action::BrightnessDown
            | Action::KbdBrightnessUp
            | Action::KbdBrightnessDown
            | Action::PlayPause
            | Action::Next
            | Action::Prev
            | Action::Stop
            | Action::Wifi
            | Action::Touchpad(_)
            | Action::Airplane
            | Action::RotationLock => self.run_media(a),
        }
    }

    /// Rotate focus: bring the bottom-most visible window to the top. When the desktop has the
    /// keyboard, the most recent window takes it back. Minimized windows stay down.
    pub fn cycle_focus(&mut self) {
        let mut visible = self.switchable_windows();
        visible.retain(|&w| self.win(w).is_some_and(|x| !x.hidden()));
        let next = if self.keyboard_held() {
            visible.first().filter(|_| visible.len() >= 2)
        } else {
            visible.last()
        };
        if let Some(&w) = next {
            self.focus_family(w);
        }
    }
}

/// The seat keyboard's xkb state as `xkb_state_update_mask` takes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct XkbMask {
    pub depressed: u32,
    pub latched: u32,
    pub locked: u32,
    pub layout_depressed: u32,
    pub layout_latched: u32,
    pub layout_locked: u32,
}

/// The xkb modifier names in the order of the `MOD_*` bits.
const MOD_NAMES: [&str; 8] = [
    xkb::MOD_NAME_SHIFT,
    xkb::MOD_NAME_CAPS,
    xkb::MOD_NAME_CTRL,
    xkb::MOD_NAME_ALT,
    xkb::MOD_NAME_NUM,
    xkb::MOD_NAME_MOD3,
    xkb::MOD_NAME_LOGO,
    xkb::MOD_NAME_ISO_LEVEL3_SHIFT,
];

impl State {
    /// `read` returns no clone of the state or the keymap: only the lock held here makes them safe
    /// to touch.
    pub(crate) fn with_xkb<T>(&mut self, read: impl FnOnce(&xkb::State, &xkb::Keymap) -> T) -> T {
        let (keyboard, mut read) = (self.keyboard(), Some(read));
        keyboard.with_xkb_state(self, |ctx| {
            let xkb = ctx.xkb().lock().unwrap();
            // SAFETY: both are only read, and no reference outlives the lock.
            let (state, keymap) = unsafe { (xkb.state(), xkb.keymap()) };
            read.take().expect("called once")(state, keymap)
        })
    }

    /// The seat keyboard's xkb mask now, and the keymap's index of each `MOD_*` bit's modifier.
    pub fn xkb_mask(&mut self) -> (XkbMask, [u32; 8]) {
        self.with_xkb(|s, keymap| {
            let mask = XkbMask {
                depressed: s.serialize_mods(xkb::STATE_MODS_DEPRESSED),
                latched: s.serialize_mods(xkb::STATE_MODS_LATCHED),
                locked: s.serialize_mods(xkb::STATE_MODS_LOCKED),
                layout_depressed: s.serialize_layout(xkb::STATE_LAYOUT_DEPRESSED),
                layout_latched: s.serialize_layout(xkb::STATE_LAYOUT_LATCHED),
                layout_locked: s.serialize_layout(xkb::STATE_LAYOUT_LOCKED),
            };
            (mask, MOD_NAMES.map(|n| keymap.mod_get_index(n)))
        })
    }

    /// The seat keyboard's keymap as xkb text.
    pub fn keymap_text(&mut self) -> String {
        self.with_xkb(|_, keymap| keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1))
    }

    /// Put `m` on the seat keyboard's xkb state and tell the focused client, layout group included.
    pub fn set_xkb_mask(&mut self, m: XkbMask) {
        let keyboard = self.keyboard();
        let update = |s: &mut xkb::State| {
            s.update_mask(
                m.depressed,
                m.latched,
                m.locked,
                m.layout_depressed,
                m.layout_latched,
                m.layout_locked,
            );
        };
        keyboard.with_xkb_state(self, |mut ctx| {
            let group = {
                let x = ctx.xkb().lock().unwrap();
                // SAFETY: the keymap is only read; the scratch state is ours.
                let mut scratch = xkb::State::new(unsafe { x.keymap() });
                update(&mut scratch);
                scratch.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE)
            };
            // Unlike set_modifier_state this keeps the group the client hears, but it locks the
            // whole group, so a held or latched one goes back on after it.
            ctx.set_modifier_mask(m.depressed, m.latched, m.locked, group);
            let x = ctx.xkb().lock().unwrap();
            // SAFETY: the clone shares the keyboard's own state, as the update must, and is
            // dropped before the lock.
            let mut state = unsafe { x.state() }.clone();
            update(&mut state);
        });
    }

    /// With no key pressed, so no panel shows it.
    pub fn lock_num(&mut self) {
        let (mut mask, indexes) = self.xkb_mask();
        mask.locked |= crate::keyfilter::xkb_mask(&indexes, keys::MOD_MOD2);
        self.set_xkb_mask(mask);
    }

    /// The user's key, or text typed as a whole, went to `to` (Reprise for None): a turn when it
    /// moves, and the end of a press or drop on any other client. It `types` a letter or picks one.
    pub(crate) fn count_key(
        &mut self,
        to: Option<&smithay::reexports::wayland_server::Client>,
        types: bool,
    ) {
        self.last_press.input_to(to.map(|c| c.id()).as_ref());
        let was = self.turns.count();
        self.turns.key_to(to, types);
        self.note_password_input(to, was);
        crate::sessionend::used(self, to);
        self.recheck_suspended_inhibitors();
    }

    /// The xkb keycodes `codes` go down or up for the focused client, past any input method; the
    /// seat's own keys and modifiers stay as they are.
    pub fn tell_client_keys(&mut self, codes: &[u32], state: KeyState) {
        let keyboard = self.keyboard();
        for &code in codes {
            let serial = SERIAL_COUNTER.next_serial();
            let (code, now) = (Keycode::new(code), InputTime::now());
            keyboard.input_forward_bypassing_grab(self, code, state, serial, now, false);
        }
    }

    /// Before the release of the key that switched the layout, if that is an Alt: programs for
    /// Windows open their menu bar at an Alt let go right after its press, whatever else is held.
    fn let_go_for_client(&mut self, code: u32) {
        let alt = self.first_level_modifier(code).is_some_and(|m| m.1 == keys::MOD_ALT);
        if !alt || self.seat.input_method().keyboard_grabbed() {
            return;
        }
        let mut codes: Vec<u32> = self.key_input.chord.held().collect();
        codes.retain(|&c| self.key_input.held.let_go(c));
        self.tell_client_keys(&codes, KeyState::Released);
    }

    /// The keys of [`State::let_go_for_client`] that the person still holds, before the next input.
    pub(crate) fn press_again_for_client(&mut self) {
        let codes = self.key_input.held.take_back();
        self.tell_client_keys(&codes, KeyState::Pressed);
    }

    /// Press and release each xkb keycode of `codes` in turn for the focused client alone. An
    /// input method's keyboard grab hears none of them: it would forward them later, under
    /// whatever mask the seat has by then.
    pub fn tap_past_ime(&mut self, codes: impl IntoIterator<Item = u32>) {
        // A picker that took the keys has just closed, and its restoring idle has not run yet.
        self.follow_client_keyboard();
        let keyboard = self.keyboard();
        for code in codes {
            for state in [KeyState::Pressed, KeyState::Released] {
                let code = Keycode::new(code);
                let Some(((), mods_changed)) =
                    keyboard.input_intercept(KeyboardSource::MAIN, self, code, state, |_, _, _| ())
                else {
                    continue;
                };
                let serial = SERIAL_COUNTER.next_serial();
                keyboard.input_forward_bypassing_grab(
                    self,
                    code,
                    state,
                    serial,
                    InputTime::now(),
                    mods_changed,
                );
            }
        }
    }
}

/// How far one arrow press moves the cursor (and with it the window or its
/// edge) in a keyboard move or size.
pub const KEY_STEP: i32 = 9;

/// The edge an arrow key picks in a keyboard size, when that axis has none yet, and the direction
/// it nudges the cursor in: (dx, dy) in units of `KEY_STEP`.
#[expect(non_upper_case_globals)] // xkb keysym names in patterns
pub fn arrow_for(sym: u32) -> Option<(Edges, (i32, i32))> {
    use keys::*;
    Some(match sym {
        KEY_Left | KEY_KP_Left => (Edges::LEFT, (-1, 0)),
        KEY_Right | KEY_KP_Right => (Edges::RIGHT, (1, 0)),
        KEY_Up | KEY_KP_Up => (Edges::TOP, (0, -1)),
        KEY_Down | KEY_KP_Down => (Edges::BOTTOM, (0, 1)),
        _ => return None,
    })
}

/// The edges a keyboard size works on after the arrow `picked` is pressed
/// with `current` edges: an axis with no edge yet takes the arrow's side;
/// an axis that has one keeps it (the arrow then moves that edge).
pub fn pick_edge(current: Edges, picked: Edges) -> Edges {
    let horizontal = Edges::LEFT | Edges::RIGHT;
    let vertical = Edges::TOP | Edges::BOTTOM;
    let axis = if picked.intersects(horizontal) { horizontal } else { vertical };
    if current.intersects(axis) { current } else { current | picked }
}

/// The edges a pointer move of (dx, dy) picks for a keyboard size that has
/// none yet: the dominant direction's side, None while it has not moved.
pub fn edge_for_motion(dx: f64, dy: f64) -> Option<Edges> {
    if dx == 0.0 && dy == 0.0 {
        return None;
    }
    Some(if dx.abs() >= dy.abs() {
        if dx < 0.0 { Edges::LEFT } else { Edges::RIGHT }
    } else if dy < 0.0 {
        Edges::TOP
    } else {
        Edges::BOTTOM
    })
}

/// The point on `r`'s edge (its side's midpoint, or the corner for two
/// edges) where the cursor rests during a keyboard size of `edges`.
pub fn edge_anchor(r: Rect, edges: Edges) -> (i32, i32) {
    let x = if edges.contains(Edges::LEFT) {
        r.x
    } else if edges.contains(Edges::RIGHT) {
        r.right() - 1
    } else {
        r.x + r.width / 2
    };
    let y = if edges.contains(Edges::TOP) {
        r.y
    } else if edges.contains(Edges::BOTTOM) {
        r.bottom() - 1
    } else {
        r.y + r.height / 2
    };
    (x, y)
}

impl State {
    /// The window menu's Move: the cursor jumps to the middle of the title
    /// bar and the window follows it, from the pointer or the arrow keys,
    /// until a click or Enter commits or Escape puts it back.
    pub fn begin_key_move(&mut self, w: WindowId) {
        let Some(win) = self.win(w) else {
            return;
        };
        if !win.mapped || win.maximized || win.fullscreen {
            return;
        }
        let r = win.frame_rect();
        let cap = win.geom.caption;
        let m = &self.config.theme.metrics;
        self.warp_cursor(r.x + cap.x + cap.width / 2, r.y + cap.y + m.caption_height / 2);
        self.begin_move(w, false);
        // The click that picked Move may still be held; the grab is the
        // caption point the cursor jumped to.
        let p = self.pointer_location();
        if let Interaction::Move { origin, press, .. } = &mut self.interaction {
            *origin = Some(r);
            *press = (p.x, p.y);
        }
    }

    /// The window menu's Size: the cursor jumps to the window's middle; the first arrow key (or
    /// pointer move) picks the edge, then the edge follows the cursor until a click or Enter
    /// commits or Escape puts the old size back.
    pub fn begin_key_size(&mut self, w: WindowId) {
        let Some(win) = self.win(w) else {
            return;
        };
        if !win.mapped || win.maximized || win.fullscreen {
            return;
        }
        let r = win.frame_rect();
        self.warp_cursor(r.x + r.width / 2, r.y + r.height / 2);
        self.start_resize(w, Edges::NONE, true);
    }

    /// Move the cursor to a layout point, then run the same motion handling a pointer event would:
    /// the interaction follows it and the client under it hears the motion.
    pub fn warp_cursor(&mut self, x: i32, y: i32) {
        self.pointer_to((f64::from(x), f64::from(y)).into(), InputTime::now());
    }

    /// A key while a keyboard move or size is under way: the arrows nudge the cursor (picking a
    /// side first, for a size with none), Enter commits, Escape restores the rect it started from.
    /// Every other key is swallowed.
    pub fn interaction_key(&mut self, sym: u32) {
        self.redraw_changed(|s| s.apply_interaction_key(sym));
    }

    #[expect(non_upper_case_globals)] // xkb keysym names in patterns
    fn apply_interaction_key(&mut self, sym: u32) {
        use keys::*;
        let arrow = arrow_for(sym);
        let p = self.pointer_location();
        let (cx, cy) = (p.x as i32, p.y as i32);
        match self.interaction {
            Interaction::Move { origin: Some(_), .. } => match sym {
                KEY_Escape => self.cancel_interaction(),
                KEY_Return | KEY_KP_Enter => self.commit_key_interaction(),
                _ => {
                    if let Some((_, (dx, dy))) = arrow {
                        self.warp_cursor(cx + dx * KEY_STEP, cy + dy * KEY_STEP);
                    }
                }
            },
            Interaction::Resize { window, edges, keyboard: Some(_), .. } => match sym {
                KEY_Escape => self.cancel_interaction(),
                KEY_Return | KEY_KP_Enter => self.commit_key_interaction(),
                _ => {
                    let Some((side, (dx, dy))) = arrow else {
                        return;
                    };
                    let picked = pick_edge(edges, side);
                    if picked != edges {
                        // A new side: the cursor jumps onto it, dragging
                        // nothing, and the drag measures from there.
                        let Some(r) = self.win(window).map(|w| w.frame_rect()) else {
                            return;
                        };
                        let (ax, ay) = edge_anchor(r, picked);
                        let at = (f64::from(ax), f64::from(ay)).into();
                        let pointer = self.pointer();
                        pointer.set_location(at);
                        self.note_app_led();
                        crate::backend::schedule_pointer(self, at);
                        self.set_resize_edges(picked);
                        return;
                    }
                    self.warp_cursor(cx + dx * KEY_STEP, cy + dy * KEY_STEP);
                }
            },
            _ => {}
        }
    }

    /// Enter on a keyboard move or size: commit it, then hand the pointer
    /// to whatever is under the cursor.
    fn commit_key_interaction(&mut self) {
        self.end_interaction();
        // As in `cancel_interaction`.
        crate::access::sync(self);
        self.repoint_here();
    }

    /// Change the edges of the resize under way, re-anchoring the drag at
    /// the cursor's current position and the window's current rect.
    pub fn set_resize_edges(&mut self, new: Edges) {
        let p = self.pointer_location();
        let Interaction::Resize { window, keyboard, .. } = self.interaction else {
            return;
        };
        let Some(rect) = self.win(window).map(|w| w.frame_rect()) else {
            return;
        };
        if let Some(origin) = keyboard {
            self.widen_group_resize(window, new, origin);
        }
        if let Interaction::Resize { edges, start, cx, cy, .. } = &mut self.interaction {
            *edges = new;
            *start = rect;
            *cx = p.x;
            *cy = p.y;
        }
        // The client's commits anchor on the edges actually dragged.
        if let Some(win) = self.win_mut(window)
            && let Some(a) = win.resize_anchor.as_mut()
        {
            a.edges = new;
            a.right = rect.right();
            a.bottom = rect.bottom();
        }
        self.set_cursor(new.cursor_name());
    }

    /// Put a keyboard move or size `was` back where it started: the rect, a snap the move had
    /// undone with the zone's size, and the snap group and zone it left (`Snapping::cancel_move`).
    /// Anything else is left alone.
    pub fn restore_keyboard(&mut self, was: Interaction) {
        let (window, rect, snap) = match was {
            Interaction::Move { window, origin: Some(origin), was_snapped, .. } => {
                self.wm.snap.cancel_move(window);
                // A snap still in place needs nothing but the position.
                let snapped = self.win(window).is_some_and(|w| w.snapped.is_some());
                (window, origin, was_snapped.filter(|_| !snapped))
            }
            Interaction::Resize { window, keyboard: Some(origin), .. } => (window, origin, None),
            _ => return,
        };
        let Some(chrome) = self.win(window).map(|w| w.chrome()) else {
            return;
        };
        self.move_to(window, rect.x, rect.y);
        let resize = matches!(was, Interaction::Resize { .. });
        if resize || snap.is_some() {
            let m = &self.config.theme.metrics;
            let (cw, ch) =
                FrameGeometry::client_size_for_total(m, rect.width, rect.height, false, chrome);
            if snap.is_some()
                && let Some(win) = self.win_mut(window)
            {
                win.resize_anchor = None;
            }
            self.request_size(window, cw, ch);
            if snap.is_some()
                && let Some(win) = self.win_mut(window)
            {
                win.snapped = snap;
            }
        }
        self.user_placed(window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editkeys::tests::on_layout;
    use crate::harness::keys::*;
    use crate::magnifier::ZoomStep;

    fn route_on(
        state: &xkb::State,
        evdev: u32,
        mods: u32,
        modes: &crate::keyroute::Modes,
    ) -> KeyRoute {
        let k = decode(state, Keycode::new(evdev + 8), mods, true);
        let binds = crate::config::Config::default().keybinds;
        crate::keyroute::route(modes, &k, &binds, &[]).route
    }

    #[test]
    fn the_explorer_and_settings_actions_start_the_program_their_pins_take_windows_of() {
        crate::spawn::record();
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        for (action, program) in
            [(Action::Explorer, "reprise-explorer"), (Action::Settings, "reprise-settings")]
        {
            h.state.run_action(&action, keys::MOD_LOGO);
            assert_eq!(action.program_command(""), Some(program));
            assert_eq!(crate::spawn::recorded().last().unwrap(), program);
        }
    }

    #[test]
    fn the_browser_action_starts_the_default_browser_else_what_xdg_open_finds() {
        crate::spawn::record();
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.run_action(&Action::Browser, 0);
        assert_eq!(crate::spawn::recorded(), ["xdg-open"], "no browser found");
        h.state.app_index = vec![reprisefs::apps::AppEntry {
            mime_types: vec![crate::mimelists::BROWSER_TYPE.into()],
            ..crate::harness::app("fox.desktop", "Fox", "fox %u")
        }];
        h.state.run_action(&Action::Browser, 0);
        assert_eq!(crate::spawn::recorded().last().unwrap(), "fox");
    }

    #[test]
    fn centring_keeps_a_window_on_its_screen_with_the_pointer_on_another() {
        let mut h = crate::harness::Harness::new();
        let one = h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 800, 600);
        let (mut c, t) = h.client("test.app", 300, 200);
        h.pointer_to(1424.0, 300.0);
        let area = h.state.usable_area(Some(&one));
        for (w, height) in [(300, 200), (1000, 900)] {
            h.resize_self(&mut c, t, w, height);
            h.state.move_to(t.id, area.x, area.y);
            h.state.run_action(&Action::Center, 0);
            let r = h.state.win(t.id).unwrap().frame_rect();
            let (x, y) = ((area.width - r.width) / 2, (area.height - r.height) / 2);
            assert_eq!((r.x, r.y), (area.x + x, area.y + y.max(0)), "{w}x{height}");
        }
    }

    #[test]
    fn super_and_ctrl_letters_on_the_russian_layout_read_the_us_letters() {
        let state = crate::editkeys::tests::russian();
        let modes = crate::keyroute::Modes::default();
        let (l, r, c) = (38, 19, 46);
        assert_eq!(
            route_on(&state, l, keys::MOD_LOGO, &modes),
            KeyRoute::Binds(vec![Action::Lock])
        );
        assert_eq!(route_on(&state, r, keys::MOD_LOGO, &modes), KeyRoute::Binds(vec![Action::Run]));
        let desktop = crate::keyroute::Modes {
            desktop_has_keyboard: true,
            has_icons: true,
            selected_icon: Some(0),
            ..Default::default()
        };
        assert_eq!(route_on(&state, c, keys::MOD_CTRL, &desktop), KeyRoute::IconCopy(0));
    }

    #[test]
    fn a_russian_letter_answers_boxes_and_picks_menu_rows_by_the_latin_one_unless_a_row_has_it() {
        const ALT: u32 = 56;
        const C: u32 = 46;
        const N: u32 = 49;
        use reprisekit::controls::menu::MenuItem;
        let mut h = crate::harness::Harness::with_toml("[keyboard]\nlayout = \"us,ru\"\n");
        h.state.apply_keyboard();
        h.output("TEST-1", 1024, 768);
        h.state.set_layout(1);
        let place = crate::desktop::Place::Documents;
        h.state.open_dialog(crate::dialog::Dialog::confirm_hide(place, "Documents"));
        h.key(ALT, true);
        h.tap_key(N);
        h.key(ALT, false);
        assert!(h.state.dialogs.views.is_empty(), "Alt+N presses No");
        // The N key types the letter of the last two.
        let items = ["Cu&t", "&Copy", "&Clear", "&New", "Тихий", "Тетрадь"].map(MenuItem::item);
        let kind = crate::menuview::MenuKind::Taskbar { commands: vec![None; items.len()] };
        let from = crate::menuview::MenuFrom::Elsewhere;
        h.state.push_context_menu((10, 10), items.to_vec(), kind, from);
        for (key, row) in [(C, 1), (C, 2), (N, 4), (N, 5)] {
            h.tap_key(key);
            assert_eq!(h.state.menus[0].hovered, Some(row), "key {key}");
        }
    }

    #[test]
    fn a_letter_whose_key_types_a_period_with_shift_stays_that_letter() {
        // The Urdu B key types beh and, with Shift, a period.
        let state = on_layout("us,pk(urd-phonetic)", 1);
        assert_eq!(
            route_on(&state, 48, keys::MOD_LOGO, &Default::default()),
            KeyRoute::Binds(vec![crate::config::Action::FocusTray])
        );
    }

    #[test]
    fn a_russian_letter_has_a_latin_place_under_super_alone_and_beside_us() {
        let l = Keycode::new(38 + 8);
        for (layout, group) in [("us,ru", 1), ("ru", 0)] {
            let state = on_layout(layout, group);
            let place = |mods| decode(&state, l, mods, true).place;
            assert_eq!(place(0), None, "{layout}");
            assert_eq!(place(keys::MOD_SHIFT), None, "{layout}");
            assert_eq!(place(keys::MOD_LOGO), Some(keys::KEY_l), "{layout}");
        }
    }

    #[test]
    fn a_key_goes_by_its_place_when_another_key_stands_for_the_sign_it_types() {
        let (logo, alt) = (keys::MOD_LOGO, keys::MOD_ALT);
        for (layout, group, evdev, mods, action) in [
            // The key above Tab types 0, and the one left of Backspace o acute.
            ("hu", 0, 41, logo, Action::Tab(false)),
            ("hu", 0, 41, alt, Action::CycleApp),
            ("hu", 0, 11, logo, Action::Zoom(ZoomStep::Reset)),
            ("hu", 0, 13, logo, Action::Zoom(ZoomStep::In)),
            ("us,bg", 1, 16, logo, Action::Close),
            ("us,bg", 1, 51, logo, Action::PeekDesktop),
            ("us,bg", 1, 13, logo, Action::Zoom(ZoomStep::In)),
            ("bg", 0, 16, logo, Action::Close),
            ("bg", 0, 51, logo, Action::PeekDesktop),
            // This key types the period, and the L key stands for it.
            ("bg", 0, 13, logo, Action::Zoom(ZoomStep::In)),
            ("us,il", 1, 17, logo, Action::Overview),
            ("us,gr", 1, 16, logo, Action::Close),
            ("ru,us", 0, 16, logo, Action::Close),
            ("in(ben)", 0, 16, logo, Action::Close),
            ("in(ben)", 0, 44, logo, Action::SnapLayouts),
            // The M key types a comma, and no other key does.
            ("us,fr", 1, 50, logo, Action::PeekDesktop),
        ] {
            let route = route_on(&on_layout(layout, group), evdev, mods, &Default::default());
            let expected = KeyRoute::Binds(vec![action]);
            assert_eq!(route, expected, "{layout}, key {evdev}");
        }
    }

    #[test]
    fn a_bind_on_a_sign_only_one_key_types_wins_over_its_letter() {
        // The Hebrew W key types an apostrophe.
        let state = on_layout("us,il", 1);
        let k = decode(&state, Keycode::new(17 + 8), keys::MOD_LOGO, true);
        assert_eq!((k.lower, k.place), (vec![keys::KEY_apostrophe], Some(keys::KEY_w)));
    }

    #[test]
    fn every_default_shortcut_has_a_key_on_each_layout() {
        let binds = crate::config::Config::default().keybinds;
        let mut without = Vec::new();
        for (layout, group) in [
            ("us", 0),
            ("fr", 0),
            ("be", 0),
            ("cz", 0),
            ("de", 0),
            ("es", 0),
            ("hu", 0),
            ("us,ru", 1),
            ("us,bg", 1),
            ("us,il", 1),
            ("us,gr", 1),
            ("us,pk(urd-phonetic)", 1),
            ("ru,us", 0),
            ("ru", 0),
            ("bg", 0),
            ("in(ben)", 0),
        ] {
            let mut state = on_layout(layout, group);
            for b in binds.iter().filter(|b| b.key().is_some() && !b.is_chord()) {
                state.update_mask(b.mods, 0, 0, 0, 0, group);
                let runs = |code: u32| {
                    let k = decode(&state, Keycode::new(code), b.mods, true);
                    let route = crate::keyroute::route(&Default::default(), &k, &binds, &[]).route;
                    route == KeyRoute::Binds(vec![b.action.clone()])
                };
                if !(9..=255).any(runs) {
                    without.push((layout, b.action.clone()));
                }
            }
        }
        // The French 6 key types minus, which is zoom out.
        assert_eq!(without, [("fr", crate::config::Action::TaskItem(5))]);
    }

    #[test]
    fn super_and_a_number_key_goes_by_the_key_on_every_layout() {
        let modes = crate::keyroute::Modes::default();
        let run = |state: &xkb::State, evdev| route_on(state, evdev, keys::MOD_LOGO, &modes);
        for layout in ["us", "fr", "be", "cz", "de"] {
            let state = on_layout(layout, 0);
            assert_eq!(run(&state, 2), KeyRoute::Binds(vec![Action::TaskItem(0)]), "{layout}");
            assert_eq!(
                run(&state, 11),
                KeyRoute::Binds(vec![Action::Zoom(ZoomStep::Reset)]),
                "{layout}"
            );
        }
        let zoom = |step| KeyRoute::Binds(vec![Action::Zoom(step)]);
        // The plus key of the German layout, then the keypad's plus and minus.
        assert_eq!(run(&on_layout("de", 0), 27), zoom(ZoomStep::In));
        assert_eq!(run(&on_layout("us", 0), 78), zoom(ZoomStep::In));
        assert_eq!(run(&on_layout("us", 0), 74), zoom(ZoomStep::Out));
        assert_eq!(run(&on_layout("fr", 0), 7), zoom(ZoomStep::Out));
        assert_eq!(
            decode(&on_layout("fr", 0), Keycode::new(2 + 8), 0, true).place,
            None,
            "a bare key has no place"
        );
    }

    #[test]
    fn the_area_picker_and_the_security_page_read_latin_letters_on_the_russian_layout() {
        let state = crate::editkeys::tests::russian();
        let region = crate::keyroute::Modes { region_open: true, ..Default::default() };
        assert_eq!(route_on(&state, 47, 0, &region), KeyRoute::Region(keys::KEY_v));
        assert_eq!(route_on(&state, 31, 0, &region), KeyRoute::Region(keys::KEY_s));
        assert_eq!(route_on(&state, KEY_LEFT, 0, &region), KeyRoute::Region(keys::KEY_Left));
        let security =
            crate::keyroute::Modes { popups: vec![Popup::Security], ..Default::default() };
        assert_eq!(route_on(&state, 38, 0, &security), KeyRoute::Security(keys::KEY_l));
    }

    #[test]
    fn a_key_press_masks_caps_and_num_lock_and_lowercases() {
        let k =
            key_press(vec![keys::KEY_A], keys::MOD_SHIFT | keys::MOD_CAPS | keys::MOD_MOD2, true);
        assert_eq!(k.syms, vec![keys::KEY_A]);
        assert_eq!(k.lower, vec![keys::KEY_a]);
        assert_eq!(k.mods, keys::MOD_SHIFT);
        assert!(k.pressed);
    }

    #[test]
    fn keyboard_size_picks_a_side_per_axis_then_keeps_it() {
        let none = Edges::NONE;
        assert_eq!(pick_edge(none, Edges::RIGHT), Edges::RIGHT);
        // The horizontal side is taken: Left now moves the right edge.
        assert_eq!(pick_edge(Edges::RIGHT, Edges::LEFT), Edges::RIGHT);
        // The other axis is still free and adds a corner.
        assert_eq!(pick_edge(Edges::RIGHT, Edges::TOP), Edges::RIGHT | Edges::TOP);
        assert_eq!(edge_for_motion(0.0, 0.0), None);
        assert_eq!(edge_for_motion(-5.0, 2.0), Some(Edges::LEFT));
        assert_eq!(edge_for_motion(1.0, 4.0), Some(Edges::BOTTOM));
        let r = Rect::new(10, 20, 100, 50);
        assert_eq!(edge_anchor(r, Edges::RIGHT), (109, 45));
        assert_eq!(edge_anchor(r, Edges::LEFT | Edges::TOP), (10, 20));
        assert_eq!(arrow_for(keys::KEY_Up), Some((Edges::TOP, (0, -1))));
        assert_eq!(arrow_for(keys::KEY_a), None);
    }

    #[test]
    fn only_a_move_or_size_from_the_menu_owns_the_keyboard() {
        let w = WindowId::next();
        let r = Rect::new(0, 0, 10, 10);
        let mv = |origin| Interaction::Move {
            window: w,
            dx: 0.0,
            dy: 0.0,
            origin,
            was_snapped: None,
            start: crate::input::MoveStart::default(),
            press: (0.0, 0.0),
            snap: None,
            armed: false,
            grabbed: None,
            bar: false,
            caption: false,
        };
        let size = |keyboard| Interaction::Resize {
            window: w,
            edges: Edges::NONE,
            start: r,
            cx: 0.0,
            cy: 0.0,
            keyboard,
            owed: None,
        };
        assert!(mv(Some(r)).is_keyboard());
        assert!(!mv(None).is_keyboard());
        assert!(size(Some(r)).is_keyboard());
        assert!(!size(None).is_keyboard());
        assert!(!Interaction::Idle.is_keyboard());
    }

    /// A harness with one output and a focused toplevel, and its client.
    fn focused_client()
    -> (crate::harness::Harness, crate::harness::TestClient, crate::harness::Toplevel) {
        let (h, c, t) = crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
        assert_eq!(h.state.focused, Some(t.id));
        (h, c, t)
    }

    fn heard(
        h: &mut crate::harness::Harness,
        c: &mut crate::harness::TestClient,
    ) -> Vec<(u32, bool)> {
        h.roundtrip(c);
        std::mem::take(&mut c.side.keys)
    }

    fn run_box_text(s: &State) -> String {
        let d = &s.dialogs.views[0].dialog;
        d.field_edit().expect("the Run field").text().to_string()
    }

    /// Press and release `code` in one turn, so a slow turn cannot start its repeat.
    fn tap(h: &mut crate::harness::Harness, code: u32) {
        h.from(InputSource::Physical, |s| {
            s.handle_key((code + 8).into(), true, InputTime::now());
            s.handle_key((code + 8).into(), false, InputTime::now());
        });
    }

    const DEAD_CIRCUMFLEX: u32 = 41;

    /// The German desktop with the Run box open, where a dead ^ then e is "ê".
    fn german_run_box() -> crate::harness::Harness {
        let mut h = crate::harness::Harness::with_toml("[keyboard]\nlayout = \"de\"\n");
        h.state.apply_keyboard();
        h.output("TEST-1", 1024, 768);
        h.state.compose = Some(crate::compose::table_of("<dead_circumflex> <e> : \"ê\"\n"));
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        h
    }

    #[test]
    fn a_shortcut_drops_a_waiting_accent_in_the_run_box() {
        for held in [KEY_LEFTCTRL, KEY_LEFTALT, KEY_LEFTMETA] {
            let mut h = german_run_box();
            tap(&mut h, DEAD_CIRCUMFLEX);
            h.key(held, true);
            tap(&mut h, KEY_X);
            tap(&mut h, DEAD_CIRCUMFLEX);
            h.key(held, false);
            tap(&mut h, KEY_E);
            assert_eq!(run_box_text(&h.state), "e", "after {held} with a key");
        }
        let mut h = german_run_box();
        tap(&mut h, KEY_T);
        tap(&mut h, DEAD_CIRCUMFLEX);
        h.key(KEY_LEFTCTRL, true);
        tap(&mut h, KEY_A);
        h.key(KEY_LEFTCTRL, false);
        tap(&mut h, KEY_E);
        assert_eq!(run_box_text(&h.state), "e", "Ctrl+A picked the t");
    }

    #[test]
    fn a_shortcut_that_reprise_keeps_drops_a_waiting_accent_too() {
        let mut h = german_run_box();
        h.state
            .config
            .keybinds
            .push(crate::config::keybinds::bind("Super+x", Action::DoNotDisturb));
        tap(&mut h, DEAD_CIRCUMFLEX);
        h.key(KEY_LEFTMETA, true);
        tap(&mut h, KEY_X);
        h.key(KEY_LEFTMETA, false);
        assert!(h.state.notify.log.dnd);
        tap(&mut h, KEY_E);
        assert_eq!(run_box_text(&h.state), "e");
    }

    #[test]
    fn a_modifier_with_no_key_leaves_an_accent_waiting_in_the_run_box() {
        let mut h = german_run_box();
        tap(&mut h, DEAD_CIRCUMFLEX);
        for modifier in
            [KEY_LEFTCTRL, KEY_LEFTALT, KEY_LEFTSHIFT, KEY_RIGHTALT, KEY_CAPSLOCK, KEY_CAPSLOCK]
        {
            tap(&mut h, modifier);
        }
        h.key(KEY_LEFTCTRL, true);
        tap(&mut h, KEY_LEFTSHIFT);
        h.key(KEY_LEFTCTRL, false);
        tap(&mut h, KEY_E);
        assert_eq!(run_box_text(&h.state), "ê");
    }

    #[test]
    fn arrows_escape_and_a_click_treat_a_waiting_accent_in_the_run_box_each_their_way() {
        let mut h = german_run_box();
        for key in [DEAD_CIRCUMFLEX, KEY_LEFT, KEY_E] {
            tap(&mut h, key);
        }
        assert_eq!(run_box_text(&h.state), "e^", "Left goes past the accent");
        let mut h = german_run_box();
        for key in [DEAD_CIRCUMFLEX, KEY_ESC, KEY_E] {
            tap(&mut h, key);
        }
        assert_eq!(run_box_text(&h.state), "e", "Escape ends the accent alone");
        tap(&mut h, DEAD_CIRCUMFLEX);
        let drawn = h.state.ime.drawn.clone().expect("the Run field");
        let (x, y) = drawn.origin;
        let field = drawn.spot.field;
        h.click(f64::from(x + field.x + 3), f64::from(y + field.y + field.height / 2));
        tap(&mut h, KEY_E);
        assert_eq!(run_box_text(&h.state), "êe", "a click moves the caret");
    }

    #[test]
    fn a_dead_key_composes_in_the_run_box_and_loses_no_key() {
        let mut h = german_run_box();
        for (keys, text) in [
            (&[DEAD_CIRCUMFLEX, KEY_E][..], "ê"),
            (&[DEAD_CIRCUMFLEX, KEY_T], "ê^t"),
            (&[DEAD_CIRCUMFLEX, KEY_BACKSPACE, KEY_E], "ê^te"),
            (&[DEAD_CIRCUMFLEX], "ê^te"),
        ] {
            for &key in keys {
                tap(&mut h, key);
            }
            assert_eq!(run_box_text(&h.state), text);
        }
        h.state.close_all_dialogs();
        h.run_for(20);
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        tap(&mut h, KEY_E);
        assert_eq!(run_box_text(&h.state), "e", "the sequence went with its box");
    }

    /// Hold `code` until `done` holds, then release it. A turn fires the repeat timer at most
    /// once and `done` is checked after each, so no repeat lands past the one that reached it.
    fn hold(h: &mut crate::harness::Harness, code: u32, done: impl Fn(&State) -> bool) {
        h.key(code, true);
        h.until("the key repeats", done);
        h.key(code, false);
    }

    #[test]
    fn a_held_backspace_repeats_in_the_run_box_until_released() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.config.keyboard.repeat_delay = 60;
        h.state.config.keyboard.repeat_rate = 25;
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        for _ in 0..6 {
            tap(&mut h, KEY_A);
        }
        assert_eq!(run_box_text(&h.state), "aaaaaa");
        hold(&mut h, KEY_BACKSPACE, |s| run_box_text(s).len() <= 2);
        assert_eq!(run_box_text(&h.state), "aa", "the press and three repeats take four");
        assert!(h.state.key_input.field_repeat.is_none());
        h.run_for(200);
        assert_eq!(run_box_text(&h.state), "aa");
    }

    /// One screen with keys that repeat after 60 ms, 25 a second.
    fn quick_repeat() -> crate::harness::Harness {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.config.keyboard.repeat_delay = 60;
        h.state.config.keyboard.repeat_rate = 25;
        h
    }

    #[test]
    fn a_held_arrow_walks_a_menu_until_released_and_a_held_letter_acts_once() {
        let mut h = quick_repeat();
        let (_c, t) = h.client("test.app", 300, 200);
        h.state.open_window_menu(t.id, (100, 100), false);
        hold(&mut h, KEY_DOWN, |s| s.menus[0].hovered == Some(3));
        assert!(h.state.key_input.field_repeat.is_none());
        h.run_for(200);
        assert_eq!(h.state.menus[0].hovered, Some(3));
        h.key(KEY_Z, true);
        assert!(h.state.key_input.field_repeat.is_none(), "a letter");
        h.key(KEY_Z, false);
    }

    #[test]
    fn a_held_arrow_moves_a_window_in_steps_until_released() {
        let mut h = quick_repeat();
        let (_c, t) = h.client("test.app", 300, 200);
        h.state.move_to(t.id, 100, 100);
        h.state.begin_key_move(t.id);
        let from = h.state.pointer_location().x;
        let steps = move |s: &State| (s.pointer_location().x - from) as i32 / KEY_STEP;
        hold(&mut h, KEY_RIGHT, |s| steps(s) >= 4);
        h.run_for(200);
        assert_eq!(steps(&h.state), 4);
        h.state.settle_moves();
        let r = h.state.win(t.id).expect("the window").frame_rect();
        assert_eq!(r.x, 100 + 4 * KEY_STEP);
    }

    #[test]
    fn tab_held_from_the_first_alt_tab_steps_the_switcher_until_released() {
        let mut h = quick_repeat();
        let mut c = h.connect();
        for app in ["test.a", "test.b", "test.c", "test.d", "test.e"] {
            h.map_toplevel(&mut c, app, 300, 200);
        }
        let at = |s: &State| s.switcher.panel.as_ref().map(|p| p.selected);
        h.key(KEY_LEFTALT, true);
        hold(&mut h, KEY_TAB, |s| at(s) == Some(3));
        h.run_for(200);
        assert_eq!(at(&h.state), Some(3), "the release of Tab ends it");
        h.key(KEY_TAB, true);
        assert!(h.state.key_input.field_repeat.is_some());
        h.key(KEY_LEFTALT, false);
        assert!(at(&h.state).is_none(), "the release of Alt switches");
        h.until("the repeat ends", |s| s.key_input.field_repeat.is_none());
        assert!(at(&h.state).is_none(), "and Tab opens no switcher again");
        h.key(KEY_TAB, false);
    }

    #[test]
    fn a_session_pause_ends_the_repeat() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.config.keyboard.repeat_delay = 60;
        h.state.config.keyboard.repeat_rate = 25;
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        for _ in 0..4 {
            tap(&mut h, KEY_A);
        }
        // No turn runs between the press and the pause, so the repeat cannot fire first.
        h.from(InputSource::Physical, |s| {
            s.handle_key((KEY_BACKSPACE + 8).into(), true, InputTime::now());
            assert!(s.key_input.field_repeat.is_some());
            crate::backend::pause_session(s);
        });
        assert!(h.state.key_input.field_repeat.is_none());
        h.run_for(500);
        assert_eq!(run_box_text(&h.state), "aaa", "only the press deletes");
    }

    #[test]
    fn a_held_key_does_not_repeat_into_a_new_consent_form() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        // The delay outlasts the test, so only the ticks driven here repeat.
        h.state.config.keyboard.repeat_delay = 60_000;
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        h.key(KEY_SPACE, true);
        assert!(h.state.key_input.field_repeat.is_some());
        crate::consent::tests::open_location_prompt(&mut h);
        crate::consent::tests::arm(&mut h);
        for _ in 0..3 {
            h.state.field_repeat_tick();
        }
        assert_eq!(h.state.dialogs.views.len(), 2, "the prompt is still open");
        assert!(h.state.key_input.field_repeat.is_none());
        h.key(KEY_SPACE, false);
    }

    #[test]
    fn a_session_pause_releases_the_focused_clients_held_key() {
        let (mut h, mut c, _) = focused_client();
        h.key(KEY_A, true);
        assert_eq!(heard(&mut h, &mut c), [(KEY_A, true)]);
        crate::backend::pause_session(&mut h.state);
        assert_eq!(heard(&mut h, &mut c), [(KEY_A, false)]);
        h.key(KEY_A, false);
        assert!(heard(&mut h, &mut c).is_empty(), "the late release reaches no one");
    }

    #[test]
    fn another_press_ends_the_repeat() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        h.key(KEY_BACKSPACE, true);
        assert!(h.state.key_input.field_repeat.is_some());
        h.key(KEY_A, true);
        assert!(
            h.state.key_input.field_repeat.as_ref().is_some_and(|r| r.code.raw() == KEY_A + 8),
            "the new key repeats instead"
        );
        h.key(KEY_BACKSPACE, false);
        assert!(h.state.key_input.field_repeat.is_some(), "the old key's release leaves it");
        h.key(KEY_A, false);
        assert!(h.state.key_input.field_repeat.is_none());
    }

    #[test]
    fn a_held_backspace_repeats_in_the_lock_field() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.config.keyboard.repeat_delay = 60;
        h.state.config.keyboard.repeat_rate = 25;
        h.state.lock.helpers.finger = |_| None;
        crate::lockview::lock(&mut h.state);
        let field = |s: &State| s.lock.console.as_ref().unwrap().input().to_owned();
        h.state.lock.console.as_mut().unwrap().set_input("secret");
        hold(&mut h, KEY_BACKSPACE, |s| field(s).is_empty());
        assert!(h.state.console_locked());
        h.key(KEY_A, true);
        assert!(h.state.key_input.field_repeat.is_none(), "a password character does not repeat");
        h.key(KEY_A, false);
    }

    #[test]
    fn a_virtual_keyboards_bind_is_routed_like_the_keyboards() {
        let (mut h, mut c, t) = focused_client();
        let mut v = h.connect();
        let vk = v.virtual_keyboard();
        for (code, down) in
            [(KEY_LEFTMETA, true), (KEY_LEFT, true), (KEY_LEFT, false), (KEY_LEFTMETA, false)]
        {
            v.vk_key(vk, code, down);
        }
        h.roundtrip(&mut v);
        let keys = heard(&mut h, &mut c);
        assert!(!keys.iter().any(|&(k, _)| k == KEY_LEFT), "Super+Left is the snap bind: {keys:?}");
        assert!(h.state.win(t.id).is_some_and(|w| w.snapped.is_some()));
    }

    #[test]
    fn a_binds_key_reaches_no_client_down_or_up() {
        let (mut h, mut c, t) = focused_client();
        h.key(KEY_LEFTMETA, true);
        h.tap_key(KEY_LEFT);
        h.key(KEY_LEFTMETA, false);
        let keys = heard(&mut h, &mut c);
        assert!(!keys.iter().any(|&(k, _)| k == KEY_LEFT), "Super+Left is the snap bind: {keys:?}");
        assert!(h.state.win(t.id).is_some_and(|w| w.snapped.is_some()));
        assert!(h.state.key_input.held.is_empty(), "every taken key came up");
    }

    #[test]
    fn a_taken_press_takes_its_release_after_the_modifier_went() {
        let (mut h, mut c, _) = focused_client();
        h.key(KEY_LEFTMETA, true);
        h.key(KEY_LEFT, true);
        h.key(KEY_LEFTMETA, false);
        h.key(KEY_LEFT, false);
        let keys = heard(&mut h, &mut c);
        assert!(
            !keys.iter().any(|&(k, _)| k == KEY_LEFT),
            "a bare Left release still follows its press: {keys:?}"
        );
        h.tap_key(KEY_LEFT);
        assert_eq!(
            heard(&mut h, &mut c),
            [(KEY_LEFT, true), (KEY_LEFT, false)],
            "the next Left is the client's"
        );
    }

    #[test]
    fn a_super_tap_opens_the_start_menu_and_a_second_shuts_it() {
        let (mut h, _c, _) = focused_client();
        h.tap_key(KEY_LEFTMETA);
        assert_eq!(h.state.menus.len(), 1);
        h.tap_key(KEY_LEFTMETA);
        assert!(h.state.menus.is_empty());
        h.key(KEY_LEFTMETA, true);
        h.tap_key(KEY_A);
        h.key(KEY_LEFTMETA, false);
        assert!(h.state.menus.is_empty());
    }

    #[test]
    fn a_mask_with_a_held_group_keeps_it_held_and_the_client_hears_it() {
        let (mut h, mut c) = crate::harness::Harness::on_second_layout();
        let (mut mask, _) = h.state.xkb_mask();
        (mask.layout_depressed, mask.layout_locked) = (1, 0);
        h.state.set_xkb_mask(mask);
        let (now, _) = h.state.xkb_mask();
        assert_eq!((now.layout_depressed, now.layout_locked), (1, 0));
        assert_eq!(h.layout_heard(&mut c), (1, 1, 1));
    }
}
