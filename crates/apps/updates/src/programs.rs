//! The programs the list of `--uninstall` offers: packages with a program in Start, Flatpaks, snaps,
//! AppImages in Start and programs under Wine. A package without an entry in Start is offered only as
//! a command that somebody asked for, that nothing installed names and whose files serve nothing
//! else.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use reprisefs::apps::{self, AppEntry, DesktopId};
use reprisefs::software::Installation;
use reprisefs::sysinfo::{Family, family};

use crate::model::Install;
use crate::pkgfile::output;
use crate::startcalls::Called;
use crate::{flatpak, guard, snap, startplace, wineprograms};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Program,
    Command,
    Flatpak(Installation),
    Snap,
    AppImage,
    Wine,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    pub kind: Kind,
    /// In bytes, where it is known.
    pub size: Option<u64>,
    pub icon: Option<String>,
    /// What `--uninstall` takes for it.
    pub target: Vec<String>,
}

/// An installed package, as the system's package manager tells of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Package {
    name: String,
    size: Option<u64>,
    /// Somebody asked for it: it did not come for another package.
    asked: bool,
    /// The distribution counts it among its own parts.
    part: bool,
    /// What it needs, recommends or can use.
    wants: Vec<String>,
    provides: Vec<String>,
    /// The files that may list what it holds; the first that is there counts.
    lists: Vec<PathBuf>,
}

/// Folders of the system that a package can have the name of, as a boot loader does. None is its
/// own.
const SYSTEM: [&str; 16] = [
    "NetworkManager",
    "X11",
    "dbus-1",
    "dracut",
    "firmware",
    "grub",
    "initcpio",
    "kernel",
    "limine",
    "modules",
    "polkit-1",
    "refind",
    "security",
    "syslinux",
    "systemd",
    "udev",
];

/// The folders of `/usr/share` that hold what any program says of itself.
const SHARED: [&str; 17] = [
    "applications/",
    "bash-completion/",
    "bug/",
    "doc/",
    "doc-base/",
    "fish/",
    "icons/",
    "info/",
    "licenses/",
    "lintian/",
    "locale/",
    "man/",
    "menu/",
    "metainfo/",
    "mime/packages/",
    "pixmaps/",
    "zsh/",
];

/// How the commands begin that mount or check a drive as the computer starts.
const HELPERS: [&str; 4] = ["fsck.", "mkfs.", "mount.", "umount."];

/// `path` below the root, with the folders a merged `/usr` holds under their names there.
fn placed(path: &str) -> String {
    let path = path.trim_start_matches('/');
    match ["bin/", "sbin/", "lib/"]
        .iter()
        .any(|d| path.starts_with(d))
    {
        true => format!("usr/{path}"),
        false => path.into(),
    }
}

/// Whether only the program that has the names `own` uses the installed `file`. A list of the
/// places that serve others would always miss one, so this names those that do not.
fn is_its_own(file: &str, own: &BTreeSet<&str>) -> bool {
    let folder = |rest: &str| rest.split_once('/').is_some_and(|(f, _)| own.contains(f));
    let python = |rest: &str| {
        let version = rest.strip_prefix("python").and_then(|r| r.split_once('/'));
        version.is_some_and(|(v, _)| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
    };
    let under = |dir: &str| file.strip_prefix(dir);
    if let Some(command) = under("usr/bin/").or(under("usr/games/")) {
        !command.contains('/') && !HELPERS.iter().any(|h| command.starts_with(h))
    } else if let Some(rest) = under("usr/share/") {
        folder(rest) || SHARED.iter().any(|s| rest.starts_with(s))
    } else if let Some(rest) = under("usr/lib/") {
        folder(rest) || python(rest)
    } else if let Some(rest) = under("usr/libexec/").or(under("opt/")) {
        folder(rest)
    } else if let Some(rest) = under("etc/") {
        let name = rest.rsplit_once('.').map_or(rest, |(name, _)| name);
        folder(rest) || own.contains(rest) || own.contains(name)
    } else {
        false
    }
}

/// Whether nothing but the package `name` and its `commands` uses its `files`.
fn is_plain(name: &str, commands: &[String], files: &[String]) -> bool {
    let name = name.split_once(':').map_or(name, |(name, _)| name);
    let own: BTreeSet<&str> = (commands.iter().map(String::as_str))
        .chain([name])
        .filter(|n| !SYSTEM.contains(n))
        .collect();
    files.iter().all(|f| is_its_own(f, &own))
}

/// The command that the installed `file` is.
pub fn command(file: &str) -> Option<&str> {
    let name = (file.strip_prefix("usr/bin/")).or(file.strip_prefix("usr/games/"))?;
    (!name.is_empty() && !name.contains('/')).then_some(name)
}

/// The commands among `files`.
pub fn commands(files: &[String]) -> Vec<String> {
    (files.iter())
        .filter_map(|f| command(f))
        .map(String::from)
        .collect()
}

/// The names of the programs the accounts of this computer sign in with.
pub fn login_shells() -> BTreeSet<String> {
    shells_in(&std::fs::read_to_string("/etc/passwd").unwrap_or_default())
}

fn shells_in(passwd: &str) -> BTreeSet<String> {
    (passwd.lines())
        .filter_map(|l| l.rsplit(':').next()?.rsplit('/').next())
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// A package's name without the version or architecture its relations carry.
fn bare(relation: &str) -> &str {
    let name = relation.trim().split(['<', '>', '=', ':', ' ', '(']).next();
    name.unwrap_or_default()
}

/// The names in Debian's relation fields.
fn relations(field: &str) -> Vec<String> {
    (field.split([',', '|']).map(bare))
        .filter(|n| !n.is_empty())
        .map(String::from)
        .collect()
}

const DPKG_FORMAT: &str = "${db:Status-Status}\t${Package}\t${Architecture}\t${Installed-Size}\t\
    ${Priority}\t${Pre-Depends}, ${Depends}, ${Recommends}, ${Suggests}\t${Provides}\n";

/// The packages `dpkg-query` prints as [`DPKG_FORMAT`]; `asked` are those `apt-mark` calls manual.
fn dpkg_packages(out: &str, asked: &BTreeSet<&str>, native: &str) -> Vec<Package> {
    let read = |line: &str| {
        let f: Vec<&str> = line.split('\t').collect();
        let ["installed", package, arch, size, priority, wants, provides] = f[..] else {
            return None;
        };
        let name = guard::arch_name(package, arch, native);
        let list = |n: String| PathBuf::from(format!("/var/lib/dpkg/info/{n}.list"));
        Some(Package {
            size: size.parse::<u64>().ok().map(|kb| kb * 1024),
            asked: asked.contains(name.as_str()),
            part: matches!(priority, "required" | "important" | "standard"),
            wants: relations(wants),
            provides: relations(provides),
            lists: vec![list(format!("{package}:{arch}")), list(package.into())],
            name,
        })
    };
    out.lines().filter_map(read).collect()
}

fn pacman_packages(descs: impl Iterator<Item = String>) -> Vec<Package> {
    let bare_all = |v: &[String]| v.iter().map(|r| bare(r).to_string()).collect();
    descs
        .map(|text| {
            let d = guard::desc(&text);
            let folder = format!("{}/{}-{}", guard::PACMAN_LOCAL, d.name, d.version);
            Package {
                size: d.size,
                asked: d.asked,
                part: false,
                wants: d.depends.iter().chain(&d.optional).cloned().collect(),
                provides: bare_all(&d.provides),
                lists: vec![Path::new(&folder).join("files")],
                name: d.name,
            }
        })
        .collect()
}

/// The files of a package's `list`: pacman's `%FILES%` section or dpkg's lines. Folders are left
/// out, as packages list those they share. One that dpkg lists with nothing in it reads as a file.
pub fn listed_files(list: &str) -> Vec<String> {
    let lines = match list.split_once("%FILES%\n") {
        Some((_, files)) => files.split("\n\n").next().unwrap_or_default(),
        None => list,
    };
    let folders: HashSet<&str> = (lines.lines())
        .filter_map(|l| Some(l.rsplit_once('/')?.0))
        .collect();
    (lines.lines())
        .filter(|l| !l.is_empty() && *l != "/." && !l.ends_with('/') && !folders.contains(l))
        .map(placed)
        .collect()
}

/// The files of `p`; None too for one that nobody asked for and that holds no desktop entry, as the
/// list has no use for it.
fn files_of(p: &Package) -> Option<Vec<String>> {
    let list = (p.lists.iter()).find_map(|l| std::fs::read(l).ok())?;
    let list = String::from_utf8_lossy(&list);
    (p.asked || list.contains(".desktop\n")).then(|| listed_files(&list))
}

fn installed() -> Vec<Package> {
    let run = |program: &str, args: &[&str]| {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        output(program, &args).unwrap_or_else(|e| {
            log::warn!("{program}: {e}");
            String::new()
        })
    };
    match family() {
        Family::Arch => pacman_packages(guard::pacman_installed()),
        Family::Debian => {
            let asked = run("apt-mark", &["showmanual"]);
            let all = run("dpkg-query", &["-W", "-f", DPKG_FORMAT]);
            dpkg_packages(&all, &asked.lines().collect(), guard::native_arch())
        }
    }
}

/// What the list shows of a package it offers.
#[derive(Debug, PartialEq, Eq)]
enum Offer {
    /// Its programs in Start, by the paths of their entries.
    Entries(Vec<PathBuf>),
    /// Only commands.
    Commands(Vec<String>),
}

/// Which of `all` the list offers. `essential` tells the names of those the system can't lose,
/// `shells` are the commands accounts sign in with, `called` what starting the computer or signing
/// in calls, `files` lists a package's files and `shown` says whether Start shows the entry
/// in a file.
fn offered<'a>(
    all: &'a [Package],
    essential: impl FnOnce(&[&str]) -> BTreeSet<String>,
    shells: &BTreeSet<String>,
    called: &Called,
    files: impl Fn(&Package) -> Option<Vec<String>>,
    shown: impl Fn(&Path) -> bool,
) -> Vec<(&'a Package, Offer)> {
    let mut wanted: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for p in all {
        for w in &p.wants {
            wanted.entry(w).or_default().insert(&p.name);
        }
    }
    let is_wanted = |p: &Package| {
        (std::iter::once(&p.name).chain(&p.provides))
            .filter_map(|n| wanted.get(bare(n)))
            .any(|by| by.iter().any(|b| *b != p.name))
    };
    let offer = |p: &'a Package| {
        let files = files(p)?;
        let commands = commands(&files);
        if commands.iter().any(|c| shells.contains(c)) {
            return None;
        }
        let entries: Vec<PathBuf> = (files.iter())
            .map(|f| Path::new("/").join(f))
            .filter(|f| f.extension().is_some_and(|e| e == "desktop") && shown(f))
            .collect();
        if !entries.is_empty() {
            return Some((p, Offer::Entries(entries)));
        }
        let plain = || {
            !p.part
                && !is_wanted(p)
                && is_plain(&p.name, &commands, &files)
                && called.naming(&files).is_empty()
        };
        (p.asked && !commands.is_empty() && plain()).then_some((p, Offer::Commands(commands)))
    };
    let mut out: Vec<(&Package, Offer)> = all.iter().filter_map(offer).collect();
    let names: Vec<&str> = out.iter().map(|(p, _)| p.name.as_str()).collect();
    let held: BTreeSet<String> = (guard::blocks(&names, &essential(&names)).into_iter())
        .map(|(_, name)| name)
        .collect();
    out.retain(|(p, _)| !held.contains(&p.name));
    out
}

/// [`offered`] of this computer's packages, of which `in_start` has those Start shows and `called`
/// the commands its settings call.
fn offered_here<'a>(
    all: &'a [Package],
    in_start: &InStart,
    called: &Called,
) -> Vec<(&'a Package, Offer)> {
    let essential = |set: &[&str]| guard::essential(set, guard::native_arch());
    let shown = |f: &Path| in_start.of(f).is_some();
    offered(all, essential, &login_shells(), called, files_of, shown)
}

/// The programs Start shows by the ids of their entries, and the folders it reads them from.
struct InStart<'a> {
    apps: HashMap<&'a DesktopId, &'a AppEntry>,
    dirs: Vec<PathBuf>,
}

impl<'a> InStart<'a> {
    fn new(shown: &'a HashMap<PathBuf, AppEntry>, dirs: Vec<PathBuf>) -> InStart<'a> {
        let apps = shown.values().map(|a| (&a.id, a)).collect();
        InStart { apps, dirs }
    }

    /// What Start shows for the entry `file` of a package: that entry, or a copy somebody made of
    /// it, which Start reads in its place.
    fn of(&self, file: &Path) -> Option<&'a AppEntry> {
        let id = apps::program_id(&self.dirs, file)?;
        self.apps.get(&id).copied()
    }
}

/// The programs Start shows, by the files of their entries.
fn start_entries() -> HashMap<PathBuf, AppEntry> {
    let (listed, files) = apps::scan_files(&apps::default_dirs());
    (listed.into_iter())
        .filter(|a| a.shown)
        .filter_map(|a| Some((files.get(&a.id)?.path.clone(), a)))
        .collect()
}

/// What the list has for a package's name.
#[derive(Debug, PartialEq, Eq)]
pub enum Named {
    /// Its commands, and the settings that could not be read for whether they call one of them.
    Command(Vec<String>, Vec<String>),
    /// It is installed, but not offered as a command.
    Other,
    Gone,
}

/// Whether `name` is none of `all`, the installed packages. No packages at all are a list that
/// could not be read.
fn is_gone(all: &[Package], name: &str) -> bool {
    !all.is_empty() && all.iter().all(|p| p.name != name)
}

pub fn package_named(name: &str) -> Named {
    let all = installed();
    if is_gone(&all, name) {
        return Named::Gone;
    }
    let shown = start_entries();
    let called = Called::read(Path::new("/"));
    let found = offered_here(&all, &InStart::new(&shown, apps::default_dirs()), &called);
    let commands = (found.into_iter()).find_map(|(p, offer)| match offer {
        Offer::Commands(c) if p.name == name => Some(c),
        _ => None,
    });
    commands.map_or(Named::Other, |c| Named::Command(c, called.unread))
}

/// Where a package puts what runs without anybody starting it: as the computer starts or somebody
/// signs in, by the clock, for a device, or when packages change.
const BY_ITSELF: [&str; 20] = [
    "boot/",
    "etc/apt/apt.conf.d/",
    "etc/boot/",
    "etc/cron",
    "etc/grub.d/",
    "etc/init.d/",
    "etc/initramfs-tools/",
    "etc/kernel/",
    "etc/profile.d/",
    "etc/systemd/",
    "etc/udev/",
    "etc/xdg/autostart/",
    "usr/lib/dracut/",
    "usr/lib/initcpio/",
    "usr/lib/kernel/",
    "usr/lib/systemd/",
    "usr/lib/udev/",
    "usr/share/dbus-1/system-services/",
    "usr/share/initramfs-tools/",
    "usr/share/libalpm/hooks/",
];

/// Whether a package with these `files` has parts that run by themselves.
pub fn runs_by_itself(files: &[String]) -> bool {
    (files.iter()).any(|f| BY_ITSELF.iter().any(|place| f.starts_with(place)))
}

fn packages(shown: &HashMap<PathBuf, AppEntry>) -> Vec<Program> {
    let all = installed();
    let in_start = InStart::new(shown, apps::default_dirs());
    let program = |(p, offer): (&Package, Offer)| match offer {
        Offer::Entries(files) => {
            // The program among several is the one with the shortest name: the rest are its tools.
            let named = |f: PathBuf| Some((in_start.of(&f)?, f));
            let (app, file) = (files.into_iter().filter_map(named))
                .min_by_key(|(a, f)| (a.name.chars().count(), f.clone()))?;
            Some(Program {
                name: startplace::said_name(app),
                kind: Kind::Program,
                size: p.size,
                icon: app.icon.clone(),
                target: vec![file.to_str()?.into()],
            })
        }
        Offer::Commands(_) => Some(Program {
            name: p.name.clone(),
            kind: Kind::Command,
            size: p.size,
            icon: None,
            target: vec!["--package".into(), p.name.clone()],
        }),
    };
    let called = Called::read(Path::new("/"));
    (offered_here(&all, &in_start, &called).into_iter())
        .filter_map(program)
        .collect()
}

/// `at` as `--flatpak=` takes it.
fn scope(at: Installation) -> &'static str {
    at.flag().trim_start_matches('-')
}

fn flatpaks(at: Installation, shown: &HashMap<PathBuf, AppEntry>) -> Vec<Program> {
    let install = match at {
        Installation::System => Install::System,
        Installation::User => Install::User,
    };
    let apps = flatpak::apps(install).unwrap_or_else(|e| {
        log::warn!("the Flatpaks: {e}");
        Vec::new()
    });
    (apps.into_iter())
        .map(|a| {
            let icon = first_icon(&startplace::of_app(at, &a.id), shown).or(Some(a.id));
            Program {
                name: a.name,
                kind: Kind::Flatpak(at),
                size: a.size,
                icon,
                target: vec![format!("--flatpak={}", scope(at)), a.reference],
            }
        })
        .collect()
}

/// The icon `shown` has for the first of `entries` by id, so each read of the list picks the same.
fn first_icon(entries: &startplace::Entries, shown: &HashMap<PathBuf, AppEntry>) -> Option<String> {
    let files: BTreeMap<_, _> = entries.iter().collect();
    files.values().find_map(|&f| shown.get(f)?.icon.clone())
}

fn snaps(shown: &HashMap<PathBuf, AppEntry>) -> Vec<Program> {
    if !snap::present() {
        return Vec::new();
    }
    let snaps = snap::programs().unwrap_or_else(|e| {
        log::warn!("the snaps: {e:?}");
        Vec::new()
    });
    (snaps.into_iter())
        .map(|s| Program {
            icon: s.files.iter().find_map(|f| shown.get(f)?.icon.clone()),
            name: s.title,
            kind: Kind::Snap,
            size: s.size,
            target: vec!["--snap".into(), s.name],
        })
        .collect()
}

fn appimages(shown: &HashMap<PathBuf, AppEntry>) -> Vec<Program> {
    (shown.iter())
        .filter_map(|(entry, app)| {
            let file = reprisefs::appimage::of_entry(app)?;
            Some(Program {
                name: startplace::said_name(app),
                kind: Kind::AppImage,
                size: file.metadata().ok().map(|m| m.len()),
                icon: app.icon.clone(),
                target: vec![entry.to_str()?.into()],
            })
        })
        .collect()
}

fn wine(shown: &HashMap<PathBuf, AppEntry>) -> Vec<Program> {
    let found = wineprograms::prefixes(shown.values(), std::env::home_dir().as_deref());
    (found.iter())
        .flat_map(|prefix| {
            wineprograms::installed(prefix)
                .into_iter()
                .map(move |p| (prefix, p))
        })
        .filter_map(|(prefix, p)| {
            Some(Program {
                name: p.name,
                kind: Kind::Wine,
                size: p.size,
                icon: Some("wine".into()),
                target: vec!["--wine".into(), prefix.to_str()?.into(), p.key],
            })
        })
        .collect()
}

/// Everything the list offers, by name.
pub fn read() -> Vec<Program> {
    let shown = start_entries();
    let mut all = packages(&shown);
    if flatpak::present() {
        all.extend(flatpaks(Installation::System, &shown));
        all.extend(flatpaks(Installation::User, &shown));
    }
    all.extend(snaps(&shown));
    all.extend(appimages(&shown));
    all.extend(wine(&shown));
    all.sort_by_cached_key(|p| (p.name.to_lowercase(), p.target.clone()));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::startcalls::tests::root;

    fn package(name: &str, wants: &[&str]) -> Package {
        Package {
            name: name.into(),
            asked: true,
            wants: wants.iter().map(|w| w.to_string()).collect(),
            ..Package::default()
        }
    }

    #[test]
    fn a_program_with_several_entries_wears_the_first_ones_icon_at_every_read() {
        let entry = |n: usize| {
            let id: DesktopId = format!("org.example.Doom.{n}.desktop").parse().unwrap();
            let text = format!("[Desktop Entry]\nType=Application\nName=D\nExec=d\nIcon=doom{n}\n");
            (id.clone(), apps::parse_desktop_any(&text, &id).unwrap())
        };
        let file = |n: usize| PathBuf::from(format!("/share/{n}.desktop"));
        let shown = (1..9).map(|n| (file(n), entry(n).1)).collect();
        for _ in 0..20 {
            let entries = (0..9).map(|n| (entry(n).0, file(n))).collect();
            let icon = first_icon(&entries, &shown);
            assert_eq!(icon.as_deref(), Some("doom1"), "0 is not shown");
        }
    }

    /// The names of `all` that are offered, each package holding the files `files` gives it.
    fn names(all: &[Package], files: &[(&str, &[&str])]) -> Vec<String> {
        names_with(all, files, &Called::default())
    }

    /// [`names`] on a computer whose settings call `called`.
    fn names_with(all: &[Package], files: &[(&str, &[&str])], called: &Called) -> Vec<String> {
        let of = |p: &Package| {
            let (_, held) = files.iter().find(|(n, _)| *n == p.name)?;
            Some(listed_files(&held.join("\n")))
        };
        let shown = |f: &Path| f == Path::new("/usr/share/applications/editor.desktop");
        let essential = |_: &[&str]| ["coreutils".to_string()].into();
        let shells =
            shells_in("root:x:0:0::/root:/bin/bash\nme:x:1000:1000::/home/user:/usr/bin/fish\n");
        (offered(all, essential, &shells, called, of, shown).into_iter())
            .map(|(p, _)| p.name.clone())
            .collect()
    }

    #[test]
    fn a_command_somebody_installed_is_offered_and_one_another_package_names_is_not() {
        let mut dependency = package("libthing-bin", &[]);
        dependency.asked = false;
        let mut provider = package("curl-lite", &[]);
        provider.provides = vec!["curl=8".into()];
        let all = [
            package("hexyl", &[]),
            package("git", &[]),
            package("lazygit", &["git", "curl", "lazygit"]),
            provider,
            dependency,
        ];
        let bin: &[&str] = &["/usr/bin/tool", "/usr/share/doc/tool/README"];
        let files = all.each_ref().map(|p| (p.name.as_str(), bin));
        assert_eq!(names(&all, &files), ["hexyl", "lazygit"]);
    }

    #[test]
    fn a_package_is_gone_only_when_the_packages_could_be_read() {
        let all = [package("hexyl", &[]), package("fd", &[])];
        assert!(is_gone(&all[1..], "hexyl"));
        assert!(!is_gone(&all, "hexyl"));
        assert!(!is_gone(&[], "hexyl"), "no list tells nothing");
    }

    #[test]
    fn parts_of_the_system_are_not_offered() {
        let tool = "/usr/bin/tool";
        let parts: &[(&str, &[&str])] = &[
            (
                "coreutils",
                &[tool, "/usr/share/applications/editor.desktop"],
            ),
            ("reprise", &[tool, "/usr/share/applications/editor.desktop"]),
            (
                "fish",
                &["/usr/bin/fish", "/usr/share/applications/editor.desktop"],
            ),
            ("bash", &["/bin/bash"]),
            ("openssh", &[tool, "/usr/lib/systemd/system/sshd.service"]),
            ("cron", &[tool, "/lib/systemd/system/cron.service"]),
            ("sudo", &[tool, "/etc/sudoers"]),
            ("login", &[tool, "/etc/pam.d/login"]),
            (
                "limine",
                &["/usr/bin/limine", "/usr/share/limine/BOOTX64.EFI"],
            ),
            ("cifs-utils", &["/usr/bin/mount.cifs"]),
            ("libthing", &[tool, "/usr/lib/libthing.so.1"]),
            ("grub", &[tool, "/etc/grub.d/00_header"]),
            ("linux", &["/usr/lib/modules/7.4/vmlinuz"]),
            (
                "mkinitcpio",
                &["/etc/mkinitcpio.conf", tool, "/usr/lib/initcpio/functions"],
            ),
            ("adduser", &["/usr/sbin/adduser", tool]),
            (
                "btrfs-progs",
                &[tool, "/usr/lib/udev/rules.d/64-btrfs.rules"],
            ),
            (
                "wireplumber",
                &[tool, "/usr/lib/systemd/user/wireplumber.service"],
            ),
            ("fonts", &["/usr/share/fonts/a.ttf"]),
        ];
        let all: Vec<Package> = parts.iter().map(|(n, _)| package(n, &[])).collect();
        assert_eq!(names(&all, parts), [""; 0]);
        let mut standard = package("wget", &[]);
        standard.part = true;
        assert_eq!(names(&[standard], &[("wget", &[tool])]), [""; 0]);
        assert_eq!(
            names(&[package("unread", &[])], &[]),
            [""; 0],
            "no list of its files"
        );
    }

    #[test]
    fn a_command_is_offered_only_when_all_its_files_are_its_own() {
        let module: &[&str] = &[
            "/usr",
            "/usr/bin",
            "/usr/bin/google-authenticator",
            "/usr/lib/x86_64-linux-gnu/security",
            "/usr/lib/x86_64-linux-gnu/security/pam_google_authenticator.la",
            "/usr/lib/x86_64-linux-gnu/security/pam_google_authenticator.so",
            "/usr/share/doc/google-authenticator/totp.html",
            "/usr/share/doc/libpam-google-authenticator/copyright",
            "/usr/share/man/man1/google-authenticator.1.gz",
            "/usr/share/man/man8/pam_google_authenticator.8.gz",
        ];
        let go: &[&str] = &[
            "/.",
            "/usr",
            "/usr/bin",
            "/usr/bin/gh",
            "/usr/share/bash-completion/completions/gh",
            "/usr/share/doc/github-cli/README.md",
            "/usr/share/fish/vendor_completions.d/gh.fish",
            "/usr/share/licenses/github-cli/LICENSE",
            "/usr/share/man/man1/gh-api.1.gz",
            "/usr/share/zsh/site-functions/_gh",
            "/usr/share/lintian/overrides/gh",
            "/usr/share/bug/gh/presubj",
            "/usr/share/menu/gh",
            "/usr/share/doc-base/gh.gh",
        ];
        let python: &[&str] = &[
            "/usr/bin/yt-dlp",
            "/usr/lib/python3",
            "/usr/lib/python3/dist-packages",
            "/usr/lib/python3/dist-packages/yt_dlp-2025.4.30.dist-info/METADATA",
            "/usr/lib/python3/dist-packages/yt_dlp/YoutubeDL.py",
            "/usr/share/doc/yt-dlp/copyright",
            "/etc/yt-dlp.conf",
        ];
        let service: &[&str] = &[
            "/etc/ufw/applications.d/syncthing",
            "/usr/bin/syncthing",
            "/usr/lib/systemd/system/syncthing@.service",
            "/usr/lib/systemd/user/syncthing.service",
            "/usr/share/doc/syncthing/copyright",
        ];
        let files = [
            ("libpam-google-authenticator", module),
            ("github-cli", go),
            ("yt-dlp", python),
            ("syncthing", service),
        ];
        let all = files.map(|(name, _)| package(name, &[]));
        assert_eq!(names(&all, &files), ["github-cli", "yt-dlp"]);
    }

    #[test]
    fn a_command_that_boot_or_sign_in_calls_is_not_offered() {
        let root = root(
            "boot",
            &[
                ("etc/fstab", "/src /dst fuse.bindfs defaults 0 0\n"),
                (
                    "etc/initcpio/post/sign",
                    "#!/usr/bin/env bash\nsbsign --key db.key \"$1\"\n",
                ),
                (
                    "usr/lib/udev/rules.d/80-udisks2.rules",
                    "KERNEL==\"fd*\", ENV{ID_DRIVE_FLOPPY}=\"1\"\n",
                ),
                (
                    "usr/lib/udev/rules.d/69-disk.rules",
                    "RUN+=\"/usr/bin/hdparm\"\n",
                ),
                (
                    "etc/greetd/config.toml",
                    "command = \"cage -s -- gtkgreet\"\n",
                ),
                (
                    "etc/systemd/system/mine.service",
                    "ExecStart=/usr/bin/hexyl /x\nExecStop=/opt/tool/tool\nExecReload=/lib/pv/run\n",
                ),
            ],
        );
        let called = Called::read(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let files: [(&str, &[&str]); 10] = [
            ("bindfs", &["/usr/bin/bindfs"]),
            ("greetd-gtkgreet", &["/usr/bin/gtkgreet"]),
            ("cage", &["/usr/bin/cage"]),
            ("hdparm", &["/usr/bin/hdparm"]),
            ("sbsigntools", &["/usr/bin/sbsign"]),
            ("fd", &["/usr/bin/fd"]),
            ("hexyl", &["/usr/bin/hexyl"]),
            ("tool", &["/usr/bin/toolctl", "/opt/tool/tool"]),
            ("pv", &["/usr/bin/pvctl", "/usr/lib/pv/run"]),
            ("lazygit", &["/usr/bin/lazygit"]),
        ];
        let all = files.map(|(name, _)| package(name, &[]));
        assert_eq!(names_with(&all, &files, &called), ["fd", "lazygit"]);
        assert_eq!(names(&all, &files).len(), 10);
    }

    #[test]
    fn a_program_in_start_that_sign_in_calls_is_offered_but_not_a_login_shell() {
        let root = root(
            "browser",
            &[("etc/profile.d/browser.sh", "BROWSER=firefox\n")],
        );
        let called = Called::read(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let entry = "/usr/share/applications/editor.desktop";
        let files: [(&str, &[&str]); 3] = [
            ("firefox", &["/usr/bin/firefox", entry]),
            ("firefox-bin", &["/usr/bin/firefox"]),
            ("fish", &["/usr/bin/fish", entry]),
        ];
        let all = files.map(|(name, _)| package(name, &[]));
        assert_eq!(names_with(&all, &files, &called), ["firefox"]);
    }

    #[test]
    fn a_package_with_a_service_or_a_hook_runs_by_itself() {
        for list in [
            "/usr/bin/x\n/usr/lib/systemd/system\n/usr/lib/systemd/system/x.service\n",
            "/usr/share/libalpm/hooks/x.hook\n",
            "/lib/udev/rules.d/1.rules\n",
            "/etc/xdg/autostart/x.desktop\n",
        ] {
            assert!(runs_by_itself(&listed_files(list)), "{list}");
        }
        let plain = "/usr/bin/x\n/usr/lib/libx.so\n/usr/lib/systemd/\n";
        assert!(!runs_by_itself(&listed_files(plain)));
    }

    #[test]
    fn only_a_programs_own_places_keep_it_in_the_list() {
        let own = ["hexyl", "hexyl-tool"].into();
        for file in [
            "usr/bin/anything",
            "usr/games/chess",
            "usr/lib/hexyl/a/b.so",
            "usr/libexec/hexyl-tool/x",
            "usr/share/hexyl/x",
            "usr/share/mime/packages/hexyl.xml",
            "usr/lib/python3.14/site-packages/x.py",
            "opt/hexyl/hexyl",
            "etc/hexyl",
            "etc/hexyl/config.toml",
            "etc/hexyl.toml",
        ] {
            assert!(is_its_own(file, &own), "{file}");
        }
        for file in [
            "usr/bin/mount.cifs",
            "usr/bin/fsck.fat",
            "usr/bin/sub/x",
            "usr/sbin/hexyl",
            "usr/lib/hexyl",
            "usr/lib/libhexyl.so",
            "usr/lib/pythonic/x",
            "usr/lib/security/pam_hexyl.so",
            "usr/lib/modules-load.d/hexyl.conf",
            "usr/lib/x86_64-linux-gnu/security/pam_hexyl.so",
            "usr/share/dbus-1/services/hexyl.service",
            "usr/share/mime/hexyl",
            "usr/share/polkit-1/actions/hexyl.policy",
            "etc/pam.d/hexyl",
            "etc/profile.d/hexyl.sh",
            "etc/ld.so.conf.d/hexyl.conf",
            "boot/hexyl",
            "var/lib/hexyl/x",
        ] {
            assert!(!is_its_own(file, &own), "{file}");
        }
    }

    #[test]
    fn a_program_in_start_is_offered_though_nobody_asked_for_it_and_another_package_names_it() {
        let mut all = [package("editor", &[]), package("ide", &["editor"])];
        all[0].asked = false;
        all[0].part = true;
        let entry: &[&str] = &[
            "/usr/bin/editor",
            "/usr/share/applications/editor.desktop",
            "/usr/share/dbus-1/services/editor.service",
        ];
        let files = [("editor", entry), ("ide", &["/usr/share/ide/x"][..])];
        assert_eq!(names(&all, &files), ["editor"]);
    }

    #[test]
    fn a_copy_of_an_entry_stands_for_the_packages_program() {
        let entry = |id: &str| {
            let text = "[Desktop Entry]\nType=Application\nName=Mine\nExec=x\n";
            apps::parse_desktop_any(text, &id.parse().unwrap()).unwrap()
        };
        let packaged = std::env::temp_dir().join(format!("reprise-copied-{}", std::process::id()));
        let folder = packaged.join("applications");
        std::fs::create_dir_all(&folder).unwrap();
        let folder = folder.canonicalize().unwrap();
        let copy = PathBuf::from("/home/user/.local/share/applications/editor.desktop");
        let shown = [(copy, entry("editor.desktop"))].into();
        let in_start = InStart::new(&shown, vec![folder.clone()]);
        let of = |file: &str| in_start.of(&folder.join(file)).map(|a| a.name.as_str());
        let found = (of("editor.desktop"), of("other.desktop"));
        std::fs::remove_dir_all(&packaged).unwrap();
        assert_eq!(found, (Some("Mine"), None));
    }

    #[test]
    fn dpkg_and_pacman_packages_read_alike() {
        let out = "installed\thexyl\tamd64\t1024\toptional\t, libc6 (>= 2.39), a | b:any, , git\t\n\
                   config-files\tgone\tamd64\t1\toptional\t, , , \t\n\
                   installed\twget\tamd64\t3000\tstandard\t, libc6, , \twget-provider (= 1)\n\
                   installed\tsteam\ti386\t1\toptional\t, , , \t\n";
        let asked = ["hexyl", "steam:i386"].into();
        let got = dpkg_packages(out, &asked, "amd64");
        let seen: Vec<_> = got.iter().map(|p| (&*p.name, p.asked, p.part)).collect();
        assert_eq!(
            seen,
            [
                ("hexyl", true, false),
                ("wget", false, true),
                ("steam:i386", true, false)
            ]
        );
        assert_eq!(got[0].wants, ["libc6", "a", "b", "git"]);
        assert_eq!(
            (got[0].size, &*got[1].provides),
            (Some(1 << 20), &["wget-provider".to_string()][..])
        );

        let desc = "%NAME%\nhexyl\n\n%VERSION%\n0.17-1\n\n%SIZE%\n1048576\n\n%DEPENDS%\nglibc>=2\n\n\
                    %OPTDEPENDS%\ngit: for diffs\n\n%PROVIDES%\nxd=1\n";
        let dependency = "%NAME%\nlib\n\n%VERSION%\n1-1\n\n%REASON%\n1\n";
        let got = pacman_packages([desc, dependency].map(String::from).into_iter());
        assert_eq!(got[0].wants, ["glibc", "git"]);
        assert_eq!(
            (got[0].size, got[0].asked, got[1].asked),
            (Some(1 << 20), true, false)
        );
        assert_eq!(got[0].provides, ["xd"]);
        assert_eq!(
            got[0].lists,
            [Path::new("/var/lib/pacman/local/hexyl-0.17-1/files")]
        );
    }

    #[test]
    fn both_lists_of_files_read_as_paths_below_the_root() {
        let pacman = "%FILES%\nusr/\nusr/bin/\nusr/bin/hexyl\n\n%BACKUP%\netc/x\n";
        assert_eq!(commands(&listed_files(pacman)), ["hexyl"]);
        assert_eq!(listed_files(pacman), ["usr/bin/hexyl"]);
        let dpkg = "/.\n/bin\n/bin/hexyl\n/usr/games/chess\n/usr/bin/sub\n/usr/bin/sub/x\n";
        assert_eq!(commands(&listed_files(dpkg)), ["hexyl", "chess"]);
        assert_eq!(listed_files(dpkg).len(), 3, "folders are left out");
    }
}
