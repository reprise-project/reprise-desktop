//! What a removed Flatpak leaves in config.toml.

use toml_edit::{Array, DocumentMut, Item, Value};

const SHORTCUTS: crate::Key = crate::key("", "global_shortcuts");
const SANDBOXED: crate::Key = crate::key("portal", "shortcuts_sandboxed");

/// Takes the shortcuts the Flatpak `app` was allowed out of config.toml. Those of a host program
/// with the same id, which `[portal] shortcuts_sandboxed` does not list, stay.
pub fn forget_flatpak(app: &str) -> Result<(), String> {
    crate::edit_config(&crate::config_path(), |text| {
        crate::change(text, |doc| {
            forget_in(doc, app);
            Ok(())
        })
    })
    .map(drop)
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
    crate::startmenu::remove_entries(doc, &SHORTCUTS, |t| {
        t.get("app").and_then(Item::as_str) == Some(app)
    });
    let left: Array = (listed.iter().filter(|a| *a != app)).map(String::as_str).collect();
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
        let forget = |doc: &mut DocumentMut| {
            forget_in(doc, app);
            Ok(())
        };
        crate::change(text, forget).unwrap()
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
        let noted = CONFIG.replacen("[[global", "# F8 is taken\n[[global", 1);
        assert_eq!(
            without("org.example.A", &noted),
            left.replacen("[[global", "# F8 is taken\n\n[[global", 1)
        );
    }

    #[test]
    fn a_host_programs_shortcuts_of_the_same_id_stay() {
        assert_eq!(without("org.example.Host", CONFIG), CONFIG);
        assert_eq!(without("org.example.A", "x = 1\n"), "x = 1\n");
    }
}
