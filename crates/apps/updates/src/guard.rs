//! The packages an uninstall, or a package file's install, may not remove: Reprise's own, and those
//! the system marks essential (pacman's HoldPkg and the `base` package with its members, dpkg's
//! essential, protected and required ones).

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::OnceLock;

use reprisekit::controls::installsheet::Verb;
use reprisekit::tr;

/// The names Reprise's packages install as: packaging/arch's pkgname and provides, the .deb's
/// Package.
pub const OWN: [&str; 2] = ["reprise", "reprise-git"];

/// What pacman.conf ships as HoldPkg, assumed when it sets none.
const HOLD_DEFAULT: [&str; 2] = ["pacman", "glibc"];
const PACMAN_CONF: &str = "/etc/pacman.conf";
pub(crate) const PACMAN_LOCAL: &str = "/var/lib/pacman/local";
const BASE: &str = "base";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// The system marks it essential.
    System,
    /// One of [`OWN`].
    Reprise,
}

/// The packages in `set` (the target and every package that goes with it) a removal may not take,
/// given the names the system marks `essential`: sorted by why, then by name.
pub fn blocks(set: &[&str], essential: &BTreeSet<String>) -> Vec<(Why, String)> {
    let mut out: Vec<(Why, String)> = set
        .iter()
        .filter_map(|&n| {
            let plain = n.split_once(':').map_or(n, |(name, _)| name);
            let why = if OWN.contains(&plain) {
                Why::Reprise
            } else if essential.contains(n) {
                Why::System
            } else {
                return None;
            };
            Some((why, n.to_string()))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// `verb` as a message's `$verb` spells it.
pub fn spelled(verb: Verb) -> &'static str {
    match verb {
        Verb::Install => "install",
        Verb::Uninstall => "uninstall",
    }
}

/// The sheet's note when `verb` would remove non-empty `blocks`: "Uninstalling it would remove
/// glibc (needed by the system) and reprise (part of Reprise)."
pub fn refusal(verb: Verb, blocks: &[(Why, String)]) -> String {
    const LISTED: usize = 6;
    let group = |why: Why, reason: &str| {
        let names: Vec<&str> = (blocks.iter())
            .filter(|(w, _)| *w == why)
            .map(|(_, n)| n.as_str())
            .collect();
        if names.is_empty() {
            return None;
        }
        let mut list = listed(&names[..names.len().min(LISTED)]);
        if names.len() > LISTED {
            list = tr!("guard-more", list = list, count = names.len() - LISTED);
        }
        Some(tr!("guard-group", list = list, reason = reason))
    };
    let parts: Vec<String> = [
        group(Why::System, &tr!("guard-reason-system")),
        group(Why::Reprise, &tr!("guard-reason-reprise")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let parts = match parts.as_slice() {
        [a, b] => tr!("guard-both", first = a.as_str(), second = b.as_str()),
        _ => parts.join(""),
    };
    tr!("guard-refusal", verb = spelled(verb), parts = parts)
}

/// `names` as one list in the locale's way: "a, b, c".
pub fn listed(names: &[&str]) -> String {
    let mut names = names.iter();
    let first = names.next().map(|n| n.to_string()).unwrap_or_default();
    names.fold(first, |list, name| {
        tr!("package-list-next", list = list, name = *name)
    })
}

/// The note for an uninstall's dry run PackageKit refused because it would remove packages the
/// system holds: [`refusal`] listing the packages its `details` name, else the details.
pub fn held(details: &str) -> String {
    match held_names(details) {
        Some(names) => named(&names),
        None => details.into(),
    }
}

/// The packages a backend's hold refusal names: pacman's "glibc: could not remove HoldPkg", or
/// the list after apt's "...the following essential packages: ".
fn held_names(details: &str) -> Option<Vec<&str>> {
    if let Some(name) = details.trim().strip_suffix(": could not remove HoldPkg")
        && is_package(name)
    {
        return Some(vec![name]);
    }
    let (head, list) = details.rsplit_once(": ")?;
    if !(head.ends_with(" packages") || head.ends_with(" package")) {
        return None;
    }
    let names: Vec<&str> = (list.split([',', ' ', '\t', '\n']))
        .filter(|n| !n.is_empty())
        .collect();
    (!names.is_empty() && names.iter().all(|n| is_package(n))).then_some(names)
}

/// The packages a dry run that failed on unmet dependencies says would lose one, from apt's lines
/// "  dpkg: PreDepends: libc6 (>= 2.38) but it is not going to be installed". apt translates the
/// dependency type, so a line is known by its shape: indented, a package name and its colon, the
/// type and its colon, then the package depended on.
pub fn unmet(details: &str) -> Vec<&str> {
    details
        .lines()
        .filter_map(|line| {
            let (name, rest) = line.strip_prefix(' ')?.split_once(": ")?;
            let name = name.trim();
            let (kind, target) = rest.split_once(": ")?;
            let target = target.split_whitespace().next()?;
            (is_package(name) && !kind.trim().is_empty() && is_package(target)).then_some(name)
        })
        .collect()
}

/// The sheet's note for an uninstall of `target` whose dry run failed with `details`, and whether
/// it refuses: [`refusal`] when the target or a package `details` names as losing a dependency is
/// one `essential` (given that set) marks or Reprise's own, else the details as they are.
pub fn dry_run_failed(
    target: &str,
    details: &str,
    essential: impl FnOnce(&[&str]) -> BTreeSet<String>,
) -> (String, bool) {
    let unmet = unmet(details);
    if unmet.is_empty() {
        return (details.into(), false);
    }
    let set: Vec<&str> = std::iter::once(target).chain(unmet).collect();
    let blocks = blocks(&set, &essential(&set));
    if blocks.is_empty() {
        (details.into(), false)
    } else {
        (refusal(Verb::Uninstall, &blocks), true)
    }
}

/// [`refusal`] for an uninstall that would take `names`, each Reprise's own or else the system's.
fn named(names: &[&str]) -> String {
    let all: BTreeSet<String> = names.iter().map(|n| n.to_string()).collect();
    refusal(Verb::Uninstall, &blocks(names, &all))
}

/// Whether `s` can be a pacman or dpkg package name, a dpkg one with its `:arch`.
fn is_package(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-._@:".contains(c))
}

/// HoldPkg's names and patterns in pacman.conf `text`: every HoldPkg line under `[options]`, `#`
/// starting a comment, or pacman's shipped default when there is none.
pub fn hold_pkg(text: &str) -> Vec<String> {
    let mut section = "";
    let mut names = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = s.trim();
            continue;
        }
        if section != "options" {
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == "HoldPkg"
        {
            names.extend(value.split_whitespace().map(String::from));
        }
    }
    if names.is_empty() {
        names = HOLD_DEFAULT.map(String::from).to_vec();
    }
    names
}

/// A package from its pacman local db `desc` file. `depends` holds bare names; `provides` and
/// `conflicts` keep their versions (`libfoo.so=1-64`, `foo<2`).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Desc {
    pub name: String,
    pub version: String,
    pub depends: Vec<String>,
    /// What it can use, without the reason it names.
    pub optional: Vec<String>,
    /// Somebody asked for it: it did not come for another package.
    pub asked: bool,
    /// Its installed size in bytes.
    pub size: Option<u64>,
    groups: Vec<String>,
    pub provides: Vec<String>,
    pub conflicts: Vec<String>,
}

pub(crate) fn desc(text: &str) -> Desc {
    let mut d = Desc {
        asked: true,
        ..Desc::default()
    };
    let mut field = "";
    for line in text.lines() {
        if line.starts_with('%') && line.ends_with('%') {
            field = line;
            continue;
        }
        if line.is_empty() {
            continue;
        }
        match field {
            "%NAME%" => d.name = line.into(),
            "%VERSION%" => d.version = line.into(),
            "%PROVIDES%" => d.provides.push(line.into()),
            "%CONFLICTS%" => d.conflicts.push(line.into()),
            "%REASON%" => d.asked = line != "1",
            "%SIZE%" => d.size = line.parse().ok(),
            "%DEPENDS%" | "%OPTDEPENDS%" => {
                let name = line.split(['<', '>', '=', ':']).next().unwrap_or(line);
                let to = match field {
                    "%DEPENDS%" => &mut d.depends,
                    _ => &mut d.optional,
                };
                to.push(name.trim().into());
            }
            "%GROUPS%" => d.groups.push(line.into()),
            _ => {}
        }
    }
    d
}

/// Whether `name` matches HoldPkg entry `pattern` as pacman's fnmatch does: `*`, `?`, and
/// `[...]` sets with ranges and `!` or `^` negating, `\\` escaping the next character.
fn glob(pattern: &[u8], name: &[u8]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some((b'*', rest)) => (0..=name.len()).any(|i| glob(rest, &name[i..])),
        Some((&p, rest)) => {
            let Some((&c, name_rest)) = name.split_first() else {
                return false;
            };
            let rest = match p {
                b'?' => rest,
                b'[' => match set(rest, c) {
                    Some((true, after)) => after,
                    Some((false, _)) => return false,
                    None if c == b'[' => rest,
                    None => return false,
                },
                b'\\' => match rest.split_first() {
                    Some((&e, after)) if e == c => after,
                    None if c == b'\\' => rest,
                    _ => return false,
                },
                _ if p == c => rest,
                _ => return false,
            };
            glob(rest, name_rest)
        }
    }
}

/// Whether `c` is in the set `pattern` starts (past its `[`), and the pattern after its `]`;
/// `None` for a `[` that closes no set, which then stands for itself.
fn set(pattern: &[u8], c: u8) -> Option<(bool, &[u8])> {
    let (negated, mut p) = match pattern.first() {
        Some(b'!' | b'^') => (true, &pattern[1..]),
        _ => (false, pattern),
    };
    let mut found = false;
    let mut first = true;
    loop {
        let (&lo, rest) = p.split_first()?;
        if lo == b']' && !first {
            return Some((found != negated, rest));
        }
        first = false;
        p = rest;
        if let [b'-', hi, rest @ ..] = p
            && *hi != b']'
        {
            found |= (lo..=*hi).contains(&c);
            p = rest;
        } else {
            found |= lo == c;
        }
    }
}

/// The `desc` files of the packages pacman's local db holds; none without one.
pub(crate) fn pacman_installed() -> impl Iterator<Item = String> {
    std::fs::read_dir(PACMAN_LOCAL)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("desc")).ok())
}

/// What pacman marks essential, from pacman.conf `conf` and the local db's `desc` files: HoldPkg's
/// names and the installed packages its patterns match, the `base` package, what it depends on,
/// and the members of the `base` group.
fn pacman_essential(conf: &str, descs: impl IntoIterator<Item = String>) -> BTreeSet<String> {
    let hold = hold_pkg(conf);
    let mut out: BTreeSet<String> = hold.iter().cloned().collect();
    out.insert(BASE.into());
    for d in descs.into_iter().map(|t| desc(&t)) {
        if d.name == BASE {
            out.extend(d.depends);
        } else if d.groups.iter().any(|g| g == BASE)
            || hold.iter().any(|p| glob(p.as_bytes(), d.name.as_bytes()))
        {
            out.insert(d.name);
        }
    }
    out
}

/// The dpkg format [`dpkg_essential`] reads.
const DPKG_FORMAT: &str = "${Package}\t${Architecture}\t${Essential}\t${Priority}\t${Protected}\n";

/// The packages `dpkg-query -W -f DPKG_FORMAT` lists as `Essential: yes`, `Protected: yes` or
/// `Priority: required`, as apt names them: `name:arch`, and the plain name too for the `native`
/// architecture and `all`, or for every one when `native` is unknown (empty), so the guard
/// refuses rather than misses. A dpkg older than `Protected` leaves that field empty.
pub(crate) fn dpkg_essential(out: &str, native: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for l in out.lines() {
        let mut f = l.split('\t');
        let (Some(name), Some(arch), Some(essential), Some(priority)) =
            (f.next(), f.next(), f.next(), f.next())
        else {
            continue;
        };
        let protected = f.next().unwrap_or("");
        if essential == "yes" || protected == "yes" || priority == "required" {
            names.insert(format!("{name}:{arch}"));
            if native.is_empty() || arch == native || arch == "all" {
                names.insert(name.to_string());
            }
        }
    }
    names
}

/// The packages among `set` this system marks essential: pacman's where its database is, else
/// dpkg's given its `native` architecture (the one `set` was named with), else none.
pub fn essential(set: &[&str], native: &str) -> BTreeSet<String> {
    if Path::new(PACMAN_LOCAL).is_dir() {
        let conf = std::fs::read_to_string(PACMAN_CONF).unwrap_or_default();
        return pacman_essential(&conf, pacman_installed());
    }
    match run(
        "dpkg-query",
        &[&["-W", "-f", DPKG_FORMAT][..], set].concat(),
    ) {
        Ok(out) => dpkg_essential(&out, native),
        Err(_) => BTreeSet::new(),
    }
}

fn run(cmd: &str, args: &[&str]) -> std::io::Result<String> {
    std::process::Command::new(cmd)
        .args(args)
        .stderr(std::process::Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// dpkg's native architecture, kept once read: empty on a pacman system or when dpkg names none,
/// and read again on the next call then.
pub fn native_arch() -> &'static str {
    static NATIVE: OnceLock<String> = OnceLock::new();
    if let Some(native) = NATIVE.get() {
        return native;
    }
    if Path::new(PACMAN_LOCAL).is_dir() {
        return "";
    }
    let out = run("dpkg", &["--print-architecture"]).unwrap_or_default();
    match out.trim() {
        "" => "",
        native => NATIVE.get_or_init(|| native.to_string()),
    }
}

/// Package `name` of architecture `arch` as apt writes it on a system whose native architecture is
/// `native`: `name:arch` for another architecture than `native` and `all`, else the plain name. An
/// empty `native` keeps every name plain, which [`dpkg_essential`] matches.
pub fn arch_name(name: &str, arch: &str, native: &str) -> String {
    if native.is_empty() || arch.is_empty() || arch == native || arch == "all" {
        name.to_string()
    } else {
        format!("{name}:{arch}")
    }
}

/// [`arch_name`] of the package PackageKit id `id` names.
pub fn package_name(id: &str, native: &str) -> String {
    let mut f = id.split(';');
    let name = f.next().unwrap_or(id);
    arch_name(name, f.nth(1).unwrap_or(""), native)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: &[&str]) -> BTreeSet<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_normal_removal_is_allowed() {
        let essential = names(&["glibc", "pacman", "base"]);
        assert!(blocks(&["htop"], &essential).is_empty());
        assert!(blocks(&["foot", "foot-terminfo"], &essential).is_empty());
    }

    #[test]
    fn an_essential_package_in_the_set_blocks_it() {
        let essential = names(&["glibc", "pacman", "base"]);
        let got = blocks(&["libfoo", "pacman", "base"], &essential);
        assert_eq!(
            got,
            [(Why::System, "base".into()), (Why::System, "pacman".into())]
        );
        assert_eq!(
            refusal(Verb::Uninstall, &got),
            "Uninstalling it would remove base, pacman (needed by the system)."
        );
    }

    #[test]
    fn reprise_s_own_package_blocks_it_even_as_the_target() {
        let got = blocks(&["reprise"], &BTreeSet::new());
        assert_eq!(got, [(Why::Reprise, "reprise".into())]);
        assert_eq!(
            refusal(Verb::Uninstall, &got),
            "Uninstalling it would remove reprise (part of Reprise)."
        );
        let both = blocks(&["reprise-git", "glibc", "x"], &names(&["glibc"]));
        assert_eq!(
            refusal(Verb::Uninstall, &both),
            "Uninstalling it would remove glibc (needed by the system) and reprise-git \
             (part of Reprise)."
        );
    }

    #[test]
    fn an_install_that_would_remove_a_guarded_package_says_installing() {
        let got = blocks(&["reprise", "libfoo"], &BTreeSet::new());
        assert_eq!(
            refusal(Verb::Install, &got),
            "Installing it would remove reprise (part of Reprise)."
        );
    }

    #[test]
    fn a_dry_run_packagekit_refused_names_the_held_package() {
        assert_eq!(
            held("guardtest-hold: could not remove HoldPkg"),
            "Uninstalling it would remove guardtest-hold (needed by the system)."
        );
        assert_eq!(
            held("Essential packages would be removed: bash"),
            "Essential packages would be removed: bash"
        );
    }

    #[test]
    fn apt_s_essential_refusal_lists_the_packages_after_the_colon() {
        assert_eq!(
            held("WARNING: You are trying to remove the following essential packages: sed "),
            "Uninstalling it would remove sed (needed by the system)."
        );
        assert_eq!(
            held("WARNING: You are trying to remove the following essential packages: sed bash "),
            "Uninstalling it would remove bash, sed (needed by the system)."
        );
        assert_eq!(
            held("You are trying to remove the following essential packages: sed, reprise"),
            "Uninstalling it would remove sed (needed by the system) and reprise (part of Reprise)."
        );
        assert_eq!(
            held("WARNING: the following essential packages: (none)"),
            "WARNING: the following essential packages: (none)"
        );
    }

    #[test]
    fn apt_s_unmet_dependencies_name_the_packages_that_would_lose_one() {
        let details = "The following packages have unmet dependencies:\n  \
            dpkg: PreDepends: libc6 (>= 2.38) but it is not going to be installed\n  \
            libparted2t64: Depends: libc6 (>= 2.38) but it is not going to be installed\n  \
            libsratom-0-0: Depends: libc6 (>= 2.14) but it is not going to be installed\n";
        assert_eq!(unmet(details), ["dpkg", "libparted2t64", "libsratom-0-0"]);
        assert!(unmet("E: Unable to correct problems, you have held broken packages.").is_empty());
        assert!(unmet("Failed to download: http://archive.ubuntu.com/ubuntu").is_empty());
    }

    /// German apt output, every line from apt's de.po msgstrs (the header, Depends, PreDepends,
    /// "but it is not going to be installed"): one package has a second dependency on an indented
    /// line, and apt-get's "name :" also parses.
    #[test]
    fn translated_unmet_dependencies_are_known_by_their_shape() {
        let details = "Die folgenden Pakete haben unerfüllte Abhängigkeiten:\n  \
            dpkg: Hängt ab von (vorher): libc6 (>= 2.38) soll aber nicht installiert werden\n  \
            libparted2t64: Hängt ab von: libc6 (>= 2.38) soll aber nicht installiert werden\n                 \
            Hängt ab von: libuuid1 (>= 2.16) soll aber nicht installiert werden\n \
            libgcc-s1:i386 : Hängt ab von: libc6:i386 (>= 2.35) soll aber nicht installiert werden\n";
        assert_eq!(unmet(details), ["dpkg", "libparted2t64", "libgcc-s1:i386"]);
    }

    #[test]
    fn an_unknown_native_architecture_refuses_over_every_plain_name() {
        let out = "libc6\tamd64\t\trequired\nlibc6\ti386\t\trequired\n";
        assert_eq!(
            dpkg_essential(out, ""),
            names(&["libc6", "libc6:amd64", "libc6:i386"])
        );
    }

    #[test]
    fn a_foreign_architecture_stays_apart_from_the_native_one() {
        let out =
            "libc6\tamd64\t\trequired\nlibc6\ti386\t\toptional\nbase-files\tall\tyes\trequired\n";
        let essential = dpkg_essential(out, "amd64");
        assert_eq!(
            blocks(
                &["libc6", "libc6:amd64", "libc6:i386", "base-files"],
                &essential
            ),
            [
                (Why::System, "base-files".into()),
                (Why::System, "libc6".into()),
                (Why::System, "libc6:amd64".into())
            ]
        );
    }

    #[test]
    fn a_package_id_names_a_foreign_architecture_as_apt_does() {
        assert_eq!(
            package_name("libc6;2.42-2;i386;installed", "amd64"),
            "libc6:i386"
        );
        assert_eq!(
            package_name("libc6;2.42-2;amd64;installed", "amd64"),
            "libc6"
        );
        assert_eq!(
            package_name("tzdata;2025b-1;all;installed", "amd64"),
            "tzdata"
        );
        assert_eq!(package_name("glibc;2.42-1;x86_64;installed", ""), "glibc");
        assert_eq!(package_name("odd", "amd64"), "odd");
    }

    #[test]
    fn reprise_of_a_foreign_architecture_is_still_reprise_s_own() {
        assert_eq!(
            blocks(&["reprise:amd64", "foo:i386"], &BTreeSet::new()),
            [(Why::Reprise, "reprise:amd64".into())]
        );
    }

    #[test]
    fn a_failed_dry_run_refuses_only_over_an_essential_package() {
        let unmet = "The following packages have unmet dependencies:\n  \
            libparted2t64: Depends: libuuid1 (>= 2.16) but it is not going to be installed\n";
        let refused = |n: &[&str]| -> BTreeSet<String> {
            n.iter()
                .filter(|&&n| n == "libuuid1")
                .map(|n| n.to_string())
                .collect()
        };
        let (note, refuses) = dry_run_failed("libuuid1", unmet, refused);
        assert!(refuses, "the target joins the set it is checked with");
        assert_eq!(
            note,
            refusal(Verb::Uninstall, &[(Why::System, "libuuid1".into())])
        );
        let none = |_: &[&str]| BTreeSet::new();
        assert_eq!(
            dry_run_failed("libuuid1", unmet, none),
            (unmet.into(), false)
        );
        let hold = "error: failed to prepare transaction\nglibc: could not remove HoldPkg";
        let all = |n: &[&str]| n.iter().map(|n| n.to_string()).collect();
        assert_eq!(
            dry_run_failed("glibc", hold, all),
            (hold.into(), false),
            "no unmet line"
        );
    }

    #[test]
    fn names_join_through_the_list_message() {
        assert_eq!(listed(&[]), "");
        assert_eq!(listed(&["glibc"]), "glibc");
        assert_eq!(listed(&["base", "glibc", "pacman"]), "base, glibc, pacman");
    }

    #[test]
    fn a_long_list_is_cut_short() {
        let set = ["a", "b", "c", "d", "e", "f", "g", "h"];
        let got = blocks(&set, &names(&set));
        assert_eq!(
            refusal(Verb::Uninstall, &got),
            "Uninstalling it would remove a, b, c, d, e, f and 2 more (needed by the system)."
        );
    }

    #[test]
    fn own_holds_every_name_the_packaging_installs_as() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../packaging");
        let mut found = BTreeSet::new();
        for pkgbuild in ["arch/PKGBUILD", "arch/local/PKGBUILD"] {
            let text = std::fs::read_to_string(root.join(pkgbuild)).expect("the PKGBUILD reads");
            for line in text.lines() {
                for key in ["pkgname=", "provides="] {
                    if let Some(v) = line.strip_prefix(key) {
                        let v = v.trim_matches(['(', ')']);
                        found.extend(
                            v.split_whitespace()
                                .map(|n| n.trim_matches('\'').to_string()),
                        );
                    }
                }
            }
        }
        let deb = std::fs::read_to_string(root.join("deb/build.sh")).expect("build.sh reads");
        found.extend(
            deb.lines()
                .filter_map(|l| l.strip_prefix("Package: "))
                .map(|n| n.trim().to_string()),
        );
        assert_eq!(found, names(&OWN));
    }

    #[test]
    fn hold_pkg_reads_every_line_of_options_and_skips_comments() {
        let conf = "\
# HoldPkg = commented
[options]
HoldPkg     = pacman glibc  # the defaults
#HoldPkg = nope
HoldPkg = linux
Architecture = auto

[core]
HoldPkg = not-options
Include = /etc/pacman.d/mirrorlist
";
        assert_eq!(hold_pkg(conf), ["pacman", "glibc", "linux"]);
        assert_eq!(
            hold_pkg("[options]\n#HoldPkg = pacman\n"),
            ["pacman", "glibc"]
        );
        assert_eq!(hold_pkg(""), ["pacman", "glibc"]);
    }

    #[test]
    fn pacman_marks_hold_pkg_base_its_depends_and_its_group_essential() {
        let base = "%NAME%\nbase\n\n%VERSION%\n3-3\n\n%DEPENDS%\nfilesystem\nglibc>=2.40\nbash\n\n\
                    %OPTDEPENDS%\nlinux: bare metal support\n";
        let member = "%NAME%\nold-tool\n\n%GROUPS%\nbase\n\n";
        let other = "%NAME%\nhtop\n\n%DEPENDS%\nncurses\n\n%GROUPS%\nutils\n";
        let got = pacman_essential(
            "[options]\nHoldPkg = pacman\n",
            [base, member, other].map(String::from),
        );
        assert_eq!(
            got,
            names(&["base", "bash", "filesystem", "glibc", "old-tool", "pacman"])
        );
    }

    #[test]
    fn dpkg_marks_essential_and_required_packages() {
        let out = "coreutils\tamd64\tyes\trequired\ndpkg\tamd64\tyes\trequired\n\
                   htop\tamd64\t\toptional\nmawk\tamd64\t\trequired\ntzdata\tall\t\timportant\n";
        assert_eq!(
            dpkg_essential(out, "amd64"),
            names(&[
                "coreutils",
                "coreutils:amd64",
                "dpkg",
                "dpkg:amd64",
                "mawk",
                "mawk:amd64"
            ])
        );
    }

    #[test]
    fn dpkg_marks_protected_packages() {
        let out = "linux-image-generic\tamd64\t\toptional\tyes\nhtop\tamd64\t\toptional\t\n\
                   grub-efi-amd64-signed\tamd64\tno\toptional\tyes\nvim\tamd64\t\toptional\tno\n";
        assert_eq!(
            dpkg_essential(out, "amd64"),
            names(&[
                "grub-efi-amd64-signed",
                "grub-efi-amd64-signed:amd64",
                "linux-image-generic",
                "linux-image-generic:amd64"
            ])
        );
    }

    #[test]
    fn hold_pkg_patterns_match_as_fnmatch_does() {
        let yes = [
            ("linux*", "linux"),
            ("linux*", "linux-lts"),
            ("*-firmware", "linux-firmware"),
            ("lib?", "libc"),
            ("nvidia-[0-9]*", "nvidia-550xx"),
            ("python[23]", "python3"),
            ("x[!a-c]", "xd"),
            ("x[^a-c]", "xd"),
            ("[]a]", "]"),
            ("a[-z]", "a-"),
            ("a[", "a["),
            ("\\*", "*"),
            ("glibc", "glibc"),
        ];
        for (p, n) in yes {
            assert!(glob(p.as_bytes(), n.as_bytes()), "{p} matches {n}");
        }
        let no = [
            ("linux*", "util-linux"),
            ("lib?", "lib"),
            ("lib?", "libcc"),
            ("nvidia-[0-9]*", "nvidia-utils"),
            ("x[!a-c]", "xb"),
            ("\\*", "x"),
            ("glibc", "glibc-locales"),
            ("a[", "ab"),
        ];
        for (p, n) in no {
            assert!(!glob(p.as_bytes(), n.as_bytes()), "{p} does not match {n}");
        }
    }

    #[test]
    fn pacman_marks_installed_packages_a_hold_pkg_pattern_matches() {
        let desc = |n: &str| format!("%NAME%\n{n}\n\n%VERSION%\n1-1\n");
        let got = pacman_essential(
            "[options]\nHoldPkg = pacman linux*\n",
            ["linux", "linux-lts", "util-linux", "htop"].map(desc),
        );
        assert_eq!(
            got,
            names(&["base", "linux", "linux*", "linux-lts", "pacman"])
        );
    }
}
