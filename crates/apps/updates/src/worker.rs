//! Work off the event loop: one thread runs checks and installs serially and
//! checks on a schedule; others check when PackageKit, fwupd or a Flatpak
//! installation says something changed, and one watches for a restart the system needs.

use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use futures_util::FutureExt;
use futures_util::stream::StreamExt;
use reprisekit::tr;
use zbus::Connection;

use crate::flatpakrun::Stop;
use crate::model::{self, Fetch, Found, Group, Install, Op, Origin, Request, Restart, Update};
use crate::{flatpak, fwupd, packagekit, snap};

const FIRST_CHECK: Duration = Duration::from_secs(90);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// The longest the jobs thread sleeps before it looks at the boot clock again, so a check that
/// fell due while the machine was asleep runs this soon after resume.
const LOOK_EVERY: Duration = Duration::from_secs(5 * 60);
const SETTLE: Duration = Duration::from_secs(3);
/// A change heard this soon after a check started reading its source came before the read (the
/// signal and the reply race on separate connections), or came from the check itself.
const HEARD_LATE: Duration = Duration::from_secs(1);
const METERED_WAIT: Duration = Duration::from_secs(2);

/// Which check a [`Job::Check`] asks for, least first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Asked {
    /// The scheduled check, which fetches nothing while the connection is metered.
    Due,
    /// Check Now: everything, metered or not.
    Now,
}

#[derive(Debug)]
pub enum Job {
    Check(Asked),
    /// Install the picked updates, unless Flatpak would bring along an operation that is none of
    /// them and not in the allowed list.
    Install(Vec<Update>, Vec<Op>),
    /// A source said it changed at this instant; checked again unless a check has read it since.
    Changed(Group, Instant),
}

#[derive(Debug)]
pub enum Msg {
    /// Whether the last scheduled check fetched nothing because the connection is metered.
    Skipped(bool),
    /// Whether the last check found no PackageKit, so it did not check the system packages.
    NoPackageKit(bool),
    /// What this account installs, once at start.
    Rights(model::Rights),
    Checking,
    Checked(Found),
    Progress {
        fraction: Option<f64>,
        doing: String,
    },
    /// A device's request while its firmware installs, `None` once it carries on.
    Request(Option<Request>),
    /// Nothing was installed: the picked Flatpak updates bring along these operations, or change
    /// what was not told.
    Needs(Vec<Op>),
    Installed(Result<Restart, Failure>),
    /// The restart the system needs that no install here asked for, at start and on each change.
    RestartDue(Option<crate::restart::Due>),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// Every password prompt was dismissed: nothing was installed and nothing to tell.
    Dismissed,
    Text(String),
}

type Poster = repriseapp::Poster<Msg>;

#[derive(Clone)]
pub struct Jobs(Sender<Job>);

impl Jobs {
    pub fn send(&self, job: Job) {
        let _ = self.0.send(job);
    }
}

/// `check_now` runs the first check at once.
pub fn start(waker: repriseapp::Waker, check_now: bool) -> (Receiver<Msg>, Jobs) {
    let (jobs_tx, jobs_rx) = channel();
    let (poster, rx) = Poster::channel(waker);
    let restart_poster = poster.clone();
    let first = if check_now {
        Duration::ZERO
    } else {
        FIRST_CHECK
    };
    let jobs = Jobs(jobs_tx);
    let rerun = jobs.clone();
    if let Err(e) = std::thread::Builder::new()
        .name("reprise-updates-jobs".into())
        .spawn(move || run_jobs(jobs_rx, rerun, poster, first))
    {
        log::warn!("could not start the updates thread: {e}");
    }
    let watcher = jobs.clone();
    if let Err(e) = std::thread::Builder::new()
        .name("reprise-updates-watch".into())
        .spawn(move || zbus::block_on(watch(watcher)))
    {
        log::warn!("could not start the updates watcher: {e}");
    }
    if let Some(paths) = crate::restart::Paths::system() {
        let poster = restart_poster;
        let spawned = std::thread::Builder::new()
            .name("reprise-updates-restart".into())
            .spawn(move || {
                let posted = crate::restart::watch(&paths, |due| poster.post(Msg::RestartDue(due)));
                if let Err(e) = posted {
                    log::warn!("the restart watch stopped: {e}");
                }
            });
        if let Err(e) = spawned {
            log::warn!("could not start the restart watch: {e}");
        }
    }
    let watcher = jobs.clone();
    if let Err(e) = std::thread::Builder::new()
        .name("reprise-updates-flatpak".into())
        .spawn(move || watch_flatpak(watcher))
    {
        log::warn!("could not start the Flatpak watcher: {e}");
    }
    (rx, jobs)
}

/// Installs first, then one check, then the changes, which the check has mostly read already.
/// Check Now stands in for the scheduled check.
fn fold(first: Job, rest: impl Iterator<Item = Job>) -> Vec<Job> {
    let mut installs = Vec::new();
    let mut asked: Option<Asked> = None;
    let mut changes = Vec::new();
    for job in std::iter::once(first).chain(rest) {
        match job {
            Job::Install(..) => installs.push(job),
            Job::Check(a) => asked = asked.max(Some(a)),
            Job::Changed(..) => changes.push(job),
        }
    }
    installs.extend(asked.map(Job::Check));
    installs.extend(changes);
    installs
}

/// When each source was last read by a check.
type Read = HashMap<Group, Instant>;

fn seen(read: &Read, group: Group, at: Instant) -> bool {
    read.get(&group).is_some_and(|&r| r + HEARD_LATE > at)
}

/// Whether a change `group` heard at `at` needs a check: no check read the group since. A snap
/// change also drops the kept refresh list.
fn takes_change(read: &Read, group: Group, at: Instant, snaps: &mut Option<Vec<Update>>) -> bool {
    if seen(read, group, at) {
        return false;
    }
    if group == Group::Snap {
        *snaps = None;
    }
    true
}

/// Time since boot, suspend included, so six hours asleep count toward the next check.
fn boot_clock() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid timespec for the call to fill.
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) };
    Duration::new(
        ts.tv_sec.max(0) as u64,
        ts.tv_nsec.clamp(0, 999_999_999) as u32,
    )
}

/// How long to wait for a job before looking again, or `None` once the check at `next` is due;
/// both times are on the boot clock.
fn wait_for_check(next: Duration, now: Duration) -> Option<Duration> {
    (now < next).then(|| (next - now).min(LOOK_EVERY))
}

/// `jobs` queues back onto `rx`: a snap refresh that outlives its install asks for a check.
fn run_jobs(rx: Receiver<Job>, jobs: Jobs, poster: Poster, first: Duration) {
    let conn = match zbus::block_on(Connection::system()) {
        Ok(c) => Some(c),
        Err(e) => {
            log::info!("no system bus ({e}); only Flatpak updates to look for");
            None
        }
    };
    let mut next_check = boot_clock() + first;
    let mut read = Read::new();
    let mut snaps = None;
    let mut checked = false;
    let mut skipping = false;
    let metered = || conn.as_ref().is_some_and(|c| zbus::block_on(metered(c)));
    poster.post(Msg::Rights(zbus::block_on(rights(conn.as_ref()))));
    loop {
        let job = match wait_for_check(next_check, boot_clock()) {
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(job) => job,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => Job::Check(Asked::Due),
        };
        for job in fold(job, rx.try_iter()) {
            match job {
                Job::Check(asked) => {
                    let step = plan(asked, checked, metered);
                    let wait = if step.skipped {
                        LOOK_EVERY
                    } else {
                        CHECK_EVERY
                    };
                    next_check = boot_clock() + wait;
                    poster.post(Msg::Skipped(step.skipped));
                    if step.skipped && !skipping {
                        log::info!("the connection is metered; skipping scheduled checks");
                    }
                    skipping = step.skipped;
                    let Some(fetch) = step.run else { continue };
                    checked = true;
                    poster.post(Msg::Checking);
                    let found =
                        zbus::block_on(check(conn.as_ref(), fetch, &mut read, &mut snaps, &poster));
                    poster.post(Msg::Checked(found));
                }
                Job::Changed(group, at) => {
                    if !takes_change(&read, group, at, &mut snaps) {
                        continue;
                    }
                    log::info!("{group:?} changed; checking");
                    checked = true;
                    poster.post(Msg::Checking);
                    let found = zbus::block_on(check(
                        conn.as_ref(),
                        reread(metered()),
                        &mut read,
                        &mut snaps,
                        &poster,
                    ));
                    poster.post(Msg::Checked(found));
                }
                Job::Install(updates, allowed) => {
                    let done = match unpicked(&updates, &allowed) {
                        Ok((needs, _)) if !needs.is_empty() => {
                            poster.post(Msg::Needs(needs));
                            continue;
                        }
                        Ok((_, plans)) => {
                            forget_snaps(&updates, &mut snaps);
                            zbus::block_on(install(conn.as_ref(), updates, &plans, &poster, &jobs))
                        }
                        Err(why) => {
                            log::warn!("planning the Flatpak updates: {why}");
                            Err(Failure::Text(why))
                        }
                    };
                    poster.post(Msg::Installed(done));
                    poster.post(Msg::Checking);
                    let found = zbus::block_on(check(
                        conn.as_ref(),
                        reread(metered()),
                        &mut read,
                        &mut snaps,
                        &poster,
                    ));
                    poster.post(Msg::Checked(found));
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Step {
    run: Option<Fetch>,
    /// Whether the scheduled check was skipped as metered: it is then due again in
    /// [`LOOK_EVERY`], so it runs soon after the connection stops being metered.
    skipped: bool,
}

/// The step for a check job `asked`, `checked` once any check ran. A skipped scheduled check reads
/// what is on disk if nothing was read yet, else nothing: the sources' change signals keep the
/// list current.
fn plan(asked: Asked, checked: bool, metered: impl FnOnce() -> bool) -> Step {
    let (run, skipped) = match asked {
        Asked::Due if metered() => ((!checked).then_some(Fetch::Nothing), true),
        Asked::Due => (Some(Fetch::Due), false),
        Asked::Now => (Some(Fetch::All), false),
    };
    Step { run, skipped }
}

fn reread(metered: bool) -> Fetch {
    if metered { Fetch::Nothing } else { Fetch::Read }
}

/// NetworkManager's `NMMetered`: `NM_METERED_YES` and `NM_METERED_GUESS_YES`.
fn is_metered(value: u32) -> bool {
    matches!(value, 1 | 3)
}

/// Whether NetworkManager calls the primary connection metered; without it, or without an answer
/// in [`METERED_WAIT`], not.
async fn metered(conn: &Connection) -> bool {
    let asked = std::pin::pin!(ask_metered(conn));
    let late = std::pin::pin!(async_io::Timer::after(METERED_WAIT));
    match futures_util::future::select(asked, late).await {
        futures_util::future::Either::Left((metered, _)) => metered,
        futures_util::future::Either::Right(_) => {
            log::info!("NetworkManager did not say whether the connection is metered");
            false
        }
    }
}

async fn ask_metered(conn: &Connection) -> bool {
    const NM: &str = "org.freedesktop.NetworkManager";
    if reprisebus::name_owner(conn, NM).await.is_none() {
        return false;
    }
    let reply = conn
        .call_method(
            Some(NM),
            "/org/freedesktop/NetworkManager",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(NM, "Metered"),
        )
        .await;
    let value = reply.and_then(|r| r.body().deserialize::<zbus::OwnedVariant>());
    value
        .ok()
        .and_then(|v| u32::try_from(v).ok())
        .is_some_and(is_metered)
}

/// The polkit actions that let an account install each source's updates without a password,
/// for one that is not an administrator.
const PACKAGES_ACTIONS: &[&str] = &["org.freedesktop.packagekit.system-update"];
const FLATPAK_ACTIONS: &[&str] = &[
    "org.freedesktop.Flatpak.app-update",
    "org.freedesktop.Flatpak.runtime-update",
];
const SNAP_ACTIONS: &[&str] = &["io.snapcraft.snapd.manage"];

/// What this account installs: everything for an administrator or with no system bus, else each
/// source whose actions polkit allows outright. Another person's password does not count.
async fn rights(conn: Option<&Connection>) -> model::Rights {
    let Some(c) = conn.filter(|_| !reprisebus::polkit::is_admin()) else {
        return model::Rights::ALL;
    };
    model::Rights {
        packages: allowed(c, PACKAGES_ACTIONS).await,
        flatpak: allowed(c, FLATPAK_ACTIONS).await,
        snaps: allowed(c, SNAP_ACTIONS).await,
    }
}

async fn allowed(conn: &Connection, actions: &[&str]) -> bool {
    for a in actions {
        if reprisebus::polkit::verdict(conn, a).await != reprisebus::polkit::Verdict::Allowed {
            return false;
        }
    }
    true
}

/// `snaps` is the refresh list snapd gave last, None before the first or after a snap install.
async fn check(
    conn: Option<&Connection>,
    fetch: Fetch,
    read: &mut Read,
    snaps: &mut Option<Vec<Update>>,
    poster: &Poster,
) -> Found {
    let refresh = fetch >= Fetch::Due;
    let mut found = Found::new();
    if let Some(c) = conn {
        read.insert(Group::Packages, Instant::now());
        let found_packagekit = packagekit::updates(c, refresh).await;
        let missing = matches!(found_packagekit, Err(packagekit::Error::Unavailable));
        poster.post(Msg::NoPackageKit(missing));
        match found_packagekit {
            Ok(u) => found.push((Group::Packages, Ok(u))),
            Err(packagekit::Error::Unavailable) => {
                log::info!("PackageKit is not installed; no package updates");
            }
            Err(packagekit::Error::Failed(e) | packagekit::Error::SystemPackage(e)) => {
                found.push((Group::Packages, Err(e)))
            }
            Err(packagekit::Error::Dismissed) => {}
        }
    }
    if flatpak::present() {
        read.insert(Group::Flatpak, Instant::now());
        // A remote whose summary was never cached fails the cached read: no news, not a failure.
        let system_appstream = match (fetch, conn) {
            (Fetch::Due, Some(c)) => {
                reprisebus::polkit::allowed_without_prompt(c, flatpak::APPSTREAM_UPDATE).await
            }
            (Fetch::Due, None) => false,
            _ => true,
        };
        if !system_appstream {
            log::info!(
                "system Flatpak appstream data is not refreshed in the background: it needs a password"
            );
        }
        let updates = match flatpak::updates(fetch, system_appstream) {
            Err(e) if fetch == Fetch::Nothing => {
                log::info!("reading the cached Flatpak remotes: {e}");
                Ok(Vec::new())
            }
            r => r,
        };
        found.push((Group::Flatpak, updates));
    }
    if snap::present() {
        found.push((Group::Snap, read_snaps(fetch, snaps)));
    }
    if let Some(c) = conn {
        if refresh
            && let Err(fwupd::Error::Failed(e)) = fwupd::refresh(c, fetch == Fetch::All).await
        {
            log::info!("refreshing the firmware metadata: {e}");
        }
        read.insert(Group::Firmware, Instant::now());
        match fwupd::updates(c).await {
            Ok(u) => found.push((Group::Firmware, Ok(u))),
            Err(fwupd::Error::Unavailable) => {
                log::info!("fwupd is not installed; no firmware updates");
            }
            Err(fwupd::Error::Failed(e)) => found.push((Group::Firmware, Err(e))),
            Err(fwupd::Error::Dismissed) => {}
        }
    }
    found
}

/// A snap install changes snapd's refresh list, so the next check asks for it again.
fn forget_snaps(installed: &[Update], snaps: &mut Option<Vec<Update>>) {
    if installed.iter().any(|u| u.origin == Origin::Snap) {
        *snaps = None;
    }
}

/// snapd asks the store for its refresh list, so a check that fetches nothing keeps the last list,
/// unless there is none to keep.
fn read_snaps(fetch: Fetch, last: &mut Option<Vec<Update>>) -> Result<Vec<Update>, String> {
    if fetch == Fetch::Nothing
        && let Some(kept) = last
    {
        return Ok(kept.clone());
    }
    let found = snap::updates();
    if let Ok(u) = &found {
        *last = Some(u.clone());
    }
    found
}

#[derive(Debug, PartialEq)]
enum Stage {
    Packages(Vec<String>),
    Flatpak(Install, Vec<Update>),
    Snap(Vec<Update>),
    Firmware(Update),
}

fn stages(updates: Vec<Update>) -> Vec<Stage> {
    let mut packages = Vec::new();
    let mut flatpak: BTreeMap<Install, Vec<Update>> = BTreeMap::new();
    let mut snaps = Vec::new();
    let mut firmware = Vec::new();
    for u in updates {
        match u.origin {
            Origin::Package => packages.push(u.id),
            Origin::App(at) | Origin::Runtime(at) => flatpak.entry(at).or_default().push(u),
            Origin::Snap => snaps.push(u),
            Origin::Firmware => firmware.push(Stage::Firmware(u)),
        }
    }
    let mut out = Vec::new();
    if !packages.is_empty() {
        out.push(Stage::Packages(packages));
    }
    out.extend(
        flatpak
            .into_iter()
            .map(|(at, refs)| Stage::Flatpak(at, refs)),
    );
    if !snaps.is_empty() {
        out.push(Stage::Snap(snaps));
    }
    out.extend(firmware);
    out
}

/// What Flatpak does in each installation.
type Plans = BTreeMap<Install, Vec<Op>>;

/// What Flatpak would update beyond the picked `updates` and `allowed`, and its whole plans, or
/// why they are not known: then nothing installs.
fn unpicked(updates: &[Update], allowed: &[Op]) -> Result<(Vec<Op>, Plans), String> {
    let mut out = Vec::new();
    let mut plans = Plans::new();
    for stage in stages(updates.to_vec()) {
        let Stage::Flatpak(at, picked) = stage else {
            continue;
        };
        let refs: Vec<String> = picked.iter().map(|u| u.id.clone()).collect();
        let ops = flatpak::plan(at, &refs)?;
        out.extend(
            model::unpicked(&ops, &picked, allowed).ok_or_else(|| tr!("flatpak-plan-unread"))?,
        );
        plans.insert(at, ops);
    }
    Ok((out, plans))
}

fn ref_name(refs: &[Update], id: &str) -> String {
    refs.iter()
        .find(|u| u.id.split('/').nth(1) == Some(id))
        .map_or_else(|| id.to_string(), |u| u.name.clone())
}

async fn install(
    conn: Option<&Connection>,
    updates: Vec<Update>,
    plans: &Plans,
    poster: &Poster,
    jobs: &Jobs,
) -> Result<Restart, Failure> {
    let stages = stages(updates);
    let n = stages.len().max(1) as f64;
    let mut doing = tr!("install-preparing");
    poster.post(Msg::Progress {
        fraction: None,
        doing: doing.clone(),
    });
    let mut done_stages = Vec::new();
    for (i, stage) in stages.into_iter().enumerate() {
        let mut report = |fraction: Option<f64>, line: Option<String>| {
            if let Some(l) = line {
                doing = l;
            }
            poster.post(Msg::Progress {
                fraction: fraction.map(|f| (i as f64 + f) / n),
                doing: doing.clone(),
            });
        };
        let done = match (stage, conn) {
            (Stage::Flatpak(at, refs), _) => {
                let ids: Vec<String> = refs.iter().map(|u| u.id.clone()).collect();
                let plan = plans.get(&at).map_or(&[][..], Vec::as_slice);
                flatpak::install(at, &ids, plan, &mut |id, f| {
                    let line = (!id.is_empty())
                        .then(|| tr!("install-updating", name = ref_name(&refs, id)));
                    report(Some(f), line);
                })
                .map(|()| Restart::None)
                .map_err(|e| match e {
                    Stop::Dismissed => Failure::Dismissed,
                    Stop::Changed => Failure::Text(tr!("flatpak-plan-changed")),
                    Stop::Declined | Stop::Access(_) => Failure::Text(tr!("flatpak-plan-unread")),
                    Stop::Failed(why) => Failure::Text(why),
                })
            }
            (Stage::Snap(snaps), _) => {
                let jobs = jobs.clone();
                let ended = move || jobs.send(Job::Changed(Group::Snap, Instant::now()));
                match snap::install(&snaps, &mut report, ended) {
                    Ok(()) => Ok(Restart::None),
                    Err(snap::Error::Dismissed) => Err(Failure::Dismissed),
                    Err(snap::Error::Failed(e)) => Err(Failure::Text(e)),
                }
            }
            (_, None) => Err(Failure::Text(tr!("install-no-bus"))),
            (Stage::Packages(ids), Some(c)) => {
                match packagekit::install(c, ids, &mut report).await {
                    Ok(r) => Ok(r),
                    Err(packagekit::Error::Unavailable) => {
                        Err(Failure::Text(tr!("install-no-packagekit")))
                    }
                    Err(packagekit::Error::Dismissed) => Err(Failure::Dismissed),
                    Err(packagekit::Error::Failed(e) | packagekit::Error::SystemPackage(e)) => {
                        Err(Failure::Text(e))
                    }
                }
            }
            (Stage::Firmware(u), Some(c)) => {
                match fwupd::install(c, &u, &mut report, &mut |r| poster.post(Msg::Request(r)))
                    .await
                {
                    Ok(r) => Ok(r),
                    Err(fwupd::Error::Unavailable) => Err(Failure::Text(tr!("install-no-fwupd"))),
                    Err(fwupd::Error::Dismissed) => Err(Failure::Dismissed),
                    Err(fwupd::Error::Failed(e)) => Err(Failure::Text(e)),
                }
            }
        };
        if let Err(Failure::Text(e)) = &done {
            log::warn!("installing updates: {e}");
        }
        done_stages.push(done);
    }
    outcome(done_stages)
}

/// The stages' results as one: the first failure with something to tell, else the
/// restart the installed stages ask for, else (every prompt dismissed) a dismissal.
fn outcome(stages: Vec<Result<Restart, Failure>>) -> Result<Restart, Failure> {
    let mut restart = None;
    for done in stages {
        match done {
            Ok(r) => restart = Some(restart.unwrap_or(Restart::None).max(r)),
            Err(Failure::Dismissed) => {}
            Err(e) => return Err(e),
        }
    }
    restart.ok_or(Failure::Dismissed)
}

async fn watch(jobs: Jobs) {
    let conn = match Connection::system().await {
        Ok(c) => c,
        Err(_) => return,
    };
    futures_util::future::join(watch_packagekit(&conn, &jobs), watch_fwupd(&conn, &jobs)).await;
}

async fn watch_packagekit(conn: &Connection, jobs: &Jobs) {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(packagekit::NAME)
        .path(packagekit::PATH)
        .interface(packagekit::IFACE)
        .member("UpdatesChanged")
        .build()
        .map(Into::into);
    let mut signals = match rule {
        Ok(r) => reprisebus::signals(conn, packagekit::NAME, vec![r]).await,
        Err(e) => {
            log::warn!("no match rule for UpdatesChanged: {e}");
            return;
        }
    };
    loop {
        match signals.next().await {
            None => return,
            Some(reprisebus::Signal::OwnerChanged) => continue,
            Some(reprisebus::Signal::Message(_)) => {}
        }
        let heard = Instant::now();
        async_io::Timer::after(SETTLE).await;
        while let Some(Some(_)) = signals.next().now_or_never() {}
        jobs.send(Job::Changed(Group::Packages, heard));
    }
}

async fn watch_fwupd(conn: &Connection, jobs: &Jobs) {
    let mut signals = match fwupd::change_rules() {
        Ok(rules) => reprisebus::signals(conn, fwupd::NAME, rules).await,
        Err(e) => {
            log::warn!("no match rules for fwupd changes: {e}");
            return;
        }
    };
    loop {
        match signals.next().await {
            None => return,
            Some(reprisebus::Signal::OwnerChanged) => continue,
            Some(reprisebus::Signal::Message(_)) => {}
        }
        let mut last = Instant::now();
        loop {
            let timer = async_io::Timer::at(last + SETTLE);
            futures_util::pin_mut!(timer);
            match futures_util::future::select(signals.next(), timer).await {
                futures_util::future::Either::Left((None, _)) => return,
                futures_util::future::Either::Left((Some(_), _)) => last = Instant::now(),
                futures_util::future::Either::Right(_) => break,
            }
        }
        jobs.send(Job::Changed(Group::Firmware, last));
    }
}

fn watch_flatpak(jobs: Jobs) {
    if !flatpak::present() {
        return;
    }
    let mut watch = match flatpak::Watch::new(reprisefs::flatpak::installations()) {
        Ok(w) => w,
        Err(e) => {
            log::warn!("could not watch the Flatpak installations: {e}");
            return;
        }
    };
    loop {
        match watch.next(SETTLE) {
            Ok(at) => jobs.send(Job::Changed(Group::Flatpak, at)),
            Err(e) => {
                log::warn!("the Flatpak watch stopped: {e}");
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;

    #[test]
    fn a_check_falls_due_six_boot_clock_hours_after_the_last_one_however_long_asleep() {
        let hour = Duration::from_secs(60 * 60);
        let checked = 10 * hour;
        let next = checked + CHECK_EVERY;
        assert_eq!(wait_for_check(next, checked), Some(LOOK_EVERY));
        assert_eq!(
            wait_for_check(next, next - Duration::from_secs(30)),
            Some(Duration::from_secs(30))
        );
        assert_eq!(wait_for_check(next, checked + 7 * hour), None);
        assert_eq!(wait_for_check(next, next), None);
    }

    #[test]
    fn a_check_that_fetches_nothing_keeps_the_last_snap_list() {
        let kept = vec![update("core24", Origin::Snap)];
        let mut last = Some(kept.clone());
        assert_eq!(read_snaps(Fetch::Nothing, &mut last), Ok(kept.clone()));
        assert_eq!(last, Some(kept));
    }

    #[test]
    fn only_a_snap_install_drops_the_kept_snap_list() {
        let kept = Some(vec![update("core24", Origin::Snap)]);
        let mut last = kept.clone();
        forget_snaps(&[update("Editor", Origin::App(Install::User))], &mut last);
        assert_eq!(last, kept, "a Flatpak install keeps it");
        forget_snaps(
            &[
                update("Editor", Origin::App(Install::User)),
                update("core24", Origin::Snap),
            ],
            &mut last,
        );
        assert_eq!(last, None);
    }

    #[test]
    fn a_dismissed_stage_is_silent_unless_every_stage_was_dismissed() {
        let text = || Err(Failure::Text("No network.".into()));
        assert_eq!(
            outcome(vec![Err(Failure::Dismissed), Ok(Restart::System)]),
            Ok(Restart::System)
        );
        assert_eq!(outcome(vec![Err(Failure::Dismissed), text()]), text());
        assert_eq!(outcome(vec![Ok(Restart::None), text()]), text());
        assert_eq!(
            outcome(vec![Err(Failure::Dismissed), Err(Failure::Dismissed)]),
            Err(Failure::Dismissed)
        );
    }

    #[test]
    fn a_scheduled_check_on_a_metered_connection_fetches_nothing() {
        let step = |asked, checked, metered| plan(asked, checked, || metered);
        let skip = |run| Step { run, skipped: true };
        assert_eq!(step(Asked::Due, false, true), skip(Some(Fetch::Nothing)));
        assert_eq!(step(Asked::Due, true, true), skip(None));
        assert_eq!(step(Asked::Due, true, false).run, Some(Fetch::Due));
        for metered in [false, true] {
            let now = Step {
                run: Some(Fetch::All),
                skipped: false,
            };
            assert_eq!(step(Asked::Now, true, metered), now, "Check Now runs");
        }
        let metered: Vec<u32> = (0..5).filter(|&v| is_metered(v)).collect();
        assert_eq!(metered, [1, 3], "yes and guess-yes");
    }

    #[test]
    fn waiting_checks_fold_into_one_after_the_installs() {
        let rest = vec![
            Job::Check(Asked::Now),
            Job::Install(Vec::new(), Vec::new()),
            Job::Check(Asked::Due),
        ];
        let jobs = fold(Job::Check(Asked::Due), rest.into_iter());
        assert_eq!(jobs.len(), 2);
        assert!(matches!(jobs[0], Job::Install(..)));
        assert!(matches!(jobs[1], Job::Check(Asked::Now)));
        let jobs = fold(Job::Check(Asked::Due), std::iter::empty());
        assert!(matches!(jobs[..], [Job::Check(Asked::Due)]));
    }

    #[test]
    fn an_installs_own_package_change_heard_before_the_check_after_it_is_skipped() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut read = Read::new();
        let mut snaps = Some(Vec::new());
        read.insert(Group::Packages, at(40));
        assert!(
            !takes_change(&read, Group::Packages, at(20), &mut snaps),
            "heard during the install"
        );
        assert!(
            takes_change(&read, Group::Packages, at(45), &mut snaps),
            "heard after the check read the packages"
        );
        assert_eq!(snaps, Some(Vec::new()), "a package change keeps the snaps");
        assert!(takes_change(&read, Group::Snap, at(20), &mut snaps));
        assert_eq!(snaps, None, "a snap change drops them");
    }

    #[test]
    fn a_change_is_checked_unless_a_check_read_its_source_after_it() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut read = Read::new();
        assert!(!seen(&read, Group::Flatpak, at(10)), "never read");
        read.insert(Group::Flatpak, at(12));
        read.insert(Group::Firmware, at(5));
        assert!(seen(&read, Group::Flatpak, at(10)));
        assert!(
            !seen(&read, Group::Firmware, at(10)),
            "read before the change"
        );
        assert!(
            seen(&read, Group::Flatpak, at(12) + HEARD_LATE / 2),
            "the check's own change, heard just after it read"
        );
        assert!(!seen(&read, Group::Flatpak, at(14)));

        let jobs = fold(
            Job::Changed(Group::Flatpak, at(1)),
            vec![
                Job::Install(Vec::new(), Vec::new()),
                Job::Changed(Group::Firmware, at(2)),
            ]
            .into_iter(),
        );
        assert!(matches!(jobs[0], Job::Install(..)));
        assert!(matches!(jobs[1], Job::Changed(Group::Flatpak, _)));
        assert!(matches!(jobs[2], Job::Changed(Group::Firmware, _)));
    }

    fn update(id: &str, origin: Origin) -> Update {
        Update {
            id: id.into(),
            name: id.into(),
            current: String::new(),
            version: "2".into(),
            summary: String::new(),
            kind: Kind::Normal,
            origin,
        }
    }

    #[test]
    fn an_install_runs_one_stage_per_source_and_installation() {
        let extra = Install::added(reprisefs::flatpak::Added {
            id: "extra".into(),
            path: "/srv/extra".into(),
            display_name: None,
        });
        let s = stages(vec![
            update("bash", Origin::Package),
            update("app/x", Origin::App(extra)),
            update("app/a", Origin::App(Install::User)),
            update("cam", Origin::Firmware),
            update("runtime/p", Origin::Runtime(Install::System)),
            update("zlib", Origin::Package),
            update("runtime/p", Origin::Runtime(Install::User)),
            update("dock", Origin::Firmware),
            update("core24", Origin::Snap),
            update("firefox", Origin::Snap),
        ]);
        let kinds: Vec<String> = s
            .iter()
            .map(|s| match s {
                Stage::Packages(ids) => format!("packages {}", ids.join(" ")),
                Stage::Flatpak(at, refs) => format!(
                    "{} {}",
                    at.label(),
                    refs.iter()
                        .map(|u| u.id.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
                Stage::Snap(snaps) => format!(
                    "snaps {}",
                    snaps
                        .iter()
                        .map(|u| u.id.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
                Stage::Firmware(u) => format!("firmware {}", u.id),
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "packages bash zlib",
                "system runtime/p",
                "user app/a runtime/p",
                "extra app/x",
                "snaps core24 firefox",
                "firmware cam",
                "firmware dock"
            ]
        );
    }
}
