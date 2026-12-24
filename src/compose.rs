//! Dead keys and the Compose key for the login and lock screens, Reprise's own fields and the
//! focused client's text input: one xkb compose table from the user's locale (and `~/.XCompose`),
//! and a state for each, fed one keysym per press ([`reprisekit::compose`]).

use reprisekit::compose::{Fed, Press, Sequence};
use smithay::input::keyboard::xkb::{self, compose};
use zeroize::Zeroizing;

/// The composed text, however long `~/.XCompose` makes it; empty for a sequence that types none.
fn whole_text(state: &compose::State) -> Zeroizing<String> {
    let read = |buf: *mut libc::c_char, len: usize| {
        // SAFETY: `state` is live for the call, which writes at most `len` bytes at `buf`; with a
        // `len` of 0 it writes none and only tells the length.
        let n =
            unsafe { xkb::ffi::compose::xkb_compose_state_get_utf8(state.get_raw_ptr(), buf, len) };
        usize::try_from(n).unwrap_or(0)
    };
    let len = read(std::ptr::null_mut(), 0);
    let mut buf = vec![0u8; len + 1];
    read(buf.as_mut_ptr().cast(), buf.len());
    buf.truncate(len);
    Zeroizing::new(String::from_utf8(buf).unwrap_or_default())
}

fn locale(var: impl Fn(&str) -> Option<String>) -> String {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .find_map(|v| var(v).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "C".into())
}

/// The user's table; None when the locale has no Compose file, and nothing then composes.
pub fn table_from_locale() -> Option<compose::Table> {
    let locale = locale(|v| std::env::var(v).ok());
    if locale.contains('\0') {
        return None;
    }
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    compose::Table::new_from_locale(&ctx, locale.as_ref(), compose::COMPILE_NO_FLAGS).ok()
}

/// One field's sequence over the user's table.
pub struct Compose {
    state: compose::State,
    sequence: Sequence,
}

impl Compose {
    pub fn over(table: &compose::Table) -> Compose {
        Compose {
            state: compose::State::new(table, compose::STATE_NO_FLAGS),
            sequence: Sequence::default(),
        }
    }

    /// The press `sym`, with no Ctrl, Alt or Super held: a chord begins no sequence.
    pub fn press(&mut self, sym: u32) -> Press {
        let state = &mut self.state;
        self.sequence.press(sym, &mut |sym| feed(state, sym))
    }

    /// [`Sequence::chord`]. The login and lock screens never call it: a password typed there comes
    /// out the same whatever chord is pressed in between.
    pub fn chord(&mut self, sym: u32, secret: bool) {
        if self.sequence.chord(sym, secret) {
            self.state.reset();
        }
    }

    /// The keyboard turned to another field.
    pub fn end(&mut self) {
        self.state.reset();
        self.sequence.end();
    }
}

fn feed(state: &mut compose::State, sym: u32) -> Fed {
    if state.feed(sym.into()) == compose::FeedResult::Ignored {
        return Fed::Plain;
    }
    let fed = match state.status() {
        compose::Status::Nothing => return Fed::Plain,
        compose::Status::Composing => return Fed::Waiting,
        compose::Status::Composed => Fed::Composed(whole_text(state)),
        compose::Status::Cancelled => Fed::Cancelled,
    };
    state.reset();
    fed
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
    use crate::keys;

    /// What a field hears of the presses `syms`: composed text, and the keys that keep their own use.
    fn pressed(c: &mut Compose, syms: &[u32]) -> (String, Vec<u32>) {
        let (mut text, mut through) = (String::new(), Vec::new());
        for &sym in syms {
            let press = c.press(sym);
            text.push_str(&press.text);
            if !press.took {
                through.push(sym);
            }
        }
        (text, through)
    }

    #[test]
    fn a_key_that_breaks_a_sequence_follows_its_accents() {
        use keys::*;
        let table = table_of(
            "<dead_acute> <e> : \"é\"\n<dead_diaeresis> <apostrophe> <space> : \"΅\"\n\
             <Multi_key> <apostrophe> <e> : \"é\"\n",
        );
        let cases: [(&[u32], &str, &[u32]); 13] = [
            (&[KEY_dead_acute, KEY_Shift_L, KEY_e], "é", &[KEY_Shift_L]),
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
            let mut c = Compose::over(&table);
            let got = pressed(&mut c, syms);
            assert_eq!(got, (text.into(), through.to_vec()), "{syms:x?}");
            assert_eq!(pressed(&mut c, &[KEY_e]).1, [KEY_e], "{syms:x?} is over");
        }
    }

    #[test]
    fn a_sequence_that_types_nothing_leaves_no_accent_behind() {
        use keys::*;
        let mut c = Compose::over(&table_of(
            "<dead_acute> <e> : \"\"\n<dead_acute> <a> : \"á\"\n",
        ));
        let got = pressed(&mut c, &[KEY_dead_acute, KEY_e, KEY_dead_acute, KEY_t]);
        assert_eq!(got, ("´".into(), vec![KEY_t]));
    }

    #[test]
    fn a_chord_drops_an_accent_or_a_compose_sequence_but_not_in_a_password_field() {
        use keys::*;
        let table = table_of("<dead_acute> <e> : \"é\"\n<Multi_key> <apostrophe> <e> : \"é\"\n");
        for begun in [&[KEY_dead_acute][..], &[KEY_Multi_key, KEY_apostrophe]] {
            for (secret, after) in [(false, ("", vec![KEY_e])), (true, ("é", vec![]))] {
                let mut c = Compose::over(&table);
                pressed(&mut c, begun);
                c.chord(KEY_a, secret);
                let (text, through) = pressed(&mut c, &[KEY_e]);
                assert_eq!((text.as_str(), through), after, "{begun:x?} {secret}");
            }
        }
    }

    #[test]
    fn a_sequence_ended_by_its_field_types_nothing_later() {
        use keys::*;
        let mut c = Compose::over(&table_of("<dead_acute> <e> : \"é\"\n"));
        pressed(&mut c, &[KEY_dead_acute]);
        c.end();
        assert_eq!(pressed(&mut c, &[KEY_e]), (String::new(), vec![KEY_e]));
    }

    #[test]
    fn a_long_text_from_the_table_is_typed_whole() {
        let long = "é".repeat(100);
        let table = table_of(&format!("<dead_acute> <e> : \"{long}\"\n"));
        let mut c = Compose::over(&table);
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
