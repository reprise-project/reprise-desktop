//! Application entries from freedesktop .desktop files: the Start menu,
//! Open With, and a window's icon by its app_id (the share picker).

use crate::mimetree::MimeTree;
use crate::program::{Held, held};
use reprisebus::mutex::lock;
use reprisekit::controls::openwith::Origin;
use reprisekit::tr;
use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::OsString;
use std::ops::Range;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppEntry {
    /// `Name` in the session's language ([`localized`]).
    pub name: String,
    /// `Name` as written, when `name` is a translation of it: search finds the entry by either.
    pub plain_name: Option<String>,
    /// `Exec=` as written, field codes and all: [`launch_argv`] and
    /// [`open_argv`] split it with no shell.
    pub exec_line: String,
    pub terminal: bool,
    pub id: DesktopId,
    /// A theme icon name or an absolute path.
    pub icon: Option<String>,
    pub startup_wm_class: Option<String>,
    pub categories: Vec<String>,
    pub mime_types: Vec<String>,
    /// False for `NoDisplay=true`: opens files and names a window's icon but
    /// stays out of the menus, launcher and Open With lists (unless it is
    /// the type's default or [`AppEntry::is_browsed`]).
    pub shown: bool,
    /// `Path=`: the folder its program starts in.
    pub path: Option<PathBuf>,
    /// The `[Desktop Action]`s `Actions=` lists, in its order: a jump list's tasks.
    pub actions: Vec<DesktopAction>,
    /// `DBusActivatable=true`: a start reaches its running instance over D-Bus ([`bus_start`]).
    pub dbus_activatable: bool,
    /// Snap from `X-SnapInstanceName`, Flatpak from `X-Flatpak`, AppImage from the id Add to
    /// Start Menu gives it: what tells it from a twin of its name ([`shown_name`]) when no maker
    /// can.
    pub origin: Option<Origin>,
    /// The file an [`AppEntry::is_added`] entry was made from, which tells it from others of its
    /// name.
    pub added_from: Option<PathBuf>,
}

/// A `[Desktop Action <id>]` group: one without a `Name` or `Exec` is left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopAction {
    pub id: String,
    /// `Name`, in the session's language where the file has it.
    pub name: String,
    pub icon: Option<String>,
    /// `Exec=` as written: [`action_argv`] splits it as [`launch_argv`] splits the entry's.
    pub exec_line: String,
}

impl AppEntry {
    /// The names search matches: `name`, then `plain_name`.
    pub fn search_names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.plain_name.as_deref())
    }

    /// The icon a list of programs shows it by: `Icon=`, or the one for programs without it.
    pub fn listed_icon(&self) -> &str {
        self.icon.as_deref().unwrap_or("application-x-executable")
    }

    pub fn in_category(&self, category: &str) -> bool {
        self.categories.iter().any(|c| c == category)
    }

    pub fn is_browsed(&self) -> bool {
        self.id.as_str().starts_with(BROWSED_PREFIX)
    }

    /// Whether Add to Start Menu wrote it for the user's own file ([`crate::startentry`]).
    pub fn is_added(&self) -> bool {
        self.id.stem().starts_with(crate::startentry::ID_PREFIX)
    }

    /// Whether it is offered for the types it names: a shown entry, or Reprise's own for Wine
    /// ([`crate::wine`]), which no menu lists.
    pub fn offered(&self) -> bool {
        self.shown || self.id == crate::wine::ID
    }

    /// Whether its command takes files: its `Exec=` holds `%f`, `%F`, `%u` or `%U`.
    pub fn takes_files(&self) -> bool {
        file_code(&self.exec_line).is_some()
    }

    /// Whether a file can be opened in it: its command takes files, or it starts an AppImage
    /// ([`crate::appimage::open_in`]).
    pub fn opens_files(&self) -> bool {
        self.takes_files() || crate::appimage::of_entry(self).is_some()
    }

    /// Whether one start of its command takes many files (`%F` or `%U`).
    pub fn takes_file_list(&self) -> bool {
        matches!(file_code(&self.exec_line), Some('F' | 'U'))
    }
}

const BROWSED_PREFIX: &str = "reprise-userapp-";

/// One piece of an `Exec=` line ([`pieces`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Piece<'a> {
    /// A double quote that opens or closes a quoted part.
    Quote,
    /// Whitespace between two arguments.
    Gap,
    /// Text of an argument, without the backslash that escapes it.
    Text(&'a str),
    /// `%` and this character.
    Code(char),
}

/// The pieces of the `Exec=` line `exec`, its string escapes already decoded, each with where it
/// stands and whether that is inside double quotes. Every reader of an `Exec=` line goes through
/// this, so a check of one sees the words a start runs. Inside quotes a backslash escapes `"`,
/// `` ` ``, `$` and `\` and is itself before anything else. Outside them it escapes any character
/// but `%`: a field code after one still counts, as in GLib. A lone `%` at the end is dropped.
fn pieces(exec: &str) -> impl Iterator<Item = (Range<usize>, bool, Piece<'_>)> {
    let mut quoted = false;
    let mut chars = exec.char_indices().peekable();
    std::iter::from_fn(move || {
        let (at, c) = chars.next()?;
        let within = quoted;
        let piece = match c {
            '"' => {
                quoted = !quoted;
                Piece::Quote
            }
            '%' => Piece::Code(chars.next()?.1),
            '\\' if !within && chars.next_if(|&(_, n)| n == '%').is_some() => {
                Piece::Code(chars.next()?.1)
            }
            '\\' => match chars.next() {
                Some((i, n)) => {
                    let escaped = !within || matches!(n, '"' | '`' | '$' | '\\');
                    let from = if escaped { i } else { at };
                    Piece::Text(&exec[from..i + n.len_utf8()])
                }
                None => Piece::Text("\\"),
            },
            c if c.is_whitespace() && !within => Piece::Gap,
            c => Piece::Text(&exec[at..at + c.len_utf8()]),
        };
        let end = chars.peek().map_or(exec.len(), |&(next, _)| next);
        Some((at..end, within, piece))
    })
}

/// Remove %-field codes ("%%" becomes "%"). Whitespace between arguments
/// collapses to one space; quoted or escaped it stays.
pub fn strip_field_codes(exec: &str) -> String {
    let mut out = String::with_capacity(exec.len());
    let mut pending_space = false;
    for (at, _, piece) in pieces(exec) {
        let kept = match piece {
            Piece::Gap => {
                pending_space = true;
                continue;
            }
            Piece::Code('%') => "%",
            Piece::Code(_) => continue,
            Piece::Quote => "\"",
            Piece::Text(_) => &exec[at],
        };
        if std::mem::take(&mut pending_space) && !out.is_empty() {
            out.push(' ');
        }
        out.push_str(kept);
    }
    out
}

/// `exec` as the argument vector the desktop-entry spec describes: split
/// on unquoted whitespace, double quotes group an argument, and a backslash
/// escapes as [`pieces`] says. Field codes are dropped and `%%` is a
/// percent. Not a shell line: `$HOME`, backticks and `;` are plain
/// characters.
pub fn exec_argv(exec: &str) -> Vec<String> {
    // Every byte comes from `exec`, so the lossy step never replaces one.
    split_exec(exec, |_| Vec::new())
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

/// `exec`'s first argument as [`exec_argv`] reads it, and the unparsed rest
/// of the line after it.
pub fn exec_program_and_rest(exec: &str) -> (String, &str) {
    let first = first_word(exec);
    let program = exec_argv(first).pop().unwrap_or_default();
    let exec = exec.trim_start();
    (program, exec[first.len()..].trim())
}

/// `exec`'s first argument as written, quotes and field codes kept.
pub(crate) fn first_word(exec: &str) -> &str {
    let exec = exec.trim_start();
    let gap = pieces(exec).find(|(.., piece)| *piece == Piece::Gap);
    gap.map_or(exec, |(at, ..)| &exec[..at.start])
}

/// A command line typed by hand as the `Exec=` line [`exec_argv`] reads the typed words from: a
/// backslash stands for itself, as in a path to a Windows program, but for one that escapes a
/// character inside quotes.
pub fn typed_command(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        match c {
            '"' => quoted = !quoted,
            '\\' if quoted => {
                let escaped = chars.next_if(|n| matches!(n, '"' | '`' | '$' | '\\'));
                out.push(escaped.unwrap_or('\\'));
            }
            '\\' => out.push('\\'),
            _ => {}
        }
    }
    out
}

/// `text` out of the pair of double or single quotes around the whole of it, `'\\''` inside single
/// ones being a quote. None without such a pair, or when `text` holds more than one.
pub fn unquoted(text: &str) -> Option<String> {
    let inside = |q: char| text.strip_prefix(q)?.strip_suffix(q);
    if let Some(inner) = inside('"') {
        return (!inner.contains('"')).then(|| inner.to_string());
    }
    let inner = inside('\'')?;
    let single = !inner.replace(r"'\''", "").contains('\'');
    single.then(|| inner.replace(r"'\''", "'"))
}

/// The absolute path `text`, typed by hand, names when it is read as one path: bare, spaces and
/// all, or [`unquoted`], with a leading `~` standing for `home` either way.
pub fn typed_path(text: &str, home: Option<&Path>) -> Option<PathBuf> {
    let text = text.trim();
    let word = unquoted(text).unwrap_or_else(|| text.to_string());
    let path = match (word.strip_prefix('~'), home) {
        (Some("" | "/"), Some(home)) => home.to_path_buf(),
        (Some(rest), Some(home)) if rest.starts_with('/') => {
            home.join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(word),
    };
    path.is_absolute().then_some(path)
}

/// `arg` written so [`exec_argv`] reads it back as one argument.
pub fn exec_quote(arg: &str) -> String {
    let arg = arg.replace('%', "%%");
    if !arg.is_empty() && !arg.contains(|c: char| c.is_whitespace() || "\"`$\\".contains(c)) {
        return arg;
    }
    let mut out = String::from("\"");
    for c in arg.chars() {
        if "\"`$\\".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// [`exec_argv`]'s splitting, with field code `%c` replaced by `field('c')`: one value goes
/// inside its argument, several stand as arguments of their own (`%i`), and none drops it, an
/// argument that was only the code going with it.
pub(crate) fn split_exec(
    exec: &str,
    mut field: impl FnMut(char) -> Vec<OsString>,
) -> Vec<OsString> {
    let mut argv = Vec::new();
    let mut arg = OsString::new();
    let mut have = false;
    for (.., piece) in pieces(exec) {
        match piece {
            Piece::Quote => have = true,
            Piece::Text(text) => {
                arg.push(text);
                have = true;
            }
            Piece::Code('%') => {
                arg.push("%");
                have = true;
            }
            Piece::Code(code) => {
                let mut values = field(code);
                if values.len() == 1 {
                    arg.push(values.remove(0));
                    have = true;
                } else if !values.is_empty() {
                    if have {
                        argv.push(std::mem::take(&mut arg));
                        have = false;
                    }
                    argv.extend(values);
                }
            }
            Piece::Gap => {
                if have {
                    argv.push(std::mem::take(&mut arg));
                    have = false;
                }
            }
        }
    }
    if have {
        argv.push(arg);
    }
    argv
}

/// The first file code (`f`, `F`, `u` or `U`) in `exec`'s arguments, None when it takes no file.
pub(crate) fn file_code(exec: &str) -> Option<char> {
    let mut first = None;
    split_exec(exec, |code| {
        if matches!(code, 'f' | 'F' | 'u' | 'U') {
            first.get_or_insert(code);
        }
        Vec::new()
    });
    first
}

/// The field codes the Desktop Entry spec names, deprecated ones included.
const FIELD_CODES: &str = "fFuUdDnNickvm";

/// Whether `exec` puts a field code inside a quoted argument, which the Desktop Entry spec
/// forbids: a shell given that argument would read a file's name as shell text.
pub(crate) fn quotes_a_field_code(exec: &str) -> bool {
    pieces(exec).any(|(_, quoted, piece)| {
        quoted && matches!(piece, Piece::Code(code) if FIELD_CODES.contains(code))
    })
}

/// Whether `exec`'s first argument holds a field code other than `%c`, whose value a launch plan
/// knows.
fn codes_its_program(exec: &str) -> bool {
    pieces(exec.trim_start())
        .take_while(|(.., piece)| *piece != Piece::Gap)
        .any(|(.., piece)| matches!(piece, Piece::Code(code) if !matches!(code, 'c' | '%')))
}

/// A desktop entry Reprise refuses to run: [`open_argv`] and [`launch_argv`] refuse a field code
/// inside quotes, [`LaunchPlan::of`] a launcher it can't plan. Its text is the message a host
/// shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecRefused {
    pub name: String,
    pub why: Box<Refusal>,
}

impl std::fmt::Display for ExecRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let why = self.why.why();
        f.write_str(&tr!("exec-refused", name = &*self.name, why = &*why))
    }
}

fn refuse_quoted_codes(entry: &AppEntry) -> Result<(), ExecRefused> {
    refuse_quoted(&entry.exec_line, &entry.id, &entry.name)
}

/// An AppImage's entry refused for a file: it takes none, and only a host that can ask its question
/// opens one in it ([`crate::appimage::open_in`]).
pub fn refuse_asking(entry: &AppEntry) -> Result<(), ExecRefused> {
    match crate::appimage::of_entry(entry) {
        None => Ok(()),
        Some(_) => Err(ExecRefused {
            name: entry.name.clone(),
            why: Box::new(Refusal::AsksFirst),
        }),
    }
}

/// `exec` refused as [`refuse_quoted_codes`] refuses an entry's, the box naming `name`.
fn refuse_quoted(exec: &str, id: &DesktopId, name: &str) -> Result<(), ExecRefused> {
    if quotes_a_field_code(exec) {
        log::warn!("{id}: Exec has a field code inside quotes; not run");
        return Err(ExecRefused {
            name: name.to_string(),
            why: Box::new(Refusal::Quoted),
        });
    }
    Ok(())
}

pub(crate) const DESKTOP_FILE_MAX: u64 = 64 * 1024;

/// The text of the `.desktop` file at `path`, following symlinks. Only a
/// regular file of at most 64 KiB is read, and the open does not block, so
/// a FIFO or device named `*.desktop` fails instead of hanging the caller.
pub fn read_desktop_file(path: &Path) -> std::io::Result<String> {
    let bytes = crate::ops::read_regular(path, DESKTOP_FILE_MAX)?;
    String::from_utf8(bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// A desktop entry's line under its name in a list: `GenericName`, else `Comment`, each
/// [`localized`], skipping one equal to `Name`; None when neither is left.
pub fn subtitle(text: &str) -> Option<String> {
    subtitle_in(text, reprisekit::i18n::ui_locales())
}

fn subtitle_in(text: &str, locales: &[String]) -> Option<String> {
    let kv = desktop_entry_kv(text);
    let get = |k: &str| {
        localized(&kv, k, locales)
            .map(str::trim)
            .filter(|v| !v.is_empty())
    };
    let name = get("Name");
    let line = ["GenericName", "Comment"]
        .into_iter()
        .find_map(|k| get(k).filter(|&l| Some(l) != name))?;
    Some(line.to_string())
}

pub fn parse_desktop(text: &str, id: &DesktopId) -> Option<AppEntry> {
    parse_desktop_in(text, id, reprisekit::i18n::ui_locales())
}

/// [`parse_desktop`] with names in `locales` ([`localized`]).
pub(crate) fn parse_desktop_in(text: &str, id: &DesktopId, locales: &[String]) -> Option<AppEntry> {
    parse_desktop_any_in(text, id, locales).filter(|e| e.shown)
}

/// [`parse_desktop`], keeping a `NoDisplay` entry with `shown` false: the
/// index [`scan`] builds holds those too, as programs that open files. An entry
/// `OnlyShowIn` / `NotShowIn` keeps off every name in `XDG_CURRENT_DESKTOP`, or
/// whose `TryExec` program is missing, is none.
pub fn parse_desktop_any(text: &str, id: &DesktopId) -> Option<AppEntry> {
    parse_desktop_any_in(text, id, reprisekit::i18n::ui_locales())
}

fn parse_desktop_any_in(text: &str, id: &DesktopId, locales: &[String]) -> Option<AppEntry> {
    let desktops =
        crate::autostart::desktop_names(std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref());
    parse_desktop_on(text, id, &desktops, locales, |p| {
        crate::autostart::find_program(p).is_some()
    })
}

/// The keys a localestring `key` is looked up under in `locale` (`lang_COUNTRY.ENCODING@MODIFIER`,
/// each part but `lang` optional), most specific first: `key[lang_COUNTRY@MODIFIER]`,
/// `key[lang_COUNTRY]`, `key[lang@MODIFIER]`, then `key[lang]`, as the Desktop Entry spec
/// orders them.
fn locale_keys(key: &str, locale: &str) -> Vec<String> {
    let (rest, modifier) = match locale.split_once('@') {
        Some((r, m)) => (r, Some(m)),
        None => (locale, None),
    };
    let rest = rest.split_once('.').map_or(rest, |(r, _)| r);
    let (lang, country) = match rest.split_once('_') {
        Some((l, c)) => (l, Some(c)),
        None => (rest, None),
    };
    let mut keys = Vec::new();
    if !lang.is_empty() {
        let mut tag = |t: String| keys.push(format!("{key}[{t}]"));
        if let (Some(c), Some(m)) = (country, modifier) {
            tag(format!("{lang}_{c}@{m}"));
        }
        if let Some(c) = country {
            tag(format!("{lang}_{c}"));
        }
        if let Some(m) = modifier {
            tag(format!("{lang}@{m}"));
        }
        tag(lang.to_string());
    }
    keys
}

/// `kv`'s localestring `key` in the UI `locales` ([`reprisekit::i18n::ui_locales`]), picked as
/// docs/i18n.md's "Desktop entries" says; None without the plain `key`.
pub fn localized<'a>(
    kv: &'a HashMap<&str, Cow<'_, str>>,
    key: &str,
    locales: &[String],
) -> Option<&'a str> {
    let plain = kv.get(key)?;
    for locale in locales {
        let own = (locale_keys(key, locale).iter())
            .filter_map(|k| kv.get(k.as_str()))
            .map(|v| v.trim())
            .find(|v| !v.is_empty());
        if own.is_some() {
            return own;
        }
        if english_ui(locale) {
            break;
        }
    }
    Some(plain)
}

/// An entry's `name` as every list, icon and title draws it, on one line: a space for the line
/// breaks and other control characters in it, which fonts draw as boxes. The joiners that
/// [`crate::names::shown_line`] drops stay, as some languages spell with them.
fn one_line(name: &str) -> String {
    if !name.contains(char::is_control) {
        return name.to_string();
    }
    let words = name.split(char::is_control).map(str::trim);
    let words: Vec<&str> = words.filter(|w| !w.is_empty()).collect();
    words.join(" ")
}

/// Whether the UI is English in `locale`: C, POSIX or language `en`.
fn english_ui(locale: &str) -> bool {
    reprisekit::i18n::is_posix(locale) || locale.split(['_', '.', '@']).next() == Some("en")
}

/// The actions `Actions=` (`list`) names, in its order, each from its `[Desktop Action <id>]`
/// group of `text`; an id listed twice counts once.
fn desktop_actions(text: &str, list: Option<&str>, locales: &[String]) -> Vec<DesktopAction> {
    let mut ids = split_list(list);
    let mut seen = std::collections::HashSet::new();
    ids.retain(|id| seen.insert(id.clone()));
    ids.into_iter()
        .filter_map(|id| {
            let kv = reprisexdg::keyfile::group(text, &format!("[Desktop Action {id}]"));
            let name = one_line(localized(&kv, "Name", locales).filter(|n| !n.is_empty())?);
            let exec_line = kv.get("Exec")?.trim().to_string();
            if exec_argv(&exec_line).is_empty() {
                return None;
            }
            let icon = kv.get("Icon").map(|v| v.trim()).filter(|v| !v.is_empty());
            Some(DesktopAction {
                id,
                name,
                icon: icon.map(str::to_string),
                exec_line,
            })
        })
        .collect()
}

/// The icon a Reprise entry wears under Reprise, ahead of `Icon`, which other desktops read.
pub const OWN_ICON_KEY: &str = "X-Reprise-Icon";

/// The icon an entry wears from its [`OWN_ICON_KEY`] and `Icon` values: the first not empty.
pub(crate) fn own_icon<'a>(own: Option<&'a str>, icon: Option<&'a str>) -> Option<&'a str> {
    [own, icon].into_iter().flatten().find(|s| !s.is_empty())
}

/// [`parse_desktop_any`] on a desktop announcing `desktops`, names in `locales` ([`localized`]),
/// `installed` saying whether a `TryExec` program is there.
fn parse_desktop_on(
    text: &str,
    id: &DesktopId,
    desktops: &[String],
    locales: &[String],
    installed: impl Fn(&str) -> bool,
) -> Option<AppEntry> {
    let kv = desktop_entry_kv(text);
    let get = |k: &str| kv.get(k).map(|v| v.as_ref());
    if get("Type") != Some("Application") {
        return None;
    }
    if get("Hidden") == Some("true") {
        return None;
    }
    let (only, not) = (split_list(get("OnlyShowIn")), split_list(get("NotShowIn")));
    if !crate::autostart::shown_on(&only, &not, desktops) {
        return None;
    }
    if get("TryExec")
        .map(str::trim)
        .is_some_and(|t| !t.is_empty() && !installed(t))
    {
        return None;
    }
    let plain_name = get("Name")?;
    let name = one_line(localized(&kv, "Name", locales)?);
    let exec_line = get("Exec")?.to_string();
    if exec_argv(&exec_line).is_empty() {
        return None;
    }
    Some(AppEntry {
        plain_name: (name != plain_name).then(|| plain_name.to_string()),
        name,
        exec_line,
        terminal: get("Terminal") == Some("true"),
        id: id.clone(),
        icon: own_icon(get(OWN_ICON_KEY), get("Icon")).map(str::to_string),
        startup_wm_class: get("StartupWMClass")
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        categories: split_list(get("Categories")),
        mime_types: split_list(get("MimeType")),
        shown: get("NoDisplay") != Some("true"),
        path: get("Path").filter(|s| !s.is_empty()).map(PathBuf::from),
        actions: desktop_actions(text, get("Actions"), locales),
        dbus_activatable: get("DBusActivatable") == Some("true"),
        origin: origin(id, &kv),
        added_from: get(crate::startentry::ADDED_FROM)
            .filter(|_| id.stem().starts_with(crate::startentry::ID_PREFIX))
            .map(PathBuf::from),
    })
}

/// How the entry `id` of `kv` was installed: Snap and Flatpak write their own key into every
/// entry.
fn origin(id: &DesktopId, kv: &HashMap<&str, Cow<'_, str>>) -> Option<Origin> {
    if id.stem().starts_with(crate::appimage::ID_PREFIX) {
        return Some(Origin::AppImage);
    }
    if id.stem().starts_with(crate::startentry::ID_PREFIX) {
        return None;
    }
    match (
        kv.contains_key("X-SnapInstanceName"),
        kv.contains_key("X-Flatpak"),
    ) {
        (true, _) => Some(Origin::Snap),
        (false, true) => Some(Origin::Flatpak),
        (false, false) => None,
    }
}

/// Shells and launchers that start the program named further down their command line. A command
/// through one takes no app id of its own.
pub const LAUNCHERS: &[&str] = &["env", "sh", "bash", "flatpak", "snap", "gtk-launch"];

/// Whether a command through `program` says nothing of the app it runs, for picking that app's
/// icon: one of [`LAUNCHERS`], another shell, an opener, a wrapper that starts the rest of its
/// command line (with other rights, priority or GPU, or in a scope) or an interpreter.
pub fn wraps(program: &str) -> bool {
    LAUNCHERS.contains(&program)
        || [
            "dash",
            "zsh",
            "fish",
            "xdg-open",
            "gio",
            "pkexec",
            "sudo",
            "doas",
            "run0",
            "nice",
            "ionice",
            "nohup",
            "setsid",
            "systemd-run",
            "uwsm",
            "app2unit",
            "flatpak-spawn",
            "firejail",
            "prime-run",
            "gamemoderun",
            "mangohud",
            "wine",
            "wine64",
            "python3",
            "python",
            "java",
        ]
        .contains(&program)
}

pub fn desktop_entry_kv(text: &str) -> HashMap<&str, Cow<'_, str>> {
    reprisexdg::keyfile::group(text, "[Desktop Entry]")
}

pub fn escape_value(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

/// `arg` as one argument of a command line: bare when every character is
/// plain to both the spec's word splitting and `sh`, else in double
/// quotes with `"`, `` ` ``, `$` and `\\` backslash-escaped. `exec_argv`
/// and `sh -c` both read that form back to `arg`.
pub fn exec_arg(arg: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "/._-+,:@%=".contains(c);
    if !arg.is_empty() && arg.chars().all(plain) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    for c in arg.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// Command line `cmd` as an `Exec=` value: `%` doubled so nothing reads as
/// a field code, then string-escaped. None when `cmd` holds a control
/// character or whitespace other than a space, which the launch plan
/// refuses to run.
pub fn exec_value(cmd: &str) -> Option<String> {
    plan::plain(cmd).then(|| exec_text(cmd)).flatten()
}

/// [`exec_value`] refusing only a control character, which the spec allows
/// in no string: for an autostart entry, which runs without the launch plan.
pub(crate) fn exec_text(cmd: &str) -> Option<String> {
    (!cmd.contains(char::is_control)).then(|| escape_value(&cmd.replace('%', "%%")))
}

/// Folder `dir` as a `Path=` value; None where [`exec_value`] refuses or not UTF-8.
pub fn path_value(dir: &Path) -> Option<String> {
    dir.to_str().filter(|d| plan::plain(d)).map(escape_value)
}

#[derive(Clone, Copy, Debug)]
pub enum Launch<'a> {
    Exec(&'a str),
    Action(&'a str),
}

/// The `.desktop` text of a launcher (shortcut or Quick Launch button).
/// Control characters are dropped from `Name` and `Icon` so a label cannot
/// add a key; a command holding one gives None (see [`exec_value`]).
pub fn launcher_text(label: &str, icon: Option<&str>, launch: Launch) -> Option<String> {
    let key = match launch {
        Launch::Exec(cmd) => format!("Exec={}\n", exec_value(cmd)?),
        Launch::Action(name) => format!("X-Reprise-Action={}\n", label_value(name)),
    };
    Some(launcher_head(label, icon) + &key)
}

fn launcher_head(label: &str, icon: Option<&str>) -> String {
    let mut s = format!(
        "[Desktop Entry]\nType=Application\nName={}\n",
        label_value(label)
    );
    if let Some(icon) = icon {
        s.push_str(&format!("Icon={}\n", label_value(icon)));
    }
    s
}

/// `exec`, an entry's `Exec=` line, as the `Exec=` value of a launcher to its program: a file code
/// standing as an argument of its own stays, as does a `%f` or `%u` inside an argument that needs
/// no quoting ([`glued_file_code`]), so the launcher opens files as the entry does; every other
/// field code names the entry the line came from and goes.
fn launcher_exec_value(exec: &str) -> Option<String> {
    let mut words = Vec::new();
    let mut rest = exec.trim_start();
    while !rest.is_empty() {
        let word = first_word(rest);
        match word {
            "%f" | "%F" | "%u" | "%U" => words.push(word.to_string()),
            _ if glued_file_code(word) => words.push(word.to_string()),
            _ => {
                for arg in exec_argv(word) {
                    words.push(exec_value(&exec_arg(&arg))?);
                }
            }
        }
        rest = rest[word.len()..].trim_start();
    }
    Some(words.join(" "))
}

/// Whether `word` of an `Exec=` line holds one `%f` or `%u` glued to text (`--open=%u`) and no
/// other field code, every other character one [`exec_arg`] leaves unquoted.
fn glued_file_code(word: &str) -> bool {
    let mut codes = 0;
    let mut chars = word.chars();
    while let Some(c) = chars.next() {
        match c {
            '%' => match chars.next() {
                Some('%') => {}
                Some('f' | 'u') => codes += 1,
                _ => return false,
            },
            c if c.is_alphanumeric() || "/._-+,:@=".contains(c) => {}
            _ => return false,
        }
    }
    codes == 1
}

/// [`launcher_text`] running program `app` as its entry does: its icon, `Exec=` keeping only its
/// file code ([`launcher_exec_value`]), `Terminal=` and `Path=` (left out when [`path_value`]
/// refuses it).
pub fn app_launcher_text(label: &str, app: &AppEntry) -> Option<String> {
    let exec = launcher_exec_value(&app.exec_line)?;
    let mut text = launcher_head(label, app.icon.as_deref()) + &format!("Exec={exec}\n");
    if app.terminal {
        text.push_str("Terminal=true\n");
    }
    if let Some(dir) = &app.path {
        match path_value(dir) {
            Some(dir) => text.push_str(&format!("Path={dir}\n")),
            None => log::info!(
                "{}: Path= {} left out of its shortcut",
                app.id,
                dir.display()
            ),
        }
    }
    Some(text)
}

/// The `.desktop` text of a web link: `Type=Link`, shown as `label`,
/// opening `url`. None when `url` holds a control character, which
/// could add a key.
pub fn link_text(label: &str, url: &str) -> Option<String> {
    link_text_with(label, url, "text-html")
}

/// [`link_text`] showing `icon`.
pub fn link_text_with(label: &str, url: &str, icon: &str) -> Option<String> {
    if url.contains(char::is_control) || icon.contains(char::is_control) {
        return None;
    }
    Some(format!(
        "[Desktop Entry]\nType=Link\nName={}\nIcon={}\nURL={}\n",
        label_value(label),
        escape_value(icon),
        escape_value(url)
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkEntry {
    pub name: String,
    pub url: String,
    pub icon: Option<String>,
}

pub fn parse_link(text: &str) -> Option<LinkEntry> {
    parse_link_in(text, reprisekit::i18n::ui_locales())
}

fn parse_link_in(text: &str, locales: &[String]) -> Option<LinkEntry> {
    let kv = desktop_entry_kv(text);
    let get = |k: &str| kv.get(k).map(|v| v.as_ref()).filter(|v| !v.is_empty());
    if get("Type") != Some("Link") {
        return None;
    }
    // Only a web page opens from a link: a `file:` or a program's own
    // scheme would hand xdg-open something other than a browser.
    let url = get("URL").filter(|u| crate::dropdata::is_web_url(u))?;
    Some(LinkEntry {
        name: Some(one_line(localized(&kv, "Name", locales)?)).filter(|n| !n.is_empty())?,
        url: url.to_string(),
        icon: get("Icon").map(str::to_string),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shortcut {
    App(AppEntry),
    Link(LinkEntry),
}

impl Shortcut {
    pub fn name(&self) -> &str {
        match self {
            Shortcut::App(a) => &a.name,
            Shortcut::Link(l) => &l.name,
        }
    }

    pub fn icon(&self) -> &str {
        match self {
            Shortcut::App(a) => a.icon.as_deref().unwrap_or("application-x-executable"),
            Shortcut::Link(l) => l.icon.as_deref().unwrap_or("text-html"),
        }
    }

    /// How it opens: a launcher as its plan says ([`LaunchPlan`]), a `Terminal=true` entry in the
    /// `terminal` command line, a web link in the browser. Stats the program's path, so a host asks
    /// it off its event loop.
    pub fn opening(&self, terminal: &str) -> Result<crate::props::Opening, ExecRefused> {
        Ok(match self {
            Shortcut::App(app) => launch_plan(app, terminal)?.opening(),
            Shortcut::Link(link) => crate::props::Opening {
                argv: vec!["xdg-open".into(), link.url.clone().into()],
                app: None,
                dir: None,
            },
        })
    }

    /// What it opens when it is a document shortcut ([`LaunchPlan::opens`]); None for any other or
    /// a launcher refused. Stats the program's path, so off the loop.
    pub fn opens(&self, terminal: &str) -> Option<Document> {
        match self {
            Shortcut::App(app) => launch_plan(app, terminal).ok()?.opens().cloned(),
            Shortcut::Link(_) => None,
        }
    }
}

/// What opening a file by its icon comes to ([`reached`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reached {
    /// This opens by what it is: the file asked about, or the file or folder its document shortcut
    /// names.
    File(Document),
    /// A shortcut the person allowed opens as itself, unasked.
    Shortcut(Result<crate::props::Opening, ExecRefused>),
}

/// The most document shortcuts that lead on to one another.
const MAX_SHORTCUTS: usize = 8;

/// What opening `at` reaches: `at`, or, for a launcher or link the person allowed
/// ([`shortcut_at`]), what its own icon opens. Reads the file, so a host asks it off its event
/// loop.
pub fn reached(mut at: Document, terminal: &str) -> Reached {
    for _ in 0..MAX_SHORTCUTS {
        let meta = std::fs::metadata(&at.file).ok();
        let Some(shortcut) = meta.and_then(|m| shortcut_at(&at.file, &m)) else {
            break;
        };
        match shortcut.opens(terminal) {
            Some(next) => at = next,
            None => return Reached::Shortcut(shortcut.opening(terminal)),
        }
    }
    Reached::File(at)
}

/// The shortcut the file at `path` is (`meta` followed through a symlink);
/// None for a file that shows as itself. Only a regular, executable,
/// trusted `.desktop` file is read ([`read_trusted`]): an archive restores the
/// execute bit but not the marker. One that cannot be read, or holds
/// neither a program nor a web link, is none, so it can still be deleted
/// or renamed.
pub fn shortcut_at(path: &Path, meta: &std::fs::Metadata) -> Option<Shortcut> {
    shortcut_text(path, meta).map(|(s, _)| s)
}

/// A launcher not allowed to launch yet, as read for the box that asks ([`launchable`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unlaunched {
    pub entry: AppEntry,
    /// SHA-256 of the bytes `entry` was parsed from, which Allow Launching marks only while the
    /// file still holds them ([`allow_shown`]).
    pub digest: [u8; 32],
    /// Read again by Allow Launching because the file held other bytes than the box showed.
    pub changed: bool,
    /// It holds `X-Reprise-Action`, a key only Reprise writes, which a Quick Launch copy of it
    /// would run as a built-in action.
    pub builtin: bool,
}

/// The [`Unlaunched`] the `.desktop` text `text` of desktop id `id` is, when it holds a program
/// the menus would show.
pub(crate) fn unlaunched(text: &str, id: &DesktopId) -> Option<Unlaunched> {
    use sha2::Digest;
    let entry = parse_desktop(text, id)?;
    let digest = sha2::Sha256::digest(text.as_bytes()).into();
    Some(Unlaunched {
        entry,
        digest,
        changed: false,
        builtin: desktop_entry_kv(text).contains_key(crate::quicklaunch::ACTION_KEY),
    })
}

/// What opening a file finds of a program `.desktop` file that is not a launcher yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launchable {
    /// Not one: it opens as a file.
    No,
    /// Allow Launching applies to it, as read here.
    Asks(Box<Unlaunched>),
    /// A program entry Allow Launching refuses: a symlink, a file name no desktop id takes, or one
    /// the menus would not show (its program missing, hidden, or meant for another desktop).
    Refused,
}

/// What the `.desktop` file at `path` is to Allow Launching ([`Launchable`]); a launcher already
/// ([`shortcut_at`]) is [`Launchable::No`]. Reads the file, so a host asks it off its event loop.
pub fn launchable(path: &Path) -> Launchable {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy()) else {
        return Launchable::No;
    };
    if !DesktopId::has_suffix(&name) {
        return Launchable::No;
    }
    let id = DesktopId::from_file_name(&name);
    if std::fs::metadata(path).is_ok_and(|m| shortcut_at(path, &m).is_some()) {
        return Launchable::No;
    }
    let Ok(text) = read_desktop_file(path) else {
        return Launchable::No;
    };
    if desktop_entry_kv(&text).get("Type").map(|t| t.as_ref()) != Some("Application") {
        return Launchable::No;
    }
    let link = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    match id.and_then(|id| unlaunched(&text, &id)) {
        Some(u) if !link => Launchable::Asks(Box::new(u)),
        _ => Launchable::Refused,
    }
}

/// [`shortcut_at`] with the text it was parsed from.
pub(crate) fn shortcut_text(path: &Path, meta: &std::fs::Metadata) -> Option<(Shortcut, String)> {
    use std::os::unix::fs::PermissionsExt;
    let file_name = path.file_name()?.to_string_lossy();
    let id = DesktopId::from_file_name(&file_name)?;
    if !meta.is_file() || meta.len() > DESKTOP_FILE_MAX || meta.permissions().mode() & 0o111 == 0 {
        return None;
    }
    let text = read_trusted(path)?;
    let shortcut = parse_desktop(&text, &id)
        .map(Shortcut::App)
        .or_else(|| parse_link(&text).map(Shortcut::Link))?;
    Some((shortcut, text))
}

/// Write launcher `text` to a new file at `path`, mode 0755 and
/// trusted ([`set_trusted`]), as the desktop shows a launcher only while both.
/// An existing `path` is `AlreadyExists`; a file system without `user.`
/// xattrs fails and leaves no file behind.
pub fn write_launcher(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o755)
        .open(path)?;
    let written = file
        .write_all(text.as_bytes())
        .and_then(|()| mark_written(&file, text.as_bytes()));
    if written.is_err() {
        let _ = std::fs::remove_file(path);
    }
    written
}

/// Write link file `text` as `label.desktop` in `dir`, numbered past a taken name, and mark it
/// executable and trusted; a failed write leaves no file. Where that cannot be set (no `user.`
/// xattrs) the file stays as a plain `.desktop` file, which runs nothing. Returns its path.
pub fn write_link(dir: &Path, label: &str, text: &str) -> std::io::Result<PathBuf> {
    write_link_then(dir, label, text, |_| {})
}

/// [`write_link`], `written` run on its path between the write and the marking.
fn write_link_then(
    dir: &Path,
    label: &str,
    text: &str,
    written: impl FnOnce(&Path),
) -> std::io::Result<PathBuf> {
    use std::io::Write;
    let (mut file, dest) = crate::ops::create_new_numbered(dir, &format!("{label}.desktop"))?;
    if let Err(e) = file.write_all(text.as_bytes()) {
        let _ = std::fs::remove_file(&dest);
        return Err(e);
    }
    written(&dest);
    if let Err(e) = allow_written(&file, text.as_bytes()) {
        log::info!("{}: kept as a plain file: {e}", dest.display());
    }
    Ok(dest)
}

/// The desktop entry for `program`, a program file picked by path (Open
/// With's Browse...), so a file type can have it as default:
/// `reprise-userapp-<file name>.desktop` in the user's applications folder.
/// `NoDisplay=true` keeps it out of the menus, though Open With lists it
/// for its types ([`open_with`]). An existing entry for the same program is
/// reused, `mime` added to its types.
pub fn program_entry(program: &Path, mime: Option<&str>) -> std::io::Result<AppEntry> {
    let dir = user_applications_dir().ok_or_else(|| std::io::Error::other("no home directory"))?;
    program_entry_in(&dir, program, mime)
}

/// [`program_entry`] in applications folder `dir`. A path that is not
/// absolute UTF-8, or holds a control character, is refused. A name
/// taken by an entry for another program gets `-2`, `-3`, ... after it.
pub fn program_entry_in(
    dir: &Path,
    program: &Path,
    mime: Option<&str>,
) -> std::io::Result<AppEntry> {
    let refuse = |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, why.to_string());
    let prog = program
        .to_str()
        .filter(|_| program.is_absolute())
        .ok_or_else(|| refuse("not an absolute UTF-8 path"))?;
    // An AppImage's opens it as its Start menu entry does, so its question comes first.
    let (opener, code) = match crate::appimage::is_image(program) {
        true => ("xdg-open ", ""),
        false => ("", " %f"),
    };
    let exec = exec_value(&format!("{opener}{}", exec_arg(prog)))
        .map(|exec| format!("{exec}{code}"))
        .ok_or_else(|| refuse("a character Exec cannot hold"))?;
    let name = program
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let entry_text = |mimes: &[String]| {
        let mut text = format!(
            "[Desktop Entry]\nType=Application\nName={}\nIcon=application-x-executable\n\
             Exec={exec}\nNoDisplay=true\n",
            label_value(&name)
        );
        if !mimes.is_empty() {
            text.push_str(&format!("MimeType={};\n", mimes.join(";")));
        }
        text
    };
    let mime = mime
        .filter(|m| m.chars().all(|c| c.is_ascii_graphic() && c != ';'))
        .map(str::to_string);
    let text = entry_text(mime.as_slice());
    let stem: String = name
        .chars()
        .map(|c| match c {
            c if c.is_ascii_alphanumeric() || "._-".contains(c) => c,
            _ => '_',
        })
        .collect();
    std::fs::create_dir_all(dir)?;
    for n in 1..100 {
        let id = match n {
            1 => format!("{BROWSED_PREFIX}{stem}.desktop"),
            n => format!("{BROWSED_PREFIX}{stem}-{n}.desktop"),
        };
        let id = DesktopId::from_file_name(&id).ok_or_else(|| refuse("a name too long"))?;
        let fresh =
            parse_desktop_any(&text, &id).ok_or_else(|| refuse("an entry that does not parse"))?;
        let path = dir.join(id.as_str());
        match read_desktop_file(&path) {
            Ok(old) => {
                if let Some(e) =
                    parse_desktop_any(&old, &id).filter(|e| e.exec_line == fresh.exec_line)
                {
                    let Some(m) = mime.filter(|m| !e.mime_types.contains(m)) else {
                        return Ok(e);
                    };
                    let mut mimes = e.mime_types;
                    mimes.push(m);
                    let text = entry_text(&mimes);
                    crate::ops::write_atomic(&path, text.as_bytes())?;
                    return parse_desktop_any(&text, &id)
                        .ok_or_else(|| refuse("an entry that does not parse"));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                crate::ops::write_atomic(&path, text.as_bytes())?;
                return Ok(fresh);
            }
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other(
        "every entry name for the program is taken",
    ))
}

pub(crate) fn label_value(v: &str) -> String {
    escape_value(&v.replace(char::is_control, ""))
}

/// Launcher text `text` renamed to `name`: the `[Desktop Entry]` group's
/// first `Name=` takes `name` (see [`label_value`]); any other `Name=` and
/// every `Name[xx]=` in that group go. Other lines stay byte for byte.
pub fn with_name(text: &str, name: &str) -> String {
    let mut out = String::with_capacity(text.len() + name.len());
    let mut in_entry = false;
    let mut done = false;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let trimmed = body.trim();
        if trimmed.starts_with('[') {
            in_entry = trimmed == "[Desktop Entry]";
        } else if in_entry && !trimmed.starts_with('#') {
            let key = trimmed.split_once('=').map(|(k, _)| k.trim());
            if key.is_some_and(|k| k.starts_with("Name[")) {
                continue;
            }
            if key == Some("Name") {
                if !done {
                    done = true;
                    out.push_str("Name=");
                    out.push_str(&label_value(name));
                    out.push_str(&line[body.len()..]);
                }
                continue;
            }
        }
        out.push_str(line);
    }
    out
}

/// Launcher text `text` with each `Name=` and `Name[xx]=` of its `[Desktop Entry]` group
/// [`tagged`](reprisekit::controls::openwith::tagged) with `tell`, so its translations stay. Other
/// lines stay byte for byte.
pub fn with_tell(text: &str, tell: &str) -> String {
    let tell = label_value(tell);
    let mut out = String::with_capacity(text.len() + tell.len());
    let mut in_entry = false;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let trimmed = body.trim();
        if trimmed.starts_with('[') {
            in_entry = trimmed == "[Desktop Entry]";
        } else if in_entry
            && !trimmed.starts_with('#')
            && let Some((key, value)) = (trimmed.split_once('=')).map(|(k, v)| (k.trim(), v.trim()))
            && (key == "Name" || key.starts_with("Name["))
            && !value.is_empty()
        {
            out.push_str(key);
            out.push('=');
            out.push_str(&reprisekit::controls::openwith::tagged(value, &tell));
            out.push_str(&line[body.len()..]);
            continue;
        }
        out.push_str(line);
    }
    out
}

pub fn set_launcher_name(path: &Path, name: &str) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    if name.replace(char::is_control, "").trim().is_empty() {
        return Err(Error::new(ErrorKind::InvalidInput, "empty name"));
    }
    rewrite_launcher(path, |old| with_name(old, name))
}

/// Replace the launcher at `path` with `edit` of its text, read once ([`read_trusted`]), through
/// a temp file renamed over it; a symlinked launcher becomes a copy of its target.
pub(crate) fn rewrite_launcher(
    path: &Path,
    edit: impl FnOnce(&str) -> String,
) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind, Write};
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)?.permissions().mode() & 0o7777;
    if path.file_name().is_none() {
        return Err(Error::new(ErrorKind::InvalidInput, "no file name"));
    }
    let (old, trusted) = match read_trusted(path) {
        Some(text) => (text, true),
        None => (read_desktop_file(path)?, false),
    };
    let text = edit(&old);
    if text == old {
        return Ok(());
    }
    let (mut file, tmp) =
        crate::ops::create_temp_beside(path, Some(std::fs::Permissions::from_mode(mode)))?;
    let written = (|| {
        file.write_all(text.as_bytes())?;
        if trusted {
            mark_written(&file, text.as_bytes())?;
        }
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

fn opener(is_dir: bool) -> &'static str {
    if is_dir {
        "reprise-explorer"
    } else {
        "xdg-open"
    }
}

pub const DEFAULT_TERMINAL: &str = "reprise-terminal";

/// None when `path` is not UTF-8, which no `Exec=` line can hold.
pub fn open_command_for(path: &Path) -> Option<String> {
    open_command_as(path, path.is_dir())
}

/// [`open_command_for`] for a path already known to be a folder or not.
pub fn open_command_as(path: &Path, is_dir: bool) -> Option<String> {
    Some(command_line(&[opener(is_dir), path.to_str()?]))
}

pub fn command_line<S: AsRef<str>>(argv: &[S]) -> String {
    let quoted: Vec<String> = argv.iter().map(|a| exec_arg(a.as_ref())).collect();
    quoted.join(" ")
}

pub fn open_argv_for(path: &Path) -> Vec<OsString> {
    vec![opener(path.is_dir()).into(), path.into()]
}

/// Explorer on `dir`, for a caller that already knows it is a folder.
pub fn open_folder_argv(dir: &Path) -> Vec<OsString> {
    vec!["reprise-explorer".into(), dir.into()]
}

/// Explorer on the folder `path` sits in, with `path` selected.
pub fn open_location_argv(path: &Path) -> Vec<OsString> {
    vec!["reprise-explorer".into(), "--select".into(), path.into()]
}

/// Explorer's Properties sheet for `path`.
pub fn properties_argv(path: &Path) -> Vec<OsString> {
    vec![
        "reprise-explorer".into(),
        "--properties".into(),
        path.into(),
    ]
}

/// A desktop entry list value's items: split on `;`, where `\;` is a `;` inside an item.
pub fn split_list(v: Option<&str>) -> Vec<String> {
    let mut items = Vec::new();
    let mut item = String::new();
    let mut chars = v.unwrap_or_default().chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(';') => item.push(';'),
                Some(other) => {
                    item.push('\\');
                    item.push(other);
                }
                None => item.push('\\'),
            },
            ';' => items.push(std::mem::take(&mut item)),
            c => item.push(c),
        }
    }
    items.push(item);
    items
        .iter()
        .map(|i| i.trim())
        .filter(|i| !i.is_empty())
        .map(str::to_string)
        .collect()
}

/// The MIME type of `path` for Open With: `inode/directory` for a folder,
/// otherwise `db`'s glob match on its name, or None when nothing matches.
pub fn mime_of_in(db: &MimeDb, path: &Path) -> Option<String> {
    if path.is_dir() {
        return Some("inode/directory".into());
    }
    let name = path.file_name()?.to_string_lossy();
    db.mime_of_name(&name)
}

/// [`mime_of_in`], with a file whose name has neither a type nor an extension typed by its
/// contents: `text/plain` when it reads as text. Reads the file, so a host asks it off its event
/// loop.
pub fn mime_of_file(db: &MimeDb, path: &Path) -> Option<String> {
    mime_of_in(db, path).or_else(|| {
        let text = path.extension().is_none() && crate::program::reads_as_text(path);
        text.then(|| "text/plain".into())
    })
}

/// The type a choice of program is kept under for `path`, whose name no type claims:
/// `application/x-extension-` and its ending. None without an ending, or for one that is more than
/// letters and digits.
pub fn ending_type(path: &Path) -> Option<String> {
    let ending = path.extension()?.to_str()?.to_lowercase();
    let plain = ending.len() <= 32 && ending.bytes().all(|b| b.is_ascii_alphanumeric());
    plain.then(|| format!("application/x-extension-{ending}"))
}

/// Read and parse the shared-mime-info `globs2` files that exist, the
/// user's first. Every call reads them again, so a caller keeps the result
/// (or a [`MimeGlobs`]).
pub fn mime_globs() -> MimeDb {
    read_globs(&globs2_paths())
}

/// [`mime_globs`] without those under home (`split_home`), for a caller that reads those off its
/// loop.
pub fn system_mime_globs() -> MimeDb {
    let (outside, _) = mime_dirs_split();
    let paths: Vec<PathBuf> = outside.iter().map(|d| d.join("globs2")).collect();
    read_globs(&paths)
}

/// [`mime_dirs`] with those under home moved last, each part in its order: a lookup that finds
/// its answer in the system's database then never waits on a home that stopped answering.
pub(crate) fn mime_dirs_home_last() -> Vec<PathBuf> {
    let (outside, under) = mime_dirs_split();
    outside.into_iter().chain(under).collect()
}

fn mime_dirs_split() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    split_home(
        reprisexdg::data_home(),
        reprisexdg::data_dirs(),
        home.as_deref(),
    )
}

/// The mime folders of `data_dirs` outside home, then the data home's and those of `data_dirs`
/// under `home` or the data home (flatpak's exports folder leads `XDG_DATA_DIRS`).
fn split_home(
    data_home: Option<PathBuf>,
    data_dirs: Vec<PathBuf>,
    home: Option<&Path>,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let homes: Vec<&Path> = home.into_iter().chain(data_home.as_deref()).collect();
    let (under, outside): (Vec<PathBuf>, Vec<PathBuf>) = data_dirs
        .into_iter()
        .partition(|d| homes.iter().any(|h| d.starts_with(h)));
    let under = data_home.iter().cloned().chain(under);
    let mime = |d: PathBuf| d.join("mime");
    (
        outside.into_iter().map(mime).collect(),
        under.map(mime).collect(),
    )
}

fn globs2_paths() -> Vec<PathBuf> {
    mime_dirs().into_iter().map(|d| d.join("globs2")).collect()
}

/// The shared-mime-info database folders, most important first: the user's, then each of
/// `XDG_DATA_DIRS` in its order.
pub(crate) fn mime_dirs() -> Vec<PathBuf> {
    (reprisexdg::data_home().into_iter())
        .chain(reprisexdg::data_dirs())
        .map(|d| d.join("mime"))
        .collect()
}

fn read_globs(paths: &[PathBuf]) -> MimeDb {
    MimeDb::from_texts(paths.iter().filter_map(|p| std::fs::read_to_string(p).ok()))
}

/// A [`MimeDb`] for a long-lived process: `current` stats the `globs2`
/// files and parses them again only when one appeared, went away or got a
/// new mtime (`update-mime-database` replaces them).
#[derive(Debug)]
pub struct MimeGlobs {
    paths: Vec<PathBuf>,
    /// Each path's mtime at the last parse (None: missing); None before the first parse.
    stamps: Option<Vec<Option<std::time::SystemTime>>>,
    db: MimeDb,
}

impl MimeGlobs {
    pub fn new() -> MimeGlobs {
        MimeGlobs::at(globs2_paths())
    }

    pub fn at(paths: Vec<PathBuf>) -> MimeGlobs {
        MimeGlobs {
            paths,
            stamps: None,
            db: MimeDb::empty(),
        }
    }

    pub fn current(&mut self) -> &MimeDb {
        // Stat before reading: a write in between leaves an old stamp, so
        // the next call parses again.
        let stamps: Vec<_> = self
            .paths
            .iter()
            .map(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
            .collect();
        if self.stamps.as_ref() != Some(&stamps) {
            self.db = read_globs(&self.paths);
            self.stamps = Some(stamps);
        }
        &self.db
    }
}

impl Default for MimeGlobs {
    fn default() -> MimeGlobs {
        MimeGlobs::new()
    }
}

/// A byte range of a [`GlobTable`]'s `text`.
#[derive(Clone, Copy, Debug)]
struct Span {
    start: u32,
    len: u32,
}

impl GlobRule {
    fn matches(&self, pattern: &str, subject: &str) -> bool {
        if self.suffix {
            subject.ends_with(pattern)
        } else {
            subject == pattern
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct GlobRule {
    weight: u32,
    /// Line order within its file: the earlier of two equal matches wins.
    order: u32,
    mime: Span,
    /// Lower-cased unless case-sensitive.
    pattern: Span,
    /// The pattern as its line writes it.
    written: Span,
    suffix: bool,
    case_sensitive: bool,
}

/// One `globs2` file's rules, indexed so a lookup reads only the rules
/// that can match: a name's own literal rules, the suffix rules ending in
/// its last extension, and the few suffixes with no dot (`*~`).
#[derive(Debug, Default)]
struct GlobTable {
    /// The file's text followed by the lower-cased patterns that differ
    /// from their line; every [`Span`] points in here.
    text: String,
    rules: Vec<GlobRule>,
    /// `(key hash, rule index)` sorted by hash: literal names keyed by the
    /// name, dotted suffixes by what follows their last dot (`.tar.gz`
    /// under `gz`). A hash collision only adds a candidate `hits` drops.
    names: Vec<(u64, u32)>,
    by_ext: Vec<(u64, u32)>,
    other: Vec<u32>,
}

fn key_hash(key: &str) -> u64 {
    use std::hash::BuildHasher;
    rustc_hash::FxBuildHasher.hash_one(key)
}

fn rules_under(index: &[(u64, u32)], key: &str) -> impl Iterator<Item = u32> {
    let h = key_hash(key);
    let from = index.partition_point(|e| e.0 < h);
    index[from..]
        .iter()
        .take_while(move |e| e.0 == h)
        .map(|e| e.1)
}

impl GlobTable {
    /// Parse one `globs2` text. Comment lines take no line order; globs
    /// with a wildcard past a leading `*` are left out.
    fn parse(text: String) -> GlobTable {
        let mut lowered = String::new();
        let mut rules = Vec::new();
        let span = |s: &str| Span {
            start: (s.as_ptr() as usize - text.as_ptr() as usize) as u32,
            len: s.len() as u32,
        };
        let lines = text.lines().filter(|l| !l.starts_with('#'));
        for (order, line) in lines.enumerate() {
            let mut parts = line.splitn(4, ':');
            let (Some(w), Some(mime), Some(glob)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let Ok(weight) = w.parse::<u32>() else {
                continue;
            };
            let case_sensitive = parts
                .next()
                .is_some_and(|f| f.split(',').any(|f| f == "cs"));
            let (suffix, body) = match glob.strip_prefix('*') {
                Some(s) => (true, s),
                None => (false, glob),
            };
            if body.contains(['*', '?', '[']) {
                continue;
            }
            let unchanged = case_sensitive
                || if body.is_ascii() {
                    !body.bytes().any(|b| b.is_ascii_uppercase())
                } else {
                    body.to_lowercase() == body
                };
            let pattern = if unchanged {
                span(body)
            } else {
                let start = text.len() + lowered.len();
                lowered.push_str(&body.to_lowercase());
                Span {
                    start: start as u32,
                    len: (text.len() + lowered.len() - start) as u32,
                }
            };
            rules.push(GlobRule {
                weight,
                order: order as u32,
                mime: span(mime),
                pattern,
                written: span(body),
                suffix,
                case_sensitive,
            });
        }
        let mut t = GlobTable {
            text,
            rules,
            ..GlobTable::default()
        };
        t.text.push_str(&lowered);
        for (i, r) in t.rules.iter().enumerate() {
            let i = i as u32;
            let pattern = &t.text[r.pattern.start as usize..][..r.pattern.len as usize];
            match pattern.rsplit_once('.') {
                _ if !r.suffix => t.names.push((key_hash(pattern), i)),
                Some((_, ext)) => t.by_ext.push((key_hash(ext), i)),
                None => t.other.push(i),
            }
        }
        t.names.sort_unstable();
        t.by_ext.sort_unstable();
        t
    }

    fn str(&self, s: Span) -> &str {
        &self.text[s.start as usize..][..s.len as usize]
    }

    fn hits(&self, r: &GlobRule, name: &str, lower: &str) -> bool {
        let subject = if r.case_sensitive { name } else { lower };
        r.matches(self.str(r.pattern), subject)
    }

    /// Whether `name` matches the pattern as written, without folding either.
    fn hits_exactly(&self, r: &GlobRule, name: &str) -> bool {
        r.matches(self.str(r.written), name)
    }

    fn candidates(&self, subject: &str) -> impl Iterator<Item = &GlobRule> {
        let ext = subject.rsplit_once('.').map(|(_, e)| e);
        let names = rules_under(&self.names, subject);
        let by_ext = ext
            .map(|e| rules_under(&self.by_ext, e))
            .into_iter()
            .flatten();
        names.chain(by_ext).map(|i| &self.rules[i as usize])
    }
}

#[derive(Debug, Default)]
pub struct MimeDb {
    /// One list per `globs2` file, in lookup order; the first file with a
    /// hit answers, as the spec's per-directory precedence says.
    tables: Vec<GlobTable>,
    descriptions: std::sync::Mutex<HashMap<String, Option<String>>>,
    /// Types the system's folders do not describe, while home's folders still could.
    home_only: std::sync::Mutex<std::collections::HashSet<String>>,
}

impl MimeDb {
    /// Parse `globs2` texts, the first taking precedence.
    pub fn parse<'a>(texts: impl IntoIterator<Item = &'a str>) -> MimeDb {
        MimeDb::from_texts(texts.into_iter().map(str::to_string))
    }

    fn from_texts(texts: impl IntoIterator<Item = String>) -> MimeDb {
        MimeDb {
            tables: texts.into_iter().map(GlobTable::parse).collect(),
            descriptions: Default::default(),
            home_only: Default::default(),
        }
    }

    pub fn empty() -> MimeDb {
        MimeDb::default()
    }

    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    /// The type of a file called `name`: the highest weight wins, among
    /// equal weights the longest pattern, then a pattern matching without
    /// case folding (a `main.c` is `*.c`, not a plain `*.C` line folded to
    /// it), and then the earlier line.
    pub fn mime_of_name(&self, name: &str) -> Option<String> {
        let lower = name.to_lowercase();
        self.tables.iter().find_map(|table| {
            let cased = (lower != name).then(|| table.candidates(name));
            table
                .candidates(&lower)
                .chain(cased.into_iter().flatten())
                .chain(table.other.iter().map(|&i| &table.rules[i as usize]))
                .filter(|r| table.hits(r, name, &lower))
                .max_by_key(|r| {
                    let exact = table.hits_exactly(r, name);
                    (r.weight, r.pattern.len, exact, std::cmp::Reverse(r.order))
                })
                .map(|r| table.str(r.mime).to_string())
        })
    }

    pub fn description(&self, mime: &str) -> Option<String> {
        let memo = || lock(&self.descriptions);
        if let Some(d) = memo().get(mime) {
            return d.clone();
        }
        // Read unlocked: two threads missing the same type both read it. A failed read (a mount
        // that dropped) is not memoised.
        let d = crate::props::mime_description(mime).ok()?;
        memo().insert(mime.to_string(), d.clone());
        d
    }

    /// The memoised description of `mime`; None while no read has settled it.
    pub fn memoised(&self, mime: &str) -> Option<Option<String>> {
        lock(&self.descriptions).get(mime).cloned()
    }

    /// [`MimeDb::description`] from the memo or the system's folders only; None while only home's
    /// folders could describe `mime`.
    pub fn description_outside_home(&self, mime: &str) -> Option<Option<String>> {
        if let Some(d) = self.memoised(mime) {
            return Some(d);
        }
        if lock(&self.home_only).contains(mime) {
            return None;
        }
        let (outside, under) = mime_dirs_split();
        let settled = match crate::props::mime_description_in(mime, &outside) {
            Ok(Some(d)) => Some(d),
            Ok(None) if !under.is_empty() => {
                lock(&self.home_only).insert(mime.to_string());
                return None;
            }
            _ if !under.is_empty() => return None,
            Ok(None) => None,
            Err(_) => return Some(None),
        };
        lock(&self.descriptions).insert(mime.to_string(), settled.clone());
        Some(settled)
    }

    /// Each type's extension, as a file list names it (`.txt`): its
    /// heaviest `*.ext` glob, the earlier file and line among equals. A
    /// type with only literal names or wildcards has none.
    pub fn extensions(&self) -> HashMap<String, String> {
        let mut best: HashMap<&str, (u32, usize, u32, &str)> = HashMap::new();
        for (t, table) in self.tables.iter().enumerate() {
            for &(_, i) in &table.by_ext {
                let r = &table.rules[i as usize];
                let key = (r.weight, usize::MAX - t, u32::MAX - r.order);
                let mime = table.str(r.mime);
                let better = best.get(mime).is_none_or(|b| key > (b.0, b.1, b.2));
                if better {
                    best.insert(mime, (key.0, key.1, key.2, table.str(r.pattern)));
                }
            }
        }
        best.into_iter()
            .map(|(m, b)| (m.to_string(), b.3.to_string()))
            .collect()
    }
}

pub fn mime_from_globs(text: &str, name: &str) -> Option<String> {
    MimeDb::parse([text]).mime_of_name(name)
}

/// The programs a right-click Open With submenu lists for `mime`: the pick that stands for
/// `default` first, then the rest of the programs Choose Program recommends
/// ([`chooser_groups_in`]).
pub fn open_with_in(
    apps: &[AppEntry],
    tree: &MimeTree,
    mime: &str,
    default: Option<usize>,
    removed: &dyn Fn(&DesktopId) -> bool,
) -> Vec<usize> {
    let (mut picks, _, default) = chooser_groups_in(apps, tree, Some(mime), default, removed);
    if let Some(d) = default {
        picks.retain(|&i| i != d);
        picks.insert(0, d);
    }
    picks
}

/// Sorts `picks` (indices into `apps`) as every list of programs shows them: by name,
/// case-insensitive, then as written; of a name Reprise's own first and what the user added last,
/// then by id.
pub fn sort_listed(apps: &[AppEntry], picks: &mut [usize]) {
    picks.sort_by_cached_key(|&i| listing_key(&apps[i]));
}

fn listing_key(a: &AppEntry) -> (String, String, (bool, bool, DesktopId)) {
    (a.name.to_lowercase(), a.name.clone(), listing_rank(a))
}

/// Makers whose reverse-DNS ids' second part is not their name capitalised.
const MAKERS: [(&str, &str); 2] = [("gnome", "GNOME"), ("kde", "KDE")];

/// Reverse-DNS prefixes of code hosts: the host is not the program's maker.
const HOSTS: [&str; 8] = [
    "io.github",
    "com.github",
    "io.gitlab",
    "com.gitlab",
    "net.sourceforge",
    "io.sourceforge",
    "org.codeberg",
    "page.codeberg",
];

/// Who made the program of `id`: Reprise for `reprise-*`, GNOME for `org.gnome.*`, KDE for
/// `org.kde.*`, else a reverse-DNS id's second part capitalised (`org.mozilla.firefox`: Mozilla).
/// None for an id of fewer than three parts, a code host's id, a Browse pick, an AppImage or an
/// entry the user added.
pub fn maker(id: &DesktopId) -> Option<String> {
    let stem = id.stem();
    let own = crate::startentry::ID_PREFIX;
    if [BROWSED_PREFIX, crate::appimage::ID_PREFIX, own]
        .iter()
        .any(|p| stem.starts_with(p))
    {
        return None;
    }
    if stem.starts_with("reprise-") {
        return Some("Reprise".into());
    }
    let parts: Vec<&str> = stem.split('.').collect();
    let second = *parts.get(1).filter(|p| parts.len() >= 3 && !p.is_empty())?;
    let host = format!("{}.{second}", parts[0]);
    if HOSTS.iter().any(|h| h.eq_ignore_ascii_case(&host)) {
        return None;
    }
    let known = MAKERS.iter().find(|(m, _)| second.eq_ignore_ascii_case(m));
    Some(match known {
        Some((_, name)) => (*name).into(),
        None => {
            let mut chars = second.chars();
            chars
                .next()
                .into_iter()
                .flat_map(char::to_uppercase)
                .chain(chars)
                .collect()
        }
    })
}

/// Whether a list of programs can show `a`.
fn listable(a: &AppEntry) -> bool {
    a.shown || a.is_browsed()
}

/// What tells `app` from `peers` (the other programs of its name it is listed against), when one
/// exists: its [`maker`], else its [`AppEntry::origin`], else the file name of an AppImage, else
/// the folder, then the file an added entry came from, else its id's stem. Each but the last tells
/// only when no peer has it too. The origin goes before the maker where one of them has no maker to
/// name: "(Snap)" stands beside "(Flatpak)". Reads no file, as the compositor asks on its loop.
fn tell_among<'a>(app: &AppEntry, peers: impl Iterator<Item = &'a AppEntry>) -> Option<String> {
    let peers: Vec<&AppEntry> = peers.filter(|a| a.id != app.id).collect();
    if peers.is_empty() {
        return None;
    }
    let mut tells: [fn(&AppEntry) -> Option<String>; 5] = [
        |a| maker(&a.id),
        |a| a.origin.map(Origin::tell),
        appimage_file,
        |a| {
            Some(crate::netshare::shown_path(
                a.added_from.as_deref()?.parent()?,
            ))
        },
        |a| Some(crate::netshare::shown_path(a.added_from.as_deref()?)),
    ];
    if (peers.iter().chain([&app])).any(|a| maker(&a.id).is_none()) {
        tells.swap(0, 1);
    }
    let own = |tell: &fn(&AppEntry) -> Option<String>| {
        tell(app).filter(|t| !peers.iter().any(|p| tell(p).as_ref() == Some(t)))
    };
    Some((tells.iter().find_map(own)).unwrap_or_else(|| app.id.stem().to_owned()))
}

/// The file name of the AppImage `app` opens.
fn appimage_file(app: &AppEntry) -> Option<String> {
    let argv = (app.origin == Some(Origin::AppImage)).then(|| exec_argv(&app.exec_line))?;
    let name = Path::new(argv.last()?).file_name()?;
    Some(name.to_string_lossy().into_owned())
}

/// `app`'s name, [`tagged`](reprisekit::controls::openwith::tagged) with what tells it from
/// `peers` ([`tell_among`]).
fn named_among<'a>(app: &AppEntry, peers: impl Iterator<Item = &'a AppEntry>) -> String {
    match tell_among(app, peers) {
        Some(tell) => reprisekit::controls::openwith::tagged(&app.name, &tell),
        None => app.name.clone(),
    }
}

/// What [`shown_name`] tags `app`'s name with, when it tags it: a launcher copied from it tags each
/// of its names with this ([`with_tell`]).
pub fn shown_tell(apps: &[AppEntry], app: &AppEntry) -> Option<String> {
    match listable(app) {
        true => tell_among(
            app,
            apps.iter().filter(|a| listable(a) && a.name == app.name),
        ),
        false => None,
    }
}

/// The name `app` shows wherever programs are listed: tagged when another program in `apps` that
/// a list can show has the name, else its own. One no list shows (a `NoDisplay` default) keeps its
/// own name: its twins are listed without it.
pub fn shown_name(apps: &[AppEntry], app: &AppEntry) -> String {
    match shown_tell(apps, app) {
        Some(tell) => reprisekit::controls::openwith::tagged(&app.name, &tell),
        None => app.name.clone(),
    }
}

/// The pick a list of `picks` (indices into `apps`) shows `apps[i]` as: for a program no list
/// shows (a `NoDisplay` default), the first listable pick of its name that is not `removed` (one
/// a mime-apps list takes off the list's type), its twin; else `i`. A list gives such a program
/// no row of its own. Callers pass `picks` in [`sort_listed`]'s order, those declaring the type
/// first, so every list picks the same twin.
pub fn listed_as(
    apps: &[AppEntry],
    picks: &[usize],
    i: usize,
    removed: &dyn Fn(&DesktopId) -> bool,
) -> usize {
    if listable(&apps[i]) {
        return i;
    }
    let name = &apps[i].name;
    (picks.iter().copied())
        .find(|&j| listable(&apps[j]) && apps[j].name == *name && !removed(&apps[j].id))
        .unwrap_or(i)
}

/// A list's row for a program the list gives no row of its own ([`listed_as`]). Picking the row
/// means the program, so OK on a preselected stand-in for a default changes nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StandIn {
    pub row: DesktopId,
    pub program: DesktopId,
}

impl StandIn {
    /// `apps[row]` standing for `apps[program]`, when they differ.
    pub fn new(apps: &[AppEntry], program: Option<usize>, row: Option<usize>) -> Option<StandIn> {
        let (program, row) = (program?, row?);
        (program != row).then(|| StandIn {
            row: apps[row].id.clone(),
            program: apps[program].id.clone(),
        })
    }

    /// The program a pick of `id` means, when `id` is this row.
    pub fn picked(&self, id: &str) -> Option<&DesktopId> {
        (self.row.as_str() == id).then_some(&self.program)
    }
}

/// The names a list of `picks` (indices into `apps`) shows: [`shown_name`], except that a pick
/// is also tagged against the other picks of its name, so a listed `NoDisplay` program with no
/// twin to stand for it ([`listed_as`]) is told apart from the others listed with it.
pub fn shown_names(apps: &[AppEntry], picks: &[usize]) -> Vec<String> {
    let mut by_name: HashMap<&str, Vec<&AppEntry>> = HashMap::new();
    for a in apps.iter().filter(|a| listable(a)) {
        by_name.entry(a.name.as_str()).or_default().push(a);
    }
    (picks.iter())
        .map(|&i| {
            let app = &apps[i];
            let picked = (picks.iter().map(|&j| &apps[j])).filter(|a| a.name == app.name);
            match listable(app) {
                true => {
                    let listed = by_name.get(app.name.as_str()).into_iter().flatten();
                    named_among(app, listed.copied().chain(picked))
                }
                false => named_among(app, picked),
            }
        })
        .collect()
}

/// [`declares_in`] the system's MIME database.
pub fn declares(apps: &[AppEntry], mime: &str) -> Vec<usize> {
    declares_in(apps, &MimeTree::shared(), mime)
}

/// Indices into `apps` of the shown programs declaring `mime` or an alias of it in `tree`; a
/// `text/*` type also takes the `text/plain` editors. A Browse... entry
/// ([`AppEntry::is_browsed`]) counts as shown here.
pub fn declares_in(apps: &[AppEntry], tree: &MimeTree, mime: &str) -> Vec<usize> {
    let names = tree.names(mime);
    let text = mime.starts_with("text/") && !mime.eq_ignore_ascii_case("text/plain");
    let opens = |m: &String| {
        names.contains(&m.to_ascii_lowercase())
            || names.contains(&tree.canonical(m))
            || (text && m == "text/plain")
    };
    (apps.iter().enumerate())
        .filter(|(_, a)| (a.offered() || a.is_browsed()) && a.mime_types.iter().any(opens))
        .map(|(i, _)| i)
        .collect()
}

/// The shown programs that open `mime` only as a kind of a parent type in `tree`
/// ([`MimeTree::lineage`]) or as a `major/*` of the type or a parent.
fn related_in(apps: &[AppEntry], tree: &MimeTree, mime: &str) -> Vec<usize> {
    let kinds = tree.lineage(mime);
    let majors: Vec<&str> = kinds.iter().filter_map(|k| k.split('/').next()).collect();
    let opens = |m: &String| {
        kinds.contains(&tree.canonical(m))
            || (m.to_ascii_lowercase().strip_suffix("/*"))
                .is_some_and(|major| majors.contains(&major))
    };
    let declared = declares_in(apps, tree, mime);
    (apps.iter().enumerate())
        .filter(|&(i, a)| a.offered() && !declared.contains(&i) && a.mime_types.iter().any(opens))
        .map(|(i, _)| i)
        .collect()
}

/// [`chooser_groups_in`] the system's MIME database.
pub fn chooser_groups(
    apps: &[AppEntry],
    mime: Option<&str>,
    default: Option<usize>,
    removed: &dyn Fn(&DesktopId) -> bool,
) -> (Vec<usize>, Vec<usize>, Option<usize>) {
    chooser_groups_in(apps, &MimeTree::shared(), mime, default, removed)
}

/// The Open With chooser's two groups for `mime`, each in [`sort_listed`]'s order: the programs
/// declaring it ([`declares_in`]) and the type's `default`; then the programs that open a parent
/// type of it, followed by every other shown program. A default found only through a parent type
/// leads the second group. Without a type nothing is recommended. Every listable entry is listed,
/// so two of one name both show; a `NoDisplay` default with a shown twin `removed` leaves is
/// listed as the twin ([`listed_as`]). Returns the two groups and the pick that stands for `default`.
pub fn chooser_groups_in(
    apps: &[AppEntry],
    tree: &MimeTree,
    mime: Option<&str>,
    default: Option<usize>,
    removed: &dyn Fn(&DesktopId) -> bool,
) -> (Vec<usize>, Vec<usize>, Option<usize>) {
    let by_name = |v: &mut Vec<usize>| sort_listed(apps, v);
    let mut recommended: Vec<usize> = mime.map(|m| declares_in(apps, tree, m)).unwrap_or_default();
    let mut related: Vec<usize> = mime.map(|m| related_in(apps, tree, m)).unwrap_or_default();
    let mut shown: Vec<usize> = (0..apps.len()).filter(|&i| apps[i].shown).collect();
    for v in [&mut recommended, &mut related, &mut shown] {
        by_name(v);
    }
    let listed: Vec<usize> = (recommended.iter().chain(&related).chain(&shown))
        .copied()
        .collect();
    let default = default.map(|d| listed_as(apps, &listed, d, removed));
    if let Some(d) =
        default.filter(|d| mime.is_some() && !recommended.contains(d) && !related.contains(d))
    {
        recommended.push(d);
    }
    by_name(&mut recommended);
    if let Some(at) = related.iter().position(|&i| Some(i) == default) {
        let d = related.remove(at);
        related.insert(0, d);
    }
    shown.retain(|i| !recommended.contains(i) && !related.contains(i));
    related.extend(shown);
    (recommended, related, default)
}

/// The argument vector that opens `path` with `entry`, run with no shell:
/// the entry's `Exec` split by [`exec_argv`]'s rules, with the path's own
/// bytes in the first `%f`/`%F` and its `file://` URI in a `%u`/`%U`. An
/// entry with neither code takes no file, as the spec says. A
/// `Terminal=true` entry runs under [`in_terminal`]. A field code fills a whole argument as
/// exactly the path, never shell text; one inside quotes refuses the entry, and so does an
/// AppImage's entry, whose question comes first ([`crate::appimage::open_in`]).
pub fn open_argv(
    entry: &AppEntry,
    terminal: &str,
    path: &Path,
) -> Result<Vec<OsString>, ExecRefused> {
    open_address_argv(entry, terminal, path, "")
}

/// [`open_argv`] with `part`, an address's `?query` and `#part`, after a `%u`'s URI.
pub(crate) fn open_address_argv(
    entry: &AppEntry,
    terminal: &str,
    path: &Path,
    part: &str,
) -> Result<Vec<OsString>, ExecRefused> {
    refuse_asking(entry)?;
    refuse_quoted_codes(entry)?;
    // The spec allows one file code per line; any after the first drop.
    let mut used = false;
    let argv = split_exec(&entry.exec_line, |code| {
        let v = match code {
            'f' | 'F' | 'u' | 'U' if used => return Vec::new(),
            'f' | 'F' => path.as_os_str().to_owned(),
            'u' | 'U' => format!("file://{}{part}", crate::trash::percent_encode(path)).into(),
            _ => return entry_field(entry, code),
        };
        used = true;
        vec![v]
    });
    wrap(entry, terminal, argv)
}

/// [`open_argv`] with `args` (a URI that names no file, or the program's own options) in the first
/// file code, two or more standing as arguments of their own.
pub fn open_args_argv(
    entry: &AppEntry,
    terminal: &str,
    args: Vec<OsString>,
) -> Result<Vec<OsString>, ExecRefused> {
    refuse_asking(entry)?;
    refuse_quoted_codes(entry)?;
    let mut args = Some(args);
    let argv = split_exec(&entry.exec_line, |code| match code {
        'f' | 'F' | 'u' | 'U' => args.take().unwrap_or_default(),
        _ => entry_field(entry, code),
    });
    wrap(entry, terminal, argv)
}

/// The argument vector that starts `entry` with `arg`, a window's session-restore argument: in
/// the first file code, else after the command line; refused as [`open_argv`] refuses.
pub fn reopen_argv(
    entry: &AppEntry,
    terminal: &str,
    arg: &str,
) -> Result<Vec<OsString>, ExecRefused> {
    refuse_asking(entry)?;
    refuse_quoted_codes(entry)?;
    let mut arg = Some(OsString::from(arg));
    let mut argv = split_exec(&entry.exec_line, |code| match code {
        'f' | 'F' | 'u' | 'U' => arg.take().into_iter().collect(),
        _ => entry_field(entry, code),
    });
    argv.extend(arg);
    wrap(entry, terminal, argv)
}

/// The argument vector that starts `entry` with no file; refused as [`open_argv`] refuses. The
/// terminal of a `Terminal=true` one waits after a short run ([`Held::Launcher`]).
pub fn launch_argv(entry: &AppEntry, terminal: &str) -> Result<Vec<OsString>, ExecRefused> {
    refuse_quoted_codes(entry)?;
    let argv = split_exec(&entry.exec_line, |code| entry_field(entry, code));
    wrap_as(entry, terminal, argv, Some(&entry.name))
}

/// [`launch_argv`] as a person types it, for a command line to read and edit: the terminal of a
/// `Terminal=true` one runs the program itself and does not wait.
pub fn typed_argv(entry: &AppEntry, terminal: &str) -> Result<Vec<OsString>, ExecRefused> {
    refuse_quoted_codes(entry)?;
    let argv = split_exec(&entry.exec_line, |code| entry_field(entry, code));
    wrap(entry, terminal, argv)
}

/// [`launch_argv`] for a host with no question to ask, which starts a program by its entry's id: a
/// document shortcut under that id is refused, as its file may be any program.
pub fn program_argv(entry: &AppEntry, terminal: &str) -> Result<Vec<OsString>, ExecRefused> {
    let argv = launch_argv(entry, terminal)?;
    match document_file(&argv, entry.path.as_deref()) {
        Ok(None) => Ok(argv),
        found => Err(ExecRefused {
            name: entry.name.clone(),
            why: Box::new(found.err().unwrap_or(Refusal::Document)),
        }),
    }
}

/// The argument vector that runs `entry`'s `action` with no file: its `Exec` split as
/// [`launch_argv`] splits the entry's, `%i` and `%c` naming the entry, under the entry's
/// `Terminal=` as [`launch_argv`] runs it; refused as [`open_argv`] refuses.
pub fn action_argv(
    entry: &AppEntry,
    action: &DesktopAction,
    terminal: &str,
) -> Result<Vec<OsString>, ExecRefused> {
    refuse_quoted(&action.exec_line, &entry.id, &action.name)?;
    let argv = split_exec(&action.exec_line, |code| entry_field(entry, code));
    wrap_as(entry, terminal, argv, Some(&action.name))
}

/// What the field code `code` stands for that names `entry` itself: `%i` is `--icon <Icon>`
/// (nothing without an icon), `%c` the name. Any other code drops.
fn entry_field(entry: &AppEntry, code: char) -> Vec<OsString> {
    match code {
        'i' => entry
            .icon
            .iter()
            .filter(|i| !i.is_empty())
            .flat_map(|i| ["--icon".into(), i.into()])
            .collect(),
        'c' => vec![entry.name.clone().into()],
        _ => Vec::new(),
    }
}

/// What a document shortcut opens ([`document_file`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    /// Its absolute path.
    pub file: PathBuf,
    /// The `?query` and `#part` of a `file:` address, as written; else empty.
    pub part: String,
}

impl From<PathBuf> for Document {
    fn from(file: PathBuf) -> Document {
        Document {
            file,
            part: String::new(),
        }
    }
}

/// The document the command line `argv`, started in `dir`, hands to `xdg-open` ([`is_opener`]) as
/// a path or a `file:` address; None for any other command line. A host opens the file as its own
/// icon does, with its question for a program, and a folder in Explorer. It never hands `argv` on:
/// `xdg-open` asks nothing, and reads an address with a host as a relative path. An address on
/// another computer is refused.
pub fn document_file(argv: &[OsString], dir: Option<&Path>) -> Result<Option<Document>, Refusal> {
    use std::os::unix::ffi::OsStringExt;
    let [open, file] = argv else {
        return Ok(None);
    };
    let program = match dir {
        Some(dir) if open.as_encoded_bytes().contains(&b'/') => dir.join(open),
        _ => PathBuf::from(open),
    };
    if file.is_empty() || !is_opener(&program, &OPENERS) {
        return Ok(None);
    }
    let text = file.to_string_lossy();
    let (path, part) = match file_address(&text) {
        Some((host, _)) if !is_this_computer(host) => {
            return Err(Refusal::OtherComputer(host.to_string()));
        }
        Some((_, rest)) => {
            let (path, part) = rest.split_at(rest.find(['#', '?']).unwrap_or(rest.len()));
            let bytes = crate::trash::percent_decode(if path.is_empty() { "/" } else { path });
            (PathBuf::from(OsString::from_vec(bytes)), part.to_string())
        }
        None if has_scheme(&text) => return Ok(None),
        None => (PathBuf::from(file), String::new()),
    };
    let path = dir.map_or_else(|| path.clone(), |dir| dir.join(&path));
    let file = std::path::absolute(path).map_err(|_| Refusal::Relative)?;
    Ok(Some(Document { file, part }))
}

/// Where a system keeps `xdg-open`.
const OPENERS: [&str; 3] = [
    "/usr/bin/xdg-open",
    "/bin/xdg-open",
    "/usr/local/bin/xdg-open",
];

/// Whether `program` is `xdg-open`: the bare name, or a path that leads to one of `system`,
/// through whatever links. Only a path of that name is looked up.
fn is_opener(program: &Path, system: &[&str]) -> bool {
    if program == Path::new("xdg-open") {
        return true;
    }
    let leads_there = || {
        let real = std::fs::canonicalize(program).ok()?;
        let same = |s: &&str| std::fs::canonicalize(s).is_ok_and(|s| s == real);
        Some(system.iter().any(same))
    };
    program.is_absolute()
        && program.file_name().is_some_and(|n| n == "xdg-open")
        && (system.iter().any(|s| program == Path::new(s)) || leads_there() == Some(true))
}

/// The host and the rest, from its first `/`, `#` or `?` on, of the `file:` address `text`; None
/// for any other text.
fn file_address(text: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = text.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") || !rest.starts_with('/') {
        return None;
    }
    Some(match rest.strip_prefix("//") {
        Some(rest) => rest.split_at(rest.find(['/', '#', '?']).unwrap_or(rest.len())),
        None => ("", rest),
    })
}

/// Whether `host`, a `file:` address's, is this computer.
fn is_this_computer(host: &str) -> bool {
    host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || std::fs::read_to_string("/proc/sys/kernel/hostname")
            .is_ok_and(|own| own.trim().eq_ignore_ascii_case(host))
}

/// Whether `text` starts with a URI scheme, by `xdg-open`'s rule.
/// It reads a text of several lines line by line, so none of those counts as one.
fn has_scheme(text: &str) -> bool {
    !text.contains('\n')
        && text.split_once(':').is_some_and(|(scheme, _)| {
            scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && (scheme.chars()).all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
        })
}

/// `argv` under `entry`'s `Terminal=`, refused as [`in_terminal`] and [`document_file`] refuse, the
/// box naming the entry. A document shortcut runs outside it.
fn wrap(
    entry: &AppEntry,
    terminal: &str,
    argv: Vec<OsString>,
) -> Result<Vec<OsString>, ExecRefused> {
    wrap_as(entry, terminal, argv, None)
}

/// [`wrap`], its terminal titled `title` and waiting as [`Held::Launcher`] says when there is one.
fn wrap_as(
    entry: &AppEntry,
    terminal: &str,
    argv: Vec<OsString>,
    title: Option<&str>,
) -> Result<Vec<OsString>, ExecRefused> {
    let document = document_file(&argv, entry.path.as_deref());
    let argv = document.and_then(|document| match (document, title) {
        (None, Some(title)) if entry.terminal => {
            in_terminal(terminal, argv.clone())?;
            in_terminal(terminal, held(title, Held::Launcher, argv))
        }
        (None, None) if entry.terminal => in_terminal(terminal, argv),
        _ => Ok(argv),
    });
    argv.map_err(|why| {
        log::warn!("{}: {why:?} (terminal {terminal:?}); not run", entry.id);
        ExecRefused {
            name: entry.name.clone(),
            why: Box::new(why),
        }
    })
}

/// The app scope `terminal` runs in: the app of the desktop entry its program names, else the
/// program's file name.
pub fn terminal_app(terminal: &str, apps: &[AppEntry]) -> Option<AppId> {
    let argv = terminal_argv(terminal);
    let name = AppId::new(&Path::new(argv.first()?).file_name()?.to_string_lossy())?;
    Some(entry_for_app_id(apps, &name, |_| true).map_or(name, |e| e.id.app_id()))
}

pub fn default_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = user_applications_dir().into_iter().collect();
    dirs.extend(
        reprisexdg::data_dirs()
            .iter()
            .map(|d| d.join("applications")),
    );
    dirs
}

pub fn user_applications_dir() -> Option<PathBuf> {
    reprisexdg::data_home().map(|d| d.join("applications"))
}

/// Whether `folder` is one of `apps_dirs` or below one, with links and `..` resolved; false when
/// it does not resolve. Blocks on a dead mount, so a host calls it off its event loop.
pub fn under_apps_dirs(apps_dirs: &[PathBuf], folder: &Path) -> bool {
    let real = |d: &Path| std::fs::canonicalize(d).ok();
    real(folder).is_some_and(|f| {
        apps_dirs
            .iter()
            .filter_map(|d| real(d))
            .any(|d| f.starts_with(d))
    })
}

/// What a copy of `src` into `dir` reads when it takes a program out of the menu (a launcher,
/// [`crate::ops::put_in`]'s `is_app`): `src` with its folder resolved, so a link swapped after this
/// check cannot change what is copied. None unless a `.desktop` file under `apps_dirs` goes outside.
pub fn program_source(apps_dirs: &[PathBuf], src: &Path, dir: &Path) -> Option<PathBuf> {
    if src.extension()? != "desktop" {
        return None;
    }
    let name = src.file_name()?;
    let parent = std::fs::canonicalize(src.parent()?).ok()?;
    (under_apps_dirs(apps_dirs, &parent) && !under_apps_dirs(apps_dirs, dir))
        .then(|| parent.join(name))
}

/// The desktop-file id of `program`, a file [`program_source`] returned: its path below the first
/// of `apps_dirs` holding it, folders joined with `-`. Blocks on a dead mount like
/// [`under_apps_dirs`].
pub fn program_id(apps_dirs: &[PathBuf], program: &Path) -> Option<DesktopId> {
    let rel = (apps_dirs.iter())
        .filter_map(|d| std::fs::canonicalize(d).ok())
        .find_map(|d| program.strip_prefix(d).ok().map(Path::to_path_buf))?;
    let parts: Vec<&str> = (rel.iter()).map(|c| c.to_str()).collect::<Option<_>>()?;
    DesktopId::from_file_name(&parts.join("-"))
}

/// Folder levels below an applications directory that [`scan`] reads.
const MAX_DEPTH: usize = 8;

/// The most folders of one applications directory [`entry_folders`] names, as each takes one of the
/// user's inotify watches.
const MAX_WATCHED: usize = 256;

/// The file of desktop-file id `id` in [`default_dirs`], as [`find_file_in`].
pub fn find_file(id: &DesktopId) -> Option<PathBuf> {
    find_file_in(&default_dirs(), id)
}

/// The file [`scan`] reads for `id` over `dirs`: the first directory holding it wins, and in one
/// directory `a-b.desktop` comes before `a/b.desktop`. Only the folders that begin `id` are walked
/// (`a/` for `a-b.desktop`), a link among them as a scan reaches it.
pub fn find_file_in(dirs: &[PathBuf], id: &DesktopId) -> Option<PathBuf> {
    let mounts = crate::ops::mount_points();
    let walking = Walking::Find(id.as_str());
    dirs.iter().find_map(|d| {
        let folders = walk_from(
            d,
            String::new(),
            0,
            &mut Seen::new(),
            &mut Vec::new(),
            walking,
            &mounts,
        );
        folders.iter().find_map(|f| f.found(id.as_str()))
    })
}

/// `dir` and its folders down to [`MAX_DEPTH`], at most [`MAX_WATCHED`] with the upper ones first:
/// the ones the app index watches. None below a link, as adding a watch through a mount that stopped answering
/// blocks: [`linked`] lists those folders again instead.
pub fn entry_folders(dir: &Path) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = (walk(dir).into_iter())
        .filter(|f| !f.linked)
        .map(|f| f.path)
        .collect();
    folders.sort_by_key(|f| f.components().count());
    folders.truncate(MAX_WATCHED);
    folders
}

struct Folder {
    path: PathBuf,
    /// `(id, file, text)` per `.desktop` file, the id being the path below the applications
    /// directory with `/` as `-` (`wine/Programs/App.desktop` is `wine-Programs-App.desktop`).
    files: Vec<(DesktopId, PathBuf, Text)>,
    /// Below a link or mount point: listed by [`linked_folders`].
    linked: bool,
}

impl Folder {
    /// The file of id `id` it holds, unless it is a link that did not answer.
    fn found(&self, id: &str) -> Option<PathBuf> {
        (self.files.iter())
            .find(|(i, _, text)| i.as_str() == id && !matches!(text, Text::Read(None)))
            .map(|(_, path, _)| path.clone())
    }
}

/// A `.desktop` file's text as the walk found it.
enum Text {
    /// A file neither below a link nor a link itself: the scan reads it.
    Unread,
    /// Read on a thread of its own ([`linked::list`], [`linked::read_file`]), None where unreadable
    /// or unanswered.
    Read(Option<String>),
}

/// What a folder entry that is no `.desktop` file is to the walk.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Below {
    Folder,
    /// A link, or of a type the listing could not tell: maybe a folder on another mount.
    Link,
    Other,
}

/// A folder's device and inode, and its entries in name order.
struct Listing {
    id: (u64, u64),
    entries: Vec<(String, Below)>,
}

fn listing(path: &Path) -> Option<Listing> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_dir() {
        return None;
    }
    let mut entries: Vec<_> = (std::fs::read_dir(path).ok()?.flatten())
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let below = match entry.file_type() {
                Ok(t) if t.is_dir() => Below::Folder,
                Ok(t) if !t.is_symlink() => Below::Other,
                _ => Below::Link,
            };
            Some((name, below))
        })
        .collect();
    entries.sort();
    Some(Listing {
        id: (meta.dev(), meta.ino()),
        entries,
    })
}

type Seen = std::collections::HashSet<(u64, u64)>;

/// A `.desktop` file's name and text, None where unreadable.
type NamedText = (String, Option<String>);

/// `dir` and its folders, each before its subfolders and each read once, links and mount points
/// below it through [`linked`].
fn walk(dir: &Path) -> Vec<Folder> {
    let mut reached = Vec::new();
    let mounts = crate::ops::mount_points();
    let out = walk_from(
        dir,
        String::new(),
        0,
        &mut Seen::new(),
        &mut reached,
        Walking::Top,
        &mounts,
    );
    linked::keep_reached(dir, &reached);
    out
}

/// How [`walk_from`] walks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Walking<'a> {
    /// An applications directory, whose `.desktop` texts the scan reads.
    Top,
    /// A link's own listing, which reads them.
    BelowLink,
    /// To the first file of this id, as [`Walking::Top`].
    Find(&'a str),
}

/// [`walk`] from `root` at `depth`, its ids starting with `prefix`, with the links and mount points
/// below it put onto `reached`; `mounts` holds every mount point.
fn walk_from(
    root: &Path,
    prefix: String,
    depth: usize,
    seen: &mut Seen,
    reached: &mut Vec<PathBuf>,
    walking: Walking,
    mounts: &[PathBuf],
) -> Vec<Folder> {
    let below_link = walking == Walking::BelowLink;
    let wanted = |named: &str| !matches!(walking, Walking::Find(id) if id != named);
    let wanted_below = |sub: &str| !matches!(walking, Walking::Find(id) if !id.starts_with(sub));
    // The mount table names real paths; a folder that is no link is its parent's real path joined
    // with its name.
    let real = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut out = Vec::new();
    let mut todo = vec![(root.to_path_buf(), real, prefix, depth, false)];
    while let Some((path, real, prefix, depth, link)) = todo.pop() {
        if let Walking::Find(id) = walking
            && out.iter().any(|f: &Folder| f.found(id).is_some())
        {
            break;
        }
        if link {
            out.extend(linked_folders(&path, &prefix, depth, seen, reached));
            reached.push(path);
            continue;
        }
        let Some(Listing { id, entries }) = listing(&path) else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        let mut files = Vec::new();
        let mut links = Vec::new();
        let mut subs = Vec::new();
        for (name, below) in entries {
            let child = path.join(&name);
            let named = format!("{prefix}{name}");
            if let Some(id) = DesktopId::from_file_name(&named) {
                match below {
                    _ if !wanted(&named) => {}
                    Below::Link => links.push((id, name)),
                    Below::Folder => {}
                    Below::Other if below_link => {
                        let text = Text::Read(read_desktop_file(&child).ok());
                        files.push((id, child, text));
                    }
                    Below::Other => files.push((id, child, Text::Unread)),
                }
            } else if depth < MAX_DEPTH
                && below != Below::Other
                && wanted_below(&format!("{named}-"))
            {
                let real = real.join(&name);
                let link = below == Below::Link || mounts.contains(&real);
                subs.push((child, real, format!("{named}-"), depth + 1, link));
            }
        }
        reached.extend(links.iter().map(|(_, name)| path.join(name)));
        files.extend(linked_files(&path, links, |p| read_desktop_file(p).ok()));
        // Popped last-first: reversed, the folders are read in name order.
        subs.reverse();
        todo.extend(subs);
        out.push(Folder {
            path,
            files,
            linked: below_link,
        });
    }
    out
}

/// What a link's own thread found below it: each folder, named by its path below the link, with
/// the names and texts of its `.desktop` files, all in name order.
#[derive(Clone)]
struct Linked {
    folders: Vec<(Vec<String>, Vec<NamedText>)>,
    /// The walk's [`Seen`] with the folders this listing read.
    seen: Seen,
    /// The links and mount points below the link, each listed on a thread of its own.
    reached: Vec<PathBuf>,
}

/// Compares what a scan shows, as a mount may number its folders anew on each listing.
impl PartialEq for Linked {
    fn eq(&self, other: &Linked) -> bool {
        self.folders == other.folders
    }
}

impl Linked {
    fn read(link: &Path, prefix: String, depth: usize, mut seen: Seen) -> Linked {
        let mut reached = Vec::new();
        let mounts = crate::ops::mount_points();
        let folders = walk_from(
            link,
            prefix,
            depth,
            &mut seen,
            &mut reached,
            Walking::BelowLink,
            &mounts,
        );
        let folders = (folders.into_iter())
            .map(|f| {
                let below = f.path.strip_prefix(link).unwrap_or(Path::new(""));
                let rel = (below.iter())
                    .map(|n| n.to_string_lossy().into_owned())
                    .collect();
                let files = (f.files.into_iter())
                    .filter_map(|(_, path, text)| {
                        let Text::Read(text) = text else {
                            return None;
                        };
                        Some((path.file_name()?.to_str()?.to_string(), text))
                    })
                    .collect();
                (rel, files)
            })
            .collect();
        Linked {
            folders,
            seen,
            reached,
        }
    }
}

/// The `.desktop` files of `folder` named in `links`, each a link that may point onto a mount that
/// stopped answering, each `read` on a thread of its own ([`linked::read_file`]).
fn linked_files<R>(
    folder: &Path,
    links: Vec<(DesktopId, String)>,
    read: R,
) -> Vec<(DesktopId, PathBuf, Text)>
where
    R: Fn(&Path) -> Option<String> + Clone + Send + Sync + 'static,
{
    (links.into_iter())
        .map(|(id, name)| {
            let path = folder.join(name);
            let (at, read) = (path.clone(), read.clone());
            let text = linked::read_file(&path, move || read(&at)).flatten();
            (id, path, Text::Read(text))
        })
        .collect()
}

/// The folders below `link` from its listing on a thread of its own ([`linked::list`]), with the
/// links and mount points below it added to `reached`.
fn linked_folders(
    link: &Path,
    prefix: &str,
    depth: usize,
    seen: &mut Seen,
    reached: &mut Vec<PathBuf>,
) -> Vec<Folder> {
    let (owned, held, start) = (link.to_path_buf(), seen.clone(), prefix.to_string());
    let read = move || Linked::read(&owned, start.clone(), depth, held.clone());
    let Some(found) = linked::list(link, read) else {
        return Vec::new();
    };
    seen.extend(found.seen);
    reached.extend(found.reached);
    (found.folders.into_iter())
        .map(|(rel, files)| {
            let path = rel.iter().fold(link.to_path_buf(), |p, n| p.join(n));
            let prefix = rel
                .iter()
                .fold(prefix.to_string(), |p, n| format!("{p}{n}-"));
            let files = (files.into_iter())
                .filter_map(|(name, text)| {
                    let id = DesktopId::from_file_name(&format!("{prefix}{name}"))?;
                    Some((id, path.join(&name), Text::Read(text)))
                })
                .collect();
            Folder {
                path,
                files,
                linked: true,
            }
        })
        .collect()
}

/// Earlier directories override later ones by desktop-file id, and a folder's own files override
/// its subfolders'; result sorted by name, case-insensitive. An excluded entry in an earlier
/// directory still shadows the same id in later directories, per the desktop-entry spec.
pub fn scan(dirs: &[PathBuf]) -> Vec<AppEntry> {
    scan_files(dirs).0
}

/// What a list shows of an indexed entry besides its [`AppEntry`], read with it by [`scan_files`]
/// so a click or hover never reads the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryFile {
    /// The file [`find_file_in`] finds for the entry's id.
    pub path: PathBuf,
    /// [`subtitle`]'s line.
    pub subtitle: Option<String>,
    /// `Comment` in the session's language ([`localized`]); empty without one.
    pub comment: String,
    /// `Keywords` in the session's language ([`localized`]), then as written: Start search and the
    /// launcher find the entry by them.
    pub keywords: Vec<String>,
    /// `GenericName` in the session's language ([`localized`]), then as written when that
    /// differs: search finds the entry by it like a keyword.
    pub generic_names: Vec<String>,
    /// Whether `path` is below a folder reached through a link, which only the walk's own thread
    /// reads as its mount may stop answering.
    pub linked: bool,
    /// Whether a later directory holds a shown entry of the id, which comes back when this one goes.
    pub covers: bool,
}

/// `GenericName` in `locales` ([`localized`]), then as written when that differs.
fn generic_names_in(kv: &HashMap<&str, Cow<'_, str>>, locales: &[String]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let written = kv.get("GenericName").map(|v| v.as_ref());
    for n in [localized(kv, "GenericName", locales), written]
        .into_iter()
        .flatten()
    {
        let n = n.trim();
        if !n.is_empty() && !names.iter().any(|m| m == n) {
            names.push(n.to_string());
        }
    }
    names
}

/// `Keywords` in `locales` ([`localized`]), then the ones as written it lacks.
fn keywords_in(kv: &HashMap<&str, Cow<'_, str>>, locales: &[String]) -> Vec<String> {
    let mut words = split_list(localized(kv, "Keywords", locales));
    for w in split_list(kv.get("Keywords").map(|v| v.as_ref())) {
        if !words.contains(&w) {
            words.push(w);
        }
    }
    words
}

/// [`scan`], with each entry's [`EntryFile`] by id.
pub fn scan_files(dirs: &[PathBuf]) -> (Vec<AppEntry>, HashMap<DesktopId, EntryFile>) {
    let scans: Vec<DirApps> = dirs.iter().map(|d| scan_dir(d)).collect();
    merge_dirs(&scans)
}

/// One applications directory's entries by id. An excluded entry is kept as `None`, as it still
/// shadows the same id in later directories ([`merge_dirs`]).
#[derive(Debug)]
pub struct DirApps(HashMap<DesktopId, Read>);

type Read = Option<(AppEntry, EntryFile)>;

/// `dir`'s entries, a folder's own files over its subfolders'.
pub fn scan_dir(dir: &Path) -> DirApps {
    let locales = reprisekit::i18n::ui_locales();
    let mut seen: HashMap<DesktopId, Read> = HashMap::new();
    for folder in walk(dir) {
        for (id, path, text) in folder.files {
            if seen.contains_key(&id) {
                continue;
            }
            let text = match text {
                Text::Unread => read_desktop_file(&path).ok(),
                Text::Read(text) => text,
            };
            let Some(text) = text else {
                continue;
            };
            let app = parse_desktop_any_in(&text, &id, locales).map(|app| {
                let kv = desktop_entry_kv(&text);
                let comment = localized(&kv, "Comment", locales).unwrap_or_default();
                let file = EntryFile {
                    subtitle: subtitle_in(&text, locales),
                    comment: comment.to_string(),
                    keywords: keywords_in(&kv, locales),
                    generic_names: generic_names_in(&kv, locales),
                    path,
                    linked: folder.linked,
                    covers: false,
                };
                (app, file)
            });
            seen.insert(id, app);
        }
    }
    DirApps(seen)
}

/// [`scan_files`] of directories scanned one by one, earlier ones first.
pub fn merge_dirs<'a>(
    dirs: impl IntoIterator<Item = &'a DirApps>,
) -> (Vec<AppEntry>, HashMap<DesktopId, EntryFile>) {
    let mut seen: HashMap<&DesktopId, (&Read, bool)> = HashMap::new();
    for (id, app) in dirs.into_iter().flat_map(|d| &d.0) {
        let shown = app.as_ref().is_some_and(|(a, _)| a.shown);
        (seen.entry(id))
            .and_modify(|(_, covers)| *covers |= shown)
            .or_insert((app, false));
    }
    let (mut list, files): (Vec<AppEntry>, HashMap<DesktopId, EntryFile>) = seen
        .into_values()
        .filter_map(|(app, covers)| app.clone().map(|(app, file)| (app, file, covers)))
        .map(|(app, file, covers)| {
            let (id, file) = (app.id.clone(), EntryFile { covers, ..file });
            (app, (id, file))
        })
        .unzip();
    // HashMap order changes from run to run.
    list.sort_by_cached_key(listing_key);
    (list, files)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub apps: Vec<usize>,
    /// The name each of `apps` shows ([`shown_names`]).
    pub names: Vec<String>,
}

/// Freedesktop main categories in filing priority, with their folder names.
/// An application goes into the first folder here that its `Categories`
/// mention, so a "Network;Utility" browser lands in Internet, not
/// Accessories. Anything unmatched goes to "Other".
const GROUPS: &[(&str, &str)] = &[
    ("Game", "Games"),
    ("AudioVideo", "Sound and Video"),
    ("Audio", "Sound and Video"),
    ("Video", "Sound and Video"),
    ("Graphics", "Graphics"),
    ("Network", "Internet"),
    ("Office", "Office"),
    ("Development", "Programming"),
    ("Education", "Education"),
    ("Science", "Science"),
    ("Settings", "Settings"),
    ("System", "System Tools"),
    ("Utility", "Accessories"),
];

const OTHER: &str = "Other";

/// Whether `a` is one of Reprise's own programs.
pub fn is_own(a: &AppEntry) -> bool {
    crate::multicall::PROGRAMS.contains(&a.id.stem())
}

/// Which of `apps` lead their names: the shown entries, one per name. Of entries that share a
/// name, Reprise's own program leads, else the one with the lowest id, one the user added only
/// where there is no other. The menus list it first of
/// its name, search puts it first and Run starts it.
pub fn one_per_name(apps: &[AppEntry]) -> Vec<bool> {
    let rank = listing_rank;
    let mut first: HashMap<&str, usize> = HashMap::new();
    for (i, a) in apps.iter().enumerate().filter(|(_, a)| a.shown) {
        let k = first.entry(a.name.as_str()).or_insert(i);
        if rank(a) < rank(&apps[*k]) {
            *k = i;
        }
    }
    (0..apps.len())
        .map(|i| first.get(apps[i].name.as_str()) == Some(&i))
        .collect()
}

/// The listed entry ([`one_per_name`]) whose whole name is `typed`, both
/// [`reprisekit::completion::folded`]: Run starts a program by its Start menu name. A name in the
/// session's language is matched before one as written, and of names alike once folded the
/// listing's pick wins.
pub fn named(apps: &[AppEntry], typed: &str) -> Option<usize> {
    use reprisekit::completion::folded;
    let typed = folded(typed);
    if typed.is_empty() {
        return None;
    }
    let listed = one_per_name(apps);
    let pick = |is: &dyn Fn(&AppEntry) -> bool| {
        (0..apps.len())
            .filter(|&i| listed[i] && is(&apps[i]))
            .min_by_key(|&i| listing_rank(&apps[i]))
    };
    pick(&|a| folded(&a.name) == typed)
        .or_else(|| pick(&|a| a.plain_name.as_deref().is_some_and(|n| folded(n) == typed)))
}

/// Of entries sharing a name, the lowest leads: Reprise's own program, else the lowest id, those
/// the user added last.
fn listing_rank(a: &AppEntry) -> (bool, bool, DesktopId) {
    (!is_own(a), a.is_added(), a.id.clone())
}

/// Additional categories that say what a program is built with, not what it does.
const TOOLKITS: &[&str] = &[
    "GTK",
    "Qt",
    "KDE",
    "GNOME",
    "XFCE",
    "DDE",
    "Motif",
    "Java",
    "GNUstep",
    "ConsoleOnly",
];

/// The broad Settings subcategories: they file a program, but name no job of their own.
const BROAD: &[&str] = &["HardwareSettings", "DesktopSettings"];

/// The categories of `a` that say what it does: those past the main categories of [`GROUPS`],
/// [`TOOLKITS`] and the `X-` extensions.
fn jobs(a: &AppEntry) -> Vec<&str> {
    (a.categories.iter())
        .map(String::as_str)
        .filter(|c| !c.starts_with("X-") && !TOOLKITS.contains(c))
        .filter(|c| !GROUPS.iter().any(|(main, _)| main == c))
        .collect()
}

/// The Control Panel's rows of `apps`: the shown `Settings` entries, less another program's entry
/// that Reprise's program for its job stands in for. That entry has a job ([`jobs`]) other than a
/// [`BROAD`] one, and every job it has is one of a Reprise program listed there: Volume Control
/// (`Mixer`) stands in for another mixer, Printers (`HardwareSettings;Printing`) for a printer
/// manager. A program that does more (`Printing;Scanning`, `Mixer;HardwareSettings`) or only a
/// broad job stays.
pub fn control_panel(apps: &[AppEntry]) -> Vec<usize> {
    let rows: Vec<usize> = (0..apps.len())
        .filter(|&i| apps[i].shown && apps[i].in_category("Settings"))
        .collect();
    let own_jobs: Vec<Vec<&str>> = (rows.iter().map(|&i| &apps[i]))
        .filter(|a| is_own(a))
        .map(jobs)
        .collect();
    let covered = |a: &AppEntry| {
        let theirs = jobs(a);
        theirs.iter().any(|c| !BROAD.contains(c))
            && (own_jobs.iter()).any(|own| theirs.iter().all(|c| own.contains(c)))
    };
    rows.into_iter()
        .filter(|&i| is_own(&apps[i]) || !covered(&apps[i]))
        .collect()
}

/// The folder `app` is filed in: the first of [`GROUPS`] its `Categories` mention, except that
/// Reprise's own programs go by the order of their own `Categories`.
fn folder_of(app: &AppEntry) -> &'static str {
    let by_priority = || GROUPS.iter().find(|(cat, _)| app.in_category(cat));
    let own_first = || {
        let cat = app
            .categories
            .iter()
            .find(|c| GROUPS.iter().any(|(m, _)| m == c))?;
        GROUPS.iter().find(|(m, _)| m == cat)
    };
    let found = if is_own(app) {
        own_first().or_else(by_priority)
    } else {
        by_priority()
    };
    found.map(|(_, name)| *name).unwrap_or(OTHER)
}

/// The folder an entry of another program with `categories` is filed in.
pub fn folder_for(categories: &[&str]) -> &'static str {
    (GROUPS.iter().find(|(cat, _)| categories.contains(cat))).map_or(OTHER, |(_, name)| *name)
}

/// The program folders of the menus, each with the shown entries filed in it in `apps`' order.
pub fn group(apps: &[AppEntry]) -> Vec<Group> {
    let shown: Vec<usize> = (0..apps.len()).filter(|&i| apps[i].shown).collect();
    let names = shown_names(apps, &shown);
    let mut folders: Vec<Group> = Vec::new();
    for (i, name) in shown.into_iter().zip(names) {
        let folder = folder_of(&apps[i]);
        match folders.iter_mut().find(|g| g.name == folder) {
            Some(g) => {
                g.apps.push(i);
                g.names.push(name);
            }
            None => folders.push(Group {
                name: folder.into(),
                apps: vec![i],
                names: vec![name],
            }),
        }
    }
    folders.sort_by_key(|g| (g.name == OTHER, g.name.clone()));
    folders
}

/// The icon of the entry [`entry_for_app_id`] finds among those with one.
pub fn icon_for_app_id<'a>(entries: &'a [AppEntry], app_id: &AppId) -> Option<&'a str> {
    entry_for_app_id(entries, app_id, |e| e.icon.is_some()).and_then(|e| e.icon.as_deref())
}

mod appid;
mod busstart;
mod desktopid;
mod gone;
mod linked;
mod plan;
mod terminal;
mod trust;
pub use appid::{AppId, entry_for_app_id};
pub use busstart::{BusStart, bus_entry, bus_start};
pub use desktopid::DesktopId;
pub(crate) use gone::own_entry_text;
pub use gone::{Copies, Gone, file_gone, gone, is_users_entry};
pub(crate) use gone::{Installed, command_gone, is_below};
pub use linked::when_linked_folder_answers;
pub use plan::{LaunchPlan, PlannedAction, PlannedCommand, Refusal, launch_plan, shown_value};
pub use terminal::{CommandForm, command_form, in_terminal, terminal_argv};
pub use trust::{
    Allowed, NoKey, allow_failed_why, allow_shown, allow_written, key_cached, looks_allowed,
    read_trusted, read_trusted_cached, warm_key,
};
pub(crate) use trust::{TRUST_XATTR, carry_trust, mark_written, note_mac};
#[cfg(test)]
pub(crate) use trust::{is_trusted, set_trusted};

#[cfg(test)]
pub(crate) mod tests;
