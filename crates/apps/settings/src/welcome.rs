//! What Welcome shares with the sheet: its picks read from and written into `config.toml` through
//! the sheet's model, and the Appearance page's sample of them.

use crate::appearancepage;
use crate::model::{self, Settings};
use reprisefs::apps::AppEntry;
use reprisekit::controls::welcome::{Picks, ReadyKeys};
use reprisekit::interface::Interface;
use reprisekit::schemes;
use reprisekit::theme::Theme;
use std::path::Path;

/// Whether `s`'s look is dark: its mode ([`appearancepage::mode_dark`]), or a dark Classic scheme.
pub(crate) fn dark(s: &Settings) -> bool {
    appearancepage::mode_dark(s)
        || appearancepage::interface(s) == Interface::Classic
            && schemes::scheme(&s.color_scheme).is_some_and(|c| c.is_dark())
}

/// The picks `text` holds. A text size off Welcome's steps reads as it is, so a write that
/// leaves the size alone keeps it.
pub fn read(text: &str) -> Picks {
    let s = model::load(text);
    Picks {
        interface: appearancepage::interface(&s),
        dark: dark(&s),
        text_size: u32::try_from(s.text_size).unwrap_or(100),
    }
}

/// `text`'s settings, and them with each pick that differs laid over, a new interface as the
/// Interface combo moves it; a "night" or "hours" mode stays as [`set_dark`] says.
fn with(text: &str, picks: &Picks) -> (Settings, Settings) {
    let base = model::load(text);
    let mut s = base.clone();
    let i = picks.interface;
    if appearancepage::interface(&s) != i {
        let from = std::mem::replace(&mut s.interface, i.as_str().into());
        model::switch_interface(&mut s, &from, text, &base);
    }
    set_dark(&mut s, picks.dark);
    s.text_size = picks.text_size.into();
    (base, s)
}

/// Make `s`'s look dark or light: the mode, and light also drops a dark Classic scheme. A
/// "night" or "hours" schedule stays while the session already looks as asked.
pub(crate) fn set_dark(s: &mut Settings, dark: bool) {
    if self::dark(s) == dark {
        return;
    }
    s.mode = if dark { "dark" } else { "light" }.into();
    if !dark && self::dark(s) {
        s.color_scheme.clear();
    }
}

/// Desktop entry `id` as the sheet's link rows find it: `None` when it is not installed or not shown.
pub fn entry(id: &str) -> Option<AppEntry> {
    crate::linkhost::find(id, &crate::linkhost::dirs())
}

/// The Appearance page's sample of `text` with `picks` written.
pub fn sample(text: &str, picks: &Picks) -> Theme {
    appearancepage::theme(&with(text, picks).1)
}

/// The keys Welcome's last page names, as `text`'s binds have them.
pub fn ready_keys(text: &str) -> ReadyKeys {
    let s = model::load(text);
    let clipboard = model::keys_for(&s.shortcuts, "clipboard-history");
    ReadyKeys {
        launcher: model::keys_for(&s.shortcuts, "launcher"),
        clipboard: clipboard.filter(|_| s.clipboard_history),
        overlay: s.shortcut_overlay,
    }
}

/// A set of Welcome's picks, such as those the user changed since it opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Touched {
    pub interface: bool,
    pub dark: bool,
    pub text_size: bool,
}

impl Touched {
    /// `self` and the picks that differ between `a` and `b`.
    pub fn and_moved(self, a: &Picks, b: &Picks) -> Touched {
        Touched {
            interface: self.interface || a.interface != b.interface,
            dark: self.dark || a.dark != b.dark,
            text_size: self.text_size || a.text_size != b.text_size,
        }
    }

    /// `file` with the touched picks taken from `wanted`. A touched interface takes `wanted`'s
    /// dark wish too, since the file reads light under Blue.
    pub fn over(self, file: Picks, wanted: &Picks) -> Picks {
        let mut p = file;
        if self.interface {
            p.interface = wanted.interface;
            p.dark = wanted.dark;
        }
        if self.dark {
            p.dark = wanted.dark;
        }
        if self.text_size {
            p.text_size = wanted.text_size;
        }
        p
    }
}

/// Write the `touched` picks of `wanted` into the config file at `path` as Apply would, merged
/// into the file as it is when written (another Welcome or Settings may have written it). The
/// file's text once written.
pub fn write(path: &Path, wanted: &Picks, touched: Touched) -> Result<String, String> {
    let written = repriseconf::edit(path, |text| {
        let (base, want) = with(text, &touched.over(read(text), wanted));
        model::save(text, &want, &base)
    });
    match written {
        Ok(r) => r,
        Err(e) => Err(e.to_string()),
    }
}

/// The interface a first login opens Welcome on: the one the login screen wore, which
/// reprise-login names in [`repriselogin::INTERFACE_ENV`], else `[login] interface` in
/// [`repriselogin::machine::MACHINE_CONFIG`] (another login manager names none).
pub fn first_login_interface() -> Option<Interface> {
    let worn = std::env::var(repriselogin::INTERFACE_ENV).ok();
    worn_else_login(
        worn.as_deref(),
        Path::new(repriselogin::machine::MACHINE_CONFIG),
    )
}

fn worn_else_login(worn: Option<&str>, login: &Path) -> Option<Interface> {
    if let Some(name) = worn {
        match Interface::parse(name) {
            Some(i) => return Some(i),
            None => log::warn!(
                "{}: no interface is named {name:?}",
                repriselogin::INTERFACE_ENV
            ),
        }
    }
    login_interface_in(login)
}

fn login_interface_in(login: &Path) -> Option<Interface> {
    let text = std::fs::read_to_string(login).ok()?;
    let named = repriselogin::machine::MachineConfig::parse(&text)
        .0
        .login
        .interface?;
    Interface::parse(named.as_str())
}

/// `look` written into the config file at `path` as the interface pick, as at a first login, when
/// the file names no interface yet: the file's text after. None when it names one, already shows
/// `look`, or cannot be written.
pub fn adopt_interface(path: &Path, look: Interface) -> Option<String> {
    const INTERFACE: repriseconf::Key = repriseconf::key("appearance", "interface");
    let written = repriseconf::edit(path, |text| {
        let doc: toml_edit::DocumentMut = text.parse().map_err(|_| None)?;
        if repriseconf::get(&doc, &INTERFACE).is_some() || read(text).interface == look {
            return Err(None);
        }
        let picks = Picks {
            interface: look,
            ..read(text)
        };
        let (base, want) = with(text, &picks);
        model::save(text, &want, &base).map_err(Some)
    });
    match written {
        Ok(Ok(text)) => Some(text),
        Ok(Err(None)) => None,
        Ok(Err(Some(e))) => {
            log::warn!("{}: {e}", path.display());
            None
        }
        Err(e) => {
            log::warn!("{}: {e}", path.display());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picks(interface: Interface, dark: bool, text_size: u32) -> Picks {
        Picks {
            interface,
            dark,
            text_size,
        }
    }

    fn written(text: &str, p: Picks) -> String {
        let (base, want) = with(text, &p);
        model::save(text, &want, &base).unwrap()
    }

    /// Under a schedule the Dark box and the sample say what the session is now, and a pick that
    /// differs from it replaces the schedule.
    #[test]
    fn a_schedule_reads_as_the_session_is_now() {
        let text = "[appearance]\ninterface = \"blue\"\nmode = \"hours\"\n";
        repriseapp::set_session_dark(true);
        assert!(read(text).dark, "Dark is ticked while the session is dark");
        assert!(
            sample(text, &read(text)).colors.is_dark(),
            "and the sample is dark"
        );
        assert!(
            written(text, picks(Interface::Blue, true, 100)).contains("mode = \"hours\""),
            "a tick that matches keeps the schedule"
        );
        assert!(
            !written(text, picks(Interface::Blue, false, 100)).contains("mode ="),
            "an untick drops the schedule for Light, the default mode"
        );
        repriseapp::set_session_dark(false);
        assert!(!read(text).dark, "Dark is clear while the session is light");
        assert!(
            !sample(text, &read(text)).colors.is_dark(),
            "and the sample is light"
        );
    }

    #[test]
    fn the_ready_keys_follow_the_binds() {
        assert_eq!(ready_keys(""), ReadyKeys::default());
        let text = "[clipboard]\nhistory = false\n\n[shortcut_overlay]\nenabled = false\n\n\
                    [[keybinds]]\nkeys = \"Super+space\"\naction = \"none\"\n\n\
                    [[keybinds]]\nkeys = \"Ctrl+Alt+l\"\naction = \"launcher\"\n";
        assert_eq!(
            ready_keys(text),
            ReadyKeys {
                launcher: Some("Ctrl+Alt+L".into()),
                clipboard: None,
                overlay: false,
            }
        );
    }

    #[test]
    fn a_write_takes_only_the_touched_picks() {
        let file = "[appearance]\ninterface = \"glass\"\n";
        let touched = Touched {
            text_size: true,
            ..Touched::default()
        };
        let p = touched.over(read(file), &picks(Interface::Classic, false, 150));
        assert_eq!(p, picks(Interface::Glass, false, 150), "Glass stays");
    }

    #[test]
    fn a_pick_that_leaves_the_text_size_keeps_one_off_the_steps() {
        let file = "[accessibility]\ntext_size = 110\n";
        assert_eq!(read(file).text_size, 110);
        let touched = Touched {
            interface: true,
            ..Touched::default()
        };
        let p = touched.over(read(file), &picks(Interface::Glass, false, 100));
        let out = written(file, p);
        assert_eq!(read(&out), picks(Interface::Glass, false, 110), "{out}");
        assert!(out.contains("text_size = 110"), "{out}");
    }

    #[test]
    fn an_empty_file_reads_as_classic_light_at_100() {
        assert_eq!(read(""), picks(Interface::Classic, false, 100));
    }

    #[test]
    fn unmoved_picks_write_nothing() {
        let text = "[appearance]\ninterface = \"glass\"\n\n[glass]\nmode = \"night\"\n";
        assert_eq!(written(text, read(text)), text, "night stays night");
    }

    #[test]
    fn each_pick_writes_its_key() {
        let glass = written("", picks(Interface::Glass, true, 150));
        assert_eq!(read(&glass), picks(Interface::Glass, true, 150), "{glass}");
        assert!(glass.contains("interface = \"glass\""), "{glass}");
        assert!(glass.contains("mode = \"dark\""), "{glass}");
        assert!(glass.contains("text_size = 150"), "{glass}");

        let classic = written("", picks(Interface::Classic, true, 100));
        assert_eq!(classic, "[appearance]\nmode = \"dark\"\n");
        assert_eq!(read(&classic), picks(Interface::Classic, true, 100));
        let light = written(&classic, picks(Interface::Classic, false, 100));
        assert_eq!(light, "", "Light is the default mode");
        let scheme = "[appearance]\ncolor_scheme = \"Nord\"\n";
        assert!(read(scheme).dark, "a dark Classic scheme reads as dark");
        assert_eq!(
            written(scheme, picks(Interface::Classic, false, 100)),
            "",
            "Light drops it"
        );
    }

    #[test]
    fn dark_stays_across_a_new_interface() {
        let dark = picks(Interface::Classic, true, 100);
        let classic = written("", dark);
        let blue_picks = picks(Interface::Blue, true, 100);
        let touched = Touched::default().and_moved(&dark, &blue_picks);
        let blue = written(&classic, touched.over(read(&classic), &blue_picks));
        assert_eq!(read(&blue), blue_picks, "{blue}");
    }

    #[test]
    fn a_new_interface_drops_the_old_ones_scheme() {
        let text = "[appearance]\ncolor_scheme = \"Brick\"\n";
        let blue = written(text, picks(Interface::Blue, false, 100));
        assert!(!blue.contains("Brick"), "{blue}");
        assert_eq!(read(&blue), picks(Interface::Blue, false, 100));
    }

    #[test]
    fn the_sample_shows_the_picks() {
        assert!(
            sample("", &picks(Interface::Glass, false, 100))
                .glass()
                .is_some()
        );
        assert!(
            sample("", &picks(Interface::Classic, false, 100))
                .glass()
                .is_none()
        );
        let dark = sample("", &picks(Interface::Classic, true, 100));
        assert!(dark.colors.is_dark(), "Classic's dark scheme is dark");
    }

    #[test]
    fn a_first_login_takes_login_tomls_interface_only_while_none_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let login = dir.path().join("login.toml");
        assert_eq!(login_interface_in(&login), None, "no login.toml");
        std::fs::write(&login, "[login]\ninterface = \"glass\"\n").unwrap();
        assert_eq!(login_interface_in(&login), Some(Interface::Glass));

        let config = dir.path().join("config.toml");
        let text = adopt_interface(&config, Interface::Glass).expect("a new file takes it");
        assert_eq!(read(&text).interface, Interface::Glass);
        assert_eq!(std::fs::read_to_string(&config).unwrap(), text);

        std::fs::write(&config, "[appearance]\ninterface = \"blue\"\n").unwrap();
        assert_eq!(adopt_interface(&config, Interface::Glass), None);
        assert_eq!(
            std::fs::read_to_string(&config).unwrap(),
            "[appearance]\ninterface = \"blue\"\n",
            "a named interface stays"
        );

        let fresh = dir.path().join("fresh.toml");
        assert_eq!(adopt_interface(&fresh, Interface::Classic), None);
        assert!(!fresh.exists(), "Classic, the default, writes nothing");
    }

    #[test]
    fn a_first_login_prefers_the_login_screens_interface_to_login_tomls() {
        let dir = tempfile::tempdir().unwrap();
        let login = dir.path().join("login.toml");
        std::fs::write(&login, "[login]\ninterface = \"glass\"\n").unwrap();
        assert_eq!(worn_else_login(Some("blue"), &login), Some(Interface::Blue));
        assert_eq!(
            worn_else_login(Some("purple"), &login),
            Some(Interface::Glass)
        );
        assert_eq!(worn_else_login(None, &login), Some(Interface::Glass));
        let none = dir.path().join("none.toml");
        assert_eq!(
            worn_else_login(Some("classic"), &none),
            Some(Interface::Classic)
        );
        assert_eq!(worn_else_login(None, &none), None);
    }
}
