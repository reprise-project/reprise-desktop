use reprisekit::textedit::{EditKey, key_for};
use smithay::input::keyboard::{KeyboardHandle, Keycode, ModifiersState, xkb};
use zeroize::Zeroize;

use crate::compositor::State;

/// Held on the stack and zeroed on drop, so a password's characters leave no
/// copy behind.
pub struct KeyText {
    buf: [u8; 64],
    len: usize,
}

impl KeyText {
    /// Like snprintf, `fill` returns the full length, NUL excluded, so a result
    /// that does not fit is None rather than cut mid-character.
    pub fn from_xkb(fill: impl FnOnce(&mut [u8]) -> i32) -> Option<KeyText> {
        let mut t = KeyText {
            buf: [0; 64],
            len: 0,
        };
        let len = usize::try_from(fill(&mut t.buf)).ok()?;
        if len == 0 || len >= t.buf.len() || std::str::from_utf8(&t.buf[..len]).is_err() {
            return None;
        }
        t.len = len;
        Some(t)
    }

    pub fn of_key(state: &xkb::State, code: Keycode) -> Option<KeyText> {
        KeyText::from_xkb(|buf| {
            // SAFETY: `state` is a live xkb state for the call; `buf` is
            // `buf.len()` writable bytes.
            unsafe {
                xkb::ffi::xkb_state_key_get_utf8(
                    state.get_raw_ptr(),
                    code.raw(),
                    buf.as_mut_ptr() as *mut libc::c_char,
                    buf.len(),
                )
            }
        })
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.buf[..self.len]).unwrap_or_default()
    }
}

impl Drop for KeyText {
    fn drop(&mut self) {
        self.buf.zeroize();
    }
}

pub fn from_keyboard(
    keyboard: &KeyboardHandle<State>,
    data: &mut State,
    code: Keycode,
) -> Option<EditKey> {
    let mods = keyboard.modifier_state();
    keyboard.with_xkb_state(data, |ctx| {
        let x = ctx.xkb().lock().unwrap();
        // SAFETY: the state is only read; no reference outlives the lock.
        let state = unsafe { x.state() };
        edit_key(state, code, &mods)
    })
}

/// The editing key `code` stands for under `state`, none under Super; a Ctrl chord on a non-Latin
/// layout also reads the key's Latin keysym (`Layouts::latin`).
pub fn edit_key(state: &xkb::State, code: Keycode, mods: &ModifiersState) -> Option<EditKey> {
    if mods.logo {
        return None;
    }
    let (ctrl, shift) = (mods.ctrl, mods.shift);
    let text = KeyText::of_key(state, code);
    let utf8 = text.as_ref().map(KeyText::as_str);
    let syms: Vec<u32> = state.key_get_syms(code).iter().map(|s| s.raw()).collect();
    let latin = ctrl.then(|| crate::keys::layouts(state).latin(code.raw(), &syms));
    (syms.into_iter().chain(latin.flatten())).find_map(|s| key_for(s, ctrl, shift, utf8))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn xkb_writes(s: &str) -> impl FnOnce(&mut [u8]) -> i32 {
        move |buf: &mut [u8]| {
            let n = s.len().min(buf.len() - 1);
            buf[..n].copy_from_slice(&s.as_bytes()[..n]);
            buf[n] = 0;
            s.len() as i32
        }
    }

    /// A keymap state on `layout`, its group `group` locked.
    pub(crate) fn on_layout(layout: &str, group: u32) -> xkb::State {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(&ctx, "evdev", "pc105", layout, "", None, 0)
            .expect("the keymap compiles");
        let mut state = xkb::State::new(&keymap);
        state.update_mask(0, 0, 0, 0, 0, group);
        state
    }

    /// A "us,ru" keymap with the ru group locked.
    pub(crate) fn russian() -> xkb::State {
        on_layout("us,ru", 1)
    }

    fn held(ctrl: bool, shift: bool, logo: bool) -> ModifiersState {
        ModifiersState {
            ctrl,
            shift,
            logo,
            ..ModifiersState::default()
        }
    }

    #[test]
    fn ctrl_c_on_the_russian_layout_copies_and_c_types_es() {
        let state = russian();
        let c = Keycode::new(46 + 8);
        assert_eq!(
            edit_key(&state, c, &held(true, false, false)),
            Some(EditKey::Copy)
        );
        assert_eq!(
            edit_key(&on_layout("ru", 0), c, &held(true, false, false)),
            Some(EditKey::Copy),
            "ru alone"
        );
        let z = Keycode::new(44 + 8);
        assert_eq!(
            edit_key(&state, z, &held(true, true, false)),
            Some(EditKey::Redo)
        );
        assert_eq!(
            edit_key(&state, c, &held(false, false, false)),
            Some(EditKey::Insert("с".into()))
        );
    }

    #[test]
    fn a_letter_under_super_edits_nothing() {
        let state = russian();
        let e = Keycode::new(18 + 8);
        assert_eq!(edit_key(&state, e, &held(false, false, true)), None);
        assert_eq!(edit_key(&state, e, &held(true, false, true)), None);
    }

    #[test]
    fn key_text_holds_what_fits() {
        let t = KeyText::from_xkb(xkb_writes("é")).expect("fits");
        assert_eq!(t.as_str(), "é");
        let t = KeyText::from_xkb(xkb_writes(&"é".repeat(31))).expect("62 bytes fit");
        assert_eq!(t.as_str(), "é".repeat(31));
    }

    #[test]
    fn key_text_drops_a_result_that_does_not_fit_or_is_empty() {
        assert!(KeyText::from_xkb(xkb_writes(&"é".repeat(32))).is_none());
        assert!(KeyText::from_xkb(xkb_writes("")).is_none());
        assert!(KeyText::from_xkb(|_| -1).is_none());
    }
}
