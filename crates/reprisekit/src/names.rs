//! Names as a folder sorts and finds them: case and accents ignored, runs of digits by value.

use icu_normalizer::properties::{
    CanonicalCompositionBorrowed, CanonicalDecompositionBorrowed, Decomposed,
};
use icu_normalizer::{ComposingNormalizerBorrowed, Composition};
use std::cmp::Ordering;
use std::ops::RangeInclusive;

/// The first letter only.
pub fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// `text` of another program as a box shows it: a capital and a full stop, neither for an empty one.
pub fn sentence(text: &str) -> String {
    let s = capitalised(text.trim());
    if s.is_empty() || s.ends_with(['.', '!', '?']) { s } else { s + "." }
}

/// By [`fold`], digit runs as numbers ("img9" before "img10"), then by accents, then by bytes, so
/// the order is total. A sort takes [`natural_key`] once per name instead.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    natural_key(a).cmp(&natural_key(b))
}

/// [`natural_cmp`]'s order, for `sort_by_cached_key`.
pub fn natural_key(name: &str) -> NaturalKey {
    let folded = fold(name);
    let low = name.to_lowercase();
    let accented = match folded == low {
        true => Vec::new(),
        false => parts(&low),
    };
    NaturalKey(parts(&folded), accented, name.to_string())
}

/// [`natural_key`] without its tiebreaks: "Abbey Road" and "abbey road", or "Band 2" and "Band 02",
/// get one key.
pub fn folded_key(name: &str) -> NaturalKey {
    NaturalKey(parts(&fold(name)), Vec::new(), String::new())
}

/// UTF-8 sorts as code points do. A digit run is `0`, the count of its digits without leading zeros
/// and those digits, so it sorts against a character as its first digit would.
fn parts(s: &str) -> Vec<u8> {
    let mut parts = Vec::with_capacity(s.len());
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if c.is_ascii_digit() {
            let n = rest.bytes().take_while(u8::is_ascii_digit).count();
            let digits = rest[..n].trim_start_matches('0');
            parts.push(b'0');
            parts.extend((digits.len() as u32).to_be_bytes());
            parts.extend(digits.bytes());
            rest = &rest[n..];
        } else {
            let (letter, rank) = rank(c);
            parts.extend(letter.encode_utf8(&mut [0; 4]).bytes());
            // Above every first byte of a letter, so "ея" stays before "єа".
            parts.extend((rank > 0).then_some(0xf8 + rank));
            rest = &rest[c.len_utf8()..];
        }
    }
    parts
}

/// The letter that `c` follows in the Cyrillic alphabets and its place behind it, where the code
/// point says otherwise.
fn rank(c: char) -> (char, u8) {
    match c {
        'ґ' => ('г', 1),
        'ђ' => ('д', 1),
        'є' => ('е', 1),
        'ё' => ('е', 2),
        'ѕ' => ('з', 1),
        'і' => ('и', 1),
        'ї' => ('и', 2),
        'ј' => ('и', 3),
        'љ' => ('л', 1),
        'њ' => ('н', 1),
        'ћ' => ('т', 1),
        'ў' => ('у', 1),
        'џ' => ('ч', 1),
        c => (c, 0),
    }
}

/// `s` as names compare: each char through [`fold_char`]. Letters of scripts whose marks change the
/// letter stay whole, written decomposed or not.
pub fn fold(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    whole_letters(s).flat_map(fold_char).collect()
}

/// Whether a list filtered by `query` shows `name`. A blank query shows them all.
pub fn holds(name: &str, query: &str) -> bool {
    fold(name).contains(&fold(query.trim()))
}

/// `s` with each mark joined to the letter right before it, where one letter stands for both. NFC
/// would also take some letters apart, or spell them otherwise.
pub fn composed(s: &str) -> String {
    let table = CanonicalCompositionBorrowed::new();
    let mut out = String::with_capacity(s.len());
    let mut last: Option<char> = None;
    for c in s.chars() {
        let whole = last.and_then(|before| table.compose(before, c));
        if whole.is_none() {
            out.extend(last);
        }
        last = whole.or(Some(c));
    }
    out.extend(last);
    out
}

/// `s` with each decomposed letter of its own ([`own_letter_parts`]) composed, for a walk that
/// folds a char at a time.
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

/// The letter of its own `base` and `mark` make (й, ガ), if they do; half-width kana count as
/// full-width.
fn own_letter_of(base: char, mark: char) -> Option<char> {
    let (base, mark) = (full_width_kana(base), full_width_kana(mark));
    match own_letter(base, mark) {
        true => CanonicalCompositionBorrowed::new().compose(base, mark),
        false => None,
    }
}

/// ｶ as カ, ﾞ as U+3099; any other char as it is.
fn full_width_kana(c: char) -> char {
    if !HALF_WIDTH_KANA.contains(&c) {
        return c;
    }
    let mut full = ComposingNormalizerBorrowed::new_nfkc().normalize_iter(std::iter::once(c));
    match (full.next(), full.next()) {
        (Some(f), None) => f,
        _ => c,
    }
}

const HALF_WIDTH_KANA: RangeInclusive<char> = '\u{ff65}'..='\u{ff9f}';

/// Lowercased, without accents ("Ø" as "o"), compatibility forms as plain letters ("ﬁ" as "fi"), ß,
/// æ, œ and þ as two letters, an [`accent`] alone as none.
pub fn fold_char(c: char) -> impl Iterator<Item = char> {
    let ascii = c.is_ascii().then(|| c.to_ascii_lowercase());
    let other = ascii.is_none().then(|| {
        c.to_lowercase()
            .filter(|&l| !accent(l))
            .map(bare)
            .flat_map(compatible)
            // A compatibility form may hold capitals or accented letters (㎒).
            .flat_map(char::to_lowercase)
            .filter(|&l| !accent(l))
            .map(bare)
            .flat_map(spelled)
    });
    ascii.into_iter().chain(other.into_iter().flatten())
}

/// `c`'s compatibility mapping (NFKC). A letter with a canonical decomposition [`bare`] kept stays
/// whole.
fn compatible(c: char) -> Compatible {
    if c.is_ascii()
        || !matches!(CanonicalDecompositionBorrowed::new().decompose(c), Decomposed::Default)
    {
        return Compatible::Kept(Some(c));
    }
    Compatible::Mapped(ComposingNormalizerBorrowed::new_nfkc().normalize_iter(std::iter::once(c)))
}

#[expect(
    clippy::large_enum_variant,
    reason = "an iterator on the stack for one letter; boxing would allocate per letter"
)]
enum Compatible {
    Kept(Option<char>),
    Mapped(Composition<'static, std::iter::Once<char>>),
}

impl Iterator for Compatible {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        match self {
            Compatible::Kept(c) => c.take(),
            Compatible::Mapped(m) => m.next(),
        }
    }
}

/// The two letters of ß, æ, œ and þ, else `c`.
fn spelled(c: char) -> impl Iterator<Item = char> {
    let (first, second) = match c {
        'ß' => ('s', Some('s')),
        'æ' => ('a', Some('e')),
        'œ' => ('o', Some('e')),
        'þ' => ('t', Some('h')),
        c => (c, None),
    };
    std::iter::once(first).chain(second)
}

/// `c` without its accents or a stroke across it (ø as o).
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
        'đ' | 'ð' => 'd',
        'ħ' => 'h',
        'ı' => 'i',
        'ł' => 'l',
        'ø' => 'o',
        'ŧ' => 't',
        'ς' => 'σ',
        c => c,
    }
}

/// The base and mark of a letter of its own (й as и and U+0306), which [`fold`] composes.
pub fn own_letter_parts(c: char) -> Option<(char, char)> {
    match CanonicalDecompositionBorrowed::new().decompose(c) {
        Decomposed::Expansion(base, mark) if own_letter(base, mark) => Some((base, mark)),
        _ => None,
    }
}

/// Whether `mark` makes a letter of its own rather than an accent: Cyrillic й, ё, ў, ї, or voiced
/// kana.
fn own_letter(base: char, mark: char) -> bool {
    let cyrillic = ('\u{400}'..='\u{4ff}').contains(&base) && matches!(mark, '\u{306}' | '\u{308}');
    let kana = ('\u{3040}'..='\u{30ff}').contains(&base) && matches!(mark, '\u{3099}' | '\u{309a}');
    cyrillic || kana
}

/// The Combining Diacritical Marks blocks, which [`fold`] drops. Other scripts' marks (a virama, a
/// Thai tone mark) stay, as they change the letter.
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

/// The folded parts; the lowercased parts, empty without accents so a bare name sorts first; the
/// name itself.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NaturalKey(Vec<u8>, Vec<u8>, String);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_programs_words_read_as_a_sentence() {
        for (text, shown) in [
            (" printer not found\n", "Printer not found."),
            ("énorme erreur", "Énorme erreur."),
            ("Done!", "Done!"),
            ("", ""),
        ] {
            assert_eq!(sentence(text), shown);
        }
    }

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
    fn names_sort_by_bare_letter_then_accent_and_their_numbers_by_value() {
        let long = ["a9".to_string() + &"0".repeat(254), "a1".to_string() + &"0".repeat(256)];
        for sorted in [
            &["apple", "Ärger", "b", "cafe", "café", "cafg", "Øl", "Ünïcödé", "Zebra"][..],
            &["a", "a-", "a9", "a9z", "a10", &long[0], &long[1], "a~"],
            &["Etape 2", "étape 9", "Étape 10", "zz", "日本語.txt"],
        ] {
            let mut names: Vec<&str> = sorted.iter().rev().copied().collect();
            names.sort_by_cached_key(|n| natural_key(n));
            assert_eq!(names, sorted);
        }
    }

    #[test]
    fn a_folded_key_ties_case_accent_and_leading_zero_twins_and_keeps_the_order() {
        assert_eq!(folded_key("Abbey Road"), folded_key("abbéy road"));
        assert_eq!(folded_key("Band 2"), folded_key("band 02"));
        assert!(folded_key("Band 9") < folded_key("band 10"));
    }

    #[test]
    fn cyrillic_letters_with_a_breve_or_diaeresis_sort_as_their_own_letters() {
        for sorted in [
            &["Иван", "Ирина", "Йод"][..],
            &["Европа", "Ея", "Єа", "Європа", "Звіт", "Іспит", "Їжак", "Яблуко"],
            &["Газ", "Ґанок", "Дім", "Уж", "Ўладзімір", "Фільм"],
            &["Ежевика", "Ёлка", "Жук", "Яблоко"],
            &["Дом", "Ђак", "Иво", "Јован", "Лав", "Љубав", "Мост", "Ћуприја", "Час", "Џеп"],
        ] {
            let mut names: Vec<&str> = sorted.iter().rev().copied().collect();
            names.sort_by_cached_key(|n| natural_key(n));
            assert_eq!(names, sorted);
        }
        assert_eq!(fold("Ёж ў ї"), "ёж ў ї");
        assert_eq!(fold("И\u{306}од"), fold("Йод"), "a decomposed й");
        assert_eq!(fold("е\u{308}ж"), fold("ёж"), "a decomposed ё");
        assert_eq!(fold("Сто́л"), "стол", "a stress mark still goes");
    }

    #[test]
    fn fold_drops_accents_case_and_ligatures_but_keeps_other_scripts_letters() {
        assert_eq!(fold("Ünïcödé Ordner"), "unicode ordner");
        assert_eq!(fold("O\u{308}degaard"), "odegaard", "a decomposed name");
        assert_eq!(fold("Łódź Øresund"), "lodz oresund");
        assert_eq!(fold("Ἀθῆναι"), "αθηναι");
        assert_eq!(fold("한국 がぎ क़"), "한국 がぎ क़");
        assert_eq!(fold("Straße STRAẞE"), "strasse strasse");
        assert_eq!(fold("Æble Œuvre Þing Ðað Ǽ"), "aeble oeuvre thing dad ae");
        assert_eq!(fold("ﬁle ﬂow ﬃx ǅemal"), "file flow ffix dzemal");
        assert_eq!(fold("ＲＥＡＤＭＥ１"), "readme1");
        assert_eq!(fold("ẛ"), "s", "a long s under an accent");
        assert_eq!(fold("ΟΔΟΣ"), fold("οδος"));
        assert!(holds("Hotel Café", " CAFE ") && holds("Hotel Cafe", "fé"));
        assert!(!holds("Hotel Café", "cafe hotel"));
    }

    #[test]
    fn letters_spelled_with_two_sort_with_that_spelling_and_after_it() {
        let sorted = [
            "Adam",
            "aeble",
            "Æble",
            "Afrika",
            "Strase",
            "Strassburg",
            "Strasse 1",
            "Straße 1",
            "Strasse 2",
            "Straßenbahn",
            "abc.txt",
            "ＡＢＣ.txt",
        ];
        let mut sorted = sorted.to_vec();
        sorted.sort_by_cached_key(|n| natural_key(n));
        for mut names in [sorted.clone(), sorted.iter().rev().copied().collect()] {
            names.sort_by_cached_key(|n| natural_key(n));
            assert_eq!(names, sorted, "one order from any start");
        }
        assert_eq!(
            sorted,
            [
                "abc.txt",
                "ＡＢＣ.txt",
                "Adam",
                "aeble",
                "Æble",
                "Afrika",
                "Strase",
                "Strassburg",
                "Strasse 1",
                "Straße 1",
                "Strasse 2",
                "Straßenbahn"
            ]
        );
    }

    #[test]
    fn kana_with_a_separate_voicing_mark_folds_and_sorts_as_the_voiced_letter() {
        assert_eq!(fold("ｶﾞｲﾄﾞ"), "ガイド", "half-width with a half-width mark");
        assert_eq!(fold("ﾊﾟﾝ"), "パン", "a half-width handakuten");
        assert_eq!(fold("カ\u{3099}イト\u{3099}"), "ガイド", "a combining dakuten");
        assert_eq!(fold("ﾊ\u{309a}ﾝ"), "パン");
        assert_eq!(fold("か\u{3099}"), "が", "hiragana");
        assert_eq!(fold("ｳﾞ"), "ヴ");
        assert_eq!(fold("ｱﾞ"), "ア\u{3099}", "a mark that makes no letter stays");
        let mut names = vec!["キ", "ｶﾞｲﾄﾞ", "ﾊﾟﾝ", "ガイド", "ｶｲﾛ", "ハム", "パン"];
        names.sort_by_cached_key(|n| natural_key(n));
        assert_eq!(names, ["ｶｲﾛ", "ガイド", "ｶﾞｲﾄﾞ", "キ", "ハム", "パン", "ﾊﾟﾝ"]);
    }
}
