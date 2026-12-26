use super::TextRenderer;
use crate::fontfallback::{cjk, hangul, may_hold_cjk};
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
use unicode_segmentation::UnicodeSegmentation;

pub fn wrap(text: &TextRenderer, body: &str, max_w: i32, size: u32) -> Vec<String> {
    wrap_bold(text, body, max_w, size, false)
}

pub fn wrap_bold(
    text: &TextRenderer,
    body: &str,
    max_w: i32,
    size: u32,
    bold: bool,
) -> Vec<String> {
    let text = text.lang_of(body);
    let space = text.advance(' ', bold, size);
    wrap_by(body, max_w, space, usize::MAX, |w| text.measure(w, bold, size))
}

/// At most `max` lines, the last ending in "...". Stops one line past `max`, so a long body costs
/// only the lines shown.
pub fn wrap_capped(
    text: &TextRenderer,
    body: &str,
    max_w: i32,
    size: u32,
    bold: bool,
    max: usize,
) -> Vec<String> {
    let text = text.lang_of(body);
    let space = text.advance(' ', bold, size);
    let mut lines =
        wrap_by(body, max_w, space, max.saturating_add(1), |w| text.measure(w, bold, size));
    if lines.len() > max {
        lines.truncate(max);
        if let Some(last) = lines.last_mut() {
            while !last.is_empty() && text.measure(&format!("{last}..."), bold, size) > max_w {
                let last_char = last.grapheme_indices(true).next_back().map_or(0, |(i, _)| i);
                last.truncate(last_char);
            }
            *last = format!("{}...", last.trim_end());
        }
    }
    lines
}

pub fn wrap_chars(body: &str, cols: usize) -> Vec<String> {
    wrap_by(body, cols as i32, 1, usize::MAX, |w| w.chars().count() as i32)
}

/// Stops once it holds `cap` lines.
fn wrap_by(
    body: &str,
    max_w: i32,
    space: i32,
    cap: usize,
    measure: impl Fn(&str) -> i32,
) -> Vec<String> {
    let mut lines = Vec::new();
    for para in body.split('\n') {
        if lines.len() >= cap {
            break;
        }
        let mut line = String::new();
        let mut line_w = 0;
        let whole = !may_hold_cjk(para) || !para.contains(cjk);
        let mut words = para.split(breaks).filter(|w| !w.is_empty());
        // What is left of the word being put in, part by part.
        let mut left = "";
        while lines.len() < cap {
            let spaced = left.is_empty();
            if spaced {
                let Some(next) = words.next() else {
                    break;
                };
                left = next;
            }
            let gap = if spaced { space } else { 0 };
            let word;
            (word, left) = left.split_at(if whole { left.len() } else { part_len(left) });
            let word_w = measure(word);
            if !line.is_empty() && line_w + gap + word_w <= max_w {
                if spaced {
                    line.push(' ');
                }
                line.push_str(word);
                line_w += gap + word_w;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            let mut rest = word;
            let mut rest_w = word_w;
            while rest_w > max_w && lines.len() < cap {
                let cut = word_break(rest, max_w, &measure);
                if cut == rest.len() {
                    break;
                }
                lines.push(rest[..cut].to_string());
                rest = &rest[cut..];
                rest_w = measure(rest);
            }
            line.push_str(rest);
            line_w = rest_w;
        }
        lines.push(line);
    }
    lines.truncate(cap);
    if body.chars().all(breaks) {
        lines.clear();
    }
    if lines.len() > 1 && crate::textlog::on() {
        crate::textlog::wrapped(&lines);
    }
    lines
}

/// All white space but the no-break spaces.
fn breaks(c: char) -> bool {
    c.is_whitespace() && !matches!(c, '\u{a0}' | '\u{2007}' | '\u{202f}')
}

/// Whether a line may break between the clusters `a` and `b`, which no breaking white space parts:
/// beside Chinese and Japanese. Korean breaks at its spaces.
pub(crate) fn may_break(a: &str, b: &str) -> bool {
    // Those are three bytes long at least, and a long line asks for each of its clusters.
    if a.len() < 3 && b.len() < 3 {
        return false;
    }
    let (Some(a), Some(b)) = (a.chars().next(), b.chars().next()) else {
        return false;
    };
    // Looking up the category of a character takes as long as measuring it.
    let mark = |c| !matches!(c, '\u{4e00}'..='\u{9fff}');
    (cjk(a) || cjk(b))
        && !hangul(a)
        && !hangul(b)
        && !(mark(a) && opens(a))
        && !(mark(b) && closes(b))
}

/// No line ends with it. A straight quote and a no-break space hold on to both sides.
fn opens(c: char) -> bool {
    use GeneralCategory::*;
    matches!(c, '"' | '\'')
        || matches!(
            c.general_category(),
            OpenPunctuation | InitialPunctuation | CurrencySymbol | SpaceSeparator
        )
}

/// No line starts with it.
fn closes(c: char) -> bool {
    use GeneralCategory::*;
    "、。，．：；？！％・／～｡､･,.:;?!%/…‥·\"'".contains(c)
        || "ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶ".contains(c)
        || matches!(c, 'ｧ'..='ｯ')
        || matches!(
            c.general_category(),
            ClosePunctuation | FinalPunctuation | DashPunctuation | ModifierLetter | SpaceSeparator
        )
}

/// Bytes of `word` to the first place that a line may break at, all of them when there is none.
pub(crate) fn part_len(word: &str) -> usize {
    let mut prev = "";
    (word.grapheme_indices(true))
        .find(|&(_, g)| may_break(std::mem::replace(&mut prev, g), g))
        .map_or(word.len(), |(i, _)| i)
}

/// Bytes of `word` that go on a line: through the last `/`, `\`, `-`, `_` or `.` past its first
/// char that fits, else the widest prefix, never less than one char. A char is a grapheme cluster.
fn word_break(word: &str, max_w: i32, measure: impl Fn(&str) -> i32) -> usize {
    let mut fits = 0;
    let mut after_sep = 0;
    for (i, g) in word.grapheme_indices(true) {
        let end = i + g.len();
        if fits > 0 && measure(&word[..end]) > max_w {
            break;
        }
        fits = end;
        if i > 0 && matches!(g, "/" | "\\" | "-" | "_" | ".") {
            after_sep = end;
        }
    }
    if after_sep > 0 { after_sep } else { fits }
}
