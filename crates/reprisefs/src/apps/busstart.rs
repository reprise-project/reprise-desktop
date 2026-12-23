//! A desktop entry's start handed to its running instance over D-Bus
//! (`reprisebus::application`) in place of its `Exec`. Only a command line the entry's own `Exec`
//! would give goes that way: the entry with no file (`Activate`), or with files and URIs in its
//! file code (`Open`). Anything else, such as an action or a launcher's own arguments, runs by
//! `Exec`.

use super::{AppEntry, AppId, launch_argv, open_args_argv};
use std::ffi::OsString;

/// `Activate` on `name`'s running instance without `uris`, `Open` with them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BusStart {
    pub name: String,
    pub uris: Vec<String>,
}

/// How command line `argv`, started as `entry`, reaches the entry's running instance, when the
/// entry is `DBusActivatable=true` under a desktop id that is a bus name. May look the program up
/// on `PATH`, so it runs off a loop.
pub fn bus_start(entry: &AppEntry, argv: &[OsString], terminal: &str) -> Option<BusStart> {
    if !entry.dbus_activatable {
        return None;
    }
    let name = reprisebus::application::bus_name(entry.id.stem())?;
    let own = launch_argv(entry, terminal).ok()?;
    let (program, args) = argv.split_first()?;
    if !same_program(program, own.first()?) {
        return None;
    }
    let extra = args.len().checked_sub(own.len() - 1)?;
    if extra == 0 {
        return (args == &own[1..]).then_some(BusStart {
            name,
            uris: Vec::new(),
        });
    }
    let at = file_code_at(entry, terminal)?.checked_sub(1)?;
    let files = args.get(at..at + extra)?.to_vec();
    let mut built = open_args_argv(entry, terminal, files.clone()).ok()?;
    built[0] = program.clone();
    if built != argv {
        return None;
    }
    let uris = files.iter().map(uri).collect::<Option<_>>()?;
    Some(BusStart { name, uris })
}

/// The entry in `apps` whose desktop id is `app`'s, exactly, when [`bus_start`] may take a start
/// of it. Reads no file, unlike [`bus_start`].
pub fn bus_entry<'a>(apps: &'a [AppEntry], app: &AppId) -> Option<&'a AppEntry> {
    let ids = app.desktop_ids();
    let entry = apps.iter().find(|e| ids.contains(&e.id))?;
    let named = reprisebus::application::bus_name(entry.id.stem()).is_some();
    (entry.dbus_activatable && named).then_some(entry)
}

/// Whether `given` names the entry's program `own`: the same text, or, when one is a bare name of
/// the other's file name, the same file once looked up ([`crate::autostart::find_program`]).
fn same_program(given: &OsString, own: &OsString) -> bool {
    if given == own {
        return true;
    }
    let name = |p: &OsString| std::path::Path::new(p).file_name().map(|n| n.to_owned());
    if name(given) != name(own) {
        return false;
    }
    let found = |p: &OsString| crate::autostart::find_program(p.to_str()?);
    found(given).is_some_and(|g| found(own) == Some(g))
}

/// Where in `entry`'s command line its file code's arguments go.
fn file_code_at(entry: &AppEntry, terminal: &str) -> Option<usize> {
    const MARK: &str = "\u{1}file";
    let marked = open_args_argv(entry, terminal, vec![MARK.into()]).ok()?;
    marked.iter().position(|a| a == MARK)
}

/// `arg` as a URI: an absolute path as a `file://` one, a URI as written. None for anything
/// else, such as an option.
fn uri(arg: &OsString) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    if arg.as_bytes().starts_with(b"/") {
        let path = std::path::Path::new(arg);
        return Some(format!("file://{}", crate::trash::percent_encode(path)));
    }
    let s = arg.to_str()?;
    let (scheme, _) = s.split_once(':')?;
    let ok = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    ok.then(|| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(exec: &str, dbus: bool) -> AppEntry {
        AppEntry {
            name: "Text Editor".into(),
            plain_name: None,
            exec_line: exec.into(),
            terminal: false,
            id: "org.gnome.TextEditor.desktop".parse().unwrap(),
            icon: None,
            startup_wm_class: None,
            categories: Vec::new(),
            mime_types: Vec::new(),
            shown: true,
            path: None,
            actions: Vec::new(),
            dbus_activatable: dbus,
            origin: None,
            added_from: None,
        }
    }

    fn argv(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    fn start(uris: &[&str]) -> Option<BusStart> {
        Some(BusStart {
            name: "org.gnome.TextEditor".into(),
            uris: uris.iter().map(|u| u.to_string()).collect(),
        })
    }

    #[test]
    fn the_entrys_own_start_activates_and_a_file_in_its_file_code_opens() {
        let e = entry("gnome-text-editor %U", true);
        assert_eq!(
            bus_start(&e, &argv(&["gnome-text-editor"]), "foot"),
            start(&[])
        );
        assert_eq!(
            bus_start(
                &e,
                &argv(&["gnome-text-editor", "file:///tmp/a%20b.txt"]),
                "foot"
            ),
            start(&["file:///tmp/a%20b.txt"])
        );
        let f = entry("/usr/bin/gnome-text-editor --new-window %F --x", true);
        assert_eq!(
            bus_start(
                &f,
                &argv(&[
                    "/usr/bin/gnome-text-editor",
                    "--new-window",
                    "/tmp/a b.txt",
                    "/c",
                    "--x"
                ]),
                "foot"
            ),
            start(&["file:///tmp/a%20b.txt", "file:///c"])
        );
        use std::os::unix::ffi::OsStringExt;
        let raw = OsString::from_vec(b"/tmp/\xff.txt".to_vec());
        let with_raw = vec!["gnome-text-editor".into(), raw];
        assert_eq!(
            bus_start(&e, &with_raw, "foot"),
            start(&["file:///tmp/%FF.txt"]),
            "a path that is no UTF-8 goes by its bytes"
        );
    }

    #[test]
    fn a_path_and_a_bare_name_match_only_as_the_same_file() {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let sh = (std::env::split_paths(&path).map(|d| d.join("sh")))
            .find(|p| p.exists())
            .expect("sh on PATH");
        let sh = sh.to_str().unwrap();
        let bare = entry("sh %U", true);
        assert_eq!(bus_start(&bare, &argv(&[sh]), "foot"), start(&[]));
        assert_eq!(
            bus_start(&bare, &argv(&["/opt/build/sh"]), "foot"),
            None,
            "another file of that name"
        );
        let by_path = entry(&format!("{sh} %U"), true);
        assert_eq!(bus_start(&by_path, &argv(&["sh"]), "foot"), start(&[]));
    }

    #[test]
    fn other_command_lines_and_entries_run_by_exec() {
        let e = entry("gnome-text-editor --new-window %U", true);
        for other in [
            &["gnome-text-editor"][..],
            &["gnome-text-editor", "--new-window", "--other"],
            &["gnome-text-editor", "--new-window", "relative.txt"],
            &["other-editor", "--new-window"],
            &["/usr/bin/other-editor", "--new-window"],
            &["/opt/gnome-text-editor", "--new-window"],
        ] {
            assert_eq!(bus_start(&e, &argv(other), "foot"), None, "{other:?}");
        }
        let plain = entry("gnome-text-editor %U", false);
        assert_eq!(
            bus_start(&plain, &argv(&["gnome-text-editor"]), "foot"),
            None
        );
        let mut no_name = entry("firefox %u", true);
        no_name.id = "firefox.desktop".parse().unwrap();
        assert_eq!(bus_start(&no_name, &argv(&["firefox"]), "foot"), None);
    }

    #[test]
    fn a_flatpak_export_opens_its_files_by_exec_only_when_its_owner_is_sandboxed() {
        let e = entry(
            "/usr/bin/flatpak run --file-forwarding org.gnome.TextEditor @@u %U @@",
            true,
        );
        let run = [
            "/usr/bin/flatpak",
            "run",
            "--file-forwarding",
            "org.gnome.TextEditor",
        ];
        let with = |more: &[&str]| argv(&[&run[..], more].concat());
        assert_eq!(bus_start(&e, &with(&["@@u", "@@"]), "foot"), start(&[]));
        assert_eq!(
            bus_start(&e, &with(&["@@u", "/tmp/a.txt", "@@"]), "foot"),
            start(&["file:///tmp/a.txt"]),
            "an Open that reprisebus::application refuses a sandboxed owner"
        );
    }

    #[test]
    fn the_entry_is_found_by_its_exact_desktop_id_when_it_is_bus_activatable() {
        let mut no_name = entry("firefox %u", true);
        no_name.id = "firefox.desktop".parse().unwrap();
        let apps = [entry("gnome-text-editor %U", true), no_name];
        let found = |id: &str| bus_entry(&apps, &AppId::new(id).unwrap()).map(|e| &e.exec_line);
        assert_eq!(
            found("org.gnome.TextEditor").map(String::as_str),
            Some("gnome-text-editor %U")
        );
        assert_eq!(found("gnome-text-editor"), None);
        assert_eq!(found("firefox"), None, "no bus name");
        let plain = [entry("other %U", false)];
        assert!(bus_entry(&plain, &AppId::new("org.gnome.TextEditor").unwrap()).is_none());
    }
}
