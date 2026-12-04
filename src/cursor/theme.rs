//! An xcursor theme's files by cursor name, read from the theme's folders across the search
//! roots and the themes it inherits.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// For each cursor name, its files in lookup order: the theme's folders root by root, then each
/// theme they inherit, depth first.
#[derive(Default)]
pub struct Theme {
    files: HashMap<String, Vec<PathBuf>>,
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
        let dirs: Vec<PathBuf> = (roots.iter().map(|r| r.join(name)))
            .filter(|d| d.is_dir())
            .collect();
        if dirs.is_empty() && name != "default" {
            return self.walk("default", roots, walked);
        }
        for dir in &dirs {
            let Ok(entries) = std::fs::read_dir(dir.join("cursors")) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    self.files.entry(name).or_default().push(path);
                }
            }
        }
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

    /// `name`'s files, the first one to draw.
    pub fn files(&self, name: &str) -> &[PathBuf] {
        self.files.get(name).map_or(&[], Vec::as_slice)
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
    let mut roots: Vec<PathBuf> = reprisexdg::data_home()
        .map(|d| d.join("icons"))
        .into_iter()
        .collect();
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

/// The first theme an `index.theme`'s `Inherits=` line names.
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
        assert_eq!(
            inherits("[Icon Theme]\nInherits   = ,;\tBreeze;Tail\n"),
            Some("Breeze".into())
        );
        assert_eq!(inherits("Inherits;=;Adwaita"), None);
        assert_eq!(
            inherits("Inherits = ;;\nInherits=Second"),
            Some("Second".into())
        );
    }

    #[test]
    fn a_name_lists_the_themes_files_before_the_inherited_ones() {
        let tmp = crate::harness::scratch().join("cursor-theme");
        let (home, system) = (tmp.join("home"), tmp.join("system"));
        let put = |root: &Path, theme: &str, cursor: &str| {
            let dir = root.join(theme).join("cursors");
            std::fs::create_dir_all(&dir).expect("mkdir");
            std::fs::write(dir.join(cursor), b"x").expect("write");
        };
        put(&home, "mine", "text");
        put(&system, "mine", "text");
        put(&system, "base", "text");
        put(&system, "base", "default");
        put(&system, "default", "wait");
        std::fs::write(system.join("mine/index.theme"), "Inherits=base\n").expect("write");
        let theme = Theme::read("mine", &[home.clone(), system.clone()]);
        assert_eq!(
            theme.files("text"),
            [
                home.join("mine/cursors/text"),
                system.join("mine/cursors/text"),
                system.join("base/cursors/text")
            ]
        );
        assert_eq!(
            theme.files("default"),
            [system.join("base/cursors/default")]
        );
        assert_eq!(
            theme.files("wait"),
            [system.join("default/cursors/wait")],
            "a theme with no Inherits line inherits default"
        );
        assert!(theme.files("help").is_empty());
        let missing = Theme::read("gone", &[home, system.clone()]);
        assert_eq!(
            missing.files("wait"),
            [system.join("default/cursors/wait")],
            "a theme no root holds inherits default"
        );
    }
}
