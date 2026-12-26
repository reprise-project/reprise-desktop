//! How an edit reaches config.toml: [`change`] takes the values from the edited document and every
//! other byte from the file. A key keeps its form and its line until its value changes. A row of a
//! list that goes or moves takes along what stands on it: a comment beside it, inside it, or right
//! above it with no blank line between. Every other comment stays, one above a key or a list's
//! first row too.
//! A file of a form this cannot place is written anew as a whole: the values count, not the lines.

use crate::startmenu::{increasing, paired};
use std::collections::BTreeMap;
use std::ops::Range;
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, Value};

/// `text` with the values `edit` leaves in it. Its tables find their old place by their position,
/// so a row without one is a new row. Err is `edit`'s, or [`parse`](crate::parse)'s.
pub fn change(
    text: &str,
    edit: impl FnOnce(&mut DocumentMut) -> Result<(), String>,
) -> Result<String, String> {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mark = &text[..text.len() - body.len()];
    let crlf = body.contains('\n') && !body.replace("\r\n", "").contains('\n');
    let mut old = if crlf { body.replace("\r\n", "\n") } else { body.to_string() };
    if !old.is_empty() && !old.ends_with('\n') {
        old.push('\n');
    }
    let was = crate::spanned(&old)?;
    let mut new = was.clone().into_mut();
    edit(&mut new)?;
    if settings(was.as_item()) == settings(new.as_item()) {
        return Ok(text.to_string());
    }
    let out = in_place(&old, &was, &new).unwrap_or_else(|| {
        log::warn!("config.toml: its form is too rare to change in place, so it is written anew");
        written(new)
    });
    // No blank line is left on top by a first block that went.
    let out = if old.starts_with('\n') { &out } else { out.trim_start_matches('\n') };
    Ok(format!("{mark}{}", if crlf { out.replace('\n', "\r\n") } else { out.into() }))
}

/// `old` with only the pieces replaced that `new` changes. None when that does not say all that
/// `new` says.
fn in_place(old: &str, was: &Table, new: &DocumentMut) -> Option<String> {
    let mut p = Patch::new(old);
    p.table(was, new, &mut Vec::new(), 0, old.len());
    let out = p.text(0..old.len());
    let says = crate::spanned(&out).ok()?;
    (settings(says.as_item()) == settings(new.as_item())).then_some(out)
}

/// What `item` says: every value by its path, and how long each list is. An empty table says
/// nothing.
fn settings(item: &Item) -> BTreeMap<String, String> {
    fn add(item: Item, at: &str, out: &mut BTreeMap<String, String>) {
        let rows: Vec<Item> = match item {
            Item::None => return,
            Item::Table(t) => {
                return t.into_iter().for_each(|(k, item)| add(item, &format!("{at}.{k:?}"), out));
            }
            Item::Value(Value::InlineTable(t)) => return add(Item::Table(t.into_table()), at, out),
            Item::ArrayOfTables(rows) if rows.is_empty() => return,
            Item::ArrayOfTables(rows) => rows.into_iter().map(Item::Table).collect(),
            Item::Value(Value::Array(a)) => a.into_iter().map(Item::Value).collect(),
            Item::Value(v) => {
                let number = (v.as_integer(), v.as_float());
                let said = format!("{:?}", (v.as_str(), number, v.as_bool(), v.as_datetime()));
                out.insert(at.into(), said);
                return;
            }
        };
        out.insert(at.into(), rows.len().to_string());
        for (i, row) in rows.into_iter().enumerate() {
            add(row, &format!("{at}.{i}"), out);
        }
    }
    let mut out = BTreeMap::new();
    add(item.clone(), "", &mut out);
    out
}

/// The library's text of `doc`, each table where `doc` has it and not at its old position.
fn written(mut doc: DocumentMut) -> String {
    fn unplace(t: &mut Table) {
        t.set_position(None);
        for (_, item) in t.iter_mut() {
            match item {
                Item::Table(t) => unplace(t),
                Item::ArrayOfTables(rows) => rows.iter_mut().for_each(unplace),
                _ => {}
            }
        }
    }
    unplace(&mut doc);
    doc.to_string()
}

struct Patch<'a> {
    old: &'a str,
    /// Of two for one place, the first here comes first in the text.
    edits: Vec<(Range<usize>, String)>,
}

impl<'a> Patch<'a> {
    fn new(old: &'a str) -> Self {
        Patch { old, edits: Vec::new() }
    }

    /// `lead` is how many names at the end of `path` stand before each key (`taskbar.height`), and
    /// `end` where a table that `was` lacks goes.
    fn table(&mut self, was: &Table, now: &Table, path: &mut Vec<String>, lead: usize, end: usize) {
        for (name, old) in was {
            let new = now.get(name).cloned();
            path.push(name.into());
            match (old, new) {
                // A row with a place in the file moved here, and its comments need a table.
                (Item::Value(v), Some(Item::ArrayOfTables(rows)))
                    if !self.old[at(v)].contains('#')
                        && rows.iter().any(|t| !headed(t).is_empty()) =>
                {
                    let lines = self.line(at(v).start)..self.after(at(v).end);
                    let beside = self.old[at(v).end..lines.end].trim_start();
                    self.edits.push((lines, beside.into()));
                    self.block(path, Item::ArrayOfTables(rows), end);
                }
                (Item::Value(v), new) => {
                    let key = was.key(name).and_then(|k| k.span()).unwrap_or_default();
                    let lines = self.line(key.start)..self.after(at(v).end);
                    match new.and_then(|n| n.into_value().ok()) {
                        None => self.edits.push((lines, String::new())),
                        Some(new) => self.value(v, &new),
                    }
                }
                (Item::Table(t), new) => {
                    let new = new.and_then(|n| n.into_table().ok()).unwrap_or_default();
                    let lead = if t.is_dotted() { lead + 1 } else { 0 };
                    self.table(t, &new, path, lead, end);
                    if !t.is_implicit() && !t.is_empty() && new.is_empty() {
                        self.emptied(t);
                    }
                }
                (Item::ArrayOfTables(rows), new) => {
                    let new = new.and_then(|n| n.into_array_of_tables().ok()).unwrap_or_default();
                    self.rows(rows, &new, path);
                }
                (Item::None, _) => {}
            }
            path.pop();
        }
        let lacks = |name: &str| was.get(name).is_none_or(Item::is_array_of_tables);
        let keys = now.iter().filter_map(|(name, new)| Some((name, new.as_value()?)));
        let keys = keys.filter(|(name, _)| lacks(name));
        let keys = keys.map(|(name, v)| (name, Item::Value(bare(v).decorated(" ", ""))));
        self.keys(was, Table::from_iter(keys), path, lead, end);
        for (name, new) in
            now.iter().filter(|(name, new)| !was.contains_key(name) && !new.is_value())
        {
            path.push(name.into());
            self.block(path, new.clone(), end);
            path.pop();
        }
    }

    /// `keys` go under the last key of `t`.
    fn keys(&mut self, t: &Table, mut keys: Table, path: &[String], lead: usize, end: usize) {
        if keys.is_empty() {
            return;
        }
        if t.is_implicit() && !t.is_dotted() {
            return self.block(path, Item::Table(keys), end);
        }
        for name in path[path.len() - lead..].iter().rev() {
            keys.set_dotted(true);
            keys = Table::from_iter([(name, Item::Table(keys))]);
        }
        let under = match own_end(t) {
            0 => 0,
            own => self.after(own),
        };
        // Before a table that goes to the same place.
        self.edits.insert(0, (under..under, keys.to_string()));
    }

    /// `[t]` lost its last key: its header goes unless a comment is on it or under it.
    fn emptied(&mut self, t: &Table) {
        let head = self.line(start(t));
        let under = self.after(head);
        let left = self.text(under..self.old.len());
        let mut below = left.lines().take_while(|l| !l.trim_start().starts_with('['));
        if !self.old[head..under].contains('#') && !below.any(says) {
            self.edits.push((head..self.after(own_end(t)), String::new()));
        }
    }

    fn block(&mut self, path: &[String], item: Item, end: usize) {
        let blank = self.old[..end].ends_with("\n\n") || end == 0;
        let gap = if blank && !self.edits.iter().any(|(r, _)| r.end == end) { "" } else { "\n" };
        self.edits.push((end..end, format!("{gap}{}", printed(path, item))));
    }

    fn rows(&mut self, was: &ArrayOfTables, now: &ArrayOfTables, path: &[String]) {
        let cells: Vec<_> = (was.iter().enumerate())
            .map(|(i, t)| self.cell(i == 0, start(t), headed(t).last().map_or(0, |t| own_end(t))))
            .collect();
        // Another table can stand between two of a row, and it stays.
        let gone = |p: &Patch, j: usize| {
            let own = was.get(j).map(headed).unwrap_or_default();
            let runs = own.chunk_by(|a, b| a.position().map(|at| at + 1) == b.position());
            let ends = runs.filter_map(|run| run.first().zip(run.last())).enumerate();
            ends.map(|(n, (a, b))| p.cell(j + n == 0, start(a), own_end(b))).collect()
        };
        let place = |t: &Table| was.iter().position(|o| t.position() == o.position());
        let from: Vec<_> = now.iter().map(place).collect();
        let front = cells.first().map_or(self.old.len(), |c| c.start);
        let kept = |row: &mut Patch, i, j: usize| {
            if let (Some(old), Some(new)) = (was.get(j), now.get(i)) {
                row.table(old, new, &mut path.to_vec(), 0, cells[j].end);
            }
        };
        let listed = self.old[..front].lines().last().is_some_and(says);
        let apart = cells.get(1).is_none_or(|c| self.old[..c.start].ends_with("\n\n"));
        self.arrange(&cells, &from, front, gone, kept, |i, to, moved| {
            let row = || Item::ArrayOfTables(now.get(i).into_iter().cloned().collect());
            let row = moved.unwrap_or_else(|| printed(path, row()));
            let gap = if to != front && apart || listed && says(&row) { "\n" } else { "" };
            let end = if to == front && apart { "\n" } else { "" };
            format!("{gap}{row}{end}")
        });
    }

    fn value(&mut self, was: &Value, now: &Value) {
        if same(was, now) {
            return;
        }
        let dotted = |v: &Value| v.as_inline_table().is_some_and(InlineTable::is_dotted);
        match (was, now) {
            (Value::Array(a), Value::Array(b)) if self.old[at(was)].contains('\n') => {
                self.items(at(was), a, b);
            }
            (Value::InlineTable(a), Value::InlineTable(b))
                if a.len() == b.len() && a.iter().all(|(k, v)| b.contains_key(k) && !dotted(v)) =>
            {
                a.iter().for_each(|(k, v)| self.value(v, &b[k]));
            }
            _ => self.edits.push((at(was), bare(now).to_string())),
        }
    }

    /// An array over several lines.
    fn items(&mut self, whole: Range<usize>, a: &Array, b: &Array) {
        let (was, now): (Vec<&Value>, Vec<&Value>) = (a.iter().collect(), b.iter().collect());
        let mut from = paired(&was, &now, 2, |pass, o, n| match pass {
            0 => same(o, n),
            _ => shares(o, n),
        });
        for i in 0..from.len() {
            if was.len() == now.len() && from[i].is_none() && !from.contains(&Some(i)) {
                from[i] = Some(i);
            }
        }
        let (old, close) = (self.old, whole.end - 1);
        let leads = |start: usize| old[self.line(start)..start].trim().is_empty();
        let mut cells = Vec::new();
        for v in was.iter().map(|v| at(v)) {
            let rest = old[v.end..close].trim_start_matches([' ', '\t']);
            let end = match rest.strip_prefix(',') {
                Some(rest) => close - rest.len(),
                None if cells.len() + 1 == was.len() && !a.trailing_comma() => v.end,
                // The comma is on a line of its own.
                None => {
                    let all = bare(&Value::Array(b.clone())).to_string();
                    return self.edits.push((whole, all));
                }
            };
            let after = old[end..self.after(end)].trim();
            let alone = leads(v.start) && (after.is_empty() || says(after));
            cells.push(if alone {
                self.cell(cells.is_empty(), v.start, end)
            } else {
                v.start..end
            });
        }
        let kept = |item: &mut Patch, i: usize, j: usize| {
            item.value(was[j], now[i]);
            let end = at(was[j]).end;
            if j + 1 == was.len() && !a.trailing_comma() && i + 1 < now.len() {
                item.edits.push((end..end, ",".into()));
            }
        };
        let line = was.last().map_or("  ", |v| &old[self.line(at(v).start)..]);
        let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
        let front = match cells.first().map(|c| c.start) {
            Some(first) if leads(first) => self.cell(false, first, first).start,
            Some(first) => first,
            None => self.line(close),
        };
        let gone = |_: &Patch, j: usize| vec![cells[j].clone()];
        self.arrange(&cells, &from, front, gone, kept, |i, to, moved| {
            let item = moved.unwrap_or_else(|| format!("{},", bare(now[i])));
            match old[..to].ends_with('\n') {
                true if item.ends_with('\n') => item,
                true => format!("{indent}{item}\n"),
                false => format!(" {}", item.trim_start()),
            }
        });
    }

    /// Puts the item `from[i]` of `cells`, or a new one, in place `i`. What is between the cells
    /// stays, and as many items as can. `made` gets the place and a moved item's text.
    fn arrange(
        &mut self,
        cells: &[Range<usize>],
        from: &[Option<usize>],
        front: usize,
        gone: impl Fn(&Patch, usize) -> Vec<Range<usize>>,
        kept: impl Fn(&mut Patch, usize, usize),
        made: impl Fn(usize, usize, Option<String>) -> String,
    ) {
        // The first one if it can, so that the comment above the list stays right above it.
        let stays = increasing(from, |i| 2 * from.len() + usize::from(from[i] == Some(0)));
        let stay = |j| from.iter().zip(&stays).any(|(from, stays)| *stays && *from == Some(j));
        for j in (0..cells.len()).filter(|&j| !stay(j)) {
            let pieces = gone(self, j);
            self.edits.extend(pieces.into_iter().map(|r| (r, String::new())));
        }
        let mut under = front;
        for (i, from) in from.iter().enumerate() {
            let mut item = Patch::new(self.old);
            from.iter().for_each(|&j| kept(&mut item, i, j));
            if let Some(j) = from.filter(|_| stays[i]) {
                // Before a table that goes to the same place.
                self.edits.splice(0..0, item.edits);
                under = self.past(cells[j].end);
            } else {
                let moved = from.map(|j| gone(self, j).into_iter().map(|r| item.text(r)).collect());
                self.edits.push((under..under, made(i, under, moved)));
            }
        }
    }

    /// `range` with the edits in it. One that starts within another is void.
    fn text(&self, range: Range<usize>) -> String {
        let mut edits: Vec<_> = self.edits.iter().collect();
        edits.sort_by_key(|(r, _)| (r.start, r.end));
        let (mut out, mut from) = (String::new(), range.start);
        for (r, with) in edits {
            if r.start < from || r.end > range.end {
                continue;
            }
            out += &self.old[from..r.start];
            out += with;
            from = r.end;
            let rest = &self.old[from..];
            if with.is_empty()
                && out.ends_with("\n\n")
                && (rest.is_empty() || rest.starts_with('\n'))
            {
                out.pop();
            }
        }
        out + &self.old[from..range.end]
    }

    /// The lines of the item from `start` to `end`.
    fn cell(&self, first: bool, start: usize, end: usize) -> Range<usize> {
        top(self.old, first, start)..self.after(end)
    }

    /// `at`, or what follows the comment that starts there when nothing stands right under it.
    fn past(&self, at: usize) -> usize {
        let said = self.old[at..].split_inclusive('\n').take_while(|l| says(l));
        let end = at + said.map(str::len).sum::<usize>();
        let next = self.old[end..].lines().next();
        if next.is_none_or(|l| l.trim().is_empty()) { end } else { at }
    }

    fn line(&self, at: usize) -> usize {
        self.old[..at].rfind('\n').map_or(0, |n| n + 1)
    }

    fn after(&self, at: usize) -> usize {
        self.old[at..].find('\n').map_or(self.old.len(), |n| at + n + 1)
    }
}

/// Where the lines of the item at `start` begin. The comment right above a list's `first` one is
/// the list's, unless another stands above that.
pub fn top(text: &str, first: bool, start: usize) -> usize {
    let line = text[..start].rfind('\n').map_or(0, |n| n + 1);
    let above = text[..line].split_inclusive('\n').rev().take_while(|l| says(l));
    let own = line - above.map(str::len).sum::<usize>();
    let head = first && !text[..own].trim_end().lines().last().is_some_and(says);
    if head { line } else { own }
}

fn says(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

fn at(v: &Value) -> Range<usize> {
    v.span().unwrap_or_default()
}

/// `v` in the common form, without what stands around it.
fn bare(v: &Value) -> Value {
    let mut v = v.clone();
    match &mut v {
        Value::Array(a) => a.fmt(),
        Value::InlineTable(t) => t.fmt(),
        _ => {}
    }
    v.decorated("", "")
}

/// Where the header and the keys of `t` end, its tables left out.
fn own_end(t: &Table) -> usize {
    let head = if t.is_implicit() { 0 } else { t.span().unwrap_or_default().end };
    t.get_values().iter().map(|(_, v)| at(v).end).fold(head, usize::max)
}

fn start(t: &Table) -> usize {
    t.span().unwrap_or_default().start
}

/// `t` and the tables in it that have a header, in the order of the file.
fn headed(t: &Table) -> Vec<&Table> {
    let inner = t.iter().flat_map(|(_, item)| match item {
        Item::Table(t) => headed(t),
        Item::ArrayOfTables(a) => a.iter().flat_map(headed).collect(),
        _ => Vec::new(),
    });
    let mut all: Vec<_> = t.position().map(|_| t).into_iter().chain(inner).collect();
    all.sort_by_key(|t| t.position());
    all
}

/// `item` as the table or list called `path`.
fn printed(path: &[String], mut item: Item) -> String {
    for name in path.iter().rev() {
        let mut parent = Table::from_iter([(name, item)]);
        parent.set_implicit(true);
        item = Item::Table(parent);
    }
    let text = written(item.into_table().unwrap_or_default().into());
    text.trim_start_matches('\n').to_string()
}

fn same(a: &Value, b: &Value) -> bool {
    settings(&Item::Value(a.clone())) == settings(&Item::Value(b.clone()))
}

/// Whether two inline tables have a key with the same value.
fn shares(a: &Value, b: &Value) -> bool {
    let (Some(a), Some(b)) = (a.as_inline_table(), b.as_inline_table()) else {
        return false;
    };
    a.iter().any(|(k, v)| b.get(k).is_some_and(|b| same(v, b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::startmenu::{push, remove_entries, tables_mut, write_list};
    use crate::{key, remove, set};
    use toml_edit::TableLike;

    /// A file, an edit of it, and the pieces of the file that change with it.
    type Row<'a> = (&'a str, fn(&mut DocumentMut), &'a [(&'a str, &'a str)]);

    fn put(doc: &mut DocumentMut, table: &'static str, name: &'static str, v: impl Into<Value>) {
        set(doc, &key(table, name), v.into()).unwrap();
    }

    fn icons(doc: &mut DocumentMut, names: &[&str]) {
        put(doc, "", "system_icons", names.iter().copied().collect::<Array>());
    }

    fn row(app: &str) -> Table {
        Table::from_iter([("app_id", toml_edit::value(app))])
    }

    fn drop_rule(doc: &mut DocumentMut, app: &str) {
        remove_entries(doc, &key("", "window_rules"), |t| {
            t.get("app_id").unwrap().as_str() == Some(app)
        });
    }

    fn states(doc: &mut DocumentMut) {
        for rule in doc.get_mut("window_rules").map(tables_mut).unwrap_or_default() {
            rule.insert("state", toml_edit::value("full"));
        }
    }

    fn order(doc: &mut DocumentMut, to: &[usize]) {
        let rules = doc["window_rules"].as_array_of_tables_mut().unwrap();
        let old: Vec<Table> = std::mem::take(rules).into_iter().collect();
        to.iter().for_each(|&i| rules.push(old[i].clone()));
    }

    const RULES: &str = "\
# my rules
[[window_rules]]
app_id = \"a\" # first
# hold = 1

# between

# about b
[[window_rules]] # on b
# in b
app_id = \"b\"
state = \"full\"
# under b

[[window_rules]]
app_id = \"c\"

# about idle
[idle]
lock_after = 60
";
    const B: &str =
        "# about b\n[[window_rules]] # on b\n# in b\napp_id = \"b\"\nstate = \"full\"\n";
    const C: &str = "[[window_rules]]\napp_id = \"c\"\n";
    const NEW: &str = "[[window_rules]]\napp_id = \"new\"\n";

    const ICONS: &str = "\
# the desktop
system_icons = [ # shown
  \"documents\", # mine

  # my machine
  \"computer\",
  \"home\", \"bin\" # both
] # icons
[idle]
";

    #[test]
    fn an_edit_moves_only_the_bytes_of_what_it_changes() {
        let example = include_str!("../../../config.example.toml");
        let (b_c, c_new) = (format!("# under b\n\n{C}"), format!("{C}\n{NEW}"));
        let last = example.split_inclusive('\n').next_back().unwrap();
        let terminal = example.split_inclusive('\n').find(|l| l.starts_with("terminal")).unwrap();
        let tail = format!("\n{NEW}");
        let rows: &[Row] = &[
            // Keys.
            (
                "a = 1   # one\n b='x' # two\n[t] # t\nc = 2.0\nd = [ 1,2 ]",
                |d| {
                    put(d, "", "a", 2);
                    put(d, "", "b", "x");
                    put(d, "t", "c", 2);
                    put(d, "t", "d", Array::from_iter([1, 2]));
                    put(d, "t", "e", true);
                },
                &[("a = 1", "a = 2"), ("2.0", "2"), ("[ 1,2 ]", "[ 1,2 ]\ne = true\n")],
            ),
            (
                "t = { a = 1, b = 'x' } # t\nu.v.w = 1 # u\n",
                |d| {
                    put(d, "t", "a", 2);
                    put(d, "u.v", "x", 3);
                },
                &[("a = 1", "a = 2"), ("# u\n", "# u\nu.v.x = 3\n")],
            ),
            (
                "# about b\na = 1 # a\nb = 2\n\n# about c\nc = 3\n\n[t]\nd = 4\n",
                |d| ["a", "c"].iter().for_each(|k| drop(d.remove(k))),
                &[("a = 1 # a\n", ""), ("c = 3\n", "")],
            ),
            (
                "[a]\nx = 1\n\n# the end\n",
                |d| put(d, "b", "y", 2),
                &[("# the end\n", "# the end\n\n[b]\ny = 2\n")],
            ),
            (
                "[i.b]\nx = 1\n",
                |d| {
                    put(d, "i", "y", 2);
                    put(d, "i", "z", 3);
                },
                &[("x = 1\n", "x = 1\n\n[i]\ny = 2\nz = 3\n")],
            ),
            ("[t]\nx = 1\n", |d| put(d, "", "a", 1), &[("[t]", "a = 1\n[t]")]),
            (
                "[a]\nx = 1\n\n[b]\ny = 1",
                |d| {
                    put(d, "a.c", "z", 1);
                    put(d, "b", "z", 1);
                },
                &[("y = 1", "y = 1\nz = 1\n\n[a.c]\nz = 1\n")],
            ),
            (
                "idle = { lock_after = 5 } # mine\n",
                |d| put(d, "idle.battery", "lock_after", 3),
                &[("5 }", "5, battery = { lock_after = 3 } }")],
            ),
            (
                "idle = {battery.lock_after = 5} # mine\n",
                |d| put(d, "idle.battery", "suspend_after", 3),
                &[("5}", "5, battery.suspend_after = 3 }")],
            ),
            (
                "a = 1\n",
                |d| put(d, "idle.battery", "lock_after", 3),
                &[("a = 1\n", "a = 1\n\n[idle.battery]\nlock_after = 3\n")],
            ),
            ("\u{feff}[t]\nx = 1\n", |d| put(d, "", "a", 1), &[("[t]", "a = 1\n[t]")]),
            (
                "a = 1 # one\r\n\r\n[t]\r\nx = 1\r\n",
                |d| {
                    put(d, "", "b", 1);
                    put(d, "u", "y", 2);
                },
                &[("one\r\n", "one\r\nb = 1\r\n"), ("x = 1\r\n", "x = 1\r\n\r\n[u]\r\ny = 2\r\n")],
            ),
            // The header of a table that lost its last key.
            (
                "[a]\nx = 1\n\n# the end\n\n[b]\ny = 2\n",
                |d| remove(d, &key("b", "y")),
                &[("\n[b]\ny = 2\n", "")],
            ),
            (
                "# about a\n[a]\nx = 1\n\n[b]\ny = 1\n# under b\n\n[c] # on c\nz = 1\n",
                |d| {
                    ["a.x", "b.y", "c.z"].iter().for_each(|k| {
                        d[&k[..1]].as_table_mut().unwrap().remove(&k[2..]);
                    })
                },
                &[("[a]\nx = 1\n", ""), ("y = 1\n", ""), ("z = 1\n", "")],
            ),
            // The rows of a list.
            (RULES, |d| drop_rule(d, "a"), &[("[[window_rules]]\napp_id = \"a\" # first\n", "")]),
            (RULES, |d| drop_rule(d, "b"), &[(B, "")]),
            (RULES, |d| drop_rule(d, "c"), &[(&format!("\n{C}"), "")]),
            (RULES, |d| push(d, &key("", "window_rules"), row("new")), &[(C, &c_new)]),
            (
                RULES,
                |d| order(d, &[0, 2, 1]),
                &[(&b_c, "# under b\n"), ("# hold = 1\n", &format!("# hold = 1\n\n{C}"))],
            ),
            (
                RULES,
                |d| {
                    let mut rules = tables_mut(&mut d["window_rules"]);
                    rules[1].insert("app_id", toml_edit::value("d"));
                    rules[1].remove("state");
                },
                &[("app_id = \"b\"\nstate = \"full\"\n", "app_id = \"d\"\n")],
            ),
            (
                "# mine\n[[window_rules]]\nx = 1\n\n[[window_rules]]\nx = 2\n\n[[window_rules]]\nx = 3\n",
                |d| order(d, &[1, 0, 2]),
                &[
                    ("\n[[window_rules]]\nx = 2\n", ""),
                    ("# mine\n", "# mine\n[[window_rules]]\nx = 2\n\n"),
                ],
            ),
            (
                "[[r]]\nx = 1\n# y = 2\n",
                |d| push(d, &key("", "r"), Table::from_iter([("x", toml_edit::value(2))])),
                &[("# y = 2\n", "# y = 2\n\n[[r]]\nx = 2\n")],
            ),
            (
                "[idle.battery]\nx = 1\n\n[[window_rules]]\napp_id = \"a\"\n",
                |d| {
                    put(d, "idle", "lock_after", 60);
                    drop_rule(d, "a");
                },
                &[("[[window_rules]]\napp_id = \"a\"\n", "[idle]\nlock_after = 60\n")],
            ),
            (
                "[[window_rules]]\nx = 1\n\n[t]\n# y = 1\n\n[[window_rules.items]]\n\n\
                 [[window_rules]]\nx = 2\n\n[[window_rules]]\nx = 3\n",
                |d| order(d, &[2, 1]),
                &[
                    ("\n[[window_rules]]\nx = 3\n", ""),
                    ("[[window_rules]]\nx = 1\n", "[[window_rules]]\nx = 3\n"),
                    ("[[window_rules.items]]\n\n", ""),
                ],
            ),
            // Lists of a form that has the whole file written anew.
            (
                "[r]\nx = 1\n\n[t]\nx = 2\n",
                |d| push(d, &key("", "r"), row("new")),
                &[("[r]\nx = 1\n", "[[r]]\napp_id = \"new\"\n")],
            ),
            (
                "window_rules = [] # none yet\n",
                |d| push(d, &key("", "window_rules"), row("new")),
                &[("[]", "[{ app_id = \"new\" }]")],
            ),
            // The items of an array over several lines.
            (
                "system_icons = [\n  \"documents\", \"computer\",\n  \"home\", \"bin\",\n]\n",
                |d| icons(d, &["computer", "home", "bin", "network"]),
                &[("\"documents\",", ""), ("\"bin\",", "\"bin\", \"network\",")],
            ),
            (
                "system_icons = [\n  \"home\", # one\n  \"bin\"\n]\n",
                |d| icons(d, &["bin", "new"]),
                &[("  \"home\", # one\n", ""), ("\"bin\"", "\"bin\",\n  \"new\",")],
            ),
            (
                "# icons\nsystem_icons = [\n  \"home\",\n  \"bin\"\n  ,\n] # both\n",
                |d| icons(d, &["home", "bin", "new"]),
                &[("[\n  \"home\",\n  \"bin\"\n  ,\n]", "[\"home\", \"bin\", \"new\"]")],
            ),
            (
                ICONS,
                |d| icons(d, &["documents", "computer", "home"]),
                &[("\"home\", \"bin\"", "\"home\", ")],
            ),
            (
                ICONS,
                |d| icons(d, &["documents", "home", "bin"]),
                &[("  # my machine\n  \"computer\",\n", "")],
            ),
            (ICONS, |d| icons(d, &["documents", "new", "home", "bin"]), &[("computer", "new")]),
            (
                "window_rules = [\n  { app_id = 'a' }, # a\n  { app_id = 'b' }, # b\n]\n",
                |d| {
                    drop_rule(d, "a");
                    states(d);
                },
                &[("  { app_id = 'a' }, # a\n", ""), ("'b' }", "'b', state = \"full\" }")],
            ),
            (
                ICONS,
                |d| icons(d, &["computer", "documents", "home", "bin", "new"]),
                &[
                    ("  # my machine\n  \"computer\",\n", ""),
                    (
                        "  \"documents\", # mine\n",
                        "  # my machine\n  \"computer\",\n  \"documents\", # mine\n",
                    ),
                    ("\"bin\" # both", "\"bin\", \"new\", # both"),
                ],
            ),
            (
                "r = [\n  # { app_id = \"x\" },\n]\n",
                |d| push(d, &key("", "r"), row("new")),
                &[("},\n", "},\n  { app_id = \"new\" },\n")],
            ),
            (
                "window_rules = [\n  # { app_id = \"x\" },\n  { app_id = \"new\" },\n]\n",
                |d| rules(d, &[]),
                &[("  { app_id = \"new\" },\n", "")],
            ),
            // The example.
            (example, |_| {}, &[]),
            (
                example,
                |d| {
                    icons(d, &["documents", "home", "recycle-bin"]);
                    put(d, "", "start_icon", false);
                    put(d, "icons", "theme", "gnome");
                    remove(d, &key("", "terminal"));
                    push(d, &key("", "window_rules"), row("new"));
                },
                &[
                    (terminal, ""),
                    ("\"computer\", \"home\", \"recycle", "\"home\", \"recycle"),
                    ("theme = \"hicolor\"", "theme = \"gnome\""),
                    (last, &format!("{last}{tail}")),
                ],
            ),
        ];
        for (before, edit, moved) in rows {
            let after = moved.iter().fold(before.to_string(), |t, (a, b)| {
                assert_eq!(t.matches(a).count(), 1, "{a}");
                t.replacen(a, b, 1)
            });
            let run = |d: &mut DocumentMut| {
                edit(d);
                Ok(())
            };
            assert_eq!(change(before, run).unwrap(), after, "{moved:?}");
        }
    }

    /// Each part of a file in its forms: what stands above the first header, and the rest. A line
    /// ends in the marks of what it is about, `#free` for nothing.
    const PARTS: &[&[(&str, &str)]] = &[
        &[("a = 1 #a\n", ""), ("\n#free\n\n#free\n a='x' #a\n", "")],
        &[
            ("system_icons = ['x', \"y\", \"z\"] #icons\n", ""),
            ("system_icons = [\n  \"x\", \"y\", #x #y\n  'z', #z\n]\n", ""),
            ("system_icons = [\"x\", #icons\n\t\"y\", \"z\"] #icons\n", ""),
            (
                "system_icons = [ #free\n  'x', #x\n\n  #free\n\n  #y\n  \"y\", #y\n  'z' #z\n  #free\n] #free\n",
                "",
            ),
        ],
        &[
            ("idle.lock_after = 5 #lock\nidle.battery.lock_after = 3 #battery\n", ""),
            ("idle = { lock_after = 5 } #idle\n", ""),
            ("idle = {battery.lock_after = 3} #idle\n", ""),
            ("", "[idle] #free\nlock_after = 5 #lock\n\n#free\n"),
            ("", "[idle.battery]\nlock_after = 3 #battery\n"),
            (
                "",
                "[idle]\nlock_after = 5 #lock\n[idle.battery]\nlock_after = 3 #battery\n#free\n\n",
            ),
            ("", "[idle.battery]\nlock_after = 3 #battery\n\n[idle]\nlock_after = 5 #lock\n"),
        ],
        &[
            ("window_rules = []\n", ""),
            ("window_rules = [] #rules\n", ""),
            ("window_rules = [{ app_id = '1' }, { app_id = '2', state = 's' }] #rules\n", ""),
            (
                "window_rules = [\n  { app_id = '1', state = 's' }, #one\n  #two\n  { app_id = '2' } #two\n  #free\n] #free\n",
                "",
            ),
            (
                "",
                "#one\n[[window_rules]] #one\n#one\napp_id = '1' #one\n\n#two\n[[window_rules]] #two\napp_id = '2' #two\nstate = 's' #two\n#free\n\n",
            ),
            (
                "",
                "[[window_rules]] #one\napp_id = '1' #one\n[window_rules.more] #one\nx = 1 #one\n",
            ),
        ],
        &[
            ("", "[taskbar]\nheight = 30.0 #height\n"),
            ("", "[taskbar] #free\nheight = 30 #height\n'a.\u{fc}' = [\n  1, #free\n] #free\n"),
            ("taskbar.height = 30 #height\n", "[taskbar.\"b.c\"] #free\n"),
        ],
    ];

    /// Edits that change nothing when made again, and the marks of the lines each is about.
    type Edit = (&'static [&'static str], fn(&mut DocumentMut));
    const EDITS: &[Edit] = &[
        (&["#a"], |d| put(d, "", "a", 2)),
        (&["#a"], |d| remove(d, &key("", "a"))),
        (&[], |d| put(d, "u.v", "w", "#1")),
        (&["#lock", "#idle"], |d| put(d, "idle", "lock_after", 60)),
        (&["#lock", "#idle"], |d| remove(d, &key("idle", "lock_after"))),
        (&["#battery", "#idle"], |d| put(d, "idle.battery", "lock_after", 60)),
        (&["#battery", "#idle"], |d| remove(d, &key("idle.battery", "lock_after"))),
        (&["#idle"], |d| put(d, "idle.battery", "suspend_after", 60)),
        (&["#height"], |d| put(d, "taskbar", "height", 30)),
        (&["#height"], |d| remove(d, &key("taskbar", "height"))),
        (&["#icons", "#z"], |d| icons(d, &["x", "y", "z", "new"])),
        (&["#icons", "#x", "#z"], |d| icons(d, &["y", "new"])),
        (&["#icons", "#x", "#y", "#z"], |d| icons(d, &["z", "new", "x"])),
        (&["#icons", "#x", "#y", "#z"], |d| icons(d, &[])),
        (&["#rules", "#one", "#two"], states),
        (&["#rules", "#one"], |d| drop_rule(d, "1")),
        (&["#rules", "#two"], |d| drop_rule(d, "2")),
        (&["#rules", "#one", "#two", "[]"], |d| rules(d, &["2", "1", "new"])),
        (&["#rules", "#two", "[]"], |d| rules(d, &["1", "2", "new"])),
    ];

    fn rules(d: &mut DocumentMut, apps: &[&str]) {
        let app = |t: &dyn TableLike| Some(t.get("app_id")?.as_str()?.to_string());
        let want: Vec<String> = apps.iter().map(|a| a.to_string()).collect();
        write_list(d, &key("", "window_rules"), &want, app, |_, a, b| a == b, |a| row(a)).unwrap();
    }

    #[test]
    fn an_edit_of_any_file_keeps_every_line_it_is_not_about() {
        let mut seed = 1_u32;
        let mut roll = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize % n
        };
        for _ in 0..1000 {
            let mut parts = PARTS.to_vec();
            let (mut text, mut below) = ("#free\n".to_string(), String::new());
            while !parts.is_empty() {
                let forms = parts.swap_remove(roll(parts.len()));
                let (top, rest) = forms.get(roll(forms.len() + 1)).copied().unwrap_or_default();
                text += top;
                below += rest;
            }
            text += &below;
            text += ["", "\n", "\n#free"][roll(3)];
            let edits: Vec<Edit> = (0..=roll(3)).map(|_| EDITS[roll(EDITS.len())]).collect();
            let edit = |d: &mut DocumentMut| {
                edits.iter().for_each(|(_, edit)| edit(d));
                Ok(())
            };
            let was = crate::spanned(&text).unwrap();
            let mut new = was.clone().into_mut();
            edit(&mut new).unwrap();
            let shown = format!("{text}\n--- {:?}", edits.iter().map(|e| e.0).collect::<Vec<_>>());
            assert!(in_place(&text, &was, &new).is_some(), "written anew: {shown}");
            assert_eq!(change(&text, |_| Ok(())).unwrap(), text);
            let after = change(&text, edit).unwrap();
            assert_eq!(settings(crate::parse(&after).unwrap().as_item()), settings(new.as_item()));
            let last = edits[edits.len() - 1].1;
            let again = |d: &mut DocumentMut| {
                last(d);
                Ok(())
            };
            assert_eq!(change(&after, again).unwrap(), after, "{shown}");
            let framed = format!("\u{feff}{}", text.replace('\n', "\r\n"));
            let framed_after = change(&framed, edit).unwrap();
            assert_eq!(framed_after, format!("\u{feff}{}", after.replace('\n', "\r\n")), "{shown}");
            let mut lines = after.lines();
            for line in text.lines().filter(|l| l.contains('#')) {
                let about = edits.iter().flat_map(|e| e.0).any(|mark| line.contains(mark));
                assert!(
                    about || lines.any(|l| l == line),
                    "{line:?} is gone from\n{shown}\n--- {after}"
                );
            }
        }
    }
}
