//! The wl_keyboard through xkb. The keymap compiles at the first key or held modifier. The compose
//! table loads on a thread, since libxkbcommon reads `~/.XCompose` and a home on a dead mount would
//! hang the loop; keys type uncomposed until it is there.

use crate::{Host, MAIN, WinId};
use reprisekit::chordkey::Layouts;
use reprisekit::compose::{Fed, Press, Sequence};
use reprisekit::textedit::{EditKey, TextSpot};
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::calloop::{RegistrationToken, timer::TimeoutAction},
    seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
};
use std::{os::fd::OwnedFd, sync::mpsc, time::Duration};
use wayland_client::{
    Connection, Proxy, QueueHandle, WEnum,
    protocol::{wl_keyboard, wl_surface},
};
use xkbcommon::xkb;
use zeroize::{Zeroize, Zeroizing};

/// Which of the comma-separated `layouts` give the Compose key of `options` another use at every
/// level: the option keeps to the first layout, and another may define that key itself. Empty when
/// they don't compile or no key composes.
pub fn without_compose(layouts: &str, variants: &str, options: &str) -> Vec<usize> {
    let Some(keymap) = compiled(layouts, variants, options) else {
        return Vec::new();
    };
    let (low, high) = (keymap.min_keycode().raw(), keymap.max_keycode().raw());
    let composes = |key: xkb::Keycode, layout: u32| {
        // A key with fewer layouts repeats them, as xkb does.
        let n = keymap.num_layouts_for_key(key);
        n > 0
            && (0..keymap.num_levels_for_key(key, layout % n)).any(|level| {
                (keymap.key_get_syms_by_level(key, layout % n, level)).contains(&Keysym::Multi_key)
            })
    };
    let keys: Vec<xkb::Keycode> =
        (low..=high).map(xkb::Keycode::new).filter(|&key| composes(key, 0)).collect();
    if keys.is_empty() {
        return Vec::new();
    }
    (0..keymap.num_layouts())
        .filter(|&k| !keys.iter().any(|&key| composes(key, k)))
        .map(|k| k as usize)
        .collect()
}

/// Whether one of the comma-separated `layouts` types Latin letters. True when they don't compile.
pub fn types_latin(layouts: &str, variants: &str) -> bool {
    compiled(layouts, variants, "").is_none_or(|keymap| layouts_of(keymap, 0).any_latin())
}

fn compiled(layouts: &str, variants: &str, options: &str) -> Option<xkb::Keymap> {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let options = Some(options.to_string());
    let flags = xkb::COMPILE_NO_FLAGS;
    xkb::Keymap::new_from_names(&context, "", "", layouts, variants, options, flags)
}

fn layouts_of(keymap: xkb::Keymap, active: u32) -> Layouts<impl Fn(u32, u32, u32) -> Option<u32>> {
    Layouts {
        active,
        count: keymap.num_layouts(),
        sym: move |code, layout, level| {
            let syms = keymap.key_get_syms_by_level(xkb::Keycode::new(code), layout, level);
            syms.first().map(|s| s.raw())
        },
    }
}

/// The state is [`Host::xkb`].
pub(crate) struct KeyboardData;

#[derive(Default)]
pub(crate) struct Xkb {
    /// The compositor's last keymap, until a key needs it.
    keymap: Option<(OwnedFd, usize)>,
    state: Option<xkb::State>,
    compose: Compose,
    sequence: Sequence,
    /// Delay in ms and interval; None while the compositor disables repeat.
    repeat: Option<(u32, Duration)>,
    focus: Option<wl_surface::WlSurface>,
    repeating: Option<Repeating>,
}

/// Read off the loop.
#[derive(Default)]
enum Compose {
    #[default]
    Unloaded,
    Loading(mpsc::Receiver<Loaded>),
    /// The locale's state, None when it has no table or the thread failed.
    Ready(Option<xkb::compose::State>),
}

struct Loaded(Option<xkb::compose::State>);

// SAFETY: `compose_table` drops its context and table handles before returning, so the state
// holds the only references to them, and libxkbcommon keeps no thread-local state.
unsafe impl Send for Loaded {}

impl Compose {
    fn start(&mut self) {
        self.start_with(compose_table);
    }

    fn start_with(&mut self, load: fn() -> Option<xkb::compose::State>) {
        if !matches!(self, Compose::Unloaded) {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let spawned = std::thread::Builder::new().name("compose".into()).spawn(move || {
            let _ = tx.send(Loaded(load()));
        });
        *self = match spawned {
            Ok(_) => Compose::Loading(rx),
            Err(e) => {
                log::warn!("compose table thread: {e}");
                Compose::Ready(None)
            }
        };
    }

    /// None while the thread still reads.
    fn state(&mut self) -> Option<&mut xkb::compose::State> {
        if let Compose::Loading(rx) = self {
            match rx.try_recv() {
                Ok(Loaded(state)) => *self = Compose::Ready(state),
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => *self = Compose::Ready(None),
            }
        }
        match self {
            Compose::Ready(state) => state.as_mut(),
            _ => None,
        }
    }
}

struct Repeating {
    key: KeyEvent,
    surface: wl_surface::WlSurface,
    token: RegistrationToken,
    first: bool,
}

impl Xkb {
    fn take_keymap(&mut self, fd: OwnedFd, size: usize) {
        self.keymap = Some((fd, size));
        if self.state.is_some() {
            self.state = None;
            self.compile();
        }
    }

    fn compile(&mut self) -> Option<&mut xkb::State> {
        if let Some((fd, size)) = self.keymap.take() {
            let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
            // SAFETY: `fd` is the compositor's keymap of `size` bytes; xkbcommon maps it
            // private and read-only, as wl_keyboard asks.
            let keymap = unsafe {
                xkb::Keymap::new_from_fd(
                    &context,
                    fd,
                    size,
                    xkb::KEYMAP_FORMAT_TEXT_V1,
                    xkb::COMPILE_NO_FLAGS,
                )
            };
            match keymap {
                Ok(Some(keymap)) => self.state = Some(xkb::State::new(&keymap)),
                Ok(None) => log::error!("the compositor's keymap does not compile"),
                Err(e) => log::error!("the compositor's keymap: {e}"),
            }
        }
        self.state.as_mut()
    }

    /// All-zero masks on a keymap not yet compiled read as no modifiers, as the compiled state
    /// would say.
    fn modifiers(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) -> Modifiers {
        if self.state.is_none() && depressed | latched | locked | group == 0 {
            return Modifiers::default();
        }
        self.compile();
        let Some(state) = self.state.as_mut() else {
            return Modifiers::default();
        };
        state.update_mask(depressed, latched, locked, 0, 0, group);
        let on = |name| state.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE);
        let mods = Modifiers {
            ctrl: on(xkb::MOD_NAME_CTRL),
            alt: on(xkb::MOD_NAME_ALT),
            shift: on(xkb::MOD_NAME_SHIFT),
            caps_lock: on(xkb::MOD_NAME_CAPS),
            logo: on(xkb::MOD_NAME_LOGO),
            num_lock: on(xkb::MOD_NAME_NUM),
        };
        if let Some(r) = self.repeating.as_mut() {
            r.key.utf8 = Some(state.key_get_utf8(xkb::Keycode::new(r.key.raw_code + 8)));
        }
        mods
    }

    /// The press of wl_keyboard key `code` through the compose sequence of the focused field,
    /// `secret` when that takes a password. A chord begins none ([`Sequence::chord`]).
    fn compose(&mut self, code: u32, secret: bool) -> Press {
        let Some(state) = self.compile() else {
            return Press::default();
        };
        let sym = state.key_get_one_sym(xkb::Keycode::new(code + 8));
        let chord = [xkb::MOD_NAME_CTRL, xkb::MOD_NAME_ALT, xkb::MOD_NAME_LOGO]
            .iter()
            .any(|m| state.mod_name_is_active(m, xkb::STATE_MODS_EFFECTIVE));
        self.compose.start();
        let Some(c) = self.compose.state() else {
            return Press::default();
        };
        if chord {
            if self.sequence.chord(sym.raw(), secret) {
                c.reset();
            }
            return Press::default();
        }
        (self.sequence).press(sym.raw(), &mut |sym| feed(c, Keysym::new(sym)))
    }

    /// The keyboard or the caret went to another field.
    pub(crate) fn end_sequence(&mut self) {
        self.sequence.end();
        if let Some(c) = self.compose.state() {
            c.reset();
        }
    }

    /// Text only on a press; None without a keymap.
    fn key(&mut self, time: u32, code: u32, pressed: bool) -> Option<KeyEvent> {
        self.compile()?;
        let state = self.state.as_ref()?;
        let keysym = state.key_get_one_sym(xkb::Keycode::new(code + 8));
        let utf8 = pressed.then(|| state.key_get_utf8(xkb::Keycode::new(code + 8)));
        Some(KeyEvent { time, raw_code: code, keysym, utf8 })
    }

    fn layouts(&self) -> Option<Layouts<impl Fn(u32, u32, u32) -> Option<u32>>> {
        let state = self.state.as_ref()?;
        Some(layouts_of(state.get_keymap(), state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE)))
    }

    /// When the active layout gives the key `sym` ([`Layouts::latin`]).
    pub(crate) fn latin(&self, code: u32, sym: Keysym) -> Option<u32> {
        self.layouts()?.latin(code + 8, &[sym.raw()])
    }

    /// [`Layouts::before_sign`].
    pub(crate) fn before_sign(&self, code: u32, sym: Keysym) -> Option<u32> {
        self.layouts()?.before_sign(code + 8, sym.raw())
    }

    /// [`Layouts::stands_for`]; None for a key that already reads as that.
    pub(crate) fn stands_for(&self, code: u32, sym: Keysym) -> Option<u32> {
        self.layouts()?.stands_for(code + 8, &[sym.raw()]).filter(|&s| s != sym.raw())
    }

    fn repeats(&self, code: u32) -> bool {
        self.state.as_ref().is_some_and(|s| s.get_keymap().key_repeats(xkb::Keycode::new(code + 8)))
    }
}

fn feed(state: &mut xkb::compose::State, sym: Keysym) -> Fed {
    if state.feed(sym) == xkb::FeedResult::Ignored {
        return Fed::Plain;
    }
    let fed = match state.status() {
        xkb::Status::Nothing => return Fed::Plain,
        xkb::Status::Composing => return Fed::Waiting,
        xkb::Status::Composed => Fed::Composed(Zeroizing::new(state.utf8().unwrap_or_default())),
        xkb::Status::Cancelled => Fed::Cancelled,
    };
    state.reset();
    fed
}

fn compose_table() -> Option<xkb::compose::State> {
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
        .into_iter()
        .find_map(|k| std::env::var_os(k).filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "C".into());
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let table =
        xkb::compose::Table::new_from_locale(&context, &locale, xkb::compose::COMPILE_NO_FLAGS)
            .ok()?;
    Some(xkb::compose::State::new(&table, xkb::compose::STATE_NO_FLAGS))
}

/// Whether the caret of window `focus` is in a password field, by the `spots` the windows drew last.
fn types_a_password<'a>(
    focus: Option<WinId>,
    mut spots: impl Iterator<Item = (WinId, Option<&'a TextSpot>)>,
) -> bool {
    focus
        .and_then(|f| spots.find(|(id, _)| *id == f))
        .and_then(|(_, spot)| spot)
        .is_some_and(|s| s.secret)
}

impl Host {
    fn stop_repeat(&mut self) {
        if let Some(r) = self.xkb.repeating.take() {
            self.loop_handle.remove(r.token);
        }
    }

    fn start_repeat(&mut self, key: KeyEvent) {
        self.stop_repeat();
        let (Some((delay, _)), Some(surface)) = (self.xkb.repeat, self.xkb.focus.clone()) else {
            return;
        };
        let wait = Duration::from_millis(delay.into());
        let token = crate::timers::every(&self.loop_handle, wait, Host::repeat_tick);
        self.xkb.repeating = Some(Repeating { key, surface, token, first: true });
    }

    fn repeat_tick(&mut self) -> TimeoutAction {
        let (Some(r), Some((delay, gap))) = (self.xkb.repeating.as_mut(), self.xkb.repeat) else {
            self.xkb.repeating = None;
            return TimeoutAction::Drop;
        };
        if !r.surface.is_alive() {
            self.xkb.repeating = None;
            return TimeoutAction::Drop;
        }
        r.key.time += if std::mem::take(&mut r.first) { delay } else { gap.as_millis() as u32 };
        let key = r.key.clone();
        self.key(key, true);
        TimeoutAction::ToDuration(gap)
    }
}

impl Dispatch2<wl_keyboard::WlKeyboard, Host> for KeyboardData {
    fn event(
        &self,
        host: &mut Host,
        keyboard: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        conn: &Connection,
        qh: &QueueHandle<Host>,
    ) {
        use wl_keyboard::{Event, KeyState, KeymapFormat};
        match event {
            Event::Keymap { format: WEnum::Value(KeymapFormat::XkbV1), fd, size } => {
                host.xkb.take_keymap(fd, size as usize)
            }
            Event::Keymap { .. } => log::warn!("the compositor sent a keymap that is not xkb"),
            Event::Enter { serial, surface, keys } => {
                let raw: Vec<u32> =
                    keys.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
                host.xkb.focus = Some(surface.clone());
                host.xkb.compose.start();
                host.enter(conn, qh, keyboard, &surface, serial, &raw, &[]);
            }
            Event::Leave { serial, surface } => {
                host.stop_repeat();
                host.xkb.focus = None;
                host.xkb.end_sequence();
                host.leave(conn, qh, keyboard, &surface, serial);
            }
            Event::Key { serial, time, key, state: WEnum::Value(state) } => {
                let mut press = match state {
                    KeyState::Pressed => {
                        let spots = host.slots.iter().map(|s| (s.id, s.spot.as_ref()));
                        let secret = types_a_password(host.focus, spots);
                        host.xkb.compose(key, secret)
                    }
                    _ => Press::default(),
                };
                let Some(mut event) = host.xkb.key(time, key, state == KeyState::Pressed) else {
                    return;
                };
                if press.took {
                    event.utf8.zeroize();
                    event.utf8 = Some(press.text.to_string());
                    host.echo_key(&event, true);
                    host.stop_repeat();
                }
                if !press.text.is_empty() {
                    let win = host.focus.unwrap_or(MAIN);
                    host.typed(win, EditKey::Insert(std::mem::take(&mut *press.text)));
                }
                if press.took {
                    event.utf8.zeroize();
                    return;
                }
                match state {
                    KeyState::Released => {
                        if host.xkb.repeating.as_ref().map(|r| r.key.raw_code) == Some(key) {
                            host.stop_repeat();
                        }
                        host.release_key(conn, qh, keyboard, serial, event);
                    }
                    KeyState::Repeated => host.repeat_key(conn, qh, keyboard, serial, event),
                    _ => {
                        host.press_key(conn, qh, keyboard, serial, event.clone());
                        if host.xkb.repeats(key) {
                            host.start_repeat(event);
                        }
                    }
                }
            }
            Event::Modifiers { serial, mods_depressed, mods_latched, mods_locked, group } => {
                let mods = host.xkb.modifiers(mods_depressed, mods_latched, mods_locked, group);
                let raw = RawModifiers {
                    depressed: mods_depressed,
                    latched: mods_latched,
                    locked: mods_locked,
                };
                host.update_modifiers(conn, qh, keyboard, serial, mods, raw, group);
            }
            Event::RepeatInfo { rate, delay } => {
                host.xkb.repeat = (rate > 0).then(|| {
                    let gap = Duration::from_micros(1_000_000 / rate as u64);
                    (delay.max(0) as u32, gap)
                });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn keymap_fd() -> (OwnedFd, usize) {
        layouts_fd("us")
    }

    fn layouts_fd(layouts: &str) -> (OwnedFd, usize) {
        let keymap = compiled(layouts, "", "").expect("the keymap compiles");
        let text = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(text.as_bytes()).unwrap();
        file.write_all(b"\0").unwrap();
        (file.into(), text.len() + 1)
    }

    #[test]
    fn the_keymap_compiles_at_the_first_key_and_compose_starts_loading_at_the_first_press() {
        let mut xkb = Xkb::default();
        let (fd, size) = keymap_fd();
        xkb.take_keymap(fd, size);
        let mods = xkb.modifiers(0, 0, 0, 0);
        assert!(!(mods.ctrl || mods.alt || mods.shift || mods.caps_lock || mods.num_lock));
        assert!(xkb.state.is_none(), "no modifiers held: the keymap waits");
        let up = xkb.key(1, 30, false).expect("a keymap");
        assert_eq!(up.keysym, Keysym::a);
        assert!(xkb.state.is_some());
        assert!(
            matches!(xkb.compose, Compose::Unloaded),
            "a release types nothing: no compose table"
        );
        xkb.compose(30, false);
        let down = xkb.key(2, 30, true).expect("a keymap");
        assert_eq!(down.utf8.as_deref(), Some("a"));
        assert!(!matches!(xkb.compose, Compose::Unloaded));
    }

    #[test]
    fn a_layout_with_its_own_use_of_the_compose_key_is_without_compose() {
        let us_colemak = |options| without_compose("us,us", ",colemak", options);
        let us_hu = |options| without_compose("us,hu", "", options);
        assert_eq!(us_colemak("compose:caps"), [1], "Backspace there");
        assert_eq!(us_colemak("compose:caps-altgr"), [1]);
        assert_eq!(us_colemak("compose:rwin"), [0; 0]);
        assert_eq!(us_hu("compose:ralt"), [1], "AltGr there");
        for third_level in ["compose:caps-altgr", "compose:lwin-altgr"] {
            assert_eq!(us_hu(third_level), [0; 0], "{third_level}");
        }
        let us_de = without_compose("us,de", "", "compose:102-altgr");
        assert_eq!(us_de, [1], "its < > key has four levels of its own");
        assert_eq!(us_hu("compose:none"), [0; 0]);
    }

    #[test]
    fn one_layout_with_latin_letters_types_latin() {
        for (layouts, variants, latin) in [
            ("us", "", true),
            ("ru,us", "", true),
            ("de", "nodeadkeys", true),
            ("ru", "", false),
            ("ru", "phonetic", false),
            ("ru,gr", "", false),
            ("no-such-layout", "", true),
        ] {
            assert_eq!(types_latin(layouts, variants), latin, "{layouts} ({variants})");
        }
    }

    static COMPOSE_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn compose_behind_gate() -> Option<xkb::compose::State> {
        drop(COMPOSE_GATE.lock());
        None
    }

    #[test]
    fn a_press_types_while_the_compose_table_is_still_loading() {
        let gate = COMPOSE_GATE.lock().unwrap();
        let mut xkb = Xkb::default();
        let (fd, size) = keymap_fd();
        xkb.take_keymap(fd, size);
        xkb.compose.start_with(compose_behind_gate);
        assert_eq!(composed(&mut xkb, 30), (String::new(), false));
        let down = xkb.key(1, 30, true).expect("a keymap");
        assert_eq!(down.utf8.as_deref(), Some("a"));
        drop(gate);
        let Compose::Loading(rx) = std::mem::take(&mut xkb.compose) else {
            panic!("the table is still loading");
        };
        assert!(rx.recv_timeout(reprisebus::testbus::CEILING).is_ok());
    }

    #[test]
    fn the_hungarian_key_above_tab_goes_by_its_place_before_the_0_it_types() {
        let mut xkb = Xkb::default();
        let (fd, size) = layouts_fd("hu");
        xkb.take_keymap(fd, size);
        let zero = xkb.key(1, 41, true).expect("a keymap");
        assert_eq!(zero.keysym, Keysym::_0);
        assert_eq!(xkb.before_sign(41, zero.keysym), Some(0x60));
        let one = xkb.key(2, 2, true).expect("a keymap");
        assert_eq!(xkb.before_sign(2, one.keysym), None);
        assert_eq!(xkb.stands_for(2, one.keysym), None, "it types 1");
    }

    #[test]
    fn a_french_number_key_stands_for_its_digit() {
        let mut xkb = Xkb::default();
        let (fd, size) = layouts_fd("fr");
        xkb.take_keymap(fd, size);
        let one = xkb.key(1, 2, true).expect("a keymap");
        assert_eq!(one.keysym, Keysym::ampersand);
        assert_eq!(xkb.stands_for(2, one.keysym), Some(0x31));
    }

    #[test]
    fn a_russian_letter_reads_the_us_letter_of_its_key() {
        let mut xkb = Xkb::default();
        let (fd, size) = layouts_fd("us,ru");
        xkb.take_keymap(fd, size);
        xkb.modifiers(1 << 2, 0, 0, 1);
        let c = xkb.key(1, 46, true).expect("a keymap");
        assert_eq!(c.keysym, Keysym::Cyrillic_es);
        assert_eq!(xkb.latin(46, c.keysym), Some(0x63));
        xkb.modifiers(1 << 2, 0, 0, 0);
        let c = xkb.key(2, 46, true).expect("a keymap");
        assert_eq!(xkb.latin(46, c.keysym), None, "the us letter is its own");
        let (fd, size) = layouts_fd("ru");
        xkb.take_keymap(fd, size);
        let c = xkb.key(3, 46, true).expect("a keymap");
        assert_eq!(xkb.latin(46, c.keysym), Some(0x63), "ru alone");
    }

    #[test]
    fn a_held_modifier_compiles_the_keymap() {
        let mut xkb = Xkb::default();
        let (fd, size) = keymap_fd();
        xkb.take_keymap(fd, size);
        let mods = xkb.modifiers(1 << 2, 0, 0, 0);
        assert!(mods.ctrl && !mods.shift, "Control is real modifier 2: {mods:?}");
        assert!(xkb.state.is_some());
    }

    fn repeating(key: KeyEvent) -> Repeating {
        let (socket, _) = std::os::unix::net::UnixStream::pair().unwrap();
        let conn = Connection::from_socket(socket).unwrap();
        let event_loop =
            smithay_client_toolkit::reexports::calloop::EventLoop::<()>::try_new().unwrap();
        let token = crate::timers::once(&event_loop.handle(), Duration::ZERO, |_| {});
        Repeating {
            key,
            surface: wl_surface::WlSurface::inert(conn.backend().downgrade()),
            token,
            first: true,
        }
    }

    fn german(table: &str) -> Xkb {
        let mut xkb = Xkb::default();
        let (fd, size) = layouts_fd("de");
        xkb.take_keymap(fd, size);
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let table = xkb::compose::Table::new_from_buffer(
            &context,
            table,
            "C",
            xkb::compose::FORMAT_TEXT_V1,
            xkb::compose::COMPILE_NO_FLAGS,
        )
        .expect("the table compiles");
        xkb.compose =
            Compose::Ready(Some(xkb::compose::State::new(&table, xkb::compose::STATE_NO_FLAGS)));
        xkb
    }

    const DEAD_ACUTE: u32 = 13;
    const E: u32 = 18;
    const T: u32 = 20;

    /// Also whether the sequence took the key.
    fn composed(xkb: &mut Xkb, code: u32) -> (String, bool) {
        let press = xkb.compose(code, false);
        (press.text.to_string(), press.took)
    }

    #[test]
    fn a_shift_after_a_dead_key_leaves_the_sequence_to_compose() {
        let mut xkb = german("<dead_acute> <E> : \"É\" Eacute\n");
        assert_eq!(composed(&mut xkb, DEAD_ACUTE), (String::new(), true));
        assert_eq!(composed(&mut xkb, 42), (String::new(), false), "Shift");
        xkb.modifiers(1, 0, 0, 0);
        assert_eq!(composed(&mut xkb, E), ("É".into(), true));
    }

    #[test]
    fn a_letter_that_does_not_fit_a_dead_key_types_after_its_accent() {
        let mut xkb = german("<dead_acute> <e> : \"é\" eacute\n");
        composed(&mut xkb, DEAD_ACUTE);
        assert_eq!(composed(&mut xkb, T), ("´".into(), false));
        let t = xkb.key(1, T, true).expect("a keymap");
        assert_eq!(t.utf8.as_deref(), Some("t"));
    }

    /// Ctrl, Alt and Super as real modifiers.
    const CHORDS: [u32; 3] = [1 << 2, 1 << 3, 1 << 6];

    #[test]
    fn a_shortcut_drops_a_waiting_accent_and_the_next_letter_is_plain() {
        let mut xkb = german("<dead_acute> <e> : \"é\" eacute\n");
        for held in CHORDS {
            composed(&mut xkb, DEAD_ACUTE);
            xkb.modifiers(held, 0, 0, 0);
            for key in [T, DEAD_ACUTE] {
                assert_eq!(composed(&mut xkb, key), (String::new(), false), "{held:x}");
            }
            xkb.modifiers(0, 0, 0, 0);
            assert_eq!(composed(&mut xkb, E), (String::new(), false), "{held:x}");
        }
    }

    #[test]
    fn a_modifier_with_no_key_leaves_an_accent_waiting() {
        const ALTGR: u32 = 100;
        let mut xkb = german("<dead_acute> <e> : \"é\" eacute\n");
        for held in CHORDS {
            composed(&mut xkb, DEAD_ACUTE);
            xkb.modifiers(held, 0, 0, 0);
            for modifier in [42, 58, 29, 56, 125, ALTGR] {
                assert_eq!(composed(&mut xkb, modifier), (String::new(), false));
            }
            xkb.modifiers(0, 0, 0, 0);
            assert_eq!(composed(&mut xkb, E), ("é".into(), true), "{held:x}");
        }
    }

    #[test]
    fn a_shortcut_in_a_password_field_leaves_the_accent_waiting() {
        let mut xkb = german("<dead_acute> <e> : \"é\" eacute\n");
        for held in CHORDS {
            xkb.compose(DEAD_ACUTE, true);
            xkb.modifiers(held, 0, 0, 0);
            assert!(!xkb.compose(T, true).took);
            xkb.modifiers(0, 0, 0, 0);
            assert_eq!(*xkb.compose(E, true).text, "é", "{held:x}");
        }
    }

    #[test]
    fn the_focused_window_says_whether_a_password_is_typed() {
        use reprisekit::{raster::Rect, textedit::TextEdit};
        let other = WinId::named("other");
        let at = Rect::new(0, 0, 80, 20);
        let plain = TextEdit::new("", false).spot(at, at);
        let password = TextEdit::secret().spot(at, at);
        let spots = [(MAIN, Some(&password)), (other, Some(&plain))];
        assert!(types_a_password(Some(MAIN), spots.into_iter()));
        assert!(!types_a_password(Some(other), spots.into_iter()));
        assert!(!types_a_password(None, spots.into_iter()));
        assert!(!types_a_password(Some(MAIN), [(MAIN, None)].into_iter()));
    }

    #[test]
    fn an_altgr_letter_types_after_a_waiting_accent() {
        const Q: u32 = 16;
        let mut xkb = german("<dead_acute> <e> : \"é\" eacute\n");
        composed(&mut xkb, DEAD_ACUTE);
        xkb.modifiers(1 << 7, 0, 0, 0);
        assert_eq!(composed(&mut xkb, Q), ("´".into(), false), "AltGr+Q");
    }

    #[test]
    fn a_dead_key_waits_for_no_letter_in_another_field() {
        let mut xkb = german("<dead_acute> <e> : \"é\" eacute\n");
        composed(&mut xkb, DEAD_ACUTE);
        xkb.end_sequence();
        for key in [E, T] {
            assert_eq!(composed(&mut xkb, key), (String::new(), false));
        }
    }

    #[test]
    fn a_shift_while_a_letter_repeats_retypes_its_text() {
        let mut xkb = Xkb::default();
        let (fd, size) = keymap_fd();
        xkb.take_keymap(fd, size);
        let a = xkb.key(1, 30, true).expect("a keymap");
        xkb.repeating = Some(repeating(a));
        xkb.modifiers(1, 0, 0, 0);
        assert_eq!(xkb.repeating.as_ref().unwrap().key.utf8.as_deref(), Some("A"));
    }

    #[test]
    fn a_new_keymap_after_use_compiles_at_once() {
        let mut xkb = Xkb::default();
        let (fd, size) = keymap_fd();
        xkb.take_keymap(fd, size);
        xkb.key(1, 30, false);
        let (fd, size) = keymap_fd();
        xkb.take_keymap(fd, size);
        assert!(xkb.keymap.is_none() && xkb.state.is_some());
    }
}
