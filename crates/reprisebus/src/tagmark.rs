//! The mark in a window's xdg-toplevel-tag that says a password is being typed into it, as the
//! program that draws it tells the compositor.

const MARK: &str = "password-box";

/// Window tag `tag` with the mark behind it.
pub fn onto(tag: &str) -> String {
    match tag {
        "" => MARK.to_owned(),
        tag => format!("{tag} {MARK}"),
    }
}

/// Splits [`onto`]'s tag; false for a tag without the mark.
pub fn split(tag: &str) -> (&str, bool) {
    match tag.strip_suffix(MARK) {
        Some("") => ("", true),
        Some(own) if own.ends_with(' ') => (&own[..own.len() - 1], true),
        _ => (tag, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_gives_back_its_mark() {
        for tag in ["", "fixed-dialog", "place of two words"] {
            assert_eq!(split(&onto(tag)), (tag, true));
            assert_eq!(split(tag), (tag, false));
        }
        assert_eq!(split("no-password-box"), ("no-password-box", false));
    }
}
