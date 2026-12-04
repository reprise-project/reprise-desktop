use reprisexdg::keyfile;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirKind {
    Fixed,
    Scalable,
    Threshold,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub path: PathBuf,
    pub size: i32,
    pub scale: i32,
    pub kind: DirKind,
    pub min: i32,
    pub max: i32,
    pub threshold: i32,
}

impl DirEntry {
    pub fn matches(&self, size: i32, scale: i32) -> bool {
        if self.scale != scale {
            return false;
        }
        match self.kind {
            DirKind::Fixed => self.size == size,
            DirKind::Scalable => self.min <= size && size <= self.max,
            DirKind::Threshold => {
                (self.size - self.threshold) <= size && size <= (self.size + self.threshold)
            }
        }
    }

    /// Whether the biggest icon here is smaller than `size` at `scale`, so it would be scaled up.
    pub fn upscales(&self, size: i32, scale: i32) -> bool {
        let biggest = match self.kind {
            DirKind::Fixed => self.size,
            DirKind::Scalable => self.max,
            DirKind::Threshold => self.size + self.threshold,
        };
        biggest * self.scale < size * scale
    }

    /// `DirectorySizeDistance` from the spec, in pixels.
    pub fn distance(&self, size: i32, scale: i32) -> i32 {
        let want = size * scale;
        match self.kind {
            DirKind::Fixed => (self.size * self.scale - want).abs(),
            DirKind::Scalable => {
                if want < self.min * self.scale {
                    self.min * self.scale - want
                } else if want > self.max * self.scale {
                    want - self.max * self.scale
                } else {
                    0
                }
            }
            DirKind::Threshold => {
                let lo = (self.size - self.threshold) * self.scale;
                let hi = (self.size + self.threshold) * self.scale;
                if want < lo {
                    lo - want
                } else if want > hi {
                    want - hi
                } else {
                    0
                }
            }
        }
    }
}

/// Parse a theme directory's `index.theme` into `Inherits` and directory entries, each path as
/// the index names it (relative to `theme_dir`); missing or malformed files yield nothing.
pub(super) fn parse_index(theme_dir: &Path) -> (Vec<String>, Vec<DirEntry>) {
    let Ok(bytes) = std::fs::read(theme_dir.join("index.theme")) else {
        return (Vec::new(), Vec::new());
    };
    let text = String::from_utf8_lossy(&bytes);
    let groups = keyfile::groups(&text);
    let key = |group: &str, k: &str| Some(groups.get(group)?.get(k)?.as_ref());
    fn list(value: Option<&str>) -> impl Iterator<Item = String> + '_ {
        value
            .into_iter()
            .flat_map(|v| v.split(','))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }
    let theme = |k: &str| key("[Icon Theme]", k);
    let inherits: Vec<String> = list(theme("Inherits")).collect();
    let mut names: Vec<String> = list(theme("Directories")).collect();
    names.extend(list(theme("ScaledDirectories")));
    let mut dirs = Vec::with_capacity(names.len());
    for name in names {
        let header = format!("[{name}]");
        let num = |k: &str| key(&header, k).and_then(|v| v.parse::<i32>().ok());
        let Some(size) = num("Size") else {
            continue;
        };
        let scale = num("Scale").unwrap_or(1).max(1);
        let kind = match key(&header, "Type") {
            Some("Fixed") => DirKind::Fixed,
            Some("Scalable") => DirKind::Scalable,
            _ => DirKind::Threshold,
        };
        let threshold = num("Threshold").unwrap_or(2);
        let (min, max) = match kind {
            DirKind::Scalable => (
                num("MinSize").unwrap_or(size),
                num("MaxSize").unwrap_or(size),
            ),
            DirKind::Threshold => (size - threshold, size + threshold),
            DirKind::Fixed => (size, size),
        };
        dirs.push(DirEntry {
            path: PathBuf::from(name),
            size,
            scale,
            kind,
            min,
            max,
            threshold,
        });
    }
    (inherits, dirs)
}
