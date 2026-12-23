//! What uninstalls a program: the Flatpak installation that exports its desktop file, the
//! system's packages through PackageKit, or deleting a launcher an app installed.

use std::path::{Path, PathBuf};

/// A Flatpak installation Reprise installs into and removes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installation {
    System,
    User,
}

impl Installation {
    /// The `flatpak` option that picks it.
    pub fn flag(self) -> &'static str {
        match self {
            Installation::System => "--system",
            Installation::User => "--user",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remover {
    /// A Flatpak app exported by this installation.
    Flatpak(Installation),
    /// A desktop file snapd wrote for a snap ([`snap_name`]).
    Snap,
    /// A desktop file in a system data directory, which an installed package may own.
    Package,
    /// A launcher an app installed through the DynamicLauncher portal ([`remove_launcher`]).
    Launcher,
    /// The user's own entry, or one from another Flatpak installation.
    None,
}

/// Where snapd writes the desktop files of the snaps' programs.
pub const SNAP_APPS: &str = "/var/lib/snapd/desktop/applications";

/// Where xdg-desktop-portal keeps the launchers and icons apps install, under the user's data
/// directory. Each launcher is linked into the user's `applications` folder.
const PORTAL_APPS: &str = "xdg-desktop-portal/applications";
const PORTAL_ICONS: &str = "xdg-desktop-portal/icons";

fn data_home() -> Option<PathBuf> {
    crate::apps::user_applications_dir().and_then(|d| d.parent().map(Into::into))
}

/// What removes the program whose desktop file is `file`, from where the file is.
pub fn remover_of(file: &Path) -> Remover {
    remover_among(file, &crate::flatpak::installations())
}

/// [`remover_of`] with [`crate::flatpak::installations`] read once by the caller, for many files.
pub fn remover_among(file: &Path, installs: &[PathBuf]) -> Remover {
    let target = std::fs::read_link(file)
        .ok()
        .map(|t| lexical(&file.parent().unwrap_or(Path::new("/")).join(t)));
    remover_in(file, target.as_deref(), installs, data_home().as_deref())
}

/// [`remover_of`] for `file` linking to `target`, with `installs` as
/// [`crate::flatpak::installations`] lists them (the system installation, the user's, then any
/// others) and the user's data directory.
fn remover_in(
    file: &Path,
    target: Option<&Path>,
    installs: &[PathBuf],
    data_home: Option<&Path>,
) -> Remover {
    let exports = |i: &PathBuf| i.join("exports");
    if let Some(i) = installs.iter().position(|i| file.starts_with(exports(i))) {
        return match i {
            0 => Remover::Flatpak(Installation::System),
            1 => Remover::Flatpak(Installation::User),
            _ => Remover::None,
        };
    }
    if let Some(h) = data_home {
        let launchers = h.join(PORTAL_APPS);
        if file.starts_with(&launchers) || target.is_some_and(|t| t.starts_with(&launchers)) {
            return Remover::Launcher;
        }
        if file.starts_with(h) {
            return Remover::None;
        }
    }
    if file.starts_with(SNAP_APPS) {
        return Remover::Snap;
    }
    Remover::Package
}

/// [`remover_among`] for a file below a folder reached through a link, which it never reads: the
/// mount there may stop answering.
pub fn remover_unread(file: &Path, installs: &[PathBuf]) -> Remover {
    remover_in(file, None, installs, data_home().as_deref())
}

/// `path` with its `.` and `..` resolved without reading the file system.
pub(crate) fn lexical(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// Delete the portal-installed launcher whose desktop file is `file` (its link in the user's
/// `applications` folder or the entry itself): the link, the entry and the icon the portal saved
/// for it, as xdg-desktop-portal's own Uninstall does.
pub fn remove_launcher(file: &Path) -> std::io::Result<()> {
    let home = data_home().ok_or_else(|| std::io::Error::other("no home directory"))?;
    remove_launcher_in(file, &home)
}

fn remove_launcher_in(file: &Path, data_home: &Path) -> std::io::Result<()> {
    let id = file
        .file_name()
        .ok_or_else(|| std::io::Error::other("no file name"))?;
    let entry = data_home.join(PORTAL_APPS).join(id);
    let link = data_home.join("applications").join(id);
    let gone = |r: std::io::Result<()>| match r {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r,
    };
    if link.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
        gone(std::fs::remove_file(&link))?;
    }
    let icon = crate::apps::read_desktop_file(&entry)
        .ok()
        .and_then(|text| {
            let kv = crate::apps::desktop_entry_kv(&text);
            kv.get("Icon").map(|v| PathBuf::from(v.as_ref()))
        });
    gone(std::fs::remove_file(&entry))?;
    match icon.map(|i| lexical(&i)) {
        Some(i) if i.starts_with(data_home.join(PORTAL_ICONS)) => gone(std::fs::remove_file(i)),
        _ => Ok(()),
    }
}

/// The instance name of the snap whose desktop file is `file` with contents `text`: the
/// `X-SnapInstanceName` key snapd adds, else the file name up to its `_`. None when that is no
/// snap name.
pub fn snap_name(text: &str, file: &Path) -> Option<String> {
    let kv = crate::apps::desktop_entry_kv(text);
    let name = match kv.get("X-SnapInstanceName").map(|v| v.trim()) {
        Some(n) if !n.is_empty() => n.to_string(),
        // snapd writes the `_` of an instance name as `+` here.
        _ => (file.file_stem()?.to_str()?.split_once('_')?.0).replacen('+', "_", 1),
    };
    let (snap, key) = name.split_once('_').unwrap_or((&name, "0"));
    let plain = |s: &str| {
        !s.is_empty() && (s.bytes()).all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    };
    (snap.split('-').all(plain) && plain(key)).then_some(name)
}

/// The id of the Flatpak app that exports desktop file `file` with contents `text`: the
/// `X-Flatpak` key Flatpak adds on export, else the file's name. None when that is no valid app
/// id ([`crate::flatpak::valid_app_id`]).
pub fn flatpak_app(text: &str, file: &Path) -> Option<String> {
    let kv = crate::apps::desktop_entry_kv(text);
    let id = match kv.get("X-Flatpak").map(|v| v.trim()) {
        Some(id) if !id.is_empty() => id.to_string(),
        _ => file.file_stem()?.to_str()?.to_string(),
    };
    crate::flatpak::valid_app_id(&id).then_some(id)
}

/// A `.flatpakref` file: the app it installs and the repository it comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatpakRef {
    pub id: String,
    /// Its `Title` as one short line, else the id.
    pub title: String,
    pub branch: String,
    /// The repository's address.
    pub url: String,
    /// The key the repository signs with, in base64.
    pub gpg_key: String,
    /// `RuntimeRepo`: the `.flatpakrepo` the runtime comes from, empty when it names none.
    pub runtime_repo: String,
}

const TITLE_CHARS: usize = 60;

/// Why a `.flatpakref` is not installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadRef {
    /// Not a `.flatpakref`, or one Flatpak could read other values from.
    Unreadable,
    /// It names a runtime, which every program that takes extensions of its name would load.
    Runtime,
    /// A repository's address is not a plain `https://` one ([`source_host`]).
    Address,
    /// It has no key, so Flatpak would not check what the repository sends.
    Unsigned,
}

impl FlatpakRef {
    /// A `.flatpakref` with these values and no `RuntimeRepo`.
    pub fn text(&self) -> String {
        let mut text = format!(
            "[Flatpak Ref]\nName={}\nUrl={}\nGPGKey={}\n",
            self.id, self.url, self.gpg_key
        );
        if !self.branch.is_empty() {
            text.push_str(&format!("Branch={}\n", self.branch));
        }
        text
    }
}

/// The `[Flatpak Ref]` group of `text`. The group and its keys appear once, and no value Flatpak
/// acts on holds an escape or a control character, so the values shown are the ones it reads.
pub fn flatpak_ref(text: &str) -> Result<FlatpakRef, BadRef> {
    let kv = reprisexdg::keyfile::sole_group(text, "[Flatpak Ref]").ok_or(BadRef::Unreadable)?;
    let get = |k: &str| kv.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
    let r = FlatpakRef {
        title: Some(crate::names::shown_line(&get("Title"), TITLE_CHARS))
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| get("Name")),
        id: get("Name"),
        branch: get("Branch"),
        url: get("Url"),
        gpg_key: get("GPGKey"),
        runtime_repo: get("RuntimeRepo"),
    };
    let branch_ok = |c: u8| c.is_ascii_alphanumeric() || b"._-".contains(&c);
    if !crate::flatpak::valid_app_id(&r.id) || !r.branch.bytes().all(branch_ok) {
        return Err(BadRef::Unreadable);
    }
    if !matches!(get("IsRuntime").as_str(), "" | "false" | "0") {
        return Err(BadRef::Runtime);
    }
    if source_host(&r.url).is_none()
        || !(r.runtime_repo.is_empty() || source_host(&r.runtime_repo).is_some())
    {
        return Err(BadRef::Address);
    }
    if !is_key(&r.gpg_key) {
        return Err(BadRef::Unsigned);
    }
    Ok(r)
}

/// The repository address in the `.flatpakrepo` file `text`; None when it is not a plain
/// `https://` one, there is no key to check what it sends with, or a key repeats.
pub fn flatpak_repo(text: &str) -> Option<String> {
    let kv = reprisexdg::keyfile::sole_group(text, "[Flatpak Repo]")?;
    let url = kv.get("Url")?.trim();
    (source_host(url).is_some() && is_key(kv.get("GPGKey")?.trim())).then(|| url.to_string())
}

fn is_key(base64: &str) -> bool {
    !base64.is_empty() && (base64.bytes()).all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
}

/// The host, with its port, of the software source at `url`: an `https://` address with a plain
/// ASCII host and no user name, white space or escapes, so that what is shown is where it goes.
pub fn source_host(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let host = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let plain = |b: u8| b.is_ascii_alphanumeric() || b".-:".contains(&b);
    let ok = host.starts_with(|c: char| c.is_ascii_alphanumeric())
        && host.bytes().all(plain)
        && url.bytes().all(|b| b.is_ascii_graphic() && b != b'\\');
    ok.then_some(host)
}

/// Whether the `flatpak` program is on `PATH`.
pub fn flatpak_present() -> bool {
    crate::autostart::find_program("flatpak").is_some()
}

/// Whether the system bus can start PackageKit: its service file is in a directory the bus
/// reads.
pub fn packagekit_present() -> bool {
    [
        "/usr/local/share/dbus-1/system-services",
        "/usr/share/dbus-1/system-services",
        "/lib/dbus-1/system-services",
    ]
    .iter()
    .any(|d| {
        Path::new(d)
            .join("org.freedesktop.PackageKit.service")
            .is_file()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installs() -> Vec<PathBuf> {
        vec![
            "/var/lib/flatpak".into(),
            "/home/u/.local/share/flatpak".into(),
            "/opt/extra".into(),
        ]
    }

    #[test]
    fn an_exported_file_names_its_installation() {
        let r = |p: &str| {
            remover_in(
                Path::new(p),
                None,
                &installs(),
                Some(Path::new("/home/u/.local/share")),
            )
        };
        assert_eq!(
            r("/var/lib/flatpak/exports/share/applications/org.example.App.desktop"),
            Remover::Flatpak(Installation::System)
        );
        assert_eq!(
            r("/home/u/.local/share/flatpak/exports/share/applications/org.example.App.desktop"),
            Remover::Flatpak(Installation::User)
        );
        assert_eq!(
            r("/opt/extra/exports/share/applications/org.example.App.desktop"),
            Remover::None,
            "another installation"
        );
    }

    #[test]
    fn a_system_file_may_be_a_package_and_the_users_own_is_not() {
        let home = Some(Path::new("/home/u/.local/share"));
        let r = |p: &str| remover_in(Path::new(p), None, &installs(), home);
        assert_eq!(r("/usr/share/applications/foot.desktop"), Remover::Package);
        assert_eq!(
            r("/var/lib/snapd/desktop/applications/calc_calc.desktop"),
            Remover::Snap
        );
        assert_eq!(
            r("/usr/local/share/applications/x.desktop"),
            Remover::Package
        );
        assert_eq!(
            r("/home/u/.local/share/applications/mine.desktop"),
            Remover::None
        );
    }

    #[test]
    fn a_portal_launcher_is_its_link_or_entry() {
        let home = Some(Path::new("/home/u/.local/share"));
        let link = Path::new("/home/u/.local/share/applications/org.example.Web.app.desktop");
        let target = lexical(Path::new(
            "/home/u/.local/share/applications/../xdg-desktop-portal/applications/org.example.Web.app.desktop",
        ));
        let r = |f: &Path, t: Option<&Path>| remover_in(f, t, &installs(), home);
        assert_eq!(r(link, Some(&target)), Remover::Launcher);
        assert_eq!(r(&target, None), Remover::Launcher);
        let elsewhere = Path::new("/home/u/notes/mine.desktop");
        assert_eq!(
            r(link, Some(elsewhere)),
            Remover::None,
            "a link of the user's own"
        );
    }

    #[test]
    fn removing_a_launcher_deletes_its_link_entry_and_saved_icon() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let id = "org.example.Web.app.desktop";
        let apps = home.join("applications");
        let entries = home.join(PORTAL_APPS);
        let icons = home.join(PORTAL_ICONS).join("128x128");
        for d in [&apps, &entries, &icons] {
            std::fs::create_dir_all(d).unwrap();
        }
        let icon = icons.join("org.example.Web.app.png");
        std::fs::write(&icon, b"png").unwrap();
        let entry = entries.join(id);
        let text = format!("[Desktop Entry]\nName=Web\nIcon={}\n", icon.display());
        std::fs::write(&entry, text).unwrap();
        let link = apps.join(id);
        std::os::unix::fs::symlink(format!("../{PORTAL_APPS}/{id}"), &link).unwrap();
        let theirs = home.join("theirs.png");
        std::fs::write(&theirs, b"png").unwrap();

        remove_launcher_in(&link, home).unwrap();
        assert!(link.symlink_metadata().is_err(), "link removed");
        assert!(!entry.exists(), "entry removed");
        assert!(!icon.exists(), "saved icon removed");

        std::fs::write(
            &entry,
            format!("[Desktop Entry]\nIcon={}\n", theirs.display()),
        )
        .unwrap();
        remove_launcher_in(&entry, home).unwrap();
        assert!(theirs.exists(), "an icon outside the portal's folder stays");
        assert!(remove_launcher_in(&entry, home).is_ok(), "already gone");
    }

    const REF: &str = "[Flatpak Ref]\nName=org.example.Pinball\nUrl=https://dl.example.org/repo/\n\
                       GPGKey=a2V5a2V5a2V5\n";

    #[test]
    fn a_flatpakref_names_its_app_branch_and_repository() {
        let text = format!(
            "{REF}Branch=stable\nTitle=Pinball\nIsRuntime=false\n\
             RuntimeRepo=https://dl.flathub.org/repo/flathub.flatpakrepo\n"
        );
        let r = flatpak_ref(&text).unwrap();
        assert_eq!(
            r,
            FlatpakRef {
                id: "org.example.Pinball".into(),
                title: "Pinball".into(),
                branch: "stable".into(),
                url: "https://dl.example.org/repo/".into(),
                gpg_key: "a2V5a2V5a2V5".into(),
                runtime_repo: "https://dl.flathub.org/repo/flathub.flatpakrepo".into(),
            }
        );
        let bare = flatpak_ref(REF).unwrap();
        assert_eq!(bare.title, "org.example.Pinball");
        assert_eq!(bare.runtime_repo, "");
        assert_eq!(flatpak_ref(&bare.text()), Ok(bare));
        for name in ["", "--help", "org.example"] {
            let text = REF.replace("org.example.Pinball", name);
            assert_eq!(flatpak_ref(&text), Err(BadRef::Unreadable), "{name:?}");
        }
    }

    #[test]
    fn a_flatpakref_with_a_repeated_key_is_refused() {
        for extra in [
            "Name=org.example.Other\n",
            "Url=https://other.example/repo/\n",
            "\n[Flatpak Ref]\nBranch=master\n",
            "\u{a0}[x]=y\nName=org.example.Other\nUrl=https://other.example/repo/\n",
            "\u{2003}[x]=y\nName=org.example.Other\n",
            "\u{3000}[x]=y\nName=org.example.Other\n",
            "\u{85}[x]=y\nName=org.example.Other\n",
        ] {
            assert_eq!(
                flatpak_ref(&format!("{REF}{extra}")),
                Err(BadRef::Unreadable),
                "{extra:?}"
            );
        }
    }

    #[test]
    fn a_flatpakref_that_is_unsigned_or_no_app_or_not_https_is_refused() {
        let with = |from: &str, to: &str| flatpak_ref(&REF.replace(from, to));
        assert_eq!(with("GPGKey=a2V5a2V5a2V5\n", ""), Err(BadRef::Unsigned));
        assert_eq!(
            flatpak_ref(&format!("{REF}IsRuntime=true\n")),
            Err(BadRef::Runtime)
        );
        assert_eq!(with("https://", "http://"), Err(BadRef::Address));
        for repo in ["file:///home/u/x.flatpakrepo", "http://dl.example.org/x"] {
            assert_eq!(
                flatpak_ref(&format!("{REF}RuntimeRepo={repo}\n")),
                Err(BadRef::Address),
                "{repo}"
            );
        }
    }

    #[test]
    fn a_source_is_shown_only_where_its_address_really_goes() {
        assert_eq!(
            source_host("https://dl.flathub.org/repo/"),
            Some("dl.flathub.org")
        );
        assert_eq!(
            source_host("https://a.example:8443"),
            Some("a.example:8443")
        );
        for bad in [
            "https://dl.flathub.org@evil.example/",
            "https://dl.flathub.org\\@evil.example/",
            "https://dl.flathub.org /",
            "https://dl.flathub.org/\nx",
            "https://dl.flаthub.org/",
            "https://",
            "http://dl.flathub.org/",
        ] {
            assert_eq!(source_host(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_flatpakrepo_needs_an_https_address_and_a_key() {
        let repo = "[Flatpak Repo]\nUrl=https://dl.example.org/repo/\nGPGKey=a2V5\n";
        assert_eq!(
            flatpak_repo(repo).as_deref(),
            Some("https://dl.example.org/repo/")
        );
        assert_eq!(flatpak_repo(&repo.replace("https", "http")), None);
        assert_eq!(flatpak_repo(&repo.replace("GPGKey", "Key")), None);
        assert_eq!(
            flatpak_repo(&format!("{repo}Url=https://b.example/\n")),
            None
        );
    }

    #[test]
    fn a_snap_is_named_by_its_key_else_by_its_file() {
        let name = |key: &str, file: &str| {
            let text = format!("[Desktop Entry]\nName=Calc\n{key}");
            snap_name(&text, &Path::new(SNAP_APPS).join(file))
        };
        let key = "X-SnapInstanceName=gnome-characters\n";
        assert_eq!(
            name(key, "org.gnome.Characters.desktop").as_deref(),
            Some("gnome-characters")
        );
        assert_eq!(name("", "calc_calc.desktop").as_deref(), Some("calc"));
        assert_eq!(
            name("", "calc+two_calc.desktop").as_deref(),
            Some("calc_two")
        );
        assert_eq!(name("", "org.gnome.Characters.desktop"), None);
        for bad in ["../changes", "Calc", "calc?x=1", "-calc", "calc_", "a_b_c"] {
            let key = format!("X-SnapInstanceName={bad}\n");
            assert_eq!(name(&key, "calc_calc.desktop"), None, "{bad}");
        }
    }

    #[test]
    fn a_flatpakref_title_is_one_short_line_without_hidden_characters() {
        let title = |t: &str| flatpak_ref(&format!("{REF}Title={t}\n")).unwrap().title;
        let id = flatpak_ref(REF).unwrap().id;
        assert_eq!(title("Fire\u{202e}fox\u{200b}"), "Firefox");
        assert_eq!(title("\u{202e}\u{2066}"), id);
        assert_eq!(title(&"a".repeat(500)).chars().count(), TITLE_CHARS);
    }

    #[test]
    fn the_flatpak_key_names_the_app_over_the_file() {
        let file =
            Path::new("/var/lib/flatpak/exports/share/applications/org.example.App.Tool.desktop");
        let text = "[Desktop Entry]\nName=Tool\nX-Flatpak=org.example.App\n";
        assert_eq!(flatpak_app(text, file).as_deref(), Some("org.example.App"));
        assert_eq!(
            flatpak_app("[Desktop Entry]\nName=Tool\n", file).as_deref(),
            Some("org.example.App.Tool")
        );
    }

    #[test]
    fn a_flatpak_app_id_that_is_not_one_is_refused() {
        let file = Path::new("/var/lib/flatpak/exports/share/applications/org.example.App.desktop");
        for bad in [
            "--system",
            "-v.x.y",
            "org.example",
            "org..App",
            "org.example.App;rm",
        ] {
            let text = format!("[Desktop Entry]\nName=Tool\nX-Flatpak={bad}\n");
            assert_eq!(flatpak_app(&text, file), None, "X-Flatpak={bad}");
        }
        let dashed = Path::new("/var/lib/flatpak/exports/share/applications/--user.desktop");
        assert_eq!(
            flatpak_app("[Desktop Entry]\nName=Tool\n", dashed),
            None,
            "file --user"
        );
    }
}
