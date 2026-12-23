//! A dead key or Compose sequence in a text field, which loses none of its keys. The host keeps the
//! compose table and its state and tells what that makes of each press ([`Fed`]); [`Sequence`]
//! says what the field then types. Nothing here is `Debug`: the keys may be a password's.

use zeroize::{Zeroize, Zeroizing};

use crate::textedit::keysym;

/// The longest sequence libxkbcommon reads from a table.
const LONGEST: usize = 10;

/// What the compose state makes of a press.
pub enum Fed {
    /// No part of a sequence. A modifier leaves one begun as it was.
    Plain,
    /// The press began or went on with a sequence.
    Waiting,
    /// The press ended a sequence, which types this, maybe nothing.
    Composed(Zeroizing<String>),
    /// The press fits no sequence, and the one it broke is over.
    Cancelled,
}

/// What a press comes to.
#[derive(Default)]
pub struct Press {
    /// Typed first.
    pub text: Zeroizing<String>,
    /// The sequence took the key, which then does nothing of its own.
    pub took: bool,
}

/// The keysyms of the sequence begun, wiped as it ends.
#[derive(Default)]
pub struct Sequence(Zeroizing<Vec<u32>>);

impl Sequence {
    /// The press `sym`, which `feed` hands to the compose state. A key that fits no sequence keeps
    /// its own use, after the accents of the one it broke; Backspace and Escape only end it, and
    /// one the Compose key began types nothing.
    pub fn press(&mut self, sym: u32, feed: &mut dyn FnMut(u32) -> Fed) -> Press {
        let took = |text| Press { text, took: true };
        match feed(sym) {
            Fed::Plain => Press::default(),
            Fed::Waiting => {
                // Room for the whole sequence, so it never moves and leaves a copy.
                if self.0.is_empty() {
                    self.0.reserve_exact(LONGEST);
                }
                self.0.push(sym);
                took(Zeroizing::default())
            }
            Fed::Composed(text) => {
                self.end();
                took(text)
            }
            Fed::Cancelled if matches!(sym, keysym::BACKSPACE | keysym::ESCAPE) => {
                self.end();
                took(Zeroizing::default())
            }
            Fed::Cancelled => {
                let accents = self.accents();
                self.end();
                // The key may begin a sequence of its own.
                let Press { text, took } = self.press(sym, feed);
                let mut all = Zeroizing::new(String::with_capacity(accents.len() + text.len()));
                all.push_str(&accents);
                all.push_str(&text);
                Press { text: all, took }
            }
        }
    }

    /// Forget a sequence begun; the host resets its compose state with it.
    pub fn end(&mut self) {
        self.0.zeroize();
    }

    fn accents(&self) -> Zeroizing<String> {
        let mut out = Zeroizing::new(String::with_capacity(LONGEST * 4));
        if self.0.first() != Some(&MULTI_KEY) {
            out.extend(self.0.iter().filter_map(|&sym| spacing(sym)));
        }
        out
    }
}

/// The Compose key's keysym.
const MULTI_KEY: u32 = 0xff20;

/// The dead keys' keysyms, `dead_grave` to `dead_longsolidusoverlay`.
const DEAD_KEYS: std::ops::RangeInclusive<u32> = 0xfe50..=0xfe93;

/// Whether keysym `sym` is a dead key or the Compose key.
pub fn begins(sym: u32) -> bool {
    sym == MULTI_KEY || DEAD_KEYS.contains(&sym)
}

/// Whether keysym `sym` is part of what a field's text is made of, which a password field's host
/// tells no one.
pub fn makes_text(sym: u32) -> bool {
    begins(sym) || crate::keycap::typed_char(sym).is_some()
}

/// The dead keys' keysyms and the accents they stand for.
#[rustfmt::skip]
const ACCENTS: [(u32, char); 21] = [
    (0xfe50, '`'), // grave
    (0xfe51, '´'), // acute
    (0xfe52, '^'), // circumflex
    (0xfe53, '~'), // tilde
    (0xfe54, '¯'), // macron
    (0xfe55, '˘'), // breve
    (0xfe56, '˙'), // abovedot
    (0xfe57, '¨'), // diaeresis
    (0xfe58, '˚'), // abovering
    (0xfe59, '˝'), // doubleacute
    (0xfe5a, 'ˇ'), // caron
    (0xfe5b, '¸'), // cedilla
    (0xfe5c, '˛'), // ogonek
    (0xfe5d, 'ͺ'), // iota
    (0xfe5e, '゛'), // voiced_sound
    (0xfe5f, '゜'), // semivoiced_sound
    (0xfe61, 'ˀ'), // hook
    (0xfe63, '/'), // stroke
    (0xfe64, 'ʼ'), // abovecomma
    (0xfe65, 'ʽ'), // abovereversedcomma
    (0xfe6e, ','), // belowcomma
];

/// The character a key of a sequence stands for by itself: a dead key's accent, else what it types.
fn spacing(sym: u32) -> Option<char> {
    (ACCENTS.iter().find(|(dead, _)| *dead == sym))
        .map(|&(_, accent)| accent)
        .or_else(|| crate::keycap::typed_char(sym))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEAD_ACUTE: u32 = 0xfe51;

    #[test]
    fn a_broken_sequence_types_its_keys_and_forgets_them() {
        for (began, accents) in [(DEAD_ACUTE, "´'"), (MULTI_KEY, "")] {
            let mut s = Sequence::default();
            for sym in [began, 0x27] {
                assert!(s.press(sym, &mut |_| Fed::Waiting).took);
            }
            let mut fed = [Fed::Plain, Fed::Cancelled].into_iter().rev();
            let press = s.press(0x74, &mut |_| fed.next().expect("fed again once"));
            assert_eq!((press.text.as_str(), press.took), (accents, false));
            assert!(s.0.is_empty());
        }
    }

    #[test]
    fn a_password_field_tells_no_one_of_letters_and_dead_keys() {
        for sym in [0x61, DEAD_ACUTE, MULTI_KEY] {
            assert!(makes_text(sym), "{sym:x}");
        }
        for sym in [keysym::RETURN, keysym::LEFT, keysym::SHIFT_L] {
            assert!(!makes_text(sym), "{sym:x}");
        }
    }
}
