//! The `org.freedesktop.impl.portal.Settings` backend, served from the compositor's bus connection so GTK, Qt and browsers learn through xdg-desktop-portal whether the look is dark and what its accent is.
//! Four namespaces are answered, everything else is NotFound (`reprise-portals.conf` names no other Settings backend): `org.freedesktop.appearance`, `org.reprise.appearance` (the whole look, for Reprise's programs), `org.gnome.desktop.interface` (theme, icons, cursor, font, font smoothing and overlay scrolling for GTK3, `enable-animations` for GTK3 and GTK4, and an empty `gtk-im-module` for GTK4, which the session points at the portal via `GTK_USE_PORTAL`) and `button-layout` of `org.gnome.desktop.wm.preferences` for client-drawn captions.

use crate::config::{Config, FontSmoothing};
use crate::mutex::lock;
use reprisebus::appearance as look;
use reprisekit::blue::Variant;
use reprisekit::interface::Interface;
use reprisexdg::worker::{Answer, WAIT};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use zbus::OwnedVariant;
use zbus::object_server::SignalEmitter;

pub const SETTINGS_NAME: &str = "org.freedesktop.impl.portal.desktop.reprise-settings";
pub const SETTINGS_PATH: &str = "/org/freedesktop/portal/desktop";
const NAMESPACE: &str = "org.freedesktop.appearance";
const GNOME: &str = "org.gnome.desktop.interface";
const GNOME_WM: &str = "org.gnome.desktop.wm.preferences";

/// What the four namespaces say about the look. The freedesktop one is
/// in the portal's own units: `color_scheme` 1 prefer dark / 2 prefer
/// light, `contrast` 1 for the High Contrast schemes, `accent` sRGB in
/// 0..1, `reduced-motion` 1 under `[effects] reduce_motion`. The Reprise
/// one is the look as the environment hands it to a program. The GNOME
/// one is GTK's theme, icons, cursor, font, font smoothing and animations.
#[derive(Clone, Debug, PartialEq)]
pub struct Appearance {
    pub color_scheme: u32,
    pub contrast: u32,
    pub accent: (f64, f64, f64),
    pub interface: Interface,
    pub blue_variant: Variant,
    pub colors: String,
    pub icon_theme: String,
    /// The icon theme GTK is told to draw with
    /// ([`IconTheme::toolkit_theme`](reprisekit::icontheme::IconTheme::toolkit_theme)); `[icons]
    /// theme` until [`Appearance::live`] reads the loaded theme.
    pub toolkit_icon_theme: String,
    pub shell_dlg: String,
    /// `[fonts] family`, joined as [`look::FONT_FAMILY`] carries it.
    pub font_family: String,
    /// `[fonts] antialias`, as [`look::FONT_ANTIALIAS`] carries it.
    pub font_antialias: bool,
    /// `[fonts] subpixel`, as [`look::FONT_SUBPIXEL`] carries it.
    pub font_subpixel: reprisekit::raster::Subpixel,
    /// `[fonts] contrast`, as [`look::FONT_CONTRAST`] carries it.
    pub font_contrast: reprisekit::text::Contrast,
    pub mode: reprisekit::glass::Mode,
    pub glass_material: reprisekit::glass::Material,
    pub glass_style: reprisekit::glass::Style,
    pub glass_opaque_max: bool,
    pub glass_color: reprisekit::theme::Color,
    pub glass_intensity: u8,
    pub glass_contrast: Option<reprisekit::glass::contrast::Contrast>,
    /// `[cursor] theme`, else `XCURSOR_THEME`, else "default".
    pub cursor_theme: String,
    /// `[cursor] size` in pixels, else `XCURSOR_SIZE`, else 24.
    pub cursor_size: i32,
    /// GTK's font name (family list and size in points) at the text size of
    /// 100%: GTK scales it by `text-scaling-factor`. [`Appearance::live`] leaves out the
    /// families a Flatpak sandbox cannot open ([`family_opens_in_sandbox`]).
    pub font_name: String,
    /// GTK's font name at the text size in force, for X11, where GTK reads no
    /// `text-scaling-factor`.
    pub x11_font_name: String,
    pub text_size: u32,
    pub double_click_ms: i32,
    /// `[toolkits] gtk_theme`, "auto", "reprise" or a theme's name.
    pub gtk_theme: String,
    /// The theme directory holding the generated GTK theme
    /// (`crate::toolkits`), which "reprise" names; None until written.
    pub gtk_generated: Option<&'static str>,
    pub font_smoothing: FontSmoothing,
    /// GTK's `font-rgba-order` ([`State::toolkit_rgba_order`](crate::compositor::State::toolkit_rgba_order)).
    pub rgba_order: &'static str,
    pub reduce_motion: bool,
}

impl Appearance {
    /// Read the scheme: dark per `Config::looks_dark`, high contrast
    /// when the scheme is one of the High Contrast four, the accent the
    /// glass colour under Glass (the scheme's highlight while Glass wears
    /// one), else the active caption's.
    pub fn of(cfg: &Config) -> Appearance {
        let colors = &cfg.theme.colors;
        let high_contrast =
            reprisekit::schemes::name_of(colors).is_some_and(|n| n.starts_with("High Contrast"));
        let a = if cfg.interface == Interface::Glass {
            cfg.glass.accent()
        } else {
            colors.active_title
        };
        let (cursor_theme, cursor_size) = cfg.cursor.effective();
        Appearance {
            color_scheme: if cfg.looks_dark() { 1 } else { 2 },
            contrast: high_contrast as u32,
            accent: (a.r as f64 / 255.0, a.g as f64 / 255.0, a.b as f64 / 255.0),
            interface: cfg.interface,
            blue_variant: cfg.blue_variant,
            colors: colors.to_env(),
            icon_theme: cfg.icons.theme.clone(),
            toolkit_icon_theme: cfg.icons.theme.clone(),
            shell_dlg: cfg.theme.fonts.shell_dlg.clone().unwrap_or_default(),
            font_family: cfg.theme.fonts.family.join(","),
            font_antialias: cfg.theme.fonts.antialias,
            font_subpixel: cfg.subpixel,
            font_contrast: cfg.text_contrast,
            mode: cfg.look_mode(),
            glass_material: cfg.glass.material,
            glass_style: cfg.glass.style,
            glass_opaque_max: cfg.glass.opaque_when_maximized,
            glass_color: cfg.glass.color,
            glass_intensity: cfg.glass.intensity,
            glass_contrast: cfg.glass.contrast,
            cursor_theme,
            cursor_size: cursor_size as i32,
            font_name: font_name(&cfg.theme.fonts, cfg.accessibility.text_factor(), |_| true),
            x11_font_name: font_name(&cfg.theme.fonts, 1.0, |_| true),
            text_size: cfg.accessibility.text_size,
            double_click_ms: cfg.theme.metrics.double_click_ms,
            gtk_theme: cfg.toolkits.gtk_theme.clone(),
            gtk_generated: None,
            font_smoothing: cfg.toolkits.font_smoothing,
            rgba_order: "rgb",
            reduce_motion: cfg.effects.reduce_motion,
        }
    }

    /// Whether the look in force is dark: dark mode or a dark scheme.
    fn dark(&self) -> bool {
        self.color_scheme == 1
    }

    pub fn live(state: &crate::compositor::State) -> Appearance {
        let (fonts, factor) = (
            &state.config.theme.fonts,
            state.config.accessibility.text_factor(),
        );
        Appearance {
            font_name: font_name(fonts, factor, family_opens_in_sandbox),
            x11_font_name: font_name(fonts, 1.0, family_opens_in_sandbox),
            gtk_generated: state.toolkits.gtk_theme(),
            toolkit_icon_theme: state.icons.theme().toolkit_theme().to_string(),
            rgba_order: state.toolkit_rgba_order(),
            ..Appearance::of(&state.config)
        }
    }

    /// GTK's theme: the configured one, the generated one for "reprise",
    /// else Adwaita for the scheme's darkness. The GTK portal backend gets
    /// it too (`spawn::theme_portal_gtk`).
    pub fn gtk_theme(&self) -> &str {
        crate::config::resolve_gtk_theme(&self.gtk_theme, self.dark(), self.gtk_generated)
    }

    /// Whether GTK reads the generated theme with Classic's edges
    /// (`reprisekit::toolkit::gtk3_css`).
    pub(crate) fn classic_gtk_theme(&self) -> bool {
        self.interface == Interface::Classic
            && self.gtk_theme == crate::config::TOOLKIT_REPRISE
            && self.gtk_generated.is_some()
    }

    fn keys(&self) -> Vec<(&'static str, &'static str, zbus::Variant<'static>)> {
        let (antialiasing, hinting) = self.font_smoothing.gnome_keys();
        vec![
            (
                NAMESPACE,
                "color-scheme",
                zbus::Variant::U32(self.color_scheme),
            ),
            (NAMESPACE, "contrast", zbus::Variant::U32(self.contrast)),
            (
                NAMESPACE,
                "reduced-motion",
                zbus::Variant::U32(self.reduce_motion.into()),
            ),
            (NAMESPACE, "accent-color", zbus::Variant::from(self.accent)),
            (
                look::NAMESPACE,
                look::INTERFACE,
                zbus::Variant::from(self.interface.as_str()),
            ),
            (
                look::NAMESPACE,
                look::BLUE_VARIANT,
                zbus::Variant::from(self.blue_variant.as_str()),
            ),
            (
                look::NAMESPACE,
                look::COLORS,
                zbus::Variant::from(self.colors.clone()),
            ),
            (
                look::NAMESPACE,
                look::ICON_THEME,
                zbus::Variant::from(self.icon_theme.clone()),
            ),
            (
                look::NAMESPACE,
                look::SHELL_DLG,
                zbus::Variant::from(self.shell_dlg.clone()),
            ),
            (
                look::NAMESPACE,
                look::FONT_FAMILY,
                zbus::Variant::from(self.font_family.clone()),
            ),
            (
                look::NAMESPACE,
                look::FONT_ANTIALIAS,
                zbus::Variant::from(self.font_antialias.to_string()),
            ),
            (
                look::NAMESPACE,
                look::FONT_SUBPIXEL,
                zbus::Variant::from(crate::config::subpixel_name(self.font_subpixel)),
            ),
            (
                look::NAMESPACE,
                look::FONT_CONTRAST,
                zbus::Variant::from(crate::config::contrast_name(self.font_contrast)),
            ),
            (
                look::NAMESPACE,
                look::MODE,
                zbus::Variant::from(self.mode.as_str()),
            ),
            (
                look::NAMESPACE,
                look::GLASS_MATERIAL,
                zbus::Variant::from(self.glass_material.as_str()),
            ),
            (
                look::NAMESPACE,
                look::GLASS_STYLE,
                zbus::Variant::from(self.glass_style.as_str()),
            ),
            (
                look::NAMESPACE,
                look::GLASS_OPAQUE_MAXIMIZED,
                zbus::Variant::from(self.glass_opaque_max.to_string()),
            ),
            (
                look::NAMESPACE,
                look::GLASS_COLOR,
                zbus::Variant::from(self.glass_color.hex()),
            ),
            (
                look::NAMESPACE,
                look::GLASS_INTENSITY,
                zbus::Variant::from(self.glass_intensity.to_string()),
            ),
            (
                look::NAMESPACE,
                look::GLASS_CONTRAST,
                zbus::Variant::from(self.glass_contrast.map_or("", |c| c.name())),
            ),
            (
                look::NAMESPACE,
                look::TEXT_SIZE,
                zbus::Variant::from(self.text_size.to_string()),
            ),
            (
                look::NAMESPACE,
                look::DOUBLE_CLICK_MS,
                zbus::Variant::from(self.double_click_ms.to_string()),
            ),
            (
                look::NAMESPACE,
                look::REDUCE_MOTION,
                zbus::Variant::from(self.reduce_motion.to_string()),
            ),
            (
                GNOME,
                "color-scheme",
                zbus::Variant::from(if self.dark() {
                    "prefer-dark"
                } else {
                    "default"
                }),
            ),
            (
                GNOME,
                "gtk-theme",
                zbus::Variant::from(self.gtk_theme().to_string()),
            ),
            // Classic's generated theme draws its scroll bars beside the
            // content, never over it.
            (
                GNOME,
                "overlay-scrolling",
                zbus::Variant::Bool(!self.classic_gtk_theme()),
            ),
            (
                GNOME,
                "icon-theme",
                zbus::Variant::from(self.toolkit_icon_theme.clone()),
            ),
            (
                GNOME,
                "cursor-theme",
                zbus::Variant::from(self.cursor_theme.clone()),
            ),
            (GNOME, "cursor-size", zbus::Variant::I32(self.cursor_size)),
            (
                GNOME,
                "font-name",
                zbus::Variant::from(self.font_name.clone()),
            ),
            // GTK3 leaves text unsmoothed and unhinted at 0 dpi until the
            // portal names these, so every one is answered.
            (
                GNOME,
                "font-antialiasing",
                zbus::Variant::from(antialiasing),
            ),
            (GNOME, "font-hinting", zbus::Variant::from(hinting)),
            (
                GNOME,
                "font-rgba-order",
                zbus::Variant::from(self.rgba_order),
            ),
            (
                GNOME,
                "text-scaling-factor",
                zbus::Variant::F64(self.text_size as f64 / 100.0),
            ),
            (
                GNOME,
                "enable-animations",
                zbus::Variant::Bool(!self.reduce_motion),
            ),
            // GTK4 falls back to its simple module when the namespace lacks
            // this key; empty lets it pick text-input-v3 (input methods).
            (GNOME, "gtk-im-module", zbus::Variant::from("")),
            // GTK's fallback is close only, which client-drawn captions
            // (Chromium, libadwaita) then show.
            (
                GNOME_WM,
                "button-layout",
                zbus::Variant::from(":minimize,maximize,close"),
            ),
        ]
    }

    fn get(&self, namespace: &str, key: &str) -> Option<zbus::Variant<'static>> {
        self.keys()
            .into_iter()
            .find(|(n, k, _)| *n == namespace && *k == key)
            .map(|(_, _, v)| v)
    }
}

/// GTK's font name for `f`, a Pango description: every family `keep`
/// passes, comma-separated, at its size in points (px · 3/4 at 96 dpi), so
/// Pango falls to the next family when one is missing ("<UI face>, DejaVu
/// Sans 8.25" for both at 11 px); "Sans" when none is left. `f` is at the
/// text size `factor`, which GTK applies itself, so the name gives the
/// size before it, to a hundredth of a point.
fn font_name(
    f: &reprisekit::theme::FontConfig,
    factor: f64,
    keep: impl Fn(&str) -> bool,
) -> String {
    let kept: Vec<&str> = f
        .family
        .iter()
        .map(String::as_str)
        .filter(|f| keep(f))
        .collect();
    let families = if kept.is_empty() {
        "Sans".to_string()
    } else {
        kept.join(", ")
    };
    let pt = (f64::from(f.size_px) * 0.75 / factor * 100.0).round() / 100.0;
    format!("{families} {pt}")
}

/// The font folders Flatpak binds into every sandbox (`add_font_path_args` in flatpak-run.c),
/// canonical; those missing are left out. Flatpak 1.16 binds `~/.fonts` only without
/// `$XDG_DATA_HOME/fonts`.
fn flatpak_font_dirs() -> Vec<PathBuf> {
    let xdg = reprisexdg::data_home().map(|d| d.join("fonts"));
    let user = match xdg.filter(|d| d.exists()) {
        Some(xdg) => Some(xdg),
        None => std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".fonts")),
    };
    ["/usr/share/fonts", "/usr/local/share/fonts"]
        .into_iter()
        .map(PathBuf::from)
        .chain(user)
        .filter_map(|d| std::fs::canonicalize(d).ok())
        .collect()
}

/// Whether a sandboxed program can open `file`: its target lies under one of `dirs`, the
/// folders [`flatpak_font_dirs`] lists. A link out of them dangles in the sandbox, though
/// the host's font cache still lists it.
fn opens_in_sandbox(file: &Path, dirs: &[PathBuf]) -> bool {
    std::fs::canonicalize(file).is_ok_and(|f| dirs.iter().any(|d| f.starts_with(d)))
}

/// Whether a sandbox opens a family's face, as the fontconfig worker answers it.
enum SandboxCheck {
    /// Queued; `waited` once the loop has waited for it, after which it only takes the answer.
    Asked {
        answer: Answer<bool>,
        waited: bool,
    },
    Known(bool),
}

static SANDBOX_CHECKS: Mutex<Option<HashMap<String, SandboxCheck>>> = Mutex::new(None);

/// Queues the sandbox check of each of `families` not asked yet, so the first
/// [`Appearance::live`] finds it answered.
pub fn warm_sandbox_fonts(families: &[String]) {
    let mut checks = lock(&SANDBOX_CHECKS);
    let checks = checks.get_or_insert_default();
    for family in families {
        if !checks.contains_key(family) {
            checks.insert(family.clone(), ask_sandbox(family));
        }
    }
}

/// Queues the match of `family` and the check of its file, all of it on the fontconfig worker:
/// the file and the folders may sit on a mount that stopped answering.
fn ask_sandbox(family: &str) -> SandboxCheck {
    let name = family.to_string();
    let answer = reprisekit::text::with_family_file(family, move |file| match file {
        Some(file) if !opens_in_sandbox(&file, &flatpak_font_dirs()) => {
            log::info!(
                "portal: {name} is left out of GTK's font name: a sandbox cannot open {}",
                file.display()
            );
            false
        }
        _ => true,
    });
    SandboxCheck::Asked {
        answer,
        waited: false,
    }
}

/// Whether a sandboxed GTK program can open the face fontconfig matches for `family`. The loop
/// waits [`WAIT`] once for the worker's answer, and takes one that comes later at a later call;
/// until then, and when fontconfig has no face for it, the family is kept.
fn family_opens_in_sandbox(family: &str) -> bool {
    let check = lock(&SANDBOX_CHECKS).get_or_insert_default().remove(family);
    let (opens, check) = match check.unwrap_or_else(|| ask_sandbox(family)) {
        SandboxCheck::Known(opens) => (opens, SandboxCheck::Known(opens)),
        SandboxCheck::Asked { answer, waited } => {
            let got = if waited {
                answer.take()
            } else {
                answer.wait(WAIT)
            };
            match got {
                Some(opens) => (opens, SandboxCheck::Known(opens)),
                None => (
                    true,
                    SandboxCheck::Asked {
                        answer,
                        waited: true,
                    },
                ),
            }
        }
    };
    lock(&SANDBOX_CHECKS)
        .get_or_insert_default()
        .insert(family.to_string(), check);
    opens
}

#[derive(zbus::DBusError, Debug)]
#[zbus(prefix = "org.freedesktop.portal.Error")]
enum PortalError {
    #[zbus(error)]
    ZBus(zbus::Error),
    NotFound(String),
}

/// A `ReadAll` pattern matches a namespace when it is the namespace, or
/// a `prefix*` glob of it; no patterns at all means every namespace.
fn matches(patterns: &[String], namespace: &str) -> bool {
    patterns.is_empty()
        || patterns.iter().any(|p| match p.strip_suffix('*') {
            Some(prefix) => namespace.starts_with(prefix),
            None => p == namespace,
        })
}

pub struct Settings {
    pub current: Arc<Mutex<Appearance>>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Settings")]
impl Settings {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        2
    }

    fn read_all(&self, namespaces: Vec<String>) -> HashMap<String, HashMap<String, OwnedVariant>> {
        let mut out: HashMap<String, HashMap<String, OwnedVariant>> = HashMap::new();
        let keys = lock(&self.current).keys();
        for (namespace, key, value) in keys {
            if matches(&namespaces, namespace)
                && let Ok(v) = value.try_to_owned()
            {
                out.entry(namespace.to_string())
                    .or_default()
                    .insert(key.to_string(), v);
            }
        }
        out
    }

    fn read_one(&self, namespace: &str, key: &str) -> Result<OwnedVariant, PortalError> {
        self.lookup(namespace, key)
    }

    /// Version 1's reader. The frontend's own `Read` is the one that
    /// wraps the value in a second variant; the backend returns it bare,
    /// as xdg-desktop-portal-gtk does.
    fn read(&self, namespace: &str, key: &str) -> Result<OwnedVariant, PortalError> {
        self.lookup(namespace, key)
    }

    #[zbus(signal)]
    pub async fn setting_changed(
        emitter: &SignalEmitter<'_>,
        namespace: &str,
        key: &str,
        value: zbus::Variant<'_>,
    ) -> zbus::Result<()>;
}

impl Settings {
    fn lookup(&self, namespace: &str, key: &str) -> Result<OwnedVariant, PortalError> {
        if ![NAMESPACE, GNOME, GNOME_WM, look::NAMESPACE].contains(&namespace) {
            return Err(PortalError::NotFound(format!("namespace {namespace}")));
        }
        match lock(&self.current).get(namespace, key) {
            Some(v) => Ok(v.try_to_owned()?),
            None => Err(PortalError::NotFound(format!("key {key}"))),
        }
    }
}

/// Take `next` as the current appearance and signal every key whose
/// value moved. Called on the D-Bus thread with the interface served.
pub async fn update(conn: &zbus::Connection, current: &Mutex<Appearance>, next: Appearance) {
    let prev = std::mem::replace(&mut *lock(current), next.clone());
    if prev == next {
        return;
    }
    let Ok(iface) = conn
        .object_server()
        .interface::<_, Settings>(SETTINGS_PATH)
        .await
    else {
        return;
    };
    let emitter = iface.signal_emitter();
    for (namespace, key, value) in changed(&prev, &next) {
        if let Err(e) = Settings::setting_changed(emitter, namespace, key, value).await {
            log::warn!("settings portal: SettingChanged {key}: {e}");
        }
    }
}

fn changed(
    prev: &Appearance,
    next: &Appearance,
) -> Vec<(&'static str, &'static str, zbus::Variant<'static>)> {
    next.keys()
        .into_iter()
        .zip(prev.keys())
        .filter(|((_, _, value), (_, _, was))| value != was)
        .map(|(now, _)| now)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::theme::ColorScheme;

    fn of(colors: &ColorScheme, interface: Interface) -> Appearance {
        let mut c = crate::config::Config::default();
        c.theme.colors = colors.clone();
        c.interface = interface;
        Appearance::of(&c)
    }

    #[test]
    fn light_schemes_read_light_and_the_dark_ones_dark() {
        let standard = of(&ColorScheme::default(), Interface::Classic);
        assert_eq!(standard.color_scheme, 2);
        assert_eq!(standard.contrast, 0);
        assert_eq!(standard.accent, (10.0 / 255.0, 36.0 / 255.0, 106.0 / 255.0));
        for name in [
            "Tokyo Night",
            "Dracula",
            "Ayu Dark",
            "Nord",
            "High Contrast Black",
        ] {
            let a = of(
                &reprisekit::schemes::scheme(name).unwrap(),
                Interface::Classic,
            );
            assert_eq!(a.color_scheme, 1, "{name}");
        }
        for name in ["Brick", "Desert", "High Contrast White"] {
            let a = of(
                &reprisekit::schemes::scheme(name).unwrap(),
                Interface::Classic,
            );
            assert_eq!(a.color_scheme, 2, "{name}");
        }
        assert_eq!(
            of(
                &reprisekit::schemes::scheme("High Contrast #1").unwrap(),
                Interface::Classic
            )
            .contrast,
            1
        );
    }

    #[test]
    fn namespace_patterns() {
        assert!(matches(&[], NAMESPACE));
        assert!(matches(&["org.freedesktop.*".into()], NAMESPACE));
        assert!(matches(&[NAMESPACE.into()], NAMESPACE));
        assert!(!matches(&["org.gnome.*".into()], NAMESPACE));
    }

    #[test]
    fn read_all_and_lookup() {
        let s = Settings {
            current: Arc::new(Mutex::new(of(&ColorScheme::default(), Interface::Classic))),
        };
        let all = s.read_all(vec![]);
        assert_eq!(all[NAMESPACE].len(), 4);
        let gnome = s.read_all(vec!["org.gnome.*".into()]);
        let mut namespaces = gnome.keys().collect::<Vec<_>>();
        namespaces.sort();
        assert_eq!(namespaces, [GNOME, GNOME_WM]);
        assert!(s.lookup(NAMESPACE, "color-scheme").is_ok());
        assert!(s.lookup(NAMESPACE, "font").is_err());
        assert!(s.lookup("org.gnome.desktop", "color-scheme").is_err());
        assert!(s.lookup(GNOME, "color-scheme").is_ok());
    }

    #[test]
    fn the_reprise_namespace_carries_the_look_as_the_environment_does() {
        let colors = reprisekit::schemes::scheme("Tokyo Night").unwrap();
        let s = Settings {
            current: Arc::new(Mutex::new({
                let mut c = crate::config::Config::default();
                c.theme.colors = colors.clone();
                c.interface = Interface::Blue;
                c.blue_variant = Variant::Silver;
                c.icons.theme = "Papirus".into();
                c.theme.fonts.shell_dlg = Some("/usr/share/wine/fonts/sserife.fon".into());
                c.theme.fonts.family = vec!["DejaVu Sans".into(), "Noto Sans".into()];
                c.theme.fonts.antialias = true;
                c.subpixel = reprisekit::raster::Subpixel::Bgr;
                c.text_contrast = reprisekit::text::Contrast::Mild;
                Appearance::of(&c)
            })),
        };
        assert_eq!(
            s.read_all(vec![look::NAMESPACE.into()])[look::NAMESPACE].len(),
            19
        );
        let text = |key| String::try_from(s.lookup(look::NAMESPACE, key).unwrap()).unwrap();
        assert_eq!(text(look::INTERFACE), "blue");
        assert_eq!(text(look::BLUE_VARIANT), "silver");
        assert_eq!(text(look::COLORS), colors.to_env());
        assert_eq!(text(look::ICON_THEME), "Papirus");
        assert_eq!(text(look::SHELL_DLG), "/usr/share/wine/fonts/sserife.fon");
        assert_eq!(text(look::FONT_FAMILY), "DejaVu Sans,Noto Sans");
        assert_eq!(text(look::FONT_ANTIALIAS), "true");
        assert_eq!(text(look::FONT_SUBPIXEL), "bgr");
        assert_eq!(text(look::FONT_CONTRAST), "mild");
        assert_eq!(text(look::MODE), "light", "Blue in light mode");
        assert_eq!(text(look::GLASS_MATERIAL), "frosted");
        assert_eq!(text(look::GLASS_STYLE), "glass");
        assert_eq!(text(look::GLASS_OPAQUE_MAXIMIZED), "false");
        assert_eq!(text(look::GLASS_COLOR), "#70affc");
        assert_eq!(text(look::GLASS_INTENSITY), "42");
        assert_eq!(text(look::GLASS_CONTRAST), "");
        assert_eq!(text(look::TEXT_SIZE), "100");
        assert_eq!(text(look::DOUBLE_CLICK_MS), "500");
        assert_eq!(text(look::REDUCE_MOTION), "false");
        assert!(s.lookup(look::NAMESPACE, "color-scheme").is_err());
        let slow = crate::config::Config::parse("[metrics]\ndouble_click_ms = 900\n").unwrap();
        assert_eq!(
            Appearance::of(&slow).get(look::NAMESPACE, look::DOUBLE_CLICK_MS),
            Some(zbus::Variant::from("900"))
        );
    }

    #[test]
    fn glass_accents_its_glass_colour_and_other_interfaces_their_caption() {
        let mut c = crate::config::Config::default();
        c.glass.color = reprisekit::theme::Color::rgb(0x80, 0x20, 0x40);
        c.interface = Interface::Glass;
        assert_eq!(
            Appearance::of(&c).accent,
            (128.0 / 255.0, 32.0 / 255.0, 64.0 / 255.0)
        );
        c.interface = Interface::Classic;
        let a = c.theme.colors.active_title;
        assert_eq!(
            Appearance::of(&c).accent,
            (a.r as f64 / 255.0, a.g as f64 / 255.0, a.b as f64 / 255.0),
            "Classic keeps its caption colour"
        );
    }

    #[test]
    fn glass_in_a_high_contrast_scheme_reads_its_name_lightness_and_highlight() {
        let parse = |scheme: &str, mode: &str| {
            let text = format!(
                "[appearance]\ninterface = \"glass\"\nmode = \"{mode}\"\ncolor_scheme = \"{scheme}\"\n"
            );
            Appearance::of(&crate::config::Config::parse(&text).unwrap())
        };
        let plain = parse("Brick", "light");
        let black = parse("High Contrast Black", "light");
        let white = parse("High Contrast White", "dark");
        let key = |a: &Appearance| a.get(look::NAMESPACE, look::GLASS_CONTRAST);
        assert_eq!(
            key(&black),
            Some(zbus::Variant::from("High Contrast Black"))
        );
        assert_eq!(
            black.color_scheme, 1,
            "High Contrast Black is dark in light mode"
        );
        assert_eq!(
            white.color_scheme, 2,
            "High Contrast White is light in dark mode"
        );
        let h = reprisekit::schemes::scheme("High Contrast Black")
            .unwrap()
            .hilight;
        let rgb = |c: reprisekit::theme::Color| {
            (c.r as f64 / 255.0, c.g as f64 / 255.0, c.b as f64 / 255.0)
        };
        assert_eq!(black.accent, rgb(h), "the accent is the scheme's highlight");
        let moved = changed(&plain, &black);
        assert!(
            moved.iter().any(|(_, k, _)| *k == look::GLASS_CONTRAST),
            "picking the scheme signals glass-contrast"
        );
    }

    #[test]
    fn gtk_reads_the_theme_icons_cursor_and_font_light_or_dark() {
        let text = |s: &Settings, key| String::try_from(s.lookup(GNOME, key).unwrap()).unwrap();
        let light = Settings {
            current: Arc::new(Mutex::new(of(&ColorScheme::default(), Interface::Classic))),
        };
        assert_eq!(
            light.read_all(vec![GNOME.into()])[GNOME].len(),
            13,
            "every key GTK takes from here"
        );
        assert_eq!(text(&light, "color-scheme"), "default");
        assert_eq!(text(&light, "gtk-theme"), "Adwaita");
        let dark = Settings {
            current: Arc::new(Mutex::new(of(
                &reprisekit::schemes::scheme("Tokyo Night").unwrap(),
                Interface::Classic,
            ))),
        };
        assert_eq!(text(&dark, "color-scheme"), "prefer-dark");
        assert_eq!(text(&dark, "gtk-theme"), "Adwaita-dark");
        let toolkit_icons = Appearance {
            toolkit_icon_theme: "Adwaita".into(),
            ..Appearance::of(&crate::config::Config::default())
        };
        assert_eq!(
            toolkit_icons.get(GNOME, "icon-theme"),
            Some(zbus::Variant::from("Adwaita"))
        );
        assert_eq!(
            toolkit_icons.get(look::NAMESPACE, look::ICON_THEME),
            Some(zbus::Variant::from("hicolor")),
            "Reprise's own programs keep the configured theme"
        );
        let mut c = crate::config::Config::default();
        c.theme.colors = reprisekit::schemes::scheme("Tokyo Night").unwrap();
        c.toolkits.gtk_theme = "Arc".into();
        assert_eq!(
            Appearance::of(&c).gtk_theme(),
            "Arc",
            "a configured theme stands, dark or not"
        );
        let mut c = crate::config::Config::default();
        c.theme.fonts.family = vec!["DejaVu Sans".into()];
        c.theme.fonts.size_px = 12;
        let a = Appearance::of(&c);
        assert_eq!(a.font_name, "DejaVu Sans 9", "12 px is 9 pt");
        c.theme.fonts.family = vec!["Tahoma".into(), "DejaVu Sans".into()];
        c.theme.fonts.size_px = 11;
        assert_eq!(
            Appearance::of(&c).font_name,
            "Tahoma, DejaVu Sans 8.25",
            "every family, comma-separated, then the size"
        );
        c.theme.fonts.family = vec![];
        assert_eq!(Appearance::of(&c).font_name, "Sans 8.25");
        let large = crate::config::Config::parse("[accessibility]\ntext_size = 150\n").unwrap();
        assert_eq!(large.theme.fonts.size_px, 17);
        let big = Appearance::of(&large);
        assert_eq!(big.font_name, "Tahoma, DejaVu Sans 8.5");
        assert_eq!(
            big.get(GNOME, "text-scaling-factor"),
            Some(zbus::Variant::F64(1.5))
        );
        assert_eq!(
            big.get(look::NAMESPACE, look::TEXT_SIZE),
            Some(zbus::Variant::from("150"))
        );
        assert_eq!(
            (a.cursor_theme.clone(), a.cursor_size as u32),
            c.cursor.effective()
        );
        assert!(
            light
                .lookup("org.gnome.desktop.wm.preferences", "theme")
                .is_err(),
            "other GNOME keys stay NotFound"
        );
    }

    #[test]
    fn reprise_names_the_generated_slot_and_a_move_signals_it() {
        let mut c = crate::config::Config::default();
        c.toolkits.gtk_theme = "reprise".into();
        assert_eq!(Appearance::of(&c).gtk_theme(), "Adwaita");
        let before = Appearance {
            gtk_generated: Some("Reprise"),
            ..Appearance::of(&c)
        };
        let after = Appearance {
            gtk_generated: Some("Reprise-alt"),
            ..before.clone()
        };
        let s = Settings {
            current: Arc::new(Mutex::new(after.clone())),
        };
        assert_eq!(
            String::try_from(s.lookup(GNOME, "gtk-theme").unwrap()).unwrap(),
            "Reprise-alt"
        );
        let moved: Vec<_> = changed(&before, &after)
            .into_iter()
            .map(|(_, k, _)| k)
            .collect();
        assert_eq!(moved, ["gtk-theme"]);
    }

    /// A scratch tree: `shared/` stands for a folder Flatpak maps, holding `in.ttf` and
    /// `link.ttf`, a link to `elsewhere/out.ttf`.
    fn font_tree(tag: &str) -> (PathBuf, Vec<PathBuf>) {
        let root = std::env::temp_dir().join(format!(
            "reprise-sandbox-fonts-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["shared", "elsewhere"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("shared/in.ttf"), b"").unwrap();
        std::fs::write(root.join("elsewhere/out.ttf"), b"").unwrap();
        std::os::unix::fs::symlink("../elsewhere/out.ttf", root.join("shared/link.ttf")).unwrap();
        let dirs = vec![std::fs::canonicalize(root.join("shared")).unwrap()];
        (root, dirs)
    }

    #[test]
    fn a_face_opens_in_a_sandbox_only_when_its_file_lies_in_a_shared_folder() {
        let (root, dirs) = font_tree("check");
        assert!(opens_in_sandbox(&root.join("shared/in.ttf"), &dirs));
        assert!(!opens_in_sandbox(&root.join("elsewhere/out.ttf"), &dirs));
        assert!(
            !opens_in_sandbox(&root.join("shared/link.ttf"), &dirs),
            "a link out of the shared folder dangles in the sandbox"
        );
        assert!(!opens_in_sandbox(&root.join("shared/gone.ttf"), &dirs));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn gtks_font_name_leaves_out_a_face_a_sandbox_cannot_open() {
        let (root, dirs) = font_tree("name");
        let file = |family: &str| match family {
            "Tahoma" => root.join("shared/link.ttf"),
            "DejaVu Sans" => root.join("shared/in.ttf"),
            _ => root.join("elsewhere/out.ttf"),
        };
        let opens = |family: &str| opens_in_sandbox(&file(family), &dirs);
        let mut fonts = reprisekit::theme::FontConfig {
            family: vec!["Tahoma".into(), "DejaVu Sans".into()],
            size_px: 11,
            ..Default::default()
        };
        assert_eq!(font_name(&fonts, 1.0, opens), "DejaVu Sans 8.25");
        fonts.family = vec!["Tahoma".into(), "Wine Only".into()];
        assert_eq!(
            font_name(&fonts, 1.0, opens),
            "Sans 8.25",
            "none left gives Sans"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn gtk_is_told_to_pick_its_input_method_module_itself() {
        let a = Appearance::of(&crate::config::Config::default());
        assert_eq!(a.get(GNOME, "gtk-im-module"), Some(zbus::Variant::from("")));
    }

    #[test]
    fn client_captions_get_minimize_maximize_and_close() {
        let a = Appearance::of(&crate::config::Config::default());
        assert_eq!(
            a.get(GNOME_WM, "button-layout"),
            Some(zbus::Variant::from(":minimize,maximize,close"))
        );
        let s = Settings {
            current: Arc::new(Mutex::new(a)),
        };
        assert!(s.lookup(GNOME_WM, "button-layout").is_ok());
    }

    #[test]
    fn classics_generated_theme_turns_overlay_scrolling_off() {
        let overlay = |a: &Appearance| a.get(GNOME, "overlay-scrolling").unwrap();
        let mut c = crate::config::Config::default();
        assert_eq!(
            overlay(&Appearance::of(&c)),
            zbus::Variant::Bool(true),
            "Adwaita"
        );
        c.toolkits.gtk_theme = "reprise".into();
        assert_eq!(
            overlay(&Appearance::of(&c)),
            zbus::Variant::Bool(true),
            "nothing written yet"
        );
        let classic = Appearance {
            gtk_generated: Some("Reprise"),
            ..Appearance::of(&c)
        };
        assert_eq!(overlay(&classic), zbus::Variant::Bool(false));
        c.interface = Interface::Blue;
        let blue = Appearance {
            gtk_generated: Some("Reprise-alt"),
            ..Appearance::of(&c)
        };
        assert_eq!(overlay(&blue), zbus::Variant::Bool(true));
        assert!(
            changed(&classic, &blue)
                .iter()
                .any(|&(_, k, ref v)| k == "overlay-scrolling" && *v == zbus::Variant::Bool(true))
        );
    }

    #[test]
    fn gtk_reads_the_font_smoothing_and_a_change_signals_it() {
        let read = |a: &Appearance, key| match a.get(GNOME, key).unwrap() {
            zbus::Variant::Str(s) => s.to_string(),
            v => panic!("{key} is {v:?}"),
        };
        let mut c = crate::config::Config::default();
        let grayscale = Appearance::of(&c);
        assert_eq!(read(&grayscale, "font-antialiasing"), "grayscale");
        assert_eq!(read(&grayscale, "font-hinting"), "slight");
        assert_eq!(read(&grayscale, "font-rgba-order"), "rgb");
        assert_eq!(
            grayscale.get(GNOME, "text-scaling-factor"),
            Some(zbus::Variant::F64(1.0))
        );
        c.toolkits.font_smoothing = FontSmoothing::Subpixel;
        let subpixel = Appearance::of(&c);
        assert_eq!(read(&subpixel, "font-antialiasing"), "rgba");
        assert_eq!(read(&subpixel, "font-hinting"), "slight");
        c.toolkits.font_smoothing = FontSmoothing::None;
        let none = Appearance::of(&c);
        assert_eq!(read(&none, "font-antialiasing"), "none");
        assert_eq!(
            read(&none, "font-hinting"),
            "full",
            "monochrome glyphs are fully hinted"
        );
        assert_eq!(
            changed(&grayscale, &none),
            [
                (GNOME, "font-antialiasing", zbus::Variant::from("none")),
                (GNOME, "font-hinting", zbus::Variant::from("full")),
            ]
        );
    }

    #[test]
    fn a_dark_window_colour_by_hand_leaves_light_blue_and_glass_light() {
        for interface in ["blue", "glass"] {
            let c = crate::config::Config::parse(&format!(
                "[appearance]\ninterface = \"{interface}\"\n[colors]\nwindow = \"#101010\"\n"
            ))
            .unwrap();
            let a = Appearance::of(&c);
            assert_eq!(
                (a.color_scheme, a.mode),
                (2, reprisekit::glass::Mode::Light),
                "{interface}"
            );
        }
    }

    #[test]
    fn a_dark_classic_scheme_in_light_mode_reads_dark_to_the_portal_and_programs_alike() {
        let c = crate::config::Config::parse("[appearance]\ncolor_scheme = \"Nord\"\n").unwrap();
        assert!(!c.dark);
        let a = Appearance::of(&c);
        assert_eq!((a.color_scheme, a.mode), (1, reprisekit::glass::Mode::Dark));
    }

    #[test]
    fn dark_mode_reads_dark_everywhere_in_every_interface() {
        for interface in ["classic", "blue", "glass"] {
            let c = crate::config::Config::parse(&format!(
                "[appearance]\ninterface = \"{interface}\"\nmode = \"dark\"\n"
            ))
            .unwrap();
            let a = Appearance::of(&c);
            assert_eq!(a.color_scheme, 1, "dark {interface} is dark to the portal");
            assert_eq!(a.gtk_theme(), "Adwaita-dark", "{interface}");
            let s = Settings {
                current: Arc::new(Mutex::new(a)),
            };
            assert_eq!(
                String::try_from(s.lookup(look::NAMESPACE, look::MODE).unwrap()).unwrap(),
                "dark",
                "{interface}"
            );
        }
    }

    #[test]
    fn a_light_to_dark_glass_switch_signals_the_keys_that_moved() {
        let glass = |mode| {
            let c = crate::config::Config::parse(&format!(
                "[appearance]\ninterface = \"glass\"\nmode = \"{mode}\"\n"
            ))
            .unwrap();
            Appearance::of(&c)
        };
        let (light, dark) = (glass("light"), glass("dark"));
        assert!(!light.dark() && dark.dark());
        assert_eq!(
            changed(&light, &dark),
            [
                (NAMESPACE, "color-scheme", zbus::Variant::U32(1)),
                (
                    look::NAMESPACE,
                    look::COLORS,
                    zbus::Variant::from(dark.colors.clone())
                ),
                (look::NAMESPACE, look::MODE, zbus::Variant::from("dark")),
                (GNOME, "color-scheme", zbus::Variant::from("prefer-dark")),
                (GNOME, "gtk-theme", zbus::Variant::from("Adwaita-dark")),
            ],
            "the scheme, the colours and the mode move; the accent, icons, cursor and font stay"
        );
        assert!(
            changed(&dark, &dark).is_empty(),
            "nothing moved, nothing signalled"
        );
    }

    #[test]
    fn reduce_motion_reaches_gtk_freedesktop_and_reprise_keys_and_a_change_signals_each() {
        let still = |on: bool| {
            let c = crate::config::Config::parse(&format!("[effects]\nreduce_motion = {on}\n"));
            Appearance::of(&c.unwrap())
        };
        let (moving, reduced) = (still(false), still(true));
        assert_eq!(
            moving.get(NAMESPACE, "reduced-motion"),
            Some(zbus::Variant::U32(0))
        );
        assert_eq!(
            moving.get(GNOME, "enable-animations"),
            Some(zbus::Variant::Bool(true))
        );
        assert_eq!(
            changed(&moving, &reduced),
            [
                (NAMESPACE, "reduced-motion", zbus::Variant::U32(1)),
                (
                    look::NAMESPACE,
                    look::REDUCE_MOTION,
                    zbus::Variant::from("true".to_string())
                ),
                (GNOME, "enable-animations", zbus::Variant::Bool(false)),
            ]
        );
    }
}
