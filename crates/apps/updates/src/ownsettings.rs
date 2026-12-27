//! The settings a Flatpak keeps in its own folder, `~/.var/app/ID`, which an uninstall may take
//! along. No other kind of program has a folder that is surely its own.

use std::io;
use std::path::{Path, PathBuf};

use reprisekit::tr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    app: String,
    dir: PathBuf,
}

impl Settings {
    /// None without a folder of its own, or when `installs` hold the app more than once.
    pub fn of(app: &str, home: &Path, installs: &[PathBuf]) -> Option<Settings> {
        let dir = home.join(".var/app").join(app);
        let own = reprisefs::flatpak::valid_app_id(app)
            && is_folder(&dir)
            && held(app, installs) == Some(1);
        let app = app.to_string();
        own.then_some(Settings { app, dir })
    }

    /// The folder as the sheet names it, from the home folder.
    fn shown(&self) -> String {
        format!(".var/app/{}", self.app)
    }

    /// `open`: the program runs, so they can't go.
    pub fn note(&self, go: bool, open: bool) -> String {
        let folder = self.shown();
        match (go, open) {
            (_, true) => tr!("installer-settings-open", folder = folder),
            (true, _) => tr!("installer-settings-go", folder = folder),
            (false, _) => tr!("installer-settings-stay", folder = folder),
        }
    }

    /// They stay while the program is `open` or one of `installs` still holds it.
    pub fn remove(
        &self,
        open: bool,
        installs: &[PathBuf],
        trash: impl FnOnce(&Path) -> io::Result<()>,
        forget: impl FnOnce(&str) -> Result<(), String>,
    ) -> String {
        let folder = self.shown();
        if open || held(&self.app, installs) != Some(0) || !is_folder(&self.dir) {
            return tr!("installer-settings-stay", folder = folder);
        }
        match trash(&self.dir) {
            Ok(()) => match forget(&self.app) {
                Ok(()) => tr!("installer-settings-gone"),
                Err(why) => tr!("installer-settings-permissions-stay", why = why),
            },
            Err(e) => {
                tr!("installer-settings-failed", folder = folder, why = reprisekit::ioerr::why(&e))
            }
        }
    }
}

/// Forgets every permission `app` was given or denied. Err is each reason why some stay.
pub fn forget_permissions(app: &str) -> Result<(), String> {
    let done = [repriseconf::appforget::forget_flatpak(app), crate::flatpak::forget(app)];
    let whys: Vec<String> = done.into_iter().filter_map(Result::err).collect();
    if whys.is_empty() { Ok(()) } else { Err(whys.join(" ")) }
}

/// A folder, not a link to one.
fn is_folder(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}

/// Each architecture and branch counts; None where an installation cannot be read.
pub fn held(app: &str, installs: &[PathBuf]) -> Option<usize> {
    let folders = |dir: &Path| -> Option<Vec<PathBuf>> {
        match std::fs::read_dir(dir) {
            Ok(all) => (all.map(|e| e.map(|e| e.path()).ok()).collect::<Option<Vec<_>>>())
                .map(|v| v.into_iter().filter(|p| is_folder(p)).collect()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Some(Vec::new()),
            Err(_) => None,
        }
    };
    let mut count = 0;
    for i in installs {
        for arch in folders(&i.join("app").join(app))? {
            count += folders(&arch)?.len();
        }
    }
    Some(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const APP: &str = "org.example.App";

    struct World {
        root: PathBuf,
        installs: Vec<PathBuf>,
    }

    impl World {
        fn new(name: &str) -> World {
            let root =
                std::env::temp_dir().join(format!("reprise-own-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let installs = ["system", "user"].map(|i| root.join(i)).to_vec();
            let w = World { root, installs };
            for app in [APP, "org.example.App.Tool"] {
                std::fs::create_dir_all(w.home().join(".var/app").join(app)).unwrap();
            }
            w.install(0, "stable");
            w
        }
        fn home(&self) -> PathBuf {
            self.root.join("home")
        }
        fn install(&self, at: usize, branch: &str) {
            let app = self.installs[at].join("app").join(APP);
            std::fs::create_dir_all(app.join("x86_64").join(branch)).unwrap();
            let _ = std::os::unix::fs::symlink("x86_64/stable", app.join("current"));
        }
        fn uninstall(&self) {
            std::fs::remove_dir_all(self.installs[0].join("app").join(APP)).unwrap();
        }
        fn settings(&self) -> Option<Settings> {
            Settings::of(APP, &self.home(), &self.installs)
        }
    }

    impl Drop for World {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn only_the_folder_of_an_app_installed_once_is_offered() {
        let w = World::new("offer");
        let own = w.settings().unwrap();
        assert_eq!(own.dir, w.home().join(".var/app").join(APP));
        for bad in ["", ".", "..", "../..", "org.example/App", "org.example.Gone"] {
            assert_eq!(Settings::of(bad, &w.home(), &w.installs), None, "{bad}");
        }
        w.install(0, "beta");
        assert_eq!(w.settings(), None, "another branch uses it");
        std::fs::remove_dir_all(w.installs[0].join("app").join(APP).join("x86_64/beta")).unwrap();
        w.install(1, "stable");
        assert_eq!(w.settings(), None, "the user's own copy uses it");
    }

    #[test]
    fn a_linked_folder_is_not_offered() {
        let w = World::new("link");
        let dir = w.home().join(".var/app").join(APP);
        std::fs::remove_dir(&dir).unwrap();
        std::os::unix::fs::symlink(w.home(), &dir).unwrap();
        assert_eq!(w.settings(), None);
    }

    #[test]
    fn they_go_only_after_the_app_is_gone_and_closed() {
        let w = World::new("go");
        let own = w.settings().unwrap();
        let taken = RefCell::new(Vec::new());
        let remove = |open| {
            let trash = |p: &Path| {
                taken.borrow_mut().push(p.to_path_buf());
                Err(io::Error::other("no room"))
            };
            own.remove(open, &w.installs, trash, |app| panic!("{app} keeps its permissions"))
        };
        assert!(remove(false).contains("are kept"), "still installed");
        w.uninstall();
        assert!(remove(true).contains("are kept"), "still open");
        assert!(taken.borrow().is_empty());
        assert!(remove(false).contains("no room"));
        assert_eq!(*taken.borrow(), [w.home().join(".var/app").join(APP)]);
        let forget = |app: &str| Err(format!("{app} is locked."));
        assert!(own.remove(false, &w.installs, |_| Ok(()), forget).ends_with("App is locked."));
    }
}
