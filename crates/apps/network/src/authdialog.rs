//! Whether a VPN plugin has an auth dialog the secret agent can ask through, by the rules
//! reprise-netagent reads plugins with: the first `.name` file naming the service, owned by root
//! and writable by nobody else, whose `auth-dialog` is an absolute path to such an executable.

use std::fs::{Metadata, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

const DIRS: [&str; 2] = ["/usr/lib/NetworkManager/VPN", "/etc/NetworkManager/VPN"];
/// The largest `.name` file read.
const NAME_MAX: u64 = 64 * 1024;
/// The most `.name` files read in one directory.
const FILES_MAX: usize = 256;

/// Whether the installed plugin for `service` (`vpn.service-type`) has a usable auth dialog.
pub fn has_auth_dialog(service: &str) -> bool {
    let dirs: Vec<&Path> = DIRS.iter().map(Path::new).collect();
    dialog_in(&dirs, 0, service)
}

fn dialog_in(dirs: &[&Path], owner: u32, service: &str) -> bool {
    let trusted = |m: &Metadata| m.uid() == owner && m.permissions().mode() & 0o022 == 0;
    let found = dirs.iter().find_map(|dir| {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|f| f.extension().is_some_and(|e| e == "name"))
            .collect();
        files.sort();
        files.into_iter().take(FILES_MAX).find_map(|f| {
            // Non-blocking, so a FIFO named `.name` can't hold the open up.
            let mut file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&f)
                .ok()?;
            let meta = file.metadata().ok()?;
            if !meta.is_file() || meta.len() > NAME_MAX || !trusted(&meta) {
                return None;
            }
            let mut text = String::new();
            file.by_ref()
                .take(NAME_MAX)
                .read_to_string(&mut text)
                .ok()?;
            plugin_for(&text, service)
        })
    });
    found.flatten().is_some_and(|dialog| {
        let path = Path::new(&dialog);
        path.is_absolute()
            && std::fs::metadata(path)
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0 && trusted(&m))
    })
}

/// For a `.name` file's `text`: None when it is not `service`'s plugin (by `service` or
/// `aliases`), else the `auth-dialog` it names, if any.
fn plugin_for(text: &str, service: &str) -> Option<Option<String>> {
    let (mut group, mut named, mut dialog) = ("", false, None);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            group = line;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match (group, key.trim()) {
            ("[VPN Connection]", "service") => named |= value == service,
            ("[VPN Connection]", "aliases") => {
                named |= value
                    .split(';')
                    .any(|a| !a.is_empty() && a.trim() == service)
            }
            ("[GNOME]", "auth-dialog") if !value.is_empty() => dialog = Some(value.to_owned()),
            _ => {}
        }
    }
    named.then_some(dialog)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const SERVICE: &str = "org.freedesktop.NetworkManager.openvpn";

    /// A directory of its own, removed when dropped.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("authdialog-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir(&dir).unwrap();
            Dir(dir)
        }

        fn file(&self, name: &str, text: &str, mode: u32) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, text).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            path
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn name_file(dialog: &Path) -> String {
        format!(
            "[VPN Connection]\nservice={SERVICE}\naliases=old.openvpn;\n[GNOME]\nauth-dialog={}\n",
            dialog.display()
        )
    }

    #[test]
    fn a_name_file_names_its_service_or_an_alias_and_its_dialog() {
        let text = name_file(Path::new("/usr/lib/d"));
        assert_eq!(plugin_for(&text, SERVICE), Some(Some("/usr/lib/d".into())));
        assert_eq!(
            plugin_for(&text, "old.openvpn"),
            Some(Some("/usr/lib/d".into()))
        );
        assert_eq!(plugin_for(&text, "org.example.vpnc"), None);
        let bare = format!("[VPN Connection]\nservice={SERVICE}\n[GNOME]\nproperties=lib\n");
        assert_eq!(plugin_for(&bare, SERVICE), Some(None));
    }

    #[test]
    fn only_a_trusted_executable_dialog_counts() {
        // SAFETY: geteuid has no preconditions.
        let me = unsafe { libc::geteuid() };
        let d = Dir::new("trust");
        let dialog = d.file("dialog", "#!/bin/sh\n", 0o755);
        d.file("openvpn.name", &name_file(&dialog), 0o644);
        let dirs = [d.0.as_path()];
        assert!(dialog_in(&dirs, me, SERVICE));
        assert!(!dialog_in(&dirs, me + 1, SERVICE), "owned by someone else");
        d.file("dialog", "#!/bin/sh\n", 0o644);
        assert!(!dialog_in(&dirs, me, SERVICE), "not executable");
        d.file("dialog", "#!/bin/sh\n", 0o757);
        assert!(!dialog_in(&dirs, me, SERVICE), "others may write it");
        d.file("dialog", "#!/bin/sh\n", 0o755);
        d.file("openvpn.name", &name_file(&dialog), 0o666);
        assert!(
            !dialog_in(&dirs, me, SERVICE),
            "others may write the name file"
        );
        d.file("openvpn.name", &name_file(Path::new("dialog")), 0o644);
        assert!(!dialog_in(&dirs, me, SERVICE), "a relative path");
        std::fs::remove_file(d.0.join("openvpn.name")).unwrap();
        let fifo =
            std::ffi::CString::new(d.0.join("fifo.name").into_os_string().into_encoded_bytes())
                .unwrap();
        // SAFETY: the path is a valid NUL-ended string.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
        assert!(
            !dialog_in(&dirs, me, SERVICE),
            "a FIFO is skipped without blocking"
        );
    }
}
