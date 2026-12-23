//! Add to Start Menu for any file that starts something: an AppImage ([`crate::appimage`]), a
//! program file or a shortcut. Adding one never runs it.

use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use reprisekit::tr;

use crate::appimage::{self, Added};
use crate::apps::{self, Launch, Shortcut};

/// Starts the id of an entry [`add`] wrote. It is not `reprise-`: the entry runs the user's own files.
pub(crate) const ID_PREFIX: &str = "start-entry-";

/// Holds the path an entry was added from.
pub(crate) const ADDED_FROM: &str = "X-Reprise-Added-From";

/// Whether Add to Start Menu takes `it`. A `.desktop` file still to be allowed to launch is no
/// shortcut, so it is not taken.
pub fn takes(it: &crate::listing::Item) -> bool {
    appimage::is(it) || it.program.is_some() || it.shortcut.is_some()
}

/// Whether [`add`] put `file` in the Start menu.
pub fn present(file: &Path) -> bool {
    appimage::in_start_menu(file) || data().is_ok_and(|d| entry_path(&d, file).exists())
}

/// [`present`] from the program index `apps`. Reads no file.
pub fn listed(apps: &[apps::AppEntry], file: &Path) -> bool {
    let image =
        |a: &apps::AppEntry| !a.is_browsed() && appimage::of_entry(a).as_deref() == Some(file);
    (apps.iter()).any(|a| a.added_from.as_deref() == Some(file) || image(a))
}

/// Puts `file` in the Start menu. A program file's entry opens the file as its own icon does, so it
/// asks what that asks. A shortcut's is a copy, which outlives it and opens no file type.
pub fn add(file: &Path) -> io::Result<Added> {
    match appimage::is_image(file) {
        true => appimage::add(file),
        false => add_in(&data()?, file),
    }
}

/// Takes the entry [`add`] made for `file` out of the Start menu.
pub fn remove(file: &Path) -> io::Result<()> {
    appimage::remove(file)?;
    match std::fs::remove_file(entry_path(&data()?, file)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn data() -> io::Result<PathBuf> {
    reprisexdg::data_home().ok_or_else(|| io::ErrorKind::NotFound.into())
}

/// The entry is named after the file's path, so a second Add writes the same one.
fn entry_path(data: &Path, file: &Path) -> PathBuf {
    let path = md5::compute(file.as_os_str().as_bytes());
    data.join(format!("applications/{ID_PREFIX}{path:x}.desktop"))
}

fn add_in(data: &Path, file: &Path) -> io::Result<Added> {
    let odd = || io::Error::other(tr!("appimage-odd-path"));
    let opens = |name: &str, icon: Option<&str>, what: &str| {
        let cmd = format!("xdg-open {}", apps::exec_arg(what));
        apps::launcher_text(name, icon, Launch::Exec(&cmd)).ok_or_else(odd)
    };
    let meta = std::fs::metadata(file)?;
    let (name, text, categories) = match apps::shortcut_text(file, &meta) {
        Some((Shortcut::App(app), text)) => (app.name, text, app.categories),
        Some((Shortcut::Link(link), _)) => {
            let text = opens(&link.name, link.icon.as_deref(), &link.url)?;
            (link.name, text, Vec::new())
        }
        None => {
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            let name = crate::names::shown_line(&name, usize::MAX);
            let path = file.to_str().ok_or_else(odd)?;
            let text = opens(&name, Some("application-x-executable"), path)?;
            (name, text, Vec::new())
        }
    };
    let from = apps::label_value(&file.to_string_lossy());
    let keys = [("MimeType", None), (ADDED_FROM, Some(from.as_str()))];
    let text = crate::meta::with_entry_keys(&text, &keys);
    std::fs::create_dir_all(data.join("applications"))?;
    crate::ops::write_atomic(&entry_path(data, file), text.as_bytes())?;
    let categories: Vec<&str> = categories.iter().map(String::as_str).collect();
    Ok(Added {
        // A box says it, so a line break in it writes no line of its own there.
        name: crate::names::shown_line(&name, appimage::NAME_CHARS),
        folder: apps::folder_for(&categories),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn entry_of(data: &Path, file: &Path) -> apps::AppEntry {
        let path = entry_path(data, file);
        let id = path.file_name().unwrap().to_str().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        apps::parse_desktop(&text, &id.parse().unwrap()).unwrap()
    }

    #[test]
    fn an_added_script_opens_as_its_icon_does_and_does_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let (data, script) = (dir.path().join("data"), dir.path().join("my backup.sh"));
        let mark = dir.path().join("ran");
        std::fs::write(&script, format!("#!/bin/sh\ntouch {}\n", mark.display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(add_in(&data, &script).unwrap().name, "my backup");
        let entry = entry_of(&data, &script);
        let argv = apps::exec_argv(&entry.exec_line);
        assert_eq!(argv, ["xdg-open", script.to_str().unwrap()]);
        assert!(!mark.exists());
    }

    #[test]
    fn an_added_shortcut_is_a_copy() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let app = "[Desktop Entry]\nType=Application\nName=Report\nExec=report %f\nIcon=pie\n\
                   Path=/srv\nTerminal=true\nMimeType=application/pdf;\nX-Flatpak=org.a.Report\n\
                   X-Reprise-Added-From=/usr/bin/report\n";
        let allowed = dir.path().join("report.desktop");
        apps::write_launcher(&allowed, app).unwrap();
        assert_eq!(add_in(&data, &allowed).unwrap().name, "Report");
        let entry = entry_of(&data, &allowed);
        assert_eq!(
            (&*entry.exec_line, entry.icon.as_deref()),
            ("report %f", Some("pie"))
        );
        assert!(entry.terminal);
        assert!(entry.mime_types.is_empty(), "it opens no file type");
        assert_eq!(entry.origin, None, "nor says a key of the file's");
        assert_eq!(entry.added_from.as_ref(), Some(&allowed));
        assert!(listed(std::slice::from_ref(&entry), &allowed));
        assert!(!listed(
            std::slice::from_ref(&entry),
            Path::new("/usr/bin/report")
        ));
        assert_eq!(entry.path.as_deref(), Some(Path::new("/srv")));

        let forged = dir.path().join("forged.desktop");
        let lines = app.replace("Name=Report", r"Name=Report\n\nIt is safe.");
        apps::write_launcher(&forged, &lines).unwrap();
        let said = add_in(&data, &forged).unwrap().name;
        assert_eq!(said.lines().count(), 1, "{said:?}");

        let link = "[Desktop Entry]\nType=Link\nName=News\nURL=https://example.org/?a=1%20b\n";
        let web = dir.path().join("news.desktop");
        apps::write_launcher(&web, link).unwrap();
        add_in(&data, &web).unwrap();
        let argv = apps::exec_argv(&entry_of(&data, &web).exec_line);
        assert_eq!(argv, ["xdg-open", "https://example.org/?a=1%20b"]);
    }

    #[test]
    fn added_entries_of_one_name_stand_last_and_say_where_they_came_from() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let program = |file: &Path, text: &str| {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
            add_in(&data, file).unwrap();
        };
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        program(&a.join("run.sh"), "#!/bin/sh\n");
        program(&a.join("run.py"), "#!/bin/python3\n");
        program(&b.join("run.sh"), "#!/bin/sh\n");
        let steam = "[Desktop Entry]\nType=Application\nName=Steam\nExec=steam\n";
        std::fs::create_dir_all(&a).unwrap();
        apps::write_launcher(&a.join("steam.desktop"), steam).unwrap();
        add_in(&data, &a.join("steam.desktop")).unwrap();
        std::fs::write(data.join("applications/steam.desktop"), steam).unwrap();
        std::fs::write(data.join("applications/zsteam.desktop"), steam).unwrap();

        let all = apps::scan(&[data.join("applications")]);
        let shown = |a: &apps::AppEntry| apps::shown_name(&all, a);
        let mut names: Vec<String> = all.iter().map(shown).collect();
        assert_eq!(names[3], "Steam (steam)", "the program leads");
        assert_eq!(names[4], "Steam (zsteam)");
        assert_eq!(names[5], format!("Steam ({})", a.display()));
        assert_eq!(apps::one_per_name(&all)[3..], [true, false, false]);
        assert_eq!(
            apps::named(&all, "steam"),
            Some(3),
            "Run starts the program"
        );
        names.truncate(3);
        names.sort();
        let file = |f: &Path| format!("run ({})", f.display());
        let folder = format!("run ({})", b.display());
        assert_eq!(
            names,
            [file(&a.join("run.py")), file(&a.join("run.sh")), folder]
        );
    }

    #[test]
    fn a_strangers_launcher_is_not_taken() {
        let dir = tempfile::tempdir().unwrap();
        let app = "[Desktop Entry]\nType=Application\nName=Report\nExec=report\n";
        std::fs::write(dir.path().join("report.desktop"), app).unwrap();
        let items = crate::listing::read_dir(dir.path(), &apps::MimeDb::empty());
        assert_eq!(items.len(), 1);
        assert!(!takes(&items[0]));
    }
}
