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
use crate::rewrite::top;
use crate::{Key, key as k, remove};
use reprisekit::tr;
use serde::de::DeserializeOwned;
use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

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

    /// The rows below it that can change: a folder's, or the pages a Control Panel shows.
    fn below(&self) -> Option<&Vec<Entry>> {
        self.items().or(self.fixed())
    }

    fn below_mut(&mut self) -> Option<&mut Vec<Entry>> {
        match self.items().is_some() {
            true => self.items_mut(),
            false => self.fixed_mut(),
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

/// `was` is the table that `e` takes the place of.
fn table(e: &Entry, was: Option<&Table>) -> Table {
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
        // An empty array of tables prints as nothing, so an empty folder is written `items = []`.
        Target::Folder(items) if items.is_empty() => {
            t["items"] = toml_edit::value(toml_edit::Array::new());
        }
        Target::Folder(items) => {
            let old = was.and_then(|t| t.get("items")).map_or_else(Vec::new, blocks);
            t["items"] = rows(rewritten(&old, &read_list(&old), items, alike, table));
        }
    }
    if let Some(tip) = tip {
        t["tip"] = toml_edit::value(tip);
    }
    t
}

/// Writes `want` into `doc` unless it equals `have`, the file. A whole `[[startmenu]]` list goes
/// only when all its rows read and make the default menu.
pub fn write(doc: &mut DocumentMut, want: &[Entry], have: &[Entry]) -> Result<(), String> {
    if want == have {
        return Ok(());
    }
    let whole = crate::get(doc, &STARTMENU).is_some();
    let unread = read_list(&array(doc, &STARTMENU)).contains(&None);
    if unread || whole && plain(want) != plain(&default_menu()) {
        check_list(doc, &STARTMENU)?;
        let old = array(doc, &STARTMENU);
        let mut tables = rewritten(&old, &read_list(&old), want, alike, table);
        carry(&old, &mut tables);
        if tables.is_empty() {
            // Without the key Start shows the default menu, so an emptied list stays as `[]`.
            doc[STARTMENU.name] = toml_edit::value(toml_edit::Array::new());
        } else {
            set_tables(doc, &STARTMENU, tables);
        }
        return Ok(());
    }
    // A lone `[startmenu_changes]` table goes first, as the one entry it was likely meant to be.
    let lone = doc.get(CHANGES.name).and_then(Item::as_table).cloned();
    if lone.is_none() {
        check_list(doc, &CHANGES)?;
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
    let placed = made.into_iter().zip(&made_from).map(|(mut t, from)| {
        let Some(was) = from.map(|j| &old[j]) else { return t };
        t.set_position(was.position());
        if let Some(items) = own_row(&t).and_then(|e| table(&e, Some(was)).remove("items")) {
            t["items"] = items;
        }
        t
    });
    let tables = (lone.into_iter()).chain(placed).chain(idle.iter().map(|&i| old[i].clone()));
    let mut tables: Vec<Table> = tables.collect();
    carry(&old, &mut tables);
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
    check_list(doc, key)?;
    let old = array(doc, key);
    let was: Vec<Option<T>> = old.iter().map(|t| read(t)).collect();
    set_tables(doc, key, rewritten(&old, &was, want, same, |w, _| table(w)));
    Ok(())
}

pub fn tables_mut(item: &mut Item) -> Vec<&mut dyn TableLike> {
    match item {
        Item::ArrayOfTables(a) => a.iter_mut().map(|t| t as &mut dyn TableLike).collect(),
        Item::Value(Value::Array(a)) => {
            let tables = a.iter_mut().filter_map(Value::as_inline_table_mut);
            tables.map(|t| t as &mut dyn TableLike).collect()
        }
        _ => Vec::new(),
    }
}

/// Adds `table` to the end of the list `key`, in place of what is no list of tables.
pub fn push(doc: &mut DocumentMut, key: &Key, table: Table) {
    let mut tables = array(doc, key);
    tables.push(table);
    set_tables(doc, key, tables);
}

/// Takes the entries that `gone` picks out of the list `key`, block or inline.
pub fn remove_entries(
    doc: &mut DocumentMut,
    key: &Key,
    mut gone: impl FnMut(&dyn TableLike) -> bool,
) {
    match doc.get_mut(key.name) {
        Some(Item::ArrayOfTables(a)) => a.retain(|t| !gone(t)),
        Some(Item::Value(Value::Array(a))) => {
            a.retain(|v| !v.as_inline_table().is_some_and(|t| gone(t)));
        }
        _ => {}
    }
}

/// The entries of the list `key`, none of what is no list.
fn array(doc: &DocumentMut, key: &Key) -> Vec<Table> {
    crate::get(doc, key).map_or_else(Vec::new, blocks)
}

fn blocks(list: &Item) -> Vec<Table> {
    list.clone().into_array_of_tables().map_or_else(|_| Vec::new(), |a| a.into_iter().collect())
}

/// For each of `want`, the index of its item in `old`, by the lowest of `passes` that `same`
/// matches: as many as keep their order, then the one at the same place, then the first left.
pub fn paired<O, W>(
    old: &[O],
    want: &[W],
    passes: usize,
    same: impl Fn(usize, &O, &W) -> bool,
) -> Vec<Option<usize>> {
    let mut like: Vec<(usize, usize, usize)> = Vec::new();
    for (i, w) in want.iter().enumerate() {
        let pass = |j: usize| (0..passes).find(|&pass| same(pass, &old[j], w));
        like.extend((0..old.len()).rev().filter_map(|j| Some((pass(j)?, i, j))));
    }
    // One more pair in pass 0 is worth more than all the others can be.
    let worth = |n: usize| match like[n].0 {
        0 => want.len() * passes,
        pass => passes - pass,
    };
    let run = increasing(&like.iter().map(|&(.., j)| Some(j)).collect::<Vec<_>>(), worth);
    let mut like: Vec<_> = like.into_iter().zip(run).collect();
    like.sort_by_key(|&((pass, i, j), run)| (pass, !run, i, i != j, j));
    let (mut from, mut used) = (vec![None; want.len()], vec![false; old.len()]);
    for ((_, i, j), _) in like {
        if from[i].is_none() && !used[j] {
            from[i] = Some(j);
            used[j] = true;
        }
    }
    from
}

/// `mine` and `theirs`, two edits of the list `base`, in one. Rows pair as in [`paired`], and
/// `both` makes the one row of a pair. None when it makes none, or both put the rows in new orders.
pub fn merged<T: PartialEq + Clone>(
    [base, mine, theirs]: [&[T]; 3],
    same: fn(usize, &T, &T) -> bool,
    both: fn([&T; 3]) -> Option<T>,
) -> Option<Vec<T>> {
    if mine == base || mine == theirs {
        return Some(theirs.to_vec());
    }
    let from = [mine, theirs].map(|side| paired(base, side, 3, same));
    // Each row with its place in `mine` and in `theirs`.
    let mut rows: Vec<(T, [Option<usize>; 2])> = Vec::new();
    for (j, b) in base.iter().enumerate() {
        let at = [0, 1].map(|side: usize| from[side].iter().position(|f| *f == Some(j)));
        let row = match [at[0].map(|i| &mine[i]), at[1].map(|i| &theirs[i])] {
            [Some(m), Some(t)] => both([b, m, t])?,
            // One side took it out, which counts only for a row that the other left alone.
            [Some(one), None] | [None, Some(one)] if one != b => one.clone(),
            _ => continue,
        };
        rows.push((row, at));
    }
    // The order is `mine`'s, unless only `theirs` has the old rows in another one. A row that one
    // side took out has no say.
    let mut old: Vec<_> = rows.iter().filter_map(|(_, at)| Some([at[0]?, at[1]?])).collect();
    let turned = [0, 1].map(|side: usize| !old.is_sorted_by_key(|at| at[side]));
    old.sort_unstable();
    if turned == [true, true] && !old.is_sorted_by_key(|at| at[1]) {
        return None;
    }
    let lead = usize::from(turned == [false, true]);
    let new = |from: &[Option<usize>]| -> Vec<usize> {
        (0..from.len()).filter(|&i| from[i].is_none()).collect()
    };
    let mut new_theirs = new(&from[1]);
    for i in new(&from[0]) {
        // One that both added is one row.
        let twin = new_theirs.iter().position(|&n| theirs[n] == mine[i]);
        rows.push((mine[i].clone(), [Some(i), twin.map(|n| new_theirs.remove(n))]));
    }
    rows.extend(new_theirs.into_iter().map(|i| (theirs[i].clone(), [None, Some(i)])));

    let (mut out, mut rest): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|(_, at)| at[lead].is_some());
    out.sort_by_key(|(_, at)| at[lead]);
    rest.sort_by_key(|(_, at)| at[1 - lead]);
    for row in rest {
        // Where the fewest rows of its own side change sides, the latest such place on a tie.
        let flips = |slot: usize| {
            let flips = |(n, (_, at)): (usize, &(T, [Option<usize>; 2]))| {
                at[1 - lead].is_some() && (at[1 - lead] < row.1[1 - lead]) != (n < slot)
            };
            out.iter().enumerate().filter(|r| flips(*r)).count()
        };
        let slot = (0..=out.len()).rev().min_by_key(|&slot| flips(slot)).unwrap_or(0);
        out.insert(slot, row);
    }
    Some(out.into_iter().map(|(row, _)| row).collect())
}

/// For [`merged`]: a row changed in both is `mine`'s.
pub fn mine_first<T: PartialEq + Clone>([base, mine, theirs]: [&T; 3]) -> Option<T> {
    Some(if mine != base { mine.clone() } else { theirs.clone() })
}

/// For [`merged`]: None for a row both changed, each in its own way.
pub fn one_side<T: PartialEq + Clone>([base, mine, theirs]: [&T; 3]) -> Option<T> {
    match () {
        _ if mine == base => Some(theirs.clone()),
        _ if theirs == base || theirs == mine => Some(mine.clone()),
        _ => None,
    }
}

/// `met`, which [`merged`] made of `sides`, for rows that each have a key of their own. None where
/// each side gave one key a row.
pub fn one_each<T>(met: Vec<T>, sides: [&[T]; 2], same_key: fn(&T, &T) -> bool) -> Option<Vec<T>> {
    let rows = |list: &[T], of: &T| list.iter().filter(|row| same_key(row, of)).count();
    let clash = |row: &T| sides.iter().all(|side| rows(side, row) < rows(&met, row));
    (!met.iter().any(clash)).then_some(met)
}

/// [`merged`] for names that are there or not, in the order of `theirs`. One that either took out
/// is out.
pub fn merged_set([base, mine, theirs]: [&[String]; 3]) -> Option<Vec<String>> {
    // One taken out and put back stands last, which is no other order.
    let mut mine = mine.to_vec();
    mine.sort_by_key(|name| base.iter().position(|b| b == name).unwrap_or(base.len()));
    merged([base, theirs, &mine], |_, a, b| a == b, mine_first)
}

/// [`merged`] for a list whose places each hold a value of their own, "" past its end. None where
/// both gave one place another value.
pub fn merged_places(lists: [&[String]; 3]) -> Option<Vec<String>> {
    let len = lists.map(<[String]>::len).into_iter().max().unwrap_or(0);
    let places = lists.map(|l| -> Vec<(usize, String)> {
        (0..len).map(|i| (i, l.get(i).cloned().unwrap_or_default())).collect()
    });
    let met = merged(places.each_ref().map(Vec::as_slice), |_, a, b| a.0 == b.0, one_side)?;
    let mut out: Vec<String> = met.into_iter().map(|(_, value)| value).collect();
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    Some(out)
}

/// [`merged`] for the menu, folder by folder. None too where a row went to another folder and the
/// other side changed, moved or deleted it, or keeps the folder it left: its place is a guess.
pub fn merge(menus: [&[Entry]; 3]) -> Option<Vec<Entry>> {
    let [base, mine, theirs] = menus;
    let sides = [Edits::of(base, mine), Edits::of(base, theirs)];
    let clash = |a: &Edits, b: &Edits| {
        let holds = |rows: &[&Entry], row: &Entry| rows.iter().any(|o| std::ptr::eq(*o, row));
        // A folder the other changed stays as that side has it, with the row that went out of it.
        let stays = a.gone.iter().filter(|folder| holds(&b.changed, folder));
        let stay: Vec<&Entry> = stays.flat_map(|folder| with_below(folder)).collect();
        a.moved().any(|row| [&b.changed, &b.gone, &stay].iter().any(|rows| holds(rows, row)))
    };
    if mine != theirs && (clash(&sides[0], &sides[1]) || clash(&sides[1], &sides[0])) {
        return None;
    }
    merge_rows(menus)
}

fn merge_rows(menus: [&[Entry]; 3]) -> Option<Vec<Entry>> {
    merged(menus, alike, |rows| {
        let [Some(b), Some(m), Some(t)] = rows.map(Entry::below) else {
            return mine_first(rows);
        };
        let below = merge_rows([b, m, t])?;
        let bare = rows.map(|e| {
            let mut e = e.clone();
            e.below_mut().into_iter().for_each(Vec::clear);
            e
        });
        let mut row = mine_first(bare.each_ref())?;
        if let Some(rows) = row.below_mut() {
            *rows = below;
        }
        Some(row)
    })
}

/// The rows of the menu and of its folders that one edit changed and took out, as they were, and
/// those that it put in.
#[derive(Default)]
struct Edits<'a> {
    changed: Vec<&'a Entry>,
    gone: Vec<&'a Entry>,
    new: Vec<&'a Entry>,
}

impl<'a> Edits<'a> {
    fn of(base: &'a [Entry], side: &'a [Entry]) -> Edits<'a> {
        let mut out = Edits::default();
        out.add(base, side);
        out
    }

    fn add(&mut self, base: &'a [Entry], side: &'a [Entry]) {
        let from = paired(base, side, 3, alike);
        for (row, was) in side.iter().zip(&from) {
            let Some(was) = was.map(|j| &base[j]) else {
                self.new.extend(with_below(row));
                continue;
            };
            if row != was {
                self.changed.push(was);
            }
            if let (Some(was), Some(row)) = (was.below(), row.below()) {
                self.add(was, row);
            }
        }
        for (j, was) in base.iter().enumerate() {
            if !from.contains(&Some(j)) {
                self.gone.extend(with_below(was));
            }
        }
    }

    /// The rows that went to another folder.
    fn moved(&self) -> impl Iterator<Item = &'a Entry> {
        let came = |row: &Entry| self.new.iter().any(|n| (0..3).any(|pass| alike(pass, row, n)));
        self.gone.iter().copied().filter(move |row| came(row))
    }
}

fn with_below(e: &Entry) -> Vec<&Entry> {
    let below = e.below().into_iter().flatten().flat_map(with_below);
    std::iter::once(e).chain(below).collect()
}

/// Whether `r` is `w`'s row in `pass`: 0 reads as it, 1 has its label and is a folder as it is,
/// 2 has its command, action or submenu, or as a folder one of its rows.
fn alike(pass: usize, r: &Entry, w: &Entry) -> bool {
    let shared = |r: &[Entry], w: &[Entry]| r.iter().any(|e| e.label().is_some() && w.contains(e));
    match (pass, r, w) {
        (0, ..) => r == w,
        (1, ..) => r.label().is_some() && r.label() == w.label() && r.is_folder() == w.is_folder(),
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

/// `want` as tables, each in the place of its table in `old`, which read as `read`. One that does
/// not read (None) stays behind the one it followed.
fn rewritten<T: PartialEq>(
    old: &[Table],
    read: &[Option<T>],
    want: &[T],
    same: impl Fn(usize, &T, &T) -> bool,
    table: impl Fn(&T, Option<&Table>) -> Table,
) -> Vec<Table> {
    let mut from = paired(read, want, 3, |pass, r, w| r.as_ref().is_some_and(|r| same(pass, r, w)));
    let mut out: Vec<Table> = (want.iter().zip(&from))
        .map(|(w, f)| match f {
            Some(j) if read[*j].as_ref() == Some(w) => old[*j].clone(),
            f => {
                let was = f.map(|j| &old[j]);
                let mut t = table(w, was);
                t.set_position(was.and_then(Table::position));
                t
            }
        })
        .collect();
    for j in (0..old.len()).filter(|&j| read[j].is_none()) {
        let followed = (0..j).rev().find_map(|k| from.iter().position(|f| *f == Some(k)));
        let at = followed.map_or(0, |i| i + 1);
        from.insert(at, Some(j));
        out.insert(at, old[j].clone());
    }
    out
}

/// A row of `now` that is new to its list and equal to one that left a list of `old` is that one,
/// moved: it takes its table along.
fn carry(old: &[Table], now: &mut [Table]) {
    let stays = |now: &[Table], t: &Table| every(now).iter().any(|n| n.position() == t.position());
    let mut left = every(old);
    left.retain(|t| t.position().is_some() && !stays(now, t));
    // A folder comes before every row in it, so its rows stay with it.
    left.sort_by_cached_key(|t| std::cmp::Reverse(every(std::slice::from_ref(t)).len()));
    for t in left {
        if stays(now, &t) {
            continue;
        }
        let row = own_row(&t);
        let new = row.and_then(|row| new_row(now.iter_mut(), &row));
        if let Some(new) = new {
            let place = ["folder", "after"].map(|k| (k, new.remove(k)));
            *new = t;
            for (k, v) in place {
                new.remove(k);
                new.extend(v.map(|v| (k, v)));
            }
        }
    }
}

/// The rows of `list` and of the folders in it, each under the comment that goes along with it.
fn every(list: &[Table]) -> Vec<Table> {
    let rows = list.iter().enumerate().flat_map(|(i, t)| {
        let above = t.decor().prefix().and_then(|p| p.as_str()).unwrap_or_default();
        let mut row = t.clone();
        row.decor_mut().set_prefix(format!("\n{}", &above[top(above, i == 0, above.len())..]));
        [vec![row], every(&t.get("items").map_or_else(Vec::new, blocks))].concat()
    });
    rows.collect()
}

/// `t` as the row it makes, wherever it stands; None for a change to a default row.
fn own_row(t: &Table) -> Option<Entry> {
    let read = read_rows(&CHANGES, std::slice::from_ref(t), FileMenuChange::check).pop()??;
    read.default.is_none().then(|| from_file(&read.entry()))
}

/// The first row like `row` in `list` or a folder in it that has no old table.
fn new_row<'a>(
    mut list: impl Iterator<Item = &'a mut Table>,
    row: &Entry,
) -> Option<&'a mut Table> {
    list.find_map(|t| match t.position().is_none() && own_row(t).as_ref() == Some(row) {
        true => Some(t),
        false => new_row(t.get_mut("items")?.as_array_of_tables_mut()?.iter_mut(), row),
    })
}

/// Err, worded for a box, when `key` holds anything but a list of tables, block or inline.
pub fn check_list(doc: &DocumentMut, key: &Key) -> Result<(), String> {
    match doc.get(key.name) {
        None | Some(Item::ArrayOfTables(_)) => Ok(()),
        Some(Item::Value(Value::Array(a))) if a.iter().all(Value::is_inline_table) => Ok(()),
        Some(_) => Err(tr!("config-not-a-list", key = key.name)),
    }
}

/// `tables` as the list `key`. An inline list that loses its last one stays, as `[]`.
fn set_tables(doc: &mut DocumentMut, key: &Key, tables: Vec<Table>) {
    match doc.get_mut(key.name).and_then(Item::as_array_mut) {
        Some(inline) if tables.is_empty() => inline.clear(),
        _ => doc[key.name] = rows(tables),
    }
}

fn rows(tables: Vec<Table>) -> Item {
    Item::ArrayOfTables(tables.into_iter().collect())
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
    let staying = increasing(&found, |_| 1);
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
            for (k, v) in table(w, None).iter() {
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

/// Which of `found` stay put: the run in increasing order that is worth the most.
pub fn increasing(found: &[Option<usize>], worth: impl Fn(usize) -> usize) -> Vec<bool> {
    let n = found.len();
    let mut len = vec![0usize; n];
    let mut prev = vec![None; n];
    for j in 0..n {
        let Some(v) = found[j] else { continue };
        len[j] = worth(j);
        for i in 0..j {
            if found[i].is_some_and(|u| u < v) && len[i] + worth(j) > len[j] {
                len[j] = len[i] + worth(j);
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
    crate::change(text, |doc| {
        let have = read(doc).unwrap_or_else(default_menu);
        let mut want = have.clone();
        edit.apply(&mut want)?;
        write(doc, &want, &have)
    })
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
        write(&mut doc, menu, &[]).unwrap();
        doc.to_string()
    }

    fn saved(text: &str, want: &[Entry]) -> String {
        let have = load(text);
        crate::change(text, |doc| write(doc, want, &have)).unwrap()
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
items = [
  { label = \"Z\", command = \"x\" }, # one
  # Two
  { label = \"Y\", command = \"y\" },
]
"
        );

        let folder = "# all of it\n[[startmenu]] # box\nlabel = \"GIMP\" # its folder\n";
        let row = |name: &str| {
            format!("\n# to draw\n[[{name}]] # row\nlabel = \"GIMP\" # one\ncommand = \"gimp\"\n")
        };
        let text = format!("{folder}\n# the list\n{}", row("startmenu.items"));
        let mut menu = load(&text);
        let gimp = take(&mut menu, &[0, 0]).unwrap();
        menu.push(gimp);
        assert_eq!(
            saved(&text, &menu),
            format!("{folder}items = []\n\n# the list\n{}", row("startmenu"))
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
        match roll(9) {
            0 => drop(take(m, &at)),
            1 => drop(shift(m, &at, if roll(2) == 0 { -1 } else { 2 })),
            2 => {
                let back = get(m, &at).and_then(|e| default_label(e.id()));
                let to = back.filter(|_| roll(2) == 0);
                rename(m, &at, &to.unwrap_or_else(|| format!("Re&named {}", roll(50))));
            }
            3 | 4 => drop(put(m, &at, Entry::program("Mine", "", "mine".into()))),
            5 => {
                let name = format!("New Folder {}", roll(50));
                put(m, &at, Entry::item(&name, "", Target::Folder(Vec::new())));
            }
            6 if roll(4) == 0 => level(m, &folder).unwrap().clear(),
            8 => drop(move_row(m, roll)),
            _ => drop(put(m, &at, Entry::program("Other", "x", "other".into()))),
        }
    }

    /// `e` as it reads back from a folder that is not its own.
    fn away(e: Entry) -> Entry {
        match e {
            Entry::Item { label, icon, tip, target, .. } => {
                let target = match target {
                    Target::Folder(v) => Target::Folder(v.into_iter().map(away).collect()),
                    target => target,
                };
                Entry::Item { id: None, label, icon, tip, target }
            }
            Entry::Separator { .. } => Entry::Separator { id: None },
        }
    }

    /// Which of two folders of one name a row left cannot be told from the rows.
    fn told_apart(m: &[Entry]) -> bool {
        let mut all = Vec::new();
        folders(m, &mut Vec::new(), &mut all);
        let mut names: Vec<_> = all.iter().map(|at| get(m, at).and_then(Entry::label)).collect();
        names.sort();
        names.windows(2).all(|two| two[0] != two[1])
    }

    /// Moves a row of any list to a place in any list: whether it was one of the user's own.
    fn move_row(m: &mut Vec<Entry>, roll: &mut impl FnMut(usize) -> usize) -> Option<bool> {
        let mut place = |m: &mut Vec<Entry>, more: usize| {
            let mut all = vec![vec![]];
            folders(m, &mut Vec::new(), &mut all);
            let mut at = all.swap_remove(roll(all.len()));
            let len = level(m, &at)?.len();
            at.push(roll(len + more));
            Some(at)
        };
        let from = place(m, 0)?;
        let e = take(m, &from)?;
        let own = e.id().is_none();
        let to = place(m, 1)?;
        let home = from[..from.len() - 1] == to[..to.len() - 1];
        put(m, &to, if home { e } else { away(e) })?;
        Some(own)
    }

    /// The keys of a change that tell where its row stands.
    const PLACE: [&str; 2] = ["folder = ", "after = "];

    fn keeps_comments(was: &str, now: &str) {
        for line in was.lines().filter(|l| !PLACE.iter().any(|k| l.starts_with(k))) {
            let Some((_, c)) = line.split_once('#') else { continue };
            let kept = now.lines().filter(|l| l.ends_with(&format!("#{c}"))).count();
            assert_eq!(kept, 1, "#{c} in:\n{was}\nas\n{now}");
        }
    }

    /// `now` is `was` with the lines of one row in another place. What tells where a row stands is
    /// left out: the name in its header, [`PLACE`], and the `items = []` of an empty folder.
    fn one_row_moved(was: &str, now: &str) {
        let lines = |text: &str| -> Vec<String> {
            (text.lines().filter(|l| !PLACE.iter().any(|k| l.starts_with(k))))
                .map(|l| l.replace(".items", "").replace("items = []", "").trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        };
        let (mut a, mut b) = (lines(was), lines(now));
        for _ in 0..2 {
            let same = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
            a.drain(..same);
            b.drain(..same);
            a.reverse();
            b.reverse();
        }
        let turned = (0..a.len().max(1)).any(|n| [&a[n..], &a[..n]].concat() == b);
        assert!(
            turned || was.contains("[{"),
            "more than a row moved:\n{was}\nas\n{now}\n{a:#?}\n{b:#?}"
        );
    }

    /// `text` saved after a random move, which moves only the lines of its row.
    fn after_a_move(text: &str, roll: &mut impl FnMut(usize) -> usize) -> String {
        let mut menu = load(text);
        let told = told_apart(&menu);
        let own = move_row(&mut menu, roll);
        let next = saved(text, &menu);
        assert_eq!(load(&next), menu, "moved over:\n{text}\nas\n{next}");
        each_comment_once(&next);
        if told && own == Some(true) {
            keeps_comments(text, &next);
            one_row_moved(text, &next);
        }
        next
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

    #[test]
    fn two_edits_of_one_row_meet_in_the_merge_and_a_guess_is_refused() {
        let item = |label: &str| Entry::program(label, "", label.into());
        let folder = Entry::item("F", "", Target::Folder(vec![item("x"), item("y")]));
        let base = vec![item("A"), folder, item("B"), item("C")];
        let at =
            |path: &[(usize, &str)]| -> RowPath { path.iter().map(|(i, l)| step(*i, l)).collect() };
        let named = |path: &[(usize, &str)], to: &str| {
            vec![RowEdit::Rename { at: at(path), to: to.into() }]
        };
        let gone = |path: &[(usize, &str)]| vec![RowEdit::Delete { at: at(path) }];
        let moved = |from: &[(usize, &str)], into: &[(usize, &str)], slot| {
            vec![RowEdit::Move { from: at(from), into: at(into), slot }]
        };
        let without_b = [gone(&[(2, "B")]), moved(&[(2, "C")], &[], 0)].concat();
        let emptied = [moved(&[(1, "F"), (0, "x")], &[], 0), gone(&[(2, "F")])].concat();
        let (x, f, b) = ([(1, "F"), (0, "x")], [(1, "F")], [(2, "B")]);
        for (mine, theirs, met) in [
            (named(&b, "B1"), named(&b, "B2"), Some("A F{x y} B1 C")),
            (named(&b, "B1"), gone(&b), Some("A F{x y} B1 C")),
            (gone(&b), named(&b, "B2"), Some("A F{x y} B2 C")),
            (gone(&f), named(&x, "x2"), Some("A F{x2 y} B C")),
            (named(&x, "x1"), named(&f, "F2"), Some("A F2{x1 y} B C")),
            (moved(&x, &[], 0), named(&f, "F2"), Some("x A F2{y} B C")),
            (named(&b, "B1"), moved(&b, &[], 0), Some("B1 A F{x y} C")),
            (moved(&b, &[], 0), named(&b, "B2"), Some("B2 A F{x y} C")),
            (named(&f, "F1"), moved(&b, &f, 1), Some("A F1{x B y} C")),
            (moved(&b, &f, 1), moved(&b, &f, 1), Some("A F{x B y} C")),
            (moved(&x, &[], 0), named(&x, "x2"), None),
            (named(&x, "x1"), moved(&x, &[], 0), None),
            (moved(&b, &f, 0), gone(&b), None),
            (moved(&b, &f, 0), gone(&f), Some("A F{B x y} C")),
            (moved(&b, &f, 0), emptied, None),
            (moved(&b, &[], 0), moved(&[(3, "C")], &[], 0), None),
            (moved(&b, &[], 0), without_b, Some("C A F{x y}")),
        ] {
            let sides = [&mine, &theirs].map(|edits| {
                let mut side = base.clone();
                edits.iter().for_each(|edit| edit.apply(&mut side).unwrap());
                side
            });
            let merged = merge([&base, &sides[0], &sides[1]]);
            assert_eq!(merged.as_deref().map(tree).as_deref(), met, "{mine:?} and {theirs:?}");
        }
        let hides = |n: usize| {
            let mut side = default_menu();
            let id = all_pages()[n].id().unwrap().to_string();
            assert!(show_page(&mut side, &id, false));
            side
        };
        let mut both = hides(1);
        assert!(show_page(&mut both, all_pages()[4].id().unwrap(), false));
        assert_eq!(merge([&default_menu(), &hides(1), &hides(4)]), Some(both));
        // A whole list names no pages; the default menu, back once that list is gone, does.
        let whole = plain(&default_menu());
        let added = |mut menu: Vec<Entry>| {
            put(&mut menu, &[2, 1], item("own")).expect("beside Control Panel");
            menu
        };
        let met = merge([&whole, &added(whole.clone()), &default_menu()]);
        assert_eq!(met, Some(added(default_menu())));
    }

    /// The rows of a menu as (label, folder).
    fn placed(entries: &[Entry], folder: &str) -> Vec<(String, String)> {
        let rows = entries.iter().flat_map(|e| {
            let label = e.label().unwrap_or("-");
            let below = placed(e.items().map_or(&[][..], Vec::as_slice), label);
            [vec![(label.to_string(), folder.to_string())], below].concat()
        });
        rows.collect()
    }

    #[test]
    fn two_runs_of_edits_on_rows_of_their_own_are_both_in_the_merge() {
        let mut seed = 3u32;
        let mut roll = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % n.max(1)
        };
        let row = |n: usize| Entry::program(&format!("p{n}"), "", format!("run {n}"));
        let mut base: Vec<Entry> = (12..15).map(row).collect();
        for f in 0..3 {
            let rows = (0..4).map(|n| row(f * 4 + n)).collect();
            base.push(Entry::item(&format!("F{f}"), "", Target::Folder(rows)));
        }
        for run in 0..2_000 {
            let mut sides = [base.clone(), base.clone()];
            // Of each row, where the side whose row it is has it in the end.
            let mut want = Vec::new();
            for n in 0..15 {
                let side = &mut sides[roll(2)];
                let label = format!("p{n}");
                let own = |(l, _): &(String, String)| l.split(' ').next() == Some(&label);
                let lists = |side: &[Entry]| {
                    let mut all = vec![vec![]];
                    folders(side, &mut Vec::new(), &mut all);
                    all
                };
                let at = lists(side).into_iter().find_map(|f| {
                    let i = level(side, &f)?.iter().position(|e| e.label() == Some(&label))?;
                    Some([f, vec![i]].concat())
                });
                let at = at.expect("only its own side edits it");
                match roll(6) {
                    0 => drop(take(side, &at)),
                    1 => drop(rename(side, &at, &format!("{label} new"))),
                    2 | 3 => {
                        let row = take(side, &at).unwrap();
                        // Within its folder, the other side may have put that in another order.
                        let mut others = lists(side);
                        others.retain(|folder| *folder != at[..at.len() - 1]);
                        let mut to = others.swap_remove(roll(3));
                        let len = level(side, &to).unwrap().len();
                        to.push(roll(len + 1));
                        put(side, &to, row).unwrap();
                    }
                    _ => {}
                }
                want.extend(placed(side, "").into_iter().find(own));
            }
            let met = merge([&base, &sides[0], &sides[1]]).expect("no row is edited twice");
            let mut met = placed(&met, "");
            met.retain(|(label, _)| label.starts_with('p'));
            met.sort();
            want.sort();
            assert_eq!(met, want, "run {run}: {} and {}", tree(&sides[0]), tree(&sides[1]));
        }
    }

    /// `text` with a numbered comment beside every value and above every table that has none.
    fn commented(text: &str, n: &mut usize) -> String {
        let mut out = String::new();
        for line in text.lines() {
            *n += 1;
            if line.starts_with("[[") {
                let beside = if line.contains('#') { "" } else { &format!(" # b{n}") };
                out += &format!("# h{n}\n{line}{beside}\n");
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
                text = commented(&after_a_move(&text, &mut roll), &mut n);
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
                text = commented(&after_a_move(&text, &mut roll), &mut n);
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
startmenu = []

# My menu

[fonts]
size_px = 12
"
        );
        assert_eq!(load(&out), Vec::new());
        let back = load(text);
        let again = saved(&out, &back);
        assert!(again.contains("\n# My menu\n"), "{again}");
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
        set_tables(&mut doc, &STARTMENU, default_menu().iter().map(|e| table(e, None)).collect());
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
    fn an_inline_changes_list_keeps_its_form_and_its_comments() {
        let text = "terminal = \"foot\"\n\n# mine\nstartmenu_changes = [\n  \
                    # go\n  { default = \"run\", label = \"&Go...\" }, # short\n  \
                    # later\n  { default = \"newer\", # not yet\n    hidden = true },\n  \
                    # { default = \"help\" },\n] # all\n";
        let want = without(&load(text), "help");
        let out = saved(text, &want);
        let added = "[\n  { default = \"help\", hidden = true },\n";
        assert_eq!(out, text.replacen("[\n", added, 1));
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
            assert!(write(&mut doc, &want, &have).is_err(), "{text}");
            assert_eq!(doc.to_string(), text);
        }
    }
}
