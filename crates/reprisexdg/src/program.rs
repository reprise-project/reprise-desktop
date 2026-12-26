//! Programs on `PATH`.

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Whether `path` is a file whose mode lets anyone run it.
pub fn executable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// As `execvp` picks it, but only in the absolute folders of `path_var`. None for a `name` with a
/// `/`.
pub fn find_on(path_var: &OsStr, name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains('/') {
        return None;
    }
    std::env::split_paths(path_var)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|p| executable(p))
}

/// [`find_on`] this process's `PATH`.
pub fn find(name: &str) -> Option<PathBuf> {
    find_on(&std::env::var_os("PATH")?, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_the_first_file_of_its_name_that_can_run() {
        let top = std::env::temp_dir().join(format!("reprisexdg-program-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let [folder, plain, good] = ["folder", "plain", "good"].map(|d| top.join(d));
        std::fs::create_dir_all(folder.join("lp")).unwrap();
        for (dir, mode) in [(&plain, 0o644), (&good, 0o755)] {
            std::fs::create_dir(dir).unwrap();
            std::fs::write(dir.join("lp"), "").unwrap();
            std::fs::set_permissions(dir.join("lp"), PermissionsExt::from_mode(mode)).unwrap();
        }
        let path = std::env::join_paths([Path::new("."), &folder, &plain, &good]).unwrap();
        for (name, found) in
            [("lp", Some(good.join("lp"))), ("", None), ("good/lp", None), ("nothing", None)]
        {
            assert_eq!(find_on(&path, name), found, "{name:?}");
        }
        std::fs::remove_dir_all(&top).unwrap();
    }
}
