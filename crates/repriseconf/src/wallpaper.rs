//! Set as Desktop Background, as Image Viewer, Paint and Explorer's item menu run it.

use crate::displays::Plug;
use crate::outputs::{OUTPUTS, bare, check_outputs, counts, entries, entries_mut, entry_mut};
use crate::startmenu::remove_entries;
use crate::{Key, key};
use reprisefs::deadline::Gate;
use reprisekit::tr;
use reprisekit::wallpaper::Position;
use std::path::Path;
use toml_edit::{DocumentMut, Item, TableLike, value};

pub const IMAGE: Key = key("wallpaper", "image");
const SLIDESHOW: Key = key("wallpaper", "slideshow");
const POSITION: Key = key("wallpaper", "position");

/// What the person looks at. A picture set for the desktop shows there, so the one screen and the
/// virtual desktop named here give up pictures of their own.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    pub screens: Vec<Plug>,
    /// From 0; None when the compositor did not say.
    pub desktop: Option<usize>,
}

impl Seen {
    /// By the answer of `reprisebus::tray::desktop_shown`.
    pub fn told<E: std::fmt::Display>(answer: Result<(Vec<Plug>, u32), E>) -> Seen {
        match answer {
            Ok((screens, desktop)) => Seen { screens, desktop: Some(desktop as usize) },
            Err(e) => {
                log::warn!("set as the background: the desktop shown: {e}");
                Seen::default()
            }
        }
    }
}

/// The screens [`set_background`] gives the picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Screens {
    /// `[wallpaper] image`: a screen with a picture of its own keeps it, unless all have one.
    Desktop,
    /// `[wallpaper] image`, each output named here (the connected ones) giving up a picture of
    /// its own; a monitor not connected keeps its own.
    All(Vec<String>),
    /// Only the output with this connector name, as its `[[outputs]] wallpaper`.
    One(String),
}

/// Points `[wallpaper] image` in `config` at `picture`, ending a slideshow, or for [`Screens::One`]
/// that output's own picture. A copy out of a compressed folder is kept elsewhere first
/// ([`reprisefs::archivecopy::lasting_background`]). Written only once `gate` passes
/// [`Gate::change`]. The error is the reason, worded for a box.
pub fn set_background(
    config: &Path,
    picture: &Path,
    on: &Screens,
    seen: &Seen,
    gate: &Gate,
) -> Result<(), String> {
    change(config, picture, gate, |doc, image| point(doc, image, on, seen))
}

/// [`set_background`] with the picture at its own size in the middle of the screen, which
/// `[wallpaper] position` says from then on, for every other background too.
pub fn center_background(
    config: &Path,
    picture: &Path,
    on: &Screens,
    seen: &Seen,
    gate: &Gate,
) -> Result<(), String> {
    change(config, picture, gate, |doc, image| {
        point(doc, image, on, seen)?;
        crate::set(doc, &POSITION, "center".into())
    })
}

/// How many times its size a picture must grow to cover the screen before its pixels show as
/// blocks.
const ENLARGED: i64 = 2;

/// Whether [`set_background`] would enlarge a picture of `size` to [`ENLARGED`] times or more to
/// cover `screen`, so that [`small_text`] is asked first.
pub fn enlarges(config: &Path, size: (u32, u32), screen: (i32, i32)) -> bool {
    let grows = |side: u32, screen: i32| i64::from(screen) >= ENLARGED * i64::from(side);
    (grows(size.0, screen.0) || grows(size.1, screen.1)) && fills(config)
}

/// The question about a picture that [`enlarges`].
pub fn small_text() -> String {
    tr!("background-small")
}

/// Its buttons: [`center_background`], the default, then [`set_background`], then Cancel.
pub fn small_buttons() -> [String; 3] {
    [tr!("background-center"), tr!("background-fill"), reprisekit::kit_tr!("cancel")]
}

/// `[wallpaper] position` is fill or span, or not set.
fn fills(config: &Path) -> bool {
    let text = std::fs::read_to_string(config).unwrap_or_default();
    let doc: DocumentMut = text.parse().unwrap_or_default();
    let position = crate::get(&doc, &POSITION).and_then(Item::as_str);
    matches!(
        position.and_then(Position::parse).unwrap_or_default(),
        Position::Fill | Position::Span
    )
}

fn change(
    config: &Path,
    picture: &Path,
    gate: &Gate,
    edit: impl FnOnce(&mut DocumentMut, &str) -> Result<(), String>,
) -> Result<(), String> {
    let kept = reprisefs::archivecopy::lasting_background(picture)
        .map_err(|e| reprisekit::ioerr::why(&e))?;
    let image = kept.to_str().ok_or_else(|| tr!("background-path-not-utf8"))?;
    if !gate.change(config) {
        return Ok(());
    }
    let mut same = false;
    crate::edit_config(config, |text| {
        let new = crate::change(text, |doc| edit(doc, image))?;
        same = new == text;
        Ok(new)
    })?;
    if same {
        // Counts as a save for the desktop, which then reads the picture: it may be another by now.
        std::fs::File::options()
            .append(true)
            .open(config)
            .map_err(|e| reprisekit::ioerr::why(&e))?;
    }
    Ok(())
}

/// [`set_background`] in a config already read, with `image` as it is.
pub fn point(doc: &mut DocumentMut, image: &str, on: &Screens, seen: &Seen) -> Result<(), String> {
    let of = |name: &String| {
        let id = seen.screens.iter().find(|(_, c)| c == name).map_or(name, |(id, _)| id);
        (id.clone(), name.clone())
    };
    let own = |(id, connector): &Plug| {
        entries(doc).iter().any(|t| counts(*t, connector, id) && t.contains_key("wallpaper"))
    };
    let taken = match on {
        Screens::One(name) => {
            check_outputs(doc)?;
            entry_mut(doc, name, &of(name).0).insert("wallpaper", value(image));
            return Ok(());
        }
        Screens::All(names) => names.iter().map(of).collect(),
        Screens::Desktop if seen.screens.iter().all(own) => seen.screens.clone(),
        Screens::Desktop => Vec::new(),
    };
    crate::set(doc, &IMAGE, toml_edit::Value::from(image))?;
    crate::remove(doc, &SLIDESHOW);
    let desktops = (doc.get_mut("wallpaper")).and_then(|w| w.get_mut("desktops"));
    if let Some(n) = seen.desktop
        && let Some(own) = desktops.and_then(Item::as_array_mut).and_then(|d| d.get_mut(n))
    {
        *own = "".into();
    }
    if !taken.is_empty() {
        check_outputs(doc)?;
        let own = |t: &dyn TableLike| {
            taken.iter().any(|(id, c)| counts(t, c, id)) && t.contains_key("wallpaper")
        };
        remove_entries(doc, &OUTPUTS, |t| own(t) && bare(t, &["wallpaper"]));
        for t in entries_mut(doc).into_iter().filter(|t| own(&**t)) {
            t.remove("wallpaper");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_background_points_the_config_at_the_picture_and_ends_a_slideshow() {
        let dir =
            std::env::temp_dir().join(format!("repriseconf-wallpaper-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("config.toml");
        let before = "[wallpaper]\nslideshow = \"/home/u/Pictures\"\nposition = \"center\"\n";
        std::fs::write(&config, before).unwrap();
        set_background(
            &config,
            Path::new("/home/u/Pictures/cat.png"),
            &Screens::Desktop,
            &Seen::default(),
            &Gate::default(),
        )
        .unwrap();
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(text.contains("image = \"/home/u/Pictures/cat.png\""), "{text}");
        assert!(!text.contains("slideshow"), "{text}");
        assert!(text.contains("position = \"center\""), "{text}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_centered_background_keeps_its_own_size_and_the_next_one_does_too() {
        let dir = std::env::temp_dir().join(format!("repriseconf-centered-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("config.toml");
        assert!(fills(&config), "no config yet");
        std::fs::write(&config, "[wallpaper]\nposition = \"fit\"\n").unwrap();
        assert!(!fills(&config));
        for covers in ["fill", "span"] {
            std::fs::write(&config, format!("[wallpaper]\nposition = \"{covers}\"\n")).unwrap();
            assert!(fills(&config), "{covers}");
        }
        let picture = Path::new("/home/u/Pictures/small.png");
        let (on, seen, gate) = (Screens::Desktop, Seen::default(), Gate::default());
        center_background(&config, picture, &on, &seen, &gate).unwrap();
        let text = std::fs::read_to_string(&config).unwrap();
        let fills = fills(&config);
        std::fs::remove_dir_all(&dir).ok();
        assert!(text.contains("image = \"/home/u/Pictures/small.png\""), "{text}");
        assert!(text.contains("position = \"center\"") && !fills, "{text}");
    }

    #[test]
    fn an_action_given_up_before_the_write_leaves_the_config_alone() {
        let dir = std::env::temp_dir().join(format!("repriseconf-given-up-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("config.toml");
        std::fs::write(&config, "[wallpaper]\nimage = \"/old.png\"\n").unwrap();
        let gate = Gate::default();
        assert_eq!(gate.give_up(), Some(false));
        let picture = Path::new("/home/u/Pictures/cat.png");
        set_background(&config, picture, &Screens::Desktop, &Seen::default(), &gate).unwrap();
        let text = std::fs::read_to_string(&config).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(text, "[wallpaper]\nimage = \"/old.png\"\n");
    }

    fn pointed(text: &str, on: &Screens) -> String {
        crate::change(text, |doc| point(doc, "/p/cat.png", on, &Seen::default())).unwrap()
    }

    #[test]
    fn the_picture_shows_on_the_virtual_desktop_and_the_one_screen_looked_at() {
        let before = "[wallpaper]\ndesktops = [\"/1.png\", \"/2.png\"]\n\n\
                      [[outputs]]\nname = \"eDP-1\"\nwallpaper = \"none\"\n\n\
                      [[outputs]]\nname = \"DP-1\"\nwallpaper = \"/tv.png\"\n";
        let after = |screens: &[&str], desktop| {
            let mut doc: DocumentMut = before.parse().unwrap();
            let screens = screens.iter().map(|s| (s.to_string(), s.to_string())).collect();
            point(&mut doc, "/p/cat.png", &Screens::Desktop, &Seen { screens, desktop }).unwrap();
            crate::config::Config::parse(&doc.to_string()).unwrap().wallpaper
        };
        let cat = Some(Path::new("/p/cat.png"));
        let alone = after(&["eDP-1"], Some(1));
        assert_eq!((alone.for_desktop(0), alone.for_desktop(1)), (Some(Path::new("/1.png")), cat));
        assert_eq!(alone.own_pictures().map(|o| &o.name).collect::<Vec<_>>(), ["DP-1"]);
        let both = after(&["eDP-1", "DP-1"], Some(5));
        assert_eq!(both.for_desktop(1), Some(Path::new("/2.png")));
        assert_eq!(both.own_pictures().count(), 0, "no other screen would show it");
        let third = after(&["eDP-1", "DP-1", "HDMI-A-1"], Some(5));
        assert_eq!(third.own_pictures().count(), 2, "each keeps its own");
    }

    #[test]
    fn one_screen_takes_the_picture_as_its_own_and_the_desktop_keeps_its_image() {
        let before =
            "[wallpaper]\nimage = \"/old.png\"\n\n[[outputs]]\nname = \"DP-1\"\nscale = 2\n";
        let text = pointed(before, &Screens::One("Virtual-2".into()));
        let cfg = crate::config::Config::parse(&text).unwrap();
        assert_eq!(cfg.wallpaper.image.as_deref(), Some(Path::new("/old.png")));
        let own: Vec<_> =
            (cfg.wallpaper.outputs.iter()).map(|o| (o.name.as_str(), o.image.as_deref())).collect();
        assert_eq!(own, [("Virtual-2", Some(Path::new("/p/cat.png")))]);
        assert!(text.contains("name = \"DP-1\"\nscale = 2\n"), "{text}");
    }

    #[test]
    fn a_picture_goes_into_the_entry_of_the_monitor_that_is_connected() {
        let before =
            "[[outputs]]\nname = \"DP-1\"\nmonitor = \"Dell||\"\nwallpaper = \"/dell.png\"\n";
        let seen = |id: &str| Seen { screens: vec![(id.into(), "DP-1".into())], desktop: None };
        let after = |on: &Screens, id: &str| {
            crate::change(before, |doc| point(doc, "/p/cat.png", on, &seen(id))).unwrap()
        };
        let one = Screens::One("DP-1".into());
        assert_eq!(after(&one, "Dell||"), before.replace("/dell.png", "/p/cat.png"));
        assert_eq!(
            after(&one, "LG||"),
            format!(
                "{before}\n[[outputs]]\nname = \"DP-1\"\nmonitor = \"LG||\"\nwallpaper = \"/p/cat.png\"\n"
            )
        );
        let any = "[[outputs]]\nname = \"DP-1\"\nscale = 2\n";
        assert_eq!(
            crate::change(any, |doc| point(doc, "/p/cat.png", &one, &seen("LG||"))).unwrap(),
            format!("{any}monitor = \"LG||\"\nwallpaper = \"/p/cat.png\"\n"),
            "the next monitor on the connector shows its own"
        );
        for on in [Screens::Desktop, Screens::All(vec!["DP-1".into()])] {
            let shared = "[wallpaper]\nimage = \"/p/cat.png\"\n";
            assert_eq!(after(&on, "Dell||"), shared);
            assert!(after(&on, "LG||").contains(before), "a monitor not there keeps its own");
        }
    }

    #[test]
    fn all_screens_give_up_their_own_pictures_and_keep_their_other_keys() {
        let before = "[wallpaper]\nimage = \"/old.png\"\n\n[[outputs]]\nname = \"DP-1\"\nscale = 2\nwallpaper = \"/a.png\"\n\n[[outputs]]\nname = \"Virtual-2\"\nwallpaper = \"/b.png\"\n";
        let both = Screens::All(vec!["DP-1".into(), "Virtual-2".into()]);
        let text = pointed(before, &both);
        assert_eq!(
            text,
            "[wallpaper]\nimage = \"/p/cat.png\"\n\n[[outputs]]\nname = \"DP-1\"\nscale = 2\n"
        );
        let desktop = pointed(before, &Screens::Desktop);
        assert!(desktop.contains("wallpaper = \"/a.png\"") && desktop.contains("/b.png"));
    }

    #[test]
    fn all_screens_leave_a_monitor_not_connected_and_entries_they_did_not_empty() {
        let before = "[wallpaper]\nimage = \"/old.png\"\n\n# the dock\n[[outputs]]\nname = \"DP-2\"\n\n[[outputs]]\nname = \"HDMI-A-1\"\nwallpaper = \"/tv.png\"\n\n[[outputs]]\nname = \"Virtual-2\"\nwallpaper = \"/b.png\"\n";
        let connected = Screens::All(vec!["DP-2".into(), "Virtual-2".into()]);
        let text = pointed(before, &connected);
        assert_eq!(
            text,
            "[wallpaper]\nimage = \"/p/cat.png\"\n\n# the dock\n[[outputs]]\nname = \"DP-2\"\n\n[[outputs]]\nname = \"HDMI-A-1\"\nwallpaper = \"/tv.png\"\n"
        );
    }

    #[test]
    fn a_screens_entry_that_goes_leaves_every_comment_in_the_file() {
        let all = |names: &[&str]| Screens::All(names.iter().map(|n| n.to_string()).collect());
        let text =
            "[wallpaper]\nimage = \"/p/cat.png\"\n\n# [[outputs]]\n# scale = 1.5\n\n# the end\n";
        let one = pointed(text, &Screens::One("DP-1".into()));
        assert!(one.contains("# the end\n\n[[outputs]]\nname = \"DP-1\"\n"), "{one}");
        assert_eq!(pointed(&one, &all(&["DP-1"])), text);
        let entry = |name: &str| {
            format!(
                "\n# above {name}\n[[outputs]]\n# in {name}\nname = \"{name}\"\n# its own\nwallpaper = \"/a.png\"\n"
            )
        };
        let text = format!(
            "[wallpaper]\nimage = \"/p/cat.png\"\n{}{}\n[idle]\nlock_after = 60\n",
            entry("DP-1"),
            entry("DP-2")
        );
        let none = text.replace("wallpaper = \"/a.png\"\n", "");
        assert_eq!(pointed(&text, &all(&["DP-1", "DP-2"])), none);
    }

    #[test]
    fn all_screens_drop_only_the_emptied_entry_of_two_with_one_name() {
        let before = "[wallpaper]\nimage = \"/old.png\"\n\n[[outputs]]\nname = \"DP-1\"\nwallpaper = \"/a.png\"\n\n[[outputs]]\nname = \"DP-1\"\nscale = 2\n";
        let text = pointed(before, &Screens::All(vec!["DP-1".into()]));
        assert_eq!(
            text,
            "[wallpaper]\nimage = \"/p/cat.png\"\n\n[[outputs]]\nname = \"DP-1\"\nscale = 2\n"
        );
    }
}
