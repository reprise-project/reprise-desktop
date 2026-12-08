//! The VPN plugins NetworkManager has installed, found by service as libnm finds them: the
//! `.name` files in [`DIRS`], the first directory first, each `[VPN Connection]` naming its
//! `service` and `aliases`, and `[GNOME]` its `auth-dialog` and what that dialog supports.
//!
//! A plugin's auth dialog runs with the user's secrets on its stdin, so only a `.name` file and
//! an auth dialog that the owner (root) holds and nobody else may write are taken, the dialog only
//! below directories that hold to the same rule. The dialog is opened once and run from that
//! descriptor ([`Program`]), so the file checked is the file run.

use std::fs::{Metadata, OpenOptions};
use std::io::Read;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::keyfile::KeyFile;

/// Where the `.name` files are, in the order they are searched.
pub const DIRS: [&str; 2] = ["/usr/lib/NetworkManager/VPN", "/etc/NetworkManager/VPN"];
/// The largest `.name` file read.
const NAME_MAX: u64 = 64 * 1024;
/// The most `.name` files read in one directory.
const FILES_MAX: usize = 256;

const CONNECTION: &str = "VPN Connection";
const GNOME: &str = "GNOME";

/// An auth dialog opened for running.
#[derive(Debug)]
pub struct Program {
    pub path: PathBuf,
    fd: OwnedFd,
}

impl Program {
    /// The `O_PATH` descriptor the dialog runs from, close-on-exec.
    pub fn fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }
}

/// One installed plugin, as its `.name` file describes it.
#[derive(Debug)]
pub struct Plugin {
    /// The `.name` file.
    pub file: PathBuf,
    /// The program that asks for the plugin's secrets; None when the file names none, or one
    /// that is not an absolute path to a trusted executable.
    pub auth_dialog: Option<Program>,
    /// The dialog can answer in the external UI mode, a key file, instead of a window of its own.
    pub external_ui: bool,
    /// The dialog takes NetworkManager's hints (`-t`).
    pub hints: bool,
}

/// Where plugins are searched and who must own their files.
#[derive(Clone, Debug)]
pub struct Plugins {
    pub dirs: Vec<PathBuf>,
    pub owner: u32,
    /// The highest directory checked above an auth dialog.
    pub top: PathBuf,
}

impl Default for Plugins {
    fn default() -> Plugins {
        Plugins {
            dirs: DIRS.iter().map(PathBuf::from).collect(),
            owner: 0,
            top: PathBuf::from("/"),
        }
    }
}

/// A key file flag as libnm reads one: `true`, `yes`, `on` or `1`, in any case.
fn flag(k: &KeyFile, group: &str, key: &str) -> bool {
    k.string(group, key).ok().flatten().is_some_and(|v| {
        let v = v.trim().to_ascii_lowercase();
        matches!(v.as_str(), "true" | "yes" | "on" | "1")
    })
}

impl Plugins {
    /// The plugin for `service` (`vpn.service-type`); None when none is installed.
    pub fn find(&self, service: &str) -> Option<Plugin> {
        self.dirs.iter().find_map(|dir| self.find_in(dir, service))
    }

    fn find_in(&self, dir: &Path, service: &str) -> Option<Plugin> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "name"))
            .collect();
        files.sort();
        files.into_iter().take(FILES_MAX).find_map(|file| {
            let k = self.read(&file)?;
            let names = |key| k.string(CONNECTION, key).ok().flatten();
            let named = names("service").is_some_and(|s| s.trim() == service)
                || names("aliases")
                    .is_some_and(|a| a.split(';').any(|s| !s.is_empty() && s.trim() == service));
            named.then(|| self.plugin(&k, file))
        })
    }

    /// The key file at `file`, if it is a trusted regular file of a sane size.
    fn read(&self, file: &Path) -> Option<KeyFile> {
        // Non-blocking, so a FIFO named `.name` can't hold the open up.
        let mut f = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(file)
            .ok()?;
        let meta = f.metadata().ok()?;
        if !meta.is_file() || meta.len() > NAME_MAX || !self.trusted(&meta) {
            log::info!("{}: not a trusted plugin file", file.display());
            return None;
        }
        let mut bytes = Vec::new();
        f.by_ref().take(NAME_MAX).read_to_end(&mut bytes).ok()?;
        KeyFile::parse(&bytes)
            .inspect_err(|e| log::info!("{}: {e}", file.display()))
            .ok()
    }

    fn trusted(&self, meta: &Metadata) -> bool {
        meta.uid() == self.owner && meta.permissions().mode() & 0o022 == 0
    }

    fn plugin(&self, k: &KeyFile, file: PathBuf) -> Plugin {
        let dialog = k.string(GNOME, "auth-dialog").ok().flatten();
        let auth_dialog = dialog.and_then(|d| self.open(Path::new(d.trim())));
        Plugin {
            file,
            auth_dialog,
            external_ui: flag(k, GNOME, "supports-external-ui-mode"),
            hints: flag(k, GNOME, "supports-hints"),
        }
    }

    /// `path` opened, if it is an absolute path to an executable regular file of the trusted owner,
    /// in trusted directories both as named and where the link leads.
    pub fn open(&self, path: &Path) -> Option<Program> {
        let program = path
            .is_absolute()
            .then(|| {
                OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
                    .open(path)
                    .ok()
            })
            .flatten()
            .filter(|f| {
                let real = std::fs::read_link(format!("/proc/self/fd/{}", f.as_raw_fd()));
                f.metadata().is_ok_and(|m| {
                    m.is_file() && m.permissions().mode() & 0o111 != 0 && self.trusted(&m)
                }) && self.trusted_dirs(path)
                    && real.is_ok_and(|real| self.trusted_dirs(&real))
            })
            .map(|f| Program {
                path: path.to_owned(),
                fd: f.into(),
            });
        if program.is_none() {
            log::info!("{}: not a trusted auth dialog", path.display());
        }
        program
    }

    /// Whether each directory above `path`, up to [`Plugins::top`], is the owner's and writable by
    /// nobody else, as a `.name` file must be.
    fn trusted_dirs(&self, path: &Path) -> bool {
        for dir in path.ancestors().skip(1) {
            if !std::fs::metadata(dir).is_ok_and(|m| m.is_dir() && self.trusted(&m)) {
                return false;
            }
            if dir == self.top {
                return true;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::{TestDir, trusting};

    const OPENVPN: &str = "org.freedesktop.NetworkManager.openvpn";

    fn ours(dirs: &[&Path]) -> Plugins {
        trusting(dirs, dirs[0])
    }

    fn dialog_path(p: &Plugin) -> Option<&Path> {
        p.auth_dialog.as_ref().map(|d| d.path.as_path())
    }

    fn name_file(dialog: &Path, service: &str, extra: &str) -> String {
        format!(
            "[VPN Connection]\nname=openvpn\nservice={service}\nprogram=/usr/lib/nm-openvpn-service\n\
             {extra}\n[GNOME]\nauth-dialog={}\nsupports-external-ui-mode=true\n\
             supports-hints=yes\n",
            dialog.display()
        )
    }

    #[test]
    fn a_plugin_is_found_by_its_service_or_an_alias() {
        let d = TestDir::new();
        let dialog = d.script("auth-dialog", "exit 0");
        d.file(
            "openvpn.name",
            &name_file(&dialog, OPENVPN, "aliases=old.openvpn;older"),
            0o644,
        );
        d.file("other.txt", &name_file(&dialog, "x", ""), 0o644);
        let p = ours(&[d.path()]);
        let found = p.find(OPENVPN).expect("found by service");
        assert_eq!(dialog_path(&found), Some(dialog.as_path()));
        assert!(found.external_ui && found.hints);
        assert!(p.find("older").is_some(), "found by alias");
        assert!(p.find("x").is_none(), "only .name files are read");
        assert!(p.find("org.freedesktop.NetworkManager.vpnc").is_none());
    }

    #[test]
    fn the_first_directory_wins() {
        let (lib, etc) = (TestDir::new(), TestDir::new());
        let (a, b) = (lib.script("a", "exit 0"), etc.script("b", "exit 0"));
        lib.file("openvpn.name", &name_file(&a, OPENVPN, ""), 0o644);
        etc.file("openvpn.name", &name_file(&b, OPENVPN, ""), 0o644);
        let found = ours(&[lib.path(), etc.path()]).find(OPENVPN).unwrap();
        assert_eq!(dialog_path(&found), Some(a.as_path()));
    }

    #[test]
    fn a_file_others_may_write_or_another_owns_is_skipped() {
        let d = TestDir::new();
        let dialog = d.script("auth-dialog", "exit 0");
        d.file("openvpn.name", &name_file(&dialog, OPENVPN, ""), 0o666);
        assert!(ours(&[d.path()]).find(OPENVPN).is_none(), "world-writable");
        d.file("openvpn.name", &name_file(&dialog, OPENVPN, ""), 0o644);
        let root = Plugins {
            owner: u32::MAX,
            ..ours(&[d.path()])
        };
        assert!(root.find(OPENVPN).is_none(), "another owner");
        std::fs::remove_file(d.path().join("openvpn.name")).unwrap();
        let fifo = d
            .path()
            .join("fifo.name")
            .into_os_string()
            .into_encoded_bytes();
        let fifo = std::ffi::CString::new(fifo).unwrap();
        // SAFETY: the path is a valid NUL-ended string.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
        assert!(
            ours(&[d.path()]).find(OPENVPN).is_none(),
            "a FIFO is skipped without blocking"
        );
    }

    #[test]
    fn an_auth_dialog_that_is_relative_writable_or_not_executable_is_not_run() {
        let d = TestDir::new();
        let p = ours(&[d.path()]);
        let dialog_of = |dialog: &str| {
            let text = name_file(Path::new(dialog), OPENVPN, "");
            d.file("openvpn.name", &text, 0o644);
            p.find(OPENVPN).unwrap().auth_dialog.is_some()
        };
        assert!(!dialog_of("nm-openvpn-auth-dialog"), "relative");
        let plain = d.file("plain", "", 0o644);
        assert!(!dialog_of(plain.to_str().unwrap()), "not executable");
        let open = d.file("open", "", 0o777);
        assert!(!dialog_of(open.to_str().unwrap()), "anyone may write it");
        let gone = d.path().join("gone");
        assert!(!dialog_of(gone.to_str().unwrap()), "missing");
    }

    #[test]
    fn an_auth_dialog_below_a_directory_others_may_write_is_not_run() {
        let d = TestDir::new();
        let p = ours(&[d.path()]);
        let sub = d.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let dialog = sub.join("auth-dialog");
        std::fs::write(&dialog, "#!/bin/sh\n").unwrap();
        let mode = |path: &Path, m| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(m)).unwrap()
        };
        mode(&dialog, 0o755);
        mode(&sub, 0o755);
        assert!(p.open(&dialog).is_some(), "every directory trusted");
        mode(&sub, 0o775);
        assert!(
            p.open(&dialog).is_none(),
            "its group may write its directory"
        );
        mode(&sub, 0o755);
        mode(d.path(), 0o757);
        assert!(
            p.open(&dialog).is_none(),
            "others may write a directory above"
        );
        mode(d.path(), 0o755);
        let open = d.path().join("open");
        std::fs::create_dir(&open).unwrap();
        mode(&open, 0o777);
        let link = open.join("link");
        std::os::unix::fs::symlink(&dialog, &link).unwrap();
        assert!(
            p.open(&link).is_none(),
            "a link in a directory others may write"
        );
        let back = sub.join("back");
        let theirs = open.join("theirs");
        std::fs::copy(&dialog, &theirs).unwrap();
        mode(&theirs, 0o755);
        std::os::unix::fs::symlink(&theirs, &back).unwrap();
        assert!(p.open(&back).is_none(), "a link that leads into one");
    }

    #[test]
    fn the_dialog_opened_is_the_one_checked() {
        let d = TestDir::new();
        let p = ours(&[d.path()]);
        let dialog = d.script("auth-dialog", "exit 0");
        let program = p.open(&dialog).unwrap();
        std::fs::remove_file(&dialog).unwrap();
        d.file("auth-dialog", "#!/bin/sh\nexit 1\n", 0o777);
        let opened = std::fs::metadata(format!("/proc/self/fd/{}", program.fd())).unwrap();
        assert_eq!(
            opened.permissions().mode() & 0o777,
            0o755,
            "the file checked"
        );
    }

    #[test]
    fn a_plugin_without_the_external_ui_mode_says_so() {
        let d = TestDir::new();
        let dialog = d.script("auth-dialog", "exit 0");
        let text = format!(
            "[VPN Connection]\nservice={OPENVPN}\n[GNOME]\nauth-dialog={}\n",
            dialog.display()
        );
        d.file("openvpn.name", &text, 0o644);
        let found = ours(&[d.path()]).find(OPENVPN).unwrap();
        assert!(found.auth_dialog.is_some());
        assert!(!found.external_ui && !found.hints);
    }
}
