//! The `[[outputs]]` entries of `config.toml`, block or inline, as Reprise Settings and Set as
//! Desktop Background edit them; `toml_edit` leaves the rest of the file as it was.

use crate::startmenu;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, TableLike, value};

pub const OUTPUTS: crate::Key = crate::key("", "outputs");

/// Reads only, so callers check before they mutate. Err as [`check_list`](startmenu::check_list).
pub fn check_outputs(doc: &DocumentMut) -> Result<(), String> {
    startmenu::check_list(doc, &OUTPUTS)
}

/// The `[[outputs]]` array, an inline one rewritten in block form; None without an entry.
/// [`check_outputs`] must have passed.
pub fn outputs_mut(doc: &mut DocumentMut) -> Option<&mut ArrayOfTables> {
    startmenu::in_blocks(doc, &OUTPUTS).expect("check_outputs passed");
    doc.get_mut(OUTPUTS.name).and_then(Item::as_array_of_tables_mut)
}

pub fn entries(doc: &DocumentMut) -> Vec<&dyn TableLike> {
    doc.get(OUTPUTS.name).and_then(startmenu::tables).unwrap_or_default()
}

/// The `[[outputs]]` entry called `name`, added at the end when there is none. [`check_outputs`]
/// must have passed.
pub fn entry_mut<'a>(doc: &'a mut DocumentMut, name: &str) -> &'a mut Table {
    let named = |t: &&dyn TableLike| t.get("name").and_then(Item::as_str) == Some(name);
    let found = entries(doc).iter().position(named);
    if found.is_none() {
        let mut t = Table::new();
        t["name"] = value(name);
        // Trailing comments are the document's and would print after a new entry: they go in front.
        let tail = doc.trailing().as_str().unwrap_or_default();
        if !tail.trim().is_empty() {
            t.decor_mut().set_prefix(format!("{tail}\n"));
        }
        doc.set_trailing("");
        startmenu::push(doc, &OUTPUTS, t);
    }
    let outputs = outputs_mut(doc).expect("found or pushed above");
    let last = outputs.len() - 1;
    outputs.get_mut(found.unwrap_or(last)).expect("a found entry or the one just pushed")
}
