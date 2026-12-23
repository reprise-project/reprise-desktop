//! What another program or person wrote, as a box may show it, and a person's account by both of its
//! names.

/// Combining marks drawn on one character past this many are dropped.
const MARKS_MAX: usize = 2;

/// `s` with each control, format, separator or blank character as `?` and runs of combining
/// marks cut to [`MARKS_MAX`], at most `max` characters with "..." after.
pub fn printable(s: &str, max: usize) -> String {
    let mut out = String::new();
    let (mut count, mut marks) = (0, 0);
    for c in s.chars() {
        if combining(c) {
            marks += 1;
            if marks > MARKS_MAX {
                continue;
            }
        } else {
            marks = 0;
        }
        if count == max {
            out.push_str("...");
            break;
        }
        out.push(if c.is_control() || invisible(c) {
            '?'
        } else {
            c
        });
        count += 1;
    }
    out
}

/// Unicode's format characters (bidi controls, zero widths, tags, shorthand and hieroglyph
/// controls), the line and paragraph separators, variation selectors and the letters that draw
/// blank, which would reorder, hide or fake the text around them.
fn invisible(c: char) -> bool {
    matches!(c,
        '\u{AD}'
        | '\u{34F}'
        | '\u{600}'..='\u{605}'
        | '\u{61C}'
        | '\u{6DD}'
        | '\u{70F}'
        | '\u{115F}'..='\u{1160}'
        | '\u{180B}'..='\u{180F}'
        | '\u{200B}'..='\u{200F}'
        | '\u{2028}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}'
        | '\u{2800}'
        | '\u{3164}'
        | '\u{FE00}'..='\u{FE0F}'
        | '\u{FEFF}'
        | '\u{FFA0}'
        | '\u{FFF9}'..='\u{FFFB}'
        | '\u{13430}'..='\u{1343F}'
        | '\u{1BCA0}'..='\u{1BCA3}'
        | '\u{E0001}'
        | '\u{E0020}'..='\u{E007F}'
        | '\u{E0100}'..='\u{E01EF}')
}

/// The common blocks of combining marks.
fn combining(c: char) -> bool {
    matches!(c,
        '\u{300}'..='\u{36F}'
        | '\u{483}'..='\u{489}'
        | '\u{591}'..='\u{5BD}'
        | '\u{610}'..='\u{61A}'
        | '\u{64B}'..='\u{65F}'
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}'
        | '\u{FE20}'..='\u{FE2F}')
}

/// The most characters of a full name shown.
const NAME_MAX: usize = 60;

/// An account by its full name and its user name: "Mia Long (mia)", or the user name alone when it
/// has no other. The user name always shows whole, as an account's owner may choose the full name:
/// a place too narrow for the text cuts it before its last `keep` bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub text: String,
    pub keep: usize,
}

/// The account `login`, whose full name is `full`.
pub fn named(full: &str, login: &str) -> Named {
    let full = printable(full.trim(), NAME_MAX);
    if full.is_empty() || full == login {
        return Named {
            text: login.into(),
            keep: 0,
        };
    }
    let text = kit_tr!("person-named", name = full.as_str(), account = login);
    let keep = text.strip_prefix(&full).map_or(0, str::len);
    Named { text, keep }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_name_is_cleaned_and_cut_and_never_stands_alone() {
        assert_eq!(named("", "mia").text, "mia");
        assert_eq!(named("root", "root").text, "root");
        assert_eq!(named(" Mia Long ", "mia").text, "Mia Long (mia)");
        let long = named(&"M\n\u{202E}".repeat(200), "mia");
        assert!(long.text.starts_with("M??M??"), "{long:?}");
        assert!(long.text.ends_with("... (mia)"), "{long:?}");
        assert!(long.text.chars().count() < 80, "{long:?}");
        assert_eq!(&long.text[long.text.len() - long.keep..], " (mia)");
    }
}
