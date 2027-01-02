//! XCursor themes: a pointer shape's files across the search roots and the themes a theme inherits,
//! and the pictures in one file.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Each shape's names in a theme: the CSS one, then those of X11 themes, the closest first.
#[rustfmt::skip]
const NAMES: &[&[&str]] = &[
    &["default", "left_ptr", "arrow"],
    &["help", "question_arrow", "whats_this"],
    &["progress", "left_ptr_watch", "half-busy"],
    &["wait", "watch"],
    &["cell", "plus"],
    &["crosshair", "cross", "tcross"],
    &["text", "xterm", "ibeam"],
    &["pointer", "hand2", "pointing_hand", "hand1"],
    &["alias", "link"],
    &["no-drop", "circle", "crossed_circle", "forbidden"],
    &["not-allowed", "crossed_circle", "forbidden"],
    &["grab", "openhand"],
    &["grabbing", "closedhand"],
    &["move", "fleur", "size_all"],
    &["all-resize", "fleur", "all-scroll", "size_all", "move"],
    &["all-scroll", "fleur", "size_all"],
    &["col-resize", "split_h", "sb_h_double_arrow", "h_double_arrow", "size_hor"],
    &["row-resize", "split_v", "sb_v_double_arrow", "v_double_arrow", "size_ver"],
    &["ew-resize", "sb_h_double_arrow", "h_double_arrow", "size_hor"],
    &["ns-resize", "sb_v_double_arrow", "v_double_arrow", "size_ver"],
    &["nwse-resize", "bd_double_arrow", "size_fdiag"],
    &["nesw-resize", "fd_double_arrow", "size_bdiag"],
    &["e-resize", "right_side", "sb_h_double_arrow", "h_double_arrow", "size_hor"],
    &["w-resize", "left_side", "sb_h_double_arrow", "h_double_arrow", "size_hor"],
    &["n-resize", "top_side", "sb_v_double_arrow", "v_double_arrow", "size_ver"],
    &["s-resize", "bottom_side", "sb_v_double_arrow", "v_double_arrow", "size_ver"],
    &["nw-resize", "top_left_corner", "bd_double_arrow", "size_fdiag"],
    &["se-resize", "bottom_right_corner", "bd_double_arrow", "size_fdiag"],
    &["ne-resize", "top_right_corner", "fd_double_arrow", "size_bdiag"],
    &["sw-resize", "bottom_left_corner", "fd_double_arrow", "size_bdiag"],
];

/// The type of a picture in a file's table and in its own header.
const IMAGE: u32 = 0xfffd_0002;

/// How much of a pointer file is read, at most. Adwaita's busy pointer has 5 MB.
pub const MAX_FILE: u64 = 64 << 20;

/// Table entries read of one file. Adwaita's busy pointer has 360.
const MAX_ENTRIES: u32 = 4096;

const MAX_SIDE: u32 = 0x7fff;

pub struct Image<'a> {
    /// The pointer size it was drawn for: padding may make its sides larger.
    pub size: u32,
    pub width: u32,
    pub height: u32,
    pub hotspot: (u32, u32),
    /// Milliseconds until the next picture of its size.
    pub delay: u32,
    /// Little-endian premultiplied ARGB words: DRM's `Argb8888`.
    pub pixels: &'a [u8],
}

/// The pictures of one size in `file`, in the order an animated pointer shows them. `pick` gets the
/// size of each picture there. None for a broken file.
pub fn images(file: &[u8], pick: impl FnOnce(&[u32]) -> Option<u32>) -> Option<Vec<Image<'_>>> {
    let word = |at: usize| Some(u32::from_le_bytes(*file.get(at..)?.first_chunk()?));
    if !file.starts_with(b"Xcur") {
        return None;
    }
    let (table, entries) = (word(4)? as usize, word(12)?.min(MAX_ENTRIES) as usize);
    let (mut sizes, mut places) = (Vec::new(), Vec::new());
    for entry in (0..entries).map(|i| table + 12 * i) {
        if word(entry)? == IMAGE {
            sizes.push(word(entry + 4)?);
            places.push(word(entry + 8)? as usize);
        }
    }
    let size = pick(&sizes)?;
    // A table may name one picture many times: together they stay within the file's length.
    let mut left = file.len();
    let mut image = |at: usize| {
        let [width, height] = [word(at + 16)?, word(at + 20)?];
        let hotspot = (word(at + 24)?, word(at + 28)?);
        let sound = word(at + 4)? == IMAGE
            && word(at + 8)? == size
            && [width, height].iter().all(|side| (1..=MAX_SIDE).contains(side))
            && hotspot.0 <= width
            && hotspot.1 <= height;
        if !sound {
            return None;
        }
        let pixels = file.get(at + 36..)?.get(..width as usize * height as usize * 4)?;
        left = left.checked_sub(pixels.len())?;
        Some(Image { size, width, height, hotspot, delay: word(at + 32)?, pixels })
    };
    let of_size = sizes.iter().zip(places).filter(|(s, _)| **s == size);
    of_size.map(|(_, at)| image(at)).collect()
}

/// [`images`]' inverse, for tests: `images` as a pointer file.
#[doc(hidden)]
pub fn file_of(images: &[Image<'_>]) -> Vec<u8> {
    let table = 16 + 12 * images.len() as u32;
    let mut words = vec![u32::from_le_bytes(*b"Xcur"), 16, 0x1_0000, images.len() as u32];
    let mut at = table;
    for i in images {
        words.extend([IMAGE, i.size, at]);
        at += 36 + i.pixels.len() as u32;
    }
    let mut file: Vec<u8> = words.into_iter().flat_map(u32::to_le_bytes).collect();
    for i in images {
        let (x, y) = i.hotspot;
        let header = [36, IMAGE, i.size, 1, i.width, i.height, x, y, i.delay];
        file.extend(header.into_iter().flat_map(u32::to_le_bytes));
        file.extend(i.pixels);
    }
    file
}

/// Per theme in lookup order (the theme itself, then each one it inherits, depth first), the files
/// of each name, root by root.
#[derive(Default)]
pub struct Theme {
    themes: Vec<HashMap<String, Vec<PathBuf>>>,
}

impl Theme {
    /// Reads `name` from `roots`. A theme naming no `Inherits`, or found in no root (one under a
    /// home left out), inherits `default`.
    pub fn read(name: &str, roots: &[PathBuf]) -> Theme {
        let mut theme = Theme::default();
        theme.walk(name, roots, &mut HashSet::new());
        theme
    }

    fn walk(&mut self, name: &str, roots: &[PathBuf], walked: &mut HashSet<String>) {
        if !walked.insert(name.to_string()) {
            return;
        }
        let dirs: Vec<PathBuf> =
            (roots.iter().map(|r| r.join(name))).filter(|d| d.is_dir()).collect();
        if dirs.is_empty() && name != "default" {
            return self.walk("default", roots, walked);
        }
        let mut files: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for dir in &dirs {
            let Ok(entries) = std::fs::read_dir(dir.join("cursors")) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    files.entry(name).or_default().push(path);
                }
            }
        }
        self.themes.push(files);
        for dir in &dirs {
            let index = std::fs::read_to_string(dir.join("index.theme"));
            let inherits = (index.ok().as_deref())
                .and_then(inherits)
                .or_else(|| (name != "default").then(|| "default".to_string()));
            if let Some(parent) = inherits {
                self.walk(&parent, roots, walked);
            }
        }
    }

    /// `shape`'s files, the first one to draw: a theme's own under any name of [`NAMES`] go before
    /// those of a theme it inherits.
    pub fn files(&self, shape: &str) -> Vec<&Path> {
        let alone = [shape];
        let names = NAMES.iter().find(|n| n[0] == shape).map_or(&alone[..], |n| n);
        let of_theme = |t| names.iter().filter_map(move |n| HashMap::get(t, *n)).flatten();
        self.themes.iter().flat_map(of_theme).map(PathBuf::as_path).collect()
    }
}

/// The folders searched for cursor themes: `$XCURSOR_PATH` when set, else the user's icon
/// folders, the data dirs' and the X11 ones.
pub fn roots() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let home = home.as_deref().filter(|h| h.is_absolute());
    if let Some(path) = std::env::var("XCURSOR_PATH").ok().filter(|p| !p.is_empty()) {
        return (path.split(':').filter(|e| !e.is_empty()))
            .filter_map(|e| expand_home(e, home))
            .collect();
    }
    let mut roots: Vec<PathBuf> =
        reprisexdg::data_home().map(|d| d.join("icons")).into_iter().collect();
    roots.extend(home.map(|h| h.join(".icons")));
    roots.extend(reprisexdg::data_dirs().iter().map(|d| d.join("icons")));
    roots.push("/usr/share/pixmaps".into());
    roots.extend(home.map(|h| h.join(".cursors")));
    roots.push("/usr/share/cursors/xorg-x11".into());
    roots
}

fn expand_home(entry: &str, home: Option<&Path>) -> Option<PathBuf> {
    match entry.strip_prefix('~') {
        Some(rest) => Some(home?.join(rest.trim_start_matches('/'))),
        None => Some(entry.into()),
    }
}

fn inherits(index: &str) -> Option<String> {
    let sep = |c: char| c.is_whitespace() || c == ';' || c == ',';
    index
        .lines()
        .filter_map(|l| l.strip_prefix("Inherits")?.trim_start().strip_prefix('='))
        .find_map(|v| v.split(sep).find(|n| !n.is_empty()).map(str::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherits_takes_the_first_name_of_the_first_inherits_line_naming_one() {
        assert_eq!(inherits("Inherits=Adwaita"), Some("Adwaita".into()));
        assert_eq!(inherits(" Inherits=Adwaita"), None);
        assert_eq!(inherits("[Icon Theme]\nInherits   = ,;\tBreeze;Tail\n"), Some("Breeze".into()));
        assert_eq!(inherits("Inherits;=;Adwaita"), None);
        assert_eq!(inherits("Inherits = ;;\nInherits=Second"), Some("Second".into()));
    }

    #[test]
    fn a_shape_lists_the_theme_s_files_under_any_name_before_the_inherited_ones() {
        let tmp = reprisexdg::testsession::dir().join("cursor-theme");
        let (home, system) = (tmp.join("home"), tmp.join("system"));
        let put = |root: &Path, theme: &str, cursor: &str| {
            let dir = root.join(theme).join("cursors");
            std::fs::create_dir_all(&dir).expect("mkdir");
            std::fs::write(dir.join(cursor), b"x").expect("write");
        };
        put(&home, "mine", "text");
        put(&system, "mine", "text");
        put(&system, "mine", "sb_h_double_arrow");
        for shape in ["text", "default", "ew-resize", "e-resize"] {
            put(&system, "base", shape);
        }
        put(&system, "default", "wait");
        std::fs::write(system.join("mine/index.theme"), "Inherits=base\n").expect("write");
        let theme = Theme::read("mine", &[home.clone(), system.clone()]);
        let old = system.join("mine/cursors/sb_h_double_arrow");
        let base = |shape: &str| system.join("base/cursors").join(shape);
        let wait = system.join("default/cursors/wait");
        for (shape, files) in [
            (
                "text",
                vec![
                    home.join("mine/cursors/text"),
                    system.join("mine/cursors/text"),
                    base("text"),
                ],
            ),
            ("default", vec![base("default")]),
            ("ew-resize", vec![old.clone(), base("ew-resize")]),
            ("e-resize", vec![old, base("e-resize")]),
            // A theme with no Inherits line inherits default.
            ("wait", vec![wait.clone()]),
            ("help", vec![]),
        ] {
            assert_eq!(theme.files(shape), files, "{shape}");
        }
        let missing = Theme::read("gone", &[home, system.clone()]);
        assert_eq!(missing.files("wait"), [wait], "a theme no root holds inherits default");
    }

    #[test]
    fn a_file_gives_the_pictures_of_one_size_in_turn_and_a_broken_one_none() {
        let image = |size, delay, pixels| Image {
            size,
            width: 2,
            height: 1,
            hotspot: (2, 1),
            delay,
            pixels,
        };
        let pictures = [
            image(24, 30, &[1; 8]),
            image(48, 30, &[2; 8]),
            image(24, 50, &[3; 8]),
            image(48, 50, &[4; 8]),
        ];
        let file = file_of(&pictures);
        let of = |file: &[u8], size| {
            let images = images(file, |sizes| {
                assert_eq!(sizes, [24, 48, 24, 48]);
                Some(size)
            })?;
            Some(images.iter().map(|i| (i.delay, i.pixels[0])).collect::<Vec<_>>())
        };
        assert_eq!(of(&file, 48), Some(vec![(30, 2), (50, 4)]));
        let first = 16 + 4 * 12;
        // The first picture's own header, word by word.
        for (what, word, value) in [
            ("another type", 1, 0xfffe_0001),
            ("another size", 2, 32),
            ("no width", 4, 0),
            ("a side past the limit", 5, MAX_SIDE + 1),
            ("a hotspot outside", 6, 3),
            ("more pixels than the file has", 5, 100),
        ] {
            let mut broken = file.clone();
            broken[first + 4 * word..][..4].copy_from_slice(&u32::to_le_bytes(value));
            assert_eq!(of(&broken, 24), None, "{what}");
        }
        assert_eq!(of(&file[..file.len() - 1], 48), None, "a cut file");
        assert!(images(b"GIF89a", |_| Some(24)).is_none());
    }

    #[test]
    fn a_table_that_names_one_picture_again_and_again_is_broken() {
        let pixels = vec![0; 64 * 64 * 4];
        let picture =
            Image { size: 64, width: 64, height: 64, hotspot: (0, 0), delay: 0, pixels: &pixels };
        let mut file = file_of(&[picture]);
        let table = file.len() as u32;
        file[4..8].copy_from_slice(&table.to_le_bytes());
        file[12..16].copy_from_slice(&100_000u32.to_le_bytes());
        let entry = [IMAGE, 64, 28].map(u32::to_le_bytes).concat();
        file.extend(entry.repeat(100_000));
        let mut entries = 0;
        let images = images(&file, |sizes| {
            entries = sizes.len();
            Some(64)
        });
        assert_eq!((images.map(|i| i.len()), entries), (None, MAX_ENTRIES as usize));
    }
}
