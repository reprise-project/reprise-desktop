//! The XSETTINGS X11 programs read. The scale goes beside `Xft.dpi`: GTK reads
//! `Gdk/WindowScalingFactor` and `Gdk/UnscaledDPI` from them before `RESOURCE_MANAGER`. The look
//! carries the theme, icons and font the settings portal hands GTK on Wayland, as GTK on X11 reads
//! no portal. Smithay's window manager owns `_XSETTINGS_S0` and publishes them.

use crate::compositor::State;
use crate::tray::settings::Appearance;
use smithay::xwayland::{X11Wm, xwm::settings::Value};

/// `Gdk/UnscaledDPI` at the base of 96 dpi, in 1024ths.
pub(super) const BASE_UNSCALED: i32 = super::scale::BASE_DPI as i32 * 1024;

/// The settings for whole scale `scale` over `unscaled` dpi; DPI values are in 1024ths.
pub(super) fn settings(scale: u32, unscaled: i32) -> [(&'static str, i32); 3] {
    let scale = i32::try_from(scale).unwrap_or(i32::MAX);
    [
        ("Gdk/UnscaledDPI", unscaled),
        ("Gdk/WindowScalingFactor", scale),
        ("Xft/DPI", unscaled.saturating_mul(scale)),
    ]
}

/// Publishes [`settings`] for `scale` over `unscaled` dpi.
pub(super) fn publish(wm: &mut X11Wm, scale: u32, unscaled: i32) {
    let settings = settings(scale, unscaled).map(|(name, v)| (name.to_owned(), Value::Integer(v)));
    if let Err(e) = wm.set_xsettings(settings.into_iter()) {
        log::warn!("XSETTINGS: {e}");
    }
}

/// A look setting's value, kept to tell whether the look moved.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Setting {
    Int(i32),
    Str(String),
}

/// The look GTK 3 and 4 read from XSETTINGS, from `a`'s GNOME keys. X11 GTK has no dark setting:
/// the theme name carries it ("Adwaita-dark", or the generated theme in the scheme's colours).
pub(super) fn look(a: &Appearance) -> Vec<(&'static str, Setting)> {
    use Setting::{Int, Str};
    let (antialiasing, hinting) = a.font_smoothing.gnome_keys();
    let rgba = if antialiasing == "rgba" {
        a.rgba_order
    } else {
        "none"
    };
    vec![
        ("Net/ThemeName", Str(a.gtk_theme().to_string())),
        ("Net/IconThemeName", Str(a.toolkit_icon_theme.clone())),
        ("Gtk/FontName", Str(a.x11_font_name.clone())),
        ("Xft/Antialias", Int((antialiasing != "none").into())),
        ("Xft/Hinting", Int(1)),
        ("Xft/HintStyle", Str(format!("hint{hinting}"))),
        ("Xft/RGBA", Str(rgba.to_string())),
        ("Gtk/OverlayScrolling", Int((!a.classic_gtk_theme()).into())),
        ("Gtk/EnableAnimations", Int((!a.reduce_motion).into())),
        ("Net/DoubleClickTime", Int(a.double_click_ms)),
    ]
}

impl State {
    /// Tells the running server's programs look `a` through XSETTINGS when it moved.
    pub fn sync_x11_look(&mut self, a: &Appearance) {
        let look = look(a);
        let Some(wm) = &mut self.xwayland.wm else {
            return;
        };
        if self.xwayland.look.as_ref() == Some(&look) {
            return;
        }
        let values = look.iter().map(|(name, v)| {
            let v = match v {
                Setting::Int(i) => Value::Integer(*i),
                Setting::Str(s) => Value::String(s.clone()),
            };
            (name.to_string(), v)
        });
        if let Err(e) = wm.set_xsettings(values) {
            log::warn!("XSETTINGS: {e}");
        }
        self.xwayland.look = Some(look);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_2_is_192_dpi_over_a_96_dpi_unscaled_base() {
        assert_eq!(
            settings(2, BASE_UNSCALED),
            [
                ("Gdk/UnscaledDPI", 96 * 1024),
                ("Gdk/WindowScalingFactor", 2),
                ("Xft/DPI", 192 * 1024),
            ]
        );
    }

    fn get<'a>(look: &'a [(&'static str, Setting)], name: &str) -> &'a Setting {
        &look.iter().find(|(n, _)| *n == name).expect(name).1
    }

    fn text(s: &str) -> Setting {
        Setting::Str(s.to_string())
    }

    #[test]
    fn the_look_names_the_portals_theme_and_icons_and_the_font_at_the_text_size() {
        let toml = "[toolkits]\ngtk_theme = \"auto\"\n[accessibility]\ntext_size = 150\n";
        let mut cfg = crate::config::Config::parse(toml).unwrap();
        cfg.theme.fonts.family = vec!["DejaVu Sans".into()];
        cfg.theme.fonts.size_px = 16;
        let a = Appearance::of(&cfg);
        let light = look(&a);
        assert_eq!(get(&light, "Net/ThemeName"), &text("Adwaita"));
        assert_eq!(
            get(&light, "Net/IconThemeName"),
            &text(&a.toolkit_icon_theme)
        );
        assert_eq!(
            get(&light, "Gtk/FontName"),
            &text("DejaVu Sans 12"),
            "16 px is 12 pt, as X11 GTK applies no text scaling"
        );
        let dark = look(&Appearance {
            color_scheme: 1,
            ..a
        });
        assert_eq!(get(&dark, "Net/ThemeName"), &text("Adwaita-dark"));
    }

    #[test]
    fn the_look_carries_font_smoothing() {
        let mut a = Appearance::of(&crate::config::Config::default());
        a.font_smoothing = crate::config::FontSmoothing::Subpixel;
        a.rgba_order = "bgr";
        let rgba = look(&a);
        assert_eq!(get(&rgba, "Xft/Antialias"), &Setting::Int(1));
        assert_eq!(get(&rgba, "Xft/HintStyle"), &text("hintslight"));
        assert_eq!(get(&rgba, "Xft/RGBA"), &text("bgr"));
        a.font_smoothing = crate::config::FontSmoothing::None;
        let none = look(&a);
        assert_eq!(get(&none, "Xft/Antialias"), &Setting::Int(0));
        assert_eq!(get(&none, "Xft/HintStyle"), &text("hintfull"));
        assert_eq!(get(&none, "Xft/RGBA"), &text("none"));
    }
}
