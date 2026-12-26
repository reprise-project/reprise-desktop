//! The Start menu as Settings' Start Menu page and the open Start menu edit it: a tree of entries
//! read out of the file and written back as `[[startmenu_changes]]`, what sets it apart from the
//! default menu. A file listing the whole menu as `[[startmenu]]` keeps it whole, as its rows name
//! no default row.
//!
//! The changes for a folder are the default rows it leaves out, then its rows in order. The longest
//! run of default rows still in their default order stays put; every other row goes after the
//! staying row above it (`after = ""` for the folder's top). A change inside a folder that the
//! written changes hide is dropped.
//!
//! A page that a Control Panel leaves out is written hidden once, after the rest; pages take no
//! other change.

use crate::config::file::{FileMenuChange, FileMenuEntry};
use crate::config::{is_default_row, rows_in};
use crate::{Key, key as k, remove};
use reprisekit::tr;
use serde::de::DeserializeOwned;
use toml_edit::{ArrayOfTables, Decor, DocumentMut, Item, RawString, Table, TableLike, Value};

pub const STARTMENU: Key = k("", "startmenu");
pub const CHANGES: Key = k("", "startmenu_changes");

/// One row of the Start menu or of a folder in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A line; `id` as an item's.
    Separator { id: Option<String> },
    Item {
        /// The default row the entry stands for; None for a row of the user's own.
        id: Option<String>,
        /// The label as the file has it: `&` marks the access key and
        /// `{user}` stands for the full name, else the login name.
        label: String,
        /// An icon theme name or an absolute path.
        icon: Option<String>,
        /// The infotip, carried through untouched.
        tip: Option<String>,
        target: Target,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// `command = "..."`, run by the shell.
    Command(String),
    /// `action = "..."`, and the `command` a `spawn` action carries.
    Action(String, Option<String>),
    /// `submenu = "programs"`, `"settings"` or `"documents"`: a folder the compositor fills. For a
    /// Control Panel built from the changes, the Settings pages it shows; None for a row whose
    /// pages cannot be hidden.
    Special(String, Option<Vec<Entry>>),
    /// `items = [...]`: a folder of these entries.
    Folder(Vec<Entry>),
}

impl Entry {
    pub fn item(label: &str, icon: &str, target: Target) -> Entry {
        Entry::Item {
            id: None,
            label: label.into(),
            icon: (!icon.is_empty()).then(|| icon.into()),
            tip: None,
            target,
        }
    }

    /// A row running `command`, labelled with the plain text `name`: an `&` in it is doubled, so it
    /// does not mark the access key.
    pub fn program(name: &str, icon: &str, command: String) -> Entry {
        Entry::item(&reprisekit::text::escape_mnemonic(name), icon, Target::Command(command))
    }

    /// The folder's entries, for a folder the page can open and fill.
    pub fn items(&self) -> Option<&Vec<Entry>> {
        match self {
            Entry::Item { target: Target::Folder(v), .. } => Some(v),
            _ => None,
        }
    }

    fn items_mut(&mut self) -> Option<&mut Vec<Entry>> {
        match self {
            Entry::Item { target: Target::Folder(v), .. } => Some(v),
            _ => None,
        }
    }

    /// The page rows a Control Panel row shows ([`Target::Special`]).
    pub fn fixed(&self) -> Option<&Vec<Entry>> {
        match self {
            Entry::Item { target: Target::Special(_, Some(v)), .. } => Some(v),
            _ => None,
        }
    }

    fn fixed_mut(&mut self) -> Option<&mut Vec<Entry>> {
        match self {
            Entry::Item { target: Target::Special(_, Some(v)), .. } => Some(v),
            _ => None,
        }
    }

    /// Whether the row opens a submenu, one the compositor fills included.
    pub fn is_folder(&self) -> bool {
        matches!(self, Entry::Item { target: Target::Folder(_) | Target::Special(..), .. })
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            Entry::Item { label, .. } => Some(label),
            Entry::Separator { .. } => None,
        }
    }

    pub fn icon(&self) -> Option<&str> {
        match self {
            Entry::Item { icon, .. } => icon.as_deref(),
            Entry::Separator { .. } => None,
        }
    }

    pub fn id(&self) -> Option<&str> {
        match self {
            Entry::Item { id, .. } | Entry::Separator { id } => id.as_deref(),
        }
    }

    /// The entry as a `[[startmenu]]` file lists it, with no default row's id.
    fn plain(&self) -> Entry {
        match self {
            Entry::Separator { .. } => Entry::Separator { id: None },
            Entry::Item { label, icon, tip, target, .. } => Entry::Item {
                id: None,
                label: label.clone(),
                icon: icon.clone(),
                tip: tip.clone(),
                target: match target {
                    Target::Folder(v) => Target::Folder(v.iter().map(Entry::plain).collect()),
                    Target::Special(kind, _) => Target::Special(kind.clone(), None),
                    t => t.clone(),
                },
            },
        }
    }
}

/// A tree the page edits in step with the menu: the entries themselves,
/// and the tree view's nodes standing for them.
pub trait Branch: Sized {
    fn kids(&mut self) -> Option<&mut Vec<Self>>;
}

impl Branch for Entry {
    fn kids(&mut self) -> Option<&mut Vec<Entry>> {
        self.items_mut()
    }
}

impl Branch for reprisekit::controls::treeview::Node {
    fn kids(&mut self) -> Option<&mut Vec<Self>> {
        Some(&mut self.children)
    }
}

/// The sibling list the node at `parent` holds; `roots` for `[]`.
pub fn level<'a, T: Branch>(roots: &'a mut Vec<T>, parent: &[usize]) -> Option<&'a mut Vec<T>> {
    let mut at = roots;
    for &i in parent {
        at = at.get_mut(i)?.kids()?;
    }
    Some(at)
}

/// Moves the entry at `path` `by` places among its siblings: its new path, None at either end.
pub fn shift<T: Branch>(roots: &mut Vec<T>, path: &[usize], by: isize) -> Option<Vec<usize>> {
    let (&i, parent) = path.split_last()?;
    let v = level(roots, parent)?;
    let to = i.checked_add_signed(by).filter(|&to| to < v.len())?;
    if i >= v.len() {
        return None;
    }
    let e = v.remove(i);
    v.insert(to, e);
    let mut out = parent.to_vec();
    out.push(to);
    Some(out)
}

pub fn take<T: Branch>(roots: &mut Vec<T>, path: &[usize]) -> Option<T> {
    let (&i, parent) = path.split_last()?;
    let v = level(roots, parent)?;
    (i < v.len()).then(|| v.remove(i))
}

pub fn put<T: Branch>(roots: &mut Vec<T>, path: &[usize], e: T) -> Option<()> {
    let (&i, parent) = path.split_last()?;
    let v = level(roots, parent)?;
    (i <= v.len()).then(|| v.insert(i, e))
}

/// Where a new entry goes with `selected` picked (None for the menu itself): at the end of a picked
/// folder of entries, else right after the picked row, else at [`menu_end`].
pub fn insertion(entries: &[Entry], selected: Option<&[usize]>) -> Vec<usize> {
    let Some(sel) = selected.filter(|s| !s.is_empty()) else {
        return vec![menu_end(entries)];
    };
    if let Some(items) = get(entries, sel).and_then(Entry::items) {
        let mut p = sel.to_vec();
        p.push(items.len());
        return p;
    }
    let mut p = sel.to_vec();
    if let Some(last) = p.last_mut() {
        *last += 1;
    }
    p
}

/// The actions that end or leave the session, which close the menu as one block.
const SESSION_ACTIONS: &[&str] = &["lock", "logoff", "turnoff", "exit"];

/// The index above the session rows (Log Off, Turn Off, ...) that end `entries`, and the
/// separator over them.
fn menu_end(entries: &[Entry]) -> usize {
    let session = |e: &Entry| matches!(e, Entry::Item { target: Target::Action(a, _), .. } if SESSION_ACTIONS.contains(&a.as_str()));
    let mut end = entries.len();
    while end > 0 && session(&entries[end - 1]) {
        end -= 1;
    }
    if end < entries.len() && end > 0 && matches!(entries[end - 1], Entry::Separator { .. }) {
        end -= 1;
    }
    end
}

pub fn get<'a>(entries: &'a [Entry], path: &[usize]) -> Option<&'a Entry> {
    let (first, rest) = path.split_first()?;
    let mut e = entries.get(*first)?;
    for &i in rest {
        e = e.items()?.get(i)?;
    }
    Some(e)
}

pub fn rename(entries: &mut Vec<Entry>, path: &[usize], to: &str) -> bool {
    let Some((&i, parent)) = path.split_last() else {
        return false;
    };
    match level(entries, parent).and_then(|v| v.get_mut(i)) {
        Some(Entry::Item { label, .. }) => {
            *label = to.into();
            true
        }
        _ => false,
    }
}

fn all_pages() -> Vec<Entry> {
    crate::config::page_rows().iter().map(from_file).collect()
}

/// The page rows the Control Panel row `e` can list, sorted by name as Start sorts them, each
/// with whether `e` shows it; none for a row whose pages cannot be hidden.
pub fn fixed_rows(e: &Entry) -> Vec<(Entry, bool)> {
    let Some(shown) = e.fixed() else {
        return Vec::new();
    };
    let mut rows: Vec<(Entry, bool)> = (all_pages().into_iter())
        .map(|f| {
            let on = shown.iter().any(|s| s.id() == f.id());
            (f, on)
        })
        .collect();
    let name = |f: &Entry| {
        (f.id().and_then(crate::config::page_of_row))
            .map(|p| reprisekit::names::natural_key(&p.label()))
    };
    rows.sort_by_cached_key(|(f, _)| name(f));
    rows
}

/// Shows (`on`) or hides the page row `id` on every Control Panel row in `entries`, the shown
/// ones in their default order: a page change applies to them all. False when none changed.
pub fn show_page(entries: &mut [Entry], id: &str, on: bool) -> bool {
    let mut changed = false;
    for e in entries {
        if let Some(rows) = e.fixed_mut() {
            let shown: Vec<Entry> = (all_pages().into_iter())
                .filter(|f| match f.id() == Some(id) {
                    true => on,
                    false => rows.iter().any(|r| r.id() == f.id()),
                })
                .collect();
            changed |= *rows != shown;
            *rows = shown;
        }
        if let Some(kids) = e.items_mut() {
            changed |= show_page(kids, id, on);
        }
    }
    changed
}

fn hides_page(entries: &[Entry], id: &str) -> bool {
    (entries.iter()).any(|e| {
        e.fixed().is_some_and(|v| !v.iter().any(|f| f.id() == Some(id)))
            || hides_page(e.items().map_or(&[][..], Vec::as_slice), id)
    })
}

pub fn default_menu() -> Vec<Entry> {
    (crate::config::default_startmenu_entries().iter()).map(from_file).collect()
}

fn from_file(f: &FileMenuEntry) -> Entry {
    if f.separator == Some(true) {
        return Entry::Separator { id: f.id.clone() };
    }
    let target = match (&f.action, &f.command, &f.submenu, &f.items) {
        (Some(a), c, _, _) => Target::Action(a.clone(), c.clone()),
        (None, Some(c), _, _) => Target::Command(c.clone()),
        (None, None, Some(s), _) => Target::Special(
            s.clone(),
            (f.fixed.as_ref()).map(|v| v.iter().map(from_file).collect()),
        ),
        (None, None, None, items) => {
            Target::Folder(items.iter().flatten().map(from_file).collect())
        }
    };
    Entry::Item {
        id: f.id.clone(),
        label: f.label.clone().unwrap_or_default(),
        icon: crate::config::shown_icon(f.action.as_deref(), f.icon.as_deref()).map(str::to_string),
        tip: f.tip.clone(),
        target,
    }
}

/// The file's `[[startmenu]]` (or an inline `startmenu = [{...}]`), else the default menu with
/// its `[[startmenu_changes]]` made; None when it has neither.
pub fn read(doc: &DocumentMut) -> Option<Vec<Entry>> {
    let text = doc.to_string();
    if let Some(rows) = rows_in(&text, STARTMENU.name, FileMenuEntry::check) {
        let menu: Vec<Entry> = rows.iter().flatten().map(from_file).collect();
        // Start drops a list whole when none of its rows reads.
        if rows.is_empty() || !menu.is_empty() {
            return Some(menu);
        }
    }
    let changes: Vec<_> =
        rows_in(&text, CHANGES.name, FileMenuChange::check)?.into_iter().flatten().collect();
    Some((crate::config::startmenu_with(&changes).iter()).map(from_file).collect())
}

/// `tables` as the rows of `key`, None for one Start cannot build. Through their text: toml_edit
/// is built without serde.
fn read_rows<T: DeserializeOwned>(
    key: &Key,
    tables: &[Table],
    check: fn(&T) -> Result<(), String>,
) -> Vec<Option<T>> {
    let mut doc = DocumentMut::new();
    set_tables(&mut doc, key, tables.to_vec());
    rows_in(&doc.to_string(), key.name, check).unwrap_or_default()
}

fn read_list(tables: &[Table]) -> Vec<Option<Entry>> {
    (read_rows(&STARTMENU, tables, FileMenuEntry::check).iter())
        .map(|r| r.as_ref().map(from_file))
        .collect()
}

pub fn tables(item: &Item) -> Option<Vec<&dyn TableLike>> {
    if let Some(a) = item.as_array_of_tables() {
        return Some(a.iter().map(|t| t as &dyn TableLike).collect());
    }
    Some(
        item.as_array()?
            .iter()
            .filter_map(|v| v.as_inline_table().map(|t| t as &dyn TableLike))
            .collect(),
    )
}

fn table(e: &Entry) -> Table {
    let mut t = Table::new();
    let Entry::Item { label, icon, tip, target, .. } = e else {
        t["separator"] = toml_edit::value(true);
        return t;
    };
    t["label"] = toml_edit::value(label);
    if let Some(icon) = icon {
        t["icon"] = toml_edit::value(icon);
    }
    match target {
        Target::Command(c) => t["command"] = toml_edit::value(c),
        Target::Action(a, c) => {
            t["action"] = toml_edit::value(a);
            if let Some(c) = c {
                t["command"] = toml_edit::value(c);
            }
        }
        Target::Special(s, _) => t["submenu"] = toml_edit::value(s),
        // An empty array of tables prints as nothing, so an empty folder
        // is written `items = []`.
        Target::Folder(items) if items.is_empty() => {
            t["items"] = toml_edit::value(toml_edit::Array::new());
        }
        Target::Folder(items) => {
            let mut a = ArrayOfTables::new();
            for e in items {
                a.push(table(e));
            }
            t["items"] = Item::ArrayOfTables(a);
        }
    }
    if let Some(tip) = tip {
        t["tip"] = toml_edit::value(tip);
    }
    t
}

/// Writes `want` into `doc` unless it equals `base`, what the sheet loaded, or `have`, the file. A
/// whole `[[startmenu]]` list goes only when all its rows read and make the default menu.
pub fn write(
    doc: &mut DocumentMut,
    want: &[Entry],
    base: &[Entry],
    have: &[Entry],
) -> Result<(), String> {
    if want == base || want == have {
        return Ok(());
    }
    let whole = crate::get(doc, &STARTMENU).is_some();
    let unread = read_list(&array(doc, &STARTMENU)).contains(&None);
    if unread || whole && plain(want) != plain(&default_menu()) {
        in_blocks(doc, &STARTMENU)?;
        let old = array(doc, &STARTMENU);
        let tables = rewritten(&old, &read_list(&old), want, alike, table);
        if tables.is_empty() {
            // Without the key Start shows the default menu, so an emptied list stays as `[]`.
            let root = doc.as_table_mut();
            root.insert(STARTMENU.name, toml_edit::value(toml_edit::Array::new()));
            if let Some((mut key, first)) = root.key_mut(STARTMENU.name).zip(old.first()) {
                key.leaf_decor_mut().set_prefix(prefix(first.decor()));
            }
            return Ok(());
        }
        set_tables(doc, &STARTMENU, tables);
        return Ok(());
    }
    // A lone `[startmenu_changes]` table goes first, as the one entry it was likely meant to be.
    let lone = crate::get(doc, &CHANGES).and_then(lone_table);
    if lone.is_none() {
        in_blocks(doc, &CHANGES)?;
    }
    // Back to the default menu, a whole list takes the changes it kept from applying with it.
    let made = if whole { Vec::new() } else { changes(want) };
    let old = array(doc, &CHANGES);
    let read = read_rows(&CHANGES, &old, FileMenuChange::check);
    // A change that does not read or that names a row this build lacks stays, after the rest.
    let known = |c: &&FileMenuChange| c.default.as_deref().is_none_or(is_default_row);
    let free: Vec<Option<&FileMenuChange>> =
        read.iter().map(|c| c.as_ref().filter(known)).collect();
    let idle: Vec<usize> = (0..old.len()).filter(|&i| free[i].is_none()).collect();
    let made_from =
        paired(&free, &read_rows(&CHANGES, &made, FileMenuChange::check), 3, |pass, o, n| {
            o.zip(n.as_ref()).is_some_and(|(o, n)| same_change(pass, o, n))
        });
    let from: Vec<Option<usize>> = (lone.iter().map(|_| None))
        .chain(made_from.iter().copied())
        .chain(idle.iter().copied().map(Some))
        .collect();
    let mut tables: Vec<Table> = (lone.into_iter())
        .chain(made.into_iter().zip(&made_from).map(|(n, f)| match f {
            Some(j) => merged(&old[*j], n),
            None => n,
        }))
        .chain(idle.iter().map(|&i| old[i].clone()))
        .collect();
    keep_head(&old, &from, &mut tables);
    remove(doc, &STARTMENU);
    set_tables(doc, &CHANGES, tables);
    Ok(())
}

/// Writes `want` as the `[[key]]` tables, `same` as [`paired`] takes it. Err as [`check_list`].
pub fn write_list<T: PartialEq>(
    doc: &mut DocumentMut,
    key: &Key,
    want: &[T],
    read: impl Fn(&dyn TableLike) -> Option<T>,
    same: impl Fn(usize, &T, &T) -> bool,
    table: impl Fn(&T) -> Table,
) -> Result<(), String> {
    in_blocks(doc, key)?;
    let old = array(doc, key);
    let was: Vec<Option<T>> = old.iter().map(|t| read(t)).collect();
    set_tables(doc, key, rewritten(&old, &was, want, same, table));
    Ok(())
}

/// Adds `table` to the end of the list `key`, in place of what is no list of tables.
pub fn push(doc: &mut DocumentMut, key: &Key, table: Table) {
    let mut tables = array(doc, key);
    tables.push(table);
    set_tables(doc, key, tables);
}

/// Takes the entries that `gone` picks, by place and table, out of the `[[key]]` list. The comments
/// above each and above its keys go on to what follows, as [`remove`]'s do.
pub fn remove_entries(doc: &mut DocumentMut, key: &Key, gone: impl Fn(usize, &Table) -> bool) {
    let list = doc.get(key.name).and_then(Item::as_array_of_tables);
    let picked = list.into_iter().flatten().enumerate().filter(|(i, t)| gone(*i, t));
    let at: Vec<usize> = picked.map(|(i, _)| i).collect();
    for i in at.into_iter().rev() {
        let list = doc.get_mut(key.name).and_then(Item::as_array_of_tables_mut);
        let list = list.expect("the entries picked are its");
        let t = list.get_mut(i).expect("picked above, and those after it went first");
        let within = t.iter().filter_map(|(k, _)| t.key(k));
        let within: String = within.map(|k| comments(raw(k.leaf_decor().prefix()))).collect();
        let said = prefix(t.decor()) + &within;
        t.decor_mut().set_prefix(&said);
        if list.len() == 1 {
            return remove(doc, key);
        }
        list.remove(i);
        match list.get_mut(i) {
            _ if !said.contains('#') => {}
            Some(next) => crate::prepend(next.decor_mut(), &said),
            None => crate::carry_past_table(doc, key.name, &said),
        }
    }
}

fn array(doc: &DocumentMut, key: &Key) -> Vec<Table> {
    crate::get(doc, key).map_or_else(Vec::new, blocks)
}

/// The tables of a list, none of what is no list. An inline entry's comments go above its header,
/// the one that ends its line beside it, and those below the last entry above the last.
fn blocks(list: &Item) -> Vec<Table> {
    if let Some(a) = list.as_array_of_tables() {
        return a.iter().cloned().collect();
    }
    let Some(a) = list.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut above = comments(raw(a.get(0).and_then(|v| v.decor().prefix())));
    for (i, v) in a.iter().enumerate() {
        let Some(mut t) = lone_table(&Item::Value(v.clone())) else {
            return Vec::new();
        };
        let next = a.get(i + 1);
        let after = next.map_or(Some(a.trailing()), |n| n.decor().prefix());
        let after = [raw(v.decor().suffix()), raw(after)].concat();
        let (beside, below) = after.split_once('\n').unwrap_or((&after, ""));
        above += &prefix(t.decor());
        let mut below = comments(below);
        if next.is_none() {
            above += &std::mem::take(&mut below);
        }
        if !above.is_empty() {
            let gap = if i == 0 { "" } else { "\n" };
            t.decor_mut().set_prefix(format!("{gap}{above}"));
        }
        if beside.contains('#') {
            t.decor_mut().set_suffix(format!(" {}", beside.trim()));
        }
        above = below;
        out.push(t);
    }
    out
}

fn raw(text: Option<&RawString>) -> &str {
    text.and_then(RawString::as_str).unwrap_or_default()
}

fn prefix(d: &Decor) -> String {
    raw(d.prefix()).to_string()
}

/// The comments in the space between two values, a line each.
fn comments(space: &str) -> String {
    let lines = space.lines().map(str::trim).filter(|l| l.starts_with('#'));
    lines.flat_map(|l| [l, "\n"]).collect()
}

/// For each of `want`, the index of the item in `old` it takes the place of: the one at the same
/// place, else the first not taken, that `same` matches in the lowest of `passes` passes.
pub fn paired<O, W>(
    old: &[O],
    want: &[W],
    passes: usize,
    same: impl Fn(usize, &O, &W) -> bool,
) -> Vec<Option<usize>> {
    let mut from: Vec<Option<usize>> = vec![None; want.len()];
    let mut used = vec![false; old.len()];
    for pass in 0..passes {
        for (i, (w, f)) in want.iter().zip(&mut from).enumerate().filter(|(_, (_, f))| f.is_none())
        {
            let mut near = (i..old.len()).take(1).chain(0..old.len());
            *f = near.find(|&j| !used[j] && same(pass, &old[j], w));
            if let Some(j) = *f {
                used[j] = true;
            }
        }
    }
    from
}

/// Whether `r` is `w`'s row in `pass`: 0 reads as it, 1 has its label, 2 its command, action or
/// submenu, or as a folder one of its rows.
fn alike(pass: usize, r: &Entry, w: &Entry) -> bool {
    let shared = |r: &[Entry], w: &[Entry]| r.iter().any(|e| e.label().is_some() && w.contains(e));
    match (pass, r, w) {
        (0, ..) => r == w,
        (1, ..) => r.label().is_some() && r.label() == w.label(),
        (_, Entry::Item { target: r, .. }, Entry::Item { target: w, .. }) => match (r, w) {
            (Target::Folder(r), Target::Folder(w)) => r == w || shared(r, w),
            _ => r == w,
        },
        _ => false,
    }
}

/// Whether `old` is the change `new` rewrites in `pass`: one to the same default row, or a row of
/// the user's own in the same folder that is [`alike`].
fn same_change(pass: usize, old: &FileMenuChange, new: &FileMenuChange) -> bool {
    match (&old.default, &new.default) {
        (Some(a), Some(b)) => a == b,
        (None, None) => {
            old.folder == new.folder
                && alike(pass, &from_file(&old.entry()), &from_file(&new.entry()))
        }
        _ => false,
    }
}

/// `want` over the file's tables `old`, which read as `read`, so their comments stay. One that
/// does not read (None) stays behind the one it followed.
fn rewritten<T: PartialEq>(
    old: &[Table],
    read: &[Option<T>],
    want: &[T],
    same: impl Fn(usize, &T, &T) -> bool,
    table: impl Fn(&T) -> Table,
) -> Vec<Table> {
    let mut from = paired(read, want, 3, |pass, r, w| r.as_ref().is_some_and(|r| same(pass, r, w)));
    let mut out: Vec<Table> = (want.iter().zip(&from))
        .map(|(w, f)| match f {
            Some(j) if read[*j].as_ref() == Some(w) => unplaced(&old[*j]),
            Some(j) => merged(&old[*j], table(w)),
            None => table(w),
        })
        .collect();
    for j in (0..old.len()).filter(|&j| read[j].is_none()) {
        let followed = (0..j).rev().find_map(|k| from.iter().position(|f| *f == Some(k)));
        let at = followed.map_or(0, |i| i + 1);
        from.insert(at, Some(j));
        out.insert(at, unplaced(&old[j]));
    }
    keep_head(old, &from, &mut out);
    out
}

/// `t` without its place in the file, by which toml_edit would print it before the tables that
/// now come first.
fn unplaced(t: &Table) -> Table {
    let mut t = t.clone();
    t.set_position(None);
    for (_, item) in t.iter_mut() {
        if let Item::ArrayOfTables(kids) = item {
            kids.iter_mut().for_each(|k| *k = unplaced(k));
        }
    }
    t
}

/// Keeps the comment above `old`'s first table on top of `out` (`from` names each one's table in
/// `old`). That table, written lower down, takes the spacing the new first one had, and keeps what
/// follows its comment's last blank line when a comment comes before it too.
fn keep_head(old: &[Table], from: &[Option<usize>], out: &mut [Table]) {
    let first = from.iter().position(|&f| f == Some(0));
    let Some(o) = old.first().filter(|_| !out.is_empty() && first != Some(0)) else {
        return;
    };
    let own = out[0].decor().prefix().map(|_| prefix(out[0].decor()));
    let mut head = prefix(o.decor());
    if let Some(k) = first {
        let lines: Vec<&str> = head.split_inclusive('\n').collect();
        let blank = lines.iter().rposition(|l| l.trim().is_empty());
        let (above, mine) = lines.split_at(blank.map_or(0, |b| b + 1));
        let comment = |ls: &[&str]| ls.iter().any(|l| l.trim_start().starts_with('#'));
        let mine = match comment(above) && comment(mine) {
            true => mine.concat(),
            false => String::new(),
        };
        head.truncate(head.len() - mine.len());
        let d = out[k].decor_mut();
        match (&own, mine.is_empty()) {
            (Some(own), _) => d.set_prefix(
                (own.split_inclusive('\n'))
                    .filter(|l| !l.trim_start().starts_with('#'))
                    .collect::<String>()
                    + &mine,
            ),
            (None, false) => d.set_prefix("\n".to_string() + &mine),
            (None, true) => {
                let suffix = d.suffix().cloned();
                d.clear();
                if let Some(s) = suffix {
                    d.set_suffix(s);
                }
            }
        }
    }
    let own = own.unwrap_or_default();
    if own.contains('#') {
        head += &own;
    }
    out[0].decor_mut().set_prefix(head);
}

/// `new` over `old`, the table it replaces: keys `new` lacks go, a changed value keeps the comment
/// beside it, added keys follow the rest, and a folder's items are [`rewritten`].
fn merged(old: &Table, new: Table) -> Table {
    let mut t = unplaced(old);
    t.retain(|k, _| new.contains_key(k));
    for (k, v) in new {
        match (t.get_mut(&k), v) {
            (Some(Item::Value(o)), Item::Value(mut n)) => {
                let bare = |v: &Value| {
                    let mut v = v.clone();
                    v.decor_mut().clear();
                    if let Value::Array(a) = &mut v {
                        a.fmt();
                    }
                    v.to_string()
                };
                if bare(o) != bare(&n) {
                    *n.decor_mut() = o.decor().clone();
                    *o = n;
                }
            }
            (Some(o), n @ Item::ArrayOfTables(_)) => {
                let kids = blocks(o);
                let (was, items) = (read_list(&kids), read_list(&blocks(&n)));
                if was != items {
                    let items: Vec<Entry> = items.into_iter().flatten().collect();
                    put_tables(&mut t, &k, rewritten(&kids, &was, &items, alike, table));
                }
            }
            (Some(slot), v) => *slot = v,
            (None, v) => {
                t.insert(&k, v);
            }
        }
    }
    t
}

/// Err, worded for a box, when `key` holds anything but a list of tables, block or inline.
pub(crate) fn check_list(doc: &DocumentMut, key: &Key) -> Result<(), String> {
    match doc.get(key.name) {
        None | Some(Item::ArrayOfTables(_)) => Ok(()),
        Some(Item::Value(Value::Array(a))) if a.iter().all(Value::is_inline_table) => Ok(()),
        Some(_) => Err(tr!("config-not-a-list", key = key.name)),
    }
}

/// Rewrites an inline `key = [{...}]` as `[[key]]` tables; an empty one stays. Err as
/// [`check_list`], the file left as it is.
pub fn in_blocks(doc: &mut DocumentMut, key: &Key) -> Result<(), String> {
    check_list(doc, key)?;
    if doc.get(key.name).is_some_and(|l| l.as_array().is_some_and(|a| !a.is_empty())) {
        let tables = array(doc, key);
        set_tables(doc, key, tables);
    }
    Ok(())
}

/// `item`, a `[startmenu_changes]` or inline table, as an entry of a list. The comments inside an
/// inline one, which `into_table` drops, go above it.
fn lone_table(item: &Item) -> Option<Table> {
    let mut t = match item {
        Item::Table(t) => t.clone(),
        Item::Value(Value::InlineTable(t)) => {
            let around = |(path, v): (Vec<&toml_edit::Key>, &Value)| {
                let above = path.last().and_then(|k| k.leaf_decor().prefix());
                comments(raw(above)) + &comments(raw(v.decor().suffix()))
            };
            let mut said: String = t.get_values().into_iter().map(around).collect();
            said += &comments(raw(Some(t.trailing())));
            let mut t = t.clone().into_table();
            if !said.is_empty() {
                t.decor_mut().set_prefix(said);
            }
            t
        }
        _ => return None,
    };
    t.set_implicit(false);
    t.set_dotted(false);
    t.set_position(None);
    Some(t)
}

/// `tables` as the array `key`, taken out when empty.
fn set_tables(doc: &mut DocumentMut, key: &Key, tables: Vec<Table>) {
    if tables.is_empty() {
        remove(doc, key);
    } else {
        put_tables(doc.as_table_mut(), key.name, tables);
    }
}

/// `tables`, one or more, as the array `name` of `root`. Each header prints the comment of its
/// key, so the comments around an inline list, and those in an empty one, head the first.
fn put_tables(root: &mut Table, name: &str, mut tables: Vec<Table>) {
    if let Some((mut k, Item::Value(v))) = root.get_key_value_mut(name) {
        let mut head = prefix(k.leaf_decor()) + &comments(raw(v.decor().suffix()));
        if let Some(a) = v.as_array().filter(|a| a.is_empty()) {
            head += &comments(raw(Some(a.trailing())));
        }
        k.leaf_decor_mut().clear();
        let own = prefix(tables[0].decor());
        // The blank line by which `keep_head` tells the list's comment from the first table's.
        if head.contains('#') && !own.is_empty() {
            head.push('\n');
        }
        head += &own;
        if !head.is_empty() {
            tables[0].decor_mut().set_prefix(head);
        }
    }
    root[name] = Item::ArrayOfTables(tables.into_iter().collect());
}

fn plain(entries: &[Entry]) -> Vec<Entry> {
    entries.iter().map(Entry::plain).collect()
}

/// `want` as `[[startmenu_changes]]` tables against the default menu.
fn changes(want: &[Entry]) -> Vec<Table> {
    let mut out = Vec::new();
    diff("", &default_menu(), want, &mut out);
    // In default order, so a save under another language writes them the same.
    for page in all_pages() {
        let id = page.id().unwrap_or_default();
        if !hides_page(want, id) {
            continue;
        }
        let mut t = Table::new();
        t["default"] = toml_edit::value(id);
        t["hidden"] = toml_edit::value(true);
        out.push(t);
    }
    out
}

/// The changes turning the default folder `folder` holding `defaults` into `want`, as the module
/// header says.
fn diff(folder: &str, defaults: &[Entry], want: &[Entry], out: &mut Vec<Table>) {
    let mut seen = Vec::new();
    let found: Vec<Option<usize>> = (want.iter())
        .map(|w| {
            let i = (defaults.iter()).position(|d| d.id().is_some() && d.id() == w.id())?;
            let fits = match (&defaults[i], w) {
                (Entry::Item { target: d, .. }, Entry::Item { target: t, .. }) => match (d, t) {
                    (Target::Folder(_), Target::Folder(_)) => true,
                    (Target::Special(a, _), Target::Special(b, _)) => a == b,
                    _ => d == t,
                },
                (d, t) => d.label().is_none() && t.label().is_none(),
            };
            (fits && !seen.contains(&i)).then(|| {
                seen.push(i);
                i
            })
        })
        .collect();
    let staying = increasing(&found);
    for (i, d) in defaults.iter().enumerate() {
        if let Some(id) = d.id().filter(|_| !seen.contains(&i)) {
            let mut t = Table::new();
            t["default"] = toml_edit::value(id);
            t["hidden"] = toml_edit::value(true);
            out.push(t);
        }
    }
    let mut anchor = "";
    for ((w, at), stays) in want.iter().zip(&found).zip(staying) {
        let Some(d) = at.map(|i| &defaults[i]) else {
            let mut t = Table::new();
            if !folder.is_empty() {
                t["folder"] = toml_edit::value(folder);
            }
            t["after"] = toml_edit::value(anchor);
            for (k, v) in table(w).iter() {
                t.insert(k, v.clone());
            }
            out.push(t);
            continue;
        };
        let id = d.id().unwrap_or_default();
        let mut t = Table::new();
        t["default"] = toml_edit::value(id);
        if let (
            Entry::Item { label, icon, tip, .. },
            Entry::Item { label: l, icon: i, tip: p, .. },
        ) = (d, w)
        {
            if l != label {
                t["label"] = toml_edit::value(l);
            }
            for (key, mine, theirs) in [("icon", i, icon), ("tip", p, tip)] {
                if let Some(v) = mine.as_ref().filter(|v| Some(*v) != theirs.as_ref()) {
                    t[key] = toml_edit::value(v);
                }
            }
        }
        if stays {
            anchor = id;
        } else {
            t["after"] = toml_edit::value(anchor);
        }
        if t.len() > 1 {
            out.push(t);
        }
        if let (Some(dk), Some(wk)) = (d.items(), w.items()) {
            diff(id, dk, wk, out);
        }
    }
}

/// Which of `found`'s default rows stay put: the longest run of them in increasing order.
fn increasing(found: &[Option<usize>]) -> Vec<bool> {
    let n = found.len();
    let mut len = vec![0usize; n];
    let mut prev = vec![None; n];
    for j in 0..n {
        let Some(v) = found[j] else { continue };
        len[j] = 1;
        for i in 0..j {
            if found[i].is_some_and(|u| u < v) && len[i] + 1 > len[j] {
                len[j] = len[i] + 1;
                prev[j] = Some(i);
            }
        }
    }
    let mut out = vec![false; n];
    let mut at = (0..n).filter(|&j| len[j] > 0).max_by_key(|&j| len[j]);
    while let Some(j) = at {
        out[j] = true;
        at = prev[j];
    }
    out
}

/// A row's place in the menu, folder by folder, each step with the label the open menu showed
/// there: an edit made on a menu the file has since moved under finds no row and is dropped.
pub type RowPath = Vec<(usize, String)>;

/// One change made on a row of the open Start menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowEdit {
    Rename {
        at: RowPath,
        to: String,
    },
    Delete {
        at: RowPath,
    },
    /// The row `from` goes into the folder `into` (the menu itself when empty) before its row
    /// `slot`, both counted as the menu stood before the move.
    Move {
        from: RowPath,
        into: RowPath,
        slot: usize,
    },
    /// The filled folder at `folder` leaves out its fixed row with the default id `row`.
    Hide {
        folder: RowPath,
        row: String,
    },
}

/// The indices of `path` when every step's row carries the label the menu showed.
fn resolve(entries: &[Entry], path: &RowPath) -> Option<Vec<usize>> {
    let at: Vec<usize> = path.iter().map(|(i, _)| *i).collect();
    for n in 1..=at.len() {
        if get(entries, &at[..n])?.label() != Some(path[n - 1].1.as_str()) {
            return None;
        }
    }
    Some(at)
}

impl RowEdit {
    /// Makes the edit on `entries`. Err when a path names no row it named on the menu, or a
    /// folder would move into itself.
    pub fn apply(&self, entries: &mut Vec<Entry>) -> Result<(), String> {
        let gone = || tr!("start-edit-gone");
        match self {
            RowEdit::Rename { at, to } => {
                let at = resolve(entries, at).ok_or_else(gone)?;
                rename(entries, &at, to).then_some(()).ok_or_else(gone)
            }
            RowEdit::Delete { at } => {
                let at = resolve(entries, at).ok_or_else(gone)?;
                take(entries, &at).map(drop).ok_or_else(gone)
            }
            RowEdit::Move { from, into, slot } => {
                let from = resolve(entries, from).ok_or_else(gone)?;
                let mut into = match into.is_empty() {
                    true => Vec::new(),
                    false => resolve(entries, into).ok_or_else(gone)?,
                };
                if into.starts_with(&from) {
                    return Err(tr!("start-edit-into-itself"));
                }
                let (&i, parent) = from.split_last().ok_or_else(gone)?;
                let mut slot = *slot;
                // Taking the row out shifts the rows after it in its folder up by one.
                if into.as_slice() == parent && slot > i {
                    slot -= 1;
                } else if into.len() > parent.len()
                    && into.starts_with(parent)
                    && into[parent.len()] > i
                {
                    into[parent.len()] -= 1;
                }
                let e = take(entries, &from).ok_or_else(gone)?;
                into.push(slot);
                put(entries, &into, e).ok_or_else(gone)
            }
            RowEdit::Hide { folder, row } => {
                let at = resolve(entries, folder).ok_or_else(gone)?;
                let (&i, parent) = at.split_last().ok_or_else(gone)?;
                let e = level(entries, parent).and_then(|v| v.get_mut(i));
                let shown = (e.and_then(|e| e.fixed()))
                    .is_some_and(|v| v.iter().any(|f| f.id() == Some(row.as_str())));
                (shown && show_page(entries, row, false)).then_some(()).ok_or_else(gone)
            }
        }
    }
}

/// `text` with `edit` made to its Start menu. Err when `text` is no TOML, the edit does not apply,
/// or [`write`] refuses.
pub fn edit_text(text: &str, edit: &RowEdit) -> Result<String, String> {
    let mut doc = crate::parse(text)?;
    let have = read(&doc).unwrap_or_else(default_menu);
    let mut want = have.clone();
    edit.apply(&mut want)?;
    write(&mut doc, &want, &have, &have)?;
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::icontheme::RUN_ICON;

    fn load(text: &str) -> Vec<Entry> {
        read(&text.parse().unwrap()).unwrap_or_else(default_menu)
    }

    /// `menu` written into a file that lists the whole menu.
    fn whole(menu: &[Entry]) -> String {
        let mut doc: DocumentMut = "[[startmenu]]\nlabel = \"x\"\n".parse().unwrap();
        write(&mut doc, menu, &[], &[]).unwrap();
        doc.to_string()
    }

    fn saved(text: &str, want: &[Entry]) -> String {
        let mut doc: DocumentMut = text.parse().unwrap();
        let have = load(text);
        write(&mut doc, want, &have, &have).unwrap();
        doc.to_string()
    }

    fn tree(entries: &[Entry]) -> String {
        (entries.iter())
            .map(|e| match e.items() {
                Some(items) => format!("{}{{{}}}", e.label().unwrap_or("-"), tree(items)),
                None => e.label().unwrap_or("-").to_string(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn step(i: usize, label: &str) -> (usize, String) {
        (i, label.to_string())
    }

    #[test]
    fn row_edits_rename_delete_and_move_rows_within_and_across_folders() {
        let text = "\
[[startmenu]]
label = \"A\"
command = \"a\"

[[startmenu]]
label = \"F\"

[[startmenu.items]]
label = \"x\"
command = \"x\"

[[startmenu.items]]
label = \"y\"
command = \"y\"

[[startmenu]]
label = \"B\"
command = \"b\"
";
        let after = |edit: RowEdit| tree(&load(&edit_text(text, &edit).unwrap()));
        let to = "Z".to_string();
        let at = vec![step(0, "A")];
        assert_eq!(after(RowEdit::Rename { at, to }), "Z F{x y} B");
        let at = vec![step(2, "B")];
        assert_eq!(after(RowEdit::Delete { at }), "A F{x y}");
        let (from, into) = (vec![step(1, "F"), step(1, "y")], vec![]);
        assert_eq!(after(RowEdit::Move { from, into, slot: 0 }), "y A F{x} B");
        let (from, into) = (vec![step(0, "A")], vec![step(1, "F")]);
        assert_eq!(after(RowEdit::Move { from, into, slot: 2 }), "F{x y A} B");
        let (from, into) = (vec![step(0, "A")], vec![]);
        assert_eq!(after(RowEdit::Move { from, into, slot: 3 }), "F{x y} B A");
    }

    #[test]
    fn an_old_whole_menus_run_row_reads_as_the_run_boxs_picture() {
        let text = "\
[[startmenu]]
label = \"&Run...\"
icon = \"system-run\"
action = \"run\"

[[startmenu]]
label = \"Tool\"
icon = \"system-run\"
command = \"tool\"
";
        let icons: Vec<_> = load(text).iter().map(|e| e.icon().map(str::to_string)).collect();
        assert_eq!(icons, [Some(RUN_ICON.to_string()), Some("system-run".to_string())]);
    }

    #[test]
    fn a_row_edit_the_file_moved_under_or_a_folder_into_itself_is_refused() {
        let text = "[[startmenu]]\nlabel = \"F\"\nitems = []\n";
        let at = vec![step(0, "Gone")];
        assert!(edit_text(text, &RowEdit::Delete { at }).is_err());
        let (from, into) = (vec![step(0, "F")], vec![step(0, "F")]);
        assert!(edit_text(text, &RowEdit::Move { from, into, slot: 0 }).is_err());
    }

    #[test]
    fn the_first_row_edit_of_the_default_menu_saves_only_its_change() {
        let m = default_menu();
        let label = m[0].label().unwrap().to_string();
        let at = vec![(0, label)];
        let saved = edit_text("", &RowEdit::Rename { at, to: "Mine".into() }).unwrap();
        assert!(saved.contains("[[startmenu_changes]]"), "{saved}");
        assert!(!saved.contains("[[startmenu]]"), "{saved}");
        let mut want = m;
        rename(&mut want, &[0], "Mine");
        assert_eq!(load(&saved), want);
    }

    #[test]
    fn a_row_edit_the_file_cannot_take_is_an_error() {
        let label = default_menu()[0].label().unwrap().to_string();
        let edit = RowEdit::Rename { at: vec![(0, label)], to: "Mine".into() };
        assert!(edit_text("startmenu_changes = 3\n", &edit).is_err());
    }

    fn page_ids(e: &Entry) -> Vec<&str> {
        (e.fixed().into_iter().flatten()).filter_map(Entry::id).collect()
    }

    const CONTROL_PANEL: [usize; 2] = [2, 0];

    #[test]
    fn control_panels_page_rows_hide_as_changes_and_show_again() {
        let mut m = default_menu();
        let rows = fixed_rows(get(&m, &CONTROL_PANEL).unwrap());
        assert_eq!(rows.len(), 8);
        assert!(rows.iter().all(|(_, on)| *on));
        assert_eq!(rows[0].0.label(), Some("Appearance"), "sorted by name");
        assert_eq!(rows[3].0.label(), Some("Fonts and Icons"));
        assert!(show_page(&mut m, "control-panel-mouse", false));
        assert!(!show_page(&mut m, "control-panel-mouse", false), "already hidden");
        assert!(!show_page(&mut m, "nothing", false));
        let text = saved("", &m);
        assert_eq!(
            text,
            "[[startmenu_changes]]\ndefault = \"control-panel-mouse\"\nhidden = true\n"
        );
        let mut back = load(&text);
        assert_eq!(back, m);
        let cp = get(&back, &CONTROL_PANEL).unwrap();
        assert!(!page_ids(cp).contains(&"control-panel-mouse"));
        let mouse = fixed_rows(cp).into_iter().find(|(f, _)| f.id() == Some("control-panel-mouse"));
        assert_eq!(
            mouse.map(|(f, on)| (f.label().map(str::to_string), on)),
            Some((Some("Mouse".into()), false))
        );

        assert!(show_page(&mut back, "control-panel-mouse", true));
        assert_eq!(back, default_menu(), "back in its place");
        assert_eq!(saved(&text, &back), "");
    }

    #[test]
    fn a_file_without_page_changes_shows_every_page_and_a_whole_lists_rows_hide_no_page() {
        let text = "[[startmenu_changes]]\ndefault = \"help\"\nhidden = true\n";
        let m = load(text);
        let cp = get(&m, &CONTROL_PANEL).unwrap();
        assert_eq!(page_ids(cp).len(), 8);
        assert_eq!(saved(text, &m), text);

        let text = "[[startmenu]]\nlabel = \"&Control Panel\"\nsubmenu = \"settings\"\n";
        let m = load(text);
        assert_eq!(m[0].fixed(), None);
        assert!(fixed_rows(&m[0]).is_empty());
    }

    #[test]
    fn hide_leaves_out_a_page_of_a_control_panel_built_from_changes_only() {
        let folder = vec![step(2, "&Settings"), step(0, "&Control Panel")];
        let hide = |text: &str, folder: &RowPath| {
            let row = "control-panel-display".to_string();
            let folder = folder.clone();
            edit_text(text, &RowEdit::Hide { folder, row })
        };
        let text = hide("", &folder).unwrap();
        assert_eq!(
            text,
            "[[startmenu_changes]]\ndefault = \"control-panel-display\"\nhidden = true\n"
        );
        assert!(hide(&text, &folder).is_err(), "already hidden");
        let whole = "[[startmenu]]\nlabel = \"&Control Panel\"\nsubmenu = \"settings\"\n";
        assert!(hide(whole, &vec![step(0, "&Control Panel")]).is_err());
    }

    #[test]
    fn control_panel_moved_to_another_folder_keeps_its_hidden_pages() {
        let text = "[[startmenu_changes]]\ndefault = \"control-panel-mouse\"\nhidden = true\n";
        let from = vec![step(2, "&Settings"), step(0, "&Control Panel")];
        let moved = RowEdit::Move { from, into: vec![], slot: 0 };
        let out = edit_text(text, &moved).unwrap();
        assert_eq!(count(&out, "default = \"control-panel-mouse\""), 1, "{out}");
        let m = load(&out);
        assert_eq!(m[0].label(), Some("&Control Panel"));
        assert_eq!(m[0].id(), None, "a row of the user's own now");
        assert_eq!(page_ids(&m[0]).len(), 7);
        assert!(!page_ids(&m[0]).contains(&"control-panel-mouse"));

        let hide = RowEdit::Hide {
            folder: vec![step(0, "&Control Panel")],
            row: "control-panel-display".into(),
        };
        let out = edit_text(&out, &hide).unwrap();
        let mut m = load(&out);
        assert_eq!(page_ids(&m[0]).len(), 6);
        assert!(show_page(&mut m, "control-panel-mouse", true));
        let out = saved(&out, &m);
        assert_eq!(count(&out, "control-panel-mouse"), 0, "{out}");
        assert_eq!(load(&out), m);
    }

    fn ids(entries: &[Entry], out: &mut Vec<String>) {
        for e in entries {
            out.extend(e.id().map(str::to_string));
            ids(e.items().map_or(&[][..], Vec::as_slice), out);
        }
    }

    #[test]
    fn the_default_menu_is_the_example_files() {
        let example = include_str!("../../../config.example.toml");
        let block: String = (example.lines())
            .skip_while(|l| !l.starts_with("#[[startmenu]]"))
            .take_while(|l| l.starts_with('#'))
            .map(|l| format!("{}\n", &l[1..]))
            .collect();
        let doc: DocumentMut = block.parse().unwrap();
        assert_eq!(read(&doc), Some(plain(&default_menu())));
        let named: Vec<&str> = (block.lines())
            .filter(|l| l.starts_with("[["))
            .filter_map(|l| l.split("# ").nth(1))
            .collect();
        let mut want = Vec::new();
        ids(&default_menu(), &mut want);
        assert_eq!(named, want, "each header names its row's id");
    }

    #[test]
    fn every_kind_of_row_reads_and_writes_back() {
        let text = "\
[[startmenu]]
label = \"&Go\"
action = \"run\"

[[startmenu]]
separator = true

[[startmenu]]
label = \"Box\"
icon = \"folder\"

[[startmenu.items]]
label = \"Edit\"
command = \"gedit\"
tip = \"Edits text\"

[[startmenu.items]]
label = \"Apps\"
submenu = \"programs\"

[[startmenu]]
label = \"Spawned\"
action = \"spawn\"
command = \"foot\"
";
        let menu = load(text);
        assert_eq!(
            menu,
            vec![
                Entry::item("&Go", "", Target::Action("run".into(), None)),
                Entry::Separator { id: None },
                Entry::item(
                    "Box",
                    "folder",
                    Target::Folder(vec![
                        Entry::Item {
                            id: None,
                            label: "Edit".into(),
                            icon: None,
                            tip: Some("Edits text".into()),
                            target: Target::Command("gedit".into()),
                        },
                        Entry::item("Apps", "", Target::Special("programs".into(), None)),
                    ])
                ),
                Entry::item("Spawned", "", Target::Action("spawn".into(), Some("foot".into()))),
            ]
        );
        assert_eq!(whole(&menu), text);
    }

    #[test]
    fn a_programs_ampersand_is_kept_as_text() {
        let e = Entry::program("Software & Updates", "", "x".into());
        assert_eq!(e.label(), Some("Software && Updates"));
    }

    #[test]
    fn an_empty_folder_is_written_with_an_empty_items_list() {
        let menu = vec![
            Entry::item("New Folder", "", Target::Folder(Vec::new())),
            Entry::item(
                "Box",
                "",
                Target::Folder(vec![Entry::item("Inner", "", Target::Folder(Vec::new()))]),
            ),
        ];
        let text = whole(&menu);
        assert_eq!(
            text,
            "\
[[startmenu]]
label = \"New Folder\"
items = []

[[startmenu]]
label = \"Box\"

[[startmenu.items]]
label = \"Inner\"
items = []
"
        );
        assert_eq!(load(&text), menu);
        assert_eq!(load(&text.replacen("items = []\n", "", 1)), menu, "no items key");
    }

    #[test]
    fn a_renamed_folder_keeps_its_comments_and_the_form_of_its_list() {
        let head = "[[startmenu]]\nlabel = \"A\"\ncommand = \"a\"\n\n# mine\n[[startmenu]]\n\
                    label = \"Tools\" # often\n";
        let blocks = "# the first\n[[startmenu.items]]\nlabel = \"X\"\ncommand = \"x\" # one\n\n\
                      [[startmenu.items]]\nlabel = \"Y\"\ncommand = \"y\"\n";
        let inline = "items = [{ label = \"X\", command = \"x\" }, { label = \"Y\", command = \"y\" }]  # by hand\n";
        let empty = "items = [\n  # { label = \"X\", command = \"x\" },\n]\n";
        for items in [blocks, inline, empty] {
            let text = format!("{head}{items}");
            let mut menu = load(&text);
            rename(&mut menu, &[1], "My Tools");
            let now = saved(&text, &menu);
            assert_eq!(now, text.replace("Tools", "My Tools"));
            assert_eq!(saved(&now, &load(&text)), text, "and back");
        }
        let text = format!("{head}{blocks}");
        let mut menu = load(&text);
        rename(&mut menu, &[1, 1], "Z");
        rename(&mut menu, &[1], "My Tools");
        assert_eq!(
            saved(&text, &menu),
            text.replace("Tools", "My Tools").replace("\"Y\"", "\"Z\"")
        );

        let folder = |c: &str, label: &str| {
            format!("# {c}\n[[startmenu]]\nlabel = \"{label}\"\nitems = []\n")
        };
        let text = [folder("one", "New Folder"), folder("two", "New Folder")].join("\n");
        let mut menu = load(&text);
        rename(&mut menu, &[0], "Games");
        assert_eq!(saved(&text, &menu), text.replacen("New Folder", "Games", 1), "each its own");
    }

    #[test]
    fn a_rewrite_keeps_the_comment_above_the_block_and_the_keys_around_it() {
        let text = "\
terminal = \"foot\"

# The Start menu, top to bottom.
[[startmenu]]
label = \"A\"
command = \"a\"   # runs a

[[startmenu]]
label = \"B\"
command = \"b\"

[fonts]
size_px = 12
";
        let mut menu = load(text);
        shift(&mut menu, &[1], -1).unwrap();
        assert_eq!(
            saved(text, &menu),
            "\
terminal = \"foot\"

# The Start menu, top to bottom.
[[startmenu]]
label = \"B\"
command = \"b\"

[[startmenu]]
label = \"A\"
command = \"a\"   # runs a

[fonts]
size_px = 12
"
        );
    }

    #[test]
    fn a_rewritten_list_keeps_each_rows_comments_and_its_spacing() {
        let text = "\
# Mine
[[startmenu]]
label = \"A\" # first
command = \"a\"

# The games
[[startmenu]]
label = \"Games\"
[[startmenu.items]]
label = \"Mines\"
command = \"mines\" # the classic
[[startmenu.items]]
separator = true # a line
[[startmenu.items]]
label = \"Cards\"
command = \"cards\"

[[startmenu]]
label = \"Tools\"
# By hand
items = [
  { label = \"X\", command = \"x\" }, # one
  # Two
  { label = \"Y\", command = \"y\" },
]
";
        let mut menu = load(text);
        rename(&mut menu, &[2, 0], "Z");
        shift(&mut menu, &[1], -1).unwrap();
        rename(&mut menu, &[0, 2], "Solitaire");
        shift(&mut menu, &[0, 2], -2).unwrap();
        rename(&mut menu, &[1], "B");
        assert_eq!(
            saved(text, &menu),
            "\
# Mine

# The games
[[startmenu]]
label = \"Games\"
[[startmenu.items]]
label = \"Solitaire\"
command = \"cards\"
[[startmenu.items]]
label = \"Mines\"
command = \"mines\" # the classic
[[startmenu.items]]
separator = true # a line

[[startmenu]]
label = \"B\" # first
command = \"a\"

[[startmenu]]
label = \"Tools\"
# By hand
[[startmenu.items]] # one
label = \"Z\"
command = \"x\"

# Two
[[startmenu.items]]
label = \"Y\"
command = \"y\"
"
        );
    }

    #[test]
    fn the_default_menu_is_written_as_no_block_at_all() {
        let text = "[[startmenu]]\nlabel = \"A\"\ncommand = \"a\"\n";
        assert_eq!(saved(text, &default_menu()), "");
        assert_eq!(saved(text, &load(text)), text, "an unchanged menu leaves the file alone");
    }

    #[test]
    fn rows_move_within_their_folder_and_stop_at_its_ends() {
        let mut m = default_menu();
        assert_eq!(shift(&mut m, &[0], -1), None);
        assert_eq!(shift(&mut m, &[8], 1), None);
        assert_eq!(shift(&mut m, &[2, 0], 1), Some(vec![2, 1]));
        assert_eq!(get(&m, &[2, 0]).and_then(Entry::id), Some("settings-separator"));
        assert_eq!(get(&m, &[2, 1]).and_then(Entry::label), Some("&Control Panel"));
        assert_eq!(shift(&mut m, &[0], 1), Some(vec![1]));
        assert_eq!(get(&m, &[0]).and_then(Entry::label), Some("&Documents"));
    }

    #[test]
    fn a_new_row_goes_into_a_picked_folder_or_after_the_picked_row() {
        let m = default_menu();
        assert_eq!(
            insertion(&m, None),
            vec![6],
            "the menu's end, above the separator over Log Off and Turn Off"
        );
        assert_eq!(insertion(&m, Some(&[])), vec![6]);
        let mut bare = m.clone();
        bare.truncate(6);
        assert_eq!(insertion(&bare, None), vec![6], "a menu without them");
        let mut lock = m.clone();
        lock.insert(8, Entry::item("&Lock", "", Target::Action("lock".into(), None)));
        assert_eq!(insertion(&lock, None), vec![6], "a Lock row joins them");
        assert_eq!(insertion(&m, Some(&[2])), vec![2, 5], "into Settings");
        assert_eq!(insertion(&m, Some(&[2, 1])), vec![2, 2], "after the separator");
        assert_eq!(
            insertion(&m, Some(&[0])),
            vec![1],
            "Programs is filled by the compositor, so after it"
        );
    }

    #[test]
    fn a_row_added_after_log_off_stays_above_turn_off() {
        let mut m = default_menu();
        let logoff = (m.iter().position(|e| e.id() == Some("logoff"))).unwrap();
        let at = insertion(&m, Some(&[logoff]));
        put(&mut m, &at, Entry::program("Plans", "", "plans".into())).unwrap();
        let text = saved("", &m);
        assert_eq!(load(&text), m);
        let changes: Vec<_> = rows_in(&text, CHANGES.name, FileMenuChange::check)
            .unwrap()
            .into_iter()
            .flatten()
            .collect();
        let labels: Vec<_> = (crate::config::startmenu_with(&changes).iter())
            .rev()
            .take(3)
            .map(|e| e.label.clone().unwrap_or_default())
            .collect();
        assert_eq!(labels, ["T&urn Off Computer...", "Plans", "&Log Off {user}..."], "{text}");
    }

    #[test]
    fn a_row_added_to_a_whole_list_stays_where_it_was_put() {
        let text = r#"[appearance]
interface = "classic"

[[startmenu]]
label = "&Run..."
action = "run"

[[startmenu]]
label = "&Log Off {user}..."
action = "logoff"

[[startmenu]]
label = "T&urn Off Computer..."
action = "turnoff"

[[outputs]]
name = "Virtual-1"
"#;
        let mut m = load(text);
        let at = insertion(&m, Some(&[1]));
        put(&mut m, &at, Entry::program("Plans", "", "plans".into())).unwrap();
        let saved = saved(text, &m);
        let labels: Vec<_> =
            load(&saved).iter().filter_map(|e| e.label().map(str::to_string)).collect();
        assert_eq!(
            labels,
            ["&Run...", "&Log Off {user}...", "Plans", "T&urn Off Computer..."],
            "{saved}"
        );
    }

    #[test]
    fn take_put_and_rename_work_at_any_depth() {
        let mut m = default_menu();
        let e = take(&mut m, &[3, 1]).unwrap();
        assert_eq!(e.label(), Some("On the &Internet..."));
        put(&mut m, &[0], e).unwrap();
        assert_eq!(m.len(), 10);
        assert_eq!(get(&m, &[4]).and_then(Entry::items).map(Vec::len), Some(1));
        assert!(rename(&mut m, &[4, 0], "&Files"));
        assert_eq!(get(&m, &[4, 0]).and_then(Entry::label), Some("&Files"));
        assert!(!rename(&mut m, &[7], "x"), "a separator has no label");
        assert_eq!(
            put(&mut m, &[1, 0], Entry::Separator { id: None }),
            None,
            "Programs holds no rows"
        );
    }

    #[test]
    fn an_edit_saves_only_its_changes_and_reads_back() {
        let mut m = default_menu();
        take(&mut m, &[4]).unwrap();
        shift(&mut m, &[4], -4).unwrap();
        assert!(rename(&mut m, &[4, 0], "&Files..."));
        put(&mut m, &[3, 4], Entry::program("Scan", "scanner", "simple-scan".into())).unwrap();
        let end = m.len();
        put(&mut m, &[end], Entry::item("New Folder", "", Target::Folder(Vec::new()))).unwrap();
        let text = saved("", &m);
        assert_eq!(
            text,
            r#"[[startmenu_changes]]
default = "help"
hidden = true

[[startmenu_changes]]
default = "run"
after = ""

[[startmenu_changes]]
folder = "settings"
after = "printers"
label = "Scan"
icon = "scanner"
command = "simple-scan"

[[startmenu_changes]]
default = "search-files"
label = "&Files..."

[[startmenu_changes]]
after = "turnoff"
label = "New Folder"
items = []
"#
        );
        assert_eq!(load(&text), m);
        assert_eq!(saved(&text, &m), text, "an unchanged menu leaves the file alone");
        assert_eq!(saved(&text, &default_menu()), "", "the default menu takes the key out");
    }

    /// The paths of every folder of entries in `entries`, default or the user's own.
    fn folders(entries: &[Entry], at: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        for (i, e) in entries.iter().enumerate() {
            if let Some(items) = e.items() {
                at.push(i);
                out.push(at.clone());
                folders(items, at, out);
                at.pop();
            }
        }
    }

    fn default_label(id: Option<&str>) -> Option<String> {
        let mut found = None;
        fn find(entries: &[Entry], id: &str, found: &mut Option<String>) {
            for e in entries {
                if e.id() == Some(id) {
                    *found = e.label().map(str::to_string);
                }
                find(e.items().map_or(&[][..], Vec::as_slice), id, found);
            }
        }
        find(&default_menu(), id?, &mut found);
        found
    }

    fn with_pages(entries: &mut [Entry]) -> Option<&mut Entry> {
        for e in entries {
            if !fixed_rows(e).is_empty() {
                return Some(e);
            }
            if let Some(found) = e.items_mut().and_then(|v| with_pages(v)) {
                return Some(found);
            }
        }
        None
    }

    fn edit(m: &mut Vec<Entry>, roll: &mut impl FnMut(usize) -> usize) {
        if roll(20) == 0
            && let Some(mut copy) = with_pages(m).cloned()
        {
            if let Entry::Item { id, .. } = &mut copy {
                *id = None;
            }
            let at = roll(m.len() + 1);
            m.insert(at, copy);
            return;
        }
        if roll(6) == 0
            && let Some(e) = with_pages(m)
        {
            let rows = fixed_rows(e);
            let (f, on) = &rows[roll(rows.len())];
            let id = f.id().unwrap().to_string();
            show_page(m, &id, !on);
            return;
        }
        let mut all = vec![vec![]];
        folders(m, &mut Vec::new(), &mut all);
        let folder = all[roll(all.len())].clone();
        let Some(len) = level(m, &folder).map(|v| v.len()) else {
            return;
        };
        let mut at = folder.clone();
        at.push(roll(len + 1));
        match roll(8) {
            0 => drop(take(m, &at)),
            1 => drop(shift(m, &at, if roll(2) == 0 { -1 } else { 2 })),
            2 => {
                let back = get(m, &at).and_then(|e| default_label(e.id()));
                let to = back.filter(|_| roll(2) == 0);
                rename(m, &at, to.as_deref().unwrap_or("Re&named"));
            }
            3 | 4 => drop(put(m, &at, Entry::program("Mine", "", "mine".into()))),
            5 => drop(put(m, &at, Entry::item("New Folder", "", Target::Folder(Vec::new())))),
            6 if roll(4) == 0 => level(m, &folder).unwrap().clear(),
            _ => drop(put(m, &at, Entry::program("Other", "x", "other".into()))),
        }
    }

    #[test]
    fn any_run_of_edits_reads_back_as_it_was_saved() {
        let mut seed = 7u32;
        let mut roll = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % n.max(1)
        };
        for run in 0..300 {
            let mut m = default_menu();
            if run % 10 == 0 {
                shift(&mut m, &[4], 1).unwrap();
                shift(&mut m, &[5], -1).unwrap();
                rename(&mut m, &[2, 0], "&Control Panel");
                assert_eq!(changes(&m).len(), 0, "a run undoing itself writes nothing");
            }
            for _ in 0..12 {
                edit(&mut m, &mut roll);
            }
            let text = saved("", &m);
            assert_eq!(load(&text), m, "{text}");
            let mut again = load(&text);
            for _ in 0..6 {
                edit(&mut again, &mut roll);
            }
            let text2 = saved(&text, &again);
            assert_eq!(load(&text2), again, "saved twice:\n{text}\nthen\n{text2}");
            assert_eq!(saved(&text2, &default_menu()), "", "{text2}");
        }
    }

    /// `text` with a numbered comment beside every value and above every table that has none.
    fn commented(text: &str, n: &mut usize) -> String {
        let mut out = String::new();
        for line in text.lines() {
            *n += 1;
            if line.starts_with("[[") {
                out += &format!("# h{n}\n{line}\n");
            } else if line.contains(" = ") && !line.contains('#') {
                out += &format!("{line} # c{n}\n");
            } else {
                out += &format!("{line}\n");
            }
        }
        out
    }

    fn each_comment_once(text: &str) {
        let mut seen = Vec::new();
        for c in text.lines().filter_map(|l| l.split_once('#')).map(|(_, c)| c) {
            assert!(!seen.contains(&c), "#{c} twice in\n{text}");
            seen.push(c);
        }
    }

    #[test]
    fn any_run_of_edits_on_a_whole_list_reads_back_as_it_was_saved() {
        let mut seed = 11u32;
        let mut roll = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % n.max(1)
        };
        let mut n = 0;
        for _ in 0..100 {
            let mut text = commented(&whole(&plain(&default_menu())[1..]), &mut n);
            for _ in 0..4 {
                let mut again = load(&text);
                for _ in 0..4 {
                    edit(&mut again, &mut roll);
                }
                if roll(6) == 0 {
                    again.clear();
                }
                if plain(&again) == plain(&default_menu()) {
                    break;
                }
                let next = saved(&text, &again);
                assert_eq!(load(&next), again, "saved over:\n{text}\nas\n{next}");
                each_comment_once(&next);
                text = commented(&next, &mut n);
            }
        }
    }

    #[test]
    fn any_run_of_edits_on_changes_keeps_their_comments_and_reads_back() {
        let mut seed = 5u32;
        let mut roll = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % n.max(1)
        };
        let mut n = 0;
        for _ in 0..100 {
            let mut m = default_menu();
            for _ in 0..8 {
                edit(&mut m, &mut roll);
            }
            let mut text = commented(&saved("", &m), &mut n);
            for _ in 0..4 {
                let mut again = load(&text);
                for _ in 0..4 {
                    edit(&mut again, &mut roll);
                }
                let next = saved(&text, &again);
                assert_eq!(load(&next), again, "saved over:\n{text}\nas\n{next}");
                each_comment_once(&next);
                for line in text.lines().filter(|l| l.starts_with("default = ")) {
                    let (id, c) = line.split_once(" #").unwrap();
                    if next.contains(&format!("{id} ")) || next.contains(&format!("{id}\n")) {
                        let kept = next.contains(&format!("#{c}\n"));
                        assert!(kept, "{line} lost its comment:\n{text}\nas\n{next}");
                    }
                }
                text = commented(&next, &mut n);
            }
        }
    }

    #[test]
    fn an_emptied_whole_list_stays_an_empty_menu() {
        let text = "\
terminal = \"foot\"

# My menu
[[startmenu]]
label = \"A\"
command = \"a\"

[fonts]
size_px = 12
";
        let out = saved(text, &[]);
        assert_eq!(
            out,
            "\
terminal = \"foot\"

# My menu
startmenu = []

[fonts]
size_px = 12
"
        );
        assert_eq!(load(&out), Vec::new());
        let back = load(text);
        let again = saved(&out, &back);
        assert!(again.contains("# My menu\n[[startmenu]]\n"), "{again}");
        assert_eq!(load(&again), back);
    }

    #[test]
    fn a_saved_changes_rows_comments_stay_with_it() {
        let mut m = default_menu();
        take(&mut m, &[4]).unwrap();
        rename(&mut m, &[3, 0], "&Files...");
        let end = m.len();
        put(&mut m, &[end], Entry::program("Mine", "", "mine".into())).unwrap();
        let text = saved("", &m)
            .replacen("[[", "# My changes\n[[", 1)
            .replace("\"help\"", "\"help\" # never read")
            .replace("\"&Files...\"", "\"&Files...\" # shorter")
            .replace("\"mine\"", "\"mine\" # my tool")
            .replace(
                "[[startmenu_changes]]\nafter = \"turnoff\"",
                "# mine\n[[startmenu_changes]]\nafter = \"turnoff\"",
            );
        let mut m = load(&text);
        take(&mut m, &[1]).unwrap();
        rename(&mut m, &[2, 0], "&Find...");
        rename(&mut m, &[7], "Mine 2");
        let out = saved(&text, &m);
        assert_eq!(
            out,
            r#"# My changes
[[startmenu_changes]]
default = "documents"
hidden = true

[[startmenu_changes]]
default = "help" # never read
hidden = true

[[startmenu_changes]]
default = "search-files"
label = "&Find..." # shorter

# mine
[[startmenu_changes]]
after = "turnoff"
label = "Mine 2"
command = "mine" # my tool
"#
        );
        assert_eq!(load(&out), m);
    }

    /// The default menu as a file lists it whole.
    fn default_list() -> String {
        let mut doc = DocumentMut::new();
        set_tables(&mut doc, &STARTMENU, default_menu().iter().map(table).collect());
        doc.to_string()
    }

    #[test]
    fn a_whole_list_back_at_the_default_menu_takes_the_changes_it_held_back_too() {
        let list =
            format!("{}\n[[startmenu]]\nlabel = \"Mine\"\ncommand = \"mine\"\n", default_list());
        let bad = "[[startmenu_changes]]\ndefault = \"run\"\ncommand = \"x\"\n";
        let text = format!(
            "[[startmenu_changes]]\ndefault = \"help\"\nhidden = true\n\n\
             [[startmenu_changes]]\ndefault = \"search\"\nhidden = true\n\n\
             [[startmenu_changes]]\ndefault = \"search-files\"\nlabel = \"Files\"\n\n{bad}\n{list}"
        );
        let mut m = load(&text);
        m.pop();
        assert_eq!(
            saved(&text, &m),
            bad,
            "the hidden Help and Search, and the label inside Search, would make Start differ from \
             the page; the change that does not read stays"
        );
    }

    fn without(menu: &[Entry], id: &str) -> Vec<Entry> {
        let mut m = menu.to_vec();
        m.retain(|e| e.id() != Some(id));
        m
    }

    fn count(text: &str, line: &str) -> usize {
        text.lines().filter(|l| *l == line).count()
    }

    #[test]
    fn a_row_start_cannot_build_is_kept_as_the_file_has_it() {
        let refused = [
            "[[startmenu_changes]]\nlabel = \"P\"\nsubmenu = \"programs\"\n\n[[startmenu_changes.items]]\nlabel = \"A\"\ncommand = \"a\"\n",
            "[[startmenu_changes]]\nlabel = \"C\"\ncommand = \"c\"\n\n[[startmenu_changes.items]]\nlabel = \"A\"\ncommand = \"a\"\n",
            "[[startmenu_changes]]\ncommand = \"c\"\n",
            "[[startmenu_changes]]\nlabel = \"B\"\naction = \"bogus\"\n",
        ];
        for bad in refused {
            assert_eq!(load(bad), default_menu(), "{bad}");
            let out = saved(bad, &without(&default_menu(), "help"));
            assert_eq!(
                out,
                format!("[[startmenu_changes]]\ndefault = \"help\"\nhidden = true\n\n{bad}"),
            );
        }
    }

    #[test]
    fn a_whole_lists_row_start_cannot_build_stays_behind_the_row_it_followed() {
        let row = |l: &str| format!("[[startmenu]]\nlabel = \"{l}\"\ncommand = \"c\"\n");
        let bad = [
            "[[startmenu]]\nlable = \"X\" # typed\ncommand = \"x\"\n",
            "[[startmenu]]\nlabel = \"X\"\naction = \"bogus\"\n",
            "[[startmenu]]\nlabel = \"X\"\ncomand = \"x\"\n",
            "[[startmenu]]\nlabel = \"X\"\n\n[[startmenu.items]]\nlabel = \"Y\"\nsubmenu = \"y\"\n",
        ];
        for bad in bad {
            let text = format!("{}\n{bad}\n{}\n{}", row("A"), row("B"), row("C"));
            let at = |i: usize, l: &str| vec![(i, l.to_string())];
            let edited = |e: RowEdit| edit_text(&text, &e).unwrap();
            assert_eq!(
                edited(RowEdit::Rename { at: at(1, "B"), to: "Q".into() }),
                format!("{}\n{bad}\n{}\n{}", row("A"), row("Q"), row("C"))
            );
            assert_eq!(
                edited(RowEdit::Delete { at: at(0, "A") }),
                format!("{bad}\n{}\n{}", row("B"), row("C"))
            );
            assert_eq!(
                edited(RowEdit::Move { from: at(0, "A"), into: Vec::new(), slot: 3 }),
                format!("{}\n{}\n{}\n{bad}", row("B"), row("C"), row("A"))
            );
            let text = format!("{}\n{bad}", default_list());
            let mut other = load(&text);
            rename(&mut other, &[0], "Q");
            assert_eq!(saved(&saved(&text, &other), &load(&text)), text, "back at the default");
        }
    }

    #[test]
    fn a_whole_list_start_builds_no_row_of_is_edited_as_the_default_menu() {
        let bad = "[[startmenu]]\nlable = \"X\"\ncommand = \"x\"\n";
        assert_eq!(load(bad), default_menu());
        let want = without(&default_menu(), "help");
        let out = saved(bad, &want);
        assert!(out.starts_with(bad), "{out}");
        assert_eq!(plain(&load(&out)), plain(&want));
    }

    #[test]
    fn a_lone_changes_table_becomes_the_first_entry() {
        let text = "# mine\n[startmenu_changes]\ndefault = \"run\"\nlabel = \"&Go...\" # typed\n";
        let want = without(&default_menu(), "help");
        let out = saved(text, &want);
        assert_eq!(
            out,
            "# mine\n[[startmenu_changes]]\ndefault = \"run\"\nlabel = \"&Go...\" # typed\n\n\
             [[startmenu_changes]]\ndefault = \"help\"\nhidden = true\n"
        );
    }

    #[test]
    fn an_inline_changes_list_is_written_in_block_form_under_its_comment() {
        let text = "terminal = \"foot\"\n\n# mine\nstartmenu_changes = [\n  \
                    # go\n  { default = \"run\", label = \"&Go...\" }, # short\n  \
                    # later\n  { default = \"newer\", # not yet\n    hidden = true },\n  \
                    # { default = \"help\" },\n] # all\n";
        let want = without(&load(text), "help");
        let out = saved(text, &want);
        assert_eq!(
            out,
            "terminal = \"foot\"\n\n# mine\n# all\n\n\
             [[startmenu_changes]]\ndefault = \"help\"\nhidden = true\n\n\
             # go\n[[startmenu_changes]] # short\ndefault = \"run\"\nlabel = \"&Go...\"\n\n\
             # later\n# not yet\n# { default = \"help\" },\n\
             [[startmenu_changes]]\ndefault = \"newer\"\nhidden = true\n"
        );
        assert_eq!(load(&out), want);
    }

    #[test]
    fn a_first_changes_comment_below_a_blank_line_stays_with_its_table() {
        let text = "terminal = \"foot\"\n\n# Start menu\n\n# from my laptop\n\
                    [[startmenu_changes]]\ndefault = \"newer\"\nhidden = true\n";
        let want = without(&load(text), "help");
        assert_eq!(
            saved(text, &want),
            "terminal = \"foot\"\n\n# Start menu\n\n\
             [[startmenu_changes]]\ndefault = \"help\"\nhidden = true\n\n\
             # from my laptop\n[[startmenu_changes]]\ndefault = \"newer\"\nhidden = true\n"
        );
        let one = "# Start menu\n[[startmenu_changes]]\ndefault = \"newer\"\nhidden = true\n";
        assert_eq!(
            saved(one, &want),
            "# Start menu\n[[startmenu_changes]]\ndefault = \"help\"\nhidden = true\n\n\
             [[startmenu_changes]]\ndefault = \"newer\"\nhidden = true\n",
            "a comment with no blank line under it heads the block"
        );
    }

    #[test]
    fn what_is_no_list_of_tables_is_not_saved_over() {
        let want = without(&default_menu(), "help");
        for text in [
            "startmenu_changes = 3\n",
            "startmenu_changes = [\"help\", { default = \"run\", label = \"&Go...\" }]\n",
            "[startmenu]\nlabel = \"A\"\ncommand = \"a\"\n",
        ] {
            let mut doc: DocumentMut = text.parse().unwrap();
            let have = load(text);
            assert!(write(&mut doc, &want, &have, &have).is_err(), "{text}");
            assert_eq!(doc.to_string(), text);
        }
    }
}
