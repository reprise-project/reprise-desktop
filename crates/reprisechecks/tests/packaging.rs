//! What a package needs and no build tells: the programs and entries it holds, the files under /etc
//! it keeps, the packages CI installs, what an upgrade restarts and a removal ends, the notices,
//! the .deb's password stacks and the time zone rule. package() installs whole folders, so a new
//! file needs no line.

use std::collections::BTreeSet;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn pkgbuild() -> String {
    std::fs::read_to_string(root().join("packaging/arch/PKGBUILD")).expect("PKGBUILD reads")
}

fn desktop_entries() -> BTreeSet<String> {
    std::fs::read_dir(root().join("data/apps"))
        .expect("data/apps lists")
        .filter_map(|e| {
            let name = e.expect("data/apps entry").file_name().into_string().ok()?;
            reprisefs::apps::DesktopId::from_file_name(&name).map(|d| d.stem().to_string())
        })
        .collect()
}

#[test]
fn every_program_has_its_desktop_entry() {
    let others = ["org.reprise.RemoteDesktop", "reprise-install", "reprise-uninstall"];
    let programs = reprisefs::multicall::PROGRAMS.into_iter().chain(others);
    assert_eq!(desktop_entries(), programs.map(String::from).collect());
}

#[test]
fn a_program_outside_reprise_apps_is_built_and_installed_on_its_own() {
    let text = pkgbuild();
    let built: Vec<&str> = text.split(" -p ").filter_map(|w| w.split_whitespace().next()).collect();
    let installed: Vec<&str> =
        function(&text, "package").split(['{', ',', '}']).map(|w| w.trim_matches('-')).collect();
    for folder in file_names("crates/apps").iter().filter(|f| *f != "reprise-apps") {
        let name = format!("reprise-{folder}");
        if reprisefs::multicall::PROGRAMS.contains(&name.as_str()) {
            continue;
        }
        assert!(built.contains(&name.as_str()), "build() names {name} with -p");
        assert!(installed.contains(&folder.as_str()), "package() installs {name}");
    }
}

/// The entries whose program opens no window when started: a launcher's activation token would
/// never be used and its busy cursor never end.
const NO_WINDOW_AT_START: [&str; 8] = [
    "org.reprise.RemoteDesktop",
    "reprise-drives",
    "reprise-magnifier",
    "reprise-netagent",
    "reprise-phone",
    "reprise-polkit",
    "reprise-screenrecorder",
    "reprise-screenshot",
];

#[test]
fn every_entry_is_reprises_alone_and_asks_for_startup_notification_when_it_opens_a_window() {
    // repriseapp presents `XDG_ACTIVATION_TOKEN` for a program's first window.
    for e in desktop_entries() {
        let text = std::fs::read_to_string(root().join(format!("data/apps/{e}.desktop"))).unwrap();
        // Its windows have no frame on a desktop that leaves the drawing of frames to programs.
        assert!(text.lines().any(|l| l == "OnlyShowIn=reprise;"), "{e} shows on other desktops");
        assert!(!text.contains("\nMimeType="), "{e} is offered for files on other desktops");
        let notify = text.lines().any(|l| l == "StartupNotify=true");
        assert_eq!(
            notify,
            !NO_WINDOW_AT_START.contains(&e.as_str()),
            "{e}: StartupNotify=true exactly when its program opens a window at start"
        );
        if !notify {
            continue;
        }
        let program = text
            .lines()
            .find_map(|l| l.strip_prefix("Exec="))
            .and_then(|x| x.split(' ').next())
            .unwrap_or_else(|| panic!("{e} has an Exec line"));
        let manifest = std::fs::read_dir(root().join("crates/apps"))
            .unwrap()
            .map(|d| d.unwrap().path().join("Cargo.toml"))
            .filter_map(|p| std::fs::read_to_string(p).ok())
            .find(|t| t.lines().any(|l| l == format!("name = \"{program}\"")))
            .unwrap_or_else(|| panic!("{e}: {program} is a crate under crates/apps"));
        assert!(
            manifest.lines().any(|l| l.starts_with("repriseapp")),
            "{e}: {program} depends on repriseapp"
        );
    }
}

/// The entries of the PKGBUILD array `key`, version bounds left off.
fn deps(pkgbuild: &str, key: &str) -> Vec<String> {
    let head = format!("\n{key}=(");
    let at = (pkgbuild.find(&head)).unwrap_or_else(|| panic!("the PKGBUILD sets {key}"));
    let rest = &pkgbuild[at + head.len()..];
    let body = &rest[..rest.find(')').unwrap_or_else(|| panic!("{key} closes"))];
    (body.split_whitespace())
        .map(|w| w.trim_matches('\'').split(['<', '>', '=']).next().unwrap())
        .map(|name| if name == "cargo" { "rust" } else { name }.to_string())
        .collect()
}

#[test]
fn ci_installs_every_pkgbuild_dependency() {
    let list = std::fs::read_to_string(root().join(".github/ci-image/packages")).unwrap();
    let installed: Vec<&str> = list.split_whitespace().collect();
    let text = pkgbuild();
    for dep in deps(&text, "depends")
        .into_iter()
        .chain(deps(&text, "makedepends"))
        // A soname entry is provided by the package listed beside it.
        .filter(|dep| !dep.ends_with(".so"))
    {
        assert!(installed.contains(&dep.as_str()), "CI installs the PKGBUILD's {dep}");
    }
}

#[test]
fn an_upgrade_keeps_every_edited_file_under_etc() {
    let text = pkgbuild();
    let last = function(&text, "package").lines().last().map(str::trim);
    assert_eq!(last, Some(r#"mapfile -t backup < <(cd "$pkgdir" && find etc -type f)"#));
}

#[test]
fn no_activation_file_answers_for_another_desktops_program() {
    for name in file_names("data/dbus-1/services") {
        let text =
            std::fs::read_to_string(root().join("data/dbus-1/services").join(&name)).unwrap();
        let offered = text.lines().find_map(|l| l.strip_prefix("Name=")).unwrap();
        assert!(
            offered.starts_with("org.reprise.")
                || offered == "org.freedesktop.impl.portal.desktop.reprise",
            "{name} offers {offered}"
        );
    }
}

#[test]
fn a_build_from_a_clone_enters_the_folder_its_source_extracts_into() {
    let text = pkgbuild();
    assert!(text.contains(r#"source=("reprise::git+"#) && text.contains(":-$srcdir/reprise}"));
}

fn file_names(dir: &str) -> BTreeSet<String> {
    std::fs::read_dir(root().join(dir))
        .unwrap_or_else(|e| panic!("{dir} lists: {e}"))
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect()
}

fn quoted(js: &str) -> BTreeSet<&str> {
    js.split('"').skip(1).step_by(2).collect()
}

#[test]
fn the_time_zone_rule_allows_only_set_timezone_to_local_active_admins() {
    let rule =
        std::fs::read_to_string(root().join("data/polkit-1/rules.d/50-reprise-timezone.rules"))
            .unwrap();
    let code: String =
        (rule.lines()).filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    assert_eq!(
        quoted(&code),
        ["admin", "org.freedesktop.timedate1.set-timezone", "sudo", "wheel"].into()
    );
    assert_eq!(code.matches("action.id").count(), 1);
    assert_eq!(
        code.matches("isInGroup(").count(),
        3,
        "group checks for wheel, sudo and admin only"
    );
    assert!(code.contains("subject.local && subject.active"));
    let results: BTreeSet<&str> = (code.split("polkit.Result.").skip(1))
        .map(|r| r.split(|c: char| !c.is_ascii_alphabetic()).next().unwrap())
        .collect();
    assert_eq!(results, ["YES"].into());
}

#[test]
fn the_deb_postinst_applies_every_sysusers_and_tmpfiles_file() {
    let postinst = std::fs::read_to_string(root().join("packaging/deb/postinst")).unwrap();
    for (dir, command) in
        [("data/sysusers.d", "systemd-sysusers"), ("data/tmpfiles.d", "systemd-tmpfiles --create")]
    {
        for name in file_names(dir) {
            let line = format!("{command} {name}");
            assert!(
                postinst.lines().any(|l| l.trim() == line),
                "packaging/deb/postinst runs {line}"
            );
        }
    }
}

const FRONT_RESTART: &str = "systemctl try-restart reprise-login-rdp.service";

#[test]
fn an_upgrade_restarts_a_running_remote_desktop_front() {
    // A hand-over replays its accept in the session's reprise-rdp: both must be of one build.
    let postinst = std::fs::read_to_string(root().join("packaging/deb/postinst")).unwrap();
    let line = format!(r#"[ -n "$2" ] && {FRONT_RESTART} || true"#);
    assert!(
        postinst.lines().any(|l| l.trim() == line),
        "packaging/deb/postinst runs {line} on an upgrade"
    );

    let script = "reprise.install";
    let hook = std::fs::read_to_string(root().join("packaging/arch").join(script))
        .expect("packaging/arch/reprise.install reads");
    assert!(
        function(&hook, "post_upgrade").lines().any(|l| l.trim() == FRONT_RESTART),
        "packaging/arch/{script} runs {FRONT_RESTART} in post_upgrade()"
    );
    let line = format!("install={script}");
    assert!(pkgbuild().lines().any(|l| l == line), "the PKGBUILD sets {line}");
    let build = std::fs::read_to_string(root().join("packaging/arch/local/build.sh")).unwrap();
    let copy = format!(r#"cp "$here/../{script}" "$scratch/start/{script}""#);
    assert!(
        build.lines().any(|l| l == copy),
        "packaging/arch/local/build.sh copies {script} into makepkg's startdir"
    );
}

fn script(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn a_removal_closes_the_remote_desktop_port_and_a_purge_deletes_the_login_state() {
    let close = "systemctl disable --now reprise-login-rdp.socket reprise-login-rdp.service";
    let build = script("packaging/deb/build.sh");
    let scripts =
        r#"install -m755 -t "$root/DEBIAN" "$here/postinst" "$here/prerm" "$here/postrm""#;
    assert!(build.lines().any(|l| l == scripts));
    let prerm = script("packaging/deb/prerm");
    // dpkg runs prerm for an upgrade too.
    let guard = r#"if [ "$1" = remove ] && [ -d /run/systemd/system ]; then"#;
    let (_, removal) = prerm.split_once(guard).expect("prerm acts on a removal alone");
    assert!(removal.lines().any(|l| l.trim() == format!("{close} || true")));
    assert!(removal.lines().any(|l| l.trim() == format!("sh {BEFORE_REMOVAL} </dev/null || true")));
    let hook = script("packaging/arch/reprise.install");
    assert!(function(&hook, "pre_remove").lines().any(|l| l.trim() == close));

    let postrm = script("packaging/deb/postrm");
    let (_, purge) = postrm.split_once(r#"if [ "$1" = purge ]; then"#).expect("postrm purges");
    let purge = &purge[..purge.find("\nfi").unwrap()];
    let deleted: Vec<&str> = (purge.lines().filter(|l| !l.trim().starts_with('#')))
        .flat_map(str::split_whitespace)
        .collect();
    // Both name a folder that outlives the package: a unit's state and a tmpfiles line.
    let units =
        file_names("data/systemd/system").into_iter().map(|f| format!("systemd/system/{f}"));
    let tmpfiles = file_names("data/tmpfiles.d").into_iter().map(|f| format!("tmpfiles.d/{f}"));
    let state: Vec<String> = (units.chain(tmpfiles))
        .flat_map(|f| script(&format!("data/{f}")).lines().map(String::from).collect::<Vec<_>>())
        .filter_map(|l| match l.strip_prefix("StateDirectory=") {
            Some(name) => Some(format!("/var/lib/{name}")),
            None => Some(l.strip_prefix("d ")?.split(' ').next()?.to_string()),
        })
        .collect();
    assert!(!state.is_empty());
    for folder in state {
        assert!(deleted.contains(&folder.as_str()), "a purge deletes {folder}");
    }
}

const BEFORE_REMOVAL: &str = "/usr/lib/reprise/before-removal";

#[test]
fn a_removal_keeps_the_session_units_and_gives_the_login_screen_back() {
    let hook = script("packaging/arch/reprise-removal.hook");
    assert!(hook.lines().any(|l| l == format!("Exec = /bin/sh {BEFORE_REMOVAL}")));

    let both = "reprise\nreprise-git\n";
    // Installed login screens, debconf's answer, the one in use, the input; then the one in use.
    for (installed, debconf, used, input, after) in [
        (&["sddm"][..], "", "reprise-login", "reprise\n", "sddm"),
        (&["sddm", "gdm3"], "0 sddm", "reprise-login", "", "sddm"),
        (&["sddm", "gdm3"], "0 lightdm", "reprise-login", "", "gdm3"),
        (&[], "", "reprise-login", "reprise\n", "reprise-login"),
        (&["sddm", "lightdm"], "0 sddm", "lightdm", "", "lightdm"),
        (&["sddm"], "0 sddm", "reprise-login", both, "reprise-login"),
    ] {
        let row = format!("{installed:?} {debconf:?} {used} {input:?}");
        let dir = tempfile::tempdir().unwrap();
        let at = |path: &str| dir.path().join(path);
        for folder in ["bin", "system", "etc/X11", "etc/systemd/system", "run"] {
            std::fs::create_dir_all(at(folder)).unwrap();
        }
        let write = |path: &str, text: &str| {
            std::fs::write(at(path), text).unwrap();
            std::fs::set_permissions(at(path), PermissionsExt::from_mode(0o755)).unwrap();
        };
        write("bin/debconf-communicate", &format!("#!/bin/sh\necho '{debconf}'\n"));
        for name in installed {
            write(&format!("bin/{name}"), "");
            write(&format!("system/{name}.service"), "");
        }
        write("etc/X11/default-display-manager", used);
        let link = at("etc/systemd/system/display-manager.service");
        symlink(format!("/usr/lib/systemd/system/{used}.service"), &link).unwrap();
        let mut c = Command::new("bwrap");
        c.args(["--unshare-user", "--ro-bind", "/", "/", "--dev", "/dev"]);
        c.args(["--tmpfs", "/usr/lib/systemd"]);
        for (from, to) in [
            (at("system"), "/usr/lib/systemd/system"),
            (root().join("data/systemd/user"), "/usr/lib/systemd/user"),
            (at("etc"), "/etc"),
            (at("run"), "/run"),
        ] {
            c.arg("--bind").arg(from).arg(to);
        }
        c.args(["sh", "-c", "printf \"$1\" | sh \"$0\""]);
        c.arg(root().join("packaging/before-removal")).arg(input);
        c.env("PATH", format!("{}:/usr/bin", at("bin").display()));
        let out = c.output().expect("bubblewrap runs");
        assert!(out.status.success(), "{row}: {}", String::from_utf8_lossy(&out.stderr));

        let unit = std::fs::read_link(&link).unwrap();
        assert_eq!(unit.file_stem().unwrap(), after, "{row}");
        let default = std::fs::read_to_string(at("etc/X11/default-display-manager")).unwrap();
        assert!(default.trim().ends_with(after), "{row}: {default}");
        let said = String::from_utf8(out.stdout).unwrap();
        assert_eq!(said.is_empty(), used == after && !installed.is_empty(), "{row}: {said}");
        let kept = at("run/systemd/user/reprise-session.target").exists();
        assert_eq!(kept, input != both, "{row}");
    }
}

const NOTICES: &str = "/usr/share/licenses/reprise/THIRD-PARTY-NOTICES";

fn function<'a>(pkgbuild: &'a str, name: &str) -> &'a str {
    let head = format!("\n{name}() {{\n");
    let at = (pkgbuild.find(&head)).unwrap_or_else(|| panic!("the PKGBUILD has {name}()"));
    let body = &pkgbuild[at + head.len()..];
    &body[..body.find("\n}\n").unwrap_or_else(|| panic!("{name}() closes"))]
}

#[test]
fn both_packages_ship_the_third_party_notices() {
    let text = pkgbuild();
    let has = |f, line: &str| function(&text, f).lines().any(|l| l.trim() == line);
    assert!(has("build", r#"packaging/third-party-notices >"$srcdir/THIRD-PARTY-NOTICES""#));
    assert!(
        has(
            "package",
            r#"install -Dm644 -t "$usr/share/licenses/reprise" "$srcdir/THIRD-PARTY-NOTICES""#
        ),
        "package() installs the notices at {NOTICES}"
    );
    assert!(
        deps(&text, "makedepends").contains(&"python".to_string()),
        "makedepends has python, which runs packaging/third-party-notices"
    );
    let build = std::fs::read_to_string(root().join("packaging/deb/build.sh")).unwrap();
    assert!(build.lines().any(|l| l.trim()
        == r#"install -Dm644 "$here/copyright" "$root/usr/share/doc/reprise/copyright""#));
    let copyright = std::fs::read_to_string(root().join("packaging/deb/copyright")).unwrap();
    for path in ["/usr/share/common-licenses/GPL-3", NOTICES] {
        assert!(copyright.contains(path), "the .deb's copyright names {path}");
    }
    let depends = std::fs::read_to_string(root().join("packaging/deb/build-depends")).unwrap();
    assert!(depends.lines().any(|l| l == "python3"));
}

/// The `auth` modules `service` runs once its includes are followed through `dir`, and the
/// included stacks `dir` doesn't hold.
fn auth_stack(dir: &Path, service: &str) -> (Vec<String>, Vec<String>) {
    let (mut modules, mut outside) = (Vec::new(), Vec::new());
    let text = std::fs::read_to_string(dir.join(service)).unwrap();
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some((&kind, rest)) = words.split_first() else {
            continue;
        };
        if kind.trim_start_matches('-') != "auth" {
            continue;
        }
        if rest.first() == Some(&"include") {
            if dir.join(rest[1]).exists() {
                let (m, o) = auth_stack(dir, rest[1]);
                modules.extend(m);
                outside.extend(o);
            } else {
                outside.push(rest[1].to_owned());
            }
        } else if let Some(module) = rest.iter().find(|w| w.ends_with(".so")) {
            modules.push((*module).to_owned());
        }
    }
    (modules, outside)
}

#[test]
fn the_deb_password_stacks_check_faillock_and_the_password_with_pam_unix_and_no_reader() {
    let tree = std::env::temp_dir().join(format!("reprise-deb-pam-{}", std::process::id()));
    let pam = tree.join("etc/pam.d");
    std::fs::create_dir_all(&pam).unwrap();
    for name in file_names("data/pam.d") {
        std::fs::copy(root().join("data/pam.d").join(&name), pam.join(&name)).unwrap();
    }
    let status = std::process::Command::new(root().join("packaging/deb/pam.sh"))
        .arg(&tree)
        .status()
        .expect("pam.sh runs");
    assert!(status.success());
    for service in ["reprise", "reprise-login", "reprise-login-check"] {
        let (modules, outside) = auth_stack(&pam, service);
        assert!(modules.iter().any(|m| m == "pam_unix.so"), "{service}: {modules:?}");
        let at = |name: &str| modules.iter().position(|m| m == name);
        assert!(
            at("pam_faillock.so") < at("pam_unix.so") && at("pam_faillock.so").is_some(),
            "{service} asks pam_faillock before pam_unix: {modules:?}"
        );
        assert!(!modules.iter().any(|m| m == "pam_fprintd.so"), "{service}: {modules:?}");
        assert!(
            outside.is_empty(),
            "{service} includes no auth stack outside the package: {outside:?}"
        );
    }
    let check = std::fs::read_to_string(pam.join("reprise-password-auth")).unwrap();
    assert!(
        check.lines().any(|l| l.split_whitespace().eq([
            "auth",
            "requisite",
            "pam_faillock.so",
            "preauth"
        ])),
        "reprise-password-auth: a locked account stops at pam_faillock's requisite preauth"
    );
    let (modules, _) = auth_stack(&pam, "reprise-fingerprint");
    assert!(modules.iter().any(|m| m == "pam_fprintd.so"), "{modules:?}");
    std::fs::remove_dir_all(&tree).unwrap();
}

#[test]
fn link_apps_links_every_program_name_to_reprise_apps() {
    // A child writes the stub: a handle open here leaks into another test's fork (ETXTBSY).
    let dir = std::env::temp_dir().join(format!("reprise-link-apps-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let names = reprisefs::multicall::PROGRAMS.map(|p| format!("  {p}\n"));
    let stub = format!(
        "#!/bin/sh\ncat >&2 <<'END'\nusage: reprise-apps PROGRAM; the programs are:\n{}END\nexit 2\n",
        names.concat()
    );
    let written = std::process::Command::new("sh")
        .args(["-c", r#"printf %s "$1" >"$2" && chmod 755 "$2""#, "sh"])
        .arg(stub)
        .arg(dir.join(reprisefs::multicall::BINARY))
        .status()
        .expect("sh runs");
    assert!(written.success());
    // The second run finds the links of the first.
    for run in 1..=2 {
        let status = std::process::Command::new(root().join("scripts/link-apps"))
            .arg(&dir)
            .status()
            .expect("link-apps runs");
        assert!(status.success(), "run {run} exits 0");
        let links: BTreeSet<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap())
            .filter(|e| e.file_type().unwrap().is_symlink())
            .map(|e| {
                let target = std::fs::read_link(e.path()).unwrap();
                assert_eq!(target, Path::new(reprisefs::multicall::BINARY));
                e.file_name().into_string().unwrap()
            })
            .collect();
        assert_eq!(links, reprisefs::multicall::PROGRAMS.map(String::from).into());
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
