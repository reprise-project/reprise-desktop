use super::*;
use crate::commands::Command;
use crate::dialogs::Dialog;
use crate::place::Place;
use crate::tests::{Held, TRASH_ENV, alt, folder_window, test_ctx, two_folders, wake_until};
use reprisebus::mutex::lock;
use reprisebus::testbus::until;
use reprisefs::apps::AppEntry;
use reprisefs::sendto::SendToRow;
use std::ffi::OsString;

#[path = "fileops_tests/alone.rs"]
mod alone;
#[path = "fileops_tests/box_keys.rs"]
mod box_keys;
#[path = "fileops_tests/closing.rs"]
mod closing;
#[path = "fileops_tests/cold_icons.rs"]
mod cold_icons;
#[path = "fileops_tests/creating.rs"]
mod creating;
#[path = "fileops_tests/dead_home.rs"]
mod dead_home;
#[path = "fileops_tests/delete.rs"]
mod delete;
#[path = "fileops_tests/exits.rs"]
mod exits;
#[path = "fileops_tests/into_zip.rs"]
mod into_zip;
#[path = "fileops_tests/open_with.rs"]
mod open_with;
#[path = "fileops_tests/paste.rs"]
mod paste;
#[path = "fileops_tests/recycle_bin.rs"]
mod recycle_bin;
#[path = "fileops_tests/replace.rs"]
mod replace;
#[path = "fileops_tests/send_to.rs"]
mod send_to;
#[path = "fileops_tests/turns.rs"]
mod turns;

fn key_event_escape() -> repriseapp::Event {
    key_event(reprisekit::textedit::keysym::ESCAPE)
}

fn app(name: &str, id: &str, mimes: &[&str]) -> AppEntry {
    AppEntry {
        plain_name: None,
        name: name.into(),
        exec_line: format!("/usr/bin/{id} %f"),
        terminal: false,
        id: format!("{id}.desktop").parse().unwrap(),
        icon: None,
        startup_wm_class: None,
        categories: Vec::new(),
        mime_types: mimes.iter().map(|m| (*m).to_string()).collect(),
        shown: true,
        path: None,
        actions: Vec::new(),
        dbus_activatable: false,
        origin: None,
        added_from: None,
    }
}

/// Points `$XDG_DATA_HOME` at `dir` and `$XDG_CONFIG_HOME` at `dir/config` (the test's Recycle Bin
/// settings), with no drives (only the home trash is listed), and puts back the scratch home on drop
/// so a test cannot leave the process pointing at a deleted tempdir. Held under [`TRASH_ENV`].
struct DataHome(Vec<(&'static str, Option<std::ffi::OsString>)>);

impl DataHome {
    fn set(dir: &Path) -> Self {
        crate::tests::test_env();
        let vars = [("XDG_DATA_HOME", dir.to_path_buf()), ("XDG_CONFIG_HOME", dir.join("config"))];
        let was = vars.iter().map(|(name, _)| (*name, std::env::var_os(name))).collect();
        for (name, value) in vars {
            // SAFETY: std serialises its own env access and only `TRASH_ENV` holders read these variables.
            unsafe { std::env::set_var(name, value) };
        }
        let config = dir.join("config/reprise/config.toml");
        crate::tests::write_config(&config, "# None set.\n");
        reprisefs::configfile::set_path(Some(config));
        Self(was)
    }
}

impl Drop for DataHome {
    fn drop(&mut self) {
        crate::tests::scratch_bin();
        for (name, old) in self.0.drain(..) {
            // SAFETY: as in `DataHome::set`; still under `TRASH_ENV`.
            unsafe {
                match old {
                    Some(old) => std::env::set_var(name, old),
                    None => std::env::remove_var(name),
                }
            }
        }
    }
}

/// A temp dir with a Recycle Bin of its own, which one test has at a time.
pub(crate) struct OwnBin {
    _home: DataHome,
    _turn: std::sync::MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
}

impl OwnBin {
    pub(crate) fn new() -> OwnBin {
        let turn = lock(&TRASH_ENV);
        let dir = tempfile::tempdir().expect("a temp dir");
        OwnBin { _home: DataHome::set(dir.path()), _turn: turn, dir }
    }

    /// Makes a folder beside the bin.
    fn folder(&self) -> PathBuf {
        let folder = self.path().join("folder");
        std::fs::create_dir(&folder).expect("mkdir");
        folder
    }

    fn recycle_bin(&self, keys: &str) {
        let path = reprisefs::configfile::path();
        crate::tests::write_config(&path, &format!("[recycle_bin]\n{keys}"));
    }

    fn names(&self) -> Vec<String> {
        let files = self.path().join("Trash/files");
        let mut names: Vec<_> = (std::fs::read_dir(files).into_iter().flatten())
            .map(|e| e.expect("read").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl std::ops::Deref for OwnBin {
    type Target = tempfile::TempDir;

    fn deref(&self) -> &tempfile::TempDir {
        &self.dir
    }
}

/// Puts `dir` back to `0o700` on drop, so a failed assertion in the chmod-0500 test cannot leave an undeletable tempdir.
struct Mode0700(PathBuf);

impl Drop for Mode0700 {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
    }
}

fn key_event(sym: u32) -> repriseapp::Event {
    repriseapp::Event::Key(crate::tests::key_in(sym))
}

fn right() -> repriseapp::Event {
    key_event(reprisekit::textedit::keysym::RIGHT)
}

fn enter() -> repriseapp::Event {
    key_event(reprisekit::textedit::keysym::RETURN)
}

fn pointer_press((x, y): (i32, i32)) -> repriseapp::Event {
    repriseapp::Event::Pointer(repriseapp::PointerInput::Press {
        x,
        y,
        button: crate::BTN_LEFT,
        time: 0,
        mods: repriseapp::Mods::default(),
    })
}

fn pointer_release((x, y): (i32, i32)) -> repriseapp::Event {
    repriseapp::Event::Pointer(repriseapp::PointerInput::Release {
        x,
        y,
        button: crate::BTN_LEFT,
        mods: repriseapp::Mods::default(),
    })
}

fn asked(ex: &Explorer) -> Option<(String, String)> {
    match ex.dialog() {
        Some(Dialog::Replace(r)) => Some((r.fields.title().to_string(), r.fields.name.clone())),
        _ => None,
    }
}
