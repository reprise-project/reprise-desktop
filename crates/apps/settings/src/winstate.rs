//! What the settings window keeps between runs in `$XDG_STATE_HOME/reprise/settings.toml`: its
//! client size with the text size it was left at, the page it was left on, the slideshow folder
//! last picked and the Color dialog's custom colours.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use reprisekit::controls::colordlg::{self, CUSTOM};
use reprisekit::theme::Color;
use toml_edit::{Array, DocumentMut, value};

/// The client size the sheet opens at before it was ever resized.
pub const DEFAULT: (i32, i32) = (760, 680);

pub fn path() -> PathBuf {
    reprisexdg::state_home()
        .unwrap_or_default()
        .join("reprise")
        .join("settings.toml")
}

/// A window size the state file keeps and the text size it was left at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kept {
    pub size: (i32, i32),
    pub text_size: Option<u32>,
}

impl Kept {
    /// The size the window opens at `text_size`, no smaller than `min`. A size left at a larger
    /// text size shrinks by the ratio of the two, down to no less than [`DEFAULT`].
    pub fn at(self, text_size: u32, min: (i32, i32)) -> (i32, i32) {
        let size = match self.text_size.filter(|&pct| pct > text_size) {
            Some(pct) => {
                let shrink = |v: i32, natural: i32| {
                    let k = (i64::from(v) * i64::from(text_size) / i64::from(pct)) as i32;
                    v.min(k.max(natural))
                };
                (
                    shrink(self.size.0, DEFAULT.0),
                    shrink(self.size.1, DEFAULT.1),
                )
            }
            None => self.size,
        };
        (size.0.max(min.0), size.1.max(min.1))
    }
}

/// What the file keeps, read at once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub page: Option<repriseconf::pages::Page>,
    pub kept: Kept,
    pub slideshow: String,
    pub custom_colors: [Color; CUSTOM],
}

impl Default for Saved {
    /// What a missing file keeps.
    fn default() -> Saved {
        Saved::of(None)
    }
}

impl Saved {
    fn of(doc: Option<&DocumentMut>) -> Saved {
        Saved {
            page: page_in(doc),
            kept: kept_in(doc),
            slideshow: slideshow_in(doc),
            custom_colors: custom_colors_in(doc),
        }
    }
}

/// What the file at `path` keeps.
pub fn read_all(path: &Path) -> Saved {
    Saved::of(read(path).as_ref())
}

/// The window size the file at `path` keeps; [`DEFAULT`] when there is none.
#[cfg(test)]
pub fn kept(path: &Path) -> Kept {
    kept_in(read(path).as_ref())
}

fn kept_in(doc: Option<&DocumentMut>) -> Kept {
    let size = doc
        .and_then(|doc| {
            let a = doc.get("window")?.as_array()?;
            let side = |i: usize| i32::try_from(a.get(i)?.as_integer()?).ok();
            Some((side(0)?, side(1)?))
        })
        .unwrap_or(DEFAULT);
    let text_size = doc.and_then(|doc| u32::try_from(doc.get("text_size")?.as_integer()?).ok());
    Kept { size, text_size }
}

/// The window size the file at `path` keeps, opened at `text_size` ([`Kept::at`]).
#[cfg(test)]
pub fn load(path: &Path, min: (i32, i32), text_size: u32) -> (i32, i32) {
    kept(path).at(text_size, min)
}

/// Keys to set in the file, written together by [`write`]; a key set twice keeps its last value.
#[derive(Clone, Debug, Default)]
pub struct Edits(BTreeMap<&'static str, toml_edit::Item>);

impl Edits {
    /// `size`, left at `text_size` percent, as the window size.
    pub fn window(&mut self, size: (i32, i32), text_size: u32) {
        let mut a = Array::new();
        a.push(i64::from(size.0));
        a.push(i64::from(size.1));
        self.0.insert("window", value(a));
        self.0.insert("text_size", value(i64::from(text_size)));
    }

    pub fn page(&mut self, page: repriseconf::pages::Page) {
        self.0.insert("page", value(page.slug()));
    }

    pub fn slideshow(&mut self, folder: &str) {
        self.0.insert("slideshow", value(folder));
    }

    pub fn custom_colors(&mut self, colors: &[Color; CUSTOM]) {
        let a: Array = colors.iter().map(|&c| colordlg::hex(c)).collect();
        self.0.insert("custom_colors", value(a));
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The keys set, for a log.
    pub fn keys(&self) -> String {
        self.0.keys().copied().collect::<Vec<_>>().join(", ")
    }
}

/// Write `size`, left at `text_size` percent, as the window size into the file at `path`.
#[cfg(test)]
pub fn save(path: &Path, size: (i32, i32), text_size: u32) {
    let mut e = Edits::default();
    e.window(size, text_size);
    write(path, &e).expect("write the state file");
}

/// The page the file at `path` keeps, by its slug; None for none or one no longer known.
#[cfg(test)]
pub fn page(path: &Path) -> Option<repriseconf::pages::Page> {
    page_in(read(path).as_ref())
}

fn page_in(doc: Option<&DocumentMut>) -> Option<repriseconf::pages::Page> {
    repriseconf::pages::Page::named(doc?.get("page")?.as_str()?)
}

#[cfg(test)]
pub fn save_page(path: &Path, page: repriseconf::pages::Page) {
    let mut e = Edits::default();
    e.page(page);
    write(path, &e).expect("write the state file");
}

/// The slideshow folder kept at `path`, as the config spells it; empty for none.
#[cfg(test)]
pub fn slideshow(path: &Path) -> String {
    slideshow_in(read(path).as_ref())
}

fn slideshow_in(doc: Option<&DocumentMut>) -> String {
    doc.and_then(|doc| Some(doc.get("slideshow")?.as_str()?.to_string()))
        .unwrap_or_default()
}

#[cfg(test)]
pub fn save_slideshow(path: &Path, folder: &str) -> std::io::Result<()> {
    let mut e = Edits::default();
    e.slideshow(folder);
    write(path, &e)
}

fn read(path: &Path) -> Option<DocumentMut> {
    std::fs::read_to_string(path).ok()?.parse().ok()
}

/// The custom colours kept at `path` as `custom_colors = ["#rrggbb", ...]`: white where it keeps
/// none or one does not read.
#[cfg(test)]
pub fn custom_colors(path: &Path) -> [Color; CUSTOM] {
    custom_colors_in(read(path).as_ref())
}

fn custom_colors_in(doc: Option<&DocumentMut>) -> [Color; CUSTOM] {
    let mut out = [Color::rgb(0xFF, 0xFF, 0xFF); CUSTOM];
    let kept = doc.and_then(|d| d.get("custom_colors")?.as_array().cloned());
    for (slot, v) in out.iter_mut().zip(kept.iter().flatten()) {
        if let Some(c) = v.as_str().and_then(Color::parse) {
            *slot = c;
        }
    }
    out
}

#[cfg(test)]
pub fn save_custom_colors(path: &Path, colors: &[Color; CUSTOM]) {
    let mut e = Edits::default();
    e.custom_colors(colors);
    write(path, &e).expect("write the state file");
}

/// Write `edits` into the file at `path`, keeping whatever else it holds. A file that is there
/// but does not read is left as it is.
pub fn write(path: &Path, edits: &Edits) -> std::io::Result<()> {
    let mut doc = match std::fs::read_to_string(path) {
        Ok(text) => text.parse().unwrap_or_default(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => DocumentMut::new(),
        Err(e) => return Err(e),
    };
    for (key, item) in &edits.0 {
        doc[*key] = item.clone();
    }
    repriseconf::write_atomic(path, &doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_size_round_trips_and_a_bad_file_gives_the_default() {
        let dir = std::env::temp_dir().join(format!("reprise-winstate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("reprise").join("settings.toml");
        let min = (544, 528);
        assert_eq!(load(&path, min, 100), DEFAULT, "no file yet");
        save(&path, (900, 700), 100);
        assert_eq!(load(&path, min, 100), (900, 700));
        save(&path, (100, 100), 100);
        assert_eq!(load(&path, min, 100), min, "never under the smallest");
        std::fs::write(&path, "window = \"big\"\n").unwrap();
        assert_eq!(load(&path, min, 100), DEFAULT);
        let mut colors = [Color::rgb(0xFF, 0xFF, 0xFF); CUSTOM];
        colors[2] = Color::rgb(0x12, 0x34, 0x56);
        save_custom_colors(&path, &colors);
        save(&path, (900, 700), 100);
        assert_eq!(custom_colors(&path), colors, "kept beside the window size");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_slideshow_folder_round_trips_beside_the_window_size() {
        let dir =
            std::env::temp_dir().join(format!("reprise-winstate-slides-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings.toml");
        assert_eq!(slideshow(&path), "", "no file yet");
        save(&path, (900, 700), 100);
        save_slideshow(&path, "~/Pictures/Trips").expect("write");
        assert_eq!(slideshow(&path), "~/Pictures/Trips");
        assert_eq!(load(&path, (544, 528), 100), (900, 700), "the size stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_page_round_trips_by_its_slug_beside_the_window_size() {
        use repriseconf::pages::Page;
        let dir =
            std::env::temp_dir().join(format!("reprise-winstate-page-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings.toml");
        assert_eq!(page(&path), None, "no file yet");
        save(&path, (900, 700), 100);
        save_page(&path, Page::TextKeys);
        assert_eq!(page(&path), Some(Page::TextKeys));
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("page = \"text-and-keys\"")
        );
        assert_eq!(load(&path, (544, 528), 100), (900, 700), "the size stays");
        std::fs::write(&path, "page = \"gone\"\n").unwrap();
        assert_eq!(page(&path), None, "a page no longer known");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_size_left_at_a_larger_text_size_shrinks_back() {
        let dir =
            std::env::temp_dir().join(format!("reprise-winstate-text-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings.toml");
        let min = (544, 528);
        save(&path, (1088, 1056), 200);
        assert_eq!(
            load(&path, min, 100),
            DEFAULT,
            "200% to 100%: the opening size"
        );
        assert_eq!(
            load(&path, (816, 792), 150),
            (816, 792),
            "150%: its smallest"
        );
        assert_eq!(
            load(&path, (1088, 1056), 200),
            (1088, 1056),
            "the same size"
        );
        save(&path, (1800, 1000), 200);
        assert_eq!(
            load(&path, min, 100),
            (900, 680),
            "halved, no less than the opening size"
        );
        save(&path, (900, 700), 100);
        assert_eq!(
            load(&path, (1088, 1056), 200),
            (1088, 1056),
            "a smaller one grows to the smallest"
        );
        std::fs::write(&path, "window = [1000, 900]\n").unwrap();
        assert_eq!(
            load(&path, min, 100),
            (1000, 900),
            "no text size kept: as it is"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_state_file_that_does_not_read_is_left_as_it_is() {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("reprise-winstate-eacces-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        std::fs::write(&path, "page = \"display\"\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads any file, so there is nothing to check.
        let unreadable = std::fs::read(&path).is_err();
        let written = save_slideshow(&path, "/tmp/pictures");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        if unreadable {
            assert!(written.is_err(), "the write says it did not happen");
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                "page = \"display\"\n"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
