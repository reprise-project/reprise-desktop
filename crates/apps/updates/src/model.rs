//! What reprise-updates knows and says, with no bus.

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use reprisefs::flatpak::Added;
use reprisefs::sysinfo::Family;
use reprisekit::tr;

use crate::access::{self, Access};
use crate::restart::Due;
use crate::worker::Outcome;

/// As PackageKit rates it (firmware maps its urgency onto it, Flatpak and snaps are `Normal`). Most
/// to least urgent, the order inside a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Security,
    Important,
    Bugfix,
    Normal,
    Enhancement,
    Low,
}

impl Kind {
    pub fn label(self) -> String {
        match self {
            Kind::Security => tr!("update-kind-security"),
            Kind::Important => tr!("update-kind-important"),
            Kind::Bugfix => tr!("update-kind-bugfix"),
            Kind::Normal => tr!("update-kind-normal"),
            Kind::Enhancement => tr!("update-kind-enhancement"),
            Kind::Low => tr!("update-kind-low"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Install {
    System,
    User,
    /// One an `installations.d` file adds; see [`Install::added`].
    Added(&'static Added),
}

impl Install {
    /// Kept once for the life of the process, so [`Install`] stays `Copy`.
    pub fn added(a: Added) -> Install {
        static KEPT: Mutex<Vec<&'static Added>> = Mutex::new(Vec::new());
        let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        let found = kept.iter().copied().find(|k| **k == a);
        Install::Added(found.unwrap_or_else(|| {
            let k = Box::leak(Box::new(a));
            kept.push(k);
            k
        }))
    }

    pub fn label(self) -> String {
        match self {
            Install::System => tr!("update-install-system"),
            Install::User => tr!("update-install-user"),
            Install::Added(a) => a.display_name.clone().unwrap_or_else(|| a.id.clone()),
        }
    }
}

/// In list order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Origin {
    Package,
    App(Install),
    Runtime(Install),
    Snap,
    Firmware,
}

impl Origin {
    pub fn group(self) -> Group {
        match self {
            Origin::Package => Group::Packages,
            Origin::App(_) | Origin::Runtime(_) => Group::Flatpak,
            Origin::Snap => Group::Snap,
            Origin::Firmware => Group::Firmware,
        }
    }
}

/// A list heading. A source that is not installed sends nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    Packages,
    Flatpak,
    Snap,
    Firmware,
}

impl Group {
    /// The list's heading on a system of `family`.
    pub fn title(self, family: Family) -> String {
        match self {
            Group::Packages if family == Family::Arch => tr!("update-group-packages-together"),
            Group::Packages => tr!("update-group-packages"),
            Group::Flatpak => tr!("update-group-flatpak"),
            Group::Snap => tr!("update-group-snap"),
            Group::Firmware => tr!("update-group-firmware"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    /// The PackageKit package id (`name;version;arch;data`), the Flatpak ref
    /// (`app/org.example.App/x86_64/stable`), the snap's name, or the fwupd device id.
    pub id: String,
    pub name: String,
    pub current: String,
    pub version: String,
    /// A package's summary, a Flatpak's origin, a snap's publisher or firmware notes.
    pub summary: String,
    pub kind: Kind,
    pub origin: Origin,
}

impl Update {
    /// Unique across sources: a runtime can be in both Flatpak installations under one ref.
    pub fn key(&self) -> String {
        format!("{:?}:{}", self.origin, self.id)
    }

    /// "1.2.2 → 1.2.4"; a Flatpak ref built again under its version says so.
    pub fn version_cell(&self) -> String {
        let flatpak = matches!(self.origin, Origin::App(_) | Origin::Runtime(_));
        if self.current.is_empty() || (self.current == self.version && !flatpak) {
            self.version.clone()
        } else if self.current == self.version {
            tr!("version-new-build", version = self.version.as_str())
        } else {
            format!("{} → {}", self.current, self.version)
        }
    }

    /// Urgency for a package, snap or firmware; app or runtime and installation for a Flatpak ref.
    pub fn type_cell(&self) -> String {
        match self.origin {
            Origin::Package | Origin::Snap | Origin::Firmware => self.kind.label(),
            Origin::App(i) => tr!("update-origin-app", install = i.label()),
            Origin::Runtime(i) => tr!("update-origin-runtime", install = i.label()),
        }
    }

    pub fn about(&self) -> String {
        let what = match self.origin {
            Origin::Package => self.kind.label(),
            _ => self.name.clone(),
        };
        if self.summary.is_empty() {
            what
        } else {
            format!("{what}: {}", self.summary)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    Install,
    Update,
    Uninstall,
}

/// By the ref's id and branch, with its installed name (else the id).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Op {
    pub install: Install,
    pub id: String,
    pub branch: String,
    pub name: String,
    pub change: Change,
    /// The name of the app this one replaces, or of the one that replaces it.
    pub other: Option<String>,
    /// What it gets wide access to that it had not.
    pub access: BTreeSet<Access>,
}

impl Op {
    /// Whether it does what a row does not say by itself.
    pub fn tells(&self) -> bool {
        self.change == Change::Uninstall || !self.access.is_empty()
    }

    /// Its access, and which app takes the place of which.
    fn told(&self) -> String {
        let swap = self.other.as_deref().map(|name| match self.change {
            Change::Uninstall => tr!("update-replaced", name = name),
            _ => tr!("update-replaces", name = name),
        });
        let access = (!self.access.is_empty()).then(|| access::told(&self.access));
        let told: Vec<String> = swap.into_iter().chain(access).collect();
        told.join(" ")
    }

    pub fn same_ref(&self, other: &Op) -> bool {
        (self.install, &self.id, &self.branch) == (other.install, &other.id, &other.branch)
    }

    pub fn is(&self, u: &Update) -> bool {
        let at = match u.origin {
            Origin::App(i) | Origin::Runtime(i) => i,
            Origin::Package | Origin::Snap | Origin::Firmware => return false,
        };
        let mut f = u.id.split('/').skip(1);
        at == self.install
            && f.next() == Some(self.id.as_str())
            && f.nth(1) == Some(self.branch.as_str())
    }
}

/// With the branch when another of `ops` has its id, and the installation when that has both.
pub fn needs_names(ops: &[Op]) -> Vec<String> {
    let alike =
        |op: &Op, same: fn(&Op, &Op) -> bool| ops.iter().filter(|o| same(o, op)).count() > 1;
    (ops.iter())
        .map(|op| {
            let (name, branch) = (op.name.as_str(), op.branch.as_str());
            if alike(op, |a, b| a.id == b.id && a.branch == b.branch) {
                let install = op.install.label();
                tr!(
                    "needs-name-branch-install",
                    name = name,
                    branch = branch,
                    install = install
                )
            } else if alike(op, |a, b| a.id == b.id) {
                tr!("needs-name-branch", name = name, branch = branch)
            } else {
                op.name.clone()
            }
        })
        .collect()
}

/// `op`'s branch stands for a version; [`Op::is`] knows the row by its id.
pub fn brought_row(op: &Op, name: String) -> Update {
    let (kind, origin) = match &op.other {
        Some(_) => ("app", Origin::App(op.install)),
        None => ("runtime", Origin::Runtime(op.install)),
    };
    Update {
        id: format!("{kind}/{}//{}", op.id, op.branch),
        name,
        current: String::new(),
        version: op.branch.clone(),
        summary: op.told(),
        kind: Kind::Normal,
        origin,
    }
}

/// The row of `u`, whose operation `op` does more than update it.
pub fn told_row(op: &Op, u: &Update) -> Update {
    Update {
        summary: op.told(),
        ..u.clone()
    }
}

/// What the plan `ops` does beyond updating `picked` and what is `allowed`. None when a picked
/// update is missing from the plan, which then was not read right.
pub fn unpicked(ops: &[Op], picked: &[Update], allowed: &[Op]) -> Option<Vec<Op>> {
    if !picked.iter().all(|u| ops.iter().any(|op| op.is(u))) {
        return None;
    }
    let expected = |op: &Op| !op.tells() && picked.iter().any(|u| op.is(u));
    Some(
        (ops.iter())
            .filter(|op| !expected(op) && !allowed.contains(op))
            .cloned()
            .collect(),
    )
}

pub fn sort(updates: &mut [Update]) {
    updates.sort_by_cached_key(|u| (u.origin.group(), u.kind, u.origin, u.name.to_lowercase()));
}

pub type Found = Vec<(Group, Result<Vec<Update>, String>)>;

/// A source that answered replaces its updates, one that failed keeps them,
/// and one that sent nothing (no longer installed) loses them. Returns the first failure too.
pub fn merge(old: &[Update], found: Found) -> (Vec<Update>, Option<String>) {
    let mut out = Vec::new();
    let mut failed = None;
    for (group, result) in found {
        match result {
            Ok(u) => out.extend(u),
            Err(why) => {
                out.extend(old.iter().filter(|u| u.origin.group() == group).cloned());
                failed.get_or_insert(why);
            }
        }
    }
    sort(&mut out);
    (out, failed)
}

/// A malformed id is its own name with no version.
pub fn split_package_id(id: &str) -> (&str, &str) {
    let mut parts = id.split(';');
    let name = parts.next().unwrap_or(id);
    let version = parts.next().unwrap_or("");
    (name, version)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Restart {
    #[default]
    None,
    Session,
    System,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Unchecked,
    Checking,
    Ready,
    /// `fraction` is 0 to 1; `request` is what a device needs of the user before it carries on.
    Installing {
        fraction: Option<f64>,
        doing: String,
        request: Option<String>,
    },
    Installed(Restart),
    /// Stopped before it began: the picked updates bring along this many more, now checked, and
    /// this many programs get wide access.
    Needs(usize, usize),
    /// The system was updated outside an install here and needs a restart (see `restart`).
    RestartDue(crate::restart::Due),
    Failed(String),
}

impl Phase {
    pub fn busy(&self) -> bool {
        matches!(self, Phase::Checking | Phase::Installing { .. })
    }
}

pub fn count(n: usize) -> String {
    tr!("update-count", count = n)
}

/// How much a check fetches before it reads the sources, least first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fetch {
    /// Nothing: Flatpak reads its cached remote summaries too.
    Nothing,
    /// What reading needs: Flatpak's remote summaries.
    Read,
    /// Package lists, Flatpak appstream data and due firmware metadata: the scheduled check, which
    /// fetches [`Fetch::Nothing`] instead while the connection is metered.
    Due,
    /// Check Now: all firmware metadata too, metered or not.
    All,
}

/// `picked` is how many of `updates` are checked for install.
pub fn headline(phase: &Phase, updates: &[Update], picked: usize) -> String {
    match phase {
        Phase::Unchecked => tr!("headline-unchecked"),
        Phase::Checking => tr!("headline-checking"),
        Phase::Ready if updates.is_empty() => tr!("headline-up-to-date"),
        Phase::Ready if picked == 0 => {
            tr!("headline-none-selected", updates = count(updates.len()))
        }
        Phase::Ready if picked < updates.len() => tr!(
            "headline-some-selected",
            picked = picked,
            updates = count(updates.len())
        ),
        Phase::Ready => tr!(
            "headline-available",
            updates = count(updates.len()),
            count = updates.len()
        ),
        Phase::Installing {
            request: Some(r), ..
        } => r.clone(),
        Phase::Installing { .. } => tr!("headline-installing"),
        Phase::Installed(Restart::System) | Phase::RestartDue(_) if picked > 0 => {
            tr!(
                "headline-restart-picked",
                updates = count(picked),
                picked = picked
            )
        }
        Phase::Installed(Restart::System) => tr!("headline-installed-restart"),
        Phase::Installed(Restart::Session) => tr!("headline-installed-logoff"),
        Phase::Installed(Restart::None) => tr!("headline-installed"),
        Phase::RestartDue(Due::System) => tr!("headline-due-system"),
        Phase::RestartDue(Due::Reprise) => tr!("headline-due-reprise"),
        Phase::Needs(count, 0) => tr!("headline-needs", count = *count),
        Phase::Needs(count, apps) => {
            tr!("headline-needs-access", count = *count, apps = *apps)
        }
        Phase::Failed(message) => message.clone(),
    }
}

/// The headline over an empty list from a check that left the system packages out.
pub fn none_found() -> String {
    tr!("headline-none-found")
}

/// What the last check left out, which the line under the list says while nothing runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    /// A scheduled check fetched nothing on a metered connection.
    pub metered: bool,
    /// PackageKit is not installed, so system packages were not checked.
    pub packages: bool,
}

/// The sources this account installs from with no other person's password. Firmware is left to
/// fwupd, which installs signed firmware for anyone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rights {
    pub packages: bool,
    pub flatpak: bool,
    pub snaps: bool,
}

impl Rights {
    pub const ALL: Rights = Rights {
        packages: true,
        flatpak: true,
        snaps: true,
    };

    /// The user's own Flatpak installation asks nobody.
    pub fn covers(self, u: &Update) -> bool {
        match u.origin {
            Origin::Package => self.packages,
            Origin::App(Install::User) | Origin::Runtime(Install::User) => true,
            Origin::App(_) | Origin::Runtime(_) => self.flatpak,
            Origin::Snap => self.snaps,
            Origin::Firmware => true,
        }
    }

    pub fn mine(self, updates: &[Update]) -> Vec<Update> {
        updates.iter().filter(|u| self.covers(u)).cloned().collect()
    }
}

/// The headline over `updates` none of which this account can install: an administrator does.
pub fn admin_headline(updates: &[Update]) -> String {
    tr!(
        "headline-available-admin",
        updates = count(updates.len()),
        count = updates.len()
    )
}

pub fn progress_line(phase: &Phase, skipped: Skipped) -> String {
    match phase {
        Phase::Installing {
            fraction, doing, ..
        } => match fraction {
            Some(f) => tr!(
                "progress-line",
                doing = doing.as_str(),
                percent = ((f * 100.0).round() as i32).to_string()
            ),
            None => doing.clone(),
        },
        Phase::Checking => String::new(),
        _ if skipped.metered => tr!("check-skipped-metered"),
        _ if skipped.packages => tr!("check-skipped-packages"),
        _ => String::new(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayLook {
    pub icon: &'static str,
    pub tip: String,
    pub active: bool,
}

/// An empty list does not read as up to date while system packages were not checked.
pub fn tray_look(phase: &Phase, updates: &[Update], skipped: Skipped) -> TrayLook {
    let urgent = has_security(updates);
    let available = if urgent {
        "software-update-urgent"
    } else {
        "software-update-available"
    };
    match phase {
        Phase::Installing { fraction, .. } => TrayLook {
            icon: "software-update-available",
            tip: match fraction {
                Some(f) => tr!(
                    "tip-installing-percent",
                    percent = ((f * 100.0).round() as i32).to_string()
                ),
                None => tr!("tip-installing"),
            },
            active: true,
        },
        Phase::Installed(Restart::System) => TrayLook {
            icon: "system-reboot",
            tip: tr!("tip-restart"),
            active: true,
        },
        Phase::RestartDue(Due::System) => TrayLook {
            icon: "system-reboot",
            tip: tr!("tip-due-system"),
            active: true,
        },
        Phase::RestartDue(Due::Reprise) => TrayLook {
            icon: "system-reboot",
            tip: tr!("tip-due-reprise"),
            active: true,
        },
        Phase::Installed(Restart::Session) => TrayLook {
            icon: "system-log-out",
            tip: tr!("tip-logoff"),
            active: true,
        },
        _ if updates.is_empty() => TrayLook {
            icon: "software-update-available",
            tip: match skipped.packages {
                true => tr!("tip-none-found"),
                false => tr!("tip-up-to-date"),
            },
            active: false,
        },
        _ => TrayLook {
            icon: available,
            tip: tr!(
                "tip-available",
                updates = count(updates.len()),
                count = updates.len()
            ),
            active: true,
        },
    }
}

/// The ids a balloon already announced, so a repeat check stays quiet.
#[derive(Debug, Default)]
pub struct Announced(BTreeSet<String>);

impl Announced {
    /// Announces them all; true when one is new. One that went away is news again if it returns.
    pub fn news(&mut self, updates: &[Update]) -> bool {
        let now: BTreeSet<String> = updates.iter().map(Update::key).collect();
        let news = now.difference(&self.0).next().is_some();
        self.0 = now;
        news
    }
}

pub fn has_security(updates: &[Update]) -> bool {
    updates.iter().any(|u| u.kind == Kind::Security)
}

pub fn news_balloon(updates: &[Update]) -> (String, String) {
    let summary = if has_security(updates) {
        tr!("balloon-news-security")
    } else {
        tr!("balloon-news")
    };
    (
        summary,
        tr!(
            "balloon-news-body",
            updates = count(updates.len()),
            count = updates.len()
        ),
    )
}

pub fn check_failed(why: &str) -> String {
    tr!("check-failed", why = clipped(why))
}

/// The most of a reason that shows, in characters: other programs word them.
const REASON_MOST: usize = 600;

fn clipped(why: &str) -> String {
    match why.char_indices().nth(REASON_MOST) {
        Some((end, _)) => format!("{}...", &why[..end]),
        None => why.into(),
    }
}

/// What an install that ended has to say beside its restart: first, whole, the programs that got
/// access nobody was told, then why the others failed. Empty when all went well.
pub fn install_why(done: &Outcome) -> String {
    let late = done.late.iter().map(|(name, access)| {
        let access = access::told(access);
        tr!("install-late-access", name = name.as_str(), access = access)
    });
    let dismissed = in_part(done).then(|| tr!("installer-password-dismissed"));
    let failed = clipped(&done.failures.join(" "));
    let why: Vec<String> = (late.chain(dismissed))
        .chain([failed].into_iter().filter(|f| !f.is_empty()))
        .collect();
    why.join(" ")
}

/// A dismissed prompt kept some updates out. One that kept all out needs no word.
fn in_part(done: &Outcome) -> bool {
    done.dismissed && done.installed.is_some()
}

/// The balloon's title and the headline over `why` ([`install_why`]).
pub fn install_ended(done: &Outcome, why: &str) -> (String, String) {
    let whole = done.failures.is_empty() && !in_part(done);
    match (done.installed.is_some(), whole) {
        (_, true) => (tr!("install-late-title"), tr!("install-late", why = why)),
        (true, false) => (
            tr!("install-some-failed-title"),
            tr!("install-some-failed", why = why),
        ),
        (false, false) => (
            tr!("install-failed-title"),
            tr!("install-failed", why = why),
        ),
    }
}

pub fn installed_balloon(restart: Restart, skipped: Skipped) -> (String, String) {
    let body = match restart {
        Restart::System => tr!("balloon-installed-restart"),
        Restart::Session => tr!("balloon-installed-logoff"),
        Restart::None if skipped.packages => tr!("balloon-installed-none-found"),
        Restart::None => tr!("balloon-installed-none"),
    };
    (tr!("balloon-installed-title"), body)
}

pub fn restart_balloon(due: Due) -> (String, String) {
    match due {
        Due::System => (tr!("balloon-due-system-title"), tr!("balloon-due-system")),
        Due::Reprise => (tr!("balloon-due-reprise-title"), tr!("balloon-due-reprise")),
    }
}

/// `now` holds the install until it is done, else it finishes the update afterwards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub message: String,
    pub now: bool,
}

pub fn request_balloon(r: &Request) -> (String, String) {
    let summary = if r.now {
        tr!("balloon-request-now")
    } else {
        tr!("balloon-request-later")
    };
    (summary, r.message.clone())
}

/// A request to do now, which only the headline showed.
pub fn closed_balloon(phase: &Phase) -> Option<(String, String)> {
    match phase {
        Phase::Installing {
            request: Some(message),
            ..
        } => Some(request_balloon(&Request {
            message: message.clone(),
            now: true,
        })),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_install_tells_late_access_whole_and_first_then_a_bounded_reason() {
        let late = || ("Pinball".to_string(), BTreeSet::from([Access::Files]));
        let failed = |why: &str| vec![why.to_string()];
        let long = "word ".repeat(400);
        let pinball = "Pinball can do more now than Reprise could tell before. \
                       It can read and change all your files. If you do not want that, \
                       click Programs... and uninstall it.";
        let dismissed = "Some updates could not be installed. The password prompt was dismissed.";
        for (installed, dismissed, late, failures, starts, ends) in [
            (
                true,
                false,
                vec![],
                vec![],
                "The updates were installed. ",
                "",
            ),
            (false, true, vec![], vec![], "", ""),
            (true, true, vec![], vec![], dismissed, "was dismissed."),
            (
                true,
                false,
                vec![late()],
                vec![],
                "The updates were installed. Pinball",
                pinball,
            ),
            (
                true,
                false,
                vec![late()],
                failed("Busy."),
                "Some updates could not be installed. Pinball",
                "uninstall it. Busy.",
            ),
            (
                false,
                false,
                vec![],
                failed(&long),
                "The updates could not be installed. word",
                "...",
            ),
        ] {
            let done = Outcome {
                installed: installed.then_some(Restart::None),
                dismissed,
                late,
                failures,
            };
            let why = install_why(&done);
            assert!(why.ends_with(ends) && why.len() < 900, "{why}");
            assert_eq!(why.is_empty(), ends.is_empty());
            let (_, said) = install_ended(&done, &why);
            assert!(said.starts_with(starts), "{said}");
        }
    }

    #[test]
    fn counts_of_a_thousand_or_more_have_no_group_separator() {
        assert_eq!(count(1234), "1234 updates");
        assert_eq!(
            tray_look(
                &Phase::Ready,
                &vec![pkg("a", Kind::Normal); 1234],
                Skipped::default()
            )
            .tip,
            "1234 updates are available"
        );
    }

    #[test]
    fn a_reprise_upgrade_says_logging_off_is_enough() {
        let line = headline(&Phase::RestartDue(Due::Reprise), &[], 0);
        assert!(line.starts_with("Reprise was updated. Log off"), "{line}");
        let (summary, body) = restart_balloon(Due::Reprise);
        assert_eq!(summary, "Reprise was updated");
        assert!(body.starts_with("Log off and back on"), "{body}");
        let system = headline(&Phase::RestartDue(Due::System), &[], 0);
        assert!(system.contains("Some devices may not work"), "{system}");
    }

    #[test]
    fn closing_on_a_request_to_do_now_balloons_it_and_closing_otherwise_does_not() {
        let installing = |request: Option<&str>| Phase::Installing {
            fraction: Some(0.5),
            doing: "Waiting for you".into(),
            request: request.map(String::from),
        };
        let replug = "Unplug Webcam and plug it back in to continue the update.";
        assert_eq!(
            closed_balloon(&installing(Some(replug))),
            Some(("Firmware update needs you".into(), replug.into()))
        );
        assert_eq!(closed_balloon(&installing(None)), None);
        assert_eq!(closed_balloon(&Phase::Ready), None);
    }

    fn pkg(name: &str, kind: Kind) -> Update {
        Update {
            id: format!("{name};1.0;x86_64;repo"),
            name: name.into(),
            current: String::new(),
            version: "1.0".into(),
            summary: String::new(),
            kind,
            origin: Origin::Package,
        }
    }

    fn from(name: &str, origin: Origin) -> Update {
        Update {
            origin,
            ..pkg(name, Kind::Normal)
        }
    }

    #[test]
    fn groups_come_in_order_and_apps_before_runtimes() {
        let mut u = vec![
            from("webcam", Origin::Firmware),
            from("Platform", Origin::Runtime(Install::User)),
            from("zlib", Origin::Package),
            from("Editor", Origin::App(Install::System)),
            pkg("openssl", Kind::Security),
        ];
        sort(&mut u);
        let names: Vec<&str> = u.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(names, ["openssl", "zlib", "Editor", "Platform", "webcam"]);
    }

    #[test]
    fn a_failed_source_keeps_its_updates_and_a_gone_one_drops_them() {
        let old = [
            from("zlib", Origin::Package),
            from("Editor", Origin::App(Install::User)),
            from("webcam", Origin::Firmware),
        ];
        let found: Found = vec![
            (Group::Packages, Ok(vec![from("bash", Origin::Package)])),
            (Group::Flatpak, Err("No network.".into())),
        ];
        let (u, failed) = merge(&old, found);
        let names: Vec<&str> = u.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(names, ["bash", "Editor"]);
        assert_eq!(failed.as_deref(), Some("No network."));
    }

    #[test]
    fn the_cells_show_the_version_step_and_the_flatpak_kind() {
        let mut fw = from("webcam", Origin::Firmware);
        fw.current = "1.2.2".into();
        fw.version = "1.2.4".into();
        assert_eq!(fw.version_cell(), "1.2.2 → 1.2.4");
        assert_eq!(fw.type_cell(), "Update");
        assert_eq!(pkg("bash", Kind::Normal).version_cell(), "1.0");
        let rt = from("Platform", Origin::Runtime(Install::System));
        assert_eq!(rt.type_cell(), "Runtime (system)");
        assert_eq!(
            from("Editor", Origin::App(Install::User)).type_cell(),
            "Application (user)"
        );
        // One ref in both installations is two updates.
        let user = from("Platform", Origin::Runtime(Install::User));
        assert_ne!(rt.key(), user.key());
    }

    #[test]
    fn a_package_id_splits_into_name_and_version() {
        assert_eq!(
            split_package_id("firefox;131.0-1;x86_64;extra"),
            ("firefox", "131.0-1")
        );
        assert_eq!(split_package_id("odd"), ("odd", ""));
    }

    #[test]
    fn security_updates_sort_first_then_by_name() {
        let mut u = vec![
            pkg("zlib", Kind::Normal),
            pkg("Bash", Kind::Normal),
            pkg("openssl", Kind::Security),
        ];
        sort(&mut u);
        let names: Vec<&str> = u.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(names, ["openssl", "Bash", "zlib"]);
    }

    #[test]
    fn the_headline_counts_and_agrees_in_number() {
        let one = [pkg("a", Kind::Normal)];
        let two = [pkg("a", Kind::Normal), pkg("b", Kind::Normal)];
        assert_eq!(
            headline(&Phase::Ready, &one, 1),
            "1 update is available for your computer. Click Install to download and install it."
        );
        assert!(headline(&Phase::Ready, &two, 2).starts_with("2 updates are available"));
        assert_eq!(
            headline(&Phase::Ready, &[], 0),
            "Your computer is up to date."
        );
    }

    #[test]
    fn the_headline_counts_the_checked_updates_when_some_are_unchecked() {
        let one = [pkg("a", Kind::Normal)];
        let eight: Vec<Update> = (0..8)
            .map(|i| pkg(&format!("p{i}"), Kind::Normal))
            .collect();
        assert_eq!(
            headline(&Phase::Ready, &eight, 5),
            "5 of 8 updates selected. Click Install to download and install them."
        );
        assert_eq!(
            headline(&Phase::Ready, &eight, 1),
            "1 of 8 updates selected. Click Install to download and install it."
        );
        assert_eq!(
            headline(&Phase::Ready, &eight, 0),
            "0 of 8 updates selected. Check the updates you want to install."
        );
        assert_eq!(
            headline(&Phase::Ready, &one, 0),
            "0 of 1 update selected. Check the updates you want to install."
        );
        assert!(headline(&Phase::Ready, &eight, 8).starts_with("8 updates are available"));
    }

    #[test]
    fn the_icon_hides_with_nothing_to_do() {
        assert!(!tray_look(&Phase::Ready, &[], Skipped::default()).active);
        assert!(!tray_look(&Phase::Unchecked, &[], Skipped::default()).active);
        let look = tray_look(&Phase::Ready, &[pkg("a", Kind::Normal)], Skipped::default());
        assert!(look.active);
        assert_eq!(look.tip, "1 update is available");
        assert_eq!(look.icon, "software-update-available");
        let urgent = tray_look(
            &Phase::Ready,
            &[pkg("openssl", Kind::Security)],
            Skipped::default(),
        );
        assert_eq!(urgent.icon, "software-update-urgent");
        assert!(tray_look(&Phase::Installed(Restart::System), &[], Skipped::default()).active);
    }

    #[test]
    fn without_packagekit_the_tip_and_balloon_claim_no_more_than_was_checked() {
        let unchecked = Skipped {
            metered: false,
            packages: true,
        };
        assert_eq!(
            tray_look(&Phase::Ready, &[], Skipped::default()).tip,
            "Your computer is up to date"
        );
        assert_eq!(
            tray_look(&Phase::Ready, &[], unchecked).tip,
            "No updates were found"
        );
        assert_eq!(
            installed_balloon(Restart::None, Skipped::default()).1,
            "Your computer is up to date."
        );
        assert_eq!(
            installed_balloon(Restart::None, unchecked).1,
            "No other updates were found."
        );
    }

    #[test]
    fn a_skipped_check_says_so_until_a_check_runs() {
        let metered = Skipped {
            metered: true,
            packages: true,
        };
        let said = progress_line(&Phase::Ready, metered);
        assert_eq!(
            said,
            "Reprise skips scheduled checks on a metered connection. Click Check Now to check."
        );
        assert_eq!(progress_line(&Phase::Unchecked, metered), said);
        assert_eq!(progress_line(&Phase::Checking, metered), "");
        assert_eq!(progress_line(&Phase::Ready, Skipped::default()), "");
    }

    #[test]
    fn without_packagekit_the_line_says_system_packages_are_not_checked() {
        let packages = Skipped {
            metered: false,
            packages: true,
        };
        assert_eq!(
            progress_line(&Phase::Ready, packages),
            "System packages are not checked because PackageKit is not installed."
        );
        assert_eq!(progress_line(&Phase::Checking, packages), "");
    }

    #[test]
    fn an_account_installs_only_what_its_rights_cover() {
        let system = from("Platform", Origin::Runtime(Install::System));
        let own = from("Editor", Origin::App(Install::User));
        let bash = pkg("bash", Kind::Normal);
        let cam = from("webcam", Origin::Firmware);
        let standard = Rights {
            packages: false,
            flatpak: false,
            snaps: false,
        };
        assert!(Rights::ALL.covers(&bash) && Rights::ALL.covers(&system));
        assert!(!standard.covers(&system) && !standard.covers(&bash));
        assert!(standard.covers(&own), "the user's own installation");
        assert!(standard.covers(&cam), "fwupd decides on firmware");
        let flatpak = Rights {
            flatpak: true,
            ..standard
        };
        assert_eq!(
            flatpak.mine(&[bash, system.clone(), own.clone()]),
            [system, own]
        );
        assert_eq!(
            admin_headline(&[pkg("bash", Kind::Normal)]),
            "1 update is available for your computer. An administrator of this computer can install it."
        );
    }

    #[test]
    fn an_install_shows_its_progress() {
        let p = Phase::Installing {
            fraction: Some(0.426),
            doing: "Downloading firefox".into(),
            request: None,
        };
        assert_eq!(
            progress_line(&p, Skipped::default()),
            "Downloading firefox (43%)"
        );
        assert_eq!(
            tray_look(&p, &[], Skipped::default()).tip,
            "Installing updates (43%)"
        );
        assert!(p.busy());
        assert!(!Phase::Ready.busy());
    }

    #[test]
    fn only_a_new_update_is_news() {
        let mut a = Announced::default();
        assert!(!a.news(&[]), "nothing is no news");
        let first = [pkg("a", Kind::Normal)];
        assert!(a.news(&first));
        assert!(!a.news(&first), "the same update again");
        let both = [pkg("a", Kind::Normal), pkg("b", Kind::Normal)];
        assert!(a.news(&both), "b is new");
        assert!(!a.news(&first), "one went away");
        assert!(a.news(&both), "and came back");
    }

    fn flatpak_ref(id: &str, name: &str, origin: Origin) -> Update {
        Update {
            id: id.into(),
            ..from(name, origin)
        }
    }

    fn op(id: &str, branch: &str, name: &str) -> Op {
        Op {
            install: Install::System,
            id: id.into(),
            branch: branch.into(),
            name: name.into(),
            change: Change::Update,
            other: None,
            access: BTreeSet::new(),
        }
    }

    #[test]
    fn a_picked_app_brings_along_its_unchecked_runtime_and_unlisted_extensions() {
        let app = flatpak_ref(
            "app/org.telegram.desktop/x86_64/stable",
            "Telegram",
            Origin::App(Install::System),
        );
        let platform = flatpak_ref(
            "runtime/org.gnome.Platform/x86_64/51",
            "GNOME Application Platform version 51",
            Origin::Runtime(Install::System),
        );
        let ops = [
            op(
                "org.gnome.Platform.Locale",
                "51",
                "org.gnome.Platform.Locale",
            ),
            op(
                "org.gnome.Platform",
                "51",
                "GNOME Application Platform version 51",
            ),
            op("org.telegram.desktop", "stable", "Telegram"),
        ];
        let names = |v: Option<Vec<Op>>| v.unwrap().into_iter().map(|o| o.id).collect::<Vec<_>>();

        let needs = unpicked(&ops, std::slice::from_ref(&app), &[]).unwrap();
        assert_eq!(
            names(Some(needs.clone())),
            ["org.gnome.Platform.Locale", "org.gnome.Platform"]
        );
        assert!(needs[1].is(&platform), "the runtime is the unchecked row");
        assert!(!needs[0].is(&platform));

        let both = [app.clone(), platform.clone()];
        assert_eq!(
            names(unpicked(&ops, &both, &[])),
            ["org.gnome.Platform.Locale"]
        );
        assert!(
            unpicked(&ops, &both, &needs[..1]) == Some(Vec::new()),
            "the named extension is allowed and the runtime picked"
        );

        let user = Update {
            origin: Origin::Runtime(Install::User),
            ..platform
        };
        assert!(
            !ops[1].is(&user),
            "a ref in the other installation is another update"
        );
    }

    #[test]
    fn a_plan_missing_a_picked_update_is_not_read() {
        let app = flatpak_ref(
            "app/org.telegram.desktop/x86_64/stable",
            "Telegram",
            Origin::App(Install::System),
        );
        let ops = [op(
            "org.gnome.Platform",
            "51",
            "GNOME Application Platform version 51",
        )];
        assert_eq!(unpicked(&ops, std::slice::from_ref(&app), &[]), None);
        assert_eq!(
            unpicked(&[], &[app], &[]),
            None,
            "an empty plan for a picked update"
        );
    }

    #[test]
    fn the_headline_counts_what_the_picked_updates_bring_along() {
        assert_eq!(
            headline(&Phase::Needs(1, 0), &[], 0),
            "What you picked needs 1 more update, now checked in the list. Click Install again to go ahead."
        );
        let two = Phase::Needs(2, 0);
        assert_eq!(
            headline(&two, &[], 0),
            "What you picked needs 2 more updates, now checked in the list. Click Install again to go ahead."
        );
        assert!(!two.busy(), "Install stays enabled");
        assert_eq!(
            headline(&Phase::Needs(0, 1), &[], 0),
            "1 program gets wide access: read its line under the list, then click Install again."
        );
        assert_eq!(
            headline(&Phase::Needs(1, 2), &[], 0),
            "1 more update is needed, now checked. 2 programs get wide access: read their lines \
             under the list, then click Install again."
        );
    }

    #[test]
    fn a_brought_row_is_its_operation_s() {
        let gl = op("org.freedesktop.Platform.GL.default", "26.08", "Mesa");
        let row = brought_row(&gl, "Mesa".into());
        assert!(gl.is(&row));
        let extra = op("org.freedesktop.Platform.GL.default", "26.08-extra", "Mesa");
        assert!(!extra.is(&row), "another branch is another row");
        assert_eq!(row.origin, Origin::Runtime(Install::System));
    }

    #[test]
    fn the_headline_names_the_branch_of_an_id_two_operations_share() {
        let locale = "org.gnome.Platform.Locale";
        let ops = [
            op(locale, "50", locale),
            op("org.gnome.Platform", "51", "GNOME Platform"),
            op(locale, "51", locale),
        ];
        assert_eq!(
            needs_names(&ops),
            [
                "org.gnome.Platform.Locale (50)",
                "GNOME Platform",
                "org.gnome.Platform.Locale (51)"
            ]
        );
        let user = Op {
            install: Install::User,
            ..op(locale, "50", locale)
        };
        assert_eq!(
            needs_names(&[op(locale, "50", locale), user]),
            [
                "org.gnome.Platform.Locale (50, system)",
                "org.gnome.Platform.Locale (50, user)"
            ],
            "the same branch in two installations"
        );
    }

    #[test]
    fn an_added_installation_is_named_by_its_display_name_else_its_id() {
        let added = |id: &str, display_name: Option<&str>| {
            Install::added(Added {
                id: id.into(),
                path: format!("/srv/{id}").into(),
                display_name: display_name.map(Into::into),
            })
        };
        let extra = added("extra", Some("Extra Disk"));
        assert_eq!(
            from("Editor", Origin::App(extra)).type_cell(),
            "Application (Extra Disk)"
        );
        assert_eq!(
            from("Platform", Origin::Runtime(added("bare", None))).type_cell(),
            "Runtime (bare)"
        );
        assert_eq!(extra, added("extra", Some("Extra Disk")), "kept once");
        let system = from("Platform", Origin::Runtime(Install::System));
        assert_ne!(
            from("Platform", Origin::Runtime(extra)).key(),
            system.key(),
            "one ref in two installations is two updates"
        );
    }
}
