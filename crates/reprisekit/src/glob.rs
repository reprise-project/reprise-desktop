//! Shell globs on names (`*.png`, `IMG_????.jpg`, `*.[ch]`): whole-name, case-insensitive.

use crate::names;

pub fn matches(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let n: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    match_at(&p, &n, true)
}

/// Whether `name` is a hit for a search's `text`: a whole-name glob with literal brackets when it
/// holds `*` or `?`, else a name holding each of its words in any order. Unless `case_sensitive`,
/// case-blind, and words also accent-blind ([`names::fold`]).
pub fn name_matches(text: &str, name: &str, case_sensitive: bool) -> bool {
    if !is_name_glob(text) {
        let mut words = text.split_whitespace();
        return match case_sensitive {
            true => words.all(|w| name.contains(w)),
            false => {
                let name = names::fold(name);
                words.all(|w| name.contains(&names::fold(w)))
            }
        };
    }
    let lower = |s: &str| match case_sensitive {
        true => s.to_string(),
        false => s.to_lowercase(),
    };
    let (text, name) = (lower(text), lower(name));
    let chars = |s: &str| s.chars().collect::<Vec<_>>();
    match_at(&chars(&text), &chars(&name), false)
}

/// Whether a name search's text is a glob ([`name_matches`]).
pub fn is_name_glob(text: &str) -> bool {
    text.contains(['*', '?'])
}

/// Backtracking over the last `*`: linear for the usual one-star
/// patterns, never exponential. `[` opens a class only with `classes`.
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

/// The class at the start of `p` (which begins with `[`) tested against
/// `c`: whether it matched, and how many pattern chars it spans. None
/// when the class never closes.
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
    use super::{matches, name_matches};

    #[test]
    fn a_star_or_question_mark_makes_a_search_a_glob_over_the_whole_name() {
        let m = |text, name| name_matches(text, name, false);
        assert!(m("*.txt", "Notes.TXT"));
        assert!(
            !m("*.txt", "notes.txt.bak"),
            "a glob matches the whole name"
        );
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
        assert!(!name_matches("*.txt", "N.TXT", true));
        assert!(name_matches("*.TXT", "N.TXT", true));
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
    fn a_substring_search_ignores_accents_unless_case_counts() {
        let name = "Letter to Mrs. Ödegaard number 2.txt";
        assert!(name_matches("odegaard", name, false));
        assert!(name_matches("ÖDEGÅRD", "odegard.txt", false));
        assert!(!name_matches("odegaard", name, true));
        assert!(name_matches("Ödegaard", name, true));
    }

    #[test]
    fn a_substring_search_takes_each_word_in_any_order() {
        let name = "Letter to Mrs. Ödegaard number 12.txt";
        assert!(name_matches("gaard 2", name, false));
        assert!(name_matches("2  odegaard", name, false));
        assert!(!name_matches("gaard 3", name, false));
        assert!(name_matches("12 Mrs.", name, true));
        assert!(!name_matches("12 mrs.", name, true));
    }

    #[test]
    fn an_unclosed_bracket_is_literal() {
        assert!(matches("a[", "a["));
        assert!(!matches("a[", "ab"));
    }
}
