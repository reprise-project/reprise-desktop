//! The Quick Launch folder, `$XDG_CONFIG_HOME/reprise/quicklaunch/`: one `.desktop` file per
//! taskbar button, and [`ORDER`]. A file it does not list comes after the listed ones, by name.

use crate::i18n::STRINGS;
use std::path::{Path, PathBuf};

/// The order file's name; hidden, and no `.desktop`, so no scan takes it for a button.
pub const ORDER: &str = ".order";

pub const ACTION_KEY: &str = "X-Reprise-Action";

/// The icon Show Desktop's button seeds its file with.
pub const SEEDED_SHOW_DESKTOP: &str = "user-desktop";

/// The [`ACTION_KEY`] value of Show Desktop's button, the compositor's name for the action.
pub const SHOW_DESKTOP_ACTION: &str = "showdesktop";

/// The name a first start writes for `action`'s button: English, which [`button`] shows translated
/// as long as nobody renames it. None for an action no first start pins.
pub fn seeded_name(action: &str) -> Option<String> {
    STRINGS.english(&format!("quicklaunch-{action}"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Button {
    App(crate::apps::AppEntry),
    Action { name: String, icon: Option<String>, action: String },
}

/// Whether the `.desktop` file `text` (named `id`) is a button, and which: a shown program's entry,
/// else a `Name=` with an [`ACTION_KEY`] `is_action` knows. The compositor and reprise-settings
/// both go by this. Show Desktop's icon is Reprise's own unless its file names another than
/// [`SEEDED_SHOW_DESKTOP`].
pub fn button(
    text: &str,
    id: &crate::apps::DesktopId,
    is_action: impl Fn(&str) -> bool,
) -> Option<Button> {
    button_in(text, id, is_action, reprisekit::i18n::ui_locales())
}

fn button_in(
    text: &str,
    id: &crate::apps::DesktopId,
    is_action: impl Fn(&str) -> bool,
    locales: &[String],
) -> Option<Button> {
    if let Some(app) = crate::apps::parse_desktop_in(text, id, locales) {
        return Some(Button::App(app));
    }
    let kv = crate::apps::desktop_entry_kv(text);
    let action = kv.get(ACTION_KEY).filter(|a| is_action(a))?;
    let icon = kv.get("Icon").filter(|v| !v.is_empty());
    let icon = match (&**action, icon.map(|v| &**v)) {
        (SHOW_DESKTOP_ACTION, None | Some(SEEDED_SHOW_DESKTOP)) => {
            Some(reprisekit::icontheme::SHOW_DESKTOP_ICON.to_string())
        }
        _ => icon.map(|v| v.to_string()),
    };
    let name = crate::apps::localized(&kv, "Name", locales)?;
    Some(Button::Action {
        name: match seeded_name(action) {
            Some(seeded) if seeded == name => {
                STRINGS.tr(&format!("quicklaunch-{}", action.as_ref()))
            }
            _ => name.to_string(),
        },
        icon,
        action: action.to_string(),
    })
}

pub fn dir() -> Option<PathBuf> {
    Some(reprisexdg::config_home()?.join("reprise").join("quicklaunch"))
}

pub fn files(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = rd
        .flatten()
        .filter_map(|d| d.file_name().to_str().map(str::to_string))
        .filter(|f| crate::apps::DesktopId::from_file_name(f).is_some())
        .collect();
    out.sort();
    out
}

/// Err when the file is there and does not read.
pub fn read_order(dir: &Path) -> std::io::Result<Option<Vec<String>>> {
    use std::io::ErrorKind::{InvalidData, NotFound};
    let text = match std::fs::read_to_string(dir.join(ORDER)) {
        Err(e) if matches!(e.kind(), NotFound | InvalidData) => return Ok(None),
        read => read?,
    };
    let names = text.lines().map(str::trim).filter(|l| !l.is_empty());
    Ok(Some(names.map(str::to_string).collect()))
}

/// Write the order file atomically, so a reader never sees half of it.
pub fn write_order(dir: &Path, files: &[String]) -> std::io::Result<()> {
    let mut text = files.join("\n");
    text.push('\n');
    crate::ops::write_atomic(&dir.join(ORDER), text.as_bytes())
}

/// Listed items first, in the order of `files`, then the rest as they were.
pub fn apply_order<T>(items: &mut Vec<T>, files: &[String], file: impl Fn(&T) -> &str) {
    let mut rest = std::mem::take(items);
    for f in files {
        if let Some(i) = rest.iter().position(|e| file(e) == f) {
            items.push(rest.remove(i));
        }
    }
    items.append(&mut rest);
}

pub fn slug(label: &str) -> String {
    let mut out = String::new();
    for ch in label.chars() {
        if ch.is_alphanumeric() {
            out.extend(ch.to_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() { "shortcut".into() } else { out }
}

pub fn unique_name(dir: &Path, name: &str) -> String {
    crate::names::first_free(name.as_ref(), |c| dir.join(c).exists()).to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_buttons_name_is_in_the_ui_language() {
        let de = ["de_DE.UTF-8".to_string()];
        let id = "a.desktop".parse().unwrap();
        let action = "[Desktop Entry]\nName=Desktop\nName[de]=Desktop anzeigen\nX-Reprise-Action=showdesktop\n";
        let Some(Button::Action { name, .. }) = button_in(action, &id, |_| true, &de) else {
            panic!("an action button");
        };
        assert_eq!(name, "Desktop anzeigen");
        let app = "[Desktop Entry]\nType=Application\nName=Editor\nName[de]=Bearbeiter\nExec=ed\n";
        let Some(Button::App(app)) = button_in(app, &id, |_| false, &de) else {
            panic!("a program button");
        };
        assert_eq!(app.name, "Bearbeiter");
    }

    #[test]
    fn a_first_buttons_name_is_translated_until_it_is_renamed() {
        let german = "quicklaunch-showdesktop = Desktop anzeigen\n";
        if !reprisebus::testsession::alone_in_german(&[("reprisefs", german)]) {
            return;
        }
        let shown = |name: &str| {
            let text = format!("[Desktop Entry]\nName={name}\nX-Reprise-Action=showdesktop\n");
            match button(&text, &"a.desktop".parse().unwrap(), |_| true) {
                Some(Button::Action { name, .. }) => name,
                other => panic!("no action button: {other:?}"),
            }
        };
        assert_eq!(shown(&seeded_name(SHOW_DESKTOP_ACTION).unwrap()), "Desktop anzeigen");
        assert_eq!(shown("Clear the desk"), "Clear the desk");
    }

    #[test]
    fn a_button_is_a_program_or_a_known_action() {
        let known = |a: &str| a == "terminal";
        let action = |a: &str| {
            format!("[Desktop Entry]\nType=Application\nName=Go\nIcon=\nX-Reprise-Action={a}\n")
        };
        assert_eq!(
            button(&action("terminal"), &"a.desktop".parse().unwrap(), known),
            Some(Button::Action { name: "Go".into(), icon: None, action: "terminal".into() })
        );
        assert_eq!(button(&action("bogus"), &"a.desktop".parse().unwrap(), known), None);
        let app = "[Desktop Entry]\nType=Application\nName=Ed\nExec=ed\n";
        assert!(
            matches!(button(app, &"ed.desktop".parse().unwrap(), known), Some(Button::App(a)) if a.name == "Ed")
        );
        assert_eq!(button("[Desktop Entry]\n", &"x.desktop".parse().unwrap(), known), None);
    }

    #[test]
    fn slug_is_file_safe() {
        assert_eq!(slug("Launch Web Browser"), "launch-web-browser");
        assert_eq!(slug("  A/B (c) "), "a-b-c");
        assert_eq!(slug("///"), "shortcut");
    }

    #[test]
    fn listed_files_come_first_in_their_order_and_the_rest_keep_theirs() {
        let mut v = vec!["a", "b", "c", "d"];
        let order: Vec<String> = ["c", "gone", "a"].iter().map(|s| s.to_string()).collect();
        apply_order(&mut v, &order, |s| s);
        assert_eq!(v, ["c", "a", "b", "d"]);
    }

    #[test]
    fn the_order_file_round_trips_and_is_no_button() {
        let dir = std::env::temp_dir().join(format!("reprisefs-quick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_order(&dir).unwrap(), None);
        let order = vec!["b.desktop".to_string(), "a.desktop".to_string()];
        write_order(&dir, &order).unwrap();
        assert_eq!(read_order(&dir).unwrap(), Some(order));
        std::fs::write(dir.join("a.desktop"), "").unwrap();
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        assert_eq!(files(&dir), ["a.desktop"]);
        assert_eq!(unique_name(&dir, "a.desktop"), "a (2).desktop");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
