//! XDG Autostart entry parsing and the text edits reprise-settings needs to hide or override one.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::apps::{
    desktop_entry_kv, escape_value, exec_argv, exec_text, label_value, split_list,
    strip_field_codes,
};

/// The app ids Reprise's own windowless helpers run under: the tray applets and the password and
/// network agents it starts at login. Ending one would take its tray icon or prompts away, so Task
/// Manager's End Task spares them and the compositor starts one again that ended unasked.
pub const HELPERS: [&str; 10] = [
    "reprise-bluetooth",
    "reprise-drives",
    "reprise-netagent",
    "reprise-network",
    "reprise-phone",
    "reprise-polkit",
    "reprise-power",
    "reprise-printers",
    "reprise-sound",
    "reprise-updates",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub exec: String,
    /// The `Exec=` value with escapes decoded and field codes kept, written
    /// back by `override_text` (re-serialising `exec` would turn `%%` into a
    /// field code and lose spacing inside quoted arguments).
    pub exec_line: String,
    /// Turned off, by `Hidden=true` or by GNOME's `X-GNOME-Autostart-enabled=false`.
    pub hidden: bool,
    pub only_show_in: Vec<String>,
    pub not_show_in: Vec<String>,
    pub try_exec: Option<String>,
    pub path: Option<PathBuf>,
    pub terminal: bool,
    /// `X-systemd-skip` or `X-GNOME-HiddenUnderSystemd` is true: the package ships a systemd user
    /// unit for the program, which may or may not start with this session ([`left_to_systemd`]).
    pub under_systemd: bool,
    pub user: bool,
    /// Listed from a user file that only stands in for the system entry of its id: a bare
    /// `Hidden=true` file or a marked override ([`override_text`]).
    pub stand_in: bool,
}

impl Entry {
    /// Whether the program it starts is gone ([`crate::apps::gone`]). Stats files, so off the event
    /// loop.
    pub fn gone(&self) -> bool {
        use crate::apps::{Installed, command_gone, split_exec};
        let argv = split_exec(&self.exec_line, |code| match code {
            'c' => vec![self.name.clone().into()],
            _ => Vec::new(),
        });
        command_gone(&argv, self.path.as_deref(), &Installed::here()).is_some()
    }
}

/// Whether a unit of the session starts `e`'s program, so autostart leaves it out: `e` is marked
/// [`Entry::under_systemd`] and its program, as `find` resolves it, is one of `unit_programs`.
pub fn left_to_systemd(
    e: &Entry,
    unit_programs: &HashSet<PathBuf>,
    find: impl Fn(&str) -> Option<PathBuf>,
) -> bool {
    e.under_systemd
        && exec_argv(&e.exec_line)
            .first()
            .and_then(|p| find(p))
            .is_some_and(|p| unit_programs.contains(&p))
}

/// `program` as an executable file: an absolute path, or a bare name looked up in `PATH`'s
/// directories. Symlinks are resolved, so it compares with a unit's canonical `ExecStart`.
pub fn find_program(program: &str) -> Option<PathBuf> {
    let is_executable = |p: &Path| {
        std::fs::metadata(p).is_ok_and(|m| {
            use std::os::unix::fs::PermissionsExt;
            m.is_file() && m.permissions().mode() & 0o111 != 0
        })
    };
    let p = Path::new(program);
    let found = if p.is_absolute() {
        Some(p.to_path_buf()).filter(|p| is_executable(p))
    } else {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|dir| dir.join(program))
            .find(|p| is_executable(p))
    }?;
    Some(std::fs::canonicalize(&found).unwrap_or(found))
}

pub fn desktop_names(xdg_current_desktop: Option<&str>) -> Vec<String> {
    let names: Vec<String> = xdg_current_desktop
        .unwrap_or("")
        .split(':')
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .collect();
    if names.is_empty() {
        vec!["reprise".to_string()]
    } else {
        names
    }
}

/// Whether a desktop entry with these `OnlyShowIn` and `NotShowIn` lists (empty: no such key)
/// belongs on a desktop announcing `desktops` ([`desktop_names`]).
pub fn shown_on(only_show_in: &[String], not_show_in: &[String], desktops: &[String]) -> bool {
    let named = |list: &[String]| list.iter().any(|d| desktops.contains(d));
    if !only_show_in.is_empty() {
        return named(only_show_in);
    }
    !named(not_show_in)
}

impl Entry {
    /// Whether this entry would start on a desktop announcing `desktops`:
    /// never when hidden, else `OnlyShowIn` / `NotShowIn` against any name.
    pub fn runs_on(&self, desktops: &[String]) -> bool {
        !self.hidden && shown_on(&self.only_show_in, &self.not_show_in, desktops)
    }

    pub fn runs_in(&self, desktop: &str) -> bool {
        self.runs_on(std::slice::from_ref(&desktop.to_string()))
    }

    /// A copy whose `OnlyShowIn` / `NotShowIn` let it start on `desktops`: `OnlyShowIn` gains the
    /// first name when it holds none of them, `NotShowIn` loses every one.
    pub fn admitted(&self, desktops: &[String]) -> Entry {
        let mut e = self.clone();
        if let Some(first) = desktops.first()
            && !e.only_show_in.is_empty()
            && !e.only_show_in.iter().any(|d| desktops.contains(d))
        {
            e.only_show_in.push(first.clone());
        }
        e.not_show_in.retain(|d| !desktops.contains(d));
        e
    }

    /// The argv that starts this entry, with no shell: `exec_line` split by
    /// [`exec_argv`], under `terminal -e` when the entry asks for one, refused as
    /// [`crate::apps::in_terminal`] and [`Entry::document`] refuse. A document shortcut runs
    /// outside it.
    pub fn argv(&self, terminal: &str) -> Result<Vec<OsString>, crate::apps::Refusal> {
        match self.document()? {
            None if self.terminal => crate::apps::in_terminal(terminal, self.command()),
            _ => Ok(self.command()),
        }
    }

    fn command(&self) -> Vec<OsString> {
        (exec_argv(&self.exec_line).into_iter())
            .map(OsString::from)
            .collect()
    }

    /// What it opens when it is a document shortcut ([`crate::apps::document_file`]).
    pub fn document(&self) -> Result<Option<crate::apps::Document>, crate::apps::Refusal> {
        crate::apps::document_file(&self.command(), self.path.as_deref())
    }
}

/// How a login, where nobody is there to answer a question, opens `doc`: a folder in Explorer, a
/// document in its type's default program, looked up from `globs` and `apps`, and a file the
/// system installed by `xdg-open`. None for a file whose own icon does anything else: starts a
/// program or launcher, asks first, mounts an image or offers Open With. Reads the file, so a host
/// asks it off its event loop.
pub fn opens_at_login(
    doc: &crate::apps::Document,
    globs: &crate::apps::MimeDb,
    apps: &[crate::apps::AppEntry],
    terminal: &str,
) -> Option<crate::props::Opening> {
    use crate::program::{Asked, Confirm, program};
    let bare = |argv| crate::props::Opening {
        argv,
        app: None,
        dir: None,
    };
    let file = doc.file.as_path();
    if file.is_dir() {
        return Some(bare(crate::apps::open_folder_argv(file)));
    }
    // Its real path, which only root can point elsewhere, and not the one that was named. A link
    // to it from a person's folder asks as its own icon does.
    if crate::program::installed(file)
        && let Ok(real) = std::fs::canonicalize(file)
    {
        return Some(bare(vec!["xdg-open".into(), real.into()]));
    }
    let meta = std::fs::metadata(file).ok().filter(|m| m.is_file())?;
    let mime = crate::apps::mime_of_file(globs, file)?;
    let app = crate::props::opener(file, Some(&mime), apps)?;
    let runs = program(file, &meta).is_some()
        || mime == "application/x-desktop"
        || crate::apps::DesktopId::has_suffix(&file.to_string_lossy())
        || crate::udisks::is_disk_image(&mime)
        || Asked::opening(file, Some(&mime), Some(app), Confirm::Ask).is_some();
    if runs {
        return None;
    }
    crate::props::open_document(doc, Some(&mime), app, terminal).ok()
}

/// `Hidden` and the `ShowIn` lists are kept so a settings page can toggle a
/// hidden entry. A `Hidden=true` file with no `Exec` is kept with an empty
/// command: it only deletes the system entry of its id (`merge`).
pub fn parse(id: &str, text: &str, user: bool) -> Option<Entry> {
    parse_in(id, text, user, reprisekit::i18n::ui_locales())
}

/// [`parse`] with the name in `locales` ([`crate::apps::localized`]).
fn parse_in(id: &str, text: &str, user: bool, locales: &[String]) -> Option<Entry> {
    let kv = desktop_entry_kv(text);
    let get = |k: &str| kv.get(k).map(|v| v.as_ref());
    if let Some(t) = get("Type")
        && t != "Application"
    {
        return None;
    }
    let hidden = get("Hidden") == Some("true") || get(GNOME_ENABLED) == Some("false");
    let exec_line = match get("Exec") {
        Some(e) => e.to_string(),
        None if hidden => String::new(),
        None => return None,
    };
    let exec = strip_field_codes(&exec_line);
    if exec.is_empty() && !hidden {
        return None;
    }
    Some(Entry {
        id: id.to_string(),
        name: crate::apps::localized(&kv, "Name", locales)
            .unwrap_or(id)
            .to_string(),
        exec,
        exec_line,
        hidden,
        only_show_in: split_list(get("OnlyShowIn")),
        not_show_in: split_list(get("NotShowIn")),
        try_exec: get("TryExec").filter(|s| !s.is_empty()).map(str::to_string),
        path: get("Path").filter(|s| !s.is_empty()).map(PathBuf::from),
        terminal: get("Terminal") == Some("true"),
        under_systemd: ["X-systemd-skip", "X-GNOME-HiddenUnderSystemd"]
            .iter()
            .any(|k| get(k) == Some("true")),
        user,
        stand_in: user && get("X-Reprise-Override") == Some("true"),
    })
}

fn read_dir(dir: &Path, user: bool) -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    paths.sort();
    paths
        .iter()
        .filter_map(|p| {
            let id = crate::apps::DesktopId::from_file_name(p.file_name()?.to_str()?)?;
            let text = crate::apps::read_desktop_file(p).ok()?;
            parse(id.stem(), &text, user)
        })
        .collect()
}

/// Every entry visible from `config_dirs` and `config_home`, each with
/// `autostart` appended, merged by id and sorted by name. Among the system
/// directories the first with an id wins; a user file shadows the system
/// file of the same id.
pub fn scan(config_dirs: &[PathBuf], config_home: &Path) -> Vec<Entry> {
    let mut system: Vec<Entry> = Vec::new();
    for dir in config_dirs {
        for e in read_dir(&dir.join("autostart"), false) {
            if !system.iter().any(|s| s.id == e.id) {
                system.push(e);
            }
        }
    }
    merge(system, read_dir(&config_home.join("autostart"), true))
}

/// Merge a system and a user entry list by id, the user copy winning,
/// sorted by name case-insensitively. A user file that only says
/// `Hidden=true` (no command) hides the system entry it shadows; with none
/// behind it, it lists nothing. A marked override with no system entry
/// behind it is the user's own.
pub fn merge(system: Vec<Entry>, user: Vec<Entry>) -> Vec<Entry> {
    let mut by_id: HashMap<String, Entry> = HashMap::new();
    for e in system {
        by_id.insert(e.id.clone(), e);
    }
    for mut e in user {
        if e.exec.is_empty() {
            if let Some(sys) = by_id.get_mut(&e.id) {
                sys.hidden = true;
                sys.user = true;
                sys.stand_in = true;
            }
            continue;
        }
        e.stand_in &= by_id.contains_key(&e.id);
        by_id.insert(e.id.clone(), e);
    }
    let mut entries: Vec<Entry> = by_id.into_values().collect();
    // Entries sharing a name break on their id: HashMap order changes
    // from run to run.
    entries.sort_by_cached_key(|e| (e.name.to_lowercase(), e.id.clone()));
    entries
}

/// The text of a user autostart entry named `label` running command line `cmd`; None when `cmd`
/// holds a control character. [`Entry::argv`] splits `cmd` without the launch plan, so any other
/// whitespace stays as written.
pub fn launcher_text(label: &str, cmd: &str) -> Option<String> {
    Some(format!(
        "[Desktop Entry]\nType=Application\nName={}\nExec={}\n",
        label_value(label),
        exec_text(cmd)?
    ))
}

pub fn override_text(e: &Entry) -> String {
    copy_text(e) + "X-Reprise-Override=true\n"
}

/// [`override_text`] without the `X-Reprise-Override` marker: a plain user file.
pub fn copy_text(e: &Entry) -> String {
    let mut out = format!(
        "[Desktop Entry]\nType=Application\nName={}\nExec={}\nHidden={}\n",
        escape_value(&e.name),
        escape_value(&e.exec_line),
        e.hidden
    );
    // A copy replaces the system entry outright, so the keys that gated it come along.
    if !e.only_show_in.is_empty() {
        out.push_str(&format!("OnlyShowIn={};\n", e.only_show_in.join(";")));
    }
    if !e.not_show_in.is_empty() {
        out.push_str(&format!("NotShowIn={};\n", e.not_show_in.join(";")));
    }
    if let Some(t) = &e.try_exec {
        out.push_str(&format!("TryExec={}\n", escape_value(t)));
    }
    if let Some(p) = &e.path {
        out.push_str(&format!("Path={}\n", escape_value(&p.to_string_lossy())));
    }
    if e.terminal {
        out.push_str("Terminal=true\n");
    }
    out
}

pub fn is_override(text: &str) -> bool {
    desktop_entry_kv(text)
        .get("X-Reprise-Override")
        .is_some_and(|v| v == "true")
}

/// The key GNOME's startup settings turn an entry off with, `false` for off.
const GNOME_ENABLED: &str = "X-GNOME-Autostart-enabled";

/// Rewrite `text`'s `[Desktop Entry]` `Hidden` line to `hidden`, or
/// insert one right after the header when absent. Showing also sets a
/// [`GNOME_ENABLED`] line that is there to `true`, so both desktops start the
/// entry. Idempotent, and leaves every other line (other groups, comments,
/// key order) untouched.
pub fn set_hidden(text: &str, hidden: bool) -> String {
    let text = set_key(text, "Hidden", Some(if hidden { "true" } else { "false" }));
    if hidden || !desktop_entry_kv(&text).contains_key(GNOME_ENABLED) {
        return text;
    }
    set_key(&text, GNOME_ENABLED, Some("true"))
}

/// [`set_hidden`] for the `OnlyShowIn` / `NotShowIn` lines, written from `e`'s lists; an empty list drops its line.
pub fn set_show_in(text: &str, e: &Entry) -> String {
    let value = |list: &[String]| (!list.is_empty()).then(|| format!("{};", list.join(";")));
    let text = set_key(text, "OnlyShowIn", value(&e.only_show_in).as_deref());
    set_key(&text, "NotShowIn", value(&e.not_show_in).as_deref())
}

/// The entry of `id` that `scan` would list from `config_dirs` alone, before any user file.
pub fn system_entry(config_dirs: &[PathBuf], id: &str) -> Option<Entry> {
    config_dirs.iter().find_map(|dir| {
        let text =
            crate::apps::read_desktop_file(&dir.join("autostart").join(format!("{id}.desktop")))
                .ok()?;
        parse(id, &text, false)
    })
}

fn set_key(text: &str, key: &str, value: Option<&str>) -> String {
    let had_trailing_newline = text.ends_with('\n');
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();

    let Some(header) = lines.iter().position(|l| l.trim() == "[Desktop Entry]") else {
        return text.to_string();
    };
    let group_end = lines[header + 1..]
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .map(|i| header + 1 + i)
        .unwrap_or(lines.len());

    let line = (header + 1..group_end).find(|&i| {
        lines[i]
            .split_once('=')
            .map(|(k, _)| k.trim() == key)
            .unwrap_or(false)
    });

    match (line, value) {
        (Some(i), Some(v)) => lines[i] = format!("{key}={v}"),
        (None, Some(v)) => lines.insert(header + 1, format!("{key}={v}")),
        (Some(i), None) => {
            lines.remove(i);
        }
        (None, None) => {}
    }

    let mut out = lines.join("\n");
    if had_trailing_newline {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helpers_are_the_login_entries_without_a_window_of_their_own() {
        const OPEN_WINDOWS: [&str; 2] = ["reprise-notes", "reprise-welcome"];
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/autostart");
        let mut ids: Vec<String> = (std::fs::read_dir(dir).unwrap())
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter_map(|n| crate::apps::DesktopId::from_file_name(&n))
            .map(|d| d.stem().to_string())
            .filter(|id| !OPEN_WINDOWS.contains(&id.as_str()))
            .collect();
        ids.sort();
        assert_eq!(ids, HELPERS);
    }

    fn write(dir: &Path, name: &str, text: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
    }

    fn tree(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("reprise-autostart-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn scan_reads_system_and_user_directories() {
        let root = tree("read");
        write(
            &root.join("etc/xdg/autostart"),
            "applet.desktop",
            "[Desktop Entry]\nName=Applet\nExec=applet\n",
        );
        write(
            &root.join("home/autostart"),
            "note.desktop",
            "[Desktop Entry]\nName=Note\nExec=note\n",
        );
        let found = scan(&[root.join("etc/xdg")], &root.join("home"));
        let ids: Vec<(&str, bool)> = found.iter().map(|e| (e.id.as_str(), e.user)).collect();
        assert_eq!(ids, vec![("applet", false), ("note", true)]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_lets_a_user_file_replace_a_system_one() {
        let root = tree("override");
        write(
            &root.join("etc/xdg/autostart"),
            "applet.desktop",
            "[Desktop Entry]\nName=Applet\nExec=/system/applet\n",
        );
        write(
            &root.join("home/autostart"),
            "applet.desktop",
            "[Desktop Entry]\nName=Applet\nExec=/user/applet\nHidden=true\n",
        );
        let found = scan(&[root.join("etc/xdg")], &root.join("home"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].exec, "/user/applet");
        assert!(found[0].hidden);
        assert!(found[0].user);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_user_hidden_file_without_exec_hides_the_system_entry() {
        let root = tree("hide-only");
        write(
            &root.join("etc/xdg/autostart"),
            "applet.desktop",
            "[Desktop Entry]\nName=Applet\nExec=/system/applet\n",
        );
        write(
            &root.join("etc/xdg/autostart"),
            "other.desktop",
            "[Desktop Entry]\nName=Other\nExec=/system/other\n",
        );
        write(
            &root.join("home/autostart"),
            "applet.desktop",
            "[Desktop Entry]\nHidden=true\n",
        );
        write(
            &root.join("home/autostart"),
            "gone.desktop",
            "[Desktop Entry]\nHidden=true\n",
        );
        let found = scan(&[root.join("etc/xdg")], &root.join("home"));
        let ids: Vec<(&str, &str, bool, bool)> = found
            .iter()
            .map(|e| (e.id.as_str(), e.exec.as_str(), e.hidden, e.user))
            .collect();
        assert_eq!(
            ids,
            vec![
                ("applet", "/system/applet", true, true),
                ("other", "/system/other", false, false),
            ],
            "the system applet is hidden and keeps its command; a hide-only file with nothing behind it lists nothing"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_takes_the_first_system_directory_that_has_an_id() {
        let root = tree("order");
        write(
            &root.join("first/autostart"),
            "applet.desktop",
            "[Desktop Entry]\nName=Applet\nExec=/first/applet\n",
        );
        write(
            &root.join("second/autostart"),
            "applet.desktop",
            "[Desktop Entry]\nName=Applet\nExec=/second/applet\n",
        );
        let found = scan(
            &[root.join("first"), root.join("second")],
            &root.join("home"),
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].exec, "/first/applet");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_ignores_files_that_are_not_desktop_scan() {
        let root = tree("skip");
        write(
            &root.join("etc/xdg/autostart"),
            "applet.desktop",
            "[Desktop Entry]\nName=Applet\nExec=applet\n",
        );
        write(&root.join("etc/xdg/autostart"), "notes.txt", "Exec=nope\n");
        write(
            &root.join("etc/xdg/autostart"),
            "link.desktop",
            "[Desktop Entry]\nType=Link\nExec=nope\n",
        );
        let found = scan(&[root.join("etc/xdg")], &root.join("home"));
        let ids: Vec<&str> = found.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["applet"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_tolerates_a_missing_directory() {
        let root = tree("missing");
        assert!(scan(&[root.join("nowhere")], &root.join("neither")).is_empty());
    }

    #[test]
    fn parse_reads_the_entry_group() {
        let text = "[Desktop Entry]\nType=Application\nName=Applet\nExec=/usr/bin/applet\nHidden=true\nOnlyShowIn=GNOME;KDE\nNotShowIn=XFCE\nTryExec=applet\n";
        let e = parse("applet", text, false).unwrap();
        assert_eq!(e.id, "applet");
        assert_eq!(e.name, "Applet");
        assert_eq!(e.exec, "/usr/bin/applet");
        assert!(e.hidden);
        assert_eq!(e.only_show_in, vec!["GNOME", "KDE"]);
        assert_eq!(e.not_show_in, vec!["XFCE"]);
        assert_eq!(e.try_exec.as_deref(), Some("applet"));
        assert!(!e.user);
    }

    #[test]
    fn an_entry_turned_off_in_gnome_is_off_and_turning_it_on_shows_it_to_both() {
        let text = "[Desktop Entry]\nExec=a\nX-GNOME-Autostart-enabled=false\nComment=x\n";
        let off = |text: &str| parse("a", text, true).unwrap().hidden;
        assert!(off(text));
        assert!(!off(&text.replace("false", "true")));
        let on = set_hidden(text, false);
        assert_eq!(
            on,
            "[Desktop Entry]\nHidden=false\nExec=a\nX-GNOME-Autostart-enabled=true\nComment=x\n"
        );
        assert!(!off(&on));
        assert!(off(&set_hidden(&on, true)));
    }

    #[test]
    fn an_entrys_name_is_in_the_ui_language() {
        let text = "[Desktop Entry]\nName=Applet\nName[de]=Helfer\nExec=applet\n";
        let name = |l: &str| {
            parse_in("applet", text, false, &[l.to_string()])
                .unwrap()
                .name
        };
        assert_eq!(name("de_DE.UTF-8"), "Helfer");
        assert_eq!(name("C"), "Applet");
    }

    #[test]
    fn parse_name_falls_back_to_id() {
        let text = "[Desktop Entry]\nExec=/usr/bin/applet\n";
        let e = parse("applet", text, true).unwrap();
        assert_eq!(e.name, "applet");
        assert!(e.user);
    }

    #[test]
    fn parse_strips_field_codes() {
        let text = "[Desktop Entry]\nExec=applet %f --flag %U %%\n";
        let e = parse("applet", text, false).unwrap();
        assert_eq!(e.exec, "applet --flag %");
    }

    #[test]
    fn parse_rejects_non_application_type() {
        let text = "[Desktop Entry]\nType=Link\nExec=applet\n";
        assert!(parse("applet", text, false).is_none());
    }

    #[test]
    fn parse_tolerates_missing_type() {
        let text = "[Desktop Entry]\nExec=applet\n";
        assert!(parse("applet", text, false).is_some());
    }

    #[test]
    fn parse_requires_exec() {
        let text = "[Desktop Entry]\nName=Applet\n";
        assert!(parse("applet", text, false).is_none());
    }

    #[test]
    fn an_entry_is_left_to_systemd_only_when_a_session_unit_runs_its_program() {
        let units: HashSet<PathBuf> = [PathBuf::from("/usr/bin/spice-vdagent")].into();
        let find = |p: &str| Some(Path::new("/usr/bin").join(p.trim_start_matches("/usr/bin/")));
        for key in ["X-systemd-skip", "X-GNOME-HiddenUnderSystemd"] {
            let marked = format!("[Desktop Entry]\nExec=spice-vdagent\n{key}=true\n");
            let e = parse("spice-vdagent", &marked, false).unwrap();
            assert!(
                left_to_systemd(&e, &units, find),
                "{key} with its unit in the session"
            );
            assert!(
                !left_to_systemd(&e, &HashSet::new(), find),
                "{key} with no unit of the session behind it starts"
            );
        }
        let unmarked = parse(
            "spice-vdagent",
            "[Desktop Entry]\nExec=/usr/bin/spice-vdagent\n",
            false,
        )
        .unwrap();
        assert!(
            !left_to_systemd(&unmarked, &units, find),
            "an unmarked entry starts"
        );
        let other = parse(
            "kwallet",
            "[Desktop Entry]\nExec=/usr/lib/pam_kwallet_init\nX-systemd-skip=true\n",
            false,
        )
        .unwrap();
        assert!(
            !left_to_systemd(&other, &units, find),
            "another program's unit is not its own"
        );
        let marked = parse(
            "spice-vdagent",
            "[Desktop Entry]\nExec=spice-vdagent\nX-systemd-skip=true\n",
            false,
        )
        .unwrap();
        assert!(
            !left_to_systemd(&marked, &units, |_| None),
            "a program not found starts as before"
        );
    }

    #[test]
    fn find_program_needs_an_executable_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("prog");
        std::fs::write(&file, "#!/bin/sh\n").unwrap();
        let path = file.to_str().unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(find_program(path), None, "a non-executable file");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert_eq!(
            find_program(link.to_str().unwrap()),
            Some(std::fs::canonicalize(&file).unwrap()),
            "a symlink resolves to its target"
        );
        assert_eq!(
            find_program(dir.path().to_str().unwrap()),
            None,
            "a directory"
        );
    }

    #[test]
    fn parse_ignores_keys_outside_the_entry_group() {
        let text = "[Desktop Entry]\nExec=applet\n\n[X-Other Group]\nExec=other\nHidden=true\n";
        let e = parse("applet", text, false).unwrap();
        assert_eq!(e.exec, "applet");
        assert!(!e.hidden);
    }

    #[test]
    fn runs_in_only_show_in() {
        let mut e = parse("a", "[Desktop Entry]\nExec=a\nOnlyShowIn=GNOME\n", false).unwrap();
        assert!(e.runs_in("GNOME"));
        assert!(!e.runs_in("KDE"));
        e.only_show_in.clear();
        assert!(e.runs_in("KDE"));
    }

    #[test]
    fn desktop_names_take_every_entry_or_reprise() {
        assert_eq!(
            desktop_names(Some("reprise:wlroots")),
            vec!["reprise", "wlroots"]
        );
        assert_eq!(desktop_names(Some("GNOME")), vec!["GNOME"]);
        assert_eq!(desktop_names(Some(":")), vec!["reprise"]);
        assert_eq!(desktop_names(None), vec!["reprise"]);
        let e = parse("a", "[Desktop Entry]\nExec=a\nOnlyShowIn=wlroots\n", false).unwrap();
        assert!(e.runs_on(&desktop_names(Some("reprise:wlroots"))));
        assert!(!e.runs_in("reprise"));
    }

    #[test]
    fn runs_in_not_show_in() {
        let e = parse("a", "[Desktop Entry]\nExec=a\nNotShowIn=reprise\n", false).unwrap();
        assert!(!e.runs_in("reprise"));
        assert!(e.runs_in("gnome"));
    }

    #[test]
    fn runs_in_never_true_when_hidden() {
        let e = parse("a", "[Desktop Entry]\nExec=a\nHidden=true\n", false).unwrap();
        assert!(!e.runs_in("reprise"));
    }

    #[test]
    fn merge_user_entry_replaces_system_entry_by_id() {
        let system = vec![parse("a", "[Desktop Entry]\nExec=/system/a\n", false).unwrap()];
        let user = vec![parse("a", "[Desktop Entry]\nExec=/user/a\nHidden=true\n", true).unwrap()];
        let merged = merge(system, user);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].exec, "/user/a");
        assert!(merged[0].hidden);
        assert!(merged[0].user);
    }

    #[test]
    fn merge_sorts_by_name_case_insensitively() {
        let system = vec![
            parse("b", "[Desktop Entry]\nName=banana\nExec=b\n", false).unwrap(),
            parse("c", "[Desktop Entry]\nName=cherry\nExec=c\n", false).unwrap(),
        ];
        let user = vec![parse("a", "[Desktop Entry]\nName=Apple\nExec=a\n", true).unwrap()];
        let merged = merge(system, user);
        let names: Vec<&str> = merged.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["Apple", "banana", "cherry"]);
    }

    #[test]
    fn override_text_matches_the_spec_format() {
        let e = parse(
            "a",
            "[Desktop Entry]\nName=Applet\nExec=/usr/bin/applet\nHidden=true\n",
            true,
        )
        .unwrap();
        assert_eq!(
            override_text(&e),
            "[Desktop Entry]\nType=Application\nName=Applet\nExec=/usr/bin/applet\nHidden=true\nX-Reprise-Override=true\n"
        );
    }

    #[test]
    fn override_text_keeps_the_show_in_and_try_exec_keys() {
        let text = "[Desktop Entry]\nName=A\nExec=app\nOnlyShowIn=reprise;GNOME;\n\
                    NotShowIn=KDE;\nTryExec=/usr/bin/app\n";
        let e = parse("a", text, false).unwrap();
        let again = parse("a", &override_text(&e), true).unwrap();
        assert_eq!(again.only_show_in, ["reprise", "GNOME"]);
        assert_eq!(again.not_show_in, ["KDE"]);
        assert_eq!(again.try_exec.as_deref(), Some("/usr/bin/app"));
        assert!(is_override(&override_text(&e)));
    }

    #[test]
    fn override_text_keeps_the_path_and_terminal_keys() {
        let text = "[Desktop Entry]\nName=A\nExec=app\nPath=/srv/my work\nTerminal=true\n";
        let e = parse("a", text, false).unwrap();
        let again = parse("a", &override_text(&e), true).unwrap();
        assert_eq!(again.path.as_deref(), Some(Path::new("/srv/my work")));
        assert!(again.terminal);
    }

    #[test]
    fn admitted_opens_the_fence_for_this_desktop_only() {
        let here = vec!["reprise".to_string()];
        let kde = parse("k", "[Desktop Entry]\nExec=k\nOnlyShowIn=KDE;\n", false).unwrap();
        let open = kde.admitted(&here);
        assert_eq!(open.only_show_in, ["KDE", "reprise"]);
        assert!(open.runs_on(&here));
        assert!(!open.runs_in("GNOME"), "still fenced off other desktops");

        let not = parse(
            "n",
            "[Desktop Entry]\nExec=n\nNotShowIn=reprise;GNOME;\n",
            false,
        )
        .unwrap();
        assert_eq!(not.admitted(&here).not_show_in, ["GNOME"]);

        let ours = parse("o", "[Desktop Entry]\nExec=o\nOnlyShowIn=reprise;\n", false).unwrap();
        assert_eq!(
            ours.admitted(&here),
            ours,
            "an entry that runs here is unchanged"
        );
    }

    #[test]
    fn a_login_opens_a_document_and_nothing_that_would_run_or_ask() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let globs = crate::apps::MimeDb::parse([
            "50:text/x-login-note:*.note\n50:application/x-ms-dos-executable:*.exe\n\
             50:application/x-desktop:*.desktop\n50:application/x-cd-image:*.iso\n",
        ]);
        let viewer = "[Desktop Entry]\nType=Application\nName=V\nExec=viewer %f\nMimeType=\
             text/x-login-note;application/x-ms-dos-executable;application/x-desktop;\
             application/x-cd-image;\n";
        let id = "login-viewer.desktop".parse().unwrap();
        let apps = [crate::apps::parse_desktop_any(viewer, &id).unwrap()];
        let opens = |name: &str, bytes: &[u8], mode: u32| {
            let file = t.path().join(name);
            std::fs::write(&file, bytes).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
            let doc = file.clone().into();
            opens_at_login(&doc, &globs, &apps, "foot").map(|o| (o.argv, file.into_os_string()))
        };
        let (argv, file) = opens("a b.note", b"n", 0o644).expect("a document opens");
        assert_eq!(argv, [OsString::from("viewer"), file]);
        assert!(
            opens("fat.note", b"n", 0o755).is_some(),
            "the execute bit alone makes no program"
        );
        for (name, bytes, mode) in [
            ("run.note", &b"#!/bin/sh\n"[..], 0o755),
            ("tool.note", b"\x7fELF", 0o755),
            ("setup.exe", b"MZ", 0o644),
            ("setup", b"MZ", 0o644),
            ("app.desktop", b"[Desktop Entry]\n", 0o644),
            ("disc.iso", b"", 0o644),
            ("untyped", b"n", 0o644),
        ] {
            assert_eq!(opens(name, bytes, mode), None, "{name}");
        }
        let gone = t.path().join("gone.note");
        assert_eq!(opens_at_login(&gone.into(), &globs, &apps, "foot"), None);
        let system = std::fs::canonicalize("/usr/bin/env").unwrap();
        let link = t.path().join("bin");
        std::os::unix::fs::symlink("/usr/bin", &link).unwrap();
        let open = opens_at_login(&link.join("env").into(), &globs, &apps, "foot");
        assert_eq!(
            open.map(|o| o.argv),
            Some(vec!["xdg-open".into(), system.into()]),
            "a program the system installed, by its real path"
        );
        let own = t.path().join("own");
        std::os::unix::fs::symlink("/usr/bin/env", &own).unwrap();
        assert_eq!(
            opens_at_login(&own.into(), &globs, &apps, "foot"),
            None,
            "a link in a person's folder is not the system's"
        );
    }

    #[test]
    fn copy_text_is_override_text_without_the_marker() {
        let e = parse(
            "a",
            "[Desktop Entry]\nName=A\nExec=a\nOnlyShowIn=KDE;\n",
            false,
        )
        .unwrap();
        assert_eq!(
            copy_text(&e),
            "[Desktop Entry]\nType=Application\nName=A\nExec=a\nHidden=false\nOnlyShowIn=KDE;\n"
        );
        assert!(!is_override(&copy_text(&e)));
        assert_eq!(
            override_text(&e),
            copy_text(&e) + "X-Reprise-Override=true\n"
        );
    }

    #[test]
    fn argv_wraps_a_terminal_entry_in_the_terminal() {
        let text = "[Desktop Entry]\nExec=top -d \"1 2\" %U 100%%\n";
        let plain = parse("a", text, false).unwrap();
        assert_eq!(plain.argv("foot").unwrap(), ["top", "-d", "1 2", "100%"]);
        assert_eq!(plain.path, None);
        let term = parse(
            "a",
            "[Desktop Entry]\nExec=top -d 1\nTerminal=true\n",
            false,
        )
        .unwrap();
        assert_eq!(
            term.argv("foot --app-id x").unwrap(),
            ["foot", "--app-id", "x", "-e", "top", "-d", "1"]
        );
    }

    #[test]
    fn a_terminal_entry_whose_lone_program_holds_equals_is_refused_under_konsole() {
        let text = "[Desktop Entry]\nExec=/opt/a=b/tool\nTerminal=true\n";
        let e = parse("a", text, false).unwrap();
        assert_eq!(e.argv("konsole"), Err(crate::apps::Refusal::Equals));
    }

    #[test]
    fn override_text_keeps_the_exec_line_verbatim() {
        let text = "[Desktop Entry]\nName=A\nExec=app \"a  b\" %U 100%%\n";
        let e = parse("a", text, true).unwrap();
        assert_eq!(e.exec, "app \"a  b\" 100%");
        assert!(override_text(&e).contains("\nExec=app \"a  b\" %U 100%%\n"));
        let again = parse("a", &override_text(&e), true).unwrap();
        assert_eq!(again.exec, e.exec);
        assert_eq!(again.exec_line, e.exec_line);
    }

    #[test]
    fn is_override_reads_the_marker() {
        assert!(is_override(
            "[Desktop Entry]\nExec=a\nX-Reprise-Override=true\n"
        ));
        assert!(!is_override("[Desktop Entry]\nExec=a\n"));
    }

    #[test]
    fn set_hidden_inserts_when_absent() {
        let text = "[Desktop Entry]\nType=Application\nExec=a\n";
        let out = set_hidden(text, true);
        assert_eq!(
            out,
            "[Desktop Entry]\nHidden=true\nType=Application\nExec=a\n"
        );
    }

    #[test]
    fn set_hidden_rewrites_when_present() {
        let text = "[Desktop Entry]\nExec=a\nHidden=false\nName=A\n";
        let out = set_hidden(text, true);
        assert_eq!(out, "[Desktop Entry]\nExec=a\nHidden=true\nName=A\n");
    }

    #[test]
    fn set_show_in_rewrites_only_the_fence_lines() {
        let text = "# mine\n[Desktop Entry]\nName=A\nOnlyShowIn=GNOME;\nExec=a\nNotShowIn=reprise;\nComment=keep\n\n[X-Other]\nOnlyShowIn=KDE;\n";
        let e = parse("a", text, true).unwrap();
        let open = e.admitted(&["reprise".to_string()]);
        assert_eq!(
            set_show_in(text, &open),
            "# mine\n[Desktop Entry]\nName=A\nOnlyShowIn=GNOME;reprise;\nExec=a\nComment=keep\n\n[X-Other]\nOnlyShowIn=KDE;\n",
            "an emptied list drops its line; other groups keep theirs"
        );
        let plain = parse("b", "[Desktop Entry]\nExec=b\n", true).unwrap();
        let fenced = Entry {
            only_show_in: vec!["reprise".into()],
            ..plain
        };
        assert_eq!(
            set_show_in("[Desktop Entry]\nExec=b\n", &fenced),
            "[Desktop Entry]\nOnlyShowIn=reprise;\nExec=b\n"
        );
    }

    #[test]
    fn system_entry_is_the_first_config_dir_holding_the_id() {
        let root = tree("system-entry");
        let (a, b) = (root.join("a"), root.join("b"));
        write(
            &a.join("autostart"),
            "x.desktop",
            "[Desktop Entry]\nType=Link\n",
        );
        write(
            &b.join("autostart"),
            "x.desktop",
            "[Desktop Entry]\nExec=from-b\n",
        );
        write(
            &a.join("autostart"),
            "y.desktop",
            "[Desktop Entry]\nExec=from-a\n",
        );
        write(
            &b.join("autostart"),
            "y.desktop",
            "[Desktop Entry]\nExec=from-b\n",
        );
        let dirs = [a, b];
        let exec = |id: &str| system_entry(&dirs, id).map(|e| e.exec);
        assert_eq!(
            exec("x").as_deref(),
            Some("from-b"),
            "an entry that does not parse is skipped, as in scan"
        );
        assert_eq!(exec("y").as_deref(), Some("from-a"));
        assert_eq!(exec("z"), None);
        assert!(!system_entry(&dirs, "y").unwrap().user);
    }

    #[test]
    fn set_hidden_is_idempotent() {
        let text = "[Desktop Entry]\nExec=a\n";
        let once = set_hidden(text, true);
        let twice = set_hidden(&once, true);
        assert_eq!(once, twice);
    }

    #[test]
    fn set_hidden_leaves_other_groups_and_comments_untouched() {
        let text = "# a comment\n[Desktop Entry]\nExec=a\n\n[X-Other]\nHidden=false\nFoo=bar\n";
        let out = set_hidden(text, true);
        assert_eq!(
            out,
            "# a comment\n[Desktop Entry]\nHidden=true\nExec=a\n\n[X-Other]\nHidden=false\nFoo=bar\n"
        );
    }
}
