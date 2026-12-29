//! The marks behind a window's xdg-toplevel-tag, by which the program that draws the window tells
//! the compositor more about it.

pub struct Mark(&'static str);

/// A password is being typed into it.
pub const PASSWORD: Mark = Mark("password-box");
/// Its program put it up by itself, as the progress of a job.
pub const UNASKED: Mark = Mark("unasked");
/// A whole tag, sent right before the window goes and leaving its last tag as it was: a half typed
/// password goes with it, and nobody at the keyboard closed it.
pub const WITHDRAWN: &str = "withdrawn-box";

impl Mark {
    /// Window tag `tag` with the mark behind it.
    pub fn onto(&self, tag: &str) -> String {
        match tag {
            "" => self.0.to_owned(),
            tag => format!("{tag} {}", self.0),
        }
    }

    /// Splits [`Mark::onto`]'s tag; false for a tag without the mark.
    pub fn split<'a>(&self, tag: &'a str) -> (&'a str, bool) {
        match tag.strip_suffix(self.0) {
            Some("") => ("", true),
            Some(own) if own.ends_with(' ') => (&own[..own.len() - 1], true),
            _ => (tag, false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_gives_back_its_mark() {
        for tag in ["", "fixed-dialog", "place of two words"] {
            assert_eq!(PASSWORD.split(&PASSWORD.onto(tag)), (tag, true));
            assert_eq!(PASSWORD.split(tag), (tag, false));
        }
        assert_eq!(PASSWORD.split("no-password-box"), ("no-password-box", false));
    }
}
