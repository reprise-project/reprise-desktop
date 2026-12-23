//! Case- and accent-insensitive subsequence matching ([`fold`]) with a score,
//! for the launcher's rows. Every query char must appear in order; a name
//! prefix scores above a word-boundary start, above a consecutive run, above
//! scattered chars. A shorter candidate wins a tie. `score` keeps the better
//! of two scans. File names match word by word ([`score_words`]), as a name
//! search finds them.

use crate::names::{fold, fold_char, whole_letters};

const PREFIX: u32 = 8;
const WORD_START: u32 = 4;
const RUN: u32 = 2;
const SCATTERED: u32 = 1;

/// Whether `cand[i]` starts a word: follows a char that is no letter, digit or apostrophe, or
/// a case step (`MyApp` splits as `My|App`, `KCalc` as `K|Calc`).
pub fn is_word_start(cand: &[char], i: usize) -> bool {
    let Some(prev) = i.checked_sub(1) else {
        return true;
    };
    let (p, c) = (cand[prev], cand[i]);
    !p.is_alphanumeric() && !matches!(p, '\'' | '\u{2019}')
        || (p.is_lowercase() && c.is_uppercase())
        || (p.is_uppercase()
            && c.is_uppercase()
            && cand.get(i + 1).is_some_and(|n| n.is_lowercase()))
}

/// A candidate [`fold`]ed a letter at a time, each folded char with whether it starts a word of
/// the name ([`is_word_start`]), and the name's length in letters.
struct Folded {
    chars: Vec<(char, bool)>,
    len: usize,
}

fn folded(candidate: &str) -> Folded {
    let letters: Vec<char> = whole_letters(candidate).collect();
    let chars = (letters.iter().enumerate())
        .flat_map(|(i, &c)| {
            let start = is_word_start(&letters, i);
            fold_char(c)
                .enumerate()
                .map(move |(j, f)| (f, start && j == 0))
        })
        .collect();
    Folded {
        chars,
        len: letters.len(),
    }
}

fn scan(query: &[char], cand: &[(char, bool)], prefer_word_start: bool) -> Option<u32> {
    let mut total: u32 = 0;
    let mut search_from = 0;
    let mut prev_matched: Option<usize> = None;
    for (k, &want) in query.iter().enumerate() {
        let word_start_at = |i: usize| cand[i].1;
        let found = if prefer_word_start {
            (search_from..cand.len())
                .find(|&i| cand[i].0 == want && word_start_at(i))
                .or_else(|| (search_from..cand.len()).find(|&i| cand[i].0 == want))
        } else {
            (search_from..cand.len()).find(|&i| cand[i].0 == want)
        };
        let i = found?;
        total += if i == k {
            PREFIX
        } else if word_start_at(i) {
            WORD_START
        } else if prev_matched == Some(i - 1) {
            RUN
        } else {
            SCATTERED
        };
        prev_matched = Some(i);
        search_from = i + 1;
    }
    Some(total)
}

pub fn score(query: &str, candidate: &str) -> Option<u32> {
    score_lowered(&lower(query), candidate)
}

/// How well `query` matches `candidate` without the length tie-break, to weigh
/// matches against names of different lengths.
pub fn tier(query: &str, candidate: &str) -> Option<u32> {
    score(query, candidate).map(|s| s / 1024)
}

fn lower(query: &str) -> Vec<char> {
    fold(query).chars().collect()
}

fn score_lowered(query: &[char], candidate: &str) -> Option<u32> {
    let cand = folded(candidate);
    best_scan(query, &cand.chars).map(|total| with_length(total, cand.len))
}

fn best_scan(query: &[char], cand: &[(char, bool)]) -> Option<u32> {
    if query.is_empty() {
        return None;
    }
    [scan(query, cand, false), scan(query, cand, true)]
        .into_iter()
        .flatten()
        .max()
}

fn with_length(total: u32, len: usize) -> u32 {
    // Shorter names first among equals: 1000 chars is longer than any name.
    total * 1024 + 1000u32.saturating_sub(len as u32)
}

/// Whether a word of `candidate` starts with the first letter of `query` and the rest follows in
/// order, in that word or later ones: initials ("tm" for Task Manager) and short forms ("ff" for
/// Firefox).
pub fn from_word_start(query: &str, candidate: &str) -> bool {
    let (query, cand) = (lower(query.trim()), folded(candidate).chars);
    let Some((first, rest)) = query.split_first() else {
        return false;
    };
    let Some(at) = cand.iter().position(|c| *c == (*first, true)) else {
        return false;
    };
    let mut after = cand[at + 1..].iter();
    rest.iter().all(|want| after.any(|(c, _)| c == want))
}

/// How well `query` matches `candidate` when its words may come in any order: None unless each
/// word matches. Words found in typed order rank above any other order; other orders score
/// the sum of each word's own match. A single word ranks as [`score`] has it.
pub fn score_words(query: &str, candidate: &str) -> Option<u64> {
    score_words_lowered(&words(query), candidate)
}

fn words(query: &str) -> Vec<Vec<char>> {
    (query.split_whitespace().map(lower))
        .filter(|w| !w.is_empty())
        .collect()
}

fn score_words_lowered(words: &[Vec<char>], candidate: &str) -> Option<u64> {
    const IN_ORDER: u64 = 1 << 32;
    let cand = folded(candidate);
    if let Some(total) = best_scan(&words.concat(), &cand.chars) {
        return Some(IN_ORDER | u64::from(with_length(total, cand.len)));
    }
    let each = words.iter().map(|w| best_scan(w, &cand.chars));
    let total = each.sum::<Option<u32>>()?;
    Some(u64::from(with_length(total, cand.len)))
}

/// Matching indices, best first; ties keep input order.
pub fn rank<'a>(query: &str, names: impl Iterator<Item = &'a str>) -> Vec<usize> {
    rank_any(query, names.map(std::iter::once))
}

/// [`rank`] over items with several names each (a program's translated and plain name), each
/// scored by its best match.
pub fn rank_any<'a, N: IntoIterator<Item = &'a str>>(
    query: &str,
    items: impl Iterator<Item = N>,
) -> Vec<usize> {
    let query = lower(query);
    let mut hits: Vec<(u32, usize)> = items
        .enumerate()
        .filter_map(|(i, names)| {
            let best = names.into_iter().filter_map(|n| score_lowered(&query, n));
            best.max().map(|s| (s, i))
        })
        .collect();
    hits.sort_by_key(|&(s, _)| std::cmp::Reverse(s));
    hits.into_iter().map(|(_, i)| i).collect()
}

/// Matching indices, best first, scored by [`score_words`] on the file name alone; ties put
/// the shorter path first, then keep input order.
pub fn rank_paths(query: &str, paths: &[std::path::PathBuf]) -> Vec<usize> {
    let words = words(query);
    let mut hits: Vec<(u64, usize)> = (paths.iter().enumerate())
        .filter_map(|(i, p)| {
            let name = p.file_name()?.to_string_lossy();
            score_words_lowered(&words, &name).map(|s| (s, i))
        })
        .collect();
    hits.sort_by_key(|&(s, i)| (std::cmp::Reverse(s), paths[i].as_os_str().len()));
    hits.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_char_is_no_match_and_an_empty_query_matches_nothing() {
        assert_eq!(score("nz", "Notepad"), None);
        assert_eq!(score("", "Notepad"), None);
        assert!(score("npd", "Notepad").is_some());
    }

    #[test]
    fn matching_ignores_case() {
        assert_eq!(score("NOTE", "notepad"), score("note", "Notepad"));
    }

    #[test]
    fn matching_ignores_accents_on_either_side() {
        assert_eq!(score("edit", "Éditeur"), score("edit", "editeur"));
        assert_eq!(score("ÉDIT", "editeur"), score("edit", "editeur"));
    }

    #[test]
    fn a_letter_folded_to_two_matches_either_spelling() {
        assert_eq!(tier("strasse", "Straße"), tier("strasse", "Strasse"));
        assert_eq!(tier("straße", "Strasse"), tier("strasse", "Strasse"));
        assert_eq!(tier("æble", "Aebleskiver"), tier("aeble", "Aebleskiver"));
        assert!(score_words("file ﬁnal", "Final ﬁle").is_some());
        assert_eq!(tier("readme", "ＲＥＡＤＭＥ"), tier("readme", "README"));
        assert_eq!(
            tier("se", "ße"),
            tier("se", "sse"),
            "ß counts as two letters"
        );
    }

    #[test]
    fn a_cyrillic_letter_matches_its_decomposed_spelling_and_not_its_base() {
        assert!(score("йод", "йод").is_some());
        assert_eq!(score("йод", "и\u{306}од"), score("йод", "йод"));
        assert_eq!(score("и\u{306}од", "йод"), score("йод", "йод"));
        assert_eq!(score("ёлка", "Е\u{308}лка"), score("ёлка", "Ёлка"));
        assert!(score_words("лка ё", "Е\u{308}лка").is_some());
        assert_eq!(score("иод", "йод"), None);
        assert_eq!(score("иод", "и\u{306}од"), None);
    }

    #[test]
    fn kana_with_a_separate_voicing_mark_matches_the_voiced_letter_and_not_its_base() {
        assert!(score("ガイド", "ガイド").is_some());
        assert_eq!(score("ガイド", "ｶﾞｲﾄﾞ"), score("ガイド", "ガイド"));
        assert_eq!(score("ｶﾞｲﾄﾞ", "ガイド"), score("ガイド", "ガイド"));
        assert_eq!(score("パン", "ﾊﾟﾝ"), score("パン", "パン"));
        assert_eq!(score("パン", "ハ\u{309a}ン"), score("パン", "パン"));
        assert_eq!(score("カイド", "ｶﾞｲﾄﾞ"), None);
    }

    #[test]
    fn prefix_beats_word_start_beats_run_beats_scattered() {
        // Per char: prefix 8, word start 4, consecutive 2, scattered 1.
        let prefix = score("no", "Notepad").unwrap(); // 8 + 8
        let word = score("no", "GNU Notes").unwrap(); // 4 + 2
        let run = score("no", "Gnome").unwrap(); // 1 + 2
        let scattered = score("no", "Sunroof").unwrap(); // 1 + 1
        assert!(prefix > word, "{prefix} > {word}");
        assert!(word > run, "{word} > {run}");
        assert!(run > scattered, "{run} > {scattered}");
    }

    #[test]
    fn words_start_after_a_non_alphanumeric_char_or_a_case_step() {
        let starts = |name: &str| {
            let c: Vec<char> = name.chars().collect();
            (0..c.len())
                .filter(|&i| is_word_start(&c, i))
                .collect::<Vec<_>>()
        };
        assert_eq!(starts("MyApp"), [0, 2]);
        assert_eq!(starts("KCalc"), [0, 1]);
        assert_eq!(starts("GNOME no-op"), [0, 6, 9]);
        assert_eq!(starts("(Super+V"), [0, 1, 7]);
        assert_eq!(starts("(frame rate"), [0, 1, 7]);
        assert_eq!(starts("Baldur's Gate"), [0, 9]);
        assert_eq!(starts("Don\u{2019}t"), [0]);
    }

    #[test]
    fn a_shorter_candidate_wins_a_tie() {
        assert!(score("no", "Notepad") > score("no", "Notepad++"));
    }

    #[test]
    fn rank_orders_best_first_and_keeps_input_order_on_ties() {
        // Gnome Terminal has a consecutive run and beats Sunroof's scattered match;
        // differing lengths keep Notion and Notepad from tying.
        let names = ["Notion", "Gnome Terminal", "Notepad", "Sunroof", "Files"];
        assert_eq!(rank("no", names.iter().copied()), vec![0, 2, 1, 3]);
        assert_eq!(rank("zzz", names.iter().copied()), Vec::<usize>::new());

        // Notion and Notice tie on score and length, so input order decides.
        let tied = ["Notion", "Notice", "Gnome Terminal", "Sunroof"];
        assert_eq!(rank("no", tied.iter().copied()), vec![0, 1, 2, 3]);
    }

    #[test]
    fn rank_any_finds_an_item_by_any_of_its_names_and_scores_its_best() {
        let items = [
            vec!["Rechner", "Calculator"],
            vec!["Calendar"],
            vec!["Editor"],
        ];
        let ranked = |q| rank_any(q, items.iter().map(|n| n.iter().copied()));
        assert_eq!(
            ranked("calc"),
            [0],
            "the plain name finds the translated entry"
        );
        assert_eq!(ranked("rech"), [0]);
        assert_eq!(
            ranked("cal"),
            [1, 0],
            "Calendar, the shorter name, wins the tie"
        );
    }

    #[test]
    fn rank_paths_scores_the_file_name_and_puts_the_shorter_path_first_on_a_tie() {
        let paths: Vec<std::path::PathBuf> = [
            "/home/u/a/b/c/notes.txt",
            "/home/u/nightowl-test",
            "/home/u/notes.txt",
            "/home/u/notes/readme",
        ]
        .iter()
        .map(Into::into)
        .collect();
        // "notes/readme" matches only through its folder, which is not scored.
        assert_eq!(rank_paths("note", &paths), vec![2, 0, 1]);
    }

    #[test]
    fn rank_paths_finds_a_name_holding_the_words_in_another_order() {
        let paths: Vec<std::path::PathBuf> = [
            "/home/u/Letter to Mrs. Ödegaard number 2.txt",
            "/home/u/Letter to Mrs. Ödegaard number 1.txt",
        ]
        .iter()
        .map(Into::into)
        .collect();
        assert_eq!(rank_paths("2 gaard", &paths), vec![0]);
        assert_eq!(score_words("2 zz", "Ödegaard number 2.txt"), None);
    }

    #[test]
    fn words_in_typed_order_rank_above_words_in_another_order() {
        // "2 Ödegaard.txt" is shorter and its words score higher one by one, as a prefix.
        let paths: Vec<std::path::PathBuf> = [
            "/u/2 Ödegaard.txt",
            "/home/u/Letter to Mrs. Ödegaard number 2.txt",
        ]
        .iter()
        .map(Into::into)
        .collect();
        assert_eq!(rank_paths("gaard 2", &paths), vec![1, 0]);
        assert_eq!(rank_paths("2 gaard", &paths), vec![0, 1]);
    }
}
