use super::Lang;
use std::borrow::Cow;

/// Text drawn in place of a longer string (an ellipsized label, a wrapped line, a scrolled field's
/// slice) with the language the whole gave its CJK chars. Measure and draw it through
/// [`super::TextRenderer::pinned`] with `lang`, so it keeps the forms it had uncut.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Cut<'t> {
    pub text: Cow<'t, str>,
    pub lang: Option<Lang>,
}

impl Cut<'_> {
    pub fn into_owned(self) -> Cut<'static> {
        Cut {
            text: Cow::Owned(self.text.into_owned()),
            lang: self.lang,
        }
    }
}

impl PartialEq<str> for Cut<'_> {
    fn eq(&self, other: &str) -> bool {
        self.text == other
    }
}

impl PartialEq<&str> for Cut<'_> {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

impl PartialEq<String> for Cut<'_> {
    fn eq(&self, other: &String) -> bool {
        self.text == other.as_str()
    }
}

/// A whole text, which draws in the language it shows.
impl From<String> for Cut<'static> {
    fn from(text: String) -> Cut<'static> {
        Cut {
            text: text.into(),
            lang: None,
        }
    }
}

/// The text alone, for a reader, or for a form label or note that takes `lang` from `Item::lang`.
impl From<Cut<'_>> for String {
    fn from(cut: Cut<'_>) -> String {
        cut.text.into_owned()
    }
}

/// The texts of `cuts`, for a test to compare or join.
#[cfg(test)]
pub(crate) fn texts<'a>(cuts: &'a [Cut]) -> Vec<&'a str> {
    cuts.iter().map(|c| &*c.text).collect()
}
