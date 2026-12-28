//! `[toolkits]`: writes the generated GTK theme (GTK3 and GTK4) and Qt palette at start and on
//! every retheme.
//!
//! GTK3 reloads its theme only when `gtk-theme` names another one, so a new look goes into the
//! [`GTK_SLOTS`] directory GTK is not reading and the portal then names that one. A Qt tool's conf
//! is written only when absent or carrying `toolkit::QT_CONF_MARKER`; a user's own is left alone.

use crate::compositor::State;
use crate::config::{Config, TOOLKIT_AUTO, TOOLKIT_REPRISE};
use reprisekit::theme::ColorScheme;
use reprisekit::toolkit;
use reprisexdg::worker::Worker;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

mod gtk4;

/// The two GTK theme directories the CSS alternates between.
pub const GTK_SLOTS: [&str; 2] = ["Reprise", "Reprise-alt"];

/// In the order `QT_QPA_PLATFORMTHEME` prefers them.
const QT_TOOLS: [&str; 2] = ["qt6ct", "qt5ct"];

/// One at a time, so the newest look's files are written last.
static WRITER: LazyLock<Worker> = LazyLock::new(|| Worker::new("toolkit files"));

/// What programs were last told.
#[derive(Debug, Default)]
pub struct Told {
    /// [`State::toolkit_rgba_order`].
    pub told_order: Option<&'static str>,
    pub files: Generated,
    /// Counts the calls of [`follow`].
    asked: u64,
}

/// What has been written this session.
#[derive(Clone, Debug, Default)]
pub struct Generated {
    gtk: Option<usize>,
    gtk_css: String,
    qt: Option<&'static str>,
}

impl Generated {
    /// The generated GTK theme's name, once written.
    pub fn gtk_theme(&self) -> Option<&'static str> {
        self.gtk.map(|i| GTK_SLOTS[i])
    }

    /// The Qt platform theme reading the generated palette, if any.
    pub fn qt(&self) -> Option<&'static str> {
        self.qt
    }

    fn gtk_slot_for(&self, css: &str) -> Option<usize> {
        match self.gtk {
            Some(_) if self.gtk_css == css => None,
            Some(i) => Some(1 - i),
            None => Some(0),
        }
    }
}

/// Where the files go: `$XDG_DATA_HOME` and `$XDG_CONFIG_HOME`, and the Qt tools found on `PATH`.
pub struct Dirs {
    pub data_home: PathBuf,
    pub config_home: PathBuf,
    pub qt_tools: Vec<&'static str>,
}

impl Dirs {
    pub fn from_env() -> Dirs {
        Dirs {
            data_home: reprisexdg::data_home().unwrap_or_default(),
            config_home: reprisexdg::config_home().unwrap_or_default(),
            qt_tools: qt_tools_installed(),
        }
    }
}

/// The Qt tools with an executable on `PATH`.
pub fn qt_tools_installed() -> Vec<&'static str> {
    QT_TOOLS.into_iter().filter(|t| reprisexdg::program::find(t).is_some()).collect()
}

/// On the loop: the files stand before the Settings portal first answers.
pub fn write_at_start(state: &mut State) {
    let files = writing(state)();
    take(state, files);
}

/// Writes the files for the look in force off the loop, then tells programs the look. Files that a
/// later call replaces are not told, so its own go into the slot that GTK still does not read.
pub fn follow(state: &mut State) {
    state.toolkits.asked += 1;
    let asked = state.toolkits.asked;
    let write = writing(state);
    let Some(tx) = state.fsjobs.sender() else {
        let files = write();
        return tell(state, files);
    };
    WRITER.send(move || {
        let files = write();
        let _ = tx.send(Box::new(move |state: &mut State| {
            if state.toolkits.asked == asked {
                tell(state, files);
            }
        }));
    });
}

/// At the session's end: an exit in the middle of a write would leave half a file.
pub fn finish() {
    if WRITER.run(Duration::from_secs(3), || ()).is_none() {
        log::warn!("the disk does not answer; the files of the last look may be incomplete");
    }
}

fn writing(state: &State) -> impl FnOnce() -> Generated + Send + use<> {
    let (mut files, cfg) = (state.toolkits.files.clone(), state.config.clone());
    let icons = state.icons.theme();
    move || {
        update(&mut files, &cfg, icons.toolkit_theme(), &Dirs::from_env());
        files
    }
}

/// Returns whether the session's `QT_QPA_PLATFORMTHEME` or `QT_FONT_DPI` changed.
fn take(state: &mut State, files: Generated) -> bool {
    state.toolkits.files = files;
    state.env.set_qt(
        &state.config.toolkits.qt_platform_theme,
        state.toolkits.files.qt(),
        state.config.accessibility.text_size,
    )
}

/// Hands the look to programs: the session environment, the GTK portal, XSETTINGS and the tray.
fn tell(state: &mut State, files: Generated) {
    let look = repriseconf::look::text(&state.config_file, state.config.dark);
    let look = state.env.set_look(look, state.config.cursor.effective());
    let qt = take(state, files);
    if look || qt {
        crate::spawn::export_session_env(&state.env);
    }
    let appearance = crate::tray::settings::Appearance::live(state);
    crate::spawn::theme_portal_gtk(&state.env, appearance.gtk_theme());
    crate::tray::send_look(state, appearance);
}

/// Write the generated theme and palette for `cfg`'s look, as its `[toolkits]` keys ask; the Qt
/// palette's conf names `icon_theme`.
pub fn update(generated: &mut Generated, cfg: &Config, icon_theme: &str, dirs: &Dirs) {
    let colors = &cfg.theme.colors;
    let text_size = cfg.accessibility.text_size;
    if cfg.toolkits.gtk_theme == TOOLKIT_REPRISE {
        let css = toolkit::gtk3_css(colors, cfg.interface, text_size);
        if let Some(slot) = generated.gtk_slot_for(&css) {
            let theme = dirs.data_home.join("themes").join(GTK_SLOTS[slot]);
            let dir = theme.join("gtk-3.0");
            let gtk4 = toolkit::gtk4_theme_css(colors, cfg.interface, text_size);
            // The pictures first: GTK reads them once the CSS names them.
            let written = toolkit::gtk3_assets(colors, cfg.interface, text_size)
                .iter()
                .try_for_each(|(rel, bytes)| write_bytes_if_changed(&dir.join(rel), bytes))
                .and_then(|()| write_if_changed(&theme.join("gtk-4.0/gtk.css"), &gtk4))
                // GTK4 reads gtk-dark.css instead under a dark colour scheme.
                .and_then(|_| write_if_changed(&theme.join("gtk-4.0/gtk-dark.css"), &gtk4))
                .and_then(|_| write_if_changed(&dir.join("gtk.css"), &css));
            match written {
                Ok(_) => {
                    generated.gtk = Some(slot);
                    generated.gtk_css = css;
                }
                Err(e) => log::warn!("{}: {e}; GTK keeps its theme", dir.display()),
            }
        }
    }
    // After the theme: the GTK4 file carries Classic's edges only over the generated Classic theme.
    let classic_theme = cfg.interface == reprisekit::interface::Interface::Classic
        && cfg.toolkits.gtk_theme == TOOLKIT_REPRISE
        && generated.gtk.is_some();
    gtk4::update(cfg, &dirs.config_home, classic_theme);
    generated.qt = None;
    if writes_qt_palette(&cfg.toolkits.qt_platform_theme, colors) {
        if cfg.toolkits.qt_platform_theme == TOOLKIT_REPRISE && dirs.qt_tools.is_empty() {
            log::warn!(
                "[toolkits] qt_platform_theme = \"reprise\" needs qt6ct or qt5ct; Qt takes \"auto\""
            );
        }
        let palette = toolkit::qt_colors(colors);
        for tool in &dirs.qt_tools {
            match write_qt(
                &dirs.config_home.join(tool),
                tool,
                &palette,
                icon_theme,
                (cfg.accessibility.text_size != 100).then_some(&cfg.theme.fonts),
            ) {
                Ok(()) => {
                    generated.qt.get_or_insert(tool);
                }
                Err(e) => log::warn!("{tool}: {e}; Qt programs it would theme take \"auto\""),
            }
        }
    }
}

/// Whether `[toolkits] qt_platform_theme` = `configured` has Qt read the generated palette in
/// `colors`: under "reprise", and under "auto" while a High Contrast scheme is on, since Qt's
/// portal theme takes only light or dark from the portal and builds its own palette.
fn writes_qt_palette(configured: &str, colors: &ColorScheme) -> bool {
    configured == TOOLKIT_REPRISE
        || (configured == TOOLKIT_AUTO && reprisekit::schemes::is_high_contrast(colors))
}

/// Leaves a conf without the marker, or one that cannot be read, alone. The tools watch `dir`, not
/// `colors/`, so the conf is renamed into place again for each new palette.
fn write_qt(
    dir: &Path,
    tool: &str,
    palette: &str,
    icon_theme: &str,
    font: Option<&reprisekit::theme::FontConfig>,
) -> std::io::Result<()> {
    let conf = dir.join(format!("{tool}.conf"));
    let there = match std::fs::read_to_string(&conf) {
        Ok(text) if text.starts_with(toolkit::QT_CONF_MARKER) => Some(text),
        Ok(_) => {
            return Err(std::io::Error::other(format!(
                "{} is not Reprise's; left as it is",
                conf.display()
            )));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(std::io::Error::other(format!(
                "{} cannot be read: {e}; left as it is",
                conf.display()
            )));
        }
    };
    let colors = dir.join("colors/Reprise.conf");
    let palette_changed = write_if_changed(&colors, palette)?;
    let text = toolkit::qt_conf(&colors.to_string_lossy(), icon_theme, font);
    if palette_changed || there.as_deref() != Some(text.as_str()) {
        repriseconf::write_atomic(&conf, &text)?;
    }
    Ok(())
}

/// Write `bytes` to `path`, making its directory, unless it holds them already. Not synced or
/// renamed: a torn picture heals on the next retheme, and syncing forty would hold up the start.
fn write_bytes_if_changed(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if std::fs::read(path).is_ok_and(|b| b == bytes) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, bytes)
}

/// Write `text` to `path` atomically unless it holds it already.
fn write_if_changed(path: &Path, text: &str) -> std::io::Result<bool> {
    if std::fs::read_to_string(path).is_ok_and(|t| t == text) {
        return Ok(false);
    }
    repriseconf::write_atomic(path, text)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            Scratch(crate::harness::scratch_dir(&format!("toolkits-{name}")))
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    fn dirs(root: &Path, qt: &[&'static str]) -> Dirs {
        Dirs {
            data_home: root.join("data"),
            config_home: root.join("config"),
            qt_tools: qt.to_vec(),
        }
    }

    fn reprise() -> Config {
        Config::parse("[toolkits]\ngtk_theme = \"reprise\"\nqt_platform_theme = \"reprise\"\n")
            .unwrap()
    }

    #[test]
    fn the_gtk_theme_alternates_between_its_two_slots() {
        let tmp = Scratch::new("slots");
        let d = dirs(tmp.path(), &[]);
        let mut g = Generated::default();
        let mut cfg = reprise();
        update(&mut g, &cfg, "hicolor", &d);
        assert_eq!(g.gtk_theme(), Some("Reprise"));
        let first = d.data_home.join("themes/Reprise/gtk-3.0/gtk.css");
        assert_eq!(
            std::fs::read_to_string(&first).unwrap(),
            toolkit::gtk3_css(&cfg.theme.colors, cfg.interface, cfg.accessibility.text_size)
        );
        assert_eq!(
            std::fs::read_to_string(d.data_home.join("themes/Reprise/gtk-4.0/gtk.css")).ok(),
            Some(toolkit::gtk4_theme_css(
                &cfg.theme.colors,
                cfg.interface,
                cfg.accessibility.text_size
            ))
        );
        assert_eq!(
            std::fs::read_to_string(d.data_home.join("themes/Reprise/gtk-4.0/gtk-dark.css")).ok(),
            Some(toolkit::gtk4_theme_css(
                &cfg.theme.colors,
                cfg.interface,
                cfg.accessibility.text_size
            )),
            "and under a dark colour scheme"
        );
        for (rel, bytes) in
            toolkit::gtk3_assets(&cfg.theme.colors, cfg.interface, cfg.accessibility.text_size)
        {
            let file = d.data_home.join("themes/Reprise/gtk-3.0").join(&rel);
            assert_eq!(std::fs::read(&file).ok(), Some(bytes), "{rel}");
        }
        update(&mut g, &cfg, "hicolor", &d);
        assert_eq!(g.gtk_theme(), Some("Reprise"), "the same look stays put");
        cfg.theme.colors = reprisekit::schemes::scheme("Tokyo Night").unwrap();
        update(&mut g, &cfg, "hicolor", &d);
        assert_eq!(g.gtk_theme(), Some("Reprise-alt"));
        assert!(
            std::fs::read_to_string(d.data_home.join("themes/Reprise-alt/gtk-3.0/gtk.css"))
                .unwrap()
                .contains("gtk-contained-dark.css")
        );
        cfg.theme.colors = reprisekit::schemes::scheme("Brick").unwrap();
        update(&mut g, &cfg, "hicolor", &d);
        assert_eq!(g.gtk_theme(), Some("Reprise"), "and back to the first");
        cfg.interface = reprisekit::interface::Interface::Classic;
        cfg.accessibility.text_size = 200;
        update(&mut g, &cfg, "hicolor", &d);
        assert_eq!(g.gtk_theme(), Some("Reprise-alt"), "a text size is a new look");
        assert!(
            std::fs::read_to_string(d.data_home.join("themes/Reprise-alt/gtk-3.0/gtk.css"))
                .unwrap()
                .contains("min-width: 26px;"),
            "the check boxes double at 200%"
        );
    }

    #[test]
    fn of_two_quick_looks_programs_hear_the_newest_and_only_with_its_files_written() {
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        let look = |scheme: &str| {
            let toml = format!(
                "[appearance]\ncolor_scheme = \"{scheme}\"\n[toolkits]\ngtk_theme = \"reprise\"\n"
            );
            Config::parse(&toml).unwrap()
        };
        let css =
            |c: &Config| toolkit::gtk3_css(&c.theme.colors, c.interface, c.accessibility.text_size);
        let themes = reprisexdg::data_home().unwrap().join("themes");
        let on_disk =
            |slot: &str| std::fs::read_to_string(themes.join(slot).join("gtk-3.0/gtk.css")).ok();
        let (first, second, third) = (look("Brick"), look("Tokyo Night"), look("Rose"));
        let mut h = crate::harness::Harness::with_config(first.clone());
        crate::fsjobs::setup(&mut h.state);
        write_at_start(&mut h.state);
        let (_events, heard) = crate::tray::headless(&mut h.state);
        let told = || {
            std::iter::from_fn(|| heard.try_recv().ok())
                .filter_map(|c| match c {
                    crate::tray::TrayCommand::Appearance(a) => a.gtk_generated,
                    _ => None,
                })
                .last()
        };

        crate::configwatch::reload(&mut h.state, second.clone());
        finish();
        assert_eq!(on_disk("Reprise-alt"), Some(css(&second)), "the session's end waits for it");
        let (go, held) = std::sync::mpsc::channel::<()>();
        WRITER.send(move || held.recv());
        let exported = || {
            crate::spawn::user_manager_calls()
                .into_iter()
                .filter(|c| c[0] == "dbus-update-activation-environment")
                .map(|c| c.iter().any(|v| v.starts_with("REPRISE_LOOK=") && v.contains("Rose")))
                .collect::<Vec<_>>()
        };
        exported();
        h.state.config_file = "appearance = { color_scheme = \"Rose\" }".parse().unwrap();
        crate::configwatch::reload(&mut h.state, third.clone());
        h.dispatch();
        assert_eq!(told(), None, "the files of the newest look are not written yet");
        assert_eq!(exported(), [false; 0]);
        go.send(()).unwrap();
        h.until("the newest look", |s| s.toolkits.files.gtk_theme() == Some("Reprise-alt"));
        assert_eq!(told(), Some("Reprise-alt"));
        assert_eq!(exported(), [true]);
        assert_eq!(on_disk("Reprise-alt"), Some(css(&third)));
        assert_eq!(on_disk("Reprise"), Some(css(&first)), "GTK read it until now");
    }

    #[test]
    fn a_qt_conf_that_cannot_be_read_as_text_stays_as_it_is() {
        let tmp = Scratch::new("qtunread");
        let conf = tmp.path().join("qt6ct.conf");
        std::fs::create_dir_all(tmp.path()).unwrap();
        std::fs::write(&conf, b"\xff").unwrap();
        assert!(write_qt(tmp.path(), "qt6ct", "p", "hicolor", None).is_err());
        assert_eq!(std::fs::read(&conf).unwrap(), b"\xff");
        std::fs::remove_file(&conf).unwrap();
        write_qt(tmp.path(), "qt6ct", "p", "hicolor", None).unwrap();
        let text = std::fs::read_to_string(&conf).unwrap();
        assert!(text.starts_with(toolkit::QT_CONF_MARKER));
    }

    #[test]
    fn the_gtk4_file_carries_classics_edges_only_over_the_classic_theme() {
        let tmp = Scratch::new("gtk4edges");
        let d = dirs(tmp.path(), &[]);
        let file = d.config_home.join("gtk-4.0/gtk.css");
        let edged = |cfg: &Config| {
            update(&mut Generated::default(), cfg, "hicolor", &d);
            std::fs::read_to_string(&file).unwrap().contains("data:image/png;base64,")
        };
        let mut cfg =
            Config::parse("[toolkits]\ngtk_theme = \"reprise\"\ngtk4_colors = true\n").unwrap();
        assert!(edged(&cfg), "Classic theme");
        cfg.toolkits.gtk_theme = "auto".into();
        assert!(!edged(&cfg), "GTK4's own theme: colours only");
        cfg.toolkits.gtk_theme = "reprise".into();
        cfg.interface = reprisekit::interface::Interface::Blue;
        assert!(!edged(&cfg), "Blue theme: colours only");
    }

    #[test]
    fn other_values_write_nothing() {
        let tmp = Scratch::new("other");
        let d = dirs(tmp.path(), &["qt6ct"]);
        let mut g = Generated::default();
        update(&mut g, &Config::default(), "hicolor", &d);
        assert_eq!((g.gtk_theme(), g.qt()), (None, None));
        assert!(!tmp.path().join("data").exists());
        assert!(!tmp.path().join("config").exists());
    }

    #[test]
    fn auto_takes_the_qt_palette_only_under_high_contrast() {
        let standard = Config::default().theme.colors.clone();
        for name in ["High Contrast #1", "High Contrast White"] {
            let hc = reprisekit::schemes::scheme(name).unwrap();
            assert!(writes_qt_palette("auto", &hc), "{name}");
            assert!(!writes_qt_palette("qt6ct", &hc), "{name}: a named theme stands");
        }
        assert!(!writes_qt_palette("auto", &standard));
        assert!(writes_qt_palette("reprise", &standard));
    }

    #[test]
    fn auto_under_high_contrast_writes_the_qt_palette_for_an_installed_tool() {
        let tmp = Scratch::new("auto-hc");
        let cfg = Config::parse("[appearance]\ncolor_scheme = \"High Contrast #1\"\n").unwrap();
        assert!(reprisekit::schemes::is_high_contrast(&cfg.theme.colors));
        let mut g = Generated::default();
        update(&mut g, &cfg, "hicolor", &dirs(tmp.path(), &["qt6ct"]));
        assert_eq!(g.qt(), Some("qt6ct"));
        let colors = tmp.path().join("config/qt6ct/colors/Reprise.conf");
        assert_eq!(std::fs::read_to_string(colors).unwrap(), toolkit::qt_colors(&cfg.theme.colors));
        update(&mut g, &cfg, "hicolor", &dirs(tmp.path(), &[]));
        assert_eq!(g.qt(), None, "without a tool Qt keeps the portal's theme");
    }

    #[test]
    fn qt_writes_under_the_marker_and_leaves_a_users_conf_alone() {
        let tmp = Scratch::new("qt");
        let d = dirs(tmp.path(), &["qt6ct", "qt5ct"]);
        let mut g = Generated::default();
        let own = "[Appearance]\nstyle=kvantum\n";
        let qt5 = d.config_home.join("qt5ct/qt5ct.conf");
        std::fs::create_dir_all(qt5.parent().unwrap()).unwrap();
        std::fs::write(&qt5, own).unwrap();
        update(&mut g, &reprise(), "Adwaita", &d);
        assert_eq!(g.qt(), Some("qt6ct"));
        let colors = d.config_home.join("qt6ct/colors/Reprise.conf");
        assert_eq!(
            std::fs::read_to_string(&colors).unwrap(),
            toolkit::qt_colors(&reprise().theme.colors)
        );
        let conf = std::fs::read_to_string(d.config_home.join("qt6ct/qt6ct.conf")).unwrap();
        assert!(conf.starts_with(toolkit::QT_CONF_MARKER));
        assert!(conf.contains(&format!("color_scheme_path={}\n", colors.display())));
        assert_eq!(std::fs::read_to_string(&qt5).unwrap(), own);
        assert!(!d.config_home.join("qt5ct/colors").exists());

        let only5 = dirs(tmp.path(), &["qt5ct"]);
        update(&mut g, &reprise(), "Adwaita", &only5);
        assert_eq!(g.qt(), None, "the user's qt5ct.conf stands");
        update(&mut g, &reprise(), "Adwaita", &dirs(tmp.path(), &[]));
        assert_eq!(g.qt(), None, "no tool, no generated theme");
    }

    #[test]
    fn the_qt_conf_names_the_icon_theme_gtk_gets_over_the_configured_hicolor() {
        let tmp = Scratch::new("qt-icons");
        let d = dirs(tmp.path(), &["qt6ct"]);
        let cfg = reprise();
        assert_eq!(cfg.icons.theme, "hicolor");
        update(&mut Generated::default(), &cfg, "Adwaita", &d);
        let conf = std::fs::read_to_string(d.config_home.join("qt6ct/qt6ct.conf")).unwrap();
        assert!(conf.contains("\nicon_theme=Adwaita\n"), "{conf}");
    }
}
