//! Which keysym a chord reads on a key, so a shortcut has a key on every keyboard layout.

use crate::keycap::key_char;
use crate::textedit::keysym;

/// The xkb codes of the keys that type a sign, a digit or a letter, from 1 to slash.
const TYPING_KEYS: std::ops::RangeInclusive<u32> = 10..=61;
const ABOVE_TAB: u32 = 49;
const LEFT_OF_BACKSPACE: u32 = 21;
const LETTER_KEYS: std::ops::RangeInclusive<u32> = 24..=58;
/// Latin layouts have 19 letters or more on [`LETTER_KEYS`], Bengali and Gujarati ones a lone z.
const LATIN_LETTERS: usize = 10;

/// The configured layouts of a keymap. `sym` is the keysym of (xkb key code, layout, shift level).
pub struct Layouts<F> {
    pub active: u32,
    pub count: u32,
    pub sym: F,
}

fn letter(sym: u32) -> bool {
    (0x61..=0x7a).contains(&sym)
}

/// An ASCII sign, digit or letter.
fn ascii(sym: u32) -> bool {
    (0x21..=0x7e).contains(&sym)
}

/// The key's keysym on the US layout, without Shift.
fn us_key(code: u32) -> Option<u32> {
    let row = |first: u32, keys: &[u8]| {
        let at = code.checked_sub(first)?;
        keys.get(at as usize).map(|&c| c.into())
    };
    row(10, b"1234567890-=")
        .or_else(|| row(24, b"qwertyuiop[]"))
        .or_else(|| row(38, b"asdfghjkl;'`"))
        .or_else(|| row(51, b"\\zxcvbnm,./"))
}

impl<F: Fn(u32, u32, u32) -> Option<u32>> Layouts<F> {
    fn typed(&self, code: u32) -> Option<u32> {
        (self.sym)(code, self.active, 0)
    }

    fn is_latin(&self, layout: u32) -> bool {
        let letters = LETTER_KEYS.filter(|&c| (self.sym)(c, layout, 0).is_some_and(letter));
        letters.count() >= LATIN_LETTERS
    }

    pub fn any_latin(&self) -> bool {
        (0..self.count).any(|l| self.is_latin(l))
    }

    /// The Latin keysym of a key that types `syms` on a non-Latin layout: the first Latin layout's,
    /// else the US one's.
    pub fn latin(&self, code: u32, syms: &[u32]) -> Option<u32> {
        let latin_char = |c: char| {
            c < '\u{250}'
                || ('\u{1e00}'..='\u{1eff}').contains(&c)
                || ('\u{2c60}'..='\u{2c7f}').contains(&c)
                || ('\u{a720}'..='\u{a7ff}').contains(&c)
        };
        let mut chars = syms.iter().filter_map(|&s| key_char(s));
        let c = chars.find(|c| !c.is_control())?;
        let sign = !c.is_alphanumeric() && !self.is_latin(self.active);
        if !sign && (!c.is_alphabetic() || latin_char(c)) {
            return None;
        }
        let mut latin = (0..self.count).filter(|&l| self.is_latin(l)).peekable();
        let key = if latin.peek().is_some() {
            latin.find_map(|l| (self.sym)(code, l, 0).filter(|&s| ascii(s)))
        } else {
            us_key(code)
        }?;
        // The Bulgarian Q types a comma and reads as q; the Russian slash key keeps its period.
        (letter(key) || !c.is_ascii()).then_some(key)
    }

    /// The keysym a Ctrl, Alt or Super chord reads on a key that types another sign, `syms`, so
    /// `Super+1` works where the digits need Shift.
    pub fn stands_for(&self, code: u32, syms: &[u32]) -> Option<u32> {
        let types = |sym| syms.contains(&sym);
        let ch = |c: u8| Some(u32::from(c));
        match code {
            10..=18 => Some(u32::from(b'1') + (code - 10)),
            19 => ch(b'0'),
            _ if types(b'+'.into()) || types(keysym::KP_ADD) => ch(b'='),
            _ if types(keysym::KP_SUBTRACT) => ch(b'-'),
            LEFT_OF_BACKSPACE if !self.types_equal() => ch(b'='),
            _ => self
                .latin(code, syms)
                .or_else(|| (self.sym)(code, self.active, 1).filter(|&s| s == u32::from(b'.'))),
        }
    }

    /// Whether a key of the main block already stands for `equal` without Shift.
    fn types_equal(&self) -> bool {
        TYPING_KEYS.into_iter().any(|key| match self.typed(key) {
            Some(s) if s == u32::from(b'=') => true,
            Some(s) => s == u32::from(b'+') && key > 19,
            None => false,
        })
    }

    /// The key that stands for the sign `sym` without typing it.
    pub fn key_standing_for(&self, sym: u32) -> Option<u32> {
        TYPING_KEYS.into_iter().find(|&key| {
            self.typed(key).is_some_and(|t| t != sym && self.stands_for(key, &[t]) == Some(sym))
        })
    }

    /// What a chord on the key reads before the sign `sym` it types, where another key stands for
    /// that sign: `grave` for the 0 of the Hungarian key above Tab, q for the comma of Bulgarian.
    pub fn before_sign(&self, code: u32, sym: u32) -> Option<u32> {
        if !ascii(sym) {
            return None;
        }
        let place = match code {
            ABOVE_TAB => u32::from(b'`'),
            LEFT_OF_BACKSPACE if !self.types_equal() => u32::from(b'='),
            _ => self.latin(code, &[sym]).filter(|&s| letter(s))?,
        };
        (place != sym && self.key_standing_for(sym).is_some()).then_some(place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const US: [&str; 2] = ["qwertyuiop[]", "zxcvbnm,./"];
    const FR: [&str; 2] = ["azertyuiop^$", "wxcvbn,;:!"];
    const RU: [&str; 2] = ["йцукенгшщзхъ", "ячсмитьбю."];
    const BG: [&str; 2] = [",уеишщксдзц;", "юйъэфхпрлб"];
    /// Types one Latin letter, as the Bengali layout does.
    const BENGALI: [&str; 2] = ["\u{9cc}\u{9c8}\u{9be}", "z\u{982}"];

    /// `rows`: each layout's keys from Q and from Z on, the last layout active.
    fn latin(code: u32, typed: char, rows: &[[&str; 2]]) -> Option<char> {
        let to_sym = |c: char| match u32::from(c) {
            c @ 0..=0xff => c,
            c => 0x0100_0000 + c,
        };
        let layouts = Layouts {
            active: rows.len() as u32 - 1,
            count: rows.len() as u32,
            sym: |code: u32, layout: u32, _| {
                let [upper, lower] = rows[layout as usize];
                let (row, first) = if code < 50 { (upper, 24) } else { (lower, 52) };
                let at = code.checked_sub(first)?;
                row.chars().nth(at as usize).map(to_sym)
            },
        };
        layouts.latin(code, &[to_sym(typed)]).and_then(char::from_u32)
    }

    #[test]
    fn a_non_latin_key_reads_the_first_latin_layout_or_the_us_one() {
        assert_eq!(latin(24, 'й', &[US, RU]), Some('q'));
        assert_eq!(latin(24, 'й', &[RU, FR, US, RU]), Some('a'));
        assert_eq!(latin(59, 'б', &[US, RU]), Some(','));
        assert_eq!(latin(24, 'й', &[RU]), Some('q'));
        assert_eq!(latin(24, 'й', &[BG, RU]), Some('q'), "no comma of the BG Q");
        assert_eq!(latin(24, '\u{9cc}', &[BENGALI]), Some('q'));
        assert_eq!(latin(51, 'ъ', &[RU]), Some('\\'));
        assert_eq!(latin(61, 'ё', &[RU]), Some('/'));
        assert_eq!(latin(36, 'й', &[RU]), None, "no key that types");
        assert_eq!(latin(59, '\u{60c}', &[US, RU]), Some(','), "Arabic comma");
    }

    #[test]
    fn a_sign_reads_as_a_letter_only_on_a_non_latin_layout() {
        assert_eq!(latin(24, ',', &[US, BG]), Some('q'));
        assert_eq!(latin(24, ',', &[BG]), Some('q'));
        assert_eq!(latin(61, '.', &[RU]), None, "the US key is no letter");
        assert_eq!(latin(24, '\'', &[US, FR]), None);
        assert_eq!(latin(24, 'é', &[US, FR]), None);
        assert_eq!(latin(11, '2', &[RU]), None);
        assert_eq!(latin(24, '\t', &[RU]), None);
    }
}
