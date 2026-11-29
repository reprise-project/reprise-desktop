//! Names ordered as a folder lists them: case ignored, runs of digits by value.

use std::cmp::Ordering;

/// Names compared ignoring case, with each run of digits taken as a
/// number ("img9" before "img10"); names equal that way fall back to
/// byte order, so the order is total. A sort takes [`natural_key`] once per name instead.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    natural_key(a).cmp(&natural_key(b))
}

/// `name`'s place in [`natural_cmp`] order, for `sort_by_cached_key`.
pub fn natural_key(name: &str) -> NaturalKey {
    let low = name.to_lowercase();
    let mut parts = Vec::new();
    let mut rest = low.as_str();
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
    NaturalKey(parts, name.to_string())
}

/// The lowercased name as characters and digit runs, then the name itself as the tie-break.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NaturalKey(Vec<Part>, String);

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
}
