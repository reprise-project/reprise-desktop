//! The `[[outputs]]` entries of `config.toml`, block or inline, as Reprise Settings and Set as
//! Desktop Background edit them.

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

/// Whether `t` without `keys` holds nothing but its name, and no comment on what it holds.
pub fn bare(t: &dyn TableLike, keys: &[&str]) -> bool {
    let said = |d: &Decor| {
        let mut around = [d.prefix(), d.suffix()].into_iter().flatten().filter_map(|s| s.as_str());
        around.any(|s| s.contains('#'))
    };
    t.iter().all(|(name, item)| {
        let above = t.key(name).is_some_and(|k| said(k.leaf_decor()));
        let beside = item.as_value().is_some_and(|v| said(v.decor()));
        !above && (keys.contains(&name) || name == "name" && !beside)
    })
}

pub fn entries_mut(doc: &mut DocumentMut) -> Vec<&mut dyn TableLike> {
    doc.get_mut(OUTPUTS.name).map(startmenu::tables_mut).unwrap_or_default()
}

/// The `[[outputs]]` entry called `name`, added at the end when there is none. [`check_outputs`]
/// must have passed.
pub fn entry_mut<'a>(doc: &'a mut DocumentMut, name: &str) -> &'a mut dyn TableLike {
    let named = |t: &&dyn TableLike| t.get("name").and_then(Item::as_str) == Some(name);
    let at = entries(doc).iter().position(named).unwrap_or_else(|| {
        startmenu::push(doc, &OUTPUTS, Table::from_iter([("name", value(name))]));
        entries(doc).len() - 1
    });
    entries_mut(doc).swap_remove(at)
}
