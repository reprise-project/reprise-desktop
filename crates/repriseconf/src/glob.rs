//! Shell-style globs over whole names.

/// [`reprisekit::glob::whole`].
pub fn glob(pattern: &str, text: &str) -> bool {
    reprisekit::glob::whole(pattern, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_matches_stars_and_question_marks_over_the_whole_text() {
        assert!(glob("foot", "foot"));
        assert!(!glob("foot", "footclient"));
        assert!(glob("foot*", "footclient"));
        assert!(glob("*", ""));
        assert!(glob("org.*.Nautilus", "org.gnome.Nautilus"));
        assert!(glob("*a", "*ba"), "a star in the text is an ordinary char");
        assert!(glob("a*b*c", "axxbyybc"));
        assert!(!glob("a*b*c", "axxbyyb"));
        assert!(glob("f??t", "foot"));
        assert!(!glob("f?t", "foot"));
        assert!(!glob("Foot", "foot"), "case counts");
        assert!(glob("Übersicht*", "Übersicht – Datei"));
        assert!(!glob("", "x"));
    }
}
