//! The `[[outputs]]` entries of `config.toml`, block or inline, as Reprise Settings and Set as
//! Desktop Background edit them.

use crate::displays::bare_id;
use crate::startmenu;
use toml_edit::{Decor, DocumentMut, Item, Table, TableLike, value};

pub const OUTPUTS: crate::Key = crate::key("", "outputs");

/// Reads only, so callers check before they mutate. Err as [`check_list`](startmenu::check_list).
pub fn check_outputs(doc: &DocumentMut) -> Result<(), String> {
    startmenu::check_list(doc, &OUTPUTS)
}

pub fn entries(doc: &DocumentMut) -> Vec<&dyn TableLike> {
    doc.get(OUTPUTS.name).and_then(startmenu::tables).unwrap_or_default()
}

/// Which of `entries`, each its `name` and `monitor`, counts for the monitor `id` on `connector`:
/// the first that names the monitor, else the first of the connector that names none.
pub fn entry_for<'a>(
    entries: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    connector: &str,
    id: &str,
) -> Option<usize> {
    let mut any = None;
    for (i, (name, monitor)) in entries.into_iter().enumerate() {
        match monitor {
            _ if name != connector => {}
            None => any = any.or(Some(i)),
            Some(m) if bare_id(m, connector) == bare_id(id, connector) => return Some(i),
            Some(_) => {}
        }
    }
    any
}

/// An entry's `name` and `monitor`; "" for a missing name, which is no connector's.
pub fn keys(t: &dyn TableLike) -> (&str, Option<&str>) {
    let text = |key| t.get(key).and_then(Item::as_str);
    (text("name").unwrap_or_default(), text("monitor"))
}

/// Whether `t` may count for the monitor `id` on `connector`: another entry can beat it.
pub fn counts(t: &dyn TableLike, connector: &str, id: &str) -> bool {
    entry_for([keys(t)], connector, id).is_some()
}

/// What an entry's `monitor` holds for the monitor `id` on `connector`; None for one whose id is
/// the connector, as it says nothing of itself.
pub fn monitor_key<'a>(id: &'a str, connector: &str) -> Option<&'a str> {
    Some(bare_id(id, connector)).filter(|m| *m != connector)
}

/// Whether `t` without `keys` holds nothing but its name and monitor, and no comment on what it
/// holds.
pub fn bare(t: &dyn TableLike, keys: &[&str]) -> bool {
    let said = |d: &Decor| {
        let mut around = [d.prefix(), d.suffix()].into_iter().flatten().filter_map(|s| s.as_str());
        around.any(|s| s.contains('#'))
    };
    t.iter().all(|(name, item)| {
        let above = t.key(name).is_some_and(|k| said(k.leaf_decor()));
        let beside = item.as_value().is_some_and(|v| said(v.decor()));
        !above && (keys.contains(&name) || ["name", "monitor"].contains(&name) && !beside)
    })
}

pub fn entries_mut(doc: &mut DocumentMut) -> Vec<&mut dyn TableLike> {
    doc.get_mut(OUTPUTS.name).map(startmenu::tables_mut).unwrap_or_default()
}

/// The entry that counts for the monitor `id` on `connector` ([`entry_for`]), added at the end when
/// there is none. It names that monitor from here on. [`check_outputs`] must have passed.
pub fn entry_mut<'a>(doc: &'a mut DocumentMut, connector: &str, id: &str) -> &'a mut dyn TableLike {
    let at = entries(doc).into_iter().map(keys);
    let at = entry_for(at, connector, id).unwrap_or_else(|| {
        startmenu::push(doc, &OUTPUTS, Table::from_iter([("name", value(connector))]));
        entries(doc).len() - 1
    });
    let table = entries_mut(doc).swap_remove(at);
    if let Some(m) = monitor_key(id, connector).filter(|_| !table.contains_key("monitor")) {
        table.insert("monitor", value(m));
    }
    table
}
