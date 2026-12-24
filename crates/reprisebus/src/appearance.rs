//! The look a running program follows, through the Settings portal. A program starts with the look
//! in its environment; these keys carry every change after that.

use zbus::OwnedVariant;
use zbus::Proxy;
use zbus::proxy::{Builder, CacheProperties};

pub const NAMESPACE: &str = "org.reprise.appearance";
/// `classic`, `blue` or `glass`, as `REPRISE_INTERFACE`.
pub const INTERFACE: &str = "interface";
/// `blue`, `olive` or `silver`, as `REPRISE_BLUE_VARIANT`.
pub const BLUE_VARIANT: &str = "blue-variant";
/// As `REPRISE_COLORS`.
pub const COLORS: &str = "colors";
/// As `REPRISE_ICONS`.
pub const ICON_THEME: &str = "icon-theme";
/// `[fonts] shell_dlg`, a family or a font file's path; empty when unset.
pub const SHELL_DLG: &str = "shell-dlg";
/// `[fonts] family`, joined by commas ([`families`] splits them).
pub const FONT_FAMILY: &str = "font-family";
/// `[fonts] antialias`, `true` or `false`.
pub const FONT_ANTIALIAS: &str = "font-antialias";
/// `[fonts] subpixel`, `off`, `auto`, `rgb` or `bgr`.
pub const FONT_SUBPIXEL: &str = "font-subpixel";
/// `[fonts] contrast`, `off`, `mild` or `strong`.
pub const FONT_CONTRAST: &str = "font-contrast";

/// `light` or `dark`, as `REPRISE_MODE`: the mode in force, also under a schedule.
pub const MODE: &str = "mode";

/// `[glass] material`, `frosted`, `smoked` or `molten`, as `REPRISE_GLASS_MATERIAL`.
pub const GLASS_MATERIAL: &str = "glass-material";

/// `[glass] style`, `glass` or `onyx`, as `REPRISE_GLASS_STYLE`.
pub const GLASS_STYLE: &str = "glass-style";

/// `[glass] opaque_when_maximized`, `true` or `false`, as `REPRISE_GLASS_OPAQUE_MAXIMIZED`.
pub const GLASS_OPAQUE_MAXIMIZED: &str = "glass-opaque-maximized";

/// `[glass] color` as `#rrggbb`; a program starts with `config.toml`'s.
pub const GLASS_COLOR: &str = "glass-color";

/// `[glass] intensity`, 0 to 100 ("42"); a program starts with `config.toml`'s.
pub const GLASS_INTENSITY: &str = "glass-intensity";

/// Glass's High Contrast scheme (`[appearance] color_scheme`) by name, empty for none; a program
/// starts with `config.toml`'s.
pub const GLASS_CONTRAST: &str = "glass-contrast";

/// `[accessibility] text_size`, in percent ("150").
pub const TEXT_SIZE: &str = "text-size";

/// `[metrics] double_click_ms` in force, in ms ("500").
pub const DOUBLE_CLICK_MS: &str = "double-click-ms";

/// `[effects] reduce_motion`, `true` or `false`.
pub const REDUCE_MOTION: &str = "reduce-motion";

const KEYS: [&str; 19] = [
    INTERFACE,
    BLUE_VARIANT,
    MODE,
    GLASS_MATERIAL,
    GLASS_STYLE,
    GLASS_OPAQUE_MAXIMIZED,
    GLASS_COLOR,
    GLASS_INTENSITY,
    GLASS_CONTRAST,
    COLORS,
    ICON_THEME,
    SHELL_DLG,
    FONT_FAMILY,
    FONT_ANTIALIAS,
    FONT_SUBPIXEL,
    FONT_CONTRAST,
    TEXT_SIZE,
    DOUBLE_CLICK_MS,
    REDUCE_MOTION,
];

pub fn families(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .map(String::from)
        .collect()
}

/// Calls `changed(key, value)` from its own thread for each key of [`NAMESPACE`], first with the
/// current value, then on every change. Without a portal there are no calls.
pub fn watch(mut changed: impl FnMut(&str, String) + Send + 'static) {
    let run = move || {
        if let Err(e) = follow(&mut changed) {
            log::info!("appearance: {e}; the look stays as the program started");
        }
    };
    if let Err(e) = std::thread::Builder::new()
        .name("appearance".into())
        .spawn(run)
    {
        log::warn!("appearance thread: {e}");
    }
}

fn follow(changed: &mut impl FnMut(&str, String)) -> zbus::Result<()> {
    let conn = crate::session()?;
    let proxy: Proxy = crate::wait(
        Builder::new(&conn)
            .destination("org.freedesktop.portal.Desktop")
            .path("/org/freedesktop/portal/desktop")
            .interface("org.freedesktop.portal.Settings")
            .cache_properties(CacheProperties::No)
            .build(),
    )?;
    // Subscribed before the first read, so a change in between is not lost.
    let signals = crate::wait(proxy.receive_signal("SettingChanged"))?;
    for key in KEYS {
        match crate::wait(proxy.call::<_, _, OwnedVariant>("ReadOne", &(NAMESPACE, key))) {
            Ok(v) => {
                if let Some(s) = string(v) {
                    changed(key, s);
                }
            }
            Err(e) => log::debug!("appearance: ReadOne {key}: {e}"),
        }
    }
    for msg in crate::blocking_iter(signals) {
        let Ok((namespace, key, value)) =
            msg.body().deserialize::<(String, String, OwnedVariant)>()
        else {
            continue;
        };
        if namespace == NAMESPACE
            && KEYS.contains(&key.as_str())
            && let Some(s) = string(value)
        {
            changed(&key, s);
        }
    }
    Ok(())
}

fn string(v: OwnedVariant) -> Option<String> {
    String::try_from(v).ok()
}
