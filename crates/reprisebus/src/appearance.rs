//! The look a running program follows, from the compositor's Settings portal backend: asked there
//! and not through the portal's frontend, which a program at log on would start for this alone. A
//! program starts with the look in its environment; these keys carry every change after that.

use crate::{Props, prop};
use std::collections::HashMap;
use zbus::OwnedVariant;
use zbus::proxy::{Builder, CacheProperties};
use zbus::{Connection, Proxy};

pub const SETTINGS_NAME: &str = "org.freedesktop.impl.portal.desktop.reprise-settings";
pub const SETTINGS_PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE: &str = "org.freedesktop.impl.portal.Settings";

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
/// current value, then on every change. Without a Reprise session on the bus there are no calls.
pub fn watch(mut changed: impl FnMut(&str, String) + Send + 'static) {
    let run = move || {
        if let Err(e) = crate::session().and_then(|conn| follow(&conn, &mut changed)) {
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

fn follow(conn: &Connection, changed: &mut impl FnMut(&str, String)) -> zbus::Result<()> {
    let proxy: Proxy = crate::wait(
        Builder::new(conn)
            .destination(SETTINGS_NAME)
            .path(SETTINGS_PATH)
            .interface(IFACE)
            .cache_properties(CacheProperties::No)
            .build(),
    )?;
    // Subscribed before the read, so a change in between is not lost.
    let signals = crate::wait(proxy.receive_signal("SettingChanged"))?;
    let namespaces = (vec![NAMESPACE],);
    let read = proxy.call::<_, _, HashMap<String, Props>>("ReadAll", &namespaces);
    match crate::wait(read) {
        Ok(all) => {
            let look = all.get(NAMESPACE);
            for key in KEYS {
                if let Some(s) = look.and_then(|l| prop(l, key)) {
                    changed(key, s);
                }
            }
        }
        Err(e) => log::debug!("appearance: ReadAll: {e}"),
    }
    for msg in crate::blocking_iter(signals) {
        let Ok((namespace, key, value)) =
            msg.body().deserialize::<(String, String, OwnedVariant)>()
        else {
            continue;
        };
        if namespace == NAMESPACE
            && KEYS.contains(&key.as_str())
            && let Ok(s) = String::try_from(value)
        {
            changed(&key, s);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testbus::{CEILING, bus_with_no_services, connect, serve};
    use std::sync::mpsc::{Sender, channel};
    use zbus::object_server::SignalEmitter;

    /// Tells what each read asks for, and turns dark while it answers.
    struct Backend(Sender<Vec<String>>);

    #[zbus::interface(name = "org.freedesktop.impl.portal.Settings")]
    impl Backend {
        async fn read_all(
            &self,
            #[zbus(signal_emitter)] at: SignalEmitter<'_>,
            namespaces: Vec<String>,
        ) -> HashMap<String, Props> {
            self.0.send(namespaces).unwrap();
            let dark = zbus::Variant::from("dark");
            Backend::setting_changed(&at, NAMESPACE, MODE, dark)
                .await
                .unwrap();
            let value = |key: &str| {
                zbus::Variant::from(format!("{key} now"))
                    .try_into()
                    .unwrap()
            };
            let look = KEYS.map(|key| (key.to_string(), value(key)));
            HashMap::from([(NAMESPACE.to_string(), look.into())])
        }

        #[zbus(signal)]
        async fn setting_changed(
            at: &SignalEmitter<'_>,
            namespace: &str,
            key: &str,
            value: zbus::Variant<'_>,
        ) -> zbus::Result<()>;
    }

    #[test]
    fn a_program_reads_its_look_in_one_call_and_misses_no_change_meanwhile() {
        let Some(bus) = bus_with_no_services() else {
            return;
        };
        let (tx, asked) = channel();
        let backend = zbus::block_on(async {
            let conn = connect(&bus.1).await;
            serve(&conn, SETTINGS_PATH, Backend(tx)).await;
            conn.request_name(SETTINGS_NAME).await.unwrap();
            conn
        });
        let program = zbus::block_on(connect(&bus.1));
        let (tx, heard) = channel();
        std::thread::spawn(move || {
            follow(&program, &mut |key, value| {
                let _ = tx.send((key.to_string(), value));
            })
        });
        let next = || heard.recv_timeout(CEILING).expect("a value");
        for key in KEYS {
            assert_eq!(next(), (key.to_string(), format!("{key} now")));
        }
        assert_eq!(next(), (MODE.to_string(), "dark".to_string()));
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), [[NAMESPACE]]);
        drop(backend);
    }
}
