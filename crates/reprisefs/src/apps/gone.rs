//! Programs that are gone while a copy of their entry stays: Quick Launch buttons and desktop icons
//! are files of their own, which outlive the entry they came from.

use super::{
    AppEntry, DesktopId, document_file, entry_field, exec_argv, find_file, parse_desktop_any,
    split_exec,
};
use std::io::ErrorKind::NotFound;
use std::path::{Path, PathBuf};

/// What an entry starts or opens that is not there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gone {
    Program,
    /// The file a document shortcut opens.
    File(PathBuf),
}

/// What `entry`'s command line needs that is gone: the file of a document shortcut
/// ([`document_file`]), the app of a `flatpak run`, or the program itself, past an `env` and its
/// settings. None when all is there or this can't tell. Stats files, so off the event loop.
pub fn gone(entry: &AppEntry) -> Option<Gone> {
    gone_among(entry, &crate::flatpak::installations())
}

fn gone_among(entry: &AppEntry, flatpaks: &[PathBuf]) -> Option<Gone> {
    let missing = |p: &Path| std::fs::metadata(p).is_err_and(|e| e.kind() == NotFound);
    // A launcher's plan fills `%c` with the untranslated name.
    let argv = split_exec(&entry.exec_line, |code| match (code, &entry.plain_name) {
        ('c', Some(name)) => vec![name.into()],
        _ => entry_field(entry, code),
    });
    if let Some(doc) = document_file(&argv, entry.path.as_deref()).ok()? {
        return missing(&doc.file).then_some(Gone::File(doc.file));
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
        p if p.is_absolute() => missing(p),
        _ if program.contains('/') => false,
        _ => std::env::var_os("PATH")
            .is_some_and(|path| std::env::split_paths(&path).all(|d| missing(&d.join(program)))),
    };
    let app = (program.rsplit('/').next() == Some("flatpak") && words.next() == Some("run"))
        .then(|| words.find(|w| !w.starts_with('-')))
        .flatten()
        .filter(|app| crate::flatpak::valid_app_id(app));
    let not_installed =
        app.is_some_and(|app| flatpaks.iter().all(|i| missing(&i.join("app").join(app))));
    (not_there || not_installed).then_some(Gone::Program)
}

/// The copies Reprise made of an entry for its Quick Launch button and its desktop icon, looked up
/// while the entry is there ([`Copies::of`]) and removed once its program is uninstalled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copies {
    id: DesktopId,
    files: Vec<PathBuf>,
}

impl Copies {
    /// The copies of the entry in `file`.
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
        let in_quick = quick
            .map(|d| d.join(name))
            .and_then(|p| Some((super::read_desktop_file(&p).ok()?, p)));
        let on_desktop = desktop
            .map(|d| d.join(name))
            .and_then(|p| Some((super::read_trusted(&p)?, p)));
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
        for exec in [
            "i172-nowhere %U",
            "/opt/i172/nowhere",
            "env A=b /snap/bin/i172-nowhere %U",
        ] {
            assert_eq!(gone(exec), Some(Gone::Program), "{exec}");
        }
        let named = t.path().join("T");
        let coded = format!("{}/%c", t.path().display());
        assert_eq!(gone(&coded), Some(Gone::Program));
        std::fs::write(&named, "no execute bit").unwrap();
        assert_eq!(gone(&coded), None);
        let translated = AppEntry {
            name: "Outil".into(),
            plain_name: Some("T".into()),
            ..entry(&coded)
        };
        assert_eq!(gone_among(&translated, &installs), None);
        let shortcut = format!("xdg-open {}", file.display());
        assert_eq!(gone(&shortcut), Some(Gone::File(file.clone())));
        std::fs::write(&file, "x").unwrap();
        assert_eq!(gone(&shortcut), None);

        let flatpak = t.path().join("flatpak");
        std::fs::write(&flatpak, "x").unwrap();
        let run = |app: &str| {
            let flatpak = flatpak.display();
            gone(&format!(
                "{flatpak} run --branch=stable --command=x {app} @@u %U @@"
            ))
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
        let copies = || {
            Copies::among(&installed, Some(&quick), Some(&desktop))
                .unwrap()
                .files
        };
        let (button, icon) = (quick.join("zilla.desktop"), desktop.join("zilla.desktop"));

        std::fs::write(&button, text("Zilla", "/usr/bin/zilla --old")).unwrap();
        std::fs::write(quick.join("ftp.desktop"), text("FTP", "zilla ftp://x")).unwrap();
        std::fs::write(&icon, text("Zilla", "zilla")).unwrap();
        assert_eq!(
            copies(),
            [button.as_path()],
            "the icon is the user's own file"
        );
        std::fs::write(&button, text("Zilla", "gorilla")).unwrap();
        assert!(
            copies().is_empty(),
            "a button of that name to another program"
        );

        std::fs::write(&button, text("Zilla", "zilla")).unwrap();
        std::fs::remove_file(&icon).unwrap();
        crate::apps::write_launcher(&icon, &text("Zilla (FTP)", "zilla")).unwrap();
        let found = Copies::among(&installed, Some(&quick), Some(&desktop)).unwrap();
        if crate::apps::read_trusted(&icon).is_some() {
            assert_eq!(found.files, [button.clone(), icon.clone()]);
        }
        found.delete();
        assert!(!button.exists());
        assert!(quick.join("ftp.desktop").exists() && installed.exists());
    }
}
