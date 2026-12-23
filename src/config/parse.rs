//! Reading `config.toml` into the compositor's [`Config`]: [`repriseconf::config::Config`]
//! validates the shared keys, this the ones built from the compositor's types.

use super::{
    Action, Config, Keybind, MenuEntry, MenuTarget, QuickLaunchEntry, WORKSPACES_MAX,
    global_shortcuts, parse_chord,
};
use crate::windowrules::{WindowRule, WindowState};
use repriseconf::config::file::{
    FileConfig, FileKeybind, FileMenuChange, FileMenuEntry, FileQuickLaunch, FileWindowRule,
};
use reprisekit::interface::Interface;
use reprisekit::tr;
use std::path::{Path, PathBuf};

pub(crate) fn keeps_settings() -> String {
    tr!("misc-config-keeps-settings")
}

/// A balloon about the config file. A click on an `edit` one opens the file in the text editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub body: String,
    pub edit: bool,
}

impl Notice {
    pub fn plain(body: String) -> Notice {
        Notice { body, edit: false }
    }
}

impl Config {
    pub fn default_path() -> PathBuf {
        repriseconf::config_path()
    }

    /// The whole file or an error.
    #[cfg(test)]
    pub fn parse(text: &str) -> Result<Config, String> {
        Config::from_file(toml::from_str(text).map_err(|e| e.to_string())?)
    }

    /// `text` with every key that fails on its own left at its default; see
    /// [`repriseconf::config::lenient`].
    #[cfg(test)]
    pub fn parse_lenient(text: &str) -> Result<(Config, Vec<(String, String)>), String> {
        repriseconf::config::lenient(text, Config::from_file)
    }

    /// `text` with every key that fails on its own kept at its value in `base`, the table the
    /// running config was built from; see [`repriseconf::config::lenient_over`].
    pub fn parse_over(
        text: &str,
        base: &toml::Table,
    ) -> Result<(Config, repriseconf::config::Dropped, toml::Table), String> {
        repriseconf::config::lenient_over(text, base, Config::from_file)
    }

    /// The config `table` (as [`Config::parse_over`] returns it) builds.
    pub fn from_table(table: toml::Table) -> Result<Config, String> {
        Config::from_file(
            table
                .try_into()
                .map_err(|e: toml::de::Error| e.to_string())?,
        )
    }

    fn from_file(mut file: FileConfig) -> Result<Config, String> {
        let keybinds = file.keybinds.take();
        let globals = file.global_shortcuts.take();
        let startmenu = file.startmenu.take();
        let startmenu_changes = file.startmenu_changes.take();
        let quicklaunch = file.quicklaunch.take();
        let rules = file.window_rules.take();
        let pads = file.tablet_pads.take();
        let mut cfg = Config {
            base: repriseconf::config::Config::from_file(file)?,
            ..Config::default()
        };
        if let Some(binds) = keybinds {
            for b in &binds {
                parse_chord(&b.keys)?;
            }
            let layered = repriseconf::keybind::layered(
                binds,
                |b| (&b.keys, &b.action),
                |keys, action| FileKeybind {
                    keys: keys.into(),
                    action: action.into(),
                    command: None,
                },
            );
            cfg.keybinds = layered
                .iter()
                .map(|b| {
                    let (mods, trigger) = parse_chord(&b.keys)?;
                    Ok(Keybind {
                        mods,
                        trigger,
                        action: Action::from_parts(&b.action, b.command.as_deref())?,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
        }
        if let Some(list) = globals {
            cfg.global_shortcuts = global_shortcuts(list);
        }
        // A whole `[[startmenu]]` wins over changes to the default menu.
        let rows = match (startmenu, startmenu_changes) {
            (Some(entries), _) => Some(entries),
            (None, Some(changes)) => {
                for c in &changes {
                    c.check()?;
                }
                Some(repriseconf::config::startmenu_with(&changes))
            }
            (None, None) => None,
        };
        if let Some(entries) = rows {
            cfg.startmenu = entries
                .iter()
                .map(menu_entry)
                .collect::<Result<Vec<_>, String>>()?;
        }
        if let Some(entries) = quicklaunch {
            cfg.quicklaunch = entries
                .iter()
                .map(quicklaunch_entry)
                .collect::<Result<Vec<_>, String>>()?;
        }
        if let Some(rules) = rules {
            cfg.window_rules = rules
                .into_iter()
                .enumerate()
                .map(|(i, r)| {
                    let at = format!("window_rules #{} ({:?})", i + 1, r.app_id);
                    window_rule(r, &at)
                })
                .collect::<Result<_, _>>()?;
        }
        if let Some(pads) = pads {
            cfg.tablet_pads = pads
                .into_iter()
                .enumerate()
                .map(|(i, v)| {
                    let at = format!("tablet_pads #{}", i + 1);
                    let pad: crate::tabletpad::FilePad = v
                        .try_into()
                        .map_err(|e: toml::de::Error| format!("{at}: {e}"))?;
                    pad.parse(&at)
                })
                .collect::<Result<_, _>>()?;
        }
        Ok(cfg)
    }

    /// Whether what [`Config::load`] returned is all the user's file says: it was there and read
    /// without a notice.
    pub fn read_whole(notice: Option<&Notice>, table: &toml::Table) -> bool {
        notice.is_none() && !table.is_empty()
    }

    /// Load for startup. A key that does not parse is dropped to its
    /// default and a non-TOML file yields all defaults. Returns a notice when anything was dropped,
    /// and the table read, the base of the first reload.
    pub fn load(path: Option<&Path>) -> (Config, Option<Notice>, toml::Table) {
        let path = path
            .map(Path::to_path_buf)
            .unwrap_or_else(Config::default_path);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                log::info!("no config at {}; using defaults", path.display());
                return (Config::default(), None, toml::Table::new());
            }
            Err(e) => {
                log::error!("config {}: {e}; using defaults", path.display());
                return (
                    Config::default(),
                    Some(Notice::plain(tr!("misc-config-unreadable-at-start"))),
                    toml::Table::new(),
                );
            }
        };
        match Config::parse_over(&text, &toml::Table::new()) {
            Ok((c, dropped, table)) if dropped.is_empty() => {
                log::info!("loaded config {}", path.display());
                warn_stray_rows(&table);
                let notice = read_notice(&c, &dropped);
                (c, notice, table)
            }
            Ok((c, dropped, table)) => {
                warn_stray_rows(&table);
                for d in &dropped {
                    log::warn!(
                        "config {}: {}: {}; using its defaults",
                        path.display(),
                        d.key,
                        d.error
                    );
                }
                let notice = read_notice(&c, &dropped);
                (c, notice, table)
            }
            Err(e) => {
                log::error!("config {}: {e}; using defaults", path.display());
                let notice = broken_notice(
                    &path,
                    &parse_error(&text, &e),
                    &tr!("misc-config-started-defaults"),
                );
                (Config::default(), Some(notice), toml::Table::new())
            }
        }
    }
}

/// Logs the `[[startmenu_changes]]` rows the menu built from `table` puts at its end. Once per
/// read, which builds the menu more than once.
pub(crate) fn warn_stray_rows(table: &toml::Table) {
    if table.contains_key("startmenu") {
        return;
    }
    let changes: Option<Vec<FileMenuChange>> =
        (table.get("startmenu_changes").cloned()).and_then(|v| v.try_into().ok());
    for c in repriseconf::config::stray_rows(changes.as_deref().unwrap_or_default()) {
        log::warn!(
            "startmenu_changes: {:?} names folder {:?}, which is no default folder; the row goes at the menu's end",
            c.label.as_deref().unwrap_or("-"),
            c.folder.as_deref().unwrap_or_default()
        );
    }
}

fn quicklaunch_entry(f: &FileQuickLaunch) -> Result<QuickLaunchEntry, String> {
    let action = match (&f.action, &f.command) {
        (Some(a), cmd) => Action::from_parts(a, cmd.as_deref())?,
        (None, Some(cmd)) => Action::Spawn(cmd.clone()),
        (None, None) => {
            return Err(format!(
                "quicklaunch entry {:?} needs a command or action",
                f.label
            ));
        }
    };
    Ok(QuickLaunchEntry {
        label: f.label.clone(),
        icon: f.icon.clone().filter(|s| !s.is_empty()),
        action,
    })
}

pub(super) fn menu_entry(f: &FileMenuEntry) -> Result<MenuEntry, String> {
    f.check()?;
    if f.separator == Some(true) {
        return Ok(MenuEntry::Separator);
    }
    // `check` leaves one target of a known kind.
    let target = match (&f.action, &f.command, &f.submenu, &f.items) {
        (Some(a), cmd, _, _) => MenuTarget::Action(Action::from_parts(a, cmd.as_deref())?),
        (None, Some(cmd), _, _) => MenuTarget::Action(Action::Spawn(cmd.clone())),
        (None, None, Some(kind), _) => match kind.as_str() {
            "programs" => MenuTarget::Programs,
            "settings" => MenuTarget::Settings(
                (f.fixed.as_ref()).map(|v| v.iter().filter_map(|r| r.id.clone()).collect()),
            ),
            _ => MenuTarget::Documents,
        },
        // A label alone is a folder whose rows were all taken out.
        (None, None, None, items) => MenuTarget::Submenu(
            (items.iter().flatten())
                .map(menu_entry)
                .collect::<Result<Vec<_>, String>>()?,
        ),
    };
    let icon = repriseconf::config::shown_icon(f.action.as_deref(), f.icon.as_deref());
    Ok(MenuEntry::Item {
        label: f.label.clone().unwrap_or_default(),
        icon: icon.filter(|s| !s.is_empty()).map(str::to_string),
        target,
        tip: f.tip.clone().filter(|s| !s.is_empty()),
    })
}

fn window_rule(f: FileWindowRule, at: &str) -> Result<WindowRule, String> {
    if f.app_id.is_empty() {
        return Err(format!("{at}: app_id is empty"));
    }
    let size = match f.size {
        None => None,
        Some([w, h]) if (1..=32767).contains(&w) && (1..=32767).contains(&h) => {
            Some((w as i32, h as i32))
        }
        Some([w, h]) => {
            return Err(format!(
                "{at}: size must be two numbers from 1 to 32767, got [{w}, {h}]"
            ));
        }
    };
    let span = -32768..=32767;
    let position = match f.position {
        None => None,
        Some([x, y]) if span.contains(&x) && span.contains(&y) => Some((x as i32, y as i32)),
        Some([x, y]) => {
            return Err(format!(
                "{at}: position must be two numbers from -32768 to 32767, got [{x}, {y}]"
            ));
        }
    };
    let state = f
        .state
        .map(|s| {
            WindowState::parse(&s).ok_or_else(|| {
                format!(
                    "{at}: state {s:?} is not one of {}",
                    WindowState::ALL.map(WindowState::name).join(", ")
                )
            })
        })
        .transpose()?;
    let desktop = f
        .desktop
        .map(|n| {
            usize::try_from(n)
                .ok()
                .filter(|n| (1..=WORKSPACES_MAX).contains(n))
                .map(|n| n - 1)
                .ok_or_else(|| {
                    format!("{at}: desktop must be between 1 and {WORKSPACES_MAX}, got {n}")
                })
        })
        .transpose()?;
    Ok(WindowRule {
        app_id: f.app_id,
        title: f.title,
        size,
        position,
        output: f.output,
        state,
        desktop,
        always_on_top: f.always_on_top,
        sticky: f.sticky,
        tab_group: f.tab_group,
        from_menu: f.from_menu.unwrap_or(false),
    })
}

/// The notice after a read that built `cfg`: the colour scheme its interface lacks, the other
/// keys it dropped, then the `[glass]` keys it read in `[appearance]`'s stead. None when there is
/// none of them.
pub(crate) fn read_notice(
    cfg: &Config,
    dropped: &[repriseconf::config::DroppedKey],
) -> Option<Notice> {
    let mut body = Vec::new();
    let scheme = (dropped.iter())
        .find(|d| d.key == "appearance.color_scheme")
        .and_then(|d| Some((d.value.as_str()?, scheme_in_use(cfg)?)));
    if let Some((name, used)) = scheme {
        body.push(tr!(
            "misc-config-scheme-missing",
            interface = cfg.interface.as_str(),
            scheme = reprisekit::elide::shorten(
                reprisefs::names::shown_line(name, usize::MAX),
                SCHEME_CHARS
            ),
            used = used
        ));
    }
    let rest: Vec<_> = (dropped.iter())
        .filter(|d| scheme.is_none() || d.key != "appearance.color_scheme")
        .cloned()
        .collect();
    if !rest.is_empty() {
        body.push(dropped_notice(&rest));
    }
    if !cfg.moved.is_empty() {
        body.push(tr!("misc-config-moved", keys = cfg.moved.join(", ")));
    }
    (!body.is_empty()).then(|| Notice::plain(body.join("\n")))
}

/// The most of a scheme name from config.toml a notice shows.
const SCHEME_CHARS: usize = 64;

/// The scheme `cfg`'s interface wears, for the interfaces that read `color_scheme`.
fn scheme_in_use(cfg: &Config) -> Option<&str> {
    match cfg.interface {
        Interface::Classic if cfg.dark && !cfg.classic_high_contrast() => {
            (cfg.dark_color_scheme.as_deref()).or(Some(repriseconf::config::CLASSIC_DARK_SCHEME))
        }
        Interface::Classic => (cfg.color_scheme.as_deref())
            .or_else(|| reprisekit::schemes::name_of(&reprisekit::theme::ColorScheme::DEFAULT)),
        Interface::Blue => Some(cfg.blue_variant.name()),
        Interface::Glass => None,
    }
}

/// The notice naming the keys a read dropped, saying which kept their previous values and which
/// took their defaults.
pub(crate) fn dropped_notice(dropped: &[repriseconf::config::DroppedKey]) -> String {
    let keys: Vec<&str> = dropped.iter().map(|d| d.key.as_str()).collect();
    let keys_where = |kept: bool| -> Vec<&str> {
        (dropped.iter().filter(|d| d.kept == kept))
            .map(|d| d.key.as_str())
            .collect()
    };
    let (old, reset) = (keys_where(true), keys_where(false));
    let what = if reset.is_empty() {
        tr!("misc-config-dropped-kept")
    } else if old.is_empty() {
        tr!("misc-config-dropped-reset")
    } else {
        tr!(
            "misc-config-dropped-mixed",
            kept = old.join(", "),
            reset = reset.join(", ")
        )
    };
    tr!("misc-config-dropped", keys = keys.join(", "), what = what)
}

/// Why a config file was refused whole: where toml stopped reading it (1-based line, column in
/// characters) and its message, or no place for TOML that builds no config.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ParseError {
    pub at: Option<(usize, usize)>,
    pub message: String,
}

/// The [`ParseError`] for `text`, which [`Config::parse_over`] refused with `error`.
pub(crate) fn parse_error(text: &str, error: &str) -> ParseError {
    let Err(e) = toml::from_str::<toml::Table>(text) else {
        return ParseError {
            at: None,
            message: error.lines().next().unwrap_or_default().trim().to_string(),
        };
    };
    let lines: Vec<&str> = (e.message().lines().map(str::trim))
        .filter(|l| !l.is_empty())
        .collect();
    ParseError {
        at: e.span().map(|s| position(text, s.start)),
        message: lines.join(", "),
    }
}

/// The 1-based line and column of byte `at` of `text`, numbered as toml's own error message does.
fn position(text: &str, at: usize) -> (usize, usize) {
    let bytes = text.as_bytes();
    let Some(last) = bytes.len().checked_sub(1) else {
        return (1, at + 1);
    };
    let index = at.min(last);
    let line_start = (bytes[..index].iter().rposition(|&b| b == b'\n')).map_or(0, |i| i + 1);
    let line = bytes[..line_start].iter().filter(|&&b| b == b'\n').count();
    let column = std::str::from_utf8(&bytes[line_start..=index])
        .map_or(index - line_start, |s| s.chars().count() - 1);
    (line + 1, column + at - index + 1)
}

/// The notice for the config file at `path` that `e` refused; `then` says what Reprise runs with.
pub(crate) fn broken_notice(path: &Path, e: &ParseError, then: &str) -> Notice {
    let name = file_name(path);
    let at = match e.at {
        Some((line, column)) => tr!(
            "misc-config-error-at",
            line = line.to_string(),
            column = column.to_string()
        ),
        None => String::new(),
    };
    Notice {
        body: tr!(
            "misc-config-broken",
            name = name.as_ref(),
            at = at,
            message = e.message.trim_end_matches('.'),
            then = then
        ),
        edit: true,
    }
}

/// The notice for the config file at `path`, there but unreadable with `e`, on a reload.
pub(crate) fn unreadable_notice(path: &Path, e: &std::io::Error) -> Notice {
    Notice::plain(tr!(
        "misc-config-unreadable",
        file = file_name(path).as_ref(),
        reason = e.kind().to_string(),
        then = keeps_settings()
    ))
}

fn file_name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
}
