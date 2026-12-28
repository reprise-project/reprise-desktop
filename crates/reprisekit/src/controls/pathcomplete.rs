//! Path completion for a single-line edit: the matches' common prefix inline, its tail selected,
//! and a drop list of the matches. The host routes the edit's keys here and lists each [`Want`].

use crate::completion::Inline;
use crate::controls::droplist::{self, DropList, Drops};
use crate::controls::filedlg::pattern_keeps;
use crate::controls::form::Key;
use crate::textedit::{EditKey, TextEdit};

pub const MAX_ROWS: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The whole text is a path, relative ones from the host's folder (a file name box).
    Relative,
    /// Relative, for a file to save: names show in the list alone, as Enter would write over the
    /// file that a tail names.
    Save,
    /// Only a path from `/` or `~`: the whole text, else its last word (a path box).
    Rooted,
    /// Rooted, for a line a shell runs (Run): the last word, backslash-escaped. A line with no path
    /// lists the matching program names, and Enter runs the line as typed.
    Shell,
}

/// A folder for the host to list: `dir` as typed (`~/`, `sub/`, empty for the host's folder),
/// unescaped under [`Scope::Shell`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Want {
    pub dir: String,
    era: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathComplete {
    scope: Scope,
    /// The folder part as typed, and its entries.
    listing: Option<(String, Vec<Entry>)>,
    want: Option<String>,
    /// The folder part the host is listing. One at a time, so a dead mount holds one read.
    waiting: Option<String>,
    /// Bumped by [`PathComplete::forget`]; a listing of an older era is dropped.
    era: u32,
    pub list: DropList,
    inline: Inline,
    /// The edit's text as the model left it; any other text was set from outside.
    seen: String,
    /// Whether a listing that lands may complete inline.
    typed: bool,
    /// Closed: a listing that lands opens nothing until the next edit.
    shut: bool,
    names: Vec<String>,
    /// The rows are `names`: taking one replaces the whole line.
    naming: bool,
    /// The globs ([`pattern_keeps`]) of the files to offer; None offers all.
    pub pattern: Option<String>,
}

impl PathComplete {
    pub fn new(scope: Scope) -> PathComplete {
        PathComplete {
            scope,
            listing: None,
            want: None,
            waiting: None,
            era: 0,
            list: DropList::default(),
            inline: Inline::default(),
            seen: String::new(),
            typed: false,
            shut: false,
            names: Vec::new(),
            naming: false,
            pattern: None,
        }
    }

    /// What a [`Scope::Shell`] line with no path completes to, in the order shown.
    pub fn set_names(&mut self, names: Vec<String>) {
        self.names = names;
    }

    pub fn shows_tail(&self) -> bool {
        self.inline.tail().is_some()
    }

    /// `edit`'s text less a shown tail, which nobody took yet.
    pub fn typed<'a>(&self, edit: &'a TextEdit) -> &'a str {
        let text = edit.text();
        match self.inline.tail() {
            Some(t) if edit.selection() == (t..text.len()) => &text[..t],
            _ => text,
        }
    }

    /// The list closes until the next edit; a shown tail stays as typed text.
    pub fn close(&mut self) {
        self.clear();
        self.shut = true;
    }

    fn clear(&mut self) {
        self.list.clear();
        self.naming = false;
    }

    /// The host's folder changed: listings of relative folder parts are stale.
    pub fn forget(&mut self) {
        self.era += 1;
        self.listing = None;
        self.waiting = None;
        self.want = None;
        self.close();
    }

    /// The edit's text was set from outside.
    pub fn reset(&mut self) {
        self.inline.reset();
        self.typed = false;
        self.close();
    }

    pub fn take_want(&mut self) -> Option<Want> {
        let dir = self.want.take()?;
        self.waiting = Some(dir.clone());
        Some(Want { dir, era: self.era })
    }

    /// Whether the text, the selection or the list changed.
    pub fn edit(&mut self, edit: &mut TextEdit, ek: EditKey) -> bool {
        self.sync(edit);
        let before = (edit.text().to_string(), edit.selection(), self.list.rows().to_vec());
        self.typed = matches!(ek, EditKey::Insert(_));
        self.inline.key(edit, ek);
        self.refresh(edit);
        before != (edit.text().to_string(), edit.selection(), self.list.rows().to_vec())
    }

    pub fn paste(&mut self, edit: &mut TextEdit, text: &str) {
        self.sync(edit);
        self.inline.paste(edit, text);
        self.typed = true;
        self.refresh(edit);
    }

    /// `entries` in any order. Whether the field or the list changed.
    pub fn set_listing(
        &mut self,
        edit: &mut TextEdit,
        want: &Want,
        mut entries: Vec<Entry>,
    ) -> bool {
        if want.era != self.era {
            return false;
        }
        self.sync(edit);
        if self.waiting.as_deref() == Some(want.dir.as_str()) {
            self.waiting = None;
        }
        entries.retain(|e| e.name != "." && e.name != "..");
        entries.sort_by_cached_key(|e| (!e.dir, crate::names::natural_key(&e.name)));
        self.listing = Some((want.dir.clone(), entries));
        if self.shut {
            return false;
        }
        let before = (edit.text().to_string(), self.list.rows().to_vec());
        self.refresh(edit);
        before != (edit.text().to_string(), self.list.rows().to_vec())
    }

    /// True when the completion took the key; otherwise the host acts on it.
    pub fn nav(&mut self, edit: &mut TextEdit, key: &Key) -> bool {
        if !matches!(key, Key::Up | Key::Down | Key::Enter | Key::Tab { .. } | Key::Escape) {
            return false;
        }
        self.sync(edit);
        let open = self.list.is_open();
        match key {
            Key::Down | Key::Up if open => {
                self.list.step(*key == Key::Down);
            }
            Key::Enter | Key::Tab { back: false } if self.list.key_lit() => {
                let i = self.list.hot().unwrap_or(0);
                self.take(edit, i);
            }
            Key::Tab { back: false } if self.shows_tail() => {
                self.inline.accept(edit);
                self.typed = false;
                self.refresh(edit);
            }
            Key::Escape if open || self.shows_tail() => {
                self.inline.drop_tail(edit);
                self.close();
            }
            Key::Enter | Key::Tab { .. } | Key::Escape => {
                self.close();
                return false;
            }
            _ => return false,
        }
        edit.text().clone_into(&mut self.seen);
        true
    }

    /// A press on the list: `None` is its frame, which closes it.
    pub fn take_or_close(&mut self, edit: &mut TextEdit, row: Option<usize>) {
        match row {
            Some(i) => self.take(edit, i),
            None => self.close(),
        }
    }

    /// Row `i` replaces the name being typed; a folder's contents come up next.
    pub fn take(&mut self, edit: &mut TextEdit, i: usize) {
        self.sync(edit);
        let Some(label) = self.list.rows().get(i).cloned() else {
            return;
        };
        self.inline.drop_tail(edit);
        let end = edit.text().len();
        if self.naming {
            edit.replace_range(0..end, label);
        } else {
            let Some((_, stem)) = split(edit.text(), self.scope) else {
                return;
            };
            edit.replace_range(stem..end, self.written(&label));
        }
        self.typed = false;
        self.refresh(edit);
    }

    fn sync(&mut self, edit: &mut TextEdit) {
        if edit.text() != self.seen {
            self.reset();
        }
        self.inline.settle(edit);
    }

    fn refresh(&mut self, edit: &mut TextEdit) {
        let typed = std::mem::take(&mut self.typed);
        let at = self.list.list_at;
        self.shut = false;
        self.clear();
        self.fill(edit, typed);
        if self.list.is_open() {
            self.list.list_at = at;
        }
        edit.text().clone_into(&mut self.seen);
    }

    fn written(&self, name: &str) -> String {
        match self.scope {
            Scope::Shell => shell_escape(name),
            _ => name.to_string(),
        }
    }

    fn fill(&mut self, edit: &mut TextEdit, typed: bool) {
        let query = self.inline.query(edit).to_string();
        let at_end = match self.inline.tail() {
            Some(t) => edit.selection() == (t..edit.text().len()),
            None => !edit.has_selection() && edit.caret() == edit.text().len(),
        };
        let Some((dir_at, stem_at)) = split(&query, self.scope).filter(|_| at_end) else {
            self.inline.drop_tail(edit);
            if at_end && self.scope == Scope::Shell {
                self.fill_names(&query);
            }
            return;
        };
        let (dir, stem) = match self.scope {
            Scope::Shell => {
                match (shell_word(&query[dir_at..stem_at]), shell_word(&query[stem_at..])) {
                    (Some(d), Some(s)) => (d, s),
                    _ => {
                        self.inline.drop_tail(edit);
                        return;
                    }
                }
            }
            _ => (query[dir_at..stem_at].to_string(), query[stem_at..].to_string()),
        };
        let (dir, stem) = (dir.as_str(), stem.as_str());
        let entries = match &self.listing {
            Some((d, e)) if d == dir => e,
            _ => {
                if self.waiting.is_none() {
                    self.want = Some(dir.to_string());
                }
                // Typed again once the listing lands.
                self.typed = typed;
                self.inline.drop_tail(edit);
                return;
            }
        };
        let show_hidden = stem.starts_with('.');
        let labels: Vec<String> = entries
            .iter()
            .filter(|e| e.name.starts_with(stem) && (show_hidden || !e.name.starts_with('.')))
            .filter(|e| e.dir || self.pattern.as_ref().is_none_or(|p| pattern_keeps(p, &e.name)))
            // A backslash before a newline joins lines instead of escaping it.
            .filter(|e| self.scope != Scope::Shell || !e.name.contains('\n'))
            .map(|e| match e.dir {
                true => format!("{}/", e.name),
                false => e.name.clone(),
            })
            .collect();
        let common = common_prefix(&labels);
        let inline = typed && self.scope != Scope::Save && self.inline.completing();
        if inline && !stem.is_empty() && common.len() > stem.len() {
            let rest = self.written(&common[stem.len()..]);
            self.inline.offer(edit, &query, &rest);
        } else {
            self.inline.drop_tail(edit);
        }
        if labels.iter().all(|l| l == stem) {
            return;
        }
        self.list.set_rows(labels.into_iter().take(MAX_ROWS).collect());
    }

    /// No list when the names match only `query` itself.
    fn fill_names(&mut self, query: &str) {
        let folded = crate::completion::folded;
        let query = folded(query);
        if query.is_empty() {
            return;
        }
        let labels: Vec<&String> =
            (self.names.iter()).filter(|n| folded(n).starts_with(&query)).collect();
        if labels.iter().all(|n| folded(n) == query) {
            return;
        }
        self.list.set_rows(labels.into_iter().take(MAX_ROWS).cloned().collect());
        self.naming = self.list.is_open();
    }
}

/// Where the path starts in `text` and where its last name starts; `None` when nothing completes
/// (no path in `scope`, quotes, a pattern, a bare `~`).
pub fn split(text: &str, scope: Scope) -> Option<(usize, usize)> {
    let rooted = |s: &str| s.starts_with('/') || s.starts_with('~');
    let start = match scope {
        Scope::Relative | Scope::Save if text.trim_start().starts_with('"') => return None,
        Scope::Relative | Scope::Save => 0,
        Scope::Rooted if rooted(text) => 0,
        Scope::Rooted => {
            let (i, c) = text.char_indices().rfind(|(_, c)| c.is_whitespace())?;
            let at = i + c.len_utf8();
            rooted(&text[at..]).then_some(at)?
        }
        Scope::Shell => {
            let at = last_word(text);
            shell_word(&text[at..])?;
            rooted(&text[at..]).then_some(at)?
        }
    };
    let path = &text[start..];
    if path.is_empty() || path == "~" || path.contains(['*', '?']) {
        return None;
    }
    let stem = path.rfind('/').map_or(0, |i| i + 1);
    if stem == 0 && path.starts_with('~') {
        return None;
    }
    Some((start, start + stem))
}

/// Whitespace after a backslash ends no word.
fn last_word(text: &str) -> usize {
    let mut at = 0;
    let mut chars = text.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            c if c.is_whitespace() => at = i + c.len_utf8(),
            _ => {}
        }
    }
    at
}

pub fn shell_escape(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        let plain = c.is_ascii_alphanumeric()
            || matches!(c, '/' | '.' | '_' | '-' | '+' | ',' | ':' | '@' | '%' | '=' | '~')
            || (!c.is_ascii() && !c.is_whitespace());
        if !plain {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The reverse of [`shell_escape`]; `None` when `word` is not one plain word to a shell.
pub fn shell_word(word: &str) -> Option<String> {
    let mut out = String::with_capacity(word.len());
    let mut chars = word.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next()? {
                '\n' => return None,
                e => out.push(e),
            },
            c if c.is_whitespace() || "'\"$`;&|<>(){}*?[]".contains(c) => return None,
            c => out.push(c),
        }
    }
    Some(out)
}

fn common_prefix(labels: &[String]) -> &str {
    let Some(first) = labels.first() else {
        return "";
    };
    let mut end = first.len();
    for l in &labels[1..] {
        end = first
            .char_indices()
            .zip(l.chars())
            .find(|((_, a), b)| a != b)
            .map_or(end.min(l.len()), |((i, _), _)| i.min(end));
    }
    &first[..end]
}

impl Drops for PathComplete {
    fn list(&self) -> &DropList {
        &self.list
    }

    fn list_mut(&mut self) -> &mut DropList {
        &mut self.list
    }

    fn close(&mut self) {
        PathComplete::close(self);
    }
}

pub type Popped<'a> = droplist::Popped<'a, PathComplete>;

#[cfg(test)]
mod tests;
