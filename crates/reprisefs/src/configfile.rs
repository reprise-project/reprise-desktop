//! Where `config.toml` lies, and the watch a program follows it with. The compositor hands the
//! file it reads to every program it starts as [`ENV`], so `reprise --config` reaches them too.

use crate::folderwatch::{self, Watch};
use reprisebus::mutex::lock;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use toml_edit::{Item, Table, TableLike};

/// The config file the compositor reads, set in every program it starts.
pub const ENV: &str = "REPRISE_CONFIG";

static SET: Mutex<Option<PathBuf>> = Mutex::new(None);

/// For the compositor's `--config`, and for tests, which never read the developer's file.
pub fn set_path(path: Option<PathBuf>) {
    *lock(&SET) = path;
}

/// [`set_path`]'s, else [`ENV`]'s when absolute, else `$XDG_CONFIG_HOME/reprise/config.toml`.
pub fn path() -> PathBuf {
    if let Some(path) = lock(&SET).clone() {
        return path;
    }
    path_from(std::env::var_os(ENV), reprisexdg::config_home().unwrap_or_default())
}

fn path_from(env: Option<OsString>, config_home: PathBuf) -> PathBuf {
    env.map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| config_home.join("reprise").join("config.toml"))
}

/// The table `key` of `t`, made without a header of its own when there is none. None when `key` is
/// something else.
pub fn table_in<'a>(t: &'a mut dyn TableLike, key: &str) -> Option<&'a mut dyn TableLike> {
    if !t.contains_key(key) {
        let mut made = Table::new();
        made.set_implicit(true);
        // `insert` and not `entry`, which puts a table with a header into an inline one.
        t.insert(key, Item::Table(made));
    }
    t.get_mut(key)?.as_table_like_mut()
}

/// [`folderwatch::follow`] on the file, whose folder is made when it is missing.
pub fn watch(path: &Path, wake: impl Fn() + Send + Sync + 'static) -> Option<Watch> {
    let path = path.to_path_buf();
    let find = move || {
        let _ = path.parent().map(std::fs::create_dir_all);
        let targets = watch_targets(&path).into_iter();
        targets
            .flat_map(|(dir, names)| names.into_iter().map(move |n| (dir.clone(), Some(n))))
            .collect()
    };
    folderwatch::follow(find, wake)
}

/// The directories to watch, each with the entry names that count: `path`'s own, and for a symlink
/// that of the file it resolves to, dangling or not, as an atomic write and editors writing through
/// the link replace that file in its own directory.
pub fn watch_targets(path: &Path) -> Vec<(PathBuf, Vec<OsString>)> {
    let Some(name) = path.file_name() else {
        return Vec::new();
    };
    // A relative `--config path.toml` has "" for a parent; that is the working directory, which
    // is what inotify wants spelled out.
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let mut targets = vec![(dir.clone(), vec![name.to_os_string()])];
    if let Ok(real) = crate::ops::real_path(path)
        && let (Some(real_dir), Some(real_name)) = (real.parent(), real.file_name())
        && real_dir.is_dir()
    {
        // One inotify watch per directory: a link to a file beside it only adds a name.
        if std::fs::canonicalize(&dir).is_ok_and(|d| d == real_dir) {
            if real_name != name {
                targets[0].1.push(real_name.to_os_string());
            }
        } else {
            targets.push((real_dir.to_path_buf(), vec![real_name.to_os_string()]));
        }
    }
    targets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_compositors_file_wins_over_the_default_when_absolute() {
        let home = || PathBuf::from("/home/u/.config");
        let default = PathBuf::from("/home/u/.config/reprise/config.toml");
        assert_eq!(path_from(None, home()), default);
        assert_eq!(
            path_from(Some("/tmp/test.toml".into()), home()),
            PathBuf::from("/tmp/test.toml")
        );
        assert_eq!(path_from(Some("".into()), home()), default, "empty");
        assert_eq!(path_from(Some("x.toml".into()), home()), default, "relative");
    }
    #[test]
    fn a_save_through_a_symlinked_config_wakes_the_watch() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path();
        std::fs::create_dir_all(dir.join("conf")).unwrap();
        std::fs::create_dir_all(dir.join("dotfiles")).unwrap();
        std::fs::write(dir.join("dotfiles/config.toml"), "").unwrap();
        let link = dir.join("conf/config.toml");
        std::os::unix::fs::symlink("../dotfiles/config.toml", &link).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut w = watch(&link, move || {
            let _ = tx.send(());
        })
        .unwrap();
        let ten = std::time::Duration::from_secs(10);
        assert!(rx.recv_timeout(ten).is_ok(), "the watches are in");
        assert!(w.take_changed());

        crate::ops::write_atomic(&link, b"terminal = \"foot\"\n").unwrap();

        assert!(rx.recv_timeout(ten).is_ok(), "the save through the link wakes the watch");
        assert!(w.take_changed());
    }

    #[test]
    fn a_dangling_config_link_is_watched_where_it_leads() {
        let t = tempfile::tempdir().unwrap();
        let (conf, dots) = (t.path().join("conf"), t.path().join("dotfiles"));
        std::fs::create_dir_all(&conf).unwrap();
        std::fs::create_dir_all(&dots).unwrap();
        let link = conf.join("config.toml");
        std::os::unix::fs::symlink("../dotfiles/reprise.toml", &link).unwrap();
        let dots = std::fs::canonicalize(&dots).unwrap();
        assert_eq!(
            watch_targets(&link),
            [
                (conf, vec![OsString::from("config.toml")]),
                (dots, vec![OsString::from("reprise.toml")]),
            ]
        );
    }

    #[test]
    fn a_watch_on_a_config_that_does_not_answer_comes_back_at_once_and_wakes_once_it_is_in() {
        const INSIDE: &str = "REPRISE_CONFIGFILE_STOPPED_TEST";
        if std::env::var_os(INSIDE).is_none() {
            crate::testfs::in_own_namespace(
                "configfile::tests::\
                 a_watch_on_a_config_that_does_not_answer_comes_back_at_once_and_wakes_once_it_is_in",
                INSIDE,
            );
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let conf = t.path().join("conf");
        std::fs::create_dir_all(&conf).unwrap();
        let Some(stopped) = crate::testfs::StoppedMount::over(&conf) else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let path = conf.join("reprise").join("config.toml");
        let mut w = crate::testfs::within(move || {
            watch(&path, move || {
                let _ = tx.send(());
            })
        })
        .expect("inotify");
        assert!(rx.try_recv().is_err(), "no wake while the folder is out");
        assert!(!w.take_changed());
        drop(stopped);
        let woke = rx.recv_timeout(std::time::Duration::from_secs(10));
        assert!(woke.is_ok(), "one wake once the watch is in");
        assert!(w.take_changed(), "the owner reads the file again");
    }
}
