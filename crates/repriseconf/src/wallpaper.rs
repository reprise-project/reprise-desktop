//! Set as Desktop Background, as Image Viewer, Paint and Explorer's item menu run it.

use crate::{Key, key};
use reprisefs::deadline::Gate;
use reprisekit::tr;
use std::path::Path;

const IMAGE: Key = key("wallpaper", "image");
const SLIDESHOW: Key = key("wallpaper", "slideshow");

/// Points `[wallpaper] image` in the config at `config` at `picture`, ending a slideshow that
/// would show in its place; a copy out of a compressed folder is kept elsewhere first
/// ([`reprisefs::archivecopy::lasting_background`]). The config is written only once `gate`
/// passes [`Gate::change`]; an action that gave up during the copy leaves it alone. The compositor
/// picks the change up from the file. The error is the reason, worded for a box.
pub fn set_background(config: &Path, picture: &Path, gate: &Gate) -> Result<(), String> {
    let kept = reprisefs::archivecopy::lasting_background(picture).map_err(|e| e.to_string())?;
    let image = kept
        .to_str()
        .ok_or_else(|| tr!("background-path-not-utf8"))?;
    if !gate.change(config) {
        return Ok(());
    }
    crate::edit(config, |text| {
        let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
        crate::set(&mut doc, &IMAGE, toml_edit::Value::from(image)).map_err(|e| e.to_string())?;
        crate::remove(&mut doc, &SLIDESHOW);
        Ok::<_, String>(doc.to_string())
    })
    .map_err(|e| e.to_string())?
    .map(drop)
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
    fn an_action_given_up_before_the_write_leaves_the_config_alone() {
        let dir = std::env::temp_dir().join(format!("repriseconf-given-up-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("config.toml");
        std::fs::write(&config, "[wallpaper]\nimage = \"/old.png\"\n").unwrap();
        let gate = Gate::default();
        assert_eq!(gate.give_up(), Some(false));
        set_background(&config, Path::new("/home/u/Pictures/cat.png"), &gate).unwrap();
        let text = std::fs::read_to_string(&config).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(text, "[wallpaper]\nimage = \"/old.png\"\n");
    }
}
