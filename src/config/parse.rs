//! [`repriseconf::config::Config`] validates the shared keys, this the ones built from the
//! compositor's types.

use super::{
    Action, Config, Keybind, MenuEntry, MenuTarget, WORKSPACES_MAX, global_shortcuts, parse_chord,
};
use crate::windowrules::{WindowRule, WindowState};
use repriseconf::config::ParseError;
use repriseconf::config::file::{
    FileConfig, FileKeybind, FileMenuChange, FileMenuEntry, FileWindowRule,
};
use reprisekit::interface::Interface;
use reprisekit::tr;
use std::path::Path;

pub(crate) fn keeps_settings() -> String {
    tr!("misc-config-keeps-settings")
}

/// A click on an `edit` one opens the file in the text editor.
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
    pub fn parse(text: &str) -> Result<Config, String> {
        Config::from_file(toml::from_str(text).map_err(|e| e.to_string())?)
    }

    /// While no config.toml could be read ([`repriseconf::config::UNREAD`]).
    pub fn unread() -> Config {
        Config::parse(repriseconf::config::UNREAD).expect("it parses")
    }

    /// Keys that fail take their default; see [`repriseconf::config::lenient`].
    #[cfg(test)]
    pub fn parse_lenient(text: &str) -> Result<(Config, Vec<(String, String)>), ParseError> {
        repriseconf::config::lenient(text, Config::from_file)
    }

    /// Keys that fail keep their value in `base`, the table the running config was built from; see
    /// [`repriseconf::config::lenient_over`].
    pub fn parse_over(
        text: &str,
        base: &toml::Table,
    ) -> Result<(Config, repriseconf::config::Dropped, toml::Table), ParseError> {
        repriseconf::config::lenient_over(text, base, Config::from_file)
    }

    pub fn from_table(table: toml::Table) -> Result<Config, String> {
        Config::from_file(table.try_into().map_err(|e: toml::de::Error| e.to_string())?)
    }

    fn from_file(mut file: FileConfig) -> Result<Config, String> {
        let keybinds = file.keybinds.take();
        let globals = file.global_shortcuts.take();
        let startmenu = file.startmenu.take();
        let startmenu_changes = file.startmenu_changes.take();
        let rules = file.window_rules.take();
        let pads = file.tablet_pads.take();
        let mut cfg =
            Config { base: repriseconf::config::Config::from_file(file)?, ..Config::default() };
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
            cfg.startmenu = entries.iter().map(menu_entry).collect::<Result<Vec<_>, String>>()?;
        }
        if let Some(rules) = rules {
            // No number: a read tries each entry alone, and `DroppedKey::key` has its place.
            cfg.window_rules = rules
                .into_iter()
                .map(|r| {
                    let at = format!("window_rules ({:?})", r.app_id);
                    window_rule(r, &at)
                })
                .collect::<Result<_, _>>()?;
        }
        if let Some(pads) = pads {
            cfg.tablet_pads = pads
                .into_iter()
                .map(|v| {
                    let pad: crate::tabletpad::FilePad =
                        v.try_into().map_err(|e: toml::de::Error| format!("tablet_pads: {e}"))?;
                    pad.parse("tablet_pads")
                })
                .collect::<Result<_, _>>()?;
        }
        Ok(cfg)
    }

    /// Whether what [`Config::load`] returned is all the user's file says.
    pub fn read_whole(notice: Option<&Notice>, table: &toml::Table) -> bool {
        notice.is_none() && !table.is_empty()
    }

    /// For startup. A key that does not parse takes its default, and a non-TOML file yields
    /// [`Config::unread`]. The table is the base of the first reload.
    pub fn load(path: &Path) -> (Config, Option<Notice>, toml::Table) {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                log::info!("no config at {}; using defaults", path.display());
                return (Config::default(), None, toml::Table::new());
            }
            Err(e) => {
                log::error!("config {}: {e}; using defaults", path.display());
                let notice = unreadable_notice(path, &e, tr!("misc-config-started-defaults"));
                return (Config::unread(), Some(notice), toml::Table::new());
            }
        };
        match Config::parse_over(&text, &toml::Table::new()) {
            Ok((c, dropped, table)) => {
                log::info!("loaded config {}", path.display());
                warn_stray_rows(&table);
                let notice = read_notice(path, &c, &dropped);
                (c, notice, table)
            }
            Err(e) => {
                log::error!("config {}: {e}; using defaults", path.display());
                let notice = broken_notice(path, &e, &tr!("misc-config-started-defaults"));
                (Config::unread(), Some(notice), toml::Table::new())
            }
        }
    }
}

/// Logs the `[[startmenu_changes]]` rows the menu puts at its end. Once per read, which builds the
/// menu more than once.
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
            (items.iter().flatten()).map(menu_entry).collect::<Result<Vec<_>, String>>()?,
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
            return Err(format!("{at}: size must be two numbers from 1 to 32767, got [{w}, {h}]"));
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
            WindowState::named(&s).ok_or_else(|| {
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
        keep_awake: f.keep_awake,
        tab_group: f.tab_group,
        from_menu: f.from_menu,
    })
}

/// The colour scheme `cfg`'s interface lacks, then the other keys the read of `path` dropped, each
/// of which is logged.
pub(crate) fn read_notice(
    path: &Path,
    cfg: &Config,
    dropped: &[repriseconf::config::DroppedKey],
) -> Option<Notice> {
    for d in dropped {
        let kept = if d.kept { "keeping its previous value" } else { "using its default" };
        log::warn!("config {}: {}: {}; {kept}", path.display(), d.key, d.error);
    }
    let mut body = Vec::new();
    let scheme = (dropped.iter())
        .find(|d| d.key == "appearance.color_scheme")
        .and_then(|d| Some((d.value.as_str()?, scheme_in_use(cfg)?)));
    if let Some((name, used)) = scheme {
        body.push(tr!(
            "misc-config-scheme-missing",
            interface = cfg.interface.name(),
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
    if let [one] = rest.as_slice() {
        let why = one.error.trim().replace('\n', " ");
        let why = reprisefs::names::shown_line(&why, usize::MAX);
        body.push(tr!("misc-config-mistake", why = reprisekit::elide::shorten(why, MISTAKE_CHARS)));
    }
    if body.is_empty() {
        return None;
    }
    body.push(tr!("misc-config-open"));
    Some(Notice { body: body.join("\n"), edit: true })
}

/// The most of a scheme name from config.toml a notice shows.
const SCHEME_CHARS: usize = 64;

/// The most of a mistake's text a notice shows.
const MISTAKE_CHARS: usize = 160;

/// None for an interface that does not read `color_scheme`.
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

/// Says which of the dropped keys kept their previous values and which took their defaults.
pub(crate) fn dropped_notice(dropped: &[repriseconf::config::DroppedKey]) -> String {
    let keys: Vec<&str> = dropped.iter().map(|d| d.key.as_str()).collect();
    let keys_where = |kept: bool| -> Vec<&str> {
        (dropped.iter().filter(|d| d.kept == kept)).map(|d| d.key.as_str()).collect()
    };
    let (keys, kept, reset) = (keys.join(", "), keys_where(true), keys_where(false));
    if reset.is_empty() {
        tr!("misc-config-dropped-kept", keys = keys)
    } else if kept.is_empty() {
        tr!("misc-config-dropped-reset", keys = keys)
    } else {
        let (kept, reset) = (kept.join(", "), reset.join(", "));
        tr!("misc-config-dropped-mixed", keys = keys, kept = kept, reset = reset)
    }
}

/// `then` says what Reprise runs with.
pub(crate) fn broken_notice(path: &Path, e: &ParseError, then: &str) -> Notice {
    let name = file_name(path);
    let (line, column) = match e.at {
        Some((line, column)) => (line.to_string(), column.to_string()),
        None => ("none".into(), String::new()),
    };
    Notice {
        body: tr!(
            "misc-config-broken",
            name = name.as_ref(),
            line = line,
            column = column,
            message = e.message.trim_end_matches('.'),
            then = then
        ),
        edit: true,
    }
}

/// For a file that is there but not readable. `then` as [`broken_notice`]'s.
pub(crate) fn unreadable_notice(path: &Path, e: &std::io::Error, then: String) -> Notice {
    Notice::plain(tr!(
        "misc-config-unreadable",
        file = file_name(path).as_ref(),
        reason = e.kind().to_string(),
        then = then
    ))
}

fn file_name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()
}
