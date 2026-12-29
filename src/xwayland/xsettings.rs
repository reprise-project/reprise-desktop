//! The XSETTINGS X11 programs read. The scale goes beside `Xft.dpi`: GTK reads
//! `Gdk/WindowScalingFactor` and `Gdk/UnscaledDPI` from them before `RESOURCE_MANAGER`. The look
//! carries the theme, icons, cursor and font the settings portal hands GTK on Wayland, as GTK on X11 reads
//! no portal. Smithay's window manager owns `_XSETTINGS_S0` and publishes them.

use crate::compositor::State;
use crate::tray::settings::Appearance;
use reprisekit::cursortheme::Theme;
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
    let rgba = if antialiasing == "rgba" { a.rgba_order } else { "none" };
    vec![
        ("Net/ThemeName", Str(a.gtk_theme().to_string())),
        ("Net/IconThemeName", Str(a.toolkit_icon_theme.clone())),
        ("Gtk/CursorThemeName", Str(a.cursor_theme.clone())),
        ("Gtk/CursorThemeSize", Int(a.cursor_size)),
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

    /// Gives the root window the theme's arrow, which shows over an X11 window that sets none.
    pub fn sync_x11_cursor(&mut self) {
        if self.xwayland.wm.is_none() {
            return;
        }
        let read = |theme: &Theme, size| {
            crate::cursor::first(theme, "default", size, |images| {
                let i = &images[0];
                let (size, (x, y)) = ((i.width as u16, i.height as u16), i.hotspot);
                (i.pixels.to_vec(), size, (x as u16, y as u16))
            })
        };
        crate::cursor::with_theme(self, read, |state, arrow| {
            let (Some((pixels, size, hotspot)), Some(wm)) = (arrow, &mut state.xwayland.wm) else {
                return;
            };
            let mut set = || wm.set_cursor(&pixels, size.into(), hotspot.into());
            let set = match &state.xwayland.guard {
                Some(guard) => guard.over(set),
                None => set(),
            };
            if let Err(e) = set {
                log::warn!("X11 root cursor: {e}");
            }
        });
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
    fn an_x11_window_that_sets_no_cursor_shows_the_themes_arrow() {
        use crate::harness::x11::x_answer;
        use x11rb::protocol::xfixes::ConnectionExt as _;
        let icons = reprisexdg::data_home().expect("a data home").join("icons");
        let themes = [("x11-arrow", 10), ("x11-arrow-b", 5)].map(|(name, shade)| {
            let of = |i: u8| if i % 4 == 3 { 0xff } else { i * shade };
            let pixels: Vec<u8> = (0..24).map(of).collect();
            let arrow = reprisekit::cursortheme::Image {
                size: 24,
                width: 3,
                height: 2,
                hotspot: (2, 1),
                delay: 0,
                pixels: &pixels,
            };
            let dir = icons.join(name).join("cursors");
            std::fs::create_dir_all(&dir).expect("mkdir");
            std::fs::write(dir.join("default"), reprisekit::cursortheme::file_of(&[arrow]))
                .expect("write");
            let mut config = crate::config::Config::default();
            config.cursor.theme = name.into();
            (config, ((3, 2), (2, 1), pixels))
        });
        let mut h = crate::harness::Harness::with_config(themes[0].0.clone());
        crate::cursor::load(&mut h.state);
        h.output("TEST-1", 640, 480);
        let x = h.connect_x11();
        let w = h.map_x11(&x, "gitk", 300, 200);
        h.x11_settle(w);
        let (ox, oy) = h.state.win(w).expect("the window").client_origin();
        h.pointer_to(f64::from(ox + 50), f64::from(oy + 50));
        for (config, want) in themes {
            let theme = config.cursor.theme.clone();
            crate::configwatch::reload(&mut h.state, config);
            let shown = x_answer(&mut h, &x, &want, |c| {
                c.xfixes_query_version(5, 0).unwrap().reply().unwrap();
                let i = c.xfixes_get_cursor_image().unwrap().reply().unwrap();
                let pixels = i.cursor_image.iter().flat_map(|p| p.to_le_bytes()).collect();
                ((i.width, i.height), (i.xhot, i.yhot), pixels)
            });
            assert_eq!(shown, want, "{theme}");
        }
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
        assert_eq!(get(&light, "Net/IconThemeName"), &text(&a.toolkit_icon_theme));
        assert_eq!(
            get(&light, "Gtk/FontName"),
            &text("DejaVu Sans 12"),
            "16 px is 12 pt, as X11 GTK applies no text scaling"
        );
        let dark = look(&Appearance { color_scheme: 1, ..a });
        assert_eq!(get(&dark, "Net/ThemeName"), &text("Adwaita-dark"));
        let (theme, size) = cfg.cursor.effective();
        assert_eq!(get(&dark, "Gtk/CursorThemeName"), &text(&theme));
        assert_eq!(get(&dark, "Gtk/CursorThemeSize"), &Setting::Int(size as i32));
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
