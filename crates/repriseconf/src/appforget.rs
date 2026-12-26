//! The permissions and shortcuts that a removed Flatpak leaves in Reprise's own files.

use toml_edit::{DocumentMut, Item};

const SHORTCUTS: crate::Key = crate::key("", "global_shortcuts");
const SANDBOXED: crate::Key = crate::key("portal", "shortcuts_sandboxed");
const DENIED: crate::Key = crate::key("portal", "shortcuts_denied");
const CLIPBOARD: crate::Key = crate::key("clipboard", "trusted_apps");

/// Forgets what the Flatpak `app` was allowed or denied. The shortcuts of a host program with the
/// same id, which `[portal] shortcuts_sandboxed` does not list, stay.
pub fn forget_flatpak(app: &str) -> Result<(), String> {
    if crate::location::load().contains_key(app) {
        crate::location::forget(app).map_err(|e| reprisekit::ioerr::why_ended(&e))?;
    }
    crate::edit_config(&crate::config_path(), |text| {
        crate::change(text, |doc| {
            forget_in(doc, app);
            Ok(())
        })
    })
    .map(drop)
}

fn forget_in(doc: &mut DocumentMut, app: &str) {
    if crate::on_list(doc, &SANDBOXED, app) {
        crate::startmenu::remove_entries(doc, &SHORTCUTS, |t| {
            t.get("app").and_then(Item::as_str) == Some(app)
        });
    }
    for list in [SANDBOXED, DENIED, CLIPBOARD] {
        crate::put_on_list(doc, &list, app, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "# mine\n[portal]\nshortcuts_sandboxed = [\"org.example.A\", \"org.example.B\"]\n\
        shortcuts_denied = [\"org.example.A\", \"org.example.B\"]\n\n\
        [clipboard]\ntrusted_apps = [\"org.example.A\", \"org.example.B\"]\n\n\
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
    fn what_a_removed_flatpak_was_allowed_goes_and_the_others_stay() {
        let left = without("org.example.A", CONFIG);
        assert!(!left.contains("org.example.A"), "{left}");
        assert!(left.starts_with("# mine\n"), "{left}");
        for kept in ["Ctrl+O", "Ctrl+H"] {
            assert!(left.contains(kept), "{kept} in {left}");
        }
        assert_eq!(left.matches("[\"org.example.B\"]").count(), 3, "{left}");
        let none = without("org.example.B", &left);
        assert!(!none.contains("org.example.B"), "{none}");
        assert!(none.contains("Ctrl+H"), "{none}");
        let noted = CONFIG.replacen("[[global", "# F8 is taken\n[[global", 1);
        assert_eq!(
            without("org.example.A", &noted),
            left.replacen("[[global", "# F8 is taken\n\n[[global", 1)
        );
    }

    #[test]
    fn a_host_programs_shortcuts_of_the_same_id_stay() {
        let denied = CONFIG.replace("denied = [", "denied = [\"org.example.Host\", ");
        assert_eq!(without("org.example.Host", &denied), CONFIG);
        assert_eq!(without("org.example.A", "x = 1\n"), "x = 1\n");
    }
}
