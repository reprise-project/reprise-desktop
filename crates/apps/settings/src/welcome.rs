//! What Welcome shares with the sheet: its picks read from and written into `config.toml` through
//! the sheet's model, the Appearance page's sample of them and the Background page's list and
//! monitor.

use crate::appearancepage;
use crate::backgroundpage::{self, Row, Target};
use crate::model::{self, Settings};
use reprisefs::apps::AppEntry;
use reprisekit::controls::form::Screen;
use reprisekit::controls::listbox::ListBox;
use reprisekit::controls::welcome::{Picks, ReadyKeys};
use reprisekit::icontheme::IconCache;
use reprisekit::interface::Interface;
use reprisekit::raster::Canvas;
use reprisekit::schemes;
use reprisekit::theme::Theme;
use reprisekit::wallpapers::Builtin;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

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
        wallpaper: None,
    }
}

/// `text`'s settings, and them with each pick that differs laid over, a new interface as the
/// Interface combo moves it; a "night" or "hours" mode stays as [`set_dark`] says. A picked
/// wallpaper is every monitor's, as All Screens sets it, `screens` each connected screen.
fn with(text: &str, picks: &Picks, screens: &[String]) -> (Settings, Settings) {
    let base = model::load(text);
    let mut s = base.clone();
    let i = picks.interface;
    if appearancepage::interface(&s) != i {
        let from = std::mem::replace(&mut s.interface, i.as_str().into());
        model::switch_interface(&mut s, &from, text, &base);
    }
    set_dark(&mut s, picks.dark);
    s.text_size = picks.text_size.into();
    if let Some(w) = &picks.wallpaper {
        backgroundpage::set_for_all(&mut s, screens, w.clone());
    }
    (base, s)
}

/// `text` with `picks` written, as the pages show it.
fn shown(text: &str, picks: &Picks) -> Settings {
    with(text, picks, &[]).1
}

/// [`shown`] as screen `on` (a connector name) wears it: its own picture, else the one for all.
fn shown_on(text: &str, picks: &Picks, on: Option<&str>) -> Settings {
    let Some(name) = on else {
        return shown(text, picks);
    };
    let s = with(text, picks, &[name.to_string()]).1;
    backgroundpage::view(&s, &Target::Monitor(name.to_string())).into_owned()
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

/// The desktop with settings in this account that Import would change something in the config file
/// `config` with, the one used last first. Runs `dconf` and reads files, so off the event loop.
pub fn importable(config: &Path) -> Option<&'static str> {
    use crate::import::{Live, find, plan};
    let found = find().desktops;
    if found.is_empty() {
        return None;
    }
    let text = std::fs::read_to_string(config).unwrap_or_default();
    let sys = Live::new();
    (found.into_iter())
        .find(|(name, settings)| !plan(name, settings, &text, &sys).writes.is_empty())
        .map(|(name, _)| name)
}

/// Desktop entry `id` as the sheet's link rows find it: `None` when it is not installed or not shown.
pub fn entry(id: &str) -> Option<AppEntry> {
    crate::linkhost::find(id, &crate::linkhost::dirs())
}

/// The Appearance page's sample of `text` with `picks` written.
pub fn sample(text: &str, picks: &Picks) -> Theme {
    appearancepage::theme(&shown(text, picks))
}

/// The wallpaper `text` with `picks` written shows on screen `on`, as the config spells it: the
/// picked one, else the screen's own, else the file's, else the picked interface's own.
pub fn wallpaper(text: &str, picks: &Picks, on: Option<&str>) -> String {
    shown_on(text, picks, on).wallpaper
}

/// The Background page's rows for `text` with `picks` written: the list with the shown
/// [`wallpaper`] picked, each row's icon and the wallpaper each row picks. `paths` are the
/// pictures listed after the built-ins, and the shown one when it is a picture; `icons` the
/// "(None)" row's and a picture row's ([`row_icons`]); `thumbs` the built-ins drawn so far and
/// `pictures` the pictures' ([`picture_icon`]), which a picture row wears in place of its icon.
pub fn wallpapers(
    text: &str,
    picks: &Picks,
    on: Option<&str>,
    paths: &[PathBuf],
    icons: Option<&RowIcons>,
    thumbs: &[(Builtin, Rc<Canvas>)],
    pictures: &HashMap<PathBuf, Rc<Canvas>>,
) -> (ListBox, Vec<Option<Rc<Canvas>>>, Vec<String>) {
    let shown = wallpaper(text, picks, on);
    let mut paths = paths.to_vec();
    if let Some(p) = picture(&shown)
        && !paths.contains(&p)
    {
        paths.push(p);
    }
    let (list, mut icons, listed) =
        backgroundpage::rows(&Target::All, &paths, &shown, icons, thumbs);
    backgroundpage::put_pictures(&mut icons, &listed, &paths, pictures);
    let values = (0..list.items.len())
        .map(|i| match listed.row(i) {
            Some(Row::Builtin(b)) => b.uri(),
            Some(Row::Picture(k)) => paths[k].to_string_lossy().into_owned(),
            _ => String::new(),
        })
        .collect();
    (list, icons, values)
}

/// The pictures among `values`, the wallpapers of list rows.
pub fn pictures(values: &[String]) -> Vec<PathBuf> {
    values.iter().filter_map(|v| picture(v)).collect()
}

/// A picture's row icon from its thumbnail.
pub use backgroundpage::picture_icon;

/// The thumbnail cache settings in `text`, which the pictures' thumbnails are made through.
pub fn thumbnail_cache(text: &str) -> repriseconf::ThumbnailCache {
    model::load(text).thumbnail_setting()
}

/// The file the shown [`wallpaper`] is; None for a built-in or none.
pub fn shown_picture(text: &str, picks: &Picks, on: Option<&str>) -> Option<PathBuf> {
    picture(&wallpaper(text, picks, on))
}

/// Whether wallpapers `a` and `b`, as the config spells them, are the same: a `~/` picture is
/// the one under home.
pub fn same_wallpaper(a: &str, b: &str) -> bool {
    a == b || picture(a).is_some_and(|p| picture(b) == Some(p))
}

fn picture(wallpaper: &str) -> Option<PathBuf> {
    (backgroundpage::builtin(wallpaper).is_none())
        .then(|| crate::wallpapers::expand(wallpaper))
        .flatten()
}

pub use crate::backgroundpage::RowIcons;

/// The Background page's [`RowIcons`] from the icon theme at `px`.
pub fn row_icons(icons: &mut IconCache, px: i32) -> RowIcons {
    let none = (icons.get("process-stop", px)).or_else(|| icons.get("dialog-cancel", px));
    (
        none.map(Rc::new),
        icons.get("image-x-generic", px).map(Rc::new),
    )
}

/// The pictures the Background page lists from the Pictures folder. Reads the folders: off the
/// loop.
pub fn scan() -> Vec<PathBuf> {
    crate::wallpapers::scan(&crate::wallpapers::dirs(), &crate::wallpapers::skipped())
}

/// The [`scan`] `found` with the pictures the list `had` placed among them.
pub use crate::wallpapers::merge as merge_scan;

/// The glass colour and mode the built-ins draw in for `text` with `picks` written.
pub fn glass(text: &str, picks: &Picks) -> reprisekit::glass::Settings {
    appearancepage::glass(&shown(text, picks))
}

/// The file the Background page's monitor shows for `text` with `picks` written on screen `on`:
/// a built-in in its glass colour, a picture's path, or empty for none.
pub fn monitor_file(text: &str, picks: &Picks, on: Option<&str>) -> String {
    backgroundpage::monitor_file(&shown_on(text, picks, on), &[], None)
}

/// The monitor's screen for `text` with `picks` written, `picture` the decode of its
/// [`monitor_file`] once it lands.
pub fn screen(
    text: &str,
    picks: &Picks,
    on: Option<&str>,
    picture: Option<&backgroundpage::Picture>,
) -> Screen {
    let s = shown_on(text, picks, on);
    let want = backgroundpage::monitor_file(&s, &[], None);
    backgroundpage::screen(&s, &want, picture, None)
}

/// The built-ins the Background page lists for `text` with `picks` written, drawn as its row
/// icons `px` square at `scale`. Draws through the picture cache under home: off the loop.
pub fn thumbs(
    text: &str,
    picks: &Picks,
    on: Option<&str>,
    px: i32,
    scale: i32,
) -> Vec<(Builtin, Canvas)> {
    let glass = glass(text, picks);
    backgroundpage::listed_builtins(&wallpaper(text, picks, on))
        .into_iter()
        .map(|b| (b, backgroundpage::thumb(b, &glass, px, scale)))
        .collect()
}

/// The monitor's picture of `want`, a [`monitor_file`]: a built-in drawn, else the file
/// decoded, as the Background page shows it. Off the loop.
pub fn decode(want: &str) -> MonitorPicture {
    let (w, h) = backgroundpage::DECODE_MAX;
    let (canvas, source_w) = match backgroundpage::builtin(want) {
        Some(b) => (
            Some(backgroundpage::draw_builtin(b, &Default::default(), w, h)),
            w,
        ),
        None => match crate::wallpapers::expand(want) {
            Some(file) => {
                let d = repriseapp::decode::Decoders::default_set().decode_file(&file, (w, h));
                let source_w = d.as_ref().map_or(0, |d| d.width);
                (d.map(|d| d.canvas), source_w)
            }
            None => (None, 0),
        },
    };
    MonitorPicture {
        path: want.to_string(),
        canvas,
        source_w,
    }
}

pub use crate::backgroundpage::Picture as MonitorPicture;
/// The Background page's Browse... filter.
pub use crate::wallpapers::filter;
/// Why the Background page's Browse... does not take the file at `path`.
pub use crate::wallpapers::refusal;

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
    pub wallpaper: bool,
}

impl Touched {
    /// `self` and the picks that differ between `a` and `b`.
    pub fn and_moved(self, a: &Picks, b: &Picks) -> Touched {
        Touched {
            interface: self.interface || a.interface != b.interface,
            dark: self.dark || a.dark != b.dark,
            text_size: self.text_size || a.text_size != b.text_size,
            wallpaper: self.wallpaper || a.wallpaper != b.wallpaper,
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
        if self.wallpaper {
            p.wallpaper.clone_from(&wanted.wallpaper);
        }
        p
    }
}

/// Write the `touched` picks of `wanted` into the config file at `path` as Apply would, merged
/// into the file as it is when written (another Welcome or Settings may have written it). The
/// file's text once written. A wallpaper is written for every monitor, `screens` each connected
/// screen, by connector name.
pub fn write(
    path: &Path,
    wanted: &Picks,
    touched: Touched,
    screens: &[String],
) -> Result<String, String> {
    let written = repriseconf::edit(path, |text| {
        let (base, want) = with(text, &touched.over(read(text), wanted), screens);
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
        let (base, want) = with(text, &picks, &[]);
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
            wallpaper: None,
        }
    }

    fn written(text: &str, p: Picks) -> String {
        let (base, want) = with(text, &p, &[]);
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
        let classic = written("", dark.clone());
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
    fn a_home_picture_is_the_same_wallpaper_however_it_is_spelled() {
        let home = std::env::var("HOME").expect("HOME");
        let whole = format!("{home}/Pictures/x.jpg");
        assert!(same_wallpaper("~/Pictures/x.jpg", &whole));
        assert!(same_wallpaper("", ""));
        assert!(!same_wallpaper("~/Pictures/x.jpg", "~/Pictures/y.jpg"));
        assert!(!same_wallpaper("", &whole));
    }

    #[test]
    fn a_picked_wallpaper_is_written_and_an_unpicked_one_follows_the_interface() {
        let classic = picks(Interface::Classic, false, 100);
        let glass = picks(Interface::Glass, false, 100);
        assert_eq!(wallpaper("", &classic, None), "", "Classic has none");
        assert_ne!(wallpaper("", &glass, None), "", "Glass has its own");
        let (list, _, values) = wallpapers("", &glass, None, &[], None, &[], &HashMap::new());
        assert_eq!(values.len(), list.items.len());
        assert_eq!(values[list.selected.unwrap()], wallpaper("", &glass, None));
        let other = values[2].clone();
        let out = written(
            "",
            Picks {
                wallpaper: Some(other.clone()),
                ..classic.clone()
            },
        );
        assert_eq!(wallpaper(&out, &classic, None), other, "{out}");
        assert_eq!(
            wallpaper(&out, &glass, None),
            other,
            "a picked one stays under Glass"
        );
    }

    #[test]
    fn a_picked_wallpaper_is_every_screens_and_ends_the_slideshow() {
        let text = "[wallpaper]\nslideshow = \"/pictures\"\n\n\
            [[outputs]]\nname = \"DP-1\"\nwallpaper = \"/own.png\"\n\n\
            [[outputs]]\nname = \"HDMI-1\"\nwallpaper = \"/off.png\"\n";
        let flow = Picks {
            wallpaper: Some("reprise:flow".into()),
            ..picks(Interface::Classic, false, 100)
        };
        let none = picks(Interface::Classic, false, 100);
        assert_eq!(
            wallpaper(text, &none, Some("DP-1")),
            "/own.png",
            "DP-1 wears its own"
        );
        assert_eq!(wallpaper(text, &flow, Some("DP-1")), "reprise:flow");
        assert_ne!(
            monitor_file(text, &flow, Some("DP-1")),
            "",
            "the monitor shows the pick"
        );
        let path = std::env::temp_dir().join(format!("welcome-all-{}.toml", std::process::id()));
        std::fs::write(&path, text).unwrap();
        let touched = Touched {
            wallpaper: true,
            ..Touched::default()
        };
        let out = write(&path, &flow, touched, &["DP-1".into()]);
        let _ = std::fs::remove_file(&path);
        let s = model::load(&out.unwrap());
        assert_eq!(s.wallpaper, "reprise:flow");
        assert_eq!(s.slideshow, "", "the slideshow stops");
        let own: Vec<_> = (s.output_wallpapers.iter())
            .map(|o| (o.name.as_str(), o.wallpaper.as_str()))
            .collect();
        assert_eq!(own, [("HDMI-1", "/off.png")], "only DP-1 is connected");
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
