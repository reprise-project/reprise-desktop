//! A search box's terms list: while the box takes the keyboard and its text is empty or ends in a
//! space, a [`DropList`] under it names the keys a term starts with. Picking a key types it and
//! lists its values; picking a value types it and a space. Typing after a key lists the values it
//! starts. Escape closes the list until the text changes or the box takes the keyboard again, and
//! Down opens it again; in an empty box with no row lit by Up or Down, Escape goes on to the box's
//! own Escape. The host gives the keys and values ([`TermKey`]): a label to show and the text each
//! types.

use crate::controls::droplist::{DropList, Drops};
use crate::controls::form;
use crate::textedit::TextEdit;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermValue {
    pub label: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermKey {
    pub label: String,
    /// What a term starts with, ending in its `:`.
    pub key: String,
    pub values: Vec<TermValue>,
}

/// What the rows are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Shows {
    #[default]
    Nothing,
    Keys,
    /// Key `key`'s values `values`, the typed value starting at byte `at`.
    Values {
        key: usize,
        values: Vec<usize>,
        at: usize,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchTerms {
    keys: Vec<TermKey>,
    pub list: DropList,
    shows: Shows,
    /// Escape closed the list.
    shut: bool,
    /// The text last followed, while the box takes the keyboard.
    seen: Option<String>,
}

impl SearchTerms {
    pub fn new(keys: Vec<TermKey>) -> SearchTerms {
        SearchTerms {
            keys,
            ..SearchTerms::default()
        }
    }

    /// Follows the box: whether it takes the keyboard (`focused`) and its `text`. A change opens,
    /// fills or closes the list; returns whether the list changed.
    pub fn follow(&mut self, focused: bool, text: &str) -> bool {
        let before = self.list.clone();
        if !focused {
            self.seen = None;
            self.shut = false;
            self.fill("");
        } else if self.seen.as_deref() != Some(text) {
            self.seen = Some(text.to_string());
            self.shut = false;
            self.fill(text);
        }
        self.list != before
    }

    fn fill(&mut self, text: &str) {
        self.shows = match self.seen.is_some() && !self.shut {
            true => self.shows_for(text),
            false => Shows::Nothing,
        };
        let rows = match &self.shows {
            Shows::Nothing => Vec::new(),
            Shows::Keys => self.keys.iter().map(|k| k.label.clone()).collect(),
            Shows::Values { key, values, .. } => (values.iter())
                .map(|&v| self.keys[*key].values[v].label.clone())
                .collect(),
        };
        if rows != self.list.rows() {
            self.list.set_rows(rows);
        }
    }

    fn shows_for(&self, text: &str) -> Shows {
        if text.is_empty() || text.ends_with(char::is_whitespace) {
            return Shows::Keys;
        }
        let word = &text[text.rfind(char::is_whitespace).map_or(0, |i| i + 1)..];
        let Some((key, k)) = (self.keys.iter().enumerate()).find(|(_, k)| {
            (word.get(..k.key.len())).is_some_and(|w| w.eq_ignore_ascii_case(&k.key))
        }) else {
            return Shows::Nothing;
        };
        let typed = word[k.key.len()..].to_lowercase();
        let typed = typed.as_str();
        let values: Vec<usize> = (k.values.iter().enumerate())
            .filter(|(_, v)| v.text.to_lowercase().starts_with(typed))
            .map(|(i, _)| i)
            .collect();
        if values.is_empty() || values.iter().all(|&v| k.values[v].text == typed) {
            return Shows::Nothing;
        }
        Shows::Values {
            key,
            values,
            at: text.len() - word.len() + k.key.len(),
        }
    }

    /// A key while the box takes the keyboard: true when the list took it. Down opens a closed
    /// list that has rows to show and lights its first; Up and Down walk an open one; Enter takes
    /// the lit row; Escape closes the list, or goes on in an empty box with no row Up or Down
    /// lit. Enter with nothing lit
    /// and Tab close it and go on.
    pub fn key(&mut self, edit: &mut TextEdit, key: &form::Key) -> bool {
        self.follow(true, edit.text());
        let open = self.list.is_open();
        match key {
            form::Key::Down if !open && self.shut => {
                self.shut = false;
                self.fill(edit.text());
                self.list.step(true)
            }
            form::Key::Down | form::Key::Up if open => self.list.step(*key == form::Key::Down),
            form::Key::Enter if self.list.hot().is_some() => {
                let i = self.list.hot().unwrap_or(0);
                self.take(edit, i);
                true
            }
            form::Key::Escape if open && (!edit.text().is_empty() || self.list.key_lit()) => {
                self.close();
                true
            }
            form::Key::Enter | form::Key::Tab { .. } => {
                self.close();
                false
            }
            _ => false,
        }
    }

    /// Row `i` types its key or value at the end of `edit`, and the list follows the new text.
    pub fn take(&mut self, edit: &mut TextEdit, i: usize) {
        self.follow(true, edit.text());
        let end = edit.text().len();
        match &self.shows {
            Shows::Keys => {
                let Some(k) = self.keys.get(i) else {
                    return;
                };
                edit.replace_range(end..end, k.key.clone());
            }
            Shows::Values { key, values, at } => {
                let Some(&v) = values.get(i) else {
                    return;
                };
                let text = format!("{} ", self.keys[*key].values[v].text);
                edit.replace_range(*at..end, text);
            }
            Shows::Nothing => return,
        }
        self.follow(true, edit.text());
    }

    /// The pointer over row `Some(i)` or off the rows ([`DropList::hover`]).
    pub fn hover(&mut self, row: Option<usize>) -> bool {
        self.list.hover(row)
    }

    /// Closes the list until the text changes, the box takes the keyboard again or Down.
    pub fn close(&mut self) {
        self.shut = true;
        self.shows = Shows::Nothing;
        self.list.clear();
    }
}

impl Drops for SearchTerms {
    fn list(&self) -> &DropList {
        &self.list
    }

    fn list_mut(&mut self) -> &mut DropList {
        &mut self.list
    }

    fn close(&mut self) {
        SearchTerms::close(self);
    }
}

#[cfg(test)]
mod tests;
