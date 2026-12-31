//! StickyKeys, SlowKeys and BounceKeys (`[accessibility]`): the filter every key passes before
//! `keyroute`, so the aids reach clients and the compositor's binds alike.
//!
//! Order: BounceKeys drops a press before anything else sees it, SlowKeys holds one back until it
//! has been down for the delay, StickyKeys turns a lone tap of a modifier into a latch the next key
//! picks up. MouseKeys itself is `mousekeys`, High Contrast `highcontrast`; only their shortcuts
//! are here.
//!
//! The host puts the latched and locked modifiers into the seat keyboard's xkb *latched* mask, so
//! binds and the focused client see them (`State::sync_aids`).

use std::time::Duration;

use smithay::{
    backend::input::{InputTime, KeyState},
    input::keyboard::Keycode,
    reexports::calloop::RegistrationToken,
};

use reprisekit::keycap::shown_chord;
use reprisekit::tr;

use crate::compositor::State;
use crate::config::AccessibilityConfig;
use crate::eis::evdev_key;
use crate::inputproto::{AppSession, InputSource};
use crate::keyroute::{KeyPress, modifier_key};
use crate::keys::*;

/// Shift presses in a row that make the StickyKeys shortcut.
const SHIFT_PRESSES: u32 = 5;
/// The longest gap between two of them, in ms.
const SHIFT_GAP_MS: u64 = 1000;
/// How long right Shift is held for the SlowKeys shortcut, in ms.
const RIGHT_SHIFT_HOLD_MS: u64 = 8000;

#[expect(clippy::enum_variant_names, reason = "the aids are named so")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aid {
    StickyKeys,
    SlowKeys,
    MouseKeys,
}

impl Aid {
    pub fn key(self) -> &'static str {
        match self {
            Aid::StickyKeys => "sticky_keys",
            Aid::SlowKeys => "slow_keys",
            Aid::MouseKeys => "mouse_keys",
        }
    }

    /// With this aid's check box focused.
    pub fn settings_argv(self) -> [&'static str; 5] {
        let page = match self {
            Aid::MouseKeys => "pointer-and-alerts",
            Aid::StickyKeys | Aid::SlowKeys => "text-and-keys",
        };
        ["reprise-settings", "--page", page, "--focus", self.key()]
    }

    fn shortcut_keys(self) -> String {
        let key = shown_chord;
        match self {
            Aid::StickyKeys => tr!("misc-aid-sticky-shortcut", shift = key("Shift")),
            Aid::SlowKeys => tr!("misc-aid-slow-shortcut", shift = key("Shift")),
            Aid::MouseKeys => tr!(
                "misc-aid-mouse-shortcut",
                alt = key("Alt"),
                shift = key("Shift"),
                num_lock = key("Num Lock")
            ),
        }
    }

    /// `paused`: MouseKeys waits for Num Lock.
    fn what(self, paused: bool) -> String {
        let key = shown_chord;
        match self {
            Aid::StickyKeys => tr!(
                "misc-aid-sticky-what",
                shift = key("Shift"),
                ctrl = key("Ctrl"),
                alt = key("Alt"),
                super_key = key("Super")
            ),
            Aid::SlowKeys => tr!("misc-aid-slow-what"),
            Aid::MouseKeys => tr!(
                "misc-aid-mouse-what",
                state = if paused { "paused" } else { "active" },
                ctrl = key("Ctrl"),
                shift = key("Shift"),
                num_lock = key("Num Lock")
            ),
        }
    }
}

/// Summary and body. `paused`: MouseKeys waits for Num Lock. Without `shortcuts` the body names no
/// shortcut. `settings`: a click on the balloon can open Settings.
fn switched_notice(
    aid: Aid,
    on: bool,
    paused: bool,
    shortcuts: bool,
    settings: bool,
) -> (String, String) {
    let keys = aid.shortcut_keys();
    let what = || aid.what(paused);
    let body = match (on, shortcuts) {
        (true, true) => tr!("misc-aid-on-body-shortcut", what = what(), keys = keys),
        (true, false) => what(),
        (false, true) => tr!("misc-aid-off-body-shortcut", keys = keys),
        (false, false) if settings => tr!("misc-aid-off-body-settings"),
        (false, false) => String::new(),
    };
    let summary = match (aid, on) {
        (Aid::StickyKeys, true) => tr!("misc-aid-sticky-on-title"),
        (Aid::StickyKeys, false) => tr!("misc-aid-sticky-off-title"),
        (Aid::SlowKeys, true) => tr!("misc-aid-slow-on-title"),
        (Aid::SlowKeys, false) => tr!("misc-aid-slow-off-title"),
        (Aid::MouseKeys, true) => tr!("misc-aid-mouse-on-title"),
        (Aid::MouseKeys, false) => tr!("misc-aid-mouse-off-title"),
    };
    (summary, body)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub code: u32,
    /// The `MOD_*` bit of Shift, Ctrl, Alt or Super.
    pub modifier: Option<u32>,
    pub right_shift: bool,
    /// The `MOD_*` bit of a left Shift or left Alt, read at the key's first level when a `grp:`
    /// option made it a layout switch.
    pub left: Option<u32>,
    pub num_lock: bool,
    /// H with exactly Super and Alt held.
    pub high_contrast: bool,
    pub pressed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    /// The keyboard's xkb state skips it too.
    Swallow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// Ask whether to turn on this aid, which is off.
    Prompt(Aid),
    /// By its shortcut, or by two keys at once.
    Off(Aid),
    /// Ask whether to switch it.
    HighContrast,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    /// Presses SlowKeys accepts now, in order; each comes back through [`KeyFilter::key`].
    pub accept: Vec<u32>,
    pub notice: Option<Notice>,
    pub mods_changed: bool,
    /// Modifiers that lasted for another held key end before this press.
    pub latch_over: bool,
    /// The modifiers held for the MouseKeys or High Contrast shortcut make no chord of their own.
    pub chord_taken: bool,
}

/// It keeps its own copy of the settings, since it turns aids off itself.
#[derive(Debug, Default)]
pub struct KeyFilter {
    cfg: AccessibilityConfig,
    down: Vec<u32>,
    shift_run: (u32, u64),
    /// Went down alone and is still down.
    right_shift_since: Option<u64>,
    /// Left Shift and left Alt: (keycode, `MOD_*` bit).
    left_down: Vec<(u32, u32)>,
    /// The Num Lock or H of a shortcut, whose release is swallowed too.
    eaten: Option<u32>,
    /// SlowKeys: presses waiting out the delay, with when they went down. A release of one is
    /// swallowed with it, SlowKeys on or not.
    pending: Vec<(u32, u64)>,
    delivering: Vec<u32>,
    /// BounceKeys: the key last let go and when, and the dropped presses, whose releases are
    /// swallowed too.
    last_up: Option<(u32, u64)>,
    bounced: Vec<u32>,
    /// StickyKeys: `MOD_*` bits held for the next key, and locked.
    latched: u32,
    locked: u32,
    /// The key that uses them while it is down, as its repeats need them, and the latched bits.
    using: Option<(u32, u32)>,
    /// That StickyKeys saw go down: (keycode, `MOD_*` bit).
    held: Vec<(u32, u32)>,
    /// A key went down while a modifier was held, so letting go of it latches nothing.
    used: bool,
}

impl KeyFilter {
    /// An aid that went off forgets its state. True when the latched or locked modifiers changed.
    pub fn configure(&mut self, cfg: &AccessibilityConfig) -> bool {
        self.cfg = cfg.clone();
        if !cfg.slow_keys {
            self.delivering.clear();
        }
        if !cfg.bounce_keys {
            self.last_up = None;
        }
        if !cfg.sticky_keys {
            return self.clear_sticky();
        }
        if !cfg.sticky_lock && self.locked != 0 {
            self.locked = 0;
            return true;
        }
        false
    }

    pub fn config(&self) -> &AccessibilityConfig {
        &self.cfg
    }

    pub fn latched(&self) -> u32 {
        self.latched
    }

    pub fn locked(&self) -> u32 {
        self.locked
    }

    /// The `MOD_*` bits in force: for the next key, locked, or for the key that is down.
    fn in_force(&self) -> u32 {
        self.latched | self.locked | self.using.map_or(0, |u| u.1)
    }

    pub fn key(&mut self, k: Key, now: u64) -> (Verdict, Effects) {
        let mut fx = Effects::default();
        if k.pressed
            && let Some(i) = self.delivering.iter().position(|&c| c == k.code)
        {
            self.delivering.remove(i);
            self.sticky(k, &mut fx);
            return (Verdict::Pass, fx);
        }
        if self.bounce(k, now) {
            return (Verdict::Swallow, fx);
        }
        if self.shortcuts(k, now, &mut fx) {
            return (Verdict::Swallow, fx);
        }
        if !k.pressed
            && let Some(i) = self.pending.iter().position(|p| p.0 == k.code)
        {
            self.pending.remove(i);
            return (Verdict::Swallow, fx);
        }
        if k.pressed && self.cfg.slow_keys {
            if !self.waits(k.code) {
                self.pending.push((k.code, now));
            }
            return (Verdict::Swallow, fx);
        }
        self.sticky(k, &mut fx);
        (Verdict::Pass, fx)
    }

    /// A pointer press takes the latched modifiers, as a key would. True when that changed
    /// anything.
    pub fn button(&mut self) -> bool {
        let had = self.latched != 0;
        self.latched = 0;
        had
    }

    pub fn deadline(&self) -> Option<u64> {
        let slow = self
            .cfg
            .slow_keys
            .then(|| self.pending.iter().map(|p| p.1 + self.delay()).min())
            .flatten();
        let hold = self
            .cfg
            .shortcuts
            .then(|| self.right_shift_since.map(|t| t + RIGHT_SHIFT_HOLD_MS))
            .flatten();
        [slow, hold].into_iter().flatten().min()
    }

    pub fn tick(&mut self, now: u64) -> Effects {
        let mut fx = Effects::default();
        if self.cfg.slow_keys {
            let delay = self.delay();
            let (due, waiting): (Vec<_>, Vec<_>) =
                self.pending.iter().partition(|p| p.1 + delay <= now);
            self.pending = waiting;
            for (code, _) in due {
                self.delivering.push(code);
                fx.accept.push(code);
            }
        }
        if self.cfg.shortcuts
            && self.right_shift_since.is_some_and(|t| t + RIGHT_SHIFT_HOLD_MS <= now)
        {
            self.right_shift_since = None;
            self.shortcut(Aid::SlowKeys, &mut fx);
        }
        fx
    }

    fn waits(&self, code: u32) -> bool {
        self.pending.iter().any(|p| p.0 == code)
    }

    fn delay(&self) -> u64 {
        self.cfg.slow_keys_delay as u64
    }

    /// Also true for the release of a dropped press.
    fn bounce(&mut self, k: Key, now: u64) -> bool {
        if !k.pressed {
            let dropped = self.bounced.iter().position(|&c| c == k.code);
            if let Some(i) = dropped {
                self.bounced.remove(i);
            }
            // A release whose press went elsewhere (lock mode, another VT) was no keystroke here.
            let seen = dropped.is_some() || self.down.contains(&k.code);
            if self.cfg.bounce_keys && seen {
                self.last_up = Some((k.code, now));
            }
            return dropped.is_some();
        }
        let delay = u64::from(self.cfg.bounce_keys_delay);
        match self.last_up {
            Some((code, at)) if code == k.code => {
                let bounced = self.cfg.bounce_keys && now < at + delay;
                if bounced && !self.bounced.contains(&k.code) {
                    self.bounced.push(k.code);
                }
                bounced
            }
            _ => {
                self.last_up = None;
                false
            }
        }
    }

    /// Runs before SlowKeys. True when the key made a shortcut (or is the release of the one that
    /// did) and is swallowed, so Num Lock stays as it was and no program types the H.
    fn shortcuts(&mut self, k: Key, now: u64, fx: &mut Effects) -> bool {
        if !k.pressed {
            self.down.retain(|&c| c != k.code);
            self.left_down.retain(|l| l.0 != k.code);
            if k.right_shift {
                self.right_shift_since = None;
            }
            if self.eaten == Some(k.code) {
                self.eaten = None;
                return true;
            }
            return false;
        }
        let alone = self.down.iter().all(|&c| c == k.code);
        if !self.down.contains(&k.code) {
            self.down.push(k.code);
        }
        if let Some(bit) = k.left
            && !self.left_down.iter().any(|l| l.0 == k.code)
        {
            self.left_down.push((k.code, bit));
        }
        if k.num_lock && self.cfg.shortcuts && self.mouse_chord(k.code) {
            self.chord_taken(k.code, now, fx);
            self.shortcut(Aid::MouseKeys, fx);
            return true;
        }
        if k.high_contrast && self.cfg.high_contrast_shortcut {
            self.chord_taken(k.code, now, fx);
            fx.notice = Some(Notice::HighContrast);
            return true;
        }
        self.right_shift_since = (k.right_shift && alone).then_some(now);
        let shift = k.modifier == Some(MOD_SHIFT);
        if !shift || !alone {
            self.shift_run = (0, now);
            return false;
        }
        let (count, last) = self.shift_run;
        let count = if count > 0 && now - last <= SHIFT_GAP_MS { count + 1 } else { 1 };
        self.shift_run = (count, now);
        if count == SHIFT_PRESSES {
            self.shift_run = (0, now);
            self.shortcut(Aid::StickyKeys, fx);
        }
        false
    }

    /// StickyKeys counts the held modifiers as used and drops the latched ones, as for any other
    /// key.
    fn chord_taken(&mut self, code: u32, now: u64, fx: &mut Effects) {
        self.shift_run = (0, now);
        self.eaten = Some(code);
        fx.chord_taken = true;
        if !self.cfg.sticky_keys {
            return;
        }
        if !self.held.is_empty() {
            self.used = true;
        }
        if self.latched != 0 {
            self.latched = 0;
            fx.mods_changed = true;
        }
    }

    /// Left Alt and left Shift are down and nothing else.
    fn mouse_chord(&self, num_lock: u32) -> bool {
        let held = |bit| self.left_down.iter().any(|l| l.1 == bit);
        held(MOD_ALT)
            && held(MOD_SHIFT)
            && self.down.iter().all(|&c| c == num_lock || self.left_down.iter().any(|l| l.0 == c))
    }

    fn shortcut(&mut self, aid: Aid, fx: &mut Effects) {
        if !self.cfg.shortcuts {
            return;
        }
        let on = match aid {
            Aid::StickyKeys => self.cfg.sticky_keys,
            Aid::SlowKeys => self.cfg.slow_keys,
            Aid::MouseKeys => self.cfg.mouse_keys,
        };
        fx.notice = Some(if on {
            self.turn_off(aid, fx);
            Notice::Off(aid)
        } else {
            Notice::Prompt(aid)
        });
    }

    fn turn_off(&mut self, aid: Aid, fx: &mut Effects) {
        match aid {
            Aid::StickyKeys => {
                self.cfg.sticky_keys = false;
                fx.mods_changed |= self.clear_sticky();
            }
            Aid::SlowKeys => {
                self.cfg.slow_keys = false;
                self.delivering.clear();
            }
            // `mousekeys` lets go of its held button once the config says it is off.
            Aid::MouseKeys => self.cfg.mouse_keys = false,
        }
    }

    /// Keeps the settings. True when the latched or locked modifiers changed.
    pub fn reset(&mut self) -> bool {
        let had = self.in_force() != 0;
        let cfg = std::mem::take(&mut self.cfg);
        *self = KeyFilter { cfg, ..Default::default() };
        had
    }

    fn clear_sticky(&mut self) -> bool {
        let had = self.in_force() != 0;
        self.latched = 0;
        self.locked = 0;
        self.using = None;
        self.held.clear();
        self.used = false;
        had
    }

    fn sticky(&mut self, k: Key, fx: &mut Effects) {
        if !self.cfg.sticky_keys {
            return;
        }
        if k.pressed {
            if k.modifier.is_none() {
                fx.latch_over = self.using.take().is_some_and(|u| u.1 != 0);
            }
            if self.held.iter().any(|h| h.0 != k.code) {
                self.used = true;
                if self.cfg.sticky_two_keys_off {
                    self.turn_off(Aid::StickyKeys, fx);
                    fx.notice = Some(Notice::Off(Aid::StickyKeys));
                    return;
                }
            }
            match k.modifier {
                Some(bit) => {
                    if !self.held.iter().any(|h| h.0 == k.code) {
                        self.held.push((k.code, bit));
                    }
                }
                None => {
                    if self.in_force() != 0 {
                        self.using = Some((k.code, self.latched));
                    }
                    fx.mods_changed = self.button();
                }
            }
            return;
        }
        if let Some((_, latched)) = self.using.take_if(|u| u.0 == k.code) {
            fx.mods_changed = latched != 0;
        }
        let Some(i) = self.held.iter().position(|h| h.0 == k.code) else {
            return;
        };
        let (_, bit) = self.held.remove(i);
        if !self.used {
            if self.locked & bit != 0 {
                self.locked &= !bit;
            } else if self.latched & bit != 0 {
                self.latched &= !bit;
                if self.cfg.sticky_lock {
                    self.locked |= bit;
                }
            } else {
                self.latched |= bit;
            }
            fx.mods_changed = true;
        }
        if self.held.is_empty() {
            self.used = false;
        }
    }
}

/// `applied` holds the xkb latched bits last put on the seat keyboard for the filter.
#[derive(Debug, Default)]
pub struct KeyAids {
    pub filter: KeyFilter,
    timer: Option<RegistrationToken>,
    applied: u32,
    /// Keys of modifiers that an X11 window was told are down ([`State::press_latched`]).
    told: Vec<u32>,
    /// The modifiers changed on a key still being routed; `aids_after_key` hands them over once it
    /// has been.
    resync: bool,
    /// Asked by `aids_after_key`, so the key that made the shortcut does not land in the prompt.
    prompt: Option<Notice>,
    /// Where each key SlowKeys holds came from; its accepted press comes back under that source.
    held_from: Vec<(u32, InputSource, Option<AppSession>)>,
    /// A modifier key that went down as a layout switch (a `grp:` option), and the layout before
    /// it, which a shortcut taken while it is down puts back.
    switched: Option<(u32, u32)>,
}

impl State {
    fn aids_now(&self) -> u64 {
        Duration::from(self.clock.now()).as_millis() as u64
    }

    /// Also runs as the session starts.
    pub fn aids_configured(&mut self) {
        let cfg = self.config.accessibility.clone();
        let aids = &mut self.key_input.aids;
        let changed = *aids.filter.config() != cfg;
        aids.filter.configure(&cfg);
        self.sync_aids();
        self.arm_aids();
        if changed {
            self.redraw_taskbars();
        }
    }

    /// `k` is the key decoded. False means it is swallowed: the keyboard's xkb state must skip it
    /// too. After true, decode it again, route it, then call `aids_after_key`.
    pub fn aids_key(&mut self, code: u32, k: &KeyPress) -> bool {
        let modifier = k.syms.iter().find_map(|&s| modifier_key(s));
        // StickyKeys still sees the layout switch, so only the shortcuts read its first level.
        let first_level = (modifier.is_none() && switches_group(&k.syms))
            .then(|| self.first_level_modifier(code))
            .flatten();
        if k.pressed && first_level.is_some() {
            self.key_input.aids.switched = Some((code, self.active_layout()));
        }
        if !k.pressed && self.key_input.aids.switched.is_some_and(|s| s.0 == code) {
            self.key_input.aids.switched = None;
        }
        let key = Key {
            code,
            modifier: modifier.map(|m| m.1),
            right_shift: k.syms.contains(&KEY_Shift_R),
            left: modifier
                .or(first_level)
                .filter(|m| m.0 == KEY_Shift_L || m.0 == KEY_Alt_L)
                .map(|m| m.1),
            num_lock: k.syms.contains(&KEY_Num_Lock),
            high_contrast: k.mods == MOD_LOGO | MOD_ALT
                && (k.lower.contains(&KEY_h) || k.place == Some(KEY_h))
                && !self.key_input.inhibit.active()
                && !self.inputproto.gated(),
            pressed: k.pressed,
        };
        let now = self.aids_now();
        let aids = &mut self.key_input.aids;
        let waited = aids.filter.waits(code);
        let (verdict, fx) = aids.filter.key(key, now);
        if aids.filter.waits(code) != waited {
            aids.held_from.retain(|h| h.0 != code);
            if !waited {
                let from = (code, self.inputproto.source, self.inputproto.session);
                aids.held_from.push(from);
            }
        }
        self.key_input.aids.resync |= fx.mods_changed;
        if fx.latch_over {
            self.sync_aids();
        }
        if fx.chord_taken {
            self.key_input.chord.spoil();
            if let Some((_, layout)) = self.key_input.aids.switched.take()
                && layout != self.active_layout()
            {
                self.set_layout(layout);
                self.hide_layout_osd();
            }
        }
        self.aids_effects(fx);
        self.arm_aids();
        if verdict == Verdict::Swallow {
            // Nothing is routed.
            self.aids_after_key();
            return false;
        }
        true
    }

    pub fn aids_after_key(&mut self) {
        if std::mem::take(&mut self.key_input.aids.resync) {
            self.sync_aids();
            self.redraw_taskbars();
        }
        if let Some(prompt) = self.key_input.aids.prompt.take()
            && !self.console_locked()
        {
            let settings = !self.env.refuses_programs;
            let dialog = match prompt {
                Notice::Prompt(aid) => crate::dialog::Dialog::key_aid_prompt(aid, settings),
                Notice::HighContrast => crate::dialog::Dialog::high_contrast_prompt(
                    !crate::highcontrast::is_on(&self.config),
                    settings,
                ),
                Notice::Off(_) => return,
            };
            self.open_dialog(dialog);
        }
    }

    /// For a key the held ones made a layout switch: with a `grp:` option the second of left Alt
    /// and left Shift is one.
    pub(crate) fn first_level_modifier(&mut self, code: u32) -> Option<(u32, u32)> {
        self.with_xkb(|state, keymap| {
            let code = Keycode::new(code);
            let layout = state.key_get_layout(code);
            let syms = keymap.key_get_syms_by_level(code, layout, 0);
            syms.iter().find_map(|s| modifier_key(s.raw()))
        })
    }

    /// For lock mode, the session leaving the seat and the start of the lock screen.
    pub fn aids_reset(&mut self) {
        let aids = &mut self.key_input.aids;
        aids.held_from.clear();
        aids.switched = None;
        if aids.filter.reset() {
            self.sync_aids();
            self.redraw_taskbars();
        }
        self.arm_aids();
    }

    pub fn aids_button(&mut self) {
        if self.key_input.aids.filter.button() {
            self.sync_aids();
            self.redraw_taskbars();
        }
    }

    /// Keeps what xkb latched itself.
    pub fn sync_aids(&mut self) {
        self.let_go_latched();
        let bits = self.key_input.aids.filter.in_force();
        let (mut mask, indexes) = self.xkb_mask();
        let want = xkb_mask(&indexes, bits);
        let latched = (mask.latched & !self.key_input.aids.applied) | want;
        self.key_input.aids.applied = want;
        if latched != mask.latched {
            mask.latched = latched;
            self.set_xkb_mask(mask);
            self.ime_grab_modifiers();
        }
    }

    /// Key `code` that Reprise takes for itself uses the latched modifiers at its press alone.
    pub(crate) fn latch_taken(&mut self, code: u32) {
        let aids = &mut self.key_input.aids;
        aids.resync |= aids.filter.using.take_if(|u| u.0 == code).is_some_and(|u| u.1 != 0);
    }

    /// Key `code`, a screen reader's own, leaves the latched modifiers to the key pressed with it.
    pub(crate) fn latch_passed_on(&mut self, code: u32) {
        let filter = &mut self.key_input.aids.filter;
        filter.latched |= filter.using.take_if(|u| u.0 == code).map_or(0, |u| u.1);
    }

    /// Before a press that goes to an X11 window, where Wine counts the modifier keys alone: those
    /// of the latched modifiers go down until [`Self::let_go_latched`].
    pub(crate) fn press_latched(&mut self) {
        let told = std::mem::take(&mut self.key_input.aids.told);
        self.tell_client_keys(&told, KeyState::Released);
        let x11 = self.client_hearing_keys().is_some_and(|s| self.is_x11(&s));
        if self.key_input.aids.applied == 0 || !x11 {
            return;
        }
        let (mask, indexes) = self.xkb_mask();
        // A key that the person holds is down already.
        let on = self.key_input.aids.applied & !mask.depressed;
        let latched = |bit: &u32| xkb_mask(&indexes, *bit) & on != 0;
        let mods = [MOD_CTRL, MOD_ALT, MOD_SHIFT, MOD_LOGO].into_iter().filter(latched).sum();
        let keys = self.modifier_keys(mods).into_iter().map(|c| evdev_key(c).raw());
        let keys: Vec<u32> = keys.collect();
        self.tell_client_keys(&keys, KeyState::Pressed);
        self.key_input.aids.told = keys;
    }

    /// After the press; those that a held key uses go up after it.
    pub(crate) fn let_go_latched(&mut self) {
        if self.key_input.aids.filter.using.is_none() {
            let told = std::mem::take(&mut self.key_input.aids.told);
            self.tell_client_keys(&told, KeyState::Released);
        }
    }

    fn arm_aids(&mut self) {
        if let Some(t) = self.key_input.aids.timer.take() {
            self.handle.remove(t);
        }
        let Some(deadline) = self.key_input.aids.filter.deadline() else {
            return;
        };
        let ms = deadline.saturating_sub(self.aids_now()).max(1);
        self.key_input.aids.timer =
            Some(crate::timers::once(&self.handle, Duration::from_millis(ms), |state| {
                state.key_input.aids.timer = None;
                let now = state.aids_now();
                let fx = state.key_input.aids.filter.tick(now);
                state.key_input.aids.resync |= fx.mods_changed;
                state.aids_effects(fx);
                state.aids_after_key();
                state.arm_aids();
            }));
    }

    fn aids_effects(&mut self, fx: Effects) {
        for code in fx.accept {
            // The aids' timer runs as Other; a press it lets through counts as where it came
            // from, else as an unknown app's.
            let held = self.key_input.aids.held_from.iter().find(|h| h.0 == code);
            let (source, session) = held.map_or((InputSource::App, None), |h| (h.1, h.2));
            let source = match source {
                InputSource::Other => InputSource::Physical,
                s => s,
            };
            // Its release comes from the keyboard as usual.
            self.with_session(source, session, |s| {
                s.handle_key(Keycode::new(code), true, InputTime::now())
            });
        }
        match fx.notice {
            Some(n @ (Notice::Prompt(_) | Notice::HighContrast)) => {
                self.key_input.aids.prompt = Some(n)
            }
            Some(Notice::Off(aid)) => {
                self.store_aid(aid, false);
                self.mousekeys_configured();
                self.aid_switched(aid, false);
            }
            None => {}
        }
    }

    /// A click opens its settings where programs may start.
    pub fn aid_switched(&mut self, aid: Aid, on: bool) {
        let settings = !self.env.refuses_programs;
        let shortcuts = self.config.accessibility.shortcuts;
        let num_lock = crate::mousekeys::num_lock(self);
        let paused = aid == Aid::MouseKeys && self.key_input.mouse_keys.model.paused(num_lock);
        let (summary, body) = switched_notice(aid, on, paused, shortcuts, settings);
        if settings {
            let argv = aid.settings_argv().iter().map(Into::into).collect();
            crate::notifyview::notice_opening(
                self,
                crate::notifyview::Own::Accessibility,
                &summary,
                &body,
                argv,
            );
        } else {
            crate::notifyview::notice(self, crate::notifyview::Own::Accessibility, &summary, &body);
        }
    }

    /// Live at once, and in config.toml.
    pub fn set_aid(&mut self, aid: Aid, on: bool) {
        self.store_aid(aid, on);
        self.aids_configured();
        self.mousekeys_configured();
    }

    fn store_aid(&mut self, aid: Aid, on: bool) {
        let a = &mut self.config.accessibility;
        match aid {
            Aid::StickyKeys => a.sticky_keys = on,
            Aid::SlowKeys => a.slow_keys = on,
            Aid::MouseKeys => a.mouse_keys = on,
        }
        let key = repriseconf::key("accessibility", aid.key());
        crate::configwrite::save_flag(&self.config_path, key, on);
        self.redraw_taskbars();
    }
}

/// Whether a key with `syms` is a layout switch of xkb's own (a `grp:` option).
pub fn switches_group(syms: &[u32]) -> bool {
    syms.iter().any(|s| (KEY_ISO_Next_Group..=KEY_ISO_Last_Group_Lock).contains(s))
}

pub(crate) fn xkb_mask(indexes: &[u32], bits: u32) -> u32 {
    indexes
        .iter()
        .enumerate()
        .filter(|&(i, &idx)| bits & (1 << i) != 0 && idx < 32)
        .fold(0, |m, (_, &idx)| m | 1 << idx)
}

pub fn shown(aids: &KeyAids) -> bool {
    aids.filter.config().sticky_keys
}

pub fn tip(aids: &KeyAids) -> String {
    let f = &aids.filter;
    let names = |bits: u32| {
        MODIFIERS
            .iter()
            .filter(|(b, _)| bits & b != 0)
            .map(|(_, n)| shown_chord(n))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut tip = tr!("misc-sticky-tip");
    if f.latched() != 0 {
        tip += "\n";
        tip += &tr!("misc-sticky-tip-held", keys = names(f.latched()));
    }
    if f.locked() != 0 {
        tip += "\n";
        tip += &tr!("misc-sticky-tip-locked", keys = names(f.locked()));
    }
    tip
}

pub fn delay_shown(aids: &KeyAids) -> bool {
    let c = aids.filter.config();
    c.slow_keys || c.bounce_keys
}

pub fn delay_tip(aids: &KeyAids) -> String {
    let c = aids.filter.config();
    // Whole tenths, cut as the Text and Keys page cuts them.
    let seconds = |ms: u32| f64::from(ms / 100) / 10.0;
    let mut lines = Vec::new();
    if c.slow_keys {
        lines.push(tr!("misc-delay-tip-slow", s = seconds(c.slow_keys_delay)));
    }
    if c.bounce_keys {
        lines.push(tr!("misc-delay-tip-bounce", s = seconds(c.bounce_keys_delay)));
    }
    if c.slow_keys && c.shortcuts {
        let keys = Aid::SlowKeys.shortcut_keys();
        lines.push(tr!("misc-delay-tip-slow-off", keys = keys));
    }
    lines.join("\n")
}

pub fn delay_settings_argv(aids: &KeyAids) -> [&'static str; 5] {
    let mut argv = Aid::SlowKeys.settings_argv();
    if !aids.filter.config().slow_keys {
        argv[4] = "bounce_keys";
    }
    argv
}

const MODIFIERS: [(u32, &str); 4] =
    [(MOD_SHIFT, "Shift"), (MOD_CTRL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_LOGO, "Super")];

#[cfg(test)]
mod tests {
    use super::*;

    const LSHIFT: u32 = 50;
    const RSHIFT: u32 = 62;
    const CTRL: u32 = 37;
    const ALT: u32 = 64;
    const SUPER: u32 = 133;
    const A: u32 = 38;
    const B: u32 = 56;
    const NUMLOCK: u32 = 77;
    const H: u32 = 43;
    const EV_LEFTSHIFT: u32 = 42;
    const EV_S: u32 = 31;

    fn key(code: u32, pressed: bool) -> Key {
        let modifier = match code {
            LSHIFT | RSHIFT => Some(MOD_SHIFT),
            CTRL => Some(MOD_CTRL),
            ALT => Some(MOD_ALT),
            SUPER => Some(MOD_LOGO),
            _ => None,
        };
        Key {
            code,
            modifier,
            right_shift: code == RSHIFT,
            left: modifier.filter(|_| code == LSHIFT || code == ALT),
            num_lock: code == NUMLOCK,
            high_contrast: false,
            pressed,
        }
    }

    fn sticky() -> KeyFilter {
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig { sticky_keys: true, ..Default::default() });
        f
    }

    fn slow(delay: u32) -> KeyFilter {
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig {
            slow_keys: true,
            slow_keys_delay: delay,
            ..Default::default()
        });
        f
    }

    fn tap(f: &mut KeyFilter, code: u32, t: u64) -> Option<Notice> {
        let a = f.key(key(code, true), t).1.notice;
        let b = f.key(key(code, false), t + 50).1.notice;
        a.or(b)
    }

    #[test]
    fn a_modifier_tap_latches_it_for_the_next_key_only() {
        let mut f = sticky();
        let (v, fx) = f.key(key(LSHIFT, true), 0);
        assert_eq!((v, fx.mods_changed), (Verdict::Pass, false));
        let fx = f.key(key(LSHIFT, false), 50).1;
        assert!(fx.mods_changed);
        assert_eq!(f.latched(), MOD_SHIFT);
        let (v, fx) = f.key(key(A, true), 100);
        assert_eq!(v, Verdict::Pass);
        assert!(fx.mods_changed);
        assert_eq!((f.latched(), f.in_force()), (0, MOD_SHIFT));
        assert!(f.key(key(A, false), 150).1.mods_changed);
        assert_eq!(f.in_force(), 0, "b is plain");
    }

    #[test]
    fn a_second_tap_locks_and_a_third_unlocks() {
        let mut f = sticky();
        tap(&mut f, SUPER, 0);
        tap(&mut f, SUPER, 100);
        assert_eq!((f.latched(), f.locked()), (0, MOD_LOGO));
        f.key(key(A, true), 200);
        f.key(key(A, false), 250);
        assert_eq!(f.locked(), MOD_LOGO);
        tap(&mut f, SUPER, 300);
        assert_eq!((f.latched(), f.locked()), (0, 0));
    }

    #[test]
    fn without_the_lock_a_second_tap_lets_go() {
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig {
            sticky_keys: true,
            sticky_lock: false,
            ..Default::default()
        });
        tap(&mut f, ALT, 0);
        tap(&mut f, ALT, 100);
        assert_eq!((f.latched(), f.locked()), (0, 0));
    }

    #[test]
    fn two_keys_at_once_turn_sticky_keys_off() {
        let mut f = sticky();
        tap(&mut f, CTRL, 0);
        f.key(key(LSHIFT, true), 100);
        let (v, fx) = f.key(key(A, true), 150);
        assert_eq!(v, Verdict::Pass, "the key itself still goes through");
        assert_eq!(fx.notice, Some(Notice::Off(Aid::StickyKeys)));
        assert!(fx.mods_changed, "the Ctrl latch is dropped");
        assert!(!f.config().sticky_keys);
        assert_eq!(f.latched(), 0);
        f.key(key(A, false), 200);
        f.key(key(LSHIFT, false), 250);
        assert_eq!(f.latched(), 0, "letting go of Shift latches nothing now");
    }

    #[test]
    fn a_chord_latches_nothing_when_two_keys_are_allowed() {
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig {
            sticky_keys: true,
            sticky_two_keys_off: false,
            ..Default::default()
        });
        f.key(key(CTRL, true), 0);
        let fx = f.key(key(A, true), 50).1;
        assert_eq!(fx.notice, None);
        f.key(key(A, false), 100);
        f.key(key(CTRL, false), 150);
        assert_eq!(f.latched(), 0, "Ctrl was used with a");
        assert!(f.config().sticky_keys);
    }

    #[test]
    fn a_pointer_button_takes_the_latch() {
        let mut f = sticky();
        tap(&mut f, CTRL, 0);
        tap(&mut f, SUPER, 100);
        tap(&mut f, SUPER, 200);
        assert!(f.button());
        assert_eq!((f.latched(), f.locked()), (0, MOD_LOGO));
        assert!(!f.button(), "nothing left to take");
    }

    #[test]
    fn turning_sticky_keys_off_drops_every_latch_and_lock() {
        let mut f = sticky();
        tap(&mut f, CTRL, 0);
        tap(&mut f, ALT, 100);
        tap(&mut f, ALT, 200);
        f.key(key(A, true), 250);
        tap(&mut f, LSHIFT, 260);
        assert!(f.configure(&AccessibilityConfig::default()));
        assert_eq!(f.in_force(), 0);
        tap(&mut f, CTRL, 300);
        assert_eq!(f.latched(), 0);
    }

    #[test]
    fn slow_keys_drops_a_short_tap_and_accepts_a_held_key() {
        let mut f = slow(500);
        assert_eq!(f.key(key(A, true), 0).0, Verdict::Swallow);
        assert_eq!(f.deadline(), Some(500));
        assert_eq!(f.key(key(A, false), 300).0, Verdict::Swallow);
        assert_eq!(f.deadline(), None);
        assert!(f.tick(600).accept.is_empty());

        assert_eq!(f.key(key(B, true), 1000).0, Verdict::Swallow);
        assert!(f.tick(1499).accept.is_empty());
        assert_eq!(f.tick(1500).accept, vec![B]);
        assert_eq!(f.key(key(B, true), 1500).0, Verdict::Pass);
        assert_eq!(f.key(key(B, false), 1800).0, Verdict::Pass);
    }

    #[test]
    fn slow_keys_then_sticky_keys_latch_an_accepted_modifier() {
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig {
            sticky_keys: true,
            slow_keys: true,
            slow_keys_delay: 300,
            ..Default::default()
        });
        f.key(key(CTRL, true), 0);
        assert_eq!(f.tick(300).accept, vec![CTRL]);
        f.key(key(CTRL, true), 300);
        assert_eq!(f.key(key(CTRL, false), 400).0, Verdict::Pass);
        assert_eq!(f.latched(), MOD_CTRL);
        f.key(key(LSHIFT, true), 500);
        f.key(key(LSHIFT, false), 600);
        assert_eq!(f.latched(), MOD_CTRL);
    }

    #[test]
    fn a_release_of_a_held_back_press_is_swallowed_after_slow_keys_goes_off() {
        let mut f = slow(1000);
        f.key(key(A, true), 0);
        f.configure(&AccessibilityConfig::default());
        assert_eq!(f.deadline(), None);
        assert_eq!(f.key(key(A, false), 100).0, Verdict::Swallow);
        assert_eq!(f.key(key(A, true), 200).0, Verdict::Pass);
    }

    fn bounce(delay: u32) -> KeyFilter {
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig {
            bounce_keys: true,
            bounce_keys_delay: delay,
            ..Default::default()
        });
        f
    }

    #[test]
    fn bounce_keys_drops_the_same_key_again_within_the_delay_with_its_release() {
        let mut f = bounce(500);
        assert_eq!(f.key(key(A, true), 0).0, Verdict::Pass);
        assert_eq!(f.key(key(A, false), 100).0, Verdict::Pass);
        assert_eq!(f.key(key(A, true), 300).0, Verdict::Swallow, "a bounce");
        assert_eq!(f.key(key(A, false), 350).0, Verdict::Swallow);
        assert_eq!(
            f.key(key(A, true), 700).0,
            Verdict::Swallow,
            "the dropped release restarts the delay"
        );
        f.key(key(A, false), 750);
        assert_eq!(f.key(key(A, true), 1250).0, Verdict::Pass, "the delay ran out");
    }

    #[test]
    fn bounce_keys_ignores_a_release_whose_press_it_never_saw() {
        let mut f = bounce(500);
        assert_eq!(f.key(key(A, false), 0).0, Verdict::Pass);
        assert_eq!(f.key(key(A, true), 100).0, Verdict::Pass);
    }

    #[test]
    fn a_reset_forgets_waiting_keys_and_the_latch_but_not_the_settings() {
        let mut f = KeyFilter::default();
        let cfg = AccessibilityConfig {
            sticky_keys: true,
            slow_keys: true,
            slow_keys_delay: 300,
            bounce_keys: true,
            bounce_keys_delay: 500,
            ..Default::default()
        };
        f.configure(&cfg);
        f.key(key(CTRL, true), 0);
        f.tick(300);
        f.key(key(CTRL, true), 300);
        f.key(key(CTRL, false), 400);
        f.key(key(A, true), 1000);
        assert_eq!(f.latched(), MOD_CTRL);
        assert_eq!(f.deadline(), Some(1300), "a waits");
        assert!(f.reset());
        assert_eq!((f.latched(), f.deadline()), (0, None));
        assert_eq!(f.config(), &cfg);
        assert_eq!(f.key(key(A, true), 1100).0, Verdict::Swallow, "a waits anew");
        assert_eq!(f.tick(1400).accept, [A]);
    }

    #[test]
    fn bounce_keys_lets_a_key_through_after_another_key() {
        let mut f = bounce(500);
        tap(&mut f, A, 0);
        assert_eq!(f.key(key(B, true), 100).0, Verdict::Pass);
        assert_eq!(f.key(key(A, true), 120).0, Verdict::Pass, "b was pressed between");
        f.key(key(A, false), 150);
        f.key(key(B, false), 160);
        assert_eq!(f.key(key(A, true), 200).0, Verdict::Pass, "b went up last");
    }

    #[test]
    fn a_bounced_key_reaches_neither_sticky_keys_nor_the_shift_shortcut() {
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig {
            sticky_keys: true,
            bounce_keys: true,
            bounce_keys_delay: 500,
            ..Default::default()
        });
        tap(&mut f, CTRL, 0);
        assert_eq!(f.latched(), MOD_CTRL);
        tap(&mut f, CTRL, 200);
        assert_eq!((f.latched(), f.locked()), (MOD_CTRL, 0), "the second tap bounced");
        let notices: Vec<_> = (0..5).filter_map(|i| tap(&mut f, LSHIFT, 1000 + i * 100)).collect();
        assert!(notices.is_empty(), "four of the five bounced");
    }

    #[test]
    fn turning_bounce_keys_off_lets_the_next_press_through_and_swallows_a_dropped_release() {
        let mut f = bounce(500);
        tap(&mut f, A, 0);
        assert_eq!(f.key(key(A, true), 100).0, Verdict::Swallow);
        f.configure(&AccessibilityConfig::default());
        assert_eq!(f.key(key(A, false), 150).0, Verdict::Swallow);
        assert_eq!(f.key(key(A, true), 200).0, Verdict::Pass);
    }

    #[test]
    fn five_shift_presses_offer_sticky_keys_and_turn_it_off_when_on() {
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig::default());
        for i in 0..4 {
            assert_eq!(tap(&mut f, LSHIFT, i * 200), None);
        }
        assert_eq!(tap(&mut f, RSHIFT, 800), Some(Notice::Prompt(Aid::StickyKeys)));
        let mut f = sticky();
        let notices: Vec<_> = (0..5).filter_map(|i| tap(&mut f, LSHIFT, i * 200)).collect();
        assert_eq!(notices, vec![Notice::Off(Aid::StickyKeys)]);
        assert!(!f.config().sticky_keys);
        assert_eq!((f.latched(), f.locked()), (0, 0));
    }

    #[test]
    fn the_shift_run_breaks_on_another_key_a_held_key_or_a_pause() {
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig::default());
        let run = |f: &mut KeyFilter, start: u64| {
            (0..4).filter_map(|i| tap(f, LSHIFT, start + i * 200)).collect::<Vec<_>>()
        };
        assert!(run(&mut f, 0).is_empty());
        tap(&mut f, A, 700);
        assert!(run(&mut f, 800).is_empty(), "a restarted the count");
        assert_eq!(tap(&mut f, LSHIFT, 2500), None, "over a second since");
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig::default());
        f.key(key(A, true), 0);
        assert!((0..5).all(|i| tap(&mut f, LSHIFT, 10 + i * 100).is_none()));
    }

    #[test]
    fn right_shift_held_eight_seconds_offers_slow_keys() {
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig::default());
        f.key(key(RSHIFT, true), 1000);
        assert_eq!(f.deadline(), Some(9000));
        assert_eq!(f.tick(8999).notice, None);
        assert_eq!(f.tick(9000).notice, Some(Notice::Prompt(Aid::SlowKeys)));
        assert_eq!(f.deadline(), None, "once per hold");
        f.key(key(RSHIFT, false), 9500);
        f.key(key(RSHIFT, true), 10_000);
        f.key(key(RSHIFT, false), 12_000);
        assert_eq!(f.deadline(), None);
        f.key(key(A, true), 13_000);
        f.key(key(RSHIFT, true), 13_100);
        assert_eq!(f.deadline(), None);
    }

    #[test]
    fn the_hold_turns_slow_keys_off_when_on() {
        let mut f = slow(300);
        f.key(key(RSHIFT, true), 0);
        assert_eq!(f.deadline(), Some(300), "the acceptance comes first");
        assert_eq!(f.tick(300).accept, vec![RSHIFT]);
        f.key(key(RSHIFT, true), 300);
        assert_eq!(f.tick(8000).notice, Some(Notice::Off(Aid::SlowKeys)));
        assert!(!f.config().slow_keys);
        assert_eq!(f.key(key(RSHIFT, false), 8100).0, Verdict::Pass);
    }

    #[test]
    fn the_xkb_mask_follows_the_keymaps_indexes() {
        // Shift, Caps, Ctrl, Alt, Num, Mod3, Super, Mod5 as xkb numbers them.
        let idx = [0, 1, 2, 3, 4, 5, 6, 7];
        assert_eq!(xkb_mask(&idx, MOD_SHIFT | MOD_LOGO), 1 | 1 << 6);
        let odd = [0, 1, 2, 5, 4, 5, 3, u32::MAX];
        assert_eq!(xkb_mask(&odd, MOD_ALT | MOD_LOGO), 1 << 5 | 1 << 3);
        assert_eq!(xkb_mask(&odd, MOD_MOD5), 0, "no index, no bit");
    }

    #[test]
    fn the_tip_names_what_is_held_and_locked() {
        let mut aids = KeyAids::default();
        aids.filter.configure(&AccessibilityConfig { sticky_keys: true, ..Default::default() });
        assert_eq!(tip(&aids), "StickyKeys");
        tap(&mut aids.filter, CTRL, 0);
        tap(&mut aids.filter, LSHIFT, 100);
        tap(&mut aids.filter, SUPER, 200);
        tap(&mut aids.filter, SUPER, 300);
        assert_eq!(tip(&aids), "StickyKeys\nHeld for the next key: Shift, Ctrl\nLocked: Super");
    }

    #[test]
    fn the_delay_tip_names_each_aid_on_its_delay_and_the_slow_keys_shortcut() {
        let mut aids = KeyAids::default();
        let mut set = |slow_keys, slow_keys_delay, bounce_keys, shortcuts| {
            aids.filter.configure(&AccessibilityConfig {
                slow_keys,
                slow_keys_delay,
                bounce_keys,
                bounce_keys_delay: 1500,
                shortcuts,
                ..Default::default()
            });
            (delay_shown(&aids), delay_tip(&aids))
        };
        let slow = "SlowKeys: keys must be held down for 0.3 seconds";
        let bounce = "BounceKeys: a key pressed again within 1.5 seconds is ignored";
        let off = "Holding the right Shift key for eight seconds turns SlowKeys off.";
        assert_eq!(set(true, 300, false, true), (true, format!("{slow}\n{off}")));
        assert_eq!(set(false, 300, true, true), (true, bounce.to_string()));
        assert_eq!(set(true, 300, true, true), (true, format!("{slow}\n{bounce}\n{off}")));
        assert_eq!(
            set(true, 300, true, false),
            (true, format!("{slow}\n{bounce}")),
            "no shortcut named while the shortcuts are off"
        );
        assert_eq!(
            set(true, 250, false, false),
            (true, slow.replace("0.3", "0.2")),
            "a hand-edited 250 ms as Settings shows it"
        );
        assert!(!set(false, 300, false, true).0);
    }

    #[test]
    fn the_delay_cell_opens_settings_on_the_check_box_of_the_aid_that_is_on() {
        let mut aids = KeyAids::default();
        let mut focus = |slow_keys, bounce_keys| {
            aids.filter.configure(&AccessibilityConfig {
                slow_keys,
                bounce_keys,
                ..Default::default()
            });
            delay_settings_argv(&aids)
        };
        assert_eq!(focus(true, true), Aid::SlowKeys.settings_argv());
        assert_eq!(focus(false, true)[2..], ["text-and-keys", "--focus", "bounce_keys"]);
    }

    #[test]
    fn shortcuts_off_keeps_both_quiet() {
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig { shortcuts: false, ..Default::default() });
        assert!((0..5).all(|i| tap(&mut f, LSHIFT, i * 100).is_none()));
        f.key(key(RSHIFT, true), 1000);
        assert_eq!(f.deadline(), None);
        assert_eq!(f.tick(20_000).notice, None);
        f.key(key(ALT, true), 2000);
        f.key(key(LSHIFT, true), 2010);
        let (v, fx) = f.key(key(NUMLOCK, true), 2020);
        assert_eq!((v, fx.notice), (Verdict::Pass, None));
    }

    #[test]
    fn left_alt_left_shift_num_lock_offers_mouse_keys_and_turns_it_off_when_on() {
        let mut f = KeyFilter::default();
        f.key(key(ALT, true), 0);
        f.key(key(LSHIFT, true), 10);
        let (v, fx) = f.key(key(NUMLOCK, true), 20);
        assert_eq!(v, Verdict::Swallow);
        assert_eq!(fx.notice, Some(Notice::Prompt(Aid::MouseKeys)));
        assert_eq!(f.key(key(NUMLOCK, false), 60).0, Verdict::Swallow);
        f.key(key(LSHIFT, false), 70);
        f.key(key(ALT, false), 80);
        assert_eq!(f.key(key(NUMLOCK, true), 200), (Verdict::Pass, Effects::default()));
        f.key(key(NUMLOCK, false), 250);
        f.key(key(ALT, true), 300);
        f.key(key(RSHIFT, true), 310);
        assert_eq!(f.key(key(NUMLOCK, true), 320).1.notice, None);
        f.key(key(NUMLOCK, false), 330);
        f.key(key(RSHIFT, false), 340);
        f.key(key(LSHIFT, true), 350);
        f.key(key(A, true), 360);
        assert_eq!(f.key(key(NUMLOCK, true), 370).1.notice, None);
        for c in [NUMLOCK, A, LSHIFT, ALT] {
            f.key(key(c, false), 400);
        }

        f.configure(&AccessibilityConfig { mouse_keys: true, ..Default::default() });
        f.key(key(LSHIFT, true), 1000);
        f.key(key(ALT, true), 1010);
        let fx = f.key(key(NUMLOCK, true), 1020).1;
        assert_eq!(fx.notice, Some(Notice::Off(Aid::MouseKeys)));
        assert!(!f.config().mouse_keys);
    }

    #[test]
    fn the_high_contrast_shortcut_asks_while_its_box_is_ticked() {
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig { shortcuts: false, ..Default::default() });
        let chord = |pressed| Key { high_contrast: pressed, ..key(H, pressed) };
        f.key(key(SUPER, true), 0);
        f.key(key(ALT, true), 10);
        let (v, fx) = f.key(chord(true), 20);
        assert_eq!(v, Verdict::Swallow, "no program types the H");
        assert_eq!(fx.notice, Some(Notice::HighContrast));
        assert_eq!(f.key(chord(false), 60).0, Verdict::Swallow);
        f.key(key(ALT, false), 70);
        f.key(key(SUPER, false), 80);

        f.configure(&AccessibilityConfig { high_contrast_shortcut: false, ..Default::default() });
        f.key(key(SUPER, true), 1000);
        f.key(key(ALT, true), 1010);
        let (v, fx) = f.key(chord(true), 1020);
        assert_eq!((v, fx.notice), (Verdict::Pass, None));
    }

    #[test]
    fn the_high_contrast_shortcut_leaves_no_sticky_modifier_behind() {
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig {
            sticky_keys: true,
            sticky_two_keys_off: false,
            ..Default::default()
        });
        let chord = |pressed| Key { high_contrast: pressed, ..key(H, pressed) };
        f.key(key(SUPER, true), 0);
        f.key(key(ALT, true), 10);
        assert_eq!(f.key(chord(true), 20).1.notice, Some(Notice::HighContrast));
        f.key(chord(false), 60);
        f.key(key(ALT, false), 70);
        f.key(key(SUPER, false), 80);
        assert_eq!((f.latched(), f.locked()), (0, 0), "held for the chord");

        tap(&mut f, SUPER, 1000);
        tap(&mut f, ALT, 1100);
        assert_eq!(f.latched(), MOD_LOGO | MOD_ALT);
        let (v, fx) = f.key(chord(true), 1200);
        assert_eq!((v, fx.notice), (Verdict::Swallow, Some(Notice::HighContrast)));
        assert!(fx.mods_changed);
        assert_eq!(f.latched(), 0, "the chord takes the latches");
        f.key(chord(false), 1250);
        assert_eq!((f.latched(), f.locked()), (0, 0));
    }

    #[test]
    fn the_mouse_keys_shortcut_leaves_no_sticky_modifier_behind() {
        let mut f = KeyFilter::default();
        f.configure(&AccessibilityConfig {
            sticky_keys: true,
            sticky_two_keys_off: false,
            ..Default::default()
        });
        f.key(key(ALT, true), 0);
        f.key(key(LSHIFT, true), 10);
        let fx = f.key(key(NUMLOCK, true), 20).1;
        assert_eq!(fx.notice, Some(Notice::Prompt(Aid::MouseKeys)));
        f.key(key(NUMLOCK, false), 60);
        f.key(key(LSHIFT, false), 70);
        f.key(key(ALT, false), 80);
        assert_eq!((f.latched(), f.locked()), (0, 0), "held for the chord");

        tap(&mut f, CTRL, 1000);
        assert_eq!(f.latched(), MOD_CTRL);
        f.key(key(ALT, true), 1100);
        f.key(key(LSHIFT, true), 1110);
        let (v, fx) = f.key(key(NUMLOCK, true), 1120);
        assert_eq!((v, fx.notice), (Verdict::Swallow, Some(Notice::Prompt(Aid::MouseKeys))));
        assert_eq!(f.latched(), 0, "the chord takes the latch");
        f.key(key(NUMLOCK, false), 1160);
        f.key(key(LSHIFT, false), 1170);
        f.key(key(ALT, false), 1180);
        assert_eq!((f.latched(), f.locked()), (0, 0));
    }

    #[test]
    fn a_sticky_shift_latches_on_the_layout_in_force() {
        let (mut h, mut c) = crate::harness::Harness::on_second_layout();
        h.state.config.accessibility.sticky_keys = true;
        h.state.aids_configured();
        let (_, index) = h.state.xkb_mask();
        h.tap_key(42);
        assert_eq!(h.state.xkb_mask().0.latched, 1 << index[0], "Shift latched");
        assert_eq!(h.layout_heard(&mut c), (1, 1, 1), "de, and the client hears it");
    }

    const EV_LEFTALT: u32 = 56;
    const EV_NUMLOCK: u32 = 69;

    fn two_layouts(options: &str) -> crate::harness::Harness {
        let mut h = crate::harness::Harness::with_toml(&format!(
            "[keyboard]\nlayout = \"us,de\"\noptions = \"{options}\"\n"
        ));
        h.state.apply_keyboard();
        h.output("TEST-1", 1024, 768);
        h
    }

    fn press_mouse_keys_shortcut(h: &mut crate::harness::Harness, first: u32, second: u32) {
        for (code, down) in [
            (first, true),
            (second, true),
            (EV_NUMLOCK, true),
            (EV_NUMLOCK, false),
            (second, false),
            (first, false),
        ] {
            h.key(code, down);
        }
    }

    #[test]
    fn the_mouse_keys_shortcut_asks_and_keeps_the_layout() {
        for options in ["", "grp:alt_shift_toggle"] {
            for (first, second) in [(EV_LEFTALT, EV_LEFTSHIFT), (EV_LEFTSHIFT, EV_LEFTALT)] {
                let mut h = two_layouts(options);
                press_mouse_keys_shortcut(&mut h, first, second);
                let case = format!("options {options:?}, key {first} first");
                let top = h.state.dialogs.views.last();
                assert_eq!(top.map(|v| v.dialog.title.as_str()), Some("MouseKeys"), "{case}");
                assert_eq!(h.state.active_layout(), 0, "{case}: us stays");
                assert_eq!(h.state.key_input.layouts.current, 0, "{case}");
                assert_eq!(h.state.osd.layout(), None, "{case}: no name stays up");
            }
        }
    }

    #[test]
    fn an_alt_shift_tap_after_the_mouse_keys_shortcut_switches_the_layout() {
        let mut h = two_layouts("");
        press_mouse_keys_shortcut(&mut h, EV_LEFTALT, EV_LEFTSHIFT);
        for (code, down) in
            [(EV_LEFTALT, true), (EV_LEFTSHIFT, true), (EV_LEFTSHIFT, false), (EV_LEFTALT, false)]
        {
            h.key(code, down);
        }
        assert_eq!(h.state.active_layout(), 1, "de");
    }

    #[test]
    fn a_latched_alt_then_shift_switches_the_layout_and_drops_the_latch() {
        let mut h = two_layouts("grp:alt_shift_toggle");
        h.state.config.accessibility.sticky_keys = true;
        h.state.aids_configured();
        for (code, down) in
            [(EV_LEFTALT, true), (EV_LEFTALT, false), (EV_LEFTSHIFT, true), (EV_LEFTSHIFT, false)]
        {
            h.key(code, down);
        }
        let f = &h.state.key_input.aids.filter;
        assert_eq!((f.latched(), f.locked()), (0, 0));
        assert_eq!(h.state.active_layout(), 1, "de");
    }

    #[test]
    fn every_aid_says_it_is_on_or_off_and_how_to_switch_it_back() {
        for (aid, keys) in [
            (Aid::StickyKeys, "Pressing Shift five times"),
            (Aid::SlowKeys, "Holding the right Shift key for eight seconds"),
            (Aid::MouseKeys, "Left Alt+left Shift+Num Lock"),
        ] {
            let (summary, body) = switched_notice(aid, true, false, true, true);
            assert_eq!(summary, format!("{aid:?} is on"));
            assert!(body.starts_with(&aid.what(false)), "{body}");
            assert!(body.ends_with(&format!("{keys} turns it off.")), "{body}");
            let (summary, body) = switched_notice(aid, false, false, true, true);
            assert_eq!(summary, format!("{aid:?} is off"));
            assert_eq!(body, format!("{keys} turns it on again."));
        }
    }

    #[test]
    fn mouse_keys_waiting_for_num_lock_says_to_press_it() {
        let (_, body) = switched_notice(Aid::MouseKeys, true, true, true, true);
        assert_eq!(
            body,
            "Press Num Lock to start: the keypad then moves the pointer. Hold Ctrl to go faster \
             or Shift to creep. Left Alt+left Shift+Num Lock turns it off."
        );
        let (_, body) = switched_notice(Aid::MouseKeys, true, false, true, true);
        assert!(body.starts_with("The keypad moves the pointer."), "{body}");
    }

    #[test]
    fn with_the_shortcuts_off_the_notice_names_no_shortcut() {
        let (_, on) = switched_notice(Aid::StickyKeys, true, false, false, true);
        assert_eq!(on, Aid::StickyKeys.what(false));
        let (_, off) = switched_notice(Aid::StickyKeys, false, false, false, true);
        assert_eq!(off, "Click here to turn it on again in Settings.");
        let (summary, off) = switched_notice(Aid::StickyKeys, false, false, false, false);
        assert_eq!((summary.as_str(), off.as_str()), ("StickyKeys is off", ""), "no Settings");
    }

    /// Records what it starts.
    fn asked_for_sticky_keys(host: crate::compositor::Host) -> crate::harness::Harness {
        let mut h = crate::harness::Harness::with_host(Default::default(), host);
        h.output("TEST-1", 1024, 768);
        crate::spawn::record();
        for _ in 0..5 {
            h.tap_key(EV_LEFTSHIFT);
        }
        let top = h.state.dialogs.views.last().expect("the StickyKeys question");
        assert_eq!(top.dialog.title, "StickyKeys");
        h
    }

    fn type_s(h: &mut crate::harness::Harness) {
        h.tap_key(EV_S);
    }

    #[test]
    fn the_login_screens_sticky_keys_question_greys_settings_and_s_starts_no_program() {
        let mut h = asked_for_sticky_keys(crate::compositor::Host::Greeter);
        let buttons = h.state.dialogs.views.last().unwrap().dialog.message_buttons();
        let buttons: Vec<_> = buttons.iter().map(|b| (b.0.as_str(), b.1)).collect();
        assert_eq!(buttons, [("&Yes", true), ("&No", true), ("&Settings...", false)]);
        type_s(&mut h);
        assert_eq!(crate::spawn::recorded(), Vec::<String>::new());
        assert_eq!(h.state.dialogs.views.len(), 1);
    }

    #[test]
    fn the_login_screen_refuses_settings_past_the_greyed_button() {
        let mut h = asked_for_sticky_keys(crate::compositor::Host::Greeter);
        let top = h.state.dialogs.views.last().unwrap();
        let crate::dialog::Outcome::Spawn(cmd) = top.dialog.answers()[2].clone() else {
            panic!("Settings... starts a program");
        };
        h.state.apply_dialog(crate::dialog::Outcome::Spawn(cmd));
        assert_eq!(crate::spawn::recorded(), Vec::<String>::new());
    }

    #[test]
    fn s_at_a_sessions_sticky_keys_question_starts_settings() {
        let mut h = asked_for_sticky_keys(crate::compositor::Host::Bare);
        type_s(&mut h);
        assert_eq!(crate::spawn::recorded(), ["reprise-settings"]);
        assert!(h.state.dialogs.views.is_empty());
    }

    /// Evdev codes, as `Harness::key` takes them.
    const EV_LEFTCTRL: u32 = 29;
    const EV_A: u32 = 30;

    fn focused_with(
        a: impl FnOnce(&mut AccessibilityConfig),
    ) -> (crate::harness::Harness, crate::harness::TestClient) {
        let mut config = crate::config::Config::default();
        a(&mut config.accessibility);
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        h.state.aids_configured();
        let (mut c, t) = h.client("test.app", 300, 200);
        assert_eq!(h.state.focused, Some(t.id));
        h.roundtrip(&mut c);
        c.side.keys.clear();
        (h, c)
    }

    fn heard(
        h: &mut crate::harness::Harness,
        c: &mut crate::harness::TestClient,
    ) -> Vec<(u32, bool)> {
        h.roundtrip(c);
        std::mem::take(&mut c.side.keys)
    }

    #[test]
    fn a_latch_lasts_in_a_program_until_its_key_goes_up_or_another_goes_down() {
        use crate::harness::KeyHeard::{Key, Mods};
        const CTRL: u32 = 4;
        const EV_KP8: u32 = 72;
        let bound = "[[keybinds]]\nkeys = \"Ctrl+s\"\naction = \"center\"\n";
        let bound = crate::config::Config::parse(bound).unwrap().keybinds;
        let (mut h, mut c) = focused_with(|a| {
            (a.sticky_keys, a.mouse_keys, a.mouse_keys_num_lock) = (true, true, false);
        });
        h.state.mousekeys_configured();
        h.state.config.keybinds = bound;
        for (what, keys, want) in [
            ("its key goes up", [(EV_A, true), (EV_A, false)].as_slice(), {
                [Key(EV_A, true), Key(EV_A, false), Mods(0)].as_slice()
            }),
            ("another goes down", &[(EV_A, true), (EV_S, true), (EV_S, false), (EV_A, false)], {
                &[Key(EV_A, true), Mods(0), Key(EV_S, true), Key(EV_S, false), Key(EV_A, false)]
            }),
            ("a shortcut of Reprise's", &[(EV_S, true)], &[Mods(0)]),
            ("a key of MouseKeys", &[(EV_KP8, true)], &[Mods(0)]),
        ] {
            h.tap_key(EV_LEFTCTRL);
            h.roundtrip(&mut c);
            assert_eq!(c.side.key_log.last(), Some(&Mods(CTRL)), "{what}");
            c.side.key_log.clear();
            keys.iter().for_each(|&(code, down)| h.key(code, down));
            h.roundtrip(&mut c);
            assert_eq!(c.side.key_log, want, "{what}");
        }
    }

    #[test]
    fn a_sticky_ctrl_holds_in_a_window_and_an_input_method_that_sends_its_keys_back() {
        use crate::harness::KeyHeard;
        const CTRL: u32 = 4;
        let bound = "[[keybinds]]\nkeys = \"Ctrl+s\"\naction = \"center\"\n";
        let bound = crate::config::Config::parse(bound).unwrap().keybinds;
        // `slow`: the taps are over before it answers their press.
        for slow in [false, true] {
            let (mut h, mut c) = focused_with(|a| a.sticky_keys = true);
            h.state.config.keybinds = bound.clone();
            let mut m = h.grabbing_input_method();
            let vk = m.virtual_keyboard();
            h.roundtrip(&mut m);
            m.side.ims[0].echo = Some(vk);
            for (what, taps, code, want) in [
                ("latched", 1, EV_A, [Some(CTRL), Some(0)]),
                ("locked", 2, EV_A, [Some(CTRL), Some(CTRL)]),
                ("let go", 1, EV_A, [Some(0), Some(0)]),
                ("a shortcut of Reprise's", 1, EV_S, [None, Some(0)]),
            ] {
                for down in [true, false].repeat(taps) {
                    h.key(EV_LEFTCTRL, down);
                    if !slow {
                        h.roundtrip(&mut m);
                    }
                }
                h.roundtrip(&mut m);
                for want in want {
                    h.roundtrip(&mut c);
                    c.side.key_log.clear();
                    m.side.ims[0].grab_keys.clear();
                    h.key(code, true);
                    h.roundtrip(&mut m);
                    h.roundtrip(&mut c);
                    let log = &c.side.key_log;
                    let mods = log.iter().rev().find_map(|k| match k {
                        KeyHeard::Mods(m) => Some(*m),
                        KeyHeard::Key(..) => None,
                    });
                    let window = mods.filter(|_| log.contains(&KeyHeard::Key(code, true)));
                    let method = &m.side.ims[0];
                    let method = method.grab_mods.last().filter(|_| !method.grab_keys.is_empty());
                    assert_eq!((window, method.copied()), (want, want), "{what}, slow: {slow}");
                    h.key(code, false);
                    h.roundtrip(&mut m);
                }
            }
        }
    }

    #[test]
    fn a_sticky_modifiers_key_goes_down_around_the_next_press_in_an_x11_window_alone() {
        use crate::harness::{Harness, x11::await_x, x11::x_once};
        use smithay::backend::input::{Axis, AxisSource};
        use smithay::input::pointer::AxisFrame;
        use x11rb::protocol::{Event, xproto::EventMask};
        type Acts = fn(&mut Harness);
        const LOCKED: Acts = |h| (0..2).for_each(|_| h.tap_key(EV_LEFTCTRL));
        /// `y` down from the top of its client area.
        fn over_it(h: &mut Harness, y: i32) {
            let w = h.state.focused.and_then(|w| h.state.win(w)).expect("the editor");
            let c = w.geom.client;
            h.pointer_to(f64::from(w.x + c.x + 50), f64::from(w.y + c.y + y));
        }
        fn click(h: &mut Harness) {
            h.button(crate::input::BTN_LEFT, true);
            h.button(crate::input::BTN_LEFT, false);
        }
        fn turn(h: &mut Harness) {
            let turn = AxisFrame::new(InputTime::now()).source(AxisSource::Wheel);
            h.state.handle_wheel(turn.value(Axis::Vertical, 15.0).v120(Axis::Vertical, 120));
        }
        let rows: [(&str, Acts, &str); 11] = [
            ("latched", |h| h.tap_key(EV_LEFTCTRL), "+ctrl -ctrl +ctrl +a -a -ctrl"),
            (
                "two latched",
                |h| [EV_LEFTCTRL, EV_LEFTSHIFT].into_iter().for_each(|k| h.tap_key(k)),
                "+ctrl -ctrl +shift -shift +ctrl +shift +a -a -ctrl -shift",
            ),
            ("locked", LOCKED, "+ctrl -ctrl +ctrl -ctrl +ctrl +a -a -ctrl"),
            (
                "another key is down",
                |h| {
                    h.tap_key(EV_LEFTCTRL);
                    h.key(EV_S, true);
                },
                "+ctrl -ctrl +ctrl +s -ctrl +a -a",
            ),
            (
                "locked, another key is down",
                |h| {
                    LOCKED(h);
                    h.key(EV_S, true);
                },
                "+ctrl -ctrl +ctrl -ctrl +ctrl +s -ctrl +ctrl +a -a -ctrl",
            ),
            (
                "locked, and the person holds it too",
                |h| {
                    LOCKED(h);
                    h.key(EV_LEFTCTRL, true);
                },
                "+ctrl -ctrl +ctrl -ctrl +ctrl +a -a",
            ),
            (
                "a click takes it",
                |h| {
                    over_it(h, 50);
                    h.tap_key(EV_LEFTCTRL);
                    click(h);
                },
                "+ctrl -ctrl +ctrl button1 -ctrl +a -a",
            ),
            (
                "a click leaves a locked one",
                |h| {
                    over_it(h, 50);
                    LOCKED(h);
                    click(h);
                },
                "+ctrl -ctrl +ctrl -ctrl +ctrl button1 -ctrl +ctrl +a -a -ctrl",
            ),
            (
                "a click on the title bar",
                |h| {
                    over_it(h, -10);
                    h.tap_key(EV_LEFTCTRL);
                    click(h);
                },
                "+ctrl -ctrl +a -a",
            ),
            (
                "a wheel turn leaves it",
                |h| {
                    over_it(h, 50);
                    h.tap_key(EV_LEFTCTRL);
                    turn(h);
                },
                "+ctrl -ctrl +ctrl button5 -ctrl +ctrl +a -a -ctrl",
            ),
            (
                "a wheel turn over the title bar",
                |h| {
                    over_it(h, -10);
                    h.tap_key(EV_LEFTCTRL);
                    turn(h);
                },
                "+ctrl -ctrl +ctrl +a -a -ctrl",
            ),
        ];
        for (what, acts, want) in rows {
            let (mut h, mut wayland) = focused_with(|a| a.sticky_keys = true);
            h.tap_key(EV_LEFTCTRL);
            h.tap_key(EV_A);
            let plain = [(EV_LEFTCTRL, true), (EV_LEFTCTRL, false), (EV_A, true), (EV_A, false)];
            assert_eq!(heard(&mut h, &mut wayland), plain, "a Wayland window");
            let x = h.connect_x11();
            let mask = EventMask::KEY_PRESS | EventMask::KEY_RELEASE | EventMask::BUTTON_PRESS;
            h.focus_x11(&x, mask);
            acts(&mut h);
            h.tap_key(EV_A);
            let name = |code: u8| match u32::from(code) - 8 {
                EV_LEFTCTRL => "ctrl",
                EV_LEFTSHIFT => "shift",
                EV_A => "a",
                EV_S => "s",
                other => panic!("key {other}"),
            };
            let n = want.split(' ').count();
            let got = x_once(&mut h, &x, |c| {
                let one = |e: &Event| match e {
                    Event::KeyPress(k) => Some(format!("+{}", name(k.detail))),
                    Event::KeyRelease(k) => Some(format!("-{}", name(k.detail))),
                    Event::ButtonPress(b) => Some(format!("button{}", b.detail)),
                    _ => None,
                };
                (0..n).map(|_| await_x(c, one)).collect::<Vec<_>>().join(" ")
            });
            assert_eq!(got, want, "{what}");
        }
    }

    #[test]
    fn a_key_slow_keys_holds_back_at_a_session_pause_is_never_typed() {
        let (mut h, mut c) = focused_with(|a| {
            a.slow_keys = true;
            a.slow_keys_delay = 100;
        });
        h.key(EV_A, true);
        crate::backend::pause_session(&mut h.state);
        h.run_for(200);
        assert!(heard(&mut h, &mut c).is_empty(), "nothing typed while away");
        h.key(EV_A, false);
        assert!(heard(&mut h, &mut c).is_empty(), "the late release reaches no one");
    }

    #[test]
    fn a_key_held_across_a_session_pause_types_again_at_once_on_return() {
        let (mut h, mut c) = focused_with(|a| {
            a.bounce_keys = true;
            a.bounce_keys_delay = 5000;
        });
        h.key(EV_A, true);
        crate::backend::pause_session(&mut h.state);
        assert_eq!(heard(&mut h, &mut c), [(EV_A, true), (EV_A, false)]);
        h.key(EV_A, false);
        h.key(EV_A, true);
        assert_eq!(heard(&mut h, &mut c), [(EV_A, true)], "no bounce");
    }

    #[test]
    fn locking_the_session_drops_a_latched_ctrl() {
        for used_by_a_held_key in [false, true] {
            let (mut h, _c) = focused_with(|a| a.sticky_keys = true);
            h.tap_key(EV_LEFTCTRL);
            if used_by_a_held_key {
                h.key(EV_S, true);
            }
            assert_ne!(h.state.xkb_mask().0.latched, 0);
            crate::lockview::lock(&mut h.state);
            assert_eq!(h.state.key_input.aids.filter.in_force(), 0);
            assert_eq!(h.state.xkb_mask().0.latched, 0, "the seat's too");
            h.tap_key(EV_A);
            let l = h.state.lock.on(crate::console::Side::Console);
            assert_eq!(l.expect("locked").input(), "a", "the first letter types");
        }
    }

    #[test]
    fn an_aids_notice_opens_settings_on_its_own_check_box() {
        use repriseconf::pages::Page;
        for (aid, page, check) in [
            (Aid::StickyKeys, Page::TextKeys, "sticky_keys"),
            (Aid::SlowKeys, Page::TextKeys, "slow_keys"),
            (Aid::MouseKeys, Page::PointerAlerts, "mouse_keys"),
        ] {
            let want = ["reprise-settings", "--page", page.name(), "--focus", check];
            assert_eq!(aid.settings_argv(), want);
        }
    }
}
