//! What a removed Flatpak leaves in config.toml.

use toml_edit::{Array, DocumentMut, Item, Table, Value};

const SHORTCUTS: &str = "global_shortcuts";
const SANDBOXED: crate::Key = crate::key("portal", "shortcuts_sandboxed");

/// Takes the shortcuts the Flatpak `app` was allowed out of config.toml. Those of a host program
/// with the same id, which `[portal] shortcuts_sandboxed` does not list, stay.
pub fn forget_flatpak(app: &str) -> Result<(), String> {
    crate::edit(&crate::config_path(), |text| {
        let mut doc: DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
        forget_in(&mut doc, app);
        Ok::<_, String>(doc.to_string())
    })
    .map_err(|e| e.to_string())??;
    Ok(())
}

fn forget_in(doc: &mut DocumentMut, app: &str) {
    let listed: Vec<String> = (doc.get("portal"))
        .and_then(|t| t.get("shortcuts_sandboxed"))
        .and_then(Item::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();
    if !listed.iter().any(|a| a == app) {
        return;
    }
    if let Some(all) = doc
        .get_mut(SHORTCUTS)
        .and_then(Item::as_array_of_tables_mut)
    {
        all.retain(|t: &Table| t.get("app").and_then(Item::as_str) != Some(app));
        if all.is_empty() {
            doc.remove(SHORTCUTS);
        }
    }
    let left: Array = (listed.iter().filter(|a| *a != app))
        .map(String::as_str)
        .collect();
    if left.is_empty() {
        crate::remove(doc, &SANDBOXED);
    } else {
        // The table is there: the list was read from it.
        let _ = crate::set(doc, &SANDBOXED, Value::Array(left));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "# mine\n[portal]\nshortcuts_sandboxed = [\"org.example.A\", \"org.example.B\"]\n\n\
        [[global_shortcuts]]\napp = \"org.example.A\"\nid = \"pick\"\nkeys = \"Ctrl+P\"\n\n\
        [[global_shortcuts]]\napp = \"org.example.B\"\nid = \"pick\"\nkeys = \"Ctrl+O\"\n\n\
        [[global_shortcuts]]\napp = \"org.example.Host\"\nid = \"pick\"\nkeys = \"Ctrl+H\"\n";

    fn without(app: &str, text: &str) -> String {
        let mut doc: DocumentMut = text.parse().unwrap();
        forget_in(&mut doc, app);
        doc.to_string()
    }

    #[test]
    fn a_removed_flatpaks_shortcuts_go_and_the_others_stay() {
        let left = without("org.example.A", CONFIG);
        assert!(!left.contains("org.example.A"), "{left}");
        assert!(left.starts_with("# mine\n"), "{left}");
        for kept in ["Ctrl+O", "Ctrl+H", "[\"org.example.B\"]"] {
            assert!(left.contains(kept), "{kept} in {left}");
        }
        let none = without("org.example.B", &left);
        assert!(!none.contains("shortcuts_sandboxed"), "{none}");
        assert!(none.contains("Ctrl+H"), "{none}");
    }

    #[test]
    fn a_host_programs_shortcuts_of_the_same_id_stay() {
        assert_eq!(without("org.example.Host", CONFIG), CONFIG);
        assert_eq!(without("org.example.A", "x = 1\n"), "x = 1\n");
    }
}
