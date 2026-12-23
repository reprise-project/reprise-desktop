//! Programs that are gone while a copy of their entry stays: Quick Launch buttons and desktop icons
//! are files of their own, which outlive the entry they came from.

use super::{
    AppEntry, DesktopId, EntryFile, document_file, entry_field, exec_argv, find_file,
    parse_desktop_any, split_exec,
};
use std::ffi::OsString;
use std::io::ErrorKind::NotFound;
use std::path::{Path, PathBuf};

/// What an entry starts or opens that is not there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gone {
    Program,
    /// The file a document shortcut opens.
    File(PathBuf),
    /// The folder the program starts in, its `Path=`, where the program itself is there or can't
    /// be told, as for one Wine runs.
    Folder(PathBuf),
}

/// What `entry`'s command line needs that is gone: the file of a document shortcut
/// ([`document_file`]), the app of a `flatpak run`, or the program itself, past an `env` and its
/// settings; else the folder it starts in. None when all is there or this can't tell, as for a program on a drive that is not
/// mounted or in a snap that is off or being updated. Stats files, so off the event loop.
pub fn gone(entry: &AppEntry) -> Option<Gone> {
    gone_among(entry, &Installed::here())
}

fn gone_among(entry: &AppEntry, installed: &Installed) -> Option<Gone> {
    // A launcher's plan fills `%c` with the untranslated name.
    let argv = split_exec(&entry.exec_line, |code| match (code, &entry.plain_name) {
        ('c', Some(name)) => vec![name.into()],
        _ => entry_field(entry, code),
    });
    let dir = entry.path.as_deref();
    command_gone(&argv, dir, installed).or_else(|| {
        let dir = dir.filter(|d| d.is_absolute() && installed.lacks(d))?;
        Some(Gone::Folder(dir.into()))
    })
}

/// Whether the installed entry in `file` is the user's own: under their data folder, and not
/// through a link, below which others may share it.
pub fn is_users_entry(file: &EntryFile) -> bool {
    is_below(file, "applications")
}

/// Whether the entry in `file` lies below the folder `dir` of the user's data folder, through no
/// link.
pub(crate) fn is_below(file: &EntryFile, dir: &str) -> bool {
    !file.linked
        && reprisexdg::data_home().is_some_and(|data| file.path.starts_with(data.join(dir)))
}

/// The text of the user's own Start menu entry at `path`, a file in their applications folder. The
/// menu starts it unasked, so its place says what Allow Launching says of a launcher elsewhere.
/// None through a link in there, below which others may write.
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

/// [`gone`] for the command line `argv` run in the folder `dir`.
pub(crate) fn command_gone(
    argv: &[OsString],
    dir: Option<&Path>,
    installed: &Installed,
) -> Option<Gone> {
    let missing = |p: &Path| installed.lacks(p);
    if let Some(doc) = document_file(argv, dir).ok()? {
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
    let not_installed = app.is_some_and(|app| {
        installed
            .flatpaks
            .iter()
            .all(|i| missing(&i.join("app").join(app)))
    });
    (not_there || not_installed).then_some(Gone::Program)
}

/// Whether the file `p` is not there and no drive that could hold it is away.
pub fn file_gone(p: &Path) -> bool {
    Installed::here().lacks(p)
}

fn not_found(p: &Path) -> bool {
    std::fs::metadata(p).is_err_and(|e| e.kind() == NotFound)
}

/// Where programs live that can be away for a while.
pub(crate) struct Installed {
    /// Flatpak's installations.
    flatpaks: Vec<PathBuf>,
    /// The folders drives are mounted under.
    media: Vec<PathBuf>,
    /// The mount points `/etc/fstab` names.
    fstab: Vec<PathBuf>,
    /// The folders with a folder per snap, and their commands in `bin`.
    snaps: Vec<PathBuf>,
}

impl Installed {
    pub(crate) fn here() -> Installed {
        let fstab = std::fs::read_to_string("/etc/fstab").unwrap_or_default();
        Installed {
            flatpaks: crate::flatpak::installations(),
            media: ["/run/media", "/media", "/mnt"].map(PathBuf::from).into(),
            fstab: mount_points(&fstab),
            snaps: ["/snap", "/var/lib/snapd/snap"].map(PathBuf::from).into(),
        }
    }

    /// Whether `p`, followed through links, is not there and not only away.
    fn lacks(&self, p: &Path) -> bool {
        not_found(p)
            && !std::iter::once(p.into())
                .chain(targets(p))
                .any(|p| self.away(&p))
    }

    /// Whether the missing file `p` may only be away: its drive is not mounted, or it is a command
    /// of a snap that is still installed, which has none while it is off or being updated.
    fn away(&self, p: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let device = |p: &Path| std::fs::metadata(p).ok().map(|m| m.dev());
        let nearest = || p.ancestors().skip(1).find_map(device);
        // With no drive there, the nearest folder that exists is on the disk around it.
        let no_drive = |around: &Path| nearest() == around.ancestors().find_map(device);
        let snap = || {
            let bin = p.parent()?;
            let root = self.snaps.iter().find(|s| bin == s.join("bin"))?;
            let name = p.file_name()?.to_str()?.split('.').next()?;
            Some(root.join(name))
        };
        (self.media.iter()).any(|m| p.starts_with(m) && no_drive(m))
            || (self.fstab.iter())
                .filter(|m| p.starts_with(m))
                .any(|m| m.parent().is_some_and(no_drive))
            || snap().is_some_and(|s| !not_found(&s))
    }
}

/// The paths the missing file `p` stands for, link by link: a link in it, its folders' included,
/// replaced by its target. Ends at a path with no link, or past as many links as the kernel
/// follows.
fn targets(p: &Path) -> impl Iterator<Item = PathBuf> {
    const LINKS: usize = 40;
    let next = |p: &PathBuf| {
        let (link, to) = (p.ancestors().collect::<Vec<_>>().into_iter().rev())
            .find_map(|a| Some((a, std::fs::read_link(a).ok()?)))?;
        let rest = p.strip_prefix(link).ok()?;
        Some(crate::software::lexical(
            &link.parent()?.join(to).join(rest),
        ))
    };
    std::iter::successors(next(&p.to_path_buf()), next).take(LINKS)
}

/// The mount points `fstab` (`/etc/fstab`) names, the root's left out.
fn mount_points(fstab: &str) -> Vec<PathBuf> {
    (fstab.lines())
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_whitespace().nth(1))
        .filter(|m| m.starts_with('/') && *m != "/")
        .map(|m| m.replace("\\040", " ").into())
        .collect()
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
    fn an_entry_whose_folder_is_missing_is_gone_though_what_runs_it_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Program Files/Tool");
        let mut app = entry("env WINEPREFIX=/x sh Tool.exe");
        app.path = Some(folder.clone());
        let found = |app: &AppEntry| gone_among(app, &nowhere());
        assert_eq!(found(&app), Some(Gone::Folder(folder.clone())));
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(found(&app), None);
        app.path = Some("Tool".into());
        assert_eq!(found(&app), None, "no folder to look for");
    }

    fn nowhere() -> Installed {
        Installed {
            flatpaks: Vec::new(),
            media: Vec::new(),
            fstab: Vec::new(),
            snaps: Vec::new(),
        }
    }

    /// `/proc` stands for a drive that is mounted.
    #[test]
    fn a_program_on_a_drive_that_is_not_mounted_or_in_an_installed_snap_is_not_gone() {
        let t = tempfile::tempdir().unwrap();
        let dir = |name: &str| {
            let dir = t.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            dir
        };
        let (stick, data) = (dir("media").join("u/STICK/tool"), dir("data").join("tool"));
        dir("snap/bin");
        dir("snap/tool");
        let snap = |name: &str| t.path().join("snap/bin").join(name);
        let gone = |p: &Path, installed: &Installed| {
            gone_among(&entry(&p.display().to_string()), installed).is_some()
        };
        for p in [&stick, &data, &snap("tool.run")] {
            assert!(gone(p, &nowhere()), "{}", p.display());
        }
        let media = |p: PathBuf| Installed {
            media: vec![p],
            ..nowhere()
        };
        let fstab = |p: PathBuf| Installed {
            fstab: vec![p],
            ..nowhere()
        };
        assert!(!gone(&stick, &media(t.path().join("media"))));
        let link = |name: &str, to: &Path| {
            let link = t.path().join(name);
            std::os::unix::fs::symlink(to, &link).unwrap();
            link
        };
        let on_stick = media(t.path().join("media"));
        let to_stick = link("tool", Path::new("./data/../media/u/STICK/tool"));
        let folder = link("stick", stick.parent().unwrap());
        for p in [&to_stick, &folder.join("tool"), &link("again", &folder)] {
            assert!(!gone(p, &on_stick), "{}", p.display());
            assert!(gone(p, &nowhere()), "{}", p.display());
        }
        assert!(gone(
            &link("dead", Path::new("/opt/no-such-tool")),
            &on_stick
        ));
        assert!(!gone(&data, &fstab(t.path().join("data"))));
        let mounted = Path::new("/proc/nowhere/tool");
        assert!(gone(mounted, &media("/".into())), "its drive is there");
        assert!(gone(mounted, &fstab("/proc".into())));
        let snaps = Installed {
            snaps: vec![t.path().join("snap")],
            ..nowhere()
        };
        assert!(!gone(&snap("tool.run"), &snaps));
        assert!(gone(&snap("other"), &snaps), "uninstalled");
        assert_eq!(
            mount_points("# /x /no\nUUID=1 / ext4\nUUID=2\t/my\\040data ext4\nUUID=3 none swap\n"),
            [PathBuf::from("/my data")]
        );
    }

    #[test]
    fn a_command_line_whose_program_flatpak_or_file_is_missing_is_gone() {
        let t = tempfile::tempdir().unwrap();
        let installs = Installed {
            flatpaks: vec![t.path().join("system"), t.path().join("user")],
            ..nowhere()
        };
        std::fs::create_dir_all(installs.flatpaks[1].join("app/org.example.Here")).unwrap();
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
