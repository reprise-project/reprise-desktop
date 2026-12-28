//! Quick Launch buttons and desktop icons are copies of an entry, which outlive its program.

use super::{
    AppEntry, DesktopId, EntryFile, document_file, entry_field, exec_argv, find_file,
    parse_desktop_any, split_exec,
};
use std::ffi::OsString;
use std::io::ErrorKind::NotFound;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gone {
    Program,
    /// The file a document shortcut opens.
    File(PathBuf),
    /// `Path=`, where the program itself is there or can't be told, as for one Wine runs.
    Folder(PathBuf),
}

/// What `entry` needs that is not there, which may only be on a drive that is not mounted. Stats
/// files, so off the event loop.
pub fn gone(entry: &AppEntry) -> Option<Gone> {
    gone_among(entry, &crate::flatpak::installations())
}

fn gone_among(entry: &AppEntry, flatpaks: &[PathBuf]) -> Option<Gone> {
    // A launcher's plan fills `%c` with the untranslated name.
    let argv = split_exec(&entry.exec_line, |code| match (code, &entry.plain_name) {
        ('c', Some(name)) => vec![name.into()],
        _ => entry_field(entry, code),
    });
    let dir = entry.path.as_deref();
    command_gone(&argv, dir, flatpaks).or_else(|| {
        let dir = dir.filter(|d| d.is_absolute() && file_gone(d))?;
        Some(Gone::Folder(dir.into()))
    })
}

/// Under their data folder, and not through a link, below which others may share it.
pub fn is_users_entry(file: &EntryFile) -> bool {
    is_below(file, "applications")
}

/// `dir` is in the user's data folder; false for a file reached through a link.
pub(crate) fn is_below(file: &EntryFile, dir: &str) -> bool {
    !file.linked
        && reprisexdg::data_home().is_some_and(|data| file.path.starts_with(data.join(dir)))
}

/// The text of the user's own Start menu entry at `path`. The menu starts it unasked, so none is
/// read through a link, below which others may write.
pub(crate) fn own_entry_text(path: &Path) -> Option<String> {
    let id = DesktopId::from_file_name(path.file_name()?.to_str()?)?;
    let own = reprisexdg::data_home()?.join("applications");
    // By name first: a file elsewhere waits on no home that stopped answering.
    if !path.starts_with(&own) {
        return None;
    }
    let dir = std::fs::canonicalize(path.parent()?).ok()?;
    if !dir.starts_with(std::fs::canonicalize(own).ok()?)
        || !std::fs::symlink_metadata(path).ok()?.is_file()
    {
        return None;
    }
    let text = super::read_desktop_file(path).ok()?;
    super::parse_desktop(&text, &id).map(|_| text)
}

pub(crate) fn command_gone(
    argv: &[OsString],
    dir: Option<&Path>,
    flatpaks: &[PathBuf],
) -> Option<Gone> {
    if let Some(doc) = document_file(argv, dir).ok()? {
        let gone = file_gone(&doc.file) && crate::netshare::not_connected(&doc.file).is_none();
        return gone.then_some(Gone::File(doc.file));
    }
    let words: Vec<_> = argv.iter().map(|a| a.to_string_lossy()).collect();
    let mut words = words.iter().map(AsRef::as_ref);
    let mut program: &str = words.next()?;
    if matches!(program, "env" | "/usr/bin/env") {
        program = words.find(|w| !w.contains('='))?;
        if program.starts_with('-') {
            return None;
        }
    }
    let not_there = match Path::new(program) {
        p if p.is_absolute() => file_gone(p),
        _ if program.contains('/') => false,
        _ => std::env::var_os("PATH")
            .is_some_and(|path| std::env::split_paths(&path).all(|d| file_gone(&d.join(program)))),
    };
    let app = (program.rsplit('/').next() == Some("flatpak") && words.next() == Some("run"))
        .then(|| words.find(|w| !w.starts_with('-')))
        .flatten()
        .filter(|app| crate::flatpak::valid_app_id(app));
    let not_installed =
        app.is_some_and(|app| flatpaks.iter().all(|i| file_gone(&i.join("app").join(app))));
    (not_there || not_installed).then_some(Gone::Program)
}

pub fn file_gone(p: &Path) -> bool {
    std::fs::metadata(p).is_err_and(|e| e.kind() == NotFound)
}

/// Looked up while the entry is there ([`Copies::of`]), removed once its program is uninstalled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copies {
    id: DesktopId,
    files: Vec<PathBuf>,
}

impl Copies {
    pub fn of(file: &Path) -> Option<Copies> {
        let quick = crate::quicklaunch::dir();
        let desktop = crate::places::user_dir("DESKTOP", "Desktop");
        Copies::among(file, quick.as_deref(), desktop.as_deref())
    }

    /// [`Copies::of`] in the folders `quick` and `desktop`: a file of the entry's name whose command
    /// line runs the entry's program. On the desktop it is one Reprise wrote and nobody changed.
    fn among(file: &Path, quick: Option<&Path>, desktop: Option<&Path>) -> Option<Copies> {
        let name = file.file_name()?;
        let id = DesktopId::from_file_name(name.to_str()?)?;
        let program = |text: &str| {
            let entry = parse_desktop_any(text, &id)?;
            crate::recent::program_of(&exec_argv(&entry.exec_line))
        };
        let own = program(&super::read_desktop_file(file).ok()?)?;
        let in_quick =
            quick.map(|d| d.join(name)).and_then(|p| Some((super::read_desktop_file(&p).ok()?, p)));
        let on_desktop =
            desktop.map(|d| d.join(name)).and_then(|p| Some((super::read_trusted(&p)?, p)));
        let files = (in_quick.into_iter().chain(on_desktop))
            .filter(|(text, _)| program(text).as_ref() == Some(&own))
            .map(|(_, path)| path)
            .collect();
        Some(Copies { id, files })
    }

    /// Removes them, unless another installed entry has the id: the program is still there then.
    pub fn remove(&self) {
        if find_file(&self.id).is_none() {
            self.delete();
        }
    }

    fn delete(&self) {
        for path in &self.files {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != NotFound => log::warn!("{}: {e}", path.display()),
                _ => log::info!("{} went with its program", path.display()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(exec: &str) -> AppEntry {
        let text = format!("[Desktop Entry]\nType=Application\nName=T\nPath=/\nExec={exec}\n");
        parse_desktop_any(&text, &"t.desktop".parse().unwrap()).unwrap()
    }

    #[test]
    fn an_entry_whose_folder_is_missing_is_gone_though_what_runs_it_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Program Files/Tool");
        let mut app = entry("env WINEPREFIX=/x sh Tool.exe");
        app.path = Some(folder.clone());
        let found = |app: &AppEntry| gone_among(app, &[]);
        assert_eq!(found(&app), Some(Gone::Folder(folder.clone())));
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(found(&app), None);
        app.path = Some("Tool".into());
        assert_eq!(found(&app), None, "no folder to look for");
    }

    #[test]
    fn a_command_line_whose_program_flatpak_or_file_is_missing_is_gone() {
        let t = tempfile::tempdir().unwrap();
        let installs = [t.path().join("system"), t.path().join("user")];
        std::fs::create_dir_all(installs[1].join("app/org.example.Here")).unwrap();
        let file = t.path().join("Tool.AppImage");
        let gone = |exec: &str| gone_among(&entry(exec), &installs);
        for exec in [
            "/bin/sh -c true",
            "sh",
            "env A=b sh",
            "env -u A i172-nowhere",
            "./i172-nowhere",
            "/bin/sh run org.example.Gone",
        ] {
            assert_eq!(gone(exec), None, "{exec}");
        }
        // Some(Program) where xdg-utils is missing.
        let address = gone("xdg-open https://example.org/");
        assert!(!matches!(address, Some(Gone::File(_))), "{address:?}");
        for exec in ["i172-nowhere %U", "/opt/i172/nowhere", "env A=b /snap/bin/i172-nowhere %U"] {
            assert_eq!(gone(exec), Some(Gone::Program), "{exec}");
        }
        let named = t.path().join("T");
        let coded = format!("{}/%c", t.path().display());
        assert_eq!(gone(&coded), Some(Gone::Program));
        std::fs::write(&named, "no execute bit").unwrap();
        assert_eq!(gone(&coded), None);
        let translated =
            AppEntry { name: "Outil".into(), plain_name: Some("T".into()), ..entry(&coded) };
        assert_eq!(gone_among(&translated, &installs), None);
        let shortcut = format!("xdg-open {}", file.display());
        assert_eq!(gone(&shortcut), Some(Gone::File(file.clone())));
        std::fs::write(&file, "x").unwrap();
        assert_eq!(gone(&shortcut), None);
        let share = t.path().join("gvfs/smb-share:server=nas,share=office");
        let shortcut = format!("xdg-open {}/plan.txt", share.display());
        assert_eq!(gone(&shortcut), None, "opening it connects");
        std::fs::create_dir_all(&share).unwrap();
        assert_eq!(gone(&shortcut), Some(Gone::File(share.join("plan.txt"))));

        let flatpak = t.path().join("flatpak");
        std::fs::write(&flatpak, "x").unwrap();
        let run = |app: &str| {
            let flatpak = flatpak.display();
            gone(&format!("{flatpak} run --branch=stable --command=x {app} @@u %U @@"))
        };
        assert_eq!(run("org.example.Here"), None);
        assert_eq!(run("org.example.Gone"), Some(Gone::Program));
    }

    #[test]
    fn an_uninstalled_program_takes_only_its_own_copies_along() {
        let t = tempfile::tempdir().unwrap();
        let dir = |name: &str| {
            let dir = t.path().join(name);
            std::fs::create_dir(&dir).unwrap();
            dir
        };
        let (apps, quick, desktop) = (dir("apps"), dir("quick"), dir("desktop"));
        let text = |name: &str, exec: &str| {
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n")
        };
        let installed = apps.join("zilla.desktop");
        std::fs::write(&installed, text("Zilla", "zilla")).unwrap();
        let copies = || Copies::among(&installed, Some(&quick), Some(&desktop)).unwrap().files;
        let (button, icon) = (quick.join("zilla.desktop"), desktop.join("zilla.desktop"));

        std::fs::write(&button, text("Zilla", "/usr/bin/zilla --old")).unwrap();
        std::fs::write(quick.join("ftp.desktop"), text("FTP", "zilla ftp://x")).unwrap();
        std::fs::write(&icon, text("Zilla", "zilla")).unwrap();
        assert_eq!(copies(), [button.as_path()], "the icon is the user's own file");
        std::fs::write(&button, text("Zilla", "gorilla")).unwrap();
        assert!(copies().is_empty(), "a button of that name to another program");

        std::fs::write(&button, text("Zilla", "zilla")).unwrap();
        std::fs::remove_file(&icon).unwrap();
        crate::apps::write_launcher(&icon, &text("Zilla (FTP)", "zilla")).unwrap();
        let found = Copies::among(&installed, Some(&quick), Some(&desktop)).unwrap();
        assert_eq!(found.files, [button.clone(), icon.clone()]);
        found.delete();
        assert!(!button.exists() && !icon.exists());
        assert!(quick.join("ftp.desktop").exists() && installed.exists());
    }
}
