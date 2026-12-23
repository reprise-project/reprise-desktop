//! The Quick Launch folder (`reprisefs::quicklaunch`): one `.desktop` file per button and the order
//! file. The config's `[[quicklaunch]]` entries only seed it the first time; after that the folder is
//! the truth: dropping a shortcut on the bar copies a file into it and reprise-settings edits it while
//! `crate::quickwatch` looks on. Pure file work; the compositor holds the loaded list.

use crate::config::{Action, QuickLaunchEntry};
use reprisefs::apps;
use reprisefs::quicklaunch::{Button, slug, unique_name};
use std::path::{Path, PathBuf};

/// The icon names a Quick Launch item with icon `icon` tries, in order: its own, then
/// [`crate::icon::STAND_IN`], the program icon Settings lists an item without one by.
pub fn icon_names(icon: Option<&str>) -> impl Iterator<Item = &str> {
    icon.into_iter().chain([crate::icon::STAND_IN])
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickItem {
    pub file: String,
    pub entry: QuickLaunchEntry,
    /// The application entry the file holds; None for a compositor action. A pinned slot matches windows and opens recent files by it.
    pub app: Option<apps::AppEntry>,
}

impl QuickItem {
    /// The name the button goes by: an indexed program's [`apps::shown_name`] among `index` while
    /// its label is the program's name, else its label.
    pub fn name(&self, index: &[apps::AppEntry]) -> String {
        let indexed = (self.app.as_ref()).and_then(|a| index.iter().find(|i| i.id == a.id));
        match indexed {
            Some(a) if a.name == self.entry.label => apps::shown_name(index, a),
            _ => self.entry.label.clone(),
        }
    }
}

/// Create `dir` from `entries` if it does not exist yet. Returns the file names written, in `entries`
/// order; an existing folder returns None and is left alone.
pub fn seed(dir: &Path, entries: &[QuickLaunchEntry]) -> Option<Vec<String>> {
    if dir.exists() {
        return None;
    }
    if let Err(e) = std::fs::create_dir_all(dir) {
        log::warn!("quicklaunch: could not create {}: {e}", dir.display());
        return None;
    }
    let mut files = Vec::new();
    for e in entries {
        let file = unique_name(dir, &format!("{}.desktop", slug(&e.label)));
        let text = e
            .action
            .launch()
            .and_then(|l| apps::launcher_text(&e.label, e.icon.as_deref(), l));
        let Some(text) = text else {
            log::warn!(
                "quicklaunch: {:?} has a control character in its command",
                e.label
            );
            continue;
        };
        match std::fs::write(dir.join(&file), text) {
            Ok(()) => files.push(file),
            Err(e) => log::warn!("quicklaunch: could not write {file}: {e}"),
        }
    }
    Some(files)
}

/// A scan of the folder's buttons.
#[derive(Debug, Default)]
pub struct Scan {
    pub items: Vec<QuickItem>,
    /// A button that looks allowed to launch was read before the trust key, and shows refused
    /// until a scan with the key (`startread::quick_unkeyed`).
    pub unkeyed: bool,
}

/// The buttons in `dir`, sorted by file name; `terminal` wraps entries that want one, as the Programs menu does.
pub fn scan(dir: &Path, terminal: &str) -> Scan {
    try_scan(dir, terminal).unwrap_or_default()
}

/// The folder's order file ([`reprisefs::quicklaunch::read_order`]); Err when it is there and does
/// not read.
pub fn try_read_order(dir: &Path) -> std::io::Result<Option<Vec<String>>> {
    use std::io::ErrorKind::{InvalidData, NotFound};
    let text = match std::fs::read_to_string(dir.join(reprisefs::quicklaunch::ORDER)) {
        Err(e) if matches!(e.kind(), NotFound | InvalidData) => return Ok(None),
        read => read?,
    };
    let names = text.lines().map(str::trim).filter(|l| !l.is_empty());
    Ok(Some(names.map(str::to_string).collect()))
}

/// [`scan`], Err when the folder does not list.
pub fn try_scan(dir: &Path, terminal: &str) -> std::io::Result<Scan> {
    let rd = std::fs::read_dir(dir)?;
    let mut unkeyed = false;
    let mut items: Vec<QuickItem> = rd
        .flatten()
        .filter_map(|d| {
            let path = d.path();
            let file = path.file_name()?.to_str()?.to_string();
            let id = apps::DesktopId::from_file_name(&file)?;
            let (text, trust) = read(&path)?;
            let refused = match trust {
                Trust::Lost => Some(apps::Refusal::Unmarked),
                Trust::Unkeyed => Some(apps::Refusal::Unchecked),
                Trust::Launcher | Trust::Plain => None,
            };
            if let Some(why) = refused {
                unkeyed |= trust == Trust::Unkeyed;
                return lost(&text, &id, why).map(|entry| QuickItem {
                    file,
                    entry,
                    app: None,
                });
            }
            let entry = parse(&text, &id, terminal, trust == Trust::Launcher)?;
            let app = apps::parse_desktop(&text, &id);
            Some(QuickItem { file, entry, app })
        })
        .collect();
    items.sort_by(|a, b| a.file.cmp(&b.file));
    Ok(Scan { items, unkeyed })
}

/// The folder read again after it changed: its buttons and its order file.
#[derive(Debug)]
pub struct Reread {
    scan: Scan,
    order: Vec<String>,
}

/// Reads `dir` again; a folder that is gone has no buttons. Err when it does not list or its order
/// file does not read.
pub fn reread(dir: &Path, terminal: &str) -> std::io::Result<Reread> {
    let order = try_read_order(dir)?.unwrap_or_default();
    let scan = match try_scan(dir, terminal) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Scan::default(),
        scan => scan?,
    };
    Ok(Reread { scan, order })
}

impl Reread {
    pub fn unkeyed(&self) -> bool {
        self.scan.unkeyed
    }

    /// The buttons in the order file's order; a move of the compositor's own not yet written
    /// (`moved`) keeps the order `shown` has instead. Nothing is written: the order file is the
    /// truth, and one another program just wrote stands.
    pub fn buttons(self, shown: &[QuickItem], moved: bool) -> Vec<QuickItem> {
        let order = match moved {
            true => shown.iter().map(|q| q.file.clone()).collect(),
            false => self.order,
        };
        let mut items = self.scan.items;
        reprisefs::quicklaunch::apply_order(&mut items, &order, |q| &q.file);
        items
    }
}

/// How far a Quick Launch file is trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trust {
    /// It carries a valid trust marker ([`apps::read_trusted`]), as only a copy of a launcher
    /// the user allowed does.
    Launcher,
    /// Neither marker nor execute bit: a seeded button, a copy of a menu entry or a document
    /// shortcut.
    Plain,
    /// A launcher copy whose marker no longer holds ([`apps::looks_allowed`]).
    Lost,
    /// One that looks allowed, read before the trust key: refused until then, as not checked yet.
    Unkeyed,
}

/// The text of the Quick Launch file at `path`, and how far it is trusted. The trust key lives in
/// the state folder, so a scan takes it only once read (`apps::warm_key`).
fn read(path: &Path) -> Option<(String, Trust)> {
    let keyed = apps::read_trusted_cached(path);
    if let Ok(Some(text)) = keyed {
        return Some((text, Trust::Launcher));
    }
    let text = apps::read_desktop_file(path).ok()?;
    match (apps::looks_allowed(path), keyed) {
        (true, Ok(_)) => Some((text, Trust::Lost)),
        (true, Err(apps::NoKey)) => Some((text, Trust::Unkeyed)),
        (false, _) => Some((text, Trust::Plain)),
    }
}

/// The button of a launcher copy refused for `why`: it shows, and a click raises the error box
/// saying so. Nothing of it runs, its actions included.
fn lost(text: &str, id: &apps::DesktopId, why: apps::Refusal) -> Option<QuickLaunchEntry> {
    let entry = parse(text, id, "", false)?;
    let refused = apps::ExecRefused {
        name: entry.label.clone(),
        why: Box::new(why),
    };
    Some(QuickLaunchEntry {
        action: Action::Exec {
            argv: Err(refused),
            app: id.clone(),
            dir: None,
        },
        ..entry
    })
}

/// Put a shortcut for `src` in `dir`: a [runnable](as_is_text) `.desktop` file that [`parse`]
/// accepts is copied as is, a launcher with its marker, anything else gets a launcher built on
/// `apps::open_command_for`, which asks before it runs a launcher. Returns the new file's name.
pub fn add(dir: &Path, src: &Path) -> Option<String> {
    add_from(dir, src, &apps::default_dirs())
}

/// [`add`], with `app_dirs` the application folders.
fn add_from(dir: &Path, src: &Path, app_dirs: &[PathBuf]) -> Option<String> {
    let name = src.file_name()?.to_string_lossy().into_owned();
    if let Err(e) = std::fs::create_dir_all(dir) {
        log::warn!("quicklaunch: could not create {}: {e}", dir.display());
        return None;
    }
    let as_is = apps::DesktopId::from_file_name(&name)
        .and_then(|id| Some((id, as_is_text(src, dir, app_dirs)?)));
    let (file, text, launcher) = if let Some((id, read)) = as_is {
        let (text, launcher) = read.ok()?;
        if parse(&text, &id, "", launcher).is_none() {
            log::warn!("quicklaunch: {name} is not an application or action");
            return None;
        }
        (unique_name(dir, &name), text, launcher)
    } else {
        let icon = if src.is_dir() {
            "folder"
        } else {
            reprisefs::icons::icon_for_file(src)
        };
        let Some(cmd) = apps::open_command_for(src) else {
            log::warn!("quicklaunch: {} is not a UTF-8 path", src.display());
            return None;
        };
        let Some(text) = apps::launcher_text(&name, Some(icon), apps::Launch::Exec(&cmd)) else {
            log::warn!(
                "quicklaunch: {name:?} or {} cannot go in a launcher",
                src.display()
            );
            return None;
        };
        (
            unique_name(dir, &format!("{}.desktop", slug(&name))),
            text,
            false,
        )
    };
    let written = match launcher {
        true => apps::write_launcher(&dir.join(&file), &text),
        false => std::fs::write(dir.join(&file), text),
    };
    match written {
        Ok(()) => Some(file),
        Err(e) => {
            log::warn!("quicklaunch: could not write {file}: {e}");
            None
        }
    }
}

/// The read of the `.desktop` file `src` when it may become a button that runs its `Exec`, and
/// whether it is a launcher ([`read`]): the user allowed it to run ([`apps::read_trusted`]), or
/// it sits in one of `app_dirs` (or a folder below one) or in `dir` (Quick Launch's own). None
/// when it opens through a shortcut instead.
fn as_is_text(
    src: &Path,
    dir: &Path,
    app_dirs: &[PathBuf],
) -> Option<std::io::Result<(String, bool)>> {
    if let Some(text) = apps::read_trusted(src) {
        return Some(Ok((text, true)));
    }
    let entry = menu_entry_source(src, dir, app_dirs)?;
    Some(apps::read_desktop_file(&entry).map(|text| (text, false)))
}

/// What [`as_is_text`] reads for a `src` in one of `app_dirs` (or below one) or in `dir`: `src`
/// with its folder resolved, so a link swapped after this check cannot change what is read.
fn menu_entry_source(src: &Path, dir: &Path, app_dirs: &[PathBuf]) -> Option<PathBuf> {
    let real = |d: &Path| std::fs::canonicalize(d).ok();
    let name = src.file_name()?;
    let parent = src.parent().and_then(real)?;
    (real(dir).is_some_and(|d| d == parent) || apps::under_apps_dirs(app_dirs, &parent))
        .then(|| parent.join(name))
}

pub fn remove(dir: &Path, file: &str) {
    if let Err(e) = std::fs::remove_file(dir.join(file)) {
        log::warn!("quicklaunch: could not remove {file}: {e}");
    }
}

/// One `.desktop` file's button. A compositor action travels as `X-Reprise-Action=`. An
/// application entry runs the argument vector the Programs menu builds, or, read from a
/// `launcher` ([`read`]), the plan built from it at each launch ([`Action::LaunchFile`]). A launcher
/// holding `X-Reprise-Action` is no button, as only Reprise writes that key.
pub fn parse(
    text: &str,
    id: &apps::DesktopId,
    terminal: &str,
    launcher: bool,
) -> Option<QuickLaunchEntry> {
    use reprisefs::quicklaunch::ACTION_KEY;
    if launcher && apps::desktop_entry_kv(text).contains_key(ACTION_KEY) {
        return None;
    }
    let is_action = |a: &str| Action::from_parts(a, None).is_ok();
    Some(match reprisefs::quicklaunch::button(text, id, is_action)? {
        Button::App(app) if launcher => QuickLaunchEntry {
            label: app.name.clone(),
            icon: app.icon.clone(),
            action: Action::LaunchFile(Box::new(app)),
        },
        Button::App(app) => QuickLaunchEntry {
            action: Action::Exec {
                argv: apps::launch_argv(&app, terminal),
                app: app.id.clone(),
                dir: app.path.clone(),
            },
            label: app.name,
            icon: app.icon,
        },
        Button::Action { name, icon, action } => {
            let action = Action::from_parts(&action, None).ok()?;
            QuickLaunchEntry {
                label: name,
                icon,
                action,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        let base =
            std::env::temp_dir().join(format!("reprise-quick-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        base
    }

    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Starting the `Terminal=true` program htop of `text` in `terminal`.
    fn in_terminal(text: &str, terminal: &str) -> Action {
        let app = apps::parse_desktop(text, &"htop.desktop".parse().unwrap()).unwrap();
        let argv = apps::launch_argv(&app, terminal).unwrap();
        let argv: Vec<&str> = argv.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!((argv[0], argv[argv.len() - 1]), (terminal, "htop"));
        exec(&argv, "htop.desktop")
    }

    fn exec(argv: &[&str], app: &str) -> Action {
        Action::Exec {
            argv: Ok(argv.iter().map(Into::into).collect()),
            app: app.parse().unwrap(),
            dir: None,
        }
    }

    fn entry(label: &str, action: Action) -> QuickLaunchEntry {
        QuickLaunchEntry {
            label: label.into(),
            icon: Some("x".into()),
            action,
        }
    }

    #[test]
    fn a_pinned_program_goes_by_its_shown_name_and_a_launcher_or_renamed_pin_by_its_label() {
        let calc = |id: &str| {
            let text = "[Desktop Entry]\nType=Application\nName=Calculator\nExec=calc\n";
            apps::parse_desktop(text, &id.parse().unwrap()).unwrap()
        };
        let index = [
            calc("org.gnome.Calculator.desktop"),
            calc("reprise-calc.desktop"),
        ];
        let item = |app: Option<apps::AppEntry>| QuickItem {
            file: "a.desktop".into(),
            entry: entry("Calculator", exec(&["calc"], "a.desktop")),
            app,
        };
        assert_eq!(
            item(Some(index[0].clone())).name(&index),
            "Calculator (GNOME)"
        );
        assert_eq!(
            item(Some(index[1].clone())).name(&index),
            "Calculator (Reprise)"
        );
        let launcher = Some(calc("calculator.desktop"));
        assert_eq!(
            item(launcher).name(&index),
            "Calculator",
            "not in the index"
        );
        assert_eq!(item(None).name(&index), "Calculator");
        let renamed = QuickItem {
            entry: entry("Sums", exec(&["calc"], "a.desktop")),
            ..item(Some(index[0].clone()))
        };
        assert_eq!(renamed.name(&index), "Sums", "an edited label stays");
    }

    /// A file dropped in lands after the listed ones and leaves the order file alone, so an order
    /// written after it (Settings moving the new file up) is what a re-read shows. A move of our own not yet written keeps its order.
    #[test]
    fn a_reread_takes_the_order_file_and_never_writes_it() {
        let dir = fixture("reread");
        let _c = Cleanup(dir.clone());
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["a", "b", "x"] {
            let text = apps::launcher_text(f, None, apps::Launch::Exec(f)).unwrap();
            std::fs::write(dir.join(format!("{f}.desktop")), text).unwrap();
        }
        let order = |v: &[&str]| v.iter().map(|f| format!("{f}.desktop")).collect::<Vec<_>>();
        let files = |items: &[QuickItem]| items.iter().map(|q| q.file.clone()).collect::<Vec<_>>();
        reprisefs::quicklaunch::write_order(&dir, &order(&["a", "b"])).unwrap();
        let again = || reread(&dir, "foot").expect("the folder reads");
        let shown = again().buttons(&[], false);
        assert_eq!(files(&shown), order(&["a", "b", "x"]));
        reprisefs::quicklaunch::write_order(&dir, &order(&["a", "x", "b"])).unwrap();
        let shown = again().buttons(&shown, false);
        assert_eq!(files(&shown), order(&["a", "x", "b"]));
        assert_eq!(
            reprisefs::quicklaunch::read_order(&dir),
            Some(order(&["a", "x", "b"])),
            "the order Settings wrote stands"
        );
        let mut moved = shown.clone();
        moved.swap(0, 2);
        let kept = again().buttons(&moved, true);
        assert_eq!(files(&kept), order(&["b", "x", "a"]));
    }

    #[test]
    fn actions_and_commands_round_trip_through_desktop_files() {
        let t = apps::launcher_text(
            "Show Desktop",
            Some(crate::config::SEEDED_SHOW_DESKTOP),
            Action::ShowDesktop.launch().unwrap(),
        )
        .unwrap();
        assert!(t.contains("X-Reprise-Action=showdesktop\n"));
        let p = parse(&t, &"a.desktop".parse().unwrap(), "foot", false).unwrap();
        assert_eq!(
            p,
            entry("Show Desktop", Action::ShowDesktop)
                .with_icon(reprisekit::icontheme::SHOW_DESKTOP_ICON),
            "the seeded icon gives way to Reprise's own picture"
        );
        let mine = apps::launcher_text(
            "Show Desktop",
            Some("my-desk"),
            Action::ShowDesktop.launch().unwrap(),
        )
        .unwrap();
        let p = parse(&mine, &"a.desktop".parse().unwrap(), "foot", false).unwrap();
        assert_eq!(
            p.icon.as_deref(),
            Some("my-desk"),
            "an icon the user picked stays"
        );
        let t = apps::launcher_text("Files", None, apps::Launch::Exec("nautilus 100%")).unwrap();
        let p = parse(&t, &"b.desktop".parse().unwrap(), "foot", false).unwrap();
        assert_eq!(p.action, exec(&["nautilus", "100%"], "b.desktop"));
        assert_eq!(p.icon, None);
        let text = "[Desktop Entry]\nType=Application\nName=Top\nExec=htop\nTerminal=true\n";
        let p = parse(text, &"htop.desktop".parse().unwrap(), "foot", false).unwrap();
        assert_eq!(p.action, in_terminal(text, "foot"));
        assert!(
            parse(
                "[Desktop Entry]\nName=Nothing\n",
                &"n.desktop".parse().unwrap(),
                "foot",
                false
            )
            .is_none()
        );
    }

    impl QuickLaunchEntry {
        fn with_icon(mut self, icon: &str) -> Self {
            self.icon = Some(icon.into());
            self
        }
    }

    #[test]
    fn seed_writes_once_then_scan_add_and_remove_manage_the_folder() {
        let dir = fixture("seed");
        let _c = Cleanup(dir.clone());
        let entries = vec![
            entry("Show Desktop", Action::ShowDesktop),
            entry("Terminal", Action::Terminal),
        ];
        let files = seed(&dir, &entries).unwrap();
        assert_eq!(files, ["show-desktop.desktop", "terminal.desktop"]);
        assert_eq!(seed(&dir, &entries), None);
        let items = scan(&dir, "foot").items;
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].file, "show-desktop.desktop");
        assert_eq!(items[0].entry.action, Action::ShowDesktop);
        let doc = dir.join("Notes.txt");
        std::fs::write(&doc, "hi").unwrap();
        let added = add(&dir, &doc).unwrap();
        assert_eq!(added, "notes-txt.desktop");
        let again = add(&dir, &doc).unwrap();
        assert_eq!(again, "notes-txt (2).desktop");
        let items = scan(&dir, "foot").items;
        let notes = items.iter().find(|i| i.file == added).unwrap();
        assert_eq!(notes.entry.label, "Notes.txt");
        assert_eq!(notes.entry.icon.as_deref(), Some("text-x-generic"));
        assert_eq!(
            notes.entry.action,
            exec(&["xdg-open", &doc.to_string_lossy()], &added)
        );
        let sub = dir.join("Reports");
        std::fs::create_dir(&sub).unwrap();
        let added_dir = add(&dir, &sub).unwrap();
        assert_eq!(added_dir, "reports.desktop");
        let items = scan(&dir, "foot").items;
        let reports = items.iter().find(|i| i.file == added_dir).unwrap();
        assert_eq!(reports.entry.icon.as_deref(), Some("folder"));
        assert_eq!(
            reports.entry.action,
            exec(&["reprise-explorer", &sub.to_string_lossy()], &added_dir)
        );
        remove(&dir, &added_dir);
        std::fs::remove_dir(&sub).unwrap();
        let copied = add(&dir, &dir.join("terminal.desktop")).unwrap();
        assert_eq!(copied, "terminal (2).desktop");
        remove(&dir, &copied);
        remove(&dir, &again);
        assert_eq!(scan(&dir, "foot").items.len(), 3);
    }

    /// Pinning copies the app's `.desktop` file from an application folder into Quick Launch's,
    /// keeping its name and class so the app's windows find it; unpinning deletes the copy and nothing
    /// else.
    #[test]
    fn pin_copies_the_desktop_file_and_unpin_removes_it() {
        let src = fixture("pin-src");
        let _c = Cleanup(src.clone());
        std::fs::create_dir_all(&src).unwrap();
        let app = src.join("vscode.desktop");
        std::fs::write(
            &app,
            "[Desktop Entry]\nType=Application\nName=Code\nExec=code %F\nStartupWMClass=Code\n",
        )
        .unwrap();
        let dir = fixture("pin-dst");
        let _c2 = Cleanup(dir.clone());
        let file = add_from(&dir, &app, std::slice::from_ref(&src)).unwrap();
        assert_eq!(file, "vscode.desktop");
        let items = scan(&dir, "foot").items;
        assert_eq!(items.len(), 1);
        let pinned = items[0].app.as_ref().expect("an application entry");
        assert_eq!(pinned.startup_wm_class.as_deref(), Some("Code"));
        assert_eq!(crate::taskbar::pin_for(&items, "code", None), Some(0));
        remove(&dir, &file);
        assert!(scan(&dir, "foot").items.is_empty());
        assert!(app.exists(), "the source stays");
    }

    #[test]
    fn a_launcher_from_elsewhere_opens_it_until_launching_it_is_allowed() {
        let src = fixture("loose-src");
        let _c = Cleanup(src.clone());
        std::fs::create_dir_all(&src).unwrap();
        let invoice = src.join("Invoice.desktop");
        std::fs::write(
            &invoice,
            "[Desktop Entry]\nType=Application\nName=Invoice\nExec=sh -c true\n",
        )
        .unwrap();
        let dir = fixture("loose-dst");
        let _c2 = Cleanup(dir.clone());
        let apps_dir = fixture("loose-apps");
        let file = add_from(&dir, &invoice, std::slice::from_ref(&apps_dir)).unwrap();
        assert_eq!(file, "invoice-desktop.desktop");
        let items = scan(&dir, "foot").items;
        assert_eq!(
            items[0].entry.action,
            exec(&["xdg-open", &invoice.to_string_lossy()], &file),
            "opening it asks before it runs"
        );
        assert_eq!(items[0].entry.label, "Invoice.desktop");
        crate::harness::trust_launcher(&invoice);
        let file = add_from(&dir, &invoice, &[apps_dir]).unwrap();
        assert_eq!(file, "Invoice.desktop", "an allowed launcher is copied");
        assert!(
            apps::read_trusted(&dir.join(&file)).is_some(),
            "with its marker"
        );
        let copied = scan(&dir, "foot").items;
        let copied = copied.iter().find(|i| i.file == file).unwrap();
        let entry = copied.app.clone().expect("an application entry");
        assert_eq!(entry.exec_line, "sh -c true");
        assert_eq!(
            copied.entry.action,
            Action::LaunchFile(Box::new(entry)),
            "it runs its plan, built at launch"
        );
    }

    /// A copy of a menu entry runs as the Programs menu runs it, with none of a launcher's rules:
    /// in a terminal Reprise has no command form for, and through a link in a folder the user
    /// owns (a pipx tool in `~/.local/bin`).
    #[test]
    fn a_menu_entry_copy_runs_as_the_menu_runs_it() {
        let apps_dir = fixture("menu-apps");
        let _c = Cleanup(apps_dir.clone());
        let bin = apps_dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("real-tool"), "#!/bin/sh\n").unwrap();
        std::os::unix::fs::symlink(bin.join("real-tool"), bin.join("tool")).unwrap();
        let tool = bin.join("tool").to_string_lossy().into_owned();
        let top = apps_dir.join("htop.desktop");
        let text = "[Desktop Entry]\nType=Application\nName=Top\nExec=htop\nTerminal=true\n";
        std::fs::write(&top, text).unwrap();
        let linked = apps_dir.join("tool.desktop");
        let text = format!("[Desktop Entry]\nType=Application\nName=Tool\nExec={tool} --go\n");
        std::fs::write(&linked, text).unwrap();
        let dir = fixture("menu-dst");
        let _c2 = Cleanup(dir.clone());
        for src in [&top, &linked] {
            add_from(&dir, src, std::slice::from_ref(&apps_dir)).unwrap();
            let file = src.file_name().unwrap().to_string_lossy();
            assert!(apps::read_trusted(&dir.join(&*file)).is_none(), "no marker");
        }
        let items = scan(&dir, "kitty").items;
        let action = |file: &str| &items.iter().find(|i| i.file == file).unwrap().entry.action;
        assert_eq!(
            *action("htop.desktop"),
            in_terminal(&std::fs::read_to_string(&top).unwrap(), "kitty")
        );
        assert_eq!(
            *action("tool.desktop"),
            exec(&[&tool, "--go"], "tool.desktop")
        );
    }

    #[test]
    fn a_launcher_holding_a_built_in_action_is_no_button() {
        let text =
            "[Desktop Entry]\nType=Application\nName=Go\nExec=true\nX-Reprise-Action=showdesktop\n";
        let id = "go.desktop".parse().unwrap();
        assert!(parse(text, &id, "foot", false).is_some());
        assert_eq!(parse(text, &id, "foot", true), None);
    }

    #[test]
    fn a_launcher_in_a_folder_below_an_application_folder_is_copied() {
        let apps_dir = fixture("nested-apps");
        let _c = Cleanup(apps_dir.clone());
        let folder = apps_dir.join("wine/Programs/Test");
        std::fs::create_dir_all(&folder).unwrap();
        let app = folder.join("Test.desktop");
        std::fs::write(
            &app,
            "[Desktop Entry]\nType=Application\nName=Test\nExec=true\n",
        )
        .unwrap();
        let dir = fixture("nested-dst");
        let _c2 = Cleanup(dir.clone());
        assert_eq!(
            add_from(&dir, &app, &[apps_dir]).as_deref(),
            Some("Test.desktop")
        );
    }

    #[test]
    fn a_menu_entry_reached_through_a_link_is_read_below_the_resolved_folder() {
        let apps_dir = fixture("resolved-apps");
        let _c = Cleanup(apps_dir.clone());
        std::fs::create_dir_all(apps_dir.join("real")).unwrap();
        let outside = fixture("resolved-outside");
        let _c2 = Cleanup(outside.clone());
        std::fs::create_dir_all(&outside).unwrap();
        let drop = fixture("resolved-drop");
        let _c3 = Cleanup(drop.clone());
        std::fs::create_dir_all(&drop).unwrap();
        std::os::unix::fs::symlink(apps_dir.join("real"), drop.join("menu")).unwrap();
        std::os::unix::fs::symlink(&outside, drop.join("elsewhere")).unwrap();
        let dst = fixture("resolved-dst");
        let apps = std::slice::from_ref(&apps_dir);
        let resolved = std::fs::canonicalize(&apps_dir)
            .unwrap()
            .join("real/x.desktop");
        assert_eq!(
            menu_entry_source(&drop.join("menu/x.desktop"), &dst, apps),
            Some(resolved)
        );
        assert_eq!(
            menu_entry_source(&drop.join("elsewhere/x.desktop"), &dst, apps),
            None
        );
    }

    #[test]
    fn add_refuses_a_desktop_file_that_is_not_a_button() {
        let src = fixture("link-src");
        let _c = Cleanup(src.clone());
        std::fs::create_dir_all(&src).unwrap();
        let link = src.join("site.desktop");
        std::fs::write(
            &link,
            "[Desktop Entry]\nType=Link\nName=Site\nURL=https://example.org\n",
        )
        .unwrap();
        let dir = fixture("link-dst");
        let _c2 = Cleanup(dir.clone());
        assert_eq!(add_from(&dir, &link, std::slice::from_ref(&src)), None);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[test]
    fn a_fifo_named_desktop_is_skipped_by_scan_and_refused_by_add() {
        let dir = fixture("fifo");
        let _c = Cleanup(dir.clone());
        std::fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("pipe.desktop");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: `c` is a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert_eq!(scan(&dir, "foot").items, []);
        let other = fixture("fifo-dst");
        let _c2 = Cleanup(other.clone());
        assert_eq!(add_from(&other, &fifo, std::slice::from_ref(&dir)), None);
        assert_eq!(scan(&other, "foot").items, []);
    }
}
