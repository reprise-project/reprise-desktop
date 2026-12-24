//! Reading `config.toml` into a validated [`Config`](super::Config).

use super::file::{AutoFlag, FileAppearance, FileConfig, FileGlass};
use super::{
    CURSOR_SIZE_MAX, ClickMethod, Config, DIM_INACTIVE_MAX, EFFECTS_MS_MAX, EffectsConfig,
    FontSmoothing, HIDDEN_FRAME_RATE_MAX, HotCorner, IdleOverrides, MAX_POSITION, MenuAnimation,
    OnConnect, OutputConfig, OutputMode, PREVIEW_FPS_MAX, PointerConfig, PowerAction,
    REPEAT_RATE_MAX, SNAP_DISTANCE_MAX, STARTMENU_PROGRAMS_MAX, SWITCH_MS_MAX, ShortcutOverlay,
    StartMenuStyle, StartPlace, SwitchStyle, SwitcherConfig, TabletConfig, TaskbarButtons,
    TaskbarConfig, TitleDoubleClick, Transform, VrrPolicy, WORKSPACES_MAX, parse_contrast,
    parse_subpixel, quarter_scale, switcher_size,
};
use reprisekit::interface::Interface;
use reprisekit::theme::{Color, FontConfig};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// The keys `[mouse]` and `[touchpad]` share.
struct PointerKeys {
    speed: Option<f64>,
    acceleration: Option<bool>,
    natural_scroll: Option<bool>,
    scroll_speed: Option<f64>,
    middle_emulation: Option<bool>,
    left_handed: Option<bool>,
}

fn apply_pointer(cfg: &mut PointerConfig, section: &str, k: PointerKeys) -> Result<(), String> {
    if let Some(v) = k.speed {
        if !(-1.0..=1.0).contains(&v) {
            return Err(format!("{section}.speed must be between -1 and 1"));
        }
        cfg.speed = v;
    }
    if let Some(v) = k.acceleration {
        cfg.acceleration = v;
    }
    if let Some(v) = k.natural_scroll {
        cfg.natural_scroll = v;
    }
    if let Some(v) = k.scroll_speed {
        if !PointerConfig::SCROLL_SPEED.contains(&v) {
            return Err(format!("{section}.scroll_speed must be between 0.1 and 10"));
        }
        cfg.scroll_speed = v;
    }
    if let Some(v) = k.middle_emulation {
        cfg.middle_emulation = v;
    }
    if let Some(v) = k.left_handed {
        cfg.left_handed = v;
    }
    Ok(())
}

/// Largest `[metrics]` value, pixels or milliseconds: everything past it
/// is a typo, and the consumers do their arithmetic unclamped.
pub const METRIC_MAX: i32 = 10_000;

pub(super) fn home_path(s: &str, home: Option<&std::ffi::OsStr>) -> Result<PathBuf, String> {
    let path = match (s.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => Path::new(home).join(rest),
        (Some(_), None) => return Err(format!("{s:?} starts with ~/ and HOME is not set")),
        (None, _) => PathBuf::from(s),
    };
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(format!("{s:?} must be an absolute path or start with ~/"))
    }
}

pub(super) fn wallpaper_image(
    s: &str,
    home: Option<&std::ffi::OsStr>,
) -> Result<Option<PathBuf>, String> {
    if s.is_empty() {
        return Ok(None);
    }
    if s.starts_with("~/") {
        return home_path(s, home)
            .map(Some)
            .map_err(|e| format!("wallpaper.image {e}"));
    }
    Ok(Some(PathBuf::from(s)))
}

/// A glass-tinted built-in resolves to a concrete variant, so a new glass colour
/// or mode is a new path and the wallpaper redraws.
/// `adaptive_sync` as `key` gives it: true, false or "fullscreen".
fn vrr_policy(v: AutoFlag, key: &str) -> Result<VrrPolicy, String> {
    match v {
        AutoFlag::Flag(on) => Ok(VrrPolicy::of(on)),
        AutoFlag::Word(w) => VrrPolicy::word(&w)
            .ok_or_else(|| format!("{key} = {w:?} is not true, false or \"fullscreen\"")),
    }
}

fn builtin_path(
    b: reprisekit::wallpapers::Builtin,
    glass: &reprisekit::glass::Settings,
) -> PathBuf {
    PathBuf::from(reprisekit::interfaces::resolve_wallpaper(b, glass).uri())
}

/// A wallpaper key's picture: a built-in's resolved `reprise:` path, else the file; None for "".
fn picture(s: &str, glass: &reprisekit::glass::Settings) -> Result<Option<PathBuf>, String> {
    match reprisekit::wallpapers::Builtin::from_uri(s) {
        Some(b) => Ok(Some(builtin_path(
            b.map_err(|e| format!("wallpaper.image {e}"))?,
            glass,
        ))),
        None => wallpaper_image(s, std::env::var_os("HOME").as_deref()),
    }
}

/// `o`'s own `wallpaper` and `wallpaper_position`; None when it sets neither ("" is unset). A bad
/// value is left out with a warning, so it never costs the output its mode or scale.
fn output_wallpaper(
    o: &super::file::FileOutput,
    glass: &reprisekit::glass::Settings,
) -> Option<super::OutputWallpaper> {
    let plain = o.wallpaper.as_deref() == Some(super::PLAIN_WALLPAPER);
    let own = o.wallpaper.as_deref().filter(|_| !plain);
    let image = own.and_then(|s| match picture(s, glass) {
        Ok(p) => p,
        Err(e) => {
            let key = format!("outputs.{}.wallpaper", o.name);
            log::warn!("config: {}", e.replace("wallpaper.image", &key));
            None
        }
    });
    let position = (o.wallpaper_position.as_deref())
        .filter(|p| !p.is_empty())
        .and_then(|p| {
            let parsed = reprisekit::wallpaper::Position::parse(p);
            if parsed.is_none() {
                log::warn!(
                    "config: outputs.{}.wallpaper_position {p:?} is not fill, fit, stretch, tile, center or span",
                    o.name
                );
            }
            parsed
        });
    (image.is_some() || plain || position.is_some()).then(|| super::OutputWallpaper {
        name: o.name.clone(),
        image,
        plain,
        position,
    })
}

/// `text` read by `build`, with every key that fails on its own left out: a table's
/// failing keys alone (`taskbar.position`), an array's failing entries alone (`tablets[2]`),
/// any other top-level key whole. Returns what
/// `build` made and the dropped keys; Err only when `text` is not TOML.
pub fn lenient<T>(
    text: &str,
    build: impl Fn(FileConfig) -> Result<T, String>,
) -> Result<(T, Vec<(String, String)>), String> {
    let (t, dropped, _) = lenient_over(text, &toml::Table::new(), build)?;
    Ok((t, dropped.into_iter().map(|d| (d.key, d.error)).collect()))
}

/// A key a lenient read left out.
#[derive(Debug, Clone, PartialEq)]
pub struct DroppedKey {
    /// `terminal`, `taskbar.position` or `tablets[1]`.
    pub key: String,
    pub error: String,
    /// The value the file gave it.
    pub value: toml::Value,
    /// It took its value in `base` rather than its default.
    pub kept: bool,
}

/// The keys a lenient read left out.
pub type Dropped = Vec<DroppedKey>;

/// [`lenient`] with each dropped key taking its value in `base` (the table the running config
/// was built from), when it has one, instead of its default. A dropped array entry takes back
/// the running entry [`running_entry`] picks. Also returns the table built, the `base` of the
/// next read.
pub fn lenient_over<T>(
    text: &str,
    base: &toml::Table,
    build: impl Fn(FileConfig) -> Result<T, String>,
) -> Result<(T, Dropped, toml::Table), String> {
    let mut table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    let read = table.clone();
    let from_table =
        |t: toml::Table| build(t.try_into().map_err(|e: toml::de::Error| e.to_string())?);
    let alone = |key: &str, value: toml::Value| toml::Table::from_iter([(key.to_string(), value)]);
    let mut dropped = Vec::new();
    for (key, value) in table.iter_mut() {
        let Err(e) = from_table(alone(key, value.clone())) else {
            continue;
        };
        if let toml::Value::Table(inner) = value {
            let fails = |t: toml::Table| from_table(alone(key, toml::Value::Table(t))).err();
            // A key failing with its `PARTNERS` is bad when it also fails on its own, or when the
            // keys of its group each pass on their own and clash together.
            let bad: Vec<(String, String, toml::Value)> = (inner.iter())
                .filter_map(|(name, v)| {
                    let mut group = with_partners(key, name, inner);
                    let partners = group.len();
                    group.extend(
                        (inner.iter())
                            .filter(|(k, v)| {
                                leans_on(key, name, k) && fails(alone(k, (*v).clone())).is_none()
                            })
                            .map(|(k, v)| (k.clone(), v.clone())),
                    );
                    let together = fails(group.clone())?;
                    // A key leaning on a sound one is the bad one, and its error is the one read with it.
                    if group.len() > partners {
                        return Some((name.clone(), together, v.clone()));
                    }
                    if let Some(e) = fails(alone(name, v.clone())) {
                        return Some((name.clone(), e, v.clone()));
                    }
                    let clash = group.len() > 1
                        && (group.iter()).all(|(k, v)| fails(alone(k, v.clone())).is_none());
                    clash.then(|| (name.clone(), together, v.clone()))
                })
                .collect();
            let mut kept = inner.clone();
            for (name, ..) in &bad {
                kept.remove(name);
            }
            // Keys that fail only together and are not in `PARTNERS` drop the table whole.
            if !bad.is_empty() && from_table(alone(key, toml::Value::Table(kept.clone()))).is_ok() {
                for (name, e, v) in bad {
                    dropped.push((format!("{key}.{name}"), e.trim_end().to_string(), v));
                }
                *inner = kept;
                continue;
            }
        }
        if let toml::Value::Array(entries) = value {
            let bad: Vec<(usize, String)> = (entries.iter().enumerate())
                .filter_map(|(i, v)| {
                    let one = toml::Value::Array(vec![v.clone()]);
                    from_table(alone(key, one)).err().map(|e| (i, e))
                })
                .collect();
            let kept: Vec<toml::Value> = (entries.iter().enumerate())
                .filter(|(i, _)| !bad.iter().any(|(b, _)| b == i))
                .map(|(_, v)| v.clone())
                .collect();
            let kept_builds = || from_table(alone(key, toml::Value::Array(kept.clone()))).is_ok();
            if !bad.is_empty() && !kept.is_empty() && kept_builds() {
                for (i, e) in bad {
                    let v = entries[i].clone();
                    dropped.push((format!("{key}[{i}]"), e.trim_end().to_string(), v));
                }
                *entries = kept;
                continue;
            }
        }
        dropped.push((key.clone(), e.trim_end().to_string(), value.clone()));
    }
    table.retain(|key, _| !dropped.iter().any(|(k, ..)| k == key));
    // One key at a time: a restored value that fails against the new file's keys stays default.
    // Entries come in index order, so a restored entry goes back at its own index.
    let mut out = Vec::with_capacity(dropped.len());
    for (key, error, value) in dropped {
        let mut next = table.clone();
        let restored = if let Some((t, name)) = key.split_once('.') {
            (base.get(t).and_then(|b| b.get(name)))
                .zip(next.get_mut(t).and_then(|t| t.as_table_mut()))
                .map(|(value, inner)| inner.insert(name.to_string(), value.clone()))
                .is_some()
        } else if let Some((a, i)) = array_entry(&key) {
            let entry = running_entry(&read, base, a, i);
            let entries = next.get_mut(a).and_then(|v| v.as_array_mut());
            entry
                .zip(entries)
                .map(|(entry, entries)| entries.insert(i.min(entries.len()), entry.clone()))
                .is_some()
        } else {
            base.get(&key)
                .map(|value| next.insert(key.clone(), value.clone()))
                .is_some()
        };
        let kept = restored && from_table(next.clone()).is_ok();
        if kept {
            table = next;
        }
        out.push(DroppedKey {
            key,
            error,
            value,
            kept,
        });
    }
    Ok((from_table(table.clone())?, out, table))
}

/// A table's `mode`, and its `dark_from` and `dark_to` when it sets either.
type TableMode = (Option<super::AppearanceMode>, Option<(u32, u32)>);

/// One table's `mode`, and its hours when it sets either time (the other at its default).
fn read_mode(table: &str, [mode, from, to]: [Option<String>; 3]) -> Result<TableMode, String> {
    let mode = mode
        .map(|m| {
            super::AppearanceMode::parse(&m)
                .ok_or_else(|| format!("[{table}] mode = {m:?} is not light, dark, night or hours"))
        })
        .transpose()?;
    if from.is_none() && to.is_none() {
        return Ok((mode, None));
    }
    let d = super::ModeConfig::default();
    let time = |key: &str, text: Option<String>, default: u32| match text {
        None => Ok(default),
        Some(t) => super::parse_hhmm(&t)
            .ok_or_else(|| format!("[{table}] {key} {t:?} is not a time like \"19:00\"")),
    };
    let hours = (time("dark_from", from, d.from)?, time("dark_to", to, d.to)?);
    if hours.0 == hours.1 {
        return Err(format!("[{table}] dark_from and dark_to must differ"));
    }
    Ok((mode, Some(hours)))
}

/// `[appearance] mode`, `dark_from` and `dark_to`. Under Glass (`glass_applies`) `[glass]`'s
/// mode stands in where `[appearance]` has none, and its hours where `[appearance]` has none;
/// every `[glass]` key set then goes into `moved`. `[glass]`'s keys are checked either way.
fn mode_config(
    appearance: [Option<String>; 3],
    glass: [Option<String>; 3],
    glass_applies: bool,
    moved: &mut Vec<String>,
) -> Result<super::ModeConfig, String> {
    let names = ["mode", "dark_from", "dark_to"];
    if glass_applies {
        let set = names.iter().zip(&glass).filter(|(_, v)| v.is_some());
        moved.extend(set.map(|(k, _)| format!("glass.{k}")));
    }
    let (mode, hours) = read_mode("appearance", appearance)?;
    let (old_mode, old_hours) = match read_mode("glass", glass)? {
        old if glass_applies => old,
        _ => (None, None),
    };
    let d = super::ModeConfig::default();
    let (from, to) = hours.or(old_hours).unwrap_or((d.from, d.to));
    Ok(super::ModeConfig {
        mode: mode.or(old_mode).unwrap_or_default(),
        from,
        to,
    })
}

/// Keys `Config::from_file` checks against each other, so a lenient read tries each with its
/// partners from the file rather than their defaults.
const PARTNERS: &[(&str, &[&str])] = &[
    ("appearance", &["dark_from", "dark_to"]),
    ("glass", &["dark_from", "dark_to"]),
    ("night_light", &["from", "to"]),
    ("night_light", &["latitude", "longitude"]),
];

/// Keys `Config::from_file` checks against a key that is checked alone: a lenient read tries
/// the first with the second when the second passes alone, and drops only the first.
const LEANS_ON: &[(&str, &str, &str)] = &[("appearance", "color_scheme", "interface")];

/// Whether key `name` of table `table` is checked against key `other` ([`LEANS_ON`]).
fn leans_on(table: &str, name: &str, other: &str) -> bool {
    LEANS_ON.contains(&(table, name, other))
}

/// Key `name` of table `table`, with its [`PARTNERS`] that `inner` holds.
fn with_partners(table: &str, name: &str, inner: &toml::Table) -> toml::Table {
    let group = PARTNERS
        .iter()
        .find(|(t, keys)| *t == table && keys.contains(&name))
        .map_or(&[][..], |(_, keys)| keys);
    (inner.iter())
        .filter(|(k, _)| *k == name || group.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// `name[i]` split into the array's name and the index.
fn array_entry(key: &str) -> Option<(&str, usize)> {
    let (name, rest) = key.split_once('[')?;
    Some((name, rest.strip_suffix(']')?.parse().ok()?))
}

/// The entry of `base`'s array `a` that entry `i` of `read`'s stands for: the one with the
/// same `name`, or the one at `i` when the entry has no name. None for `startmenu_changes`,
/// whose entries act by their place among the others, so the one at `i` is another change.
fn running_entry<'a>(
    read: &toml::Table,
    base: &'a toml::Table,
    a: &str,
    i: usize,
) -> Option<&'a toml::Value> {
    if a == "startmenu_changes" {
        return None;
    }
    let running = base.get(a)?.as_array()?;
    match read.get(a)?.as_array()?.get(i)?.get("name") {
        Some(name) => running.iter().find(|e| e.get("name") == Some(name)),
        None => running.get(i),
    }
}

impl Config {
    /// The whole file or an error.
    pub fn parse(text: &str) -> Result<Config, String> {
        Config::from_file(toml::from_str(text).map_err(|e| e.to_string())?)
    }

    /// `text` with every top-level key that fails on its own left at its default; see [`lenient`].
    pub fn parse_lenient(text: &str) -> Result<(Config, Vec<(String, String)>), String> {
        lenient(text, Config::from_file)
    }

    /// The defaults of a file naming `interface` and nothing else.
    pub fn default_for(interface: Interface) -> Config {
        Config::default_for_style(interface, reprisekit::glass::Style::Glass)
    }

    /// The defaults of a file naming `interface` and `[glass] style` and nothing else.
    pub fn default_for_style(interface: Interface, style: reprisekit::glass::Style) -> Config {
        Config::from_file(FileConfig {
            appearance: Some(FileAppearance {
                interface: Some(interface.as_str().into()),
                ..FileAppearance::default()
            }),
            glass: Some(FileGlass {
                style: Some(style.as_str().into()),
                ..FileGlass::default()
            }),
            ..FileConfig::default()
        })
        .expect("an interface alone is a valid file")
    }

    /// `file` validated. The keys whose types are the compositor's (`keybinds`,
    /// `global_shortcuts`, `startmenu`, `startmenu_changes`, `quicklaunch`, `window_rules`,
    /// `tablet_pads`) are left to it.
    pub fn from_file(file: FileConfig) -> Result<Config, String> {
        let mut cfg = Config::default();
        if let Some(t) = file.terminal {
            cfg.terminal = t;
        }
        if let Some(v) = file.script_terminal {
            cfg.script_terminal = reprisefs::program::ScriptEnd::parse(&v)
                .ok_or_else(|| format!("script_terminal = {v:?} is not stay or close"))?;
        }
        if let Some(v) = file.script_open {
            cfg.script_open = reprisefs::program::ScriptOpen::parse(&v)
                .ok_or_else(|| format!("script_open = {v:?} is not run or terminal"))?;
        }
        if let Some(v) = file.confirm_scripts {
            cfg.confirm_scripts = v;
        }
        cfg.task_manager = file.task_manager;
        if file.renderer.is_some() {
            cfg.retired.push("renderer".into());
        }
        let appearance = file.appearance.unwrap_or_default();
        if let Some(s) = appearance.interface {
            cfg.interface = Interface::parse(&s).ok_or_else(|| {
                format!("[appearance] interface = {s:?} is not classic, blue or glass")
            })?;
        }
        cfg.color_scheme = appearance.color_scheme;
        cfg.dark_color_scheme = appearance.dark_color_scheme;
        let appearance_mode = [appearance.mode, appearance.dark_from, appearance.dark_to];
        if cfg.interface == Interface::Blue
            && let Some(name) = cfg.color_scheme.as_deref()
        {
            cfg.blue_variant = reprisekit::blue::Variant::from_name(name).ok_or_else(|| {
                format!("[appearance] color_scheme = {name:?} is not a Blue scheme")
            })?;
        }
        let mut glass_mode = [None, None, None];
        if let Some(g) = file.glass {
            if let Some(name) = g.color {
                cfg.glass.color = reprisekit::glass::color_named(&name).ok_or_else(|| {
                    format!("[glass] color = {name:?} is neither a colour name nor #RRGGBB")
                })?;
            }
            if let Some(i) = g.intensity {
                if i > 100 {
                    return Err(format!("[glass] intensity must be 0 to 100, got {i}"));
                }
                cfg.glass.intensity = i;
            }
            if let Some(t) = g.transparency {
                cfg.glass.transparency = t;
            }
            if let Some(b) = g.blur {
                let max = reprisekit::glass::BLUR_MAX;
                if !(1..=max).contains(&b) {
                    return Err(format!("[glass] blur must be 1 to {max}, got {b}"));
                }
                cfg.glass.blur = b;
            }
            if let Some(on) = g.streaks {
                cfg.glass.streaks = on;
            }
            if let Some(f) = g.fast_drag {
                cfg.glass.fast_drag = f;
            }
            if let Some(f) = g.blur_frames {
                cfg.glass.blur_frames = f;
            }
            if let Some(r) = g.blur_rate {
                cfg.glass.blur_rate = r;
            }
            if let Some(o) = g.orb_glow {
                if o > 100 {
                    return Err(format!("[glass] orb_glow must be 0 to 100, got {o}"));
                }
                cfg.glass.orb_glow = o;
            }
            if let Some(t) = g.transmission {
                if t.iter().any(|&c| c > 100) {
                    return Err(format!(
                        "[glass] transmission must be three values from 0 to 100, got {t:?}"
                    ));
                }
                cfg.glass.transmission = t;
            }
            if let Some(l) = g.inactive_lift {
                let max = reprisekit::glass::INACTIVE_LIFT_MAX;
                if l > max {
                    return Err(format!("[glass] inactive_lift must be 0 to {max}, got {l}"));
                }
                cfg.glass.inactive_lift = l;
            }
            glass_mode = [g.mode, g.dark_from, g.dark_to];
            if let Some(m) = g.material {
                cfg.glass.material = reprisekit::glass::Material::parse(&m).ok_or_else(|| {
                    format!("[glass] material = {m:?} is not frosted, smoked or molten")
                })?;
            }
            if let Some(f) = g.frame {
                cfg.glass.frame = reprisekit::glass::Frame::parse(&f)
                    .ok_or_else(|| format!("[glass] frame = {f:?} is not rounded or square"))?;
            }
            if let Some(v) = g.style {
                cfg.glass.style = reprisekit::glass::Style::parse(&v)
                    .ok_or_else(|| format!("[glass] style = {v:?} is not glass or onyx"))?;
            }
            cfg.glass.opaque_when_maximized = g
                .opaque_when_maximized
                .unwrap_or(cfg.glass.style == reprisekit::glass::Style::Onyx);
            if let Some(m) = g.onyx_menu {
                cfg.glass.onyx_menu =
                    Some(reprisekit::glass::Mode::parse(&m).ok_or_else(|| {
                        format!("[glass] onyx_menu = {m:?} is not light or dark")
                    })?);
            }
            if let Some(n) = g.notification_style {
                cfg.glass.notification =
                    reprisekit::glass::NotifyStyle::parse(&n).ok_or_else(|| {
                        format!(
                            "[glass] notification_style = {n:?} is not lozenge, halo or droplet"
                        )
                    })?;
            }
        }
        cfg.taskbar = TaskbarConfig::default_for_style(cfg.interface, cfg.glass.style);
        cfg.startmenu_style = StartMenuStyle::default_for(cfg.interface);
        if let Some(s) = &file.startmenu_style {
            cfg.startmenu_style = StartMenuStyle::parse(s)
                .ok_or_else(|| format!("startmenu_style = {s:?} is not classic, blue or glass"))?;
        }
        cfg.switcher = SwitcherConfig::default_for(cfg.interface);
        cfg.window_shake = cfg.interface == Interface::Glass;
        cfg.effects = EffectsConfig::default_for(cfg.interface);
        if let Some(t) = file.taskbar {
            if let Some(p) = t.position {
                cfg.taskbar.position =
                    reprisekit::taskbar::Edge::from_name(&p).ok_or_else(|| {
                        format!("[taskbar] position = {p:?} is not bottom, top, left or right")
                    })?;
            }
            if let Some(b) = t.buttons {
                cfg.taskbar.buttons = TaskbarButtons::parse(&b).ok_or_else(|| {
                    format!("[taskbar] buttons = {b:?} is not combine, when_full, never or group")
                })?;
            }
            let flags = [
                (t.pinned, &mut cfg.taskbar.pinned),
                (t.small_icons, &mut cfg.taskbar.small_icons),
                (t.show_desktop_button, &mut cfg.taskbar.show_desktop_button),
                (t.peek, &mut cfg.taskbar.peek),
                (t.tray_overflow, &mut cfg.taskbar.tray_overflow),
                (t.badges, &mut cfg.taskbar.badges),
                (t.per_monitor_buttons, &mut cfg.taskbar.per_monitor_buttons),
                (t.all_displays, &mut cfg.taskbar.all_displays),
                (t.network_meter, &mut cfg.taskbar.network_meter),
                (t.calendar_events, &mut cfg.taskbar.calendar_events),
                (t.auto_hide, &mut cfg.taskbar.auto_hide),
                (t.reveal_on_edge, &mut cfg.taskbar.reveal_on_edge),
                (t.reveal_on_keys, &mut cfg.taskbar.reveal_on_keys),
                (t.reveal_on_attention, &mut cfg.taskbar.reveal_on_attention),
            ];
            for (v, at) in flags {
                if let Some(v) = v {
                    *at = v;
                }
            }
            if let Some(f) = t.attention_flash {
                use super::appearance::ATTENTION_FLASH_MAX;
                cfg.taskbar.attention_flash = u32::try_from(f)
                    .ok()
                    .filter(|f| *f <= ATTENTION_FLASH_MAX)
                    .ok_or_else(|| {
                        format!(
                            "[taskbar] attention_flash must be between 0 and {ATTENTION_FLASH_MAX} seconds, got {f}"
                        )
                    })?;
            }
            if let Some(w) = t.side_width {
                cfg.taskbar.side_width =
                    i32::try_from(w).ok().filter(|w| *w >= 0).ok_or_else(|| {
                        format!(
                            "[taskbar] side_width must be between 0 and {}, got {w}",
                            i32::MAX
                        )
                    })?;
            }
            if let Some(r) = t.rows {
                cfg.taskbar.rows = i32::try_from(r).ok().filter(|r| *r >= 1).ok_or_else(|| {
                    format!("[taskbar] rows must be between 1 and {}, got {r}", i32::MAX)
                })?;
            }
            if let Some(v) = t.icons_off {
                use reprisekit::trayart::SystemIcon;
                let off = &mut cfg.taskbar.icons_off;
                off.clear();
                for name in v {
                    let Some(icon) = SystemIcon::from_name(&name) else {
                        // Skipped, so a name from a later build leaves the rest of the file
                        // readable; the tray's write keeps it.
                        static WARNED: AtomicBool = AtomicBool::new(false);
                        if !WARNED.swap(true, Relaxed) {
                            log::warn!(
                                "config: [taskbar] icons_off: {name:?} is unknown and is left out"
                            );
                        }
                        continue;
                    };
                    if !off.contains(&icon) {
                        off.push(icon);
                    }
                }
            }
        }
        // `[glass]`'s mode keys apply under Glass only.
        let glass_applies = cfg.interface == Interface::Glass;
        cfg.mode = mode_config(appearance_mode, glass_mode, glass_applies, &mut cfg.moved)?;
        cfg.dark = cfg.mode.mode == super::AppearanceMode::Dark;
        cfg.glass.mode = if cfg.dark {
            reprisekit::glass::Mode::Dark
        } else {
            reprisekit::glass::Mode::Light
        };
        // Glass wears a High Contrast scheme named here and ignores any other name.
        cfg.glass.contrast = (cfg.color_scheme.as_deref())
            .filter(|_| cfg.interface == Interface::Glass)
            .and_then(reprisekit::glass::contrast::Contrast::named);
        cfg.theme = reprisekit::interfaces::theme_with(
            cfg.interface,
            cfg.blue_variant,
            cfg.dark,
            &cfg.glass,
        );
        let look_bar = cfg.theme.metrics.taskbar_height;
        // Classic and Blue already run small icons at their usual height. A
        // `[metrics] taskbar_height` other than the look's own still wins over the small bar.
        if cfg.interface == Interface::Glass && cfg.taskbar.small_icons {
            reprisekit::interfaces::small_bar(&mut cfg.theme, &cfg.glass);
        }
        let dark_name = (cfg.dark_color_scheme.as_deref()).unwrap_or(super::CLASSIC_DARK_SCHEME);
        let dark_colors = (reprisekit::schemes::scheme(dark_name))
            .filter(|c| c.is_dark())
            .ok_or_else(|| {
                format!(
                    "[appearance] dark_color_scheme = {dark_name:?} is not a dark Classic scheme"
                )
            })?;
        let mut picked_over = match cfg.dark {
            true => {
                let glass = reprisekit::glass::Settings {
                    mode: reprisekit::glass::Mode::Light,
                    ..cfg.glass
                };
                reprisekit::interfaces::theme_with(cfg.interface, cfg.blue_variant, false, &glass)
                    .colors
            }
            false => cfg.theme.colors.clone(),
        };
        if cfg.interface == Interface::Classic {
            if let Some(name) = cfg.color_scheme.as_deref() {
                picked_over = reprisekit::schemes::scheme(name).ok_or_else(|| {
                    format!("[appearance] color_scheme = {name:?} is not a Classic scheme")
                })?;
            }
            cfg.theme.colors = match cfg.dark && !cfg.classic_high_contrast() {
                true => dark_colors,
                false => picked_over.clone(),
            };
        }
        let colors = file.colors.unwrap_or_default();
        let mut pins = Vec::with_capacity(colors.len());
        for (name, value) in &colors {
            let c = Color::parse(value).ok_or_else(|| format!("bad color {value:?} for {name}"))?;
            pins.push((name.as_str(), c));
        }
        (cfg.theme.colors)
            .pin(&picked_over, &pins)
            .map_err(|name| format!("unknown color name {name:?}"))?;
        let mut metrics = file.metrics.unwrap_or_default();
        let own_bar = super::own_taskbar(metrics.get("taskbar_height").copied(), look_bar);
        if own_bar {
            metrics.remove("taskbar_height");
        }
        for (name, value) in metrics {
            if !(0..=METRIC_MAX).contains(&value) {
                return Err(format!(
                    "metrics.{name} must be between 0 and {METRIC_MAX}, got {value}"
                ));
            }
            if !cfg.theme.metrics.set(&name, value) {
                return Err(format!("unknown metric name {name:?}"));
            }
        }
        // The tray centres an icon in a well 6 px inside the bar.
        let min_taskbar = reprisekit::icon::ICON_SIZE + 6;
        if cfg.theme.metrics.taskbar_height < min_taskbar {
            return Err(format!(
                "metrics.taskbar_height must be >= {min_taskbar}, got {}",
                cfg.theme.metrics.taskbar_height
            ));
        }
        if let Some(f) = file.fonts {
            if let Some(fam) = f.family {
                cfg.theme.fonts.family = fam;
            }
            if let Some(s) = f.size_px {
                let (min, max) = (FontConfig::SIZE_PX_MIN, FontConfig::SIZE_PX_MAX);
                if !(min..=max).contains(&s) {
                    return Err(format!(
                        "fonts.size_px must be between {min} and {max}, got {s}"
                    ));
                }
                cfg.theme.fonts.size_px = s;
            }
            if let Some(a) = f.antialias {
                cfg.theme.fonts.antialias = a;
            }
            if let Some(s) = f.subpixel {
                cfg.subpixel = parse_subpixel(&s).ok_or_else(|| {
                    format!("[fonts] subpixel = {s:?} is not off, auto, rgb or bgr")
                })?;
            }
            if let Some(s) = f.contrast {
                cfg.text_contrast = parse_contrast(&s).ok_or_else(|| {
                    format!("[fonts] contrast = {s:?} is not off, mild or strong")
                })?;
            }
            cfg.theme.fonts.shell_dlg = f.shell_dlg.filter(|s| !s.trim().is_empty());
        }
        if let Some(b) = file.startmenu_banner {
            cfg.startmenu_banner = b;
        }
        if let Some(v) = file.startmenu_places {
            cfg.startmenu_places = Vec::new();
            for name in v {
                let place = StartPlace::from_name(&name).ok_or_else(|| {
                    format!(
                        "startmenu_places: {name:?} is not documents, pictures, music, computer, \
                         control-panel, printers or run"
                    )
                })?;
                if !cfg.startmenu_places.contains(&place) {
                    cfg.startmenu_places.push(place);
                }
            }
        }
        if let Some(v) = file.startmenu_power {
            cfg.startmenu_power =
                reprisekit::startpanel::PowerButton::from_name(&v).ok_or_else(|| {
                    format!("startmenu_power = {v:?} is not shut_down, log_off, lock or restart")
                })?;
        }
        if let Some(n) = file.startmenu_programs {
            if n > STARTMENU_PROGRAMS_MAX {
                return Err(format!(
                    "startmenu_programs must be 0 to {STARTMENU_PROGRAMS_MAX}, got {n}"
                ));
            }
            cfg.startmenu_programs = n;
        }
        if let Some(v) = file.desktop_icons {
            cfg.desktop_icons = v;
        }
        if let Some(v) = file.start_icon {
            cfg.start_icon = v;
        }
        if let Some(v) = file.system_icons {
            // Every program reads the file at each change; one line per process says enough.
            static WARNED: AtomicBool = AtomicBool::new(false);
            if v.iter().any(|n| crate::system_icons::retired(n)) && !WARNED.swap(true, Relaxed) {
                log::warn!("config: system_icons: my-network-places is retired and is left out");
            }
            cfg.system_icons = crate::system_icons::current_list(v.iter().map(String::as_str));
        }
        if let Some(v) = file.desktop_widgets {
            cfg.desktop_widgets = Vec::new();
            for name in v {
                use reprisekit::controls::deskwidget::Kind;
                let kind = Kind::from_name(&name).ok_or_else(|| {
                    format!("desktop_widgets: {name:?} is not clock, calendar or meter")
                })?;
                if !cfg.desktop_widgets.contains(&kind) {
                    cfg.desktop_widgets.push(kind);
                }
            }
        }
        let mut image_set = false;
        if let Some(w) = file.wallpaper {
            image_set = w.image.is_some();
            let picture = |s: &str| picture(s, &cfg.glass);
            cfg.wallpaper.image = w.image.as_deref().map(picture).transpose()?.flatten();
            if let Some(list) = w.desktops {
                if list.len() > WORKSPACES_MAX {
                    return Err(format!(
                        "wallpaper.desktops has {} entries, more than {WORKSPACES_MAX} desktops",
                        list.len()
                    ));
                }
                cfg.wallpaper.desktops = list
                    .iter()
                    .map(|s| {
                        picture(s).map_err(|e| e.replace("wallpaper.image", "wallpaper.desktops"))
                    })
                    .collect::<Result<_, _>>()?;
            }
            if let Some(p) = w.position {
                cfg.wallpaper.position =
                    reprisekit::wallpaper::Position::parse(&p).ok_or_else(|| {
                        format!(
                            "wallpaper.position {p:?} is not fill, fit, stretch, tile, center or span"
                        )
                    })?;
            }
            cfg.wallpaper.slideshow = w
                .slideshow
                .map(|s| wallpaper_image(&s, std::env::var_os("HOME").as_deref()))
                .transpose()
                .map_err(|e| e.replace("wallpaper.image", "wallpaper.slideshow"))?
                .flatten();
            if let Some(v) = w.interval {
                if !(1..=1440).contains(&v) {
                    return Err("wallpaper.interval must be 1 to 1440 minutes".into());
                }
                cfg.wallpaper.interval = v as u32;
            }
            if let Some(v) = w.shuffle {
                cfg.wallpaper.shuffle = v;
            }
            if let Some(v) = w.water {
                cfg.wallpaper.water = reprisekit::water::Water::parse(&v).ok_or_else(|| {
                    let names: Vec<_> = reprisekit::water::Water::ALL.map(|w| w.name()).into();
                    format!("wallpaper.water {v:?} is not one of {}", names.join(", "))
                })?;
            }
            if let Some(v) = w.water_rate {
                let rate = match &v {
                    toml::Value::String(s) => reprisekit::water::Rate::parse(s),
                    toml::Value::Integer(n) => reprisekit::water::Rate::parse(&n.to_string()),
                    _ => None,
                };
                cfg.wallpaper.water_rate = rate.ok_or_else(|| {
                    format!("wallpaper.water_rate {v} is not \"refresh\" or 30 to 240")
                })?;
            }
        }
        // Glass in a High Contrast scheme lies on the scheme's desktop colour, as Classic does.
        if !image_set && cfg.glass.contrast.is_none() {
            cfg.wallpaper.image = reprisekit::interfaces::default_wallpaper(cfg.interface)
                .map(|b| builtin_path(b, &cfg.glass));
        }
        if let Some(f) = file.screensaver {
            let ss = &mut cfg.screensaver;
            if let Some(n) = f.name {
                ss.kind = reprisekit::saver::Kind::parse(&n).ok_or_else(|| {
                    format!(
                        "screensaver.name {n:?} is not blank, starfield, mystify, logo or photos"
                    )
                })?;
            }
            let num = |key: &str, v: Option<i64>, (lo, hi): (u32, u32)| match v {
                Some(v) if v < lo as i64 || v > hi as i64 => {
                    Err(format!("screensaver.{key} must be {lo} to {hi}"))
                }
                v => Ok(v.map(|v| v as u32)),
            };
            use reprisekit::saver::Options as O;
            let o = &mut ss.options;
            if let Some(v) = num("speed", f.speed, O::SPEED)? {
                o.speed = v;
            }
            if let Some(v) = num("stars", f.stars, O::STARS)? {
                o.stars = v;
            }
            if let Some(v) = num("shapes", f.shapes, O::SHAPES)? {
                o.shapes = v;
            }
            if let Some(v) = num("photo_seconds", f.photo_seconds, O::PHOTO_SECONDS)? {
                o.photo_seconds = v;
            }
            if let Some(v) = f.cycle_colors {
                o.cycle_colors = v;
            }
            ss.folder = f
                .folder
                .map(|s| wallpaper_image(&s, std::env::var_os("HOME").as_deref()))
                .transpose()
                .map_err(|e| e.replace("wallpaper.image", "screensaver.folder"))?
                .flatten();
        }
        if let Some(i) = file.icons
            && let Some(t) = i.theme
        {
            cfg.icons.theme = t;
        }
        if let Some(t) = file.toolkits {
            if let Some(v) = t.gtk_theme {
                cfg.toolkits.gtk_theme = v;
            }
            if let Some(v) = t.qt_platform_theme {
                cfg.toolkits.qt_platform_theme = v;
            }
            if let Some(v) = t.gtk4_colors {
                cfg.toolkits.gtk4_colors = v;
            }
            if let Some(s) = t.font_smoothing {
                cfg.toolkits.font_smoothing = FontSmoothing::parse(&s).ok_or_else(|| {
                    format!("[toolkits] font_smoothing = {s:?} is not grayscale, subpixel or none")
                })?;
            }
        }
        if let Some(c) = file.cursor {
            if let Some(t) = c.theme {
                cfg.cursor.theme = t;
            }
            if let Some(v) = c.size {
                if v > CURSOR_SIZE_MAX {
                    return Err(format!("cursor.size must be 0 to {CURSOR_SIZE_MAX}"));
                }
                cfg.cursor.size = v;
            }
        }
        if let Some(v) = file.adaptive_sync {
            cfg.adaptive_sync = vrr_policy(v, "adaptive_sync")?;
        }
        if let Some(s) = file.window_snapping {
            if let Some(v) = s.enabled {
                cfg.window_snapping.enabled = v;
            }
            if let Some(v) = s.picker {
                cfg.window_snapping.picker = v;
            }
            if let Some(v) = s.bar {
                cfg.window_snapping.bar = v;
            }
            if let Some(specs) = s.layouts {
                if specs.len() > reprisekit::snaplayouts::ZONE_MAX {
                    return Err(format!(
                        "window_snapping: layouts has at most {} entries, got {}",
                        reprisekit::snaplayouts::ZONE_MAX,
                        specs.len()
                    ));
                }
                cfg.window_snapping.layouts = (specs.iter())
                    .map(|s| reprisekit::snaplayouts::ZoneLayout::parse(s))
                    .collect::<Result<_, _>>()
                    .map_err(|e| format!("window_snapping: layouts: {e}"))?;
            }
            if let Some(d) = s.distance {
                cfg.window_snapping.distance = i32::try_from(d)
                    .ok()
                    .filter(|d| (1..=SNAP_DISTANCE_MAX).contains(d))
                    .ok_or_else(|| {
                        format!(
                            "window_snapping: distance must be between 1 and {SNAP_DISTANCE_MAX}, got {d}"
                        )
                    })?;
            }
        }
        let display = file.display.unwrap_or_default();
        if let Some(all) = display.all_gpus {
            cfg.all_gpus = all;
        }
        if let Some(on) = display.auto_rotate {
            cfg.auto_rotate = on;
        }
        if let Some(on) = display.overlay_planes {
            cfg.overlay_planes = on;
        }
        if let Some(on) = display.shm_gpu_copy {
            cfg.shm_gpu_copy = on;
        }
        if let Some(on) = display.xwayland_native_scale {
            cfg.xwayland_native_scale = on;
        }
        if let Some(gpu) = display.gpu {
            let path = std::path::PathBuf::from(&gpu);
            if !path.is_absolute() {
                return Err(format!(
                    "display.gpu {gpu:?} is not a path like \"/dev/dri/card1\""
                ));
            }
            cfg.gpu = Some(path);
        }
        if let Some(s) = file.screenshot {
            if let Some(v) = s.save {
                cfg.screenshot.save = v;
            }
            if let Some(v) = s.record_sound {
                cfg.screenshot.record_sound = v;
            }
            if let Some(v) = s.record_microphone {
                cfg.screenshot.record_microphone = v;
            }
            let shot = &mut cfg.screenshot;
            if let Some(f) = s.format {
                shot.format = f.parse()?;
            }
            if let Some(c) = s.png_compression {
                shot.png_compression = c.parse()?;
            }
            if let Some(v) = s.screen {
                shot.screen = v.parse()?;
            }
            if let Some(v) = s.jxl_lossless {
                shot.jxl_lossless = v;
            }
            let num = |key: &str, v: i64, (lo, hi): (u8, u8)| {
                u8::try_from(v)
                    .ok()
                    .filter(|v| (lo..=hi).contains(v))
                    .ok_or_else(|| format!("screenshot.{key} must be {lo} to {hi}, got {v}"))
            };
            if let Some(v) = s.jpg_quality {
                shot.jpg_quality = num("jpg_quality", v, (1, 100))?;
            }
            if let Some(v) = s.jxl_quality {
                shot.jxl_quality = num("jxl_quality", v, (1, 100))?;
            }
            if let Some(v) = s.jxl_effort {
                shot.jxl_effort = num("jxl_effort", v, (1, 9))?;
            }
            if let Some(v) = s.delay {
                shot.delay = v.clamp(0, i64::from(super::SHOT_DELAY_MAX)) as u8;
            }
        }
        if let Some(l) = file.lock {
            if let Some(v) = l.away_device {
                cfg.lock.away_device = super::away_device(&v).ok_or_else(|| {
                    format!(
                        "lock.away_device {v:?} is neither a Bluetooth address like \"AA:BB:CC:DD:EE:FF\" nor a BlueZ object path"
                    )
                })?;
            }
            if let Some(s) = l.away_after_s {
                cfg.lock.away_after_s = u32::try_from(s)
                    .map_err(|_| format!("lock.away_after_s must be 0..={}, got {s}", u32::MAX))?;
            }
            // An unknown value reads as off, the least shown, rather than failing back to title.
            if let Some(v) = l.media {
                cfg.lock.media =
                    (v.as_str().and_then(super::LockMedia::from_name)).unwrap_or_else(|| {
                        log::warn!(
                            "config: lock.media {v} is not title, controls or off; reading off"
                        );
                        super::LockMedia::Off
                    });
            }
        }
        if let Some(f) = file.folders {
            let into = &mut cfg.folders;
            for (v, at) in [
                (f.new_window, &mut into.new_window),
                (f.single_click, &mut into.single_click),
                (f.show_hidden, &mut into.show_hidden),
                (f.hide_extensions, &mut into.hide_extensions),
                (f.tips, &mut into.tips),
            ] {
                if let Some(v) = v {
                    *at = v;
                }
            }
        }
        if let Some(o) = file.osd {
            if let Some(v) = o.caps_lock {
                cfg.osd.caps_lock = v;
            }
            if let Some(v) = o.num_lock {
                cfg.osd.num_lock = v;
            }
            if let Some(v) = o.layout {
                cfg.osd.layout = v;
            }
        }
        if let Some(p) = file.previews {
            if let Some(v) = p.taskbar {
                cfg.previews.taskbar = v;
            }
            if let Some(n) = p.fps {
                if !(1..=PREVIEW_FPS_MAX as i64).contains(&n) {
                    return Err(format!(
                        "previews.fps must be between 1 and {PREVIEW_FPS_MAX}, got {n}"
                    ));
                }
                cfg.previews.fps = n as u32;
            }
        }
        if let Some(s) = file.switcher {
            if let Some(v) = s.style {
                cfg.switcher.style = v.parse()?;
            }
            if let Some(v) = s.size {
                cfg.switcher.size = switcher_size(&v).ok_or_else(|| {
                    format!(
                        "switcher.size {v:?} is not \"small\", \"medium\", \"large\" or \"huge\""
                    )
                })?;
            }
            let flags = [
                (s.preview, &mut cfg.switcher.preview),
                (s.desktop, &mut cfg.switcher.desktop),
                (s.peek, &mut cfg.switcher.peek),
                (s.flip, &mut cfg.switcher.flip),
            ];
            for (v, at) in flags {
                if let Some(v) = v {
                    *at = v;
                }
            }
        }
        if let Some(v) = file.overview.and_then(|o| o.hot_corner) {
            cfg.hot_corner = HotCorner::from_name(&v).ok_or_else(|| {
                format!(
                    "overview.hot_corner {v:?} is not \"none\", \"top-left\", \"top-right\", \"bottom-left\" or \"bottom-right\""
                )
            })?;
        }
        if let Some(g) = file.gestures {
            if let Some(v) = g.enabled {
                cfg.gestures.enabled = v;
            }
            if let Some(n) = g.fingers {
                if n != 3 && n != 4 {
                    return Err(format!("gestures.fingers must be 3 or 4, got {n}"));
                }
                cfg.gestures.fingers = n as u32;
            }
            let ranged =
                |key: &str, v: Option<i64>, lo: u32, hi: u32| -> Result<Option<u32>, String> {
                    v.map(|n| {
                        u32::try_from(n)
                            .ok()
                            .filter(|n| (lo..=hi).contains(n))
                            .ok_or_else(|| format!("gestures.{key} must be {lo} to {hi}, got {n}"))
                    })
                    .transpose()
                };
            if let Some(n) = ranged("distance", g.distance, 100, 2000)? {
                cfg.gestures.distance = n;
            }
            if let Some(n) = ranged("commit_at", g.commit_at, 5, 95)? {
                cfg.gestures.commit_at = n;
            }
            if let Some(n) = ranged("flick_speed", g.flick_speed, 50, 5000)? {
                cfg.gestures.flick_speed = n;
            }
        }
        if let Some(c) = file.clipboard {
            if let Some(v) = c.history {
                cfg.clipboard.history = v;
            }
            if let Some(v) = c.terminal_apps {
                cfg.clipboard.terminal_apps = v;
            }
            if let Some(v) = c.trusted_apps {
                cfg.clipboard.trusted_apps = v;
            }
        }
        if let Some(v) = file.focus.and_then(|f| f.prompts) {
            cfg.focus.prompts = v;
        }
        if let Some(n) = file.notifications {
            if let Some(v) = n.sound {
                cfg.notifications.sound = v;
            }
            if let Some(v) = n.auto_dnd {
                cfg.notifications.auto_dnd = v;
            }
            if let Some(v) = n.no_balloons {
                cfg.notifications.no_balloons = v;
            }
            if let Some(v) = n.no_sounds {
                cfg.notifications.no_sounds = v;
            }
            if let Some(q) = n.quiet_hours {
                cfg.notifications.quiet_hours = match q.as_slice() {
                    [] => None,
                    [from, to] => {
                        let time = |t: &str| {
                            super::parse_hhmm(t).ok_or_else(|| {
                                format!(
                                    "notifications.quiet_hours {t:?} is not a time like \"22:00\""
                                )
                            })
                        };
                        let (from, to) = (time(from)?, time(to)?);
                        if from == to {
                            return Err("notifications.quiet_hours must start and end apart".into());
                        }
                        Some((from, to))
                    }
                    _ => {
                        return Err(
                            "notifications.quiet_hours is [\"from\", \"to\"], or [] for none"
                                .into(),
                        );
                    }
                };
            }
        }
        if let Some(s) = file.sounds {
            if let Some(t) = s.theme {
                let ok = !t.is_empty() && !t.contains('/') && !t.starts_with('.');
                if !ok {
                    return Err(format!("sounds.theme {t:?} is not a sound theme name"));
                }
                cfg.sounds.theme = t;
            }
            if let Some(v) = s.bell {
                cfg.sounds.bell = v;
            }
            if let Some(v) = s.events {
                cfg.sounds.events = v;
            }
            if let Some(v) = s.allow_boost {
                cfg.sounds.allow_boost = v;
            }
            if let Some(v) = s.on_connect {
                cfg.sounds.on_connect = OnConnect::parse(&v).ok_or_else(|| {
                    format!(
                        "sounds.on_connect {v:?} is not \"playback\", \"playback_and_recording\" or \"keep\""
                    )
                })?;
            }
        }
        if let Some(p) = file.privacy {
            if let Some(v) = p.recent_files {
                cfg.recent_files = v;
            }
            if let Some(v) = p.location {
                cfg.location = v;
            }
            if let Some(v) = p.capture_border {
                cfg.capture_border = v;
            }
        }
        if let Some(v) = &file.remote_desktop {
            cfg.remote_desktop = crate::remote::checked(v)?;
        }
        if let Some(v) = &file.recording {
            cfg.recording = crate::recording::checked(v)?;
        }
        if let Some(v) = file.updates.and_then(|u| u.restart_notice) {
            cfg.restart_notice = v;
        }
        if let Some(v) = file.drives.and_then(|d| d.on_insert) {
            cfg.drives_on_insert = v;
        }
        if let Some(v) = file.storage.and_then(|s| s.low_space_percent) {
            cfg.low_space_percent = v.clamp(0, i64::from(crate::LOW_SPACE_MAX)) as u8;
        }
        if let Some(b) = file.bluetooth {
            if let Some(v) = b.battery_warning {
                cfg.bluetooth.battery_warning = v.clamp(0, i64::from(crate::BT_BATTERY_MAX)) as u8;
            }
            if let Some(v) = b.receive_files {
                cfg.bluetooth.receive_files = v;
            }
        }
        if let Some(t) = file.thumbnail_cache {
            let c = &mut cfg.thumbnail_cache;
            let mb = crate::ThumbnailCache::MAX_MB;
            if let Some(v) = t.enabled {
                c.enabled = v;
            }
            if let Some(v) = t.max_mb {
                c.max_mb = v.clamp(i64::from(*mb.start()), i64::from(*mb.end())) as u32;
            }
            if let Some(v) = t.external_thumbnailers {
                c.external_thumbnailers = v;
            }
        }
        if let Some(v) = file.time_zone.and_then(|t| t.automatic) {
            cfg.auto_time_zone = v;
        }
        if let Some(d) = file.debug {
            if let Some(v) = d.overlay {
                cfg.debug.overlay = v;
            }
            if let Some(v) = d.overlay_in_captures {
                cfg.debug.overlay_in_captures = v;
            }
        }
        if let Some(o) = file.shortcut_overlay {
            if let Some(v) = o.enabled {
                cfg.shortcut_overlay.enabled = v;
            }
            if let Some(ms) = o.delay_ms {
                let range = ShortcutOverlay::DELAY_MS;
                cfg.shortcut_overlay.delay_ms = u32::try_from(ms)
                    .ok()
                    .filter(|ms| range.contains(ms))
                    .ok_or_else(|| {
                        format!(
                            "shortcut_overlay: delay_ms must be between {} and {}, got {ms}",
                            range.start(),
                            range.end()
                        )
                    })?;
            }
        }
        if let Some(l) = file.launcher {
            if let Some(v) = l.search_files {
                cfg.launcher_files = v;
            }
            if let Some(v) = l.contents {
                cfg.launcher_contents = v;
            }
            if let Some(v) = l.windows {
                cfg.launcher_windows = v;
            }
            if let Some(v) = l.providers {
                cfg.launcher_providers = v;
            }
            if let Some(v) = l.providers_off {
                cfg.launcher_providers_off = v;
            }
        }
        if let Some(n) = file.night_light {
            n.apply(&mut cfg.night_light)?;
        }
        if let Some(w) = file.workspaces {
            if let Some(n) = w.count {
                cfg.workspaces = usize::try_from(n)
                    .ok()
                    .filter(|n| (1..=WORKSPACES_MAX).contains(n))
                    .ok_or_else(|| {
                        format!("workspaces: count must be between 1 and {WORKSPACES_MAX}, got {n}")
                    })?;
            }
            if let Some(a) = w.animation {
                cfg.workspace_animation.style = SwitchStyle::from_name(&a).ok_or_else(|| {
                    format!(
                        "workspaces.animation {a:?} is not one of {}",
                        SwitchStyle::ALL
                            .iter()
                            .map(|s| format!("{:?}", s.name()))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })?;
            }
            if let Some(p) = w.pager {
                use reprisekit::taskbar::PagerMark;
                cfg.pager_mark = PagerMark::from_name(&p).ok_or_else(|| {
                    format!(
                        "workspaces.pager {p:?} is not one of {}",
                        PagerMark::ALL
                            .iter()
                            .map(|m| format!("{:?}", m.name()))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })?;
            }
            if let Some(on) = w.wheel_on_desktop {
                cfg.wheel_on_desktop = on;
            }
            if let Some(names) = w.names {
                if names.len() > WORKSPACES_MAX {
                    return Err(format!(
                        "workspaces.names has {} names, more than {WORKSPACES_MAX} desktops",
                        names.len()
                    ));
                }
                cfg.workspace_names = names;
            }
            if let Some(ms) = w.animation_ms {
                cfg.workspace_animation.ms = u32::try_from(ms)
                    .ok()
                    .filter(|ms| *ms <= SWITCH_MS_MAX)
                    .ok_or_else(|| {
                        format!(
                            "workspaces: animation_ms must be between 0 and {SWITCH_MS_MAX}, got {ms}"
                        )
                    })?;
            }
        }
        if let Some(e) = file.effects {
            let ms = |v: Option<i64>, key: &str, at: &mut u32| -> Result<(), String> {
                if let Some(v) = v {
                    *at = u32::try_from(v)
                        .ok()
                        .filter(|v| *v <= EFFECTS_MS_MAX)
                        .ok_or_else(|| {
                            format!(
                                "effects: {key} must be between 0 and {EFFECTS_MS_MAX}, got {v}"
                            )
                        })?;
                }
                Ok(())
            };
            let fx = &mut cfg.effects;
            if let Some(v) = e.window_animation {
                fx.window_animation = v;
            }
            if let Some(v) = e.hover_fade {
                fx.hover_fade = v;
            }
            if let Some(v) = e.taskbar_slide {
                fx.taskbar_slide = v;
            }
            if let Some(v) = e.task_button_slide {
                fx.task_button_slide = v;
            }
            if let Some(v) = e.session_fade {
                fx.session_fade = v;
            }
            if let Some(v) = e.logon_animation {
                fx.logon_animation = v;
            }
            if let Some(v) = e.peek_fade {
                fx.peek_fade = v;
            }
            if let Some(v) = e.tooltip_fade {
                fx.tooltip_fade = v;
            }
            if let Some(v) = e.preview_fade {
                fx.preview_fade = v;
            }
            if let Some(v) = e.switcher_fade {
                fx.switcher_fade = v;
            }
            if let Some(v) = e.switcher_glide {
                fx.switcher_glide = v;
            }
            if let Some(v) = e.minimize_animation {
                fx.minimize_animation = v;
            }
            if let Some(v) = e.reduce_motion {
                fx.reduce_motion = v;
            }
            if let Some(name) = &e.menu_animation {
                fx.menu_animation = MenuAnimation::from_name(name).ok_or_else(|| {
                    format!(
                        "effects: menu_animation must be \"none\", \"fade\" or \"slide\", got {name:?}"
                    )
                })?;
            }
            ms(e.window_open_ms, "window_open_ms", &mut fx.window_open_ms)?;
            ms(
                e.window_close_ms,
                "window_close_ms",
                &mut fx.window_close_ms,
            )?;
            ms(e.hover_in_ms, "hover_in_ms", &mut fx.hover_in_ms)?;
            ms(e.hover_out_ms, "hover_out_ms", &mut fx.hover_out_ms)?;
            ms(
                e.taskbar_hide_ms,
                "taskbar_hide_ms",
                &mut fx.taskbar_hide_ms,
            )?;
            ms(
                e.session_fade_in_ms,
                "session_fade_in_ms",
                &mut fx.session_fade_in_ms,
            )?;
            ms(
                e.session_fade_out_ms,
                "session_fade_out_ms",
                &mut fx.session_fade_out_ms,
            )?;
            if let Some(s) = e.window_scale {
                if !(0.8..=1.0).contains(&s) {
                    return Err(format!(
                        "effects: window_scale must be between 0.8 and 1.0, got {s}"
                    ));
                }
                fx.window_scale = s;
            }
        }
        if let Some(a) = file.accessibility {
            a.apply(&mut cfg.accessibility)?;
        }
        if let Some(w) = file.windows {
            if let Some(v) = w.remember {
                cfg.remember_windows = v;
            }
            if let Some(v) = w.tabs {
                cfg.window_tabs = v;
            }
            match w.shake {
                Some(AutoFlag::Flag(v)) => cfg.window_shake = v,
                Some(AutoFlag::Word(w)) if w == "auto" => {}
                Some(AutoFlag::Word(w)) => {
                    return Err(format!(
                        "[windows] shake = {w:?} is not true, false or \"auto\""
                    ));
                }
                None => {}
            }
            if let Some(v) = w.title_double_click {
                cfg.title_double_click = TitleDoubleClick::parse(&v).ok_or_else(|| {
                    format!(
                        "[windows] title_double_click = {v:?} is not \"maximize\", \"shade\", \"minimize\" or \"none\""
                    )
                })?;
            }
            if let Some(d) = w.dim_inactive {
                cfg.dim_inactive = u8::try_from(d)
                    .ok()
                    .filter(|d| *d <= DIM_INACTIVE_MAX)
                    .ok_or_else(|| {
                        format!("[windows] dim_inactive must be between 0 and {DIM_INACTIVE_MAX}, got {d}")
                    })?;
            }
            if let Some(r) = w.hidden_frame_rate {
                cfg.hidden_frame_rate = u32::try_from(r)
                    .ok()
                    .filter(|r| *r <= HIDDEN_FRAME_RATE_MAX)
                    .ok_or_else(|| {
                        format!("[windows] hidden_frame_rate must be between 0 and {HIDDEN_FRAME_RATE_MAX}, got {r}")
                    })?;
            }
        }
        if let Some(s) = file.session {
            if let Some(v) = s.restore {
                cfg.session.restore = v;
            }
            if let Some(v) = s.exclude {
                cfg.session.exclude = v;
            }
            if let Some(v) = s.end_processes {
                cfg.session.end_processes = v;
            }
        }
        if let Some(outs) = file.outputs {
            cfg.wallpaper.outputs = (outs.iter())
                .filter_map(|o| output_wallpaper(o, &cfg.glass))
                .collect();
            cfg.outputs = outs
                .into_iter()
                .map(|o| {
                    let scale = match o.scale {
                        None => None,
                        Some(asked) if !(1.0..=4.0).contains(&asked) => {
                            return Err(format!(
                                "outputs.{}: scale must be between 1 and 4, got {asked}",
                                o.name
                            ));
                        }
                        Some(asked) => {
                            let scale = quarter_scale(asked as f32);
                            if f64::from(scale) != asked {
                                log::warn!(
                                    "outputs.{}: scale {asked} is not a multiple of 0.25; \
                                     using {scale}",
                                    o.name
                                );
                            }
                            Some(scale)
                        }
                    };
                    let mode = o
                        .mode
                        .as_deref()
                        .map(OutputMode::parse)
                        .transpose()
                        .map_err(|e| format!("outputs.{}: {e}", o.name))?;
                    let transform = match o.transform.as_deref() {
                        None => Transform::Normal,
                        Some(s) => Transform::parse(s).ok_or_else(|| {
                            format!(
                                "outputs.{}: transform {s:?} is not one of {}",
                                o.name,
                                Transform::ALL.map(Transform::name).join(", ")
                            )
                        })?,
                    };
                    if o.color_profile.is_some() {
                        cfg.retired
                            .push(format!("outputs.{}.color_profile", o.name));
                    }
                    if o.hdr.is_some() {
                        cfg.retired.push(format!("outputs.{}.hdr", o.name));
                    }
                    let position = o
                        .position
                        .map(|[x, y]| {
                            let max = i64::from(MAX_POSITION);
                            if (-max..=max).contains(&x) && (-max..=max).contains(&y) {
                                Ok((x as i32, y as i32))
                            } else {
                                Err(format!(
                                    "outputs.{}: position must be within {max} of 0, got [{x}, {y}]",
                                    o.name
                                ))
                            }
                        })
                        .transpose()?;
                    let icc_profile = match o.icc_profile.as_deref() {
                        None | Some("") => None,
                        Some(s) => Some(
                            home_path(s, std::env::var_os("HOME").as_deref())
                                .map_err(|e| format!("outputs.{}.icc_profile {e}", o.name))?,
                        ),
                    };
                    let adaptive_sync = (o.adaptive_sync)
                        .map(|v| vrr_policy(v, &format!("outputs.{}.adaptive_sync", o.name)))
                        .transpose()?;
                    Ok(OutputConfig {
                        name: o.name,
                        scale,
                        mode,
                        adaptive_sync,
                        transform,
                        position,
                        primary: o.primary.unwrap_or(false),
                        icc_profile,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
        }
        if let Some(k) = file.keyboard {
            if let Some(v) = k.rules {
                cfg.keyboard.rules = v;
            }
            if let Some(v) = k.model {
                cfg.keyboard.model = v;
            }
            if let Some(v) = k.layout {
                cfg.keyboard.layout = v;
            }
            if let Some(v) = k.variant {
                cfg.keyboard.variant = v;
            }
            if let Some(v) = k.options {
                cfg.keyboard.options = v;
            }
            if let Some(v) = k.repeat_rate {
                if !(0..=REPEAT_RATE_MAX).contains(&v) {
                    return Err(format!(
                        "keyboard.repeat_rate must be 0 (off) to {REPEAT_RATE_MAX}, got {v}"
                    ));
                }
                cfg.keyboard.repeat_rate = v;
            }
            if let Some(v) = k.repeat_delay {
                if v < 0 {
                    return Err("keyboard.repeat_delay must be >= 0".into());
                }
                cfg.keyboard.repeat_delay = v;
            }
            if let Some(v) = k.layout_per_window {
                cfg.keyboard.layout_per_window = v;
            }
        }
        if let Some(m) = file.mouse {
            apply_pointer(
                &mut cfg.mouse,
                "mouse",
                PointerKeys {
                    speed: m.speed,
                    acceleration: m.acceleration,
                    natural_scroll: m.natural_scroll,
                    scroll_speed: m.scroll_speed,
                    middle_emulation: m.middle_emulation,
                    left_handed: m.left_handed,
                },
            )?;
        }
        if let Some(t) = file.touchpad {
            apply_pointer(
                &mut cfg.touchpad.pointer,
                "touchpad",
                PointerKeys {
                    speed: t.speed,
                    acceleration: t.acceleration,
                    natural_scroll: t.natural_scroll,
                    scroll_speed: t.scroll_speed,
                    middle_emulation: t.middle_emulation,
                    left_handed: t.left_handed,
                },
            )?;
            if let Some(v) = t.enabled {
                cfg.touchpad.enabled = v;
            }
            if let Some(v) = t.disable_with_mouse {
                cfg.touchpad.disable_with_mouse = v;
            }
            if let Some(v) = t.click_method {
                cfg.touchpad.click_method = ClickMethod::parse(&v).ok_or_else(|| {
                    format!(
                        "[touchpad] click_method = {v:?} is not \"default\", \"areas\" or \"clickfinger\""
                    )
                })?;
            }
            if let Some(v) = t.tap_to_click {
                cfg.touchpad.tap_to_click = v;
            }
            if let Some(v) = t.two_finger_scroll {
                cfg.touchpad.two_finger_scroll = v;
            }
            if let Some(v) = t.two_finger_tap_right_click {
                cfg.touchpad.two_finger_tap_right_click = v;
            }
            if let Some(v) = t.disable_while_typing {
                cfg.touchpad.disable_while_typing = v;
            }
        }
        if let Some(t) = file.touchscreen {
            cfg.touchscreen.output = t.output.filter(|o| !o.is_empty());
        }
        if let Some(list) = file.tablets {
            cfg.tablets = list
                .into_iter()
                .map(|t| TabletConfig {
                    name: t.name.unwrap_or_else(|| "*".into()),
                    output: t.output.filter(|o| !o.is_empty()),
                    keep_aspect: t.keep_aspect.unwrap_or(false),
                })
                .collect();
        }
        if let Some(p) = file.power {
            if let Some(v) = p.standby {
                cfg.power.standby = v;
            }
            if let Some(v) = p.poweroff {
                cfg.power.poweroff = v;
            }
            if let Some(v) = p.reboot {
                cfg.power.reboot = v;
            }
            if let Some(v) = p.hibernate {
                cfg.power.hibernate = v;
            }
            let action = |name: &str, v: Option<String>| -> Result<Option<PowerAction>, String> {
                v.map(|s| PowerAction::parse(&s).map_err(|e| format!("power.{name}: {e}")))
                    .transpose()
            };
            if let Some(a) = action("lid_close", p.lid_close)? {
                cfg.power.lid_close = a;
            }
            if let Some(a) = action("power_button", p.power_button)? {
                cfg.power.power_button = a;
            }
            if let Some(a) = action("sleep_button", p.sleep_button)? {
                cfg.power.sleep_button = a;
            }
            if let Some(v) = p.lock_on_sleep {
                cfg.power.lock_on_sleep = v;
            }
            if let Some(v) = p.locker {
                cfg.power.locker = v;
            }
            if let Some(a) = action("critical_action", p.critical_action)? {
                if matches!(
                    a,
                    PowerAction::Ask | PowerAction::ScreenOff | PowerAction::Lock
                ) {
                    return Err(format!(
                        "power.critical_action cannot be {:?}: nothing, standby, hibernate or turnoff",
                        a.name()
                    ));
                }
                cfg.power.critical_action = a;
            }
            let percent = |name: &str, v: Option<i64>| -> Result<Option<u32>, String> {
                match v {
                    None => Ok(None),
                    Some(s) if (0..=100).contains(&s) => Ok(Some(s as u32)),
                    Some(s) => Err(format!("power.{name} must be 0..=100, got {s}")),
                }
            };
            if let Some(v) = percent("battery_low", p.battery_low)? {
                cfg.power.battery_low = v;
            }
            if let Some(v) = percent("battery_critical", p.battery_critical)? {
                cfg.power.battery_critical = v;
            }
            if let Some(v) = p.low_battery_saver {
                cfg.power.low_battery_saver = v;
            }
            if let Some(v) = p.always_show_icon {
                cfg.power.always_show_icon = v;
            }
        }
        if let Some(i) = file.idle {
            let seconds = |name: &str, v: Option<i64>| -> Result<Option<u32>, String> {
                v.map(|s| {
                    u32::try_from(s)
                        .map_err(|_| format!("idle.{name} must be 0..={}, got {s}", u32::MAX))
                })
                .transpose()
            };
            if let Some(v) = seconds("lock_after", i.lock_after)? {
                cfg.idle.lock_after = v;
            }
            if let Some(v) = seconds("screen_off_after", i.screen_off_after)? {
                cfg.idle.screen_off_after = v;
            }
            if let Some(v) = seconds("blank_after", i.blank_after)? {
                cfg.idle.blank_after = v;
            }
            if let Some(v) = seconds("suspend_after", i.suspend_after)? {
                cfg.idle.suspend_after = v;
            }
            if let Some(v) = seconds("lock_fade", i.lock_fade)? {
                cfg.idle.lock_fade = v;
            }
            if let Some(b) = i.battery {
                cfg.idle_battery = IdleOverrides {
                    lock_after: seconds("battery.lock_after", b.lock_after)?,
                    screen_off_after: seconds("battery.screen_off_after", b.screen_off_after)?,
                    blank_after: seconds("battery.blank_after", b.blank_after)?,
                    suspend_after: seconds("battery.suspend_after", b.suspend_after)?,
                };
            }
        }
        if cfg.effects.reduce_motion {
            cfg.effects.hold_still();
            cfg.workspace_animation.style = SwitchStyle::None;
            cfg.workspace_animation.ms = 0;
        }
        // Last: the text size scales the theme `[metrics]` and `[fonts]` made.
        let pct = cfg.accessibility.text_size;
        cfg.theme = if own_bar {
            cfg.theme.with_text_size_own_bar(pct)
        } else {
            cfg.theme.with_text_size(pct)
        };
        Ok(cfg)
    }
}
