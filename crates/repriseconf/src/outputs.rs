//! The `[[outputs]]` entries of `config.toml`, block or inline, as Reprise Settings and Set as
//! Desktop Background edit them; `toml_edit` leaves the rest of the file as it was.

use reprisekit::tr;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, TableLike, Value, value};

/// Err when `outputs` is not absent, an array of tables or an inline array of tables. Reads only, so callers check before they mutate.
pub fn check_outputs(doc: &DocumentMut) -> Result<(), String> {
    match doc.get("outputs") {
        None | Some(Item::ArrayOfTables(_)) => Ok(()),
        Some(Item::Value(Value::Array(a))) => {
            if a.iter().all(Value::is_inline_table) {
                Ok(())
            } else {
                Err(tr!("outputs-holds-something-that-is-not"))
            }
        }
        Some(_) => Err(tr!("outputs-is-not-an-array-of")),
    }
}

/// The `[[outputs]]` array, an inline `outputs = [{ ... }]` rewritten in block form first; made empty when the file has none. [`check_outputs`] must have passed.
pub fn outputs_mut(doc: &mut DocumentMut) -> &mut ArrayOfTables {
    if matches!(doc.get("outputs"), Some(Item::Value(Value::Array(_)))) {
        let Some(Item::Value(Value::Array(inline))) = doc.remove("outputs") else {
            unreachable!("checked above")
        };
        let blocks = inline
            .into_iter()
            .filter_map(|v| match v {
                Value::InlineTable(t) => Some(t.into_table()),
                _ => None,
            })
            .collect();
        doc.insert("outputs", Item::ArrayOfTables(blocks));
    }
    doc.entry("outputs")
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()))
        .as_array_of_tables_mut()
        .expect("an array of tables after check_outputs")
}

pub fn entries(doc: &DocumentMut) -> Vec<&dyn TableLike> {
    match doc.get("outputs") {
        Some(Item::ArrayOfTables(a)) => a.iter().map(|t| t as &dyn TableLike).collect(),
        Some(Item::Value(Value::Array(a))) => a
            .iter()
            .filter_map(Value::as_inline_table)
            .map(|t| t as &dyn TableLike)
            .collect(),
        _ => Vec::new(),
    }
}

/// The `[[outputs]]` entry called `name`, added at the end when there is none. [`check_outputs`]
/// must have passed.
pub fn entry_mut<'a>(doc: &'a mut DocumentMut, name: &str) -> &'a mut Table {
    // Trailing comments belong to the document and would print after a new entry; they move in front of it instead.
    let listed = entries(doc)
        .iter()
        .any(|t| t.get("name").and_then(Item::as_str) == Some(name));
    let mut tail = String::new();
    if !listed {
        tail = doc.trailing().as_str().unwrap_or_default().to_string();
        doc.set_trailing("");
    }
    let outputs = outputs_mut(doc);
    let found = outputs
        .iter()
        .position(|t| t.get("name").and_then(Item::as_str) == Some(name));
    let index = found.unwrap_or_else(|| {
        let mut t = Table::new();
        t["name"] = value(name);
        if !tail.trim().is_empty() {
            t.decor_mut().set_prefix(format!("{tail}\n"));
        }
        outputs.push(t);
        outputs.len() - 1
    });
    outputs
        .get_mut(index)
        .expect("a found entry or the one just pushed")
}
