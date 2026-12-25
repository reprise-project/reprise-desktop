//! Shell globs on names (`*.png`, `IMG_????.jpg`, `*.[ch]`): whole-name, case-insensitive.

use crate::names;

pub fn matches(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let n: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    match_at(&p, &n, true)
}

/// `text` is a glob over the whole name, its brackets literal, when it holds `*` or `?`, else words
/// in any order. Case-blind, and words also accent-blind.
pub fn name_matches(text: &str, name: &str) -> bool {
    if !is_name_glob(text) {
        let name = names::fold(name);
        return text.split_whitespace().all(|w| name.contains(&names::fold(w)));
    }
    whole(&text.to_lowercase(), &name.to_lowercase())
}

/// `pattern` against the whole of `text`: `*` is any run of characters, `?` any one character,
/// anything else itself, case included.
pub fn whole(pattern: &str, text: &str) -> bool {
    let chars = |s: &str| s.chars().collect::<Vec<_>>();
    match_at(&chars(pattern), &chars(text), false)
}

pub fn is_name_glob(text: &str) -> bool {
    text.contains(['*', '?'])
}

/// Backtracks over the last `*` only, so it is never exponential. `[` opens a class only with
/// `classes`.
fn match_at(p: &[char], n: &[char], classes: bool) -> bool {
    let (mut pi, mut ni) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() {
            match p[pi] {
                '*' => {
                    star = Some((pi, ni));
                    pi += 1;
                    continue;
                }
                '?' => {
                    pi += 1;
                    ni += 1;
                    continue;
                }
                '[' if classes => {
                    if let Some((hit, end)) = class(&p[pi..], n[ni]) {
                        if hit {
                            pi += end;
                            ni += 1;
                            continue;
                        }
                    } else if n[ni] == '[' {
                        pi += 1;
                        ni += 1;
                        continue;
                    }
                }
                c if c == n[ni] => {
                    pi += 1;
                    ni += 1;
                    continue;
                }
                _ => {}
            }
        }
        match star {
            Some((sp, sn)) => {
                pi = sp + 1;
                ni = sn + 1;
                star = Some((sp, sn + 1));
            }
            None => return false,
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

/// Tests the class `p` starts with against `c`: whether it matched and how many pattern chars it
/// spans. None when it never closes.
fn class(p: &[char], c: char) -> Option<(bool, usize)> {
    let mut i = 1;
    let negate = matches!(p.get(i), Some('!') | Some('^'));
    if negate {
        i += 1;
    }
    let mut hit = false;
    let mut first = true;
    while i < p.len() {
        if p[i] == ']' && !first {
            return Some((hit != negate, i + 1));
        }
        first = false;
        if i + 2 < p.len() && p[i + 1] == '-' && p[i + 2] != ']' {
            hit |= (p[i]..=p[i + 2]).contains(&c);
            i += 3;
        } else {
            hit |= p[i] == c;
            i += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{matches, name_matches, whole};

    #[test]
    fn whole_matches_stars_and_question_marks_over_the_whole_text() {
        assert!(whole("foot", "foot"));
        assert!(!whole("foot", "footclient"));
        assert!(whole("foot*", "footclient"));
        assert!(whole("*", ""));
        assert!(whole("org.*.Nautilus", "org.gnome.Nautilus"));
        assert!(whole("*a", "*ba"), "a star in the text is an ordinary char");
        assert!(whole("a*b*c", "axxbyybc"));
        assert!(!whole("a*b*c", "axxbyyb"));
        assert!(whole("f??t", "foot"));
        assert!(!whole("f?t", "foot"));
        assert!(!whole("Foot", "foot"), "case counts");
        assert!(whole("Übersicht*", "Übersicht – Datei"));
        assert!(!whole("", "x"));
    }

    #[test]
    fn a_star_or_question_mark_makes_a_search_a_glob_over_the_whole_name() {
        let m = name_matches;
        assert!(m("*.txt", "Notes.TXT"));
        assert!(!m("*.txt", "notes.txt.bak"), "a glob matches the whole name");
        assert!(m(".txt", "notes.txt.bak"), "plain text is a substring");
        assert!(m("note?.txt", "note2.txt"));
        assert!(!m("note?.txt", "note10.txt"));
        assert!(!m("note?.txt", "note.txt"));
        assert!(m("n*e*.t?t", "name list.txt"));
        assert!(m("*", "anything"));
        assert!(m("**a", "banana"));
        assert!(!m("*a", "ab"));
        assert!(m("a[1]*", "a[1].txt"), "brackets are literal");
        assert!(!m("[ab]*", "a.txt"), "brackets are no class");
        assert!(m("ä?", "Äb"));
    }

    #[test]
    fn a_star_matches_any_run() {
        assert!(matches("*.png", "a.png"));
        assert!(matches("*.png", ".png"));
        assert!(matches("*", ""));
        assert!(!matches("*.png", "a.png.txt"), "the whole name must match");
    }

    #[test]
    fn a_question_mark_is_one_char() {
        assert!(matches("IMG_????.jpg", "IMG_0042.jpg"));
        assert!(!matches("IMG_????.jpg", "IMG_042.jpg"));
        assert!(matches("?", "é"), "one char, not one byte");
    }

    #[test]
    fn classes_ranges_and_negation() {
        assert!(matches("*.[ch]", "x.c"));
        assert!(matches("*.[ch]", "x.h"));
        assert!(!matches("*.[ch]", "x.o"));
        assert!(matches("[a-c]x", "bx"));
        assert!(!matches("[!a-c]x", "bx"));
        assert!(matches("[^a-c]x", "dx"));
    }

    #[test]
    fn case_is_folded() {
        assert!(matches("*.PNG", "a.png"));
        assert!(matches("*.png", "A.PNG"));
        assert!(matches("[A-C]", "b"));
    }

    #[test]
    fn a_substring_search_ignores_accents() {
        let name = "Letter to Mrs. Ödegaard number 2.txt";
        assert!(name_matches("odegaard", name));
        assert!(name_matches("ÖDEGÅRD", "odegard.txt"));
    }

    #[test]
    fn a_substring_search_takes_each_word_in_any_order() {
        let name = "Letter to Mrs. Ödegaard number 12.txt";
        assert!(name_matches("gaard 2", name));
        assert!(name_matches("2  odegaard", name));
        assert!(!name_matches("gaard 3", name));
    }

    #[test]
    fn an_unclosed_bracket_is_literal() {
        assert!(matches("a[", "a["));
        assert!(!matches("a[", "ab"));
    }
}
