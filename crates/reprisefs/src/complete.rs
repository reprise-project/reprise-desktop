//! Path completion's file system side: the folder a typed folder part names, and the names in it.
//! [`entries`] blocks on a mount that stopped answering, so hosts call it on a listing thread.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long a link's target is waited for, less than a listing does: a person is typing.
const LINK_WAIT: Duration = Duration::from_millis(300);

/// One name in a folder; `dir` follows a symlink to its target, unless that does not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
}

/// Where `typed`, a folder part as typed, points: `~/` is `home`, a relative or empty one is under
/// `base`. None when it needs a `home` or `base` that is not there.
pub fn folder(typed: &str, base: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let raw = if typed == "~" || typed.starts_with("~/") {
        home?.join(typed.trim_start_matches('~').trim_start_matches('/'))
    } else if typed.starts_with('/') {
        PathBuf::from(typed)
    } else {
        base?.join(typed)
    };
    Some(crate::ops::lexical(&raw))
}

/// The names in `dir` whose names are UTF-8; none when it cannot be read.
pub fn entries(dir: &Path) -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let (mut out, mut links, mut at) = (Vec::new(), Vec::new(), Vec::new());
    for e in rd.flatten() {
        let Ok(name) = e.file_name().into_string() else { continue };
        let kind = e.file_type();
        if kind.as_ref().is_ok_and(|t| t.is_symlink()) {
            links.push(e.path());
            at.push(out.len());
        }
        out.push(Entry { name, dir: kind.is_ok_and(|t| t.is_dir()) });
    }
    let dirs = crate::listing::follow_links(links, |p| p.is_dir(), LINK_WAIT, None);
    for (i, dir) in at.into_iter().zip(dirs) {
        out[i].dir = dir;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_part_resolves_from_home_the_root_or_the_base() {
        let (home, base) = (Path::new("/home/u"), Path::new("/home/u/Documents"));
        let f = |t| folder(t, Some(base), Some(home));
        assert_eq!(f("~/"), Some("/home/u".into()));
        assert_eq!(f("~/Music/"), Some("/home/u/Music".into()));
        assert_eq!(f("/usr/"), Some("/usr".into()));
        assert_eq!(f(""), Some("/home/u/Documents".into()));
        assert_eq!(f("../Music/"), Some("/home/u/Music".into()));
        assert_eq!(folder("sub/", None, Some(home)), None, "no base");
        assert_eq!(folder("~/", Some(base), None), None, "no home");
    }

    #[test]
    fn a_link_to_a_server_that_is_off_keeps_no_other_name_back() {
        const INSIDE: &str = "REPRISE_COMPLETE_STOPPED_TEST";
        if std::env::var_os(INSIDE).is_none() {
            crate::testfs::in_own_namespace(
                "complete::tests::a_link_to_a_server_that_is_off_keeps_no_other_name_back",
                INSIDE,
            );
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let (nas, home) = (t.path().join("nas"), t.path().join("home"));
        std::fs::create_dir(&nas).unwrap();
        std::fs::create_dir_all(home.join("Documents")).unwrap();
        std::os::unix::fs::symlink(nas.join("share"), home.join("server")).unwrap();
        let Some(_stopped) = crate::testfs::StoppedMount::over(&nas) else {
            return;
        };
        let mut got = crate::testfs::within(move || entries(&home));
        got.sort_by(|a, b| a.name.cmp(&b.name));
        let want = |name: &str, dir| Entry { name: name.into(), dir };
        assert_eq!(got, [want("Documents", true), want("server", false)]);
    }

    #[test]
    fn entries_mark_folders_and_follow_symlinks() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("dir")).unwrap();
        std::fs::write(t.path().join("file"), "").unwrap();
        std::os::unix::fs::symlink(t.path().join("dir"), t.path().join("link")).unwrap();
        let mut got = entries(t.path());
        got.sort_by(|a, b| a.name.cmp(&b.name));
        let want = |name: &str, dir| Entry { name: name.into(), dir };
        assert_eq!(got, [want("dir", true), want("file", false), want("link", true)]);
        assert!(entries(&t.path().join("missing")).is_empty());
    }
}
