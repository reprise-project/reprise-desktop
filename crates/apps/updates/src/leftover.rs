//! What an uninstall leaves that nothing installed needs: the Flatpak runtimes Clean Up removes, and
//! the packages the package manager calls unneeded, which it removes itself. What nothing needed
//! before the uninstall is counted apart, as the package manager's command removes it too.

use std::collections::BTreeSet;
use std::ffi::OsStr;

use reprisefs::cleanup::{self, Runtime};
use reprisefs::sysinfo::{Family, family};
use reprisekit::tr;

use crate::pkgfile::output;

/// What nothing installed needs now.
#[derive(Debug, PartialEq, Eq)]
pub enum Unneeded {
    /// Runtimes and their size in bytes.
    Runtimes(Vec<Runtime>, u64),
    /// Names of the system's packages.
    Packages(BTreeSet<String>),
}

impl Unneeded {
    pub fn runtimes() -> Unneeded {
        let found = cleanup::unused_runtimes_now();
        Unneeded::Runtimes(found.items, found.size)
    }

    pub fn packages() -> Unneeded {
        Unneeded::Packages(match family() {
            Family::Debian => removed(&tool("apt-get", &["-s", "autoremove"])),
            Family::Arch => orphans(),
        })
    }

    /// It read again.
    pub fn again(&self) -> Unneeded {
        match self {
            Unneeded::Runtimes(..) => Unneeded::runtimes(),
            Unneeded::Packages(_) => Unneeded::packages(),
        }
    }

    /// What the sheet says of what `now` has past this, on a system of `family`; None for nothing.
    pub fn note(&self, now: &Unneeded, family: Family) -> Option<String> {
        match (self, now) {
            (Unneeded::Runtimes(old, before), Unneeded::Runtimes(new, size)) => {
                let size = size.saturating_sub(*before);
                let more = size > 0 && new.iter().any(|r| !old.contains(r));
                let size = reprisefs::props::short_size(size);
                more.then(|| tr!("installer-left-runtimes", size = size))
            }
            (Unneeded::Packages(old), Unneeded::Packages(new)) => {
                let count = new.difference(old).count();
                let before = new.len() - count;
                let command = family.pick("sudo pacman -Rs $(pacman -Qdtq)", "sudo apt autoremove");
                (count > 0).then(|| {
                    tr!(
                        "installer-left-packages",
                        count = count,
                        before = before,
                        command = command
                    )
                })
            }
            _ => None,
        }
    }
}

/// What `program` prints; nothing when it fails, as `pacman -Qdtq` does with none to list.
fn tool(program: &str, args: &[&str]) -> String {
    let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    output(program, &args).unwrap_or_default()
}

/// The packages a dry run of `apt-get` removes: its `Remv NAME [VERSION]` lines.
fn removed(dry_run: &str) -> BTreeSet<String> {
    (dry_run.lines())
        .filter_map(|l| l.strip_prefix("Remv ")?.split_whitespace().next())
        .map(String::from)
        .collect()
}

/// The packages installed for others that no longer need them, with those only they need.
fn orphans() -> BTreeSet<String> {
    let lines = |out: String| -> BTreeSet<String> { out.lines().map(String::from).collect() };
    let tops = lines(tool("pacman", &["-Qdtq"]));
    if tops.is_empty() {
        return tops;
    }
    let mut args = vec!["-Rsp", "--print-format", "%n", "--"];
    args.extend(tops.iter().map(String::as_str));
    let all = lines(tool("pacman", &args));
    all.union(&tops).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packages(names: &[&str]) -> Unneeded {
        Unneeded::Packages(names.iter().map(|n| n.to_string()).collect())
    }

    #[test]
    fn only_what_the_uninstall_left_is_told_with_the_way_to_remove_it() {
        let old = packages(&["libold"]);
        assert_eq!(old.note(&packages(&["libold"]), Family::Debian), None);
        let now = packages(&["libold", "libfilezilla", "libpugixml"]);
        assert_eq!(
            old.note(&now, Family::Debian).unwrap(),
            "2 packages that nothing needs now stay. To remove them and 1 left earlier, run \
             \"sudo apt autoremove\" in a terminal."
        );
        let one = packages(&["libpugixml"]);
        assert_eq!(
            packages(&[]).note(&one, Family::Arch).unwrap(),
            "1 package that nothing needs now stays. To remove it, run \
             \"sudo pacman -Rs $(pacman -Qdtq)\" in a terminal."
        );
        let runtime = |id: &str| Runtime {
            id: id.into(),
            arch: "x86_64".into(),
            branch: "25.08".into(),
            system: true,
        };
        let old = Unneeded::Runtimes(vec![runtime("org.kde.Platform")], 1 << 30);
        assert_eq!(old.note(&old, Family::Arch), None);
        let both = vec![runtime("org.kde.Platform"), runtime("org.gnome.Platform")];
        assert_eq!(
            old.note(&Unneeded::Runtimes(both, 3 << 30), Family::Arch)
                .unwrap(),
            "2.00 GB of Flatpak runtimes that no program uses now stay. Clean Up in Disk Usage \
             removes them."
        );
    }

    #[test]
    fn the_packages_apt_would_remove_are_its_remv_lines() {
        let out = "NOTE: This is only a simulation!\n\
                   Reading package lists...\n\
                   The following packages will be REMOVED:\n  libfilezilla47 libpugixml1v5\n\
                   Remv libfilezilla47 [0.50.0-1]\n\
                   Remv libpugixml1v5 [1.14-2] [filezilla:amd64 ]\n";
        assert_eq!(
            removed(out),
            ["libfilezilla47", "libpugixml1v5"].map(String::from).into()
        );
    }
}
