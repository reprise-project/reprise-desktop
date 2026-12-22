//! Dead keys and the Compose key for the login and lock screens and the focused
//! client's text input: one xkb compose table from the user's locale (and
//! `~/.XCompose`), and a state fed one keysym per press.

use smithay::input::keyboard::xkb::{self, compose};

use crate::editkeys::KeyText;
use crate::keys;

pub struct Compose {
    state: compose::State,
}

pub enum Fed<T> {
    Plain,
    /// The press started or continued a sequence, or ended one that types nothing.
    Swallowed,
    Composed(T),
    /// The press fits no sequence, and the one it broke is over.
    Cancelled,
}

/// A login or lock screen field's composed text, for [`Compose::feed`].
pub fn key_text(state: &compose::State) -> Option<KeyText> {
    KeyText::from_xkb(|buf| {
        // SAFETY: `state` is live for the call; `buf` is `buf.len()` writable bytes.
        unsafe {
            xkb::ffi::compose::xkb_compose_state_get_utf8(
                state.get_raw_ptr(),
                buf.as_mut_ptr() as *mut libc::c_char,
                buf.len(),
            )
        }
    })
}

/// The composed text, however long `~/.XCompose` makes it; empty for a sequence that types none.
fn whole_text(state: &compose::State) -> Option<String> {
    let read = |buf: *mut libc::c_char, len: usize| {
        // SAFETY: `state` is live for the call, which writes at most `len` bytes at `buf`; with a
        // `len` of 0 it writes none and only tells the length.
        let n =
            unsafe { xkb::ffi::compose::xkb_compose_state_get_utf8(state.get_raw_ptr(), buf, len) };
        usize::try_from(n).ok()
    };
    let len = read(std::ptr::null_mut(), 0)?;
    let mut buf = vec![0u8; len + 1];
    read(buf.as_mut_ptr().cast(), buf.len())?;
    buf.truncate(len);
    String::from_utf8(buf).ok()
}

fn locale(var: impl Fn(&str) -> Option<String>) -> String {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .find_map(|v| var(v).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "C".into())
}

impl Compose {
    /// The user's table; None when the locale has no Compose file (every press is then `Fed::Plain`).
    pub fn table_from_locale() -> Option<compose::Table> {
        let locale = locale(|v| std::env::var(v).ok());
        if locale.contains('\0') {
            return None;
        }
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        compose::Table::new_from_locale(&ctx, locale.as_ref(), compose::COMPILE_NO_FLAGS).ok()
    }

    /// A state of its own over `table`, with no sequence begun.
    pub fn over(table: &compose::Table) -> Compose {
        Compose {
            state: compose::State::new(table, compose::STATE_NO_FLAGS),
        }
    }

    /// Modifiers are plain and leave the sequence as it was. `text` reads a finished one's text.
    pub fn feed<T>(&mut self, sym: u32, text: fn(&compose::State) -> Option<T>) -> Fed<T> {
        if self.state.feed(sym.into()) == compose::FeedResult::Ignored {
            return Fed::Plain;
        }
        match self.state.status() {
            compose::Status::Nothing => Fed::Plain,
            compose::Status::Composed => {
                let text = text(&self.state);
                self.state.reset();
                text.map_or(Fed::Swallowed, Fed::Composed)
            }
            compose::Status::Cancelled => {
                self.state.reset();
                Fed::Cancelled
            }
            compose::Status::Composing => Fed::Swallowed,
        }
    }
}

/// A client's sequence, which loses none of its keys.
pub struct ClientCompose {
    compose: Compose,
    /// The keysyms of the sequence begun.
    begun: Vec<u32>,
}

impl ClientCompose {
    pub fn over(table: &compose::Table) -> ClientCompose {
        ClientCompose {
            compose: Compose::over(table),
            begun: Vec::new(),
        }
    }

    /// What the press `sym` types through the text input, and whether the sequence took the key.
    /// A key that fits no sequence goes on to the client after the accents of the one it broke;
    /// Backspace and Escape only end it, and one the Compose key began types nothing.
    pub fn press(&mut self, sym: u32) -> (String, bool) {
        match self.compose.feed(sym, whole_text) {
            Fed::Plain => (String::new(), false),
            Fed::Swallowed => {
                self.begun.push(sym);
                (String::new(), true)
            }
            Fed::Composed(text) => {
                self.begun.clear();
                (text, true)
            }
            Fed::Cancelled => {
                let begun = std::mem::take(&mut self.begun);
                if matches!(sym, keys::KEY_BackSpace | keys::KEY_Escape) {
                    return (String::new(), true);
                }
                let mut text = match begun.first() {
                    Some(&keys::KEY_Multi_key) => String::new(),
                    _ => begun.into_iter().filter_map(spacing).collect(),
                };
                // The key may begin a sequence of its own.
                let (more, took) = self.press(sym);
                text.push_str(&more);
                (text, took)
            }
        }
    }
}

/// The character a key of a sequence stands for by itself: a dead key's accent, else what it types.
fn spacing(sym: u32) -> Option<char> {
    Some(match sym {
        keys::KEY_dead_grave => '`',
        keys::KEY_dead_acute => '´',
        keys::KEY_dead_circumflex => '^',
        keys::KEY_dead_tilde => '~',
        keys::KEY_dead_macron => '¯',
        keys::KEY_dead_breve => '˘',
        keys::KEY_dead_abovedot => '˙',
        keys::KEY_dead_diaeresis => '¨',
        keys::KEY_dead_abovering => '˚',
        keys::KEY_dead_doubleacute => '˝',
        keys::KEY_dead_caron => 'ˇ',
        keys::KEY_dead_cedilla => '¸',
        keys::KEY_dead_ogonek => '˛',
        keys::KEY_dead_iota => 'ͺ',
        keys::KEY_dead_voiced_sound => '゛',
        keys::KEY_dead_semivoiced_sound => '゜',
        keys::KEY_dead_abovecomma => 'ʼ',
        keys::KEY_dead_abovereversedcomma => 'ʽ',
        keys::KEY_dead_hook => 'ˀ',
        keys::KEY_dead_stroke => '/',
        keys::KEY_dead_belowcomma => ',',
        _ => return char::from_u32(xkb::keysym_to_utf32(sym.into())).filter(|c| !c.is_control()),
    })
}

#[cfg(test)]
pub(crate) fn table_of(text: &str) -> compose::Table {
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    compose::Table::new_from_buffer(
        &ctx,
        text,
        "C",
        compose::FORMAT_TEXT_V1,
        compose::COMPILE_NO_FLAGS,
    )
    .expect("the table compiles")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(text: &str) -> Compose {
        Compose::over(&table_of(text))
    }

    const ACUTE: &str = "<dead_acute> <e> : \"é\" eacute\n";

    fn fed(c: &mut Compose, sym: u32) -> String {
        match c.feed(sym, key_text) {
            Fed::Plain => String::new(),
            Fed::Swallowed => "-".into(),
            Fed::Cancelled => "x".into(),
            Fed::Composed(t) => t.as_str().into(),
        }
    }

    #[test]
    fn a_dead_key_then_a_letter_types_the_composed_letter() {
        let mut c = table(ACUTE);
        assert_eq!(fed(&mut c, keys::KEY_dead_acute), "-");
        assert_eq!(fed(&mut c, keys::KEY_Shift_L), "");
        assert_eq!(fed(&mut c, keys::KEY_e), "é");
        assert_eq!(fed(&mut c, keys::KEY_e), "");
    }

    #[test]
    fn a_key_outside_the_sequence_cancels_it_and_types_nothing() {
        let mut c = table(ACUTE);
        fed(&mut c, keys::KEY_dead_acute);
        assert_eq!(fed(&mut c, keys::KEY_x), "x");
        assert_eq!(fed(&mut c, keys::KEY_x), "");
    }

    /// What a client's text input hears of the presses `syms`, and which keys reach the client.
    fn pressed(c: &mut ClientCompose, syms: &[u32]) -> (String, Vec<u32>) {
        let (mut text, mut through) = (String::new(), Vec::new());
        for &sym in syms {
            let (t, took) = c.press(sym);
            text.push_str(&t);
            if !took {
                through.push(sym);
            }
        }
        (text, through)
    }

    #[test]
    fn a_key_that_breaks_a_clients_sequence_follows_its_accents() {
        use keys::*;
        let table = table_of(
            "<dead_acute> <e> : \"é\"\n<dead_diaeresis> <apostrophe> <space> : \"΅\"\n\
             <Multi_key> <apostrophe> <e> : \"é\"\n",
        );
        let cases: [(&[u32], &str, &[u32]); 12] = [
            (&[KEY_dead_acute, KEY_t], "´", &[KEY_t]),
            (
                &[KEY_dead_acute, KEY_Shift_L, KEY_T],
                "´",
                &[KEY_Shift_L, KEY_T],
            ),
            (&[KEY_dead_acute, KEY_Return], "´", &[KEY_Return]),
            (&[KEY_dead_acute, KEY_Tab], "´", &[KEY_Tab]),
            (&[KEY_dead_acute, KEY_Left], "´", &[KEY_Left]),
            (&[KEY_dead_acute, KEY_BackSpace], "", &[]),
            (&[KEY_dead_acute, KEY_Escape], "", &[]),
            (&[KEY_dead_diaeresis, KEY_apostrophe, KEY_t], "¨'", &[KEY_t]),
            (&[KEY_dead_diaeresis, KEY_dead_acute, KEY_e], "¨é", &[]),
            (
                &[KEY_dead_acute, KEY_Multi_key, KEY_apostrophe, KEY_e],
                "´é",
                &[],
            ),
            (&[KEY_Multi_key, KEY_t], "", &[KEY_t]),
            (
                &[KEY_Multi_key, KEY_apostrophe, KEY_Return],
                "",
                &[KEY_Return],
            ),
        ];
        for (syms, text, through) in cases {
            let mut c = ClientCompose::over(&table);
            let got = pressed(&mut c, syms);
            assert_eq!(got, (text.into(), through.to_vec()), "{syms:x?}");
            assert_eq!(pressed(&mut c, &[KEY_e]).1, [KEY_e], "{syms:x?} is over");
        }
    }

    #[test]
    fn a_long_text_from_the_table_reaches_a_client_whole() {
        let long = "é".repeat(100);
        let table = table_of(&format!("<dead_acute> <e> : \"{long}\"\n"));
        let mut c = ClientCompose::over(&table);
        let got = pressed(&mut c, &[keys::KEY_dead_acute, keys::KEY_e]);
        assert_eq!(got, (long, vec![]));
    }

    #[test]
    fn the_locale_comes_from_lc_all_then_lc_ctype_then_lang() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |v: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == v)
                    .map(|(_, s)| s.to_string())
            }
        };
        assert_eq!(
            locale(env(&[("LANG", "de_DE.UTF-8"), ("LC_CTYPE", "fr_FR.UTF-8")])),
            "fr_FR.UTF-8"
        );
        assert_eq!(
            locale(env(&[("LC_ALL", ""), ("LANG", "de_DE.UTF-8")])),
            "de_DE.UTF-8"
        );
        assert_eq!(locale(env(&[])), "C");
    }
}
