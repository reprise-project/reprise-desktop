//! Names ordered and matched as a folder lists and finds them: case and accents ignored, runs of
//! digits by value.

use icu_normalizer::properties::{
    CanonicalCompositionBorrowed, CanonicalDecompositionBorrowed, Decomposed,
};
use std::cmp::Ordering;
use std::ops::RangeInclusive;

/// Names compared by their [`fold`], each run of digits taken as a number ("img9" before
/// "img10"). Names equal that way compare with their accents (cafe before café), then by bytes,
/// so the order is total. A sort takes [`natural_key`] once per name instead.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    natural_key(a).cmp(&natural_key(b))
}

/// `name`'s place in [`natural_cmp`] order, for `sort_by_cached_key`.
pub fn natural_key(name: &str) -> NaturalKey {
    let folded = fold(name);
    let low = name.to_lowercase();
    let accented = match folded == low {
        true => Vec::new(),
        false => parts(&low),
    };
    NaturalKey(parts(&folded), accented, name.to_string())
}

fn parts(s: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if c.is_ascii_digit() {
            let n = rest.bytes().take_while(u8::is_ascii_digit).count();
            let digits = rest[..n].trim_start_matches('0');
            parts.push(Part::Number(digits.to_string()));
            rest = &rest[n..];
        } else {
            parts.push(Part::Char(c));
            rest = &rest[c.len_utf8()..];
        }
    }
    parts
}

/// `s` as names compare and match: lowercased, each letter without its accents ("Ärger" as
/// "arger", "Ø" as "o"). Letters of scripts whose marks change the letter stay whole, written
/// decomposed or not.
pub fn fold(s: &str) -> String {
    whole_letters(s).flat_map(fold_char).collect()
}

/// The chars of `s` with each decomposed letter of its own ([`own_letter_parts`]) composed, for
/// a walk that folds a char at a time and must take и with U+0306 as й.
pub fn whole_letters(s: &str) -> impl Iterator<Item = char> + '_ {
    let mut chars = s.chars().peekable();
    std::iter::from_fn(move || {
        let c = chars.next()?;
        let whole = chars.peek().and_then(|&mark| own_letter_of(c, mark));
        if whole.is_some() {
            chars.next();
        }
        Some(whole.unwrap_or(c))
    })
}

/// The letter of its own `base` and `mark` make (й for и and U+0306), if they make one.
pub fn own_letter_of(base: char, mark: char) -> Option<char> {
    match own_letter(base, mark) {
        true => CanonicalCompositionBorrowed::new().compose(base, mark),
        false => None,
    }
}

/// `c` as [`fold`] has it: nothing for an [`accent`] on its own.
pub fn fold_char(c: char) -> impl Iterator<Item = char> {
    c.to_lowercase().filter(|&l| !accent(l)).map(bare)
}

/// `c` without the accents its canonical decomposition adds, or the letter a stroke crosses.
fn bare(mut c: char) -> char {
    if c.is_ascii() {
        return c;
    }
    let table = CanonicalDecompositionBorrowed::new();
    loop {
        match table.decompose(c) {
            Decomposed::Singleton(s) => c = s,
            Decomposed::Expansion(base, mark) if accent(mark) && !own_letter(base, mark) => {
                c = base
            }
            _ => break,
        }
    }
    match c {
        'đ' => 'd',
        'ħ' => 'h',
        'ı' => 'i',
        'ł' => 'l',
        'ø' => 'o',
        'ŧ' => 't',
        'ς' => 'σ',
        c => c,
    }
}

/// The base and mark `c` decomposes into when they make a Cyrillic letter of its own (й as и and
/// U+0306): the decomposed spelling [`fold`] composes.
pub fn own_letter_parts(c: char) -> Option<(char, char)> {
    match CanonicalDecompositionBorrowed::new().decompose(c) {
        Decomposed::Expansion(base, mark) if own_letter(base, mark) => Some((base, mark)),
        _ => None,
    }
}

/// Whether `mark` on `base` makes a Cyrillic letter of its own (й, ё, ў, ї) rather than an
/// accent on it.
fn own_letter(base: char, mark: char) -> bool {
    ('\u{400}'..='\u{4ff}').contains(&base) && matches!(mark, '\u{306}' | '\u{308}')
}

/// The Combining Diacritical Marks blocks: the accents [`fold`] drops. Other scripts' marks (a
/// virama, a Thai tone mark, kana's voicing marks) stay, as they change the letter.
pub const ACCENTS: [RangeInclusive<char>; 5] = [
    '\u{300}'..='\u{36f}',
    '\u{1ab0}'..='\u{1aff}',
    '\u{1dc0}'..='\u{1dff}',
    '\u{20d0}'..='\u{20ff}',
    '\u{fe20}'..='\u{fe2f}',
];

pub fn accent(c: char) -> bool {
    ACCENTS.iter().any(|r| r.contains(&c))
}

/// The folded name as characters and digit runs; then the lowercased name the same way, empty
/// when it has no accents so a bare name sorts before its accented twins; then the name itself.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NaturalKey(Vec<Part>, Vec<Part>, String);

/// A character, or a run of ASCII digits with its leading zeros dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Char(char),
    Number(String),
}

impl Ord for Part {
    /// Numbers by value (a longer run is bigger). A digit run against a character sorts as its
    /// first digit would: no other character falls between `0` and `9`.
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Part::Number(x), Part::Number(y)) => x.len().cmp(&y.len()).then_with(|| x.cmp(y)),
            (Part::Number(_), Part::Char(d)) => '0'.cmp(d),
            (Part::Char(c), Part::Number(_)) => c.cmp(&'0'),
            (Part::Char(c), Part::Char(d)) => c.cmp(d),
        }
    }
}

impl PartialOrd for Part {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_sort_ignoring_case_with_numbers_by_value() {
        let mut names = vec![
            "img10.jpg",
            "Img2.jpg",
            "beach.png",
            "img2.jpg",
            "Zoo.bmp",
            "img002.jpg",
            "apple.jpg",
        ];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            [
                "apple.jpg",
                "beach.png",
                "Img2.jpg",
                "img002.jpg",
                "img2.jpg",
                "img10.jpg",
                "Zoo.bmp"
            ]
        );
    }

    #[test]
    fn a_digit_run_sorts_against_a_character_as_its_digits_do() {
        let mut names = vec!["a~", "a10", "a-", "a", "a9z", "a9"];
        names.sort_by_cached_key(|n| natural_key(n));
        assert_eq!(names, ["a", "a-", "a9", "a9z", "a10", "a~"]);
    }

    #[test]
    fn accented_letters_sort_with_their_bare_letter_and_after_it() {
        let mut names = vec![
            "Zebra",
            "café",
            "Ünïcödé",
            "apple",
            "Øl",
            "cafg",
            "Ärger",
            "b",
            "cafe",
        ];
        names.sort_by_cached_key(|n| natural_key(n));
        assert_eq!(
            names,
            [
                "apple",
                "Ärger",
                "b",
                "cafe",
                "café",
                "cafg",
                "Øl",
                "Ünïcödé",
                "Zebra"
            ]
        );
    }

    #[test]
    fn accented_names_keep_numbers_by_value_and_other_scripts_after_latin() {
        let mut names = vec!["日本語.txt", "Étape 10", "zz", "étape 9", "Etape 2"];
        names.sort_by_cached_key(|n| natural_key(n));
        assert_eq!(
            names,
            ["Etape 2", "étape 9", "Étape 10", "zz", "日本語.txt"]
        );
    }

    #[test]
    fn cyrillic_letters_with_a_breve_or_diaeresis_sort_as_their_own_letters() {
        let mut names = vec!["Йод", "Ирина", "Иван"];
        names.sort_by_cached_key(|n| natural_key(n));
        assert_eq!(names, ["Иван", "Ирина", "Йод"]);
        assert_eq!(fold("Ёж ў ї"), "ёж ў ї");
        assert_eq!(fold("И\u{306}од"), fold("Йод"), "a decomposed й");
        assert_eq!(fold("е\u{308}ж"), fold("ёж"), "a decomposed ё");
        assert_eq!(fold("Сто́л"), "стол", "a stress mark still goes");
    }

    #[test]
    fn a_final_sigma_folds_as_sigma() {
        assert_eq!(fold("ΟΔΟΣ"), fold("οδος"));
    }

    #[test]
    fn fold_drops_accents_and_case_but_keeps_other_scripts_letters() {
        assert_eq!(fold("Ünïcödé Ordner"), "unicode ordner");
        assert_eq!(fold("O\u{308}degaard"), "odegaard", "a decomposed name");
        assert_eq!(fold("Łódź Øresund"), "lodz oresund");
        assert_eq!(fold("Ἀθῆναι"), "αθηναι");
        assert_eq!(fold("한국 がぎ क़"), "한국 がぎ क़");
    }
}
