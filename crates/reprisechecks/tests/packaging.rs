//! Both PKGBUILDs build reprise-apps, link every program crate to it (or build and install it on
//! its own) and install every desktop entry and polkit file, CI installs their dependencies, the
//! .deb's postinst applies every sysusers and tmpfiles file, the .deb recommends Tahoma and
//! AccountsService, an upgrade of either package leaves the system's restart flag alone and
//! restarts a running Remote Desktop front, the .deb's password stacks never reach a fingerprint
//! reader, the time zone polkit rule allows one action only, the desktop entries file only
//! programs with a settings window under Settings, every entry with a window at start asks for
//! startup notification, both packages ship the third-party notices, and scripts/link-apps gives
//! an uninstalled build every program's name.

use std::collections::BTreeSet;
use std::path::Path;

const PKGBUILDS: [&str; 2] = ["packaging/arch/PKGBUILD", "packaging/arch/local/PKGBUILD"];

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// The `[package]` name of every program crate under `crates/apps`, the multi-call binary aside.
fn app_crates() -> BTreeSet<String> {
    std::fs::read_dir(root().join("crates/apps"))
        .expect("crates/apps lists")
        .map(|e| e.expect("crates/apps entry").path().join("Cargo.toml"))
        .filter(|p| p.exists())
        .map(|p| {
            let text = std::fs::read_to_string(&p).expect("Cargo.toml reads");
            let line = text
                .lines()
                .find(|l| l.starts_with("name = "))
                .unwrap_or_else(|| panic!("{} names its package", p.display()));
            line["name = ".len()..].trim_matches('"').to_string()
        })
        .filter(|name| name != "reprise-apps")
        .collect()
}

/// The stem of every `data/apps/*.desktop`.
fn desktop_entries() -> BTreeSet<String> {
    std::fs::read_dir(root().join("data/apps"))
        .expect("data/apps lists")
        .filter_map(|e| {
            let name = e.expect("data/apps entry").file_name().into_string().ok()?;
            reprisefs::apps::DesktopId::from_file_name(&name).map(|d| d.stem().to_string())
        })
        .collect()
}

/// The packages `cargo build` names with `-p`.
fn built(pkgbuild: &str) -> BTreeSet<String> {
    let mut words = pkgbuild.split_whitespace();
    let mut out = BTreeSet::new();
    while let Some(w) = words.next() {
        if w == "-p" {
            out.insert(words.next().expect("-p takes a package").to_string());
        }
    }
    out
}

/// The list of the `for app in ...; do` loop that links each program and installs
/// `data/apps/$app.desktop`.
fn installed_apps(pkgbuild: &str) -> BTreeSet<String> {
    let lines: Vec<&str> = pkgbuild.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.contains("data/apps/$app.desktop"))
        .expect("package() installs data/apps/$app.desktop");
    let head = lines[..at]
        .iter()
        .rev()
        .find_map(|l| l.trim().strip_prefix("for app in "))
        .expect("inside a for app in loop");
    head.trim_end_matches("; do")
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

#[test]
fn both_pkgbuilds_link_every_program_and_install_every_desktop_entry() {
    let apps = app_crates();
    let entries = desktop_entries();
    assert!(apps.contains("reprise-notepad"), "{apps:?}");
    for path in PKGBUILDS {
        let text = std::fs::read_to_string(root().join(path)).expect("PKGBUILD reads");
        let built = built(&text);
        let installed = installed_apps(&text);
        for name in ["reprise", "reprise-portal", "reprise-apps"] {
            assert!(built.contains(name), "{path} builds {name}");
        }
        assert!(
            text.contains(r#"ln -s reprise-apps "$pkgdir/usr/bin/$app""#),
            "{path} links each program to reprise-apps"
        );
        let uninstalled: Vec<_> = (apps.difference(&installed))
            .filter(|app| !built.contains(*app))
            .collect();
        assert!(
            uninstalled.is_empty(),
            "{path} links every program: {uninstalled:?}"
        );
        for app in apps.intersection(&built) {
            let binaries = [
                format!("target/release/{app}"),
                format!("target/$_profile/{app}"),
            ];
            assert!(
                (text.lines()).any(|l| l.contains("install -Dm755")
                    && binaries.iter().any(|b| l.contains(b.as_str()))),
                "{path} installs {app}, built on its own"
            );
        }
        let missing: Vec<_> = (entries.difference(&installed))
            .filter(|e| !text.contains(&format!("data/apps/{e}.desktop")))
            .collect();
        assert!(
            missing.is_empty(),
            "{path} installs every desktop entry: {missing:?}"
        );
        let stray: Vec<_> = installed.difference(&entries).collect();
        assert!(
            stray.is_empty(),
            "{path} installs only entries that exist: {stray:?}"
        );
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

/// The entries whose program opens no window when started, so a launcher's activation token would
/// never be used and its busy cursor never end: a server, a tray icon, the polkit and network
/// agents, the Screen Recorder's start and stop, and the Magnifier and Screenshot entries.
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

/// The lines of the job `job` in a workflow: from its heading to the next job's.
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
        (
            "the CI image",
            image.split_whitespace().map(str::to_string).collect(),
        ),
        (
            "nightly.yml's build job",
            pacman_sh(&job(&nightly, "build"), "nightly.yml's build job"),
        ),
    ];
    for pkgbuild in PKGBUILDS {
        let text = std::fs::read_to_string(root().join(pkgbuild)).expect("PKGBUILD reads");
        for dep in deps(&text, "depends")
            .into_iter()
            .chain(deps(&text, "makedepends"))
            // A soname entry is provided by the package listed beside it.
            .filter(|dep| !dep.ends_with(".so"))
        {
            for (what, installed) in &lists {
                assert!(
                    installed.contains(&dep),
                    "{what} installs {pkgbuild}'s {dep}"
                );
            }
        }
    }
}

#[test]
fn every_pam_file_is_backed_up_and_installed() {
    let pam: BTreeSet<String> = std::fs::read_dir(root().join("data/pam.d"))
        .expect("data/pam.d lists")
        .map(|e| {
            e.expect("data/pam.d entry")
                .file_name()
                .into_string()
                .unwrap()
        })
        .collect();
    assert!(pam.contains("reprise-login-greeter"), "{pam:?}");
    for path in PKGBUILDS {
        let text = std::fs::read_to_string(root().join(path)).expect("PKGBUILD reads");
        let backup = deps(&text, "backup");
        for name in &pam {
            let file = format!("etc/pam.d/{name}");
            assert!(backup.contains(&file), "{path} backs up {file}");
            let install = format!(r#"install -Dm644 data/pam.d/{name} "$pkgdir/{file}""#);
            assert!(
                text.lines().any(|l| l.trim() == install),
                "{path} installs data/pam.d/{name}"
            );
        }
    }
}

fn file_names(dir: &str) -> BTreeSet<String> {
    std::fs::read_dir(root().join(dir))
        .unwrap_or_else(|e| panic!("{dir} lists: {e}"))
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[test]
fn both_pkgbuilds_install_every_polkit_file() {
    let mut files = Vec::new();
    for dir in ["actions", "rules.d"] {
        let names = file_names(&format!("data/polkit-1/{dir}"));
        files.extend(names.iter().map(|n| format!("polkit-1/{dir}/{n}")));
    }
    assert!(
        files.contains(&"polkit-1/rules.d/50-reprise-timezone.rules".to_owned()),
        "{files:?}"
    );
    for path in PKGBUILDS {
        let text = std::fs::read_to_string(root().join(path)).expect("PKGBUILD reads");
        for file in &files {
            let install = format!(r#"install -Dm644 data/{file} "$pkgdir/usr/share/{file}""#);
            assert!(
                text.lines().any(|l| l.trim() == install),
                "{path} installs data/{file} to /usr/share/{file}"
            );
        }
    }
}

#[test]
fn both_pkgbuilds_install_every_dbus_activation_file_and_its_unit() {
    let files = file_names("data/dbus-1/services");
    assert!(
        files.contains("org.reprise.Explorer.FileManager1.service"),
        "{files:?}"
    );
    for path in PKGBUILDS {
        let text = std::fs::read_to_string(root().join(path)).expect("PKGBUILD reads");
        let has = |line: &str| text.lines().any(|l| l.trim() == line);
        for file in &files {
            let service = std::fs::read_to_string(root().join("data/dbus-1/services").join(file))
                .expect("service file reads");
            let install = format!(
                r#"install -Dm644 data/dbus-1/services/{file} "$pkgdir/usr/share/dbus-1/services/{file}""#
            );
            assert!(has(&install), "{path} installs {file}");
            let Some(unit) = service
                .lines()
                .find_map(|l| l.strip_prefix("SystemdService="))
            else {
                continue;
            };
            let install = format!(
                r#"install -Dm644 data/systemd/{unit} "$pkgdir/usr/lib/systemd/user/{unit}""#
            );
            assert!(
                has(&install),
                "{path} installs the user unit {unit} {file} names"
            );
        }
    }
}

#[test]
fn both_pkgbuilds_install_every_systemd_unit() {
    let units = file_names("data/systemd");
    assert!(units.contains("reprise-rdp-failed.service"), "{units:?}");
    for path in PKGBUILDS {
        let text = std::fs::read_to_string(root().join(path)).expect("PKGBUILD reads");
        for unit in &units {
            let install = format!("install -Dm644 data/systemd/{unit} ");
            assert!(
                text.lines().any(|l| l.trim().starts_with(&install)),
                "{path} installs {unit}"
            );
        }
    }
}

#[test]
fn every_fontconfig_rule_is_installed_and_enabled_on_arch_and_debian() {
    let rules = file_names("data/fontconfig");
    assert!(rules.contains("64-reprise-cjk.conf"), "{rules:?}");
    let mut paths = PKGBUILDS.to_vec();
    paths.push("packaging/deb/build.sh");
    for path in paths {
        let text = std::fs::read_to_string(root().join(path)).expect("package script reads");
        let has = |l: &str| text.lines().any(|t| t.trim() == l);
        for rule in &rules {
            let enable = if path.ends_with("build.sh") {
                format!(
                    r#"ln -s /usr/share/fontconfig/conf.avail/{rule} "$root/etc/fonts/conf.d/{rule}""#
                )
            } else {
                let install = format!(
                    r#"install -Dm644 data/fontconfig/{rule} "$pkgdir/usr/share/fontconfig/conf.avail/{rule}""#
                );
                assert!(has(&install), "{path} installs {rule} into conf.avail");
                format!(
                    r#"ln -s ../conf.avail/{rule} "$pkgdir/usr/share/fontconfig/conf.default/{rule}""#
                )
            };
            assert!(has(&enable), "{path} enables {rule}: {enable}");
        }
    }
}

/// Every double-quoted string in `js`.
fn quoted(js: &str) -> BTreeSet<&str> {
    js.split('"').skip(1).step_by(2).collect()
}

#[test]
fn the_time_zone_rule_allows_only_set_timezone_to_local_active_admins() {
    let rule =
        std::fs::read_to_string(root().join("data/polkit-1/rules.d/50-reprise-timezone.rules"))
            .unwrap();
    let code: String = (rule.lines())
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        quoted(&code),
        [
            "admin",
            "org.freedesktop.timedate1.set-timezone",
            "sudo",
            "wheel"
        ]
        .into(),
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
fn the_login_unit_sysusers_and_tmpfiles_are_installed() {
    let mut files = vec![(
        "data/systemd/reprise-login.service".to_owned(),
        "usr/lib/systemd/system/reprise-login.service".to_owned(),
    )];
    for (dir, to) in [
        ("data/sysusers.d", "usr/lib/sysusers.d"),
        ("data/tmpfiles.d", "usr/lib/tmpfiles.d"),
    ] {
        let names = file_names(dir);
        assert!(names.contains("reprise-login.conf"), "{dir}: {names:?}");
        files.extend(
            names
                .iter()
                .map(|n| (format!("{dir}/{n}"), format!("{to}/{n}"))),
        );
    }
    for path in PKGBUILDS {
        let text = std::fs::read_to_string(root().join(path)).expect("PKGBUILD reads");
        for (from, to) in &files {
            let install = format!(r#"install -Dm644 {from} "$pkgdir/{to}""#);
            assert!(
                text.lines().any(|l| l.trim() == install),
                "{path} installs {from} to /{to}"
            );
        }
    }
}

#[test]
fn the_deb_postinst_applies_every_sysusers_and_tmpfiles_file() {
    let postinst = std::fs::read_to_string(root().join("packaging/deb/postinst")).unwrap();
    for (dir, command) in [
        ("data/sysusers.d", "systemd-sysusers"),
        ("data/tmpfiles.d", "systemd-tmpfiles --create"),
    ] {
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
        function(&hook, "post_upgrade")
            .lines()
            .any(|l| l.trim() == FRONT_RESTART),
        "packaging/arch/{script} runs {FRONT_RESTART} in post_upgrade()"
    );
    for path in PKGBUILDS {
        let text = std::fs::read_to_string(root().join(path)).expect("PKGBUILD reads");
        let line = format!("install={script}");
        assert!(text.lines().any(|l| l == line), "{path} sets {line}");
    }
    let build = std::fs::read_to_string(root().join("packaging/arch/local/build.sh")).unwrap();
    let copy = format!(r#"cp "$here/../{script}" "$scratch/start/{script}""#);
    assert!(
        build.lines().any(|l| l == copy),
        "packaging/arch/local/build.sh copies {script} into makepkg's startdir"
    );
}

/// The package names in the control field `field` that `packaging/deb/build.sh` writes.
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
        assert!(
            recommends.iter().any(|n| n == name),
            "the .deb recommends {name}: {recommends:?}"
        );
        assert!(
            !suggests.iter().any(|n| n == name),
            "{name} is not also in Suggests"
        );
    }
}

const NOTICES: &str = "/usr/share/licenses/reprise/THIRD-PARTY-NOTICES";

/// The text of the shell function `name` in a PKGBUILD, to its closing brace.
fn function<'a>(pkgbuild: &'a str, name: &str) -> &'a str {
    let head = format!("\n{name}() {{\n");
    let at = (pkgbuild.find(&head)).unwrap_or_else(|| panic!("the PKGBUILD has {name}()"));
    let body = &pkgbuild[at + head.len()..];
    &body[..body
        .find("\n}\n")
        .unwrap_or_else(|| panic!("{name}() closes"))]
}

#[test]
fn both_packages_ship_the_third_party_notices() {
    for path in PKGBUILDS {
        let text = std::fs::read_to_string(root().join(path)).expect("PKGBUILD reads");
        let lines = |f| {
            function(&text, f)
                .lines()
                .map(str::trim)
                .collect::<Vec<_>>()
        };
        assert!(
            lines("build")
                .contains(&r#"packaging/third-party-notices >"$srcdir/THIRD-PARTY-NOTICES""#),
            "{path}'s build() writes the notices"
        );
        let install = format!(r#"install -Dm644 "$srcdir/THIRD-PARTY-NOTICES" "$pkgdir{NOTICES}""#);
        assert!(
            lines("package").contains(&install.as_str()),
            "{path}'s package() installs the notices at {NOTICES}"
        );
        assert!(
            deps(&text, "makedepends").contains(&"python".to_string()),
            "{path} makedepends on python, which runs packaging/third-party-notices"
        );
    }
    let build = std::fs::read_to_string(root().join("packaging/deb/build.sh")).unwrap();
    assert!(
        build.lines().any(|l| l.trim()
            == r#"install -Dm644 "$here/copyright" "$root/usr/share/doc/reprise/copyright""#),
        "the .deb installs /usr/share/doc/reprise/copyright"
    );
    let copyright = std::fs::read_to_string(root().join("packaging/deb/copyright")).unwrap();
    for path in ["/usr/share/common-licenses/GPL-3", NOTICES] {
        assert!(
            copyright.contains(path),
            "the .deb's copyright names {path}"
        );
    }
    let depends = std::fs::read_to_string(root().join("packaging/deb/build-depends")).unwrap();
    assert!(
        depends.lines().any(|l| l == "python3"),
        "the .deb build-depends on python3"
    );
}

/// Every file under `dir`, folders followed.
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
    for path in [
        ".github/ci-image/Dockerfile",
        ".github/workflows/supply.yml",
    ] {
        assert!(
            dates.iter().any(|(p, _)| *p == path),
            "{path} sets ARCH_ARCHIVE"
        );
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
        assert!(
            modules.iter().any(|m| m == "pam_unix.so"),
            "{service}: {modules:?}"
        );
        let at = |name: &str| modules.iter().position(|m| m == name);
        assert!(
            at("pam_faillock.so") < at("pam_unix.so") && at("pam_faillock.so").is_some(),
            "{service} asks pam_faillock before pam_unix: {modules:?}"
        );
        assert!(
            !modules.iter().any(|m| m == "pam_fprintd.so"),
            "{service}: {modules:?}"
        );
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

/// The folder makepkg extracts a source entry into: the name before `::`, else the URL's last
/// path component less any `.git` suffix (`get_filename` in makepkg's `util/source.sh`).
fn source_folder(entry: &str, url: &str) -> String {
    if let Some((name, _)) = entry.split_once("::") {
        return name.to_string();
    }
    let url = entry.replace("${url}", url).replace("$url", url);
    let path = url.split(['#', '?']).next().unwrap().trim_end_matches('/');
    let last = path.rsplit('/').next().unwrap();
    last.split(".git").next().unwrap().to_string()
}

#[test]
fn the_git_pkgbuild_enters_the_folder_its_source_extracts_into() {
    let text = std::fs::read_to_string(root().join("packaging/arch/PKGBUILD")).expect("reads");
    let url = (text.lines())
        .find_map(|l| l.strip_prefix("url="))
        .expect("the PKGBUILD sets url")
        .trim_matches('"');
    let sources = deps(&text, "source");
    assert_eq!(sources.len(), 1, "one source: {sources:?}");
    let folder = source_folder(sources[0].trim_matches('"'), url);
    for function in ["pkgver", "build", "package"] {
        let head = format!("\n{function}() {{\n");
        let at = text
            .find(&head)
            .unwrap_or_else(|| panic!("{function}() is defined"));
        let first = text[at + head.len()..].lines().next().unwrap().trim();
        assert_eq!(
            first,
            format!("cd {folder}"),
            "{function}() enters {folder}"
        );
    }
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
        assert_eq!(
            links,
            reprisefs::multicall::PROGRAMS.map(String::from).into()
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
