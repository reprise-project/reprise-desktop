//! Set as Desktop Background, as Image Viewer, Paint and Explorer's item menu run it.

use crate::outputs::{check_outputs, entry_mut, outputs_mut};
use crate::{Key, key};
use reprisefs::deadline::Gate;
use reprisekit::tr;
use reprisekit::wallpaper::Position;
use std::path::Path;
use toml_edit::{DocumentMut, Item, value};

const IMAGE: Key = key("wallpaper", "image");
const SLIDESHOW: Key = key("wallpaper", "slideshow");
const POSITION: Key = key("wallpaper", "position");

/// The screens [`set_background`] gives the picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Screens {
    /// `[wallpaper] image`: a screen with a picture of its own keeps it.
    Desktop,
    /// `[wallpaper] image`, each output named here (the connected ones) giving up a picture of
    /// its own; a monitor not connected keeps its own.
    All(Vec<String>),
    /// Only the output with this connector name, as its `[[outputs]] wallpaper`.
    One(String),
}

/// Points `[wallpaper] image` in the config at `config` at `picture`, ending a slideshow that
/// would show in its place, or for [`Screens::One`] that output's own picture; a copy out of a
/// compressed folder is kept elsewhere first ([`reprisefs::archivecopy::lasting_background`]).
/// The config is written only once `gate` passes [`Gate::change`]; an action that gave up during
/// the copy leaves it alone. The compositor picks the change up from the file. The error is the
/// reason, worded for a box.
pub fn set_background(
    config: &Path,
    picture: &Path,
    on: &Screens,
    gate: &Gate,
) -> Result<(), String> {
    change(config, picture, gate, |doc, image| point(doc, image, on))
}

/// [`set_background`] on [`Screens::Desktop`] with the picture at its own size in the middle of
/// the screen, which `[wallpaper] position` says from then on.
pub fn center_background(config: &Path, picture: &Path, gate: &Gate) -> Result<(), String> {
    change(config, picture, gate, |doc, image| {
        point(doc, image, &Screens::Desktop)?;
        crate::set(doc, &POSITION, "center".into()).map_err(|e| e.to_string())
    })
}

/// Whether the config at `config` enlarges a small background to cover the screen:
/// `[wallpaper] position` is fill or span, or not set.
pub fn fills(config: &Path) -> bool {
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
    let kept = reprisefs::archivecopy::lasting_background(picture).map_err(|e| e.to_string())?;
    let image = kept
        .to_str()
        .ok_or_else(|| tr!("background-path-not-utf8"))?;
    if !gate.change(config) {
        return Ok(());
    }
    crate::edit(config, |text| {
        let mut doc: DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
        edit(&mut doc, image)?;
        Ok::<_, String>(doc.to_string())
    })
    .map_err(|e| e.to_string())?
    .map(drop)
}

fn point(doc: &mut DocumentMut, image: &str, on: &Screens) -> Result<(), String> {
    if let Screens::One(name) = on {
        check_outputs(doc)?;
        entry_mut(doc, name)["wallpaper"] = value(image);
        return Ok(());
    }
    crate::set(doc, &IMAGE, toml_edit::Value::from(image)).map_err(|e| e.to_string())?;
    crate::remove(doc, &SLIDESHOW);
    if let Screens::All(names) = on
        && doc.get("outputs").is_some()
    {
        check_outputs(doc)?;
        let outputs = outputs_mut(doc);
        let mut emptied = Vec::new();
        for (i, t) in outputs.iter_mut().enumerate() {
            let Some(name) = t.get("name").and_then(Item::as_str) else {
                continue;
            };
            if names.iter().any(|n| n == name)
                && t.remove("wallpaper").is_some()
                && t.iter().all(|(k, _)| k == "name")
            {
                emptied.push(i);
            }
        }
        for i in emptied.into_iter().rev() {
            outputs.remove(i);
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
            &Gate::default(),
        )
        .unwrap();
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(
            text.contains("image = \"/home/u/Pictures/cat.png\""),
            "{text}"
        );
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
        center_background(&config, picture, &Gate::default()).unwrap();
        let text = std::fs::read_to_string(&config).unwrap();
        let fills = fills(&config);
        std::fs::remove_dir_all(&dir).ok();
        assert!(
            text.contains("image = \"/home/u/Pictures/small.png\""),
            "{text}"
        );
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
        set_background(
            &config,
            Path::new("/home/u/Pictures/cat.png"),
            &Screens::Desktop,
            &gate,
        )
        .unwrap();
        let text = std::fs::read_to_string(&config).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(text, "[wallpaper]\nimage = \"/old.png\"\n");
    }

    fn pointed(text: &str, on: &Screens) -> String {
        let mut doc: DocumentMut = text.parse().unwrap();
        point(&mut doc, "/p/cat.png", on).unwrap();
        doc.to_string()
    }

    #[test]
    fn one_screen_takes_the_picture_as_its_own_and_the_desktop_keeps_its_image() {
        let before =
            "[wallpaper]\nimage = \"/old.png\"\n\n[[outputs]]\nname = \"DP-1\"\nscale = 2\n";
        let text = pointed(before, &Screens::One("Virtual-2".into()));
        let cfg = crate::config::Config::parse(&text).unwrap();
        assert_eq!(cfg.wallpaper.image.as_deref(), Some(Path::new("/old.png")));
        let own: Vec<_> = (cfg.wallpaper.outputs.iter())
            .map(|o| (o.name.as_str(), o.image.as_deref()))
            .collect();
        assert_eq!(own, [("Virtual-2", Some(Path::new("/p/cat.png")))]);
        assert!(text.contains("name = \"DP-1\"\nscale = 2\n"), "{text}");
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
    fn all_screens_drop_only_the_emptied_entry_of_two_with_one_name() {
        let before = "[wallpaper]\nimage = \"/old.png\"\n\n[[outputs]]\nname = \"DP-1\"\nwallpaper = \"/a.png\"\n\n[[outputs]]\nname = \"DP-1\"\nscale = 2\n";
        let text = pointed(before, &Screens::All(vec!["DP-1".into()]));
        assert_eq!(
            text,
            "[wallpaper]\nimage = \"/p/cat.png\"\n\n[[outputs]]\nname = \"DP-1\"\nscale = 2\n"
        );
    }
}
