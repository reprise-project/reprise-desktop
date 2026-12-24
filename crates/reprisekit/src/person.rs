//! Text from another program or person as a box may show it, and an account by both of its names.

/// Combining marks kept on one character.
const MARKS_MAX: usize = 2;

/// Control, format, separator and blank characters become `?`, combining marks are cut to
/// [`MARKS_MAX`], and "..." follows `max` characters.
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

/// Characters that would reorder, hide or fake the text around them: format characters, line
/// separators, variation selectors and letters that draw blank.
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

/// The common blocks.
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

/// Characters of a full name shown.
const NAME_MAX: usize = 60;

/// "Mia Long (mia)", or the user name alone without a full name. The owner may choose the full
/// name, so the user name always shows whole: a narrow place cuts before the last `keep` bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub text: String,
    pub keep: usize,
}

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
