//! What each app's Open and Save As dialogs open with, in `$XDG_STATE_HOME/reprise/filedialog.toml`:
//! a table per app id (`""` for dialogs whose app is unknown) holding the last folder a dialog
//! was confirmed in, the view and sort (`reprisekit::controls::filedlg::Remembered`'s keys) and the
//! [`Geometry`] (written by the compositor), and `used`, when it was last written.

use std::path::{Path, PathBuf};

use toml::{Table, Value};

pub fn path() -> PathBuf {
    reprisexdg::state_home()
        .unwrap_or_default()
        .join("reprise")
        .join("filedialog.toml")
}

/// The most apps the file keeps; writing another drops the one written longest ago.
pub const MOST_APPS: usize = 32;

/// The stored text; a missing or unreadable file reads as empty.
pub fn load_from(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// `text`'s app tables; text that is not TOML, and keys outside a table, read as none.
fn tables(text: &str) -> Table {
    let mut t: Table = toml::from_str(text).unwrap_or_default();
    t.retain(|_, v| v.is_table());
    t
}

/// `app`'s table in `text` as `key = value` lines; empty when it has none.
pub fn section(text: &str, app: &str) -> String {
    match tables(text).get(app) {
        Some(Value::Table(t)) => t.to_string(),
        _ => String::new(),
    }
}

/// Every app's table in `text`, as [`section`] gives it.
pub fn sections(text: &str) -> Vec<(String, String)> {
    tables(text)
        .into_iter()
        .filter_map(|(app, v)| match v {
            Value::Table(t) => Some((app, t.to_string())),
            _ => None,
        })
        .collect()
}

/// The `folder` line for `dir`; None for a path that is not UTF-8, which TOML cannot hold.
pub fn folder_text(dir: &Path) -> Option<String> {
    let mut t = Table::new();
    t.insert("folder".into(), Value::String(dir.to_str()?.into()));
    Some(t.to_string())
}

/// The `folder` in [`section`]'s lines.
pub fn folder(section: &str) -> Option<PathBuf> {
    let t: Table = toml::from_str(section).ok()?;
    t.get("folder")?.as_str().map(PathBuf::from)
}

/// Writes `lines`' keys over `app`'s table, keeping its other keys and every other app's, under
/// [`crate::edit`]'s lock so that a program and the compositor writing at once both keep theirs.
/// A file that is not UTF-8 is replaced.
pub fn save_to(path: &Path, app: &str, lines: &str) -> std::io::Result<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    crate::edit_or_reset(path, |old| {
        Ok::<_, std::convert::Infallible>(merged(old, app, lines, now))
    })
    .map(|_| ())
}

/// The place keys of builds that kept every close's place, not only a dragged one: they read as
/// nothing, and the entry's next write drops them.
const RETIRED: [&str; 2] = ["x", "y"];

fn merged(old: &str, app: &str, lines: &str, now: u64) -> String {
    let mut all = tables(old);
    let new: Table = toml::from_str(lines).unwrap_or_default();
    let entry = all.entry(app).or_insert_with(|| Value::Table(Table::new()));
    if let Value::Table(t) = entry {
        for k in RETIRED {
            t.remove(k);
        }
        t.extend(new);
        t.insert("used".into(), Value::Integer(now as i64));
    }
    let used = |v: &Value| v.get("used").and_then(Value::as_integer).unwrap_or(0);
    while all.len() > MOST_APPS {
        let Some(oldest) = (all.iter())
            .filter(|(k, _)| k.as_str() != app)
            .min_by_key(|(_, v)| used(v))
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        all.remove(&oldest);
    }
    all.to_string()
}

/// What the user last did to an app's file dialogs: the frame's top-left in layout pixels where
/// they moved one, and the client size at 100% text size they gave one, the restored size when it
/// was maximized.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Geometry {
    pub at: Option<(i32, i32)>,
    pub size: Option<(i32, i32)>,
}

impl Geometry {
    /// Sized to client `size` at `text_size` percent.
    pub fn with_size(self, size: (i32, i32), text_size: u32) -> Geometry {
        let ts = i64::from(text_size.max(1));
        let unscale = |v: i32| ((i64::from(v) * 100 + ts / 2) / ts) as i32;
        Geometry {
            size: Some((unscale(size.0), unscale(size.1))),
            ..self
        }
    }

    /// The client size at `text_size` percent.
    pub fn size_at(&self, text_size: u32) -> Option<(i32, i32)> {
        let ts = i64::from(text_size);
        let scale = |v: i32| ((i64::from(v) * ts + 50) / 100) as i32;
        self.size.map(|(w, h)| (scale(w), scale(h)))
    }

    /// `left` and `top` when moved, `width` and `height` when sized, as TOML lines.
    pub fn text(&self) -> String {
        let pair = |names: [&str; 2], v: Option<(i32, i32)>| {
            v.map_or(String::new(), |(a, b)| {
                format!("{} = {a}\n{} = {b}\n", names[0], names[1])
            })
        };
        pair(["left", "top"], self.at) + &pair(["width", "height"], self.size)
    }

    /// Reads [`Geometry::text`]'s lines: `at` only when both `left` and `top` are there, the size
    /// only when both sides are there and positive; None without either.
    pub fn parse(text: &str) -> Option<Geometry> {
        let value = |name: &str| {
            text.lines()
                .filter_map(|l| l.split_once('='))
                .find(|(k, _)| k.trim() == name)
                .and_then(|(_, v)| v.trim().parse::<i32>().ok())
        };
        let g = Geometry {
            at: value("left").zip(value("top")),
            size: (value("width").zip(value("height"))).filter(|&(w, h)| w > 0 && h > 0),
        };
        (g != Geometry::default()).then_some(g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("repriseconf-fd-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_save_over_a_file_that_is_not_utf8_replaces_it() {
        let dir = temp("bad");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("filedialog.toml");
        std::fs::write(&path, b"view = \"list\"\n\xff\xfe\n").unwrap();
        save_to(&path, "a", "sort = \"size\"\n").unwrap();
        assert_eq!(
            section(&load_from(&path), "a").lines().next(),
            Some("sort = \"size\"")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn each_app_has_its_own_table_and_a_save_keeps_its_other_keys() {
        let text = merged("", "reprise.notepad", "view = \"details\"\n", 10);
        let text = merged(&text, "org.example.Editor", "left = 5\ntop = 6\n", 11);
        let text = merged(&text, "reprise.notepad", "left = 1\ntop = 2\n", 12);
        assert_eq!(
            text,
            "[\"org.example.Editor\"]\nleft = 5\ntop = 6\nused = 11\n\n\
             [\"reprise.notepad\"]\nleft = 1\ntop = 2\nused = 12\nview = \"details\"\n"
        );
        assert_eq!(
            section(&text, "reprise.notepad"),
            "left = 1\ntop = 2\nused = 12\nview = \"details\"\n"
        );
        assert_eq!(section(&text, "org.example.Other"), "", "no table yet");
        assert_eq!(sections(&text).len(), 2);
    }

    #[test]
    fn the_shared_keys_of_an_older_file_are_dropped() {
        let old = "view = \"list\"\nx = 3\ny = 4\nwidth = 600\nheight = 400\n";
        assert_eq!(section(old, ""), "");
        assert_eq!(
            merged(old, "", "view = \"icons\"\n", 7),
            "[\"\"]\nused = 7\nview = \"icons\"\n"
        );
    }

    #[test]
    fn an_old_place_reads_as_none_and_goes_at_the_entrys_next_write() {
        let old = "[a]\nused = 1\nx = 20\ny = 30\nwidth = 640\nheight = 450\n";
        assert_eq!(
            Geometry::parse(&section(old, "a")),
            Some(Geometry {
                at: None,
                size: Some((640, 450)),
            })
        );
        assert_eq!(
            merged(old, "a", "width = 700\n", 2),
            "[a]\nheight = 450\nused = 2\nwidth = 700\n"
        );
    }

    #[test]
    fn past_the_most_apps_the_one_written_longest_ago_goes() {
        let mut text = String::new();
        for i in 0..MOST_APPS as u64 {
            text = merged(&text, &format!("app{i}"), "view = \"list\"\n", 100 - i);
        }
        let text = merged(&text, "new", "view = \"list\"\n", 200);
        let apps: Vec<String> = sections(&text).into_iter().map(|(a, _)| a).collect();
        assert_eq!(apps.len(), MOST_APPS);
        assert!(apps.contains(&"new".to_string()));
        let last = format!("app{}", MOST_APPS - 1);
        assert!(!apps.contains(&last), "{last} was written longest ago");
    }

    #[test]
    fn a_folder_round_trips_through_its_line() {
        let dir = Path::new("/home/u/My \"Docs\"");
        let text = merged("", "a", &folder_text(dir).unwrap(), 1);
        assert_eq!(folder(&section(&text, "a")), Some(dir.to_path_buf()));
        assert_eq!(folder("view = \"list\"\n"), None);
        use std::os::unix::ffi::OsStrExt;
        let raw = Path::new(std::ffi::OsStr::from_bytes(b"/home/u/\xff"));
        assert_eq!(folder_text(raw), None);
    }

    #[test]
    fn geometry_text_round_trips_and_a_partial_or_bad_entry_reads_as_none() {
        let g = Geometry {
            at: Some((-40, 120)),
            size: Some((700, 520)),
        };
        assert_eq!(Geometry::parse(&g.text()), Some(g));
        let unmoved = Geometry { at: None, ..g };
        assert_eq!(Geometry::parse(&unmoved.text()), Some(unmoved));
        let unsized_ = Geometry { size: None, ..g };
        assert_eq!(Geometry::parse(&unsized_.text()), Some(unsized_));
        assert_eq!(
            Geometry::parse("left = 1\nwidth = 3\nheight = 4\n"),
            Some(Geometry {
                at: None,
                size: Some((3, 4)),
            }),
            "half a place is none"
        );
        let view = "view = \"details\"\nsort = \"size\"\nascending = false\n";
        assert_eq!(Geometry::parse(&format!("{view}{}", g.text())), Some(g));
        assert_eq!(Geometry::parse(view), None, "no geometry yet");
        for half in [
            "width = 3\n",
            "width = big\nheight = 4\n",
            "width = 0\nheight = 4\n",
        ] {
            assert_eq!(Geometry::parse(half), None, "{half:?} is no size");
            let moved = Geometry::parse(&format!("left = 1\ntop = 2\n{half}"));
            assert_eq!(moved.map(|g| (g.at, g.size)), Some((Some((1, 2)), None)));
        }
    }

    #[test]
    fn geometry_keeps_the_size_in_100_percent_units() {
        let g = Geometry::default().with_size((800, 600), 150);
        assert_eq!(g.size, Some((533, 400)));
        assert_eq!(g.size_at(150), Some((800, 600)));
        assert_eq!(g.size_at(100), Some((533, 400)));
        let g = g.with_size((563, 419), 100);
        assert_eq!(g.size_at(100), Some((563, 419)));
    }

    #[test]
    fn two_writers_at_once_both_keep_their_keys() {
        let dir = temp("race");
        let file = dir.join("filedialog.toml");
        let rounds = 200;
        let go = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            s.spawn(|| {
                go.wait();
                for i in 0..rounds {
                    save_to(&file, "a", &format!("view = \"v{i}\"\n")).unwrap();
                }
            });
            s.spawn(|| {
                go.wait();
                for i in 0..rounds {
                    save_to(&file, "a", &format!("width = {i}\n")).unwrap();
                }
            });
        });
        let text = section(&load_from(&file), "a");
        let last = rounds - 1;
        assert!(text.contains(&format!("view = \"v{last}\"\n")), "{text}");
        assert!(text.contains(&format!("width = {last}\n")), "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
