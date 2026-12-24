//! Which Flatpak app a process belongs to, from the `.flatpak-info` key file Flatpak puts at the
//! root of every sandbox, and which apps the installations hold.

/// The app id of the Flatpak sandbox `pid` runs in, or None outside one. A claim any process in
/// its own mount namespace can make; a grant reads [`reprisebus::peer::scoped_flatpak_app`].
pub fn app_of_pid(pid: u32) -> Option<String> {
    app_of_info(&std::fs::read_to_string(format!("/proc/{pid}/root/.flatpak-info")).ok()?)
}

pub use reprisebus::peer::app_of_flatpak_info as app_of_info;

use reprisebus::polkit::{self, Verdict};
use std::path::{Path, PathBuf};
use std::process::Command;

/// `flatpak` is Flatpak's own program, for a job whose words are read. In a charset without them it
/// writes `?` for `…` and the no-break space of a size, and it colours its errors by its stdout.
pub fn command(flatpak: &Path) -> Command {
    let mut cmd = Command::new(flatpak);
    cmd.env("LC_ALL", "C.UTF-8")
        .env_remove("LANGUAGE")
        .env("FLATPAK_FANCY_OUTPUT", "0");
    cmd
}

/// Whether this line of its errors says that polkit did not let it go on: the prompt was dismissed,
/// or [`verdict`] on the action is Refused.
pub fn not_allowed(line: &str) -> bool {
    line.contains("not allowed for user")
}

/// polkit's word on `action` now.
pub fn verdict(action: &str) -> Verdict {
    zbus::block_on(async {
        match zbus::Connection::system().await {
            Ok(c) => polkit::verdict(&c, action).await,
            Err(_) => Verdict::Allowed,
        }
    })
}

/// The system one, the user's, and those `/etc/flatpak/installations.d` adds.
pub fn installations() -> Vec<PathBuf> {
    let mut out = own_installations(|k| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    });
    out.extend(added_installations().into_iter().map(|a| a.path));
    out
}

/// One that `flatpak --installation=ID` names, from `/etc/flatpak/installations.d`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Added {
    pub id: String,
    pub path: PathBuf,
    pub display_name: Option<String>,
}

pub fn added_installations() -> Vec<Added> {
    added_in(Path::new("/etc/flatpak/installations.d"))
}

/// The installations the regular `*.conf` files in `dir` add, as Flatpak reads them: in file name
/// order, each id once (the first wins), and none under an id Flatpak keeps for itself.
fn added_in(dir: &Path) -> Vec<Added> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut confs: Vec<PathBuf> = (entries.flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "conf") && p.is_file())
        .collect();
    confs.sort();
    let mut out: Vec<Added> = Vec::new();
    for a in (confs.iter())
        .filter_map(|c| std::fs::read_to_string(c).ok())
        .flat_map(|t| added(&t))
    {
        if good_id(&a.id) && !out.iter().any(|o| o.id == a.id) {
            out.push(a);
        }
    }
    out
}

/// Flatpak's rule for an added installation's id: ASCII, at most 80 bytes, no space, `/` or
/// newline, and none of the ids it gives its own installations.
fn good_id(id: &str) -> bool {
    !["", "user", "default", "system"].contains(&id)
        && id.is_ascii()
        && id.len() <= 80
        && !id.contains([' ', '/', '\n'])
}

/// The system and user installations, which `FLATPAK_SYSTEM_DIR` and `FLATPAK_USER_DIR` move as
/// they move Flatpak's; `var` reads the environment.
fn own_installations(var: impl Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let system = var("FLATPAK_SYSTEM_DIR").unwrap_or_else(|| "/var/lib/flatpak".into());
    let user =
        var("FLATPAK_USER_DIR").or_else(|| reprisexdg::data_home().map(|d| d.join("flatpak")));
    std::iter::once(system).chain(user).collect()
}

/// Each `[Installation "ID"]` group with a `Path` in an `installations.d` file.
fn added(conf: &str) -> Vec<Added> {
    let ids = (conf.lines()).filter_map(|l| {
        l.trim()
            .strip_prefix("[Installation \"")?
            .strip_suffix("\"]")
    });
    ids.filter_map(|id| {
        let group = format!("Installation \"{id}\"");
        Some(Added {
            id: id.to_string(),
            path: PathBuf::from(value(conf, &group, "Path")?),
            display_name: value(conf, &group, "DisplayName").map(str::to_string),
        })
    })
    .collect()
}

fn value<'a>(text: &'a str, group: &str, key: &str) -> Option<&'a str> {
    let mut at = "";
    for line in text.lines().map(str::trim) {
        if let Some(g) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            at = g;
        } else if at == group
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim());
        }
    }
    None
}

/// Those whose sandbox may open a Wayland connection, by id, sorted and each once.
pub fn wayland_apps(installations: &[PathBuf]) -> Vec<String> {
    let mut out: Vec<String> = installations
        .iter()
        .filter_map(|i| std::fs::read_dir(i.join("app")).ok())
        .flat_map(|d| d.flatten())
        .filter_map(|e| wayland_app(&e.path()))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The app installed in `dir` (`<installation>/app/<id>`) when its metadata names it by that id
/// and gives it a Wayland socket.
fn wayland_app(dir: &Path) -> Option<String> {
    let id = dir.file_name()?.to_str().filter(|id| valid_app_id(id))?;
    let text = std::fs::read_to_string(dir.join("current/active/metadata")).ok()?;
    let sockets = value(&text, "Context", "sockets").unwrap_or("");
    let wayland = sockets.split(';').any(|s| s.trim() == "wayland");
    (wayland && value(&text, "Application", "name") == Some(id)).then(|| id.to_string())
}

/// Flatpak's app id rules: at most 255 bytes, three or more dot-separated elements of ASCII
/// letters, digits, `_` and `-`, each starting with a letter or `_`. So an id never reads as an
/// option on `flatpak`'s command line.
pub fn valid_app_id(id: &str) -> bool {
    let elements = id.split('.');
    id.len() <= 255
        && elements.clone().count() >= 3
        && elements.into_iter().all(|e| {
            e.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && e.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatpak_writes_plain_english_in_utf8() {
        let cmd = command(Path::new("flatpak"));
        let env = |k: &str| (cmd.get_envs().find(|(n, _)| *n == k)).map(|(_, v)| v);
        assert_eq!(env("LC_ALL"), Some(Some("C.UTF-8".as_ref())));
        assert_eq!(env("LANGUAGE"), Some(None), "it would pick a translation");
        assert_eq!(env("FLATPAK_FANCY_OUTPUT"), Some(Some("0".as_ref())));
    }

    #[test]
    fn the_app_is_named_in_the_application_group() {
        let info =
            "[Application]\nname=org.example.Sync\nruntime=runtime/x\n\n[Instance]\nname=other\n";
        assert_eq!(app_of_info(info).as_deref(), Some("org.example.Sync"));
        assert_eq!(app_of_info("[Instance]\nname=x\n"), None);
    }

    fn install(root: &Path, id: &str, metadata: &str) {
        let dir = root.join("app").join(id).join("x86_64/stable/active");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("metadata"), metadata).unwrap();
        let current = root.join("app").join(id).join("current");
        std::os::unix::fs::symlink("x86_64/stable", current).unwrap();
    }

    #[test]
    fn the_apps_with_a_wayland_socket_are_listed_from_every_installation() {
        let system = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        let app = |id: &str, sockets: &str| {
            format!("[Application]\nname={id}\nruntime=r\n\n[Context]\nsockets={sockets}\n")
        };
        install(
            system.path(),
            "org.example.Pass",
            &app("org.example.Pass", "x11;wayland;"),
        );
        install(
            system.path(),
            "org.example.Old",
            &app("org.example.Old", "x11;"),
        );
        install(
            user.path(),
            "org.example.Notes",
            &app("org.example.Notes", "wayland"),
        );
        install(
            user.path(),
            "org.example.Pass",
            &app("org.example.Pass", "wayland;"),
        );
        install(
            system.path(),
            "org.example.Bare",
            "[Application]\nname=org.example.Bare\n",
        );
        let missing = system.path().join("no-such-installation");
        assert_eq!(
            wayland_apps(&[system.path().into(), user.path().into(), missing]),
            ["org.example.Notes", "org.example.Pass"]
        );
    }

    #[test]
    fn an_app_is_listed_only_under_the_valid_id_its_metadata_names() {
        let root = tempfile::tempdir().unwrap();
        let app =
            |name: &str| format!("[Application]\nname={name}\n\n[Context]\nsockets=wayland;\n");
        install(root.path(), "org.example.Fake", &app("org.example.Pass"));
        install(root.path(), "example", &app("example"));
        install(root.path(), "org.2example.App", &app("org.2example.App"));
        install(root.path(), "org.example.Notes", &app("org.example.Notes"));
        assert_eq!(wayland_apps(&[root.path().into()]), ["org.example.Notes"]);
    }

    #[test]
    fn only_regular_conf_files_add_installations_each_id_once_and_none_flatpak_keeps() {
        let dir = tempfile::tempdir().unwrap();
        let conf = |id: &str, path: &str| format!("[Installation \"{id}\"]\nPath={path}\n");
        let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        write("a.conf", &conf("extra", "/srv/a"));
        write(
            "b.conf",
            &(conf("extra", "/srv/b") + &conf("default", "/srv/d")),
        );
        write("c.conf", &conf("bad id", "/srv/c"));
        write("d.conf.bak", &conf("backup", "/srv/bak"));
        write("e.conf.d", "");
        std::fs::create_dir(dir.path().join("f.conf")).unwrap();
        write("g.conf", &conf("second", "/srv/g"));
        let ids: Vec<(String, PathBuf)> = (added_in(dir.path()).into_iter())
            .map(|a| (a.id, a.path))
            .collect();
        assert_eq!(
            ids,
            [
                ("extra".into(), "/srv/a".into()),
                ("second".into(), "/srv/g".into())
            ]
        );
    }

    #[test]
    fn an_installations_d_file_adds_each_installation_by_id_path_and_name() {
        let conf = "[Installation \"extra\"]\nPath=/run/media/extra/flatpak\nDisplayName=Extra\n\n\
                    [Other]\nPath=/nope\n\n\
                    [Installation \"bare\"]\nPath=/srv/flatpak\n\n\
                    [Installation \"nowhere\"]\nDisplayName=No path\n";
        assert_eq!(
            added(conf),
            [
                Added {
                    id: "extra".into(),
                    path: "/run/media/extra/flatpak".into(),
                    display_name: Some("Extra".into()),
                },
                Added {
                    id: "bare".into(),
                    path: "/srv/flatpak".into(),
                    display_name: None,
                },
            ]
        );
    }

    #[test]
    fn the_flatpak_dir_variables_move_the_system_and_user_installations() {
        let moved = own_installations(|k| match k {
            "FLATPAK_SYSTEM_DIR" => Some("/srv/flatpak".into()),
            "FLATPAK_USER_DIR" => Some("/data/user-flatpak".into()),
            _ => None,
        });
        assert_eq!(
            moved,
            [
                PathBuf::from("/srv/flatpak"),
                PathBuf::from("/data/user-flatpak")
            ]
        );
        assert_eq!(
            own_installations(|_| None).first(),
            Some(&PathBuf::from("/var/lib/flatpak"))
        );
    }

    #[test]
    fn a_process_outside_a_sandbox_has_no_app() {
        assert_eq!(app_of_pid(std::process::id()), None);
    }
}
