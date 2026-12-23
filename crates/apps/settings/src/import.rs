//! Import from GNOME and Plasma: their settings read, never written, as the changes Settings' model
//! makes; the picked ones go into `config.toml` and the Quick Launch folder.

mod gnome;
mod plasma;

use crate::model::{self, CLICK_METHODS, Choices, HOT_CORNERS, POSITIONS, Settings};
use crate::pages::speed_text;
use crate::{quickpage, welcome};
use reprisefs::apps::{AppEntry, DesktopId};
use reprisefs::quicklaunch as ql;
use reprisekit::controls::importsheet::{Line, Source};
use reprisekit::controls::welcome::TEXT_SIZES;
use reprisekit::tr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Mouse,
    Touchpad,
}

/// A pinned program: a desktop entry, or the default program for a type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launcher {
    Id(DesktopId),
    Default(&'static str),
}

/// One setting found on the other desktop, in Reprise's terms.
#[derive(Clone, Debug, PartialEq)]
pub enum Setting {
    /// A picture's path and one of [`POSITIONS`]' values.
    Wallpaper {
        path: String,
        position: &'static str,
    },
    Dark(bool),
    /// xkb's comma-separated lists.
    Layouts {
        layout: String,
        variant: String,
    },
    KbModel(String),
    KbOptions(String),
    LayoutPerWindow(bool),
    RepeatRate(i64),
    RepeatDelay(i64),
    /// Tenths, -10 to 10.
    Speed(Device, i64),
    Accel(Device, bool),
    Natural(Device, bool),
    /// The primary and secondary buttons swapped.
    LeftHanded(Device, bool),
    TapToClick(bool),
    TwoFingerScroll(bool),
    TwoFingerTapRight(bool),
    DisableWhileTyping(bool),
    /// One of [`CLICK_METHODS`]' values.
    ClickMethod(&'static str),
    TouchpadEnabled(bool),
    DisableWithMouse(bool),
    /// Percent, one of [`TEXT_SIZES`].
    TextSize(u32),
    NightLight(bool),
    /// Kelvin.
    NightTemperature(i64),
    /// From and to as "21:00", or `None` for sunset to sunrise.
    NightSchedule(Option<(String, String)>),
    CursorTheme(String),
    CursorSize(i64),
    DoubleClick(i64),
    Desktops(i64),
    /// The top left corner opens the overview, or no corner does.
    HotCorner(bool),
    Favourite(Launcher),
    /// Not found but implied by favourites: the Quick Launch programs lead the task row.
    Pinned(bool),
    /// A keyboard shortcut the user changed or added, its action and its chords, for the
    /// Shortcuts page.
    Shortcut(String),
    /// Found, but Reprise has no setting for it: what it is, its value and why.
    Other {
        what: String,
        value: String,
        why: String,
    },
}

fn no_setting() -> String {
    tr!("import-no-setting")
}
/// `[metrics] double_click_ms`'s largest value.
fn clock_why() -> String {
    tr!("import-clock-why")
}
fn look() -> String {
    tr!("import-look-why")
}
fn ime() -> String {
    tr!("import-ime-why")
}

fn other(what: &str, value: &str, why: String) -> Setting {
    Setting::Other {
        what: what.into(),
        value: value.into(),
        why,
    }
}

/// -1..1 as tenths.
fn tenths(v: f64) -> i64 {
    (v.clamp(-1.0, 1.0) * 10.0).round() as i64
}

/// The text size step nearest `p` percent.
fn percent(p: f64) -> u32 {
    (TEXT_SIZES.iter().copied())
        .min_by_key(|s| (f64::from(*s) - p).abs().round() as i64)
        .unwrap_or(100)
}

fn on(b: bool) -> String {
    if b {
        tr!("import-on")
    } else {
        tr!("import-off")
    }
}

fn label(choices: &Choices, v: &str) -> String {
    (choices.iter())
        .find(|(name, _)| *name == v)
        .map_or_else(|| v.to_string(), |(_, l)| l())
}

/// "us,de" with ",nodeadkeys" as "us, de (nodeadkeys)".
fn layouts_text(layout: &str, variant: &str) -> String {
    if layout.is_empty() {
        return tr!("import-system-default");
    }
    let mut variants = variant.split(',');
    let parts: Vec<String> = layout
        .split(',')
        .map(|l| match variants.next().filter(|v| !v.is_empty()) {
            Some(v) => format!("{l} ({v})"),
            None => l.to_string(),
        })
        .collect();
    parts.join(", ")
}

fn device(d: Device, mouse: String, pad: String) -> String {
    match d {
        Device::Mouse => mouse,
        Device::Touchpad => pad,
    }
}

impl Setting {
    fn what(&self) -> String {
        use Setting::*;
        match self {
            Wallpaper { .. } => tr!("import-wallpaper"),
            Dark(_) => tr!("import-dark-style"),
            Layouts { .. } => tr!("import-keyboard-layouts"),
            KbModel(_) => tr!("import-keyboard-model"),
            KbOptions(_) => tr!("import-keyboard-options"),
            LayoutPerWindow(_) => tr!("import-layout-per-window"),
            RepeatRate(_) => tr!("import-key-repeat-rate"),
            RepeatDelay(_) => tr!("import-key-repeat-delay"),
            Speed(d, _) => device(*d, tr!("import-mouse-speed"), tr!("import-touchpad-speed")),
            Accel(d, _) => device(
                *d,
                tr!("import-mouse-acceleration"),
                tr!("import-touchpad-acceleration"),
            ),
            Natural(d, _) => device(
                *d,
                tr!("import-mouse-natural-scrolling"),
                tr!("import-touchpad-natural-scrolling"),
            ),
            LeftHanded(d, _) => device(
                *d,
                tr!("import-mouse-left-handed-buttons"),
                tr!("import-touchpad-left-handed-buttons"),
            ),
            TapToClick(_) => tr!("import-tap-to-click"),
            TwoFingerScroll(_) => tr!("import-two-finger-scrolling"),
            TwoFingerTapRight(_) => tr!("import-two-finger-tap-right-clicks"),
            DisableWhileTyping(_) => tr!("import-touchpad-off-while-typing"),
            ClickMethod(_) => tr!("import-touchpad-click-method"),
            TouchpadEnabled(_) => tr!("import-touchpad"),
            DisableWithMouse(_) => tr!("import-touchpad-off-with-a-mouse"),
            TextSize(_) => tr!("import-text-size"),
            NightLight(_) => tr!("import-night-light"),
            NightTemperature(_) => tr!("import-night-light-warmth"),
            NightSchedule(_) => tr!("import-night-light-hours"),
            CursorTheme(_) => tr!("import-pointer-theme"),
            CursorSize(_) => tr!("import-pointer-size"),
            DoubleClick(_) => tr!("import-double-click-time"),
            Desktops(_) => tr!("import-virtual-desktops"),
            HotCorner(_) => tr!("import-hot-corner"),
            Favourite(_) => tr!("import-quick-launch"),
            Pinned(_) => tr!("import-quick-launch-as-task-buttons"),
            Shortcut(_) => tr!("import-shortcut"),
            Other { what, .. } => what.clone(),
        }
    }

    /// Lay the setting over `s`. Favourites and greyed rows touch nothing.
    fn apply(&self, s: &mut Settings) {
        use Setting::*;
        match self {
            Wallpaper { path, position } => {
                s.wallpaper = path.clone();
                s.wallpaper_position = position.to_string();
            }
            Dark(d) => welcome::set_dark(s, *d),
            Layouts { layout, variant } => {
                s.kb_layout = layout.clone();
                s.kb_variant = variant.clone();
            }
            KbModel(m) => s.kb_model = m.clone(),
            KbOptions(o) => s.kb_options = o.clone(),
            LayoutPerWindow(b) => s.layout_per_window = *b,
            RepeatRate(r) => {
                s.repeat_rate = (*r).clamp(0, repriseconf::config::REPEAT_RATE_MAX.into())
            }
            RepeatDelay(d) => s.repeat_delay = (*d).clamp(0, i32::MAX.into()),
            Speed(Device::Mouse, v) => s.mouse_speed = *v,
            Speed(Device::Touchpad, v) => s.touchpad_speed = *v,
            Accel(Device::Mouse, b) => s.mouse_accel = *b,
            Accel(Device::Touchpad, b) => s.touchpad_accel = *b,
            Natural(Device::Mouse, b) => s.mouse_natural = *b,
            Natural(Device::Touchpad, b) => s.touchpad_natural = *b,
            LeftHanded(Device::Mouse, b) => s.mouse_left_handed = *b,
            LeftHanded(Device::Touchpad, b) => s.touchpad_left_handed = *b,
            TapToClick(b) => s.tap_to_click = *b,
            TwoFingerScroll(b) => s.two_finger_scroll = *b,
            TwoFingerTapRight(b) => s.two_finger_tap_right_click = *b,
            DisableWhileTyping(b) => s.disable_while_typing = *b,
            ClickMethod(m) => s.click_method = m.to_string(),
            TouchpadEnabled(b) => s.touchpad_enabled = *b,
            DisableWithMouse(b) => s.disable_with_mouse = *b,
            TextSize(p) => s.text_size = (*p).into(),
            NightLight(b) => s.nl_enabled = *b,
            NightTemperature(k) => s.nl_temperature = (*k).clamp(1000, 6500),
            NightSchedule(None) => s.nl_schedule = "sun".into(),
            NightSchedule(Some((from, to))) => {
                s.nl_schedule = "fixed".into();
                s.nl_from = from.clone();
                s.nl_to = to.clone();
            }
            CursorTheme(t) => s.cursor_theme = t.clone(),
            CursorSize(n) => {
                s.cursor_size = (*n).clamp(0, repriseconf::config::CURSOR_SIZE_MAX.into());
            }
            DoubleClick(ms) => {
                s.double_click_ms = (*ms).clamp(0, repriseconf::config::METRIC_MAX.into())
            }
            Desktops(n) => s.desktops = (*n).clamp(1, model::DESKTOPS_MAX),
            HotCorner(b) => s.hot_corner = if *b { "top-left" } else { "none" }.into(),
            Pinned(b) => s.taskbar_pinned = *b,
            Favourite(_) | Shortcut(_) | Other { .. } => {}
        }
    }

    /// What `s` says for this setting, as the sheet shows it.
    fn shown(&self, s: &Settings) -> String {
        use Setting::*;
        match self {
            Wallpaper { .. } if s.wallpaper.is_empty() => tr!("import-none"),
            // A built-in picture always fills the screen.
            Wallpaper { .. } if s.wallpaper.starts_with("reprise:") => s.wallpaper.clone(),
            Wallpaper { .. } => format!(
                "{} ({})",
                s.wallpaper,
                label(POSITIONS, &s.wallpaper_position)
            ),
            Dark(_) => on(welcome::dark(s)),
            Layouts { .. } => layouts_text(&s.kb_layout, &s.kb_variant),
            KbModel(_) if s.kb_model.is_empty() => tr!("pages-input-model-default"),
            KbModel(_) => s.kb_model.clone(),
            KbOptions(_) if s.kb_options.is_empty() => tr!("import-none"),
            KbOptions(_) => s.kb_options.clone(),
            LayoutPerWindow(_) => on(s.layout_per_window),
            RepeatRate(_) => tr!("import-per-second", n = s.repeat_rate.to_string()),
            RepeatDelay(_) => tr!("import-ms", n = s.repeat_delay.to_string()),
            Speed(Device::Mouse, _) => speed_text(s.mouse_speed),
            Speed(Device::Touchpad, _) => speed_text(s.touchpad_speed),
            Accel(Device::Mouse, _) => on(s.mouse_accel),
            Accel(Device::Touchpad, _) => on(s.touchpad_accel),
            Natural(Device::Mouse, _) => on(s.mouse_natural),
            Natural(Device::Touchpad, _) => on(s.touchpad_natural),
            LeftHanded(Device::Mouse, _) => on(s.mouse_left_handed),
            LeftHanded(Device::Touchpad, _) => on(s.touchpad_left_handed),
            TapToClick(_) => on(s.tap_to_click),
            TwoFingerScroll(_) => on(s.two_finger_scroll),
            TwoFingerTapRight(_) => on(s.two_finger_tap_right_click),
            DisableWhileTyping(_) => on(s.disable_while_typing),
            ClickMethod(_) => label(CLICK_METHODS, &s.click_method),
            TouchpadEnabled(_) => on(s.touchpad_enabled),
            DisableWithMouse(_) => on(s.disable_with_mouse),
            TextSize(_) => tr!("import-percent", n = s.text_size.to_string()),
            NightLight(_) => on(s.nl_enabled),
            NightTemperature(_) => tr!("import-kelvin", n = s.nl_temperature.to_string()),
            NightSchedule(_) if s.nl_schedule == "sun" => tr!("import-sunset-to-sunrise"),
            NightSchedule(_) => tr!(
                "import-night-range",
                from = s.nl_from.to_string(),
                to = s.nl_to.to_string()
            ),
            CursorTheme(_) if s.cursor_theme.is_empty() => tr!("import-the-sessions"),
            CursorTheme(_) => s.cursor_theme.clone(),
            CursorSize(_) if s.cursor_size == 0 => tr!("import-the-sessions"),
            CursorSize(_) => tr!("import-px", n = s.cursor_size.to_string()),
            DoubleClick(_) => tr!("import-ms", n = s.double_click_ms.to_string()),
            Desktops(_) => s.desktops.to_string(),
            HotCorner(_) => label(HOT_CORNERS, &s.hot_corner),
            Pinned(_) => on(s.taskbar_pinned),
            Favourite(_) | Shortcut(_) | Other { .. } => String::new(),
        }
    }
}

/// What the import looks up on this machine.
pub trait System {
    /// Desktop entry `id`, installed and shown, and its file.
    fn app(&self, id: &DesktopId) -> Option<(AppEntry, PathBuf)>;
    /// The default program for `mime`, and its file.
    fn default_app(&self, mime: &str) -> Option<(AppEntry, PathBuf)>;
    fn is_file(&self, path: &Path) -> bool;
    /// The Quick Launch folder's file names.
    fn quick_launch(&self) -> Vec<String>;
}

/// This session's programs, files and Quick Launch folder.
pub struct Live {
    apps: Vec<AppEntry>,
    files: std::collections::HashMap<DesktopId, reprisefs::apps::EntryFile>,
    quick: Option<PathBuf>,
}

impl Live {
    pub fn new() -> Live {
        let (apps, files) = reprisefs::apps::scan_files(&reprisefs::apps::default_dirs());
        Live {
            apps,
            files,
            quick: ql::dir(),
        }
    }
}

impl Default for Live {
    fn default() -> Live {
        Live::new()
    }
}

impl System for Live {
    fn app(&self, id: &DesktopId) -> Option<(AppEntry, PathBuf)> {
        let a = self.apps.iter().find(|a| a.id == *id && a.shown)?;
        Some((a.clone(), self.files.get(id)?.path.clone()))
    }
    fn default_app(&self, mime: &str) -> Option<(AppEntry, PathBuf)> {
        let a = reprisefs::props::default_app_entry(mime, &self.apps)?;
        Some((a.clone(), self.files.get(&a.id)?.path.clone()))
    }
    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }
    fn quick_launch(&self) -> Vec<String> {
        self.quick.as_deref().map(ql::files).unwrap_or_default()
    }
}

/// What a checked row writes.
#[derive(Clone, Debug, PartialEq)]
pub enum Write {
    Config(Setting),
    /// A program and its desktop entry's file.
    QuickLaunch(Box<AppEntry>, PathBuf),
}

/// A desktop's settings as the sheet lists them, each change with what it writes.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub name: &'static str,
    /// The rows: changes, then shortcuts, then the other greyed ones.
    pub lines: Vec<Line>,
    /// Parallel to the changes among `lines`.
    pub writes: Vec<Write>,
}

impl Plan {
    pub fn source(&self) -> Source {
        Source {
            name: self.name.into(),
            lines: self.lines.clone(),
        }
    }
}

/// Why a found wallpaper can't be taken, if it can't.
fn picture_refused(path: &str, sys: &dyn System) -> Option<String> {
    if !reprisefs::pictures::is_picture(Path::new(path)) {
        return Some(tr!("import-reprise-shows-jpeg-png-bmp-jpeg"));
    }
    (!sys.is_file(Path::new(path))).then(|| tr!("import-the-file-is-missing"))
}

/// Why Apply would refuse `want` when it takes `base` (the file's settings) as they are.
fn refused(want: &Settings, base: &Settings) -> Option<String> {
    let err = model::validate(want, base).err()?;
    model::validate(base, base).is_ok().then_some(err)
}

/// The rows `found` makes against `config` (config.toml's text): each setting that would change
/// something, in order, then the ones Reprise can't take, greyed with why.
pub fn plan(name: &'static str, found: &[Setting], config: &str, sys: &dyn System) -> Plan {
    let s = model::load(config);
    let mut changes: Vec<(Line, Write)> = Vec::new();
    let mut greyed: Vec<Line> = Vec::new();
    let mut shortcuts: Vec<Line> = Vec::new();
    let grey = |what: String, why: &str, value: String| Line {
        what,
        now: why.into(),
        new: value,
        greyed: true,
        shortcut: false,
    };
    let quick = sys.quick_launch();
    let mut favourites = 0;
    let pinned = Setting::Pinned(true);
    let found = found.iter().chain(
        found
            .iter()
            .any(|f| matches!(f, Setting::Favourite(_)))
            .then_some(&pinned),
    );
    for f in found {
        let what = f.what();
        match f {
            Setting::Shortcut(value) => shortcuts.push(Line {
                shortcut: true,
                ..grey(what, &tr!("import-shortcut-why"), value.clone())
            }),
            Setting::Other { value, why, .. } => greyed.push(grey(what, why, value.clone())),
            Setting::Favourite(l) => {
                let app = match l {
                    Launcher::Id(id) => sys.app(id),
                    Launcher::Default(mime) => sys.default_app(mime),
                };
                let Some((app, file)) = app else {
                    let value = match l {
                        Launcher::Id(id) => id.stem().to_string(),
                        Launcher::Default(mime) => {
                            tr!("import-default-program-for", mime = mime.to_string())
                        }
                    };
                    greyed.push(grey(what, &tr!("import-not-installed"), value));
                    continue;
                };
                let taken = quick.iter().any(|q| app.id == *q)
                    || changes
                        .iter()
                        .any(|(_, w)| matches!(w, Write::QuickLaunch(a, _) if a.id == app.id));
                if taken {
                    continue;
                }
                favourites += 1;
                let line = Line {
                    what,
                    now: String::new(),
                    new: app.name.clone(),
                    greyed: false,
                    shortcut: false,
                };
                changes.push((line, Write::QuickLaunch(Box::new(app), file)));
            }
            Setting::Pinned(_) if favourites == 0 => {}
            f => {
                let mut t = s.clone();
                f.apply(&mut t);
                let why = match f {
                    Setting::Wallpaper { path, .. } => picture_refused(path, sys),
                    _ => refused(&t, &s),
                };
                if let Some(why) = why {
                    let value = match f {
                        Setting::Wallpaper { path, .. } => path.clone(),
                        Setting::Dark(d) => on(*d),
                        _ => f.shown(&t),
                    };
                    greyed.push(grey(what, &why, value));
                    continue;
                }
                if t == s {
                    continue;
                }
                let line = Line {
                    what,
                    now: f.shown(&s),
                    new: f.shown(&t),
                    greyed: false,
                    shortcut: false,
                };
                changes.push((line, Write::Config(f.clone())));
            }
        }
    }
    let (mut lines, writes): (Vec<Line>, Vec<Write>) = changes.into_iter().unzip();
    lines.extend(shortcuts);
    lines.extend(greyed);
    Plan {
        name,
        lines,
        writes,
    }
}

/// Write `picked` (rows of a [`Plan`]): config settings into the file at `config` through Settings'
/// model, as Apply would, programs into the Quick Launch folder `quick` after its own. Every
/// program's entry is read first, so one that can't be read writes nothing at all.
pub fn write(config: &Path, quick: Option<&Path>, picked: &[&Write]) -> Result<(), String> {
    let settings: Vec<&Setting> = (picked.iter())
        .filter_map(|w| match w {
            Write::Config(s) => Some(s),
            Write::QuickLaunch(..) => None,
        })
        .collect();
    let apps: Vec<(&AppEntry, String)> = (picked.iter())
        .filter_map(|w| match w {
            Write::QuickLaunch(a, file) => Some((&**a, file)),
            Write::Config(_) => None,
        })
        .map(|(a, file)| {
            let text = reprisefs::apps::read_desktop_file(file)
                .map_err(|e| format!("{}: {e}", file.display()))?;
            Ok((a, text))
        })
        .collect::<Result<_, String>>()?;
    let dir = match apps.is_empty() {
        true => None,
        false => Some(quick.ok_or(&tr!("import-there-is-no-quick-launch-folder"))?),
    };
    if !settings.is_empty() {
        let written = repriseconf::edit(config, |text| {
            let base = model::load(text);
            let mut want = base.clone();
            for s in &settings {
                s.apply(&mut want);
            }
            if let Some(why) = refused(&want, &base) {
                return Err(why);
            }
            model::save(text, &want, &base)
        });
        written.map_err(|e| e.to_string())??;
    }
    let Some(dir) = dir else {
        return Ok(());
    };
    let mut order: Vec<String> = quickpage::load(dir).into_iter().map(|l| l.file).collect();
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // The program's own entry, under its own name, so the taskbar matches its windows.
    for (a, text) in apps {
        let name = ql::unique_name(dir, a.id.as_str());
        std::fs::write(dir.join(&name), text).map_err(|e| e.to_string())?;
        order.push(name);
    }
    ql::write_order(dir, &order).map_err(|e| e.to_string())
}

/// Why `dconf dump /` gave no settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unread {
    NoProgram,
    Failed,
}

/// How long `dconf dump /` may take: its database lies under home, which may not answer.
const DUMP_WAIT: Duration = Duration::from_secs(10);

/// `dconf dump /`'s output.
fn dconf_dump() -> Result<String, Unread> {
    let mut dump = Command::new("dconf");
    dumped(dump.args(["dump", "/"]), DUMP_WAIT)
}

/// What `dump` prints within `wait`.
fn dumped(dump: &mut Command, wait: Duration) -> Result<String, Unread> {
    use reprisefs::subprocess::{self, Error};
    dump.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    match subprocess::run(dump, wait) {
        Ok(ran) if ran.status.success() => Ok(ran.stdout),
        Ok(ran) => {
            log::warn!("dconf dump / exited with {}", ran.status);
            Err(Unread::Failed)
        }
        Err(Error::Spawn(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            log::info!("no GNOME settings read: dconf is not installed");
            Err(Unread::NoProgram)
        }
        Err(e) => {
            log::warn!("no GNOME settings read: dconf: {e}");
            Err(Unread::Failed)
        }
    }
}

/// The package that installs the `dconf` program here.
fn dconf_package() -> &'static str {
    reprisefs::sysinfo::family().pick("dconf", "dconf-cli")
}

fn modified(path: &Path) -> SystemTime {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// What [`find`] read in this account.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// The settings GNOME and Plasma left, the desktop used last first; one that left none is not
    /// listed.
    pub desktops: Vec<(&'static str, Vec<Setting>)>,
    /// GNOME or a GTK program left settings that only the `dconf` program reads, and it is not
    /// installed: the package that has it. The import window names it only when nothing was found.
    pub dconf_missing: Option<&'static str>,
}

/// The settings GNOME and Plasma left in this account.
pub fn find() -> Found {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Found::default();
    };
    let config = reprisexdg::config_home().unwrap_or_else(|| home.join(".config"));
    read(
        &config,
        &home.to_string_lossy(),
        dconf_dump(),
        dconf_package(),
    )
}

/// [`find`] over the config folder `config`, the home folder `home` and GNOME's `dump`.
fn read(config: &Path, home: &str, dump: Result<String, Unread>, package: &'static str) -> Found {
    let gnome_file = config.join("dconf/user");
    let dconf_missing = (dump == Err(Unread::NoProgram) && gnome_file.exists()).then_some(package);
    let mut found = Vec::new();
    if let Ok(dump) = dump {
        found.push((modified(&gnome_file), "GNOME", gnome::settings(&dump)));
    }
    let s = plasma::settings(config, home);
    found.push((modified(&config.join("kdeglobals")), "Plasma", s));
    found.retain(|(_, _, s)| !s.is_empty());
    found.sort_by_key(|(when, ..)| std::cmp::Reverse(*when));
    Found {
        desktops: found.into_iter().map(|(_, n, s)| (n, s)).collect(),
        dconf_missing,
    }
}

#[cfg(test)]
mod tests;
