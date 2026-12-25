use crate::controls::shellview::{Field, Mode};

/// The view, sort and Hidden Items one dialog hands the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remembered {
    pub mode: Mode,
    pub sort: Field,
    pub ascending: bool,
    pub hidden: bool,
}

impl Default for Remembered {
    fn default() -> Remembered {
        Remembered { mode: Mode::List, sort: Field::Name, ascending: true, hidden: false }
    }
}

const FIELD_KEYS: [(Field, &str); 6] = [
    (Field::Name, "name"),
    (Field::Folder, "folder"),
    (Field::Size, "size"),
    (Field::Kind, "type"),
    (Field::Modified, "modified"),
    (Field::Deleted, "deleted"),
];

impl Remembered {
    /// As TOML lines.
    pub fn text(&self) -> String {
        let sort = FIELD_KEYS.iter().find(|(f, _)| *f == self.sort).map_or("", |(_, s)| *s);
        format!(
            "view = \"{}\"\nsort = \"{}\"\nascending = {}\nhidden = {}\n",
            self.mode.name(),
            sort,
            self.ascending,
            self.hidden
        )
    }

    /// A missing or unknown value keeps its default.
    pub fn parse(text: &str) -> Remembered {
        let mut r = Remembered::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            let word = value.trim_matches('"');
            match key.trim() {
                "view" => r.mode = Mode::from_name(word).unwrap_or(r.mode),
                "sort" => {
                    if let Some((f, _)) = FIELD_KEYS.iter().find(|(_, s)| *s == word) {
                        r.sort = *f;
                    }
                }
                "ascending" => {
                    if let Ok(b) = value.parse() {
                        r.ascending = b;
                    }
                }
                "hidden" => {
                    if let Ok(b) = value.parse() {
                        r.hidden = b;
                    }
                }
                _ => {}
            }
        }
        r
    }
}
