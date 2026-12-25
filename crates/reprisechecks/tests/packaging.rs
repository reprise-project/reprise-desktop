//! What a package needs and no build tells: the programs and entries it holds, the PAM files it
//! keeps, the packages CI installs, what an upgrade restarts, the notices, the .deb's password
//! stacks and the time zone rule. package() installs whole folders, so a new file needs no line.

use std::collections::BTreeSet;
use std::path::Path;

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
    let others = ["org.reprise.RemoteDesktop", "reprise-install"];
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

#[test]
fn only_programs_with_a_settings_window_are_filed_under_settings() {
    let settings: BTreeSet<String> = desktop_entries()
        .into_iter()
        .filter(|e| {
            let text =
                std::fs::read_to_string(root().join(format!("data/apps/{e}.desktop"))).unwrap();
            text.lines()
                .find_map(|l| l.strip_prefix("Categories="))
                .is_some_and(|c| c.split(';').any(|c| c == "Settings"))
        })
        .collect();
    assert_eq!(
        settings,
        [
            "reprise-accounts",
            "reprise-bluetooth",
            "reprise-datetime",
            "reprise-network",
            "reprise-power",
            "reprise-printers",
            "reprise-settings",
            "reprise-sound",
            "reprise-updates",
            "reprise-volume"
        ]
        .map(String::from)
        .into(),
    );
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

/// Every other entry asks for startup notification, and its program runs on repriseapp, which
/// presents `XDG_ACTIVATION_TOKEN` for its first window.
#[test]
fn every_entry_with_a_window_at_start_asks_for_startup_notification() {
    for e in desktop_entries() {
        let text = std::fs::read_to_string(root().join(format!("data/apps/{e}.desktop"))).unwrap();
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

/// The entries of the PKGBUILD array `key` (`depends`, `backup`), version bounds left off.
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

fn job<'a>(workflow: &'a str, job: &str) -> Vec<&'a str> {
    let heading = format!("  {job}:");
    (workflow.lines())
        .skip_while(|l| *l != heading)
        .enumerate()
        .take_while(|(i, l)| {
            *i == 0 || !(l.starts_with("  ") && !l.starts_with("   ") && l.ends_with(':'))
        })
        .map(|(_, l)| l)
        .collect()
}

/// The packages of the one `.github/pacman.sh` call among `lines`.
fn pacman_sh(lines: &[&str], what: &str) -> BTreeSet<String> {
    let calls: Vec<&str> = (lines.iter())
        .filter_map(|l| l.split_once(".github/pacman.sh ").map(|(_, pkgs)| pkgs))
        .collect();
    assert_eq!(calls.len(), 1, "{what} calls .github/pacman.sh once");
    calls[0].split_whitespace().map(str::to_string).collect()
}

#[test]
fn ci_installs_every_pkgbuild_dependency() {
    let read = |path: &str| std::fs::read_to_string(root().join(path)).expect("CI file reads");
    let image = read(".github/ci-image/packages");
    let nightly = read(".github/workflows/nightly.yml");
    let lists = [
        ("the CI image", image.split_whitespace().map(str::to_string).collect()),
        ("nightly.yml's build job", pacman_sh(&job(&nightly, "build"), "nightly.yml's build job")),
    ];
    let text = pkgbuild();
    for dep in deps(&text, "depends")
        .into_iter()
        .chain(deps(&text, "makedepends"))
        // A soname entry is provided by the package listed beside it.
        .filter(|dep| !dep.ends_with(".so"))
    {
        for (what, installed) in &lists {
            assert!(installed.contains(&dep), "{what} installs the PKGBUILD's {dep}");
        }
    }
}

#[test]
fn every_pam_file_is_backed_up() {
    let backup = deps(&pkgbuild(), "backup");
    for name in file_names("data/pam.d") {
        assert!(backup.contains(&format!("etc/pam.d/{name}")), "backup=() names etc/pam.d/{name}");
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
        ["admin", "org.freedesktop.timedate1.set-timezone", "sudo", "wheel"].into(),
        "the rule names only the set-timezone action and the wheel, sudo and admin groups"
    );
    assert_eq!(code.matches("action.id").count(), 1, "one action check");
    assert_eq!(
        code.matches("isInGroup(").count(),
        3,
        "group checks for wheel, sudo and admin only"
    );
    assert!(
        code.contains("subject.local && subject.active"),
        "the subject must be local and active"
    );
    let results: BTreeSet<&str> = (code.split("polkit.Result.").skip(1))
        .map(|r| r.split(|c: char| !c.is_ascii_alphabetic()).next().unwrap())
        .collect();
    assert_eq!(results, ["YES"].into(), "the rule only ever answers YES");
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

/// The Remote Desktop front outlives a session, and a hand-over replays its accept in the
/// session's reprise-rdp, so both must run one build.
#[test]
fn an_upgrade_restarts_a_running_remote_desktop_front() {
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

fn deb_field(field: &str) -> Vec<String> {
    let build = std::fs::read_to_string(root().join("packaging/deb/build.sh")).unwrap();
    let head = format!("{field}: ");
    let line = (build.lines().find_map(|l| l.strip_prefix(&head)))
        .unwrap_or_else(|| panic!("build.sh writes {field}"));
    line.split(',').map(|n| n.trim().to_string()).collect()
}

#[test]
fn the_deb_recommends_tahoma_accountsservice_and_bsdtar() {
    let recommends = deb_field("Recommends");
    let suggests = deb_field("Suggests");
    for name in ["fonts-wine", "accountsservice", "libarchive-tools"] {
        assert!(recommends.iter().any(|n| n == name), "the .deb recommends {name}: {recommends:?}");
        assert!(!suggests.iter().any(|n| n == name), "{name} is not also in Suggests");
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
    assert!(
        has("build", r#"packaging/third-party-notices >"$srcdir/THIRD-PARTY-NOTICES""#),
        "build() writes the notices"
    );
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
    assert!(
        build.lines().any(|l| l.trim()
            == r#"install -Dm644 "$here/copyright" "$root/usr/share/doc/reprise/copyright""#),
        "the .deb installs /usr/share/doc/reprise/copyright"
    );
    let copyright = std::fs::read_to_string(root().join("packaging/deb/copyright")).unwrap();
    for path in ["/usr/share/common-licenses/GPL-3", NOTICES] {
        assert!(copyright.contains(path), "the .deb's copyright names {path}");
    }
    let depends = std::fs::read_to_string(root().join("packaging/deb/build-depends")).unwrap();
    assert!(depends.lines().any(|l| l == "python3"), "the .deb build-depends on python3");
}

fn files_under(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    for e in std::fs::read_dir(dir).expect("folder lists") {
        let path = e.expect("folder entry").path();
        match path.is_dir() {
            true => files.extend(files_under(&path)),
            false => files.push(path),
        }
    }
    files
}

/// A Reprise upgrade needs a new session, which Software Updates tells by version: the system's
/// restart flag stays for what needs a reboot.
#[test]
fn an_upgrade_leaves_the_systems_restart_flag_alone() {
    let flag = b"/run/reboot-required";
    for dir in ["packaging", "data"] {
        for path in files_under(&root().join(dir)) {
            let bytes = std::fs::read(&path).expect("file reads");
            assert!(
                !bytes.windows(flag.len()).any(|w| w == flag),
                "{} leaves /run/reboot-required alone",
                path.display()
            );
        }
    }
}

#[test]
fn deps_reads_a_wrapped_array() {
    let pkgbuild =
        "pkgname=x\ndepends=('seatd'\n         'libinput>=1.26')\nmakedepends=('cargo')\n";
    assert_eq!(deps(pkgbuild, "depends"), ["seatd", "libinput"]);
    assert_eq!(deps(pkgbuild, "makedepends"), ["rust"]);
}

#[test]
fn ci_pins_one_archive_date() {
    let dates: Vec<(&str, String)> = [
        ".github/ci-image/Dockerfile",
        ".github/workflows/nightly.yml",
        ".github/workflows/supply.yml",
    ]
    .into_iter()
    .flat_map(|path| {
        let text = std::fs::read_to_string(root().join(path)).expect("CI file reads");
        (text.lines())
            .filter_map(|l| {
                let l = l.trim();
                (l.strip_prefix("ARCH_ARCHIVE: ")).or_else(|| l.strip_prefix("ARG ARCH_ARCHIVE="))
            })
            .map(|date| (path, date.to_string()))
            .collect::<Vec<_>>()
    })
    .collect();
    for path in [".github/ci-image/Dockerfile", ".github/workflows/supply.yml"] {
        assert!(dates.iter().any(|(p, _)| *p == path), "{path} sets ARCH_ARCHIVE");
    }
    let first = &dates[0].1;
    for (path, date) in &dates {
        assert_eq!(date, first, "{path} pins ARCH_ARCHIVE to {first}");
    }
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
    assert!(status.success(), "pam.sh exits 0");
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

/// A child writes the stub: a write handle opened here would leak into a child a parallel test
/// forks, failing the exec with ETXTBSY.
#[test]
fn link_apps_links_every_program_name_to_reprise_apps() {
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
    assert!(written.success(), "the stub is written");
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
