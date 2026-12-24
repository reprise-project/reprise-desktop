//! Flatpak's application and runtime updates, through the `flatpak` command, which does the pull,
//! signature checks and polkit prompt itself.

use reprisebus::polkit::Verdict;
use reprisefs::software::Installation;
use reprisekit::tr;
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask};

use crate::access::{self, Access};
use crate::flatpakrun::{self, Job, Ran, Stop};
use crate::model::{Change, Fetch, Install, Kind, Op, Origin, Update};

pub(crate) fn command(args: &[&str]) -> Command {
    let mut cmd = reprisefs::flatpak::command("flatpak".as_ref());
    cmd.args(args);
    cmd
}

pub fn present() -> bool {
    command(&["--version"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn flag(i: Install) -> String {
    match i {
        Install::System => "--system".into(),
        Install::User => "--user".into(),
        Install::Added(a) => format!("--installation={}", a.id),
    }
}

/// The system one, the user's and those `installations.d` adds.
fn installs() -> Vec<Install> {
    let added = reprisefs::flatpak::added_installations();
    [Install::System, Install::User]
        .into_iter()
        .chain(added.into_iter().map(Install::added))
        .collect()
}

/// Its output, or the last thing it said on stderr.
fn run(args: &[&str]) -> Result<String, String> {
    said(&ran(args)?)
}

fn ran(args: &[&str]) -> Result<Output, String> {
    command(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| tr!("flatpak-start-failed", why = e.to_string()))
}

fn said(out: &Output) -> Result<String, String> {
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(complaint(&String::from_utf8_lossy(&out.stderr)))
    }
}

/// Names and addresses; a bundle's own source has none.
pub fn sources(at: Installation) -> Result<Vec<(String, String)>, String> {
    let args = [
        "remotes",
        at.flag(),
        "--show-disabled",
        "--columns=name,url",
    ];
    run(&args).map(|out| parse_sources(&out))
}

fn parse_sources(out: &str) -> Vec<(String, String)> {
    (out.lines())
        .map(|l| l.split_once('\t').unwrap_or((l, "")))
        .map(|(name, url)| (name.trim().into(), url.trim().into()))
        .collect()
}

/// The last thing it said.
fn complaint(stderr: &str) -> String {
    let last = stderr.lines().map(str::trim).rfind(|l| !l.is_empty());
    last.map_or_else(
        || tr!("flatpak-failed"),
        |l| sentence(l.strip_prefix("error:").unwrap_or(l)),
    )
}

/// What the lines that begin with `mark` say, each once.
fn marked(stderr: &str, mark: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in stderr.lines() {
        if let Some(why) = line.trim().strip_prefix(mark).map(sentence)
            && !out.contains(&why)
        {
            out.push(why);
        }
    }
    out
}

/// Of operations that failed while the job went on and ended well.
pub(crate) fn warnings(stderr: &str) -> Vec<String> {
    marked(stderr, "Warning: ")
}

/// Why it failed. An update goes on past a ref that fails and ends in an error that names none of
/// them.
pub(crate) fn reasons(stderr: &str) -> Vec<String> {
    let mut out = marked(stderr, "Error: ");
    if out.is_empty() {
        out.push(complaint(stderr));
    }
    out
}

/// The source words parts of these, so the length has a limit.
const REASON_MOST: usize = 300;

fn sentence(line: &str) -> String {
    let mut s = reprisefs::names::shown_line(line.trim(), REASON_MOST);
    if let Some(first) = s.get(..1) {
        s.replace_range(..1, &first.to_uppercase());
    }
    if !s.ends_with('.') {
        s.push('.');
    }
    s
}

/// From rows of ref, name and version: a ref without its `app/` or `runtime/` to the others.
fn parse_list(out: &str) -> HashMap<String, (String, String)> {
    out.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let r = f.next()?.trim();
            let r = r
                .strip_prefix("app/")
                .or(r.strip_prefix("runtime/"))
                .unwrap_or(r);
            let name = f.next().unwrap_or("").trim();
            let version = f.next().unwrap_or("").trim();
            (!r.is_empty()).then(|| (r.to_string(), (name.to_string(), version.to_string())))
        })
        .collect()
}

/// Named and versioned as `installed` has them where it does.
fn parse_updates(
    out: &str,
    install: Install,
    installed: &HashMap<String, (String, String)>,
) -> Vec<Update> {
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').map(str::trim).collect();
            let r = *f.first()?;
            let (kind, bare) = r.split_once('/')?;
            let origin = match kind {
                "app" => Origin::App(install),
                "runtime" => Origin::Runtime(install),
                _ => return None,
            };
            let field = |i: usize| f.get(i).copied().unwrap_or("");
            // A name or a version with a line break in it would write rows of its own.
            let (now_name, now_version) = installed.get(bare)?;
            let id = bare.split('/').next().unwrap_or(bare);
            let name = [now_name.as_str(), field(1), id]
                .into_iter()
                .find(|n| !n.is_empty())
                .unwrap_or(id);
            let version = match field(2) {
                "" => field(3),
                v => v,
            };
            let summary = match (field(4), field(5)) {
                ("", _) => String::new(),
                (o, "") => tr!("update-from", origin = o),
                (o, size) => {
                    let size = crate::pkgfile::size_bytes(size)
                        .map_or_else(|| size.to_string(), reprisefs::props::short_size);
                    tr!("update-from-size", origin = o, size = size)
                }
            };
            Some(Update {
                id: r.to_string(),
                name: name.to_string(),
                current: if field(2).is_empty() {
                    String::new()
                } else {
                    now_version.to_string()
                },
                version: version.to_string(),
                summary,
                kind: Kind::Normal,
                origin,
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppOf {
    pub id: String,
    pub name: String,
    /// `ID/ARCH/BRANCH`.
    pub reference: String,
    pub size: Option<u64>,
}

pub fn apps(install: Install) -> Result<Vec<AppOf>, String> {
    let columns = "--columns=ref,name,size";
    Ok(parse_apps(&run(&[
        "list",
        &flag(install),
        "--app",
        columns,
    ])?))
}

fn parse_apps(out: &str) -> Vec<AppOf> {
    let read = |line: &str| {
        let mut cells = line.split('\t').map(str::trim);
        let (reference, name, size) = (cells.next()?, cells.next()?, cells.next());
        let id = reference.split('/').next()?;
        reprisefs::flatpak::valid_app_id(id).then(|| AppOf {
            id: id.into(),
            name: reprisefs::names::shown_line(if name.is_empty() { id } else { name }, 60),
            reference: reference.into(),
            size: size.and_then(crate::pkgfile::size_bytes),
        })
    };
    out.lines().filter_map(read).collect()
}

fn installed(install: Install) -> Result<HashMap<String, (String, String)>, String> {
    Ok(parse_list(&run(&[
        "list",
        "--all",
        &flag(install),
        "--columns=ref,name,version",
    ])?))
}

/// From [`Fetch::Due`] up the appstream data is fetched first: `remote-ls` reads names and versions
/// from it.
fn updates_in(install: Install, fetch: Fetch) -> Result<Vec<Update>, String> {
    let installed = installed(install)?;
    if installed.is_empty() {
        return Ok(Vec::new());
    }
    if fetch >= Fetch::Due
        && let Err(e) = run(&["update", "--appstream", "--noninteractive", &flag(install)])
    {
        log::info!("refreshing the Flatpak appstream data: {e}");
    }
    let out = remote_ls(&flag(install), fetch == Fetch::Nothing, run)?;
    Ok(parse_updates(&out, install, &installed))
}

/// Flatpak hides an app that its maker renamed or gave up, and `--all` lists it. The column that
/// says so is not asked for: it holds the maker's own words, line breaks and all.
fn remote_ls(
    flag: &str,
    cached: bool,
    ask: impl Fn(&[&str]) -> Result<String, String>,
) -> Result<String, String> {
    let ask = |more: &[&str]| {
        let columns = "--columns=ref,name,version,branch,origin,download-size";
        let args = [&["remote-ls", "--updates", flag, columns], more].concat();
        ask(&(args.into_iter().chain(cached.then_some("--cached"))).collect::<Vec<_>>())
    };
    let mut out = ask(&[])?;
    let of = |row: &str| row.split('\t').next().unwrap_or_default().to_string();
    let shown: BTreeSet<String> = out.lines().map(of).collect();
    for row in ask(&["--app", "--all"])?.lines() {
        if !shown.contains(&of(row)) {
            out.push_str(row);
            out.push('\n');
        }
    }
    Ok(out)
}

/// flatpak-system-helper's polkit action for `update --appstream` outside the user installation.
pub const APPSTREAM_UPDATE: &str = "org.freedesktop.Flatpak.appstream-update";

/// `system_appstream`: [`APPSTREAM_UPDATE`] may run. The helper prompts whatever the flags, so
/// without it a [`Fetch::Due`] check reads the system installations as [`Fetch::Read`].
pub fn updates(fetch: Fetch, system_appstream: bool) -> Result<Vec<Update>, String> {
    gather(&installs(), |at| {
        updates_in(at, fetch_in(at, fetch, system_appstream))
    })
}

fn fetch_in(install: Install, fetch: Fetch, system_appstream: bool) -> Fetch {
    match install {
        Install::System | Install::Added(_) if fetch == Fetch::Due && !system_appstream => {
            Fetch::Read
        }
        _ => fetch,
    }
}

/// A failing system or user installation fails the whole; an added one is logged and left out.
fn gather(
    installs: &[Install],
    mut read: impl FnMut(Install) -> Result<Vec<Update>, String>,
) -> Result<Vec<Update>, String> {
    let mut out = Vec::new();
    for &at in installs {
        match (read(at), at) {
            (Ok(u), _) => out.extend(u),
            (Err(e), Install::Added(a)) => {
                log::warn!("reading the Flatpak installation {}: {e}", a.id);
            }
            (Err(e), Install::System | Install::User) => return Err(e),
        }
    }
    Ok(out)
}

/// One operation of Flatpak's table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    /// Empty where the table leaves the computer's own out.
    pub arch: String,
    pub branch: String,
    pub change: Change,
    /// The source's name; empty for one that goes.
    pub remote: String,
    /// The most it downloads, in bytes; 0 when not shown.
    pub size: u64,
}

impl Row {
    /// `ID/ARCH/BRANCH`.
    pub fn reference(&self) -> String {
        let arch = match self.arch.as_str() {
            "" => std::env::consts::ARCH,
            arch => arch,
        };
        format!("{}/{arch}/{}", self.id, self.branch)
    }

    /// Whether it installs `reference` (`runtime/ID/ARCH/BRANCH`).
    fn brings(&self, reference: &str) -> bool {
        let own = reference.split_once('/').map(|(_, own)| own);
        self.change == Change::Install && own == Some(&self.reference())
    }
}

/// Follows a transaction's output: the operation table, then `Updating 2/3… ███▌ 41%  3.9 MB/s`
/// lines. (`--noninteractive` prints no percentages.)
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Follow {
    pub rows: Vec<Row>,
    /// The table has a row that is laid out otherwise than the ones read here.
    unread: bool,
    /// Refs at the end of their life, each `(id, the id its maker put in its place)`.
    pub replaced: Vec<(String, String)>,
    pub(crate) last: Option<(usize, u32)>,
}

impl Follow {
    /// Operations weigh by download size where the table gave every one a size.
    pub(crate) fn line(&mut self, line: &str) -> Option<(&str, f64)> {
        let line = line.trim();
        if let Some((n, row)) = table_row(line) {
            // Flatpak prints the table again when it asked something in between.
            if n == 1 {
                self.rows.clear();
                self.unread = false;
            }
            match row.filter(|_| n == self.rows.len() + 1) {
                Some(row) => self.rows.push(row),
                None => self.unread = true,
            }
            return None;
        }
        self.replaced.extend(replaced(line));
        let (k, n, percent) = op_progress(line)?;
        if self.last == Some((k, percent)) {
            return None;
        }
        self.last = Some((k, percent));
        let here = percent.min(100) as f64 / 100.0;
        let sized = self.rows.len() >= n && self.rows.iter().all(|o| o.size > 0);
        let fraction = if sized {
            let total: u64 = self.rows.iter().map(|o| o.size).sum();
            let before: u64 = self.rows[..k - 1].iter().map(|o| o.size).sum();
            (before as f64 + here * self.rows[k - 1].size as f64) / total as f64
        } else {
            ((k - 1) as f64 + here) / n as f64
        };
        let id = self.rows.get(k - 1).map_or("", |o| o.id.as_str());
        Some((id, fraction))
    }

    /// Its rows, when all were read and one installs `app`, or any where the id is not known.
    pub fn installing(&self, app: Option<&str>) -> Option<&[Row]> {
        let installs =
            |row: &Row| row.change == Change::Install && app.is_none_or(|app| app == row.id);
        (!self.unread && self.rows.iter().any(installs)).then_some(&self.rows)
    }

    /// The most the transaction downloads, in bytes, once the table gave every operation a size.
    pub(crate) fn download(&self) -> Option<u64> {
        (!self.rows.is_empty() && self.rows.iter().all(|o| o.size > 0))
            .then(|| self.rows.iter().map(|o| o.size).sum())
    }
}

/// ` 1.\t   \torg.example.App\tstable\tu\tflathub\t< 1.2 MB` with its number.
fn table_row(line: &str) -> Option<(usize, Option<Row>)> {
    let (num, cells) = line.split_once(".\t")?;
    Some((num.parse().ok()?, read_row(cells)))
}

/// Known by its count of cells, as a branch may be named like an operation: the arch is left out
/// where every row has the computer's own, and a ref that goes has no source and no size.
fn read_row(cells: &str) -> Option<Row> {
    let cells: Vec<&str> = cells.split('\t').map(str::trim).collect();
    let (id, arch, branch, op, from) = match cells[..] {
        [_, id, branch, op] => (id, "", branch, op, None),
        [_, id, arch, branch, op] => (id, arch, branch, op, None),
        [_, id, branch, op, remote, size] => (id, "", branch, op, Some((remote, size))),
        [_, id, arch, branch, op, remote, size] => (id, arch, branch, op, Some((remote, size))),
        _ => return None,
    };
    let change = match (op, from) {
        ("i", Some(_)) => Change::Install,
        ("u", Some(_)) => Change::Update,
        ("r", None) => Change::Uninstall,
        _ => return None,
    };
    let (remote, size) = from.unwrap_or_default();
    let words: Vec<&str> = size.split_whitespace().collect();
    let size = (words.windows(2))
        .find_map(|w| Some(w[0].parse::<f64>().ok()? * unit(w[1])? as f64))
        .unwrap_or(0.0);
    Some(Row {
        id: id.into(),
        arch: arch.into(),
        branch: branch.into(),
        change,
        remote: remote.into(),
        size: size as u64,
    })
}

/// `Info: app OLD branch B is end-of-life, in favor of NEW branch B`.
fn replaced(line: &str) -> Option<(String, String)> {
    let (old, new) = line
        .strip_prefix("Info: ")?
        .split_once(" is end-of-life, in favor of ")?;
    let (old, _) = old.split_once(" branch ")?;
    let (new, _) = new.split_once(" branch ")?;
    Some((old.rsplit(' ').next()?.into(), new.into()))
}

/// GLib's size units, as `g_format_size` writes them.
fn unit(s: &str) -> Option<u64> {
    Some(match s {
        "byte" | "bytes" => 1,
        "kB" => 1_000,
        "MB" => 1_000_000,
        "GB" => 1_000_000_000,
        "TB" => 1_000_000_000_000,
        _ => return None,
    })
}

fn known_name<'a>(
    known: &'a HashMap<String, (String, String)>,
    id: &str,
    branch: &str,
) -> Option<&'a str> {
    known
        .iter()
        .find(|(r, _)| {
            let mut f = r.split('/');
            f.next() == Some(id) && f.nth(1) == Some(branch)
        })
        .map(|(_, (name, _))| name.as_str())
        .filter(|n| !n.is_empty())
}

/// A ref `installed` does not name gets an empty name, which [`name_rest`] fills.
fn parse_plan(
    said: &Follow,
    install: Install,
    installed: &HashMap<String, (String, String)>,
) -> Vec<Op> {
    let other = |row: &Row| {
        (said.replaced.iter()).find_map(|(old, new)| match row.change {
            Change::Uninstall => (*old == row.id).then(|| new.clone()),
            _ => (*new == row.id).then(|| old.clone()),
        })
    };
    (said.rows.iter())
        .map(|row| Op {
            install,
            id: row.id.clone(),
            branch: row.branch.clone(),
            name: known_name(installed, &row.id, &row.branch)
                .unwrap_or_default()
                .into(),
            change: row.change,
            other: other(row),
            access: BTreeSet::new(),
        })
        .collect()
}

/// How long the metadata of one app may take, and how much of it is read.
const METADATA_WAIT: Duration = Duration::from_secs(60);
const METADATA_MOST: u64 = 1 << 20;
/// How many apps are asked about at once.
const METADATA_JOBS: usize = 8;

/// What `flatpak` prints for `args`, unless `stop` says so before.
fn metadata(args: &[&str], stop: &dyn Fn() -> bool) -> Option<String> {
    if stop() {
        return None;
    }
    let mut cmd = command(args);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match reprisefs::subprocess::run_until(&mut cmd, METADATA_WAIT, METADATA_MOST, stop) {
        Ok(ran) if ran.status.success() => String::from_utf8(ran.stdout).ok(),
        Ok(ran) => {
            let why = complaint(&String::from_utf8_lossy(&ran.stderr));
            log::warn!("flatpak {}: {why}", args.join(" "));
            None
        }
        Err(e) => {
            log::warn!("flatpak {}: {e}", args.join(" "));
            None
        }
    }
}

/// `one` of each row, [`METADATA_JOBS`] at once; None where it panicked.
fn each<T: Send>(rows: &[Row], one: impl Fn(usize, &Row) -> T + Sync) -> Vec<Option<T>> {
    let one = &one;
    let mut out = Vec::new();
    for (n, chunk) in rows.chunks(METADATA_JOBS).enumerate() {
        std::thread::scope(|s| {
            let asked: Vec<_> = (chunk.iter().enumerate())
                .map(|(i, row)| s.spawn(move || one(n * METADATA_JOBS + i, row)))
                .collect();
            out.extend(asked.into_iter().map(|t| t.join().ok()));
        });
    }
    out
}

/// What `flatpak` prints for these arguments.
type Ask<'a> = Box<dyn Fn(&[&str]) -> Option<String> + Sync + 'a>;

/// What an installation holds before a run changes it.
pub struct Before {
    pub had: Vec<Option<String>>,
    commits: Option<String>,
}

pub struct After<'r> {
    /// Something went in, or Flatpak did not say whether.
    pub some: bool,
    /// The wide access that each app got beyond what it had and what was told.
    pub late: Vec<(&'r Row, BTreeSet<Access>)>,
    /// What was to go and is there, and what was to come and is at the commit from before, as
    /// another language of a runtime is too.
    pub undone: Vec<Row>,
}

/// The commit `own` (`ID/ARCH/BRANCH`) is at in the answer of [`Reader::commits`].
fn commit_of<'a>(commits: &'a str, own: &str) -> Option<&'a str> {
    let mut refs = commits.lines().filter_map(|l| l.split_once('\t'));
    refs.find(|(r, _)| r.trim() == own).map(|(_, at)| at.trim())
}

/// Reads what the apps of a run's table may do, from their metadata: the app writes parts of what
/// `flatpak` prints above its table.
pub struct Reader<'a> {
    install: Install,
    home: PathBuf,
    ask: Ask<'a>,
}

impl<'a> Reader<'a> {
    /// Once `stop` says so, nothing more is read.
    pub fn new(install: Install, stop: &'a (dyn Fn() -> bool + Sync)) -> Reader<'a> {
        Reader::asking(install, move |args| metadata(args, stop))
    }

    /// `ask` answers for the `flatpak` of these arguments.
    pub(crate) fn asking(
        install: Install,
        ask: impl Fn(&[&str]) -> Option<String> + Sync + 'a,
    ) -> Reader<'a> {
        Reader {
            install,
            home: std::env::home_dir().unwrap_or_default(),
            ask: Box::new(ask),
        }
    }

    fn show(&self, command: &str, rest: &[&str]) -> Option<String> {
        let flag = flag(self.install);
        (self.ask)(&[&[command, "--show-metadata", &flag], rest].concat())
    }

    /// The metadata that each app or runtime with an update has now.
    pub fn installed(&self, rows: &[Row]) -> Vec<Option<String>> {
        let read = each(rows, |_, row| {
            let updates = row.change == Change::Update && !row.id.starts_with('-');
            (updates.then(|| self.show("info", &[&row.reference()]))).flatten()
        });
        read.into_iter().map(Option::flatten).collect()
    }

    pub fn before(&self, rows: &[Row]) -> Before {
        Before {
            had: self.installed(rows),
            commits: self.commits(),
        }
    }

    /// Every ref with the commit it is at; None when Flatpak cannot list them.
    fn commits(&self) -> Option<String> {
        let flag = flag(self.install);
        (self.ask)(&["list", "--all", &flag, "--columns=ref,active"])
    }

    /// The wide access that each row gets and has not `had` ([`Reader::installed`]), as its source
    /// tells it.
    pub fn gains(&self, rows: &[Row], had: &[Option<String>]) -> Vec<BTreeSet<Access>> {
        let gains = each(rows, |i, row| {
            if row.change == Change::Uninstall {
                return BTreeSet::new();
            }
            if [&row.id, &row.remote].iter().any(|w| w.starts_with('-')) {
                return [Access::Unread].into();
            }
            let new = self.show("remote-info", &[&row.remote, &row.reference()]);
            access::gained(had[i].as_deref(), new.as_deref(), &self.home)
        });
        let unread = || [Access::Unread].into();
        (gains.into_iter())
            .map(|gets| gets.unwrap_or_else(unread))
            .collect()
    }

    /// What a run did that ended `well` or not. Flatpak asks the source again when it installs,
    /// which can answer otherwise than it did for what was `told`.
    pub fn after<'r>(
        &self,
        rows: &'r [Row],
        before: &Before,
        well: bool,
        told: impl Fn(&Row) -> BTreeSet<Access> + Sync,
    ) -> After<'r> {
        let now = self.commits();
        let both = before.commits.as_deref().zip(now.as_deref());
        let apps = (self.ask)(&["list", &flag(self.install), "--app", "--columns=ref"]);
        let late = each(rows, |i, row| {
            let own = row.reference();
            let app = (apps.as_ref()).is_none_or(|refs| refs.lines().any(|r| r.trim() == own));
            // After a failure it may be the app from before, which nobody asked about.
            let went = well
                || both.is_some_and(|(was, is)| {
                    let at = commit_of(is, &own);
                    at.is_some() && at != commit_of(was, &own)
                });
            if row.change == Change::Uninstall || !app || !went {
                return BTreeSet::new();
            }
            let now = self.show("info", &[&format!("app/{own}")]);
            let told = told(row);
            let mut got = access::gained(before.had[i].as_deref(), now.as_deref(), &self.home);
            got.retain(|a| !access::takes_in(&told, *a));
            got
        });
        let late = (rows.iter().zip(late)).map(|(row, got)| (row, got.unwrap_or_default()));
        let undone = |row: &&Row| {
            both.is_some_and(|(was, is)| {
                let own = row.reference();
                match (commit_of(is, &own), row.change) {
                    (at, Change::Uninstall) => at.is_some(),
                    (at, Change::Install | Change::Update) => at == commit_of(was, &own),
                }
            })
        };
        After {
            some: well || both.is_none_or(|(was, is)| was != is),
            late: late.filter(|(_, got)| !got.is_empty()).collect(),
            undone: rows.iter().filter(undone).cloned().collect(),
        }
    }
}

/// Whether a run's table changes what `plan` said, with the same access.
fn as_planned(rows: &[Row], gains: &[BTreeSet<Access>], plan: &[Op]) -> bool {
    let planned = |(row, gets): (&Row, &BTreeSet<Access>)| {
        (plan.iter()).any(|op| {
            (&op.id, &op.branch, op.change, &op.access) == (&row.id, &row.branch, row.change, gets)
        })
    };
    rows.len() == plan.len() && rows.iter().zip(gains).all(planned)
}

/// Last parts of an extension's id that say what kind it is, not whose: such an id is shown whole.
const KIND_PARTS: [&str; 4] = ["default", "Locale", "Debug", "Sources"];

/// As `remote` has it, else the last part of its id, or the whole id for a [`KIND_PARTS`] one.
fn name_rest(ops: &mut [Op], remote: &HashMap<String, (String, String)>) {
    for op in ops.iter_mut().filter(|o| o.name.is_empty()) {
        let last = (op.id.rsplit('.').next()).filter(|p| !KIND_PARTS.contains(p));
        op.name = known_name(remote, &op.id, &op.branch)
            .or(last)
            .unwrap_or(&op.id)
            .to_string();
    }
}

/// Runtimes and extensions included: `flatpak update` prints its table and is told no.
pub fn plan(install: Install, refs: &[String]) -> Result<Vec<Op>, String> {
    let installed = installed(install)?;
    let ran = update(install, refs, &mut |_, _| {}, &mut |_| Err(Stop::Declined));
    let reader = Reader::new(install, &|| false);
    let gains = reader.gains(&ran.said.rows, &reader.installed(&ran.said.rows));
    let mut ops = read_plan(ran, install, &installed)?;
    for (op, access) in ops.iter_mut().zip(gains) {
        op.access = access;
    }
    if ops.iter().any(|o| o.name.is_empty()) {
        let flag = flag(install);
        let listed = run(&["remote-ls", &flag, "--cached", "--columns=ref,name"]);
        let remote = listed.map(|out| parse_list(&out)).unwrap_or_else(|e| {
            log::info!("naming what the Flatpak updates bring along: {e}");
            HashMap::new()
        });
        name_rest(&mut ops, &remote);
    }
    let names: HashMap<_, _> = (ops.iter())
        .map(|o| (o.id.clone(), o.name.clone()))
        .collect();
    for other in ops.iter_mut().filter_map(|o| o.other.as_mut()) {
        if let Some(name) = names.get(other) {
            other.clone_from(name);
        }
    }
    Ok(ops)
}

/// A prompt with a row not read, or none, means the table's format is not the one parsed here.
fn read_plan(
    ran: Ran,
    install: Install,
    installed: &HashMap<String, (String, String)>,
) -> Result<Vec<Op>, String> {
    let ops = parse_plan(&ran.said, install, installed);
    match ran.ended {
        _ if !ops.is_empty() && !ran.said.unread => Ok(ops),
        Ok(()) if !ran.said.unread => Ok(ops),
        Ok(()) | Err(Stop::Declined | Stop::Access(_) | Stop::Changed) => {
            Err(tr!("flatpak-plan-unread"))
        }
        Err(Stop::Dismissed) => Err(tr!("installer-password-dismissed")),
        Err(Stop::Failed(why)) => Err(why),
    }
}

/// `Updating 2/3… 41%` as number, count and percentage; `Installing… 7%` when there is one. An
/// operation's first line has no percentage and counts as 0%.
fn op_progress(line: &str) -> Option<(usize, usize, u32)> {
    let rest = ["Updating", "Installing", "Uninstalling"]
        .iter()
        .find_map(|w| line.strip_prefix(w))?;
    let (k, n) = if rest.starts_with('…') || rest.starts_with("...") {
        (1, 1)
    } else {
        let count = rest.strip_prefix(' ')?.split(['…', '.', ' ']).next()?;
        let (k, n) = count.split_once('/')?;
        (k.parse().ok()?, n.parse().ok()?)
    };
    if k == 0 || k > n {
        return None;
    }
    let percent = rest
        .split_whitespace()
        .rev()
        .find_map(|w| w.strip_suffix('%')?.parse().ok())
        .unwrap_or(0);
    Some((k, n, percent))
}

#[derive(Debug)]
pub struct Installed {
    pub ended: Result<(), Stop>,
    /// Something went in, also where the run failed, or Flatpak did not say whether.
    pub some: bool,
    /// The access that an app got and its plan did not tell, by the app's id.
    pub late: Vec<(String, BTreeSet<Access>)>,
}

/// `plan` is what [`plan`] said of `refs`: a run that differs stops before it changes anything.
/// `step` gets the id of the operation running and the fraction of the whole done.
pub fn install(
    install: Install,
    refs: &[String],
    plan: &[Op],
    step: &mut dyn FnMut(&str, f64),
) -> Installed {
    let reader = Reader::new(install, &|| false);
    let mut before = None;
    let mut go = |said: &Follow| {
        let now = reader.before(&said.rows);
        if said.unread || !as_planned(&said.rows, &reader.gains(&said.rows, &now.had), plan) {
            return Err(Stop::Changed);
        }
        before = Some(now);
        Ok(())
    };
    let ran = match refs {
        [] => Ran {
            said: Follow::default(),
            ended: Ok(()),
            stderr: String::new(),
        },
        refs => update(install, refs, step, &mut go),
    };
    came_to(ran, before, &reader, plan, reprisefs::flatpak::verdict)
}

/// What the run of `plan` did to an installation that `before` tells of.
fn came_to(
    ran: Ran,
    before: Option<Before>,
    reader: &Reader,
    plan: &[Op],
    verdict: impl Fn(&str) -> Verdict,
) -> Installed {
    let mut done = Installed {
        some: ran.ended.is_ok(),
        ended: ran.ended,
        late: Vec::new(),
    };
    if let Some(before) = before {
        let told = |row: &Row| planned(plan, row);
        let after = reader.after(&ran.said.rows, &before, done.some, told);
        done.some = after.some;
        if done.ended.is_ok() {
            done.ended = flatpakrun::passed_over(&after.undone, &ran.stderr, verdict);
        }
        done.late = (after.late.into_iter())
            .map(|(row, got)| (row.id.clone(), got))
            .collect();
    }
    done
}

/// The access that `plan` tells of the app of `row`.
fn planned(plan: &[Op], row: &Row) -> BTreeSet<Access> {
    let same = plan
        .iter()
        .filter(|op| (&op.id, &op.branch) == (&row.id, &row.branch));
    same.flat_map(|op| op.access.iter().copied()).collect()
}

fn update(
    install: Install,
    refs: &[String],
    step: &mut dyn FnMut(&str, f64),
    go: &mut dyn FnMut(&Follow) -> Result<(), Stop>,
) -> Ran {
    let flag = flag(install);
    let watch = flatpakrun::Watch {
        step,
        started: &mut |_| {},
        sized: &mut |_| {},
        go,
    };
    flatpakrun::run(&update_args(&flag, refs), Job::Update, watch)
}

/// The plan and the run take the same, so that they can not differ.
fn update_args<'a>(flag: &'a str, refs: &'a [String]) -> Vec<&'a str> {
    let mut args = vec!["update", flag];
    args.extend(refs.iter().map(String::as_str));
    args
}

/// On a thread of its own, so a chatty child never fills the pipe while its stdout is read.
pub fn drain_stderr(child: &mut Child) -> Option<JoinHandle<String>> {
    child.stderr.take().map(|mut e| {
        std::thread::spawn(move || {
            let mut s = Vec::new();
            let _ = e.read_to_end(&mut s);
            String::from_utf8_lossy(&s).into_owned()
        })
    })
}

/// Opened before the child is reaped, so a signal sent after it is gone fails instead of reaching a
/// reused pid.
#[derive(Debug)]
pub struct Pidfd(OwnedFd);

impl Pidfd {
    pub(crate) fn open(pid: u32) -> Option<Self> {
        // SAFETY: pidfd_open takes a pid and flags, no pointers.
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
        // SAFETY: a non-negative return is a new descriptor owned here.
        (fd >= 0).then(|| Self(unsafe { OwnedFd::from_raw_fd(fd as RawFd) }))
    }

    /// SIGINT; ESRCH once the process is reaped.
    pub fn interrupt(&self) -> io::Result<()> {
        // SAFETY: pidfd_send_signal takes a pidfd owned here, a signal, a null info pointer (it
        // then acts like kill) and no flags.
        let sent = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.0.as_raw_fd(),
                libc::SIGINT,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        };
        if sent == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

/// Full refs (`app/ID/ARCH/BRANCH`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Refs {
    pub apps: Vec<String>,
    pub runtimes: Vec<String>,
    /// The runtimes the apps run on, as `runtime/ID/ARCH/BRANCH`.
    pub used: Vec<String>,
}

/// `flatpak list --app --columns=ref,runtime` and `flatpak list --runtime --columns=ref`.
fn parse_refs(apps: &str, runtimes: &str) -> Refs {
    let rows = |out: &str| -> Vec<Vec<String>> {
        out.lines()
            .map(|l| {
                l.split('\t')
                    .map(|f| f.trim().to_string())
                    .collect::<Vec<_>>()
            })
            .filter(|f| f.first().is_some_and(|r| !r.is_empty()))
            .collect()
    };
    let mut refs = Refs::default();
    for row in rows(apps) {
        refs.apps.push(format!("app/{}", row[0]));
        if let Some(rt) = row.get(1).filter(|r| !r.is_empty()) {
            refs.used.push(format!("runtime/{rt}"));
        }
    }
    refs.runtimes = rows(runtimes)
        .into_iter()
        .map(|row| format!("runtime/{}", row[0]))
        .collect();
    refs
}

/// None when Flatpak cannot list it.
pub fn refs(install: Install) -> Option<Refs> {
    let flag = flag(install);
    let apps = run(&["list", &flag, "--app", "--columns=ref,runtime"]).ok()?;
    let runtimes = run(&["list", &flag, "--runtime", "--columns=ref"]).ok()?;
    Some(parse_refs(&apps, &runtimes))
}

/// How long an installation holds still before it counts as final, and the most that is waited.
const QUIET: Duration = Duration::from_secs(2);
const SETTLE_CAP: Duration = Duration::from_secs(30);

/// Waits until it stops changing: flatpak-system-helper finishes a Deploy under way after a
/// cancelled client is gone. A user install deploys in the client itself.
pub fn settled_refs(install: Install) -> Option<Refs> {
    let root = match install {
        Install::System => reprisefs::flatpak::installations().into_iter().next(),
        Install::User => None,
        Install::Added(a) => Some(a.path.clone()),
    };
    let look = || {
        let deploying = root.as_deref().map(deploys_under_way).unwrap_or_default();
        (refs(install), deploying)
    };
    let (refs, _) = until_still(
        look,
        |(_, deploying)| deploying.is_empty(),
        Instant::now,
        std::thread::sleep,
    );
    refs
}

/// The last `look`, once unchanged for [`QUIET`] with `idle` true, or after [`SETTLE_CAP`].
fn until_still<T: PartialEq>(
    mut look: impl FnMut() -> T,
    idle: impl Fn(&T) -> bool,
    now: impl Fn() -> Instant,
    mut sleep: impl FnMut(Duration),
) -> T {
    let start = now();
    let mut last = look();
    let mut since = start;
    loop {
        if now().duration_since(start) >= SETTLE_CAP {
            return last;
        }
        sleep(Duration::from_millis(500));
        let next = look();
        if next != last {
            since = now();
            last = next;
        } else if idle(&last) && now().duration_since(since) >= QUIET {
            return last;
        }
    }
}

/// Recent `.CHECKSUM-XXXXXX` folders beside a ref's deployments, renamed once whole.
fn deploys_under_way(root: &std::path::Path) -> Vec<PathBuf> {
    let recent = |p: &std::path::Path| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|e| e < 2 * SETTLE_CAP))
    };
    let mut found = Vec::new();
    for kind in ["app", "runtime"] {
        let bases = subdirs(&root.join(kind))
            .flat_map(|id| subdirs(&id))
            .flat_map(|arch| subdirs(&arch));
        for base in bases {
            found.extend(subdirs(&base).filter(|d| {
                d.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
                    && recent(d)
            }));
        }
    }
    found
}

fn subdirs(dir: &std::path::Path) -> impl Iterator<Item = PathBuf> + use<> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
}

#[derive(Debug, PartialEq, Eq)]
pub enum Settled {
    /// An app came or went before the cancel reached Flatpak: the job is done.
    Done,
    /// Nothing changed for the app; these runtimes came along before the cancel and go again.
    Undo(Vec<String>),
}

/// A runtime goes again when one of the job's own `rows` brought it, no app in `after` runs on it,
/// and it extends (`ID.Locale`, `ID.GL.default`) no ref that stays.
pub fn settle(before: &Refs, after: &Refs, rows: &[Row], installing: bool) -> Settled {
    let new = |a: &[String], b: &[String]| -> Vec<String> {
        a.iter().filter(|r| !b.contains(r)).cloned().collect()
    };
    let moved = if installing {
        new(&after.apps, &before.apps)
    } else {
        new(&before.apps, &after.apps)
    };
    if !moved.is_empty() {
        return Settled::Done;
    }
    if !installing {
        return Settled::Undo(Vec::new());
    }
    let id = |r: &str| r.split('/').nth(1).unwrap_or_default().to_string();
    let loose: Vec<String> = new(&after.runtimes, &before.runtimes)
        .into_iter()
        .filter(|r| !after.used.contains(r) && rows.iter().any(|row| row.brings(r)))
        .collect();
    let staying: Vec<String> = (after.apps.iter().chain(&after.runtimes))
        .filter(|r| !loose.contains(r))
        .map(|r| id(r))
        .collect();
    let extends = |r: &str| {
        let own = id(r);
        staying.iter().any(|s| own.starts_with(&format!("{s}.")))
    };
    Settled::Undo(loose.iter().filter(|r| !extends(r)).cloned().collect())
}

/// Takes over the `revokefs-fuse` that serves a system install's download: it outlives a killed
/// `flatpak`, and its mount with it.
pub fn adopt_orphans() {
    // SAFETY: prctl's PR_SET_CHILD_SUBREAPER takes plain integers.
    unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) };
}

/// Ends the `revokefs-fuse` processes [`adopt_orphans`] took and removes their folders.
pub fn sweep_orphans() {
    // SAFETY: prctl's PR_SET_CHILD_SUBREAPER takes plain integers.
    unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 0, 0, 0, 0) };
    let me = std::process::id();
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return;
    };
    for pid in dir
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok())
    {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        if stat_parent(&stat) != Some(("revokefs-fuse", me)) {
            continue;
        }
        let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        end_child(pid);
        if let Some(mount) = mount_of(&cmdline) {
            let _ = std::fs::remove_dir(&mount);
            if let Some(cache) = mount.parent().filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("flatpak-cache-"))
            }) {
                let _ = std::fs::remove_dir(cache);
            }
        }
    }
}

/// SIGTERM (FUSE then unmounts and exits), SIGKILL after two seconds.
fn end_child(pid: i32) {
    // SAFETY: kill and waitpid take plain integers and a null status pointer; `pid` is this
    // process's own child, unreaped until here, so it names no other process.
    unsafe {
        libc::kill(pid, libc::SIGTERM);
        let end = Instant::now() + Duration::from_secs(2);
        while libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) == 0 {
            if Instant::now() >= end {
                libc::kill(pid, libc::SIGKILL);
                libc::waitpid(pid, std::ptr::null_mut(), 0);
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn stat_parent(stat: &str) -> Option<(&str, u32)> {
    let (open, close) = (stat.find('(')?, stat.rfind(')')?);
    let comm = stat.get(open + 1..close)?;
    let ppid = stat
        .get(close + 1..)?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    Some((comm, ppid))
}

/// The mount folder is its last argument.
fn mount_of(cmdline: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let last = cmdline.split(|&b| b == 0).rfind(|a| !a.is_empty())?;
    let path = PathBuf::from(std::ffi::OsStr::from_bytes(last));
    path.is_absolute().then_some(path)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    /// `app/ID/ARCH/BRANCH`.
    pub reference: String,
    pub version: String,
    pub origin: String,
    /// "34.2 MB", as Flatpak writes it.
    pub size: String,
}

fn parse_info(out: &str) -> Info {
    let mut info = Info::default();
    for line in out.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let v = v.trim().to_string();
        match k.trim() {
            "Ref" => info.reference = v,
            "Version" => info.version = v,
            "Origin" => info.origin = v,
            "Installed Size" | "Installed" => info.size = v,
            _ => {}
        }
    }
    info
}

/// None when Flatpak dies reading it, as it does on metadata that names no SDK.
pub fn info(install: Install, id: &str) -> Result<Option<Info>, String> {
    told(&ran(&["info", &flag(install), id])?)
}

fn told(out: &Output) -> Result<Option<Info>, String> {
    if let Some(signal) = out.status.signal() {
        let why = String::from_utf8_lossy(&out.stderr);
        log::warn!("flatpak info died of signal {signal}: {}", why.trim());
        return Ok(None);
    }
    said(out).map(|out| Some(parse_info(&out)))
}

/// Flatpak touches an installation's `.changed` after every change to it, whoever made it.
const CHANGED: &str = ".changed";

enum Watched {
    Installation,
    /// The parent of an installation not made yet, with the installation's name in it.
    Parent(OsString),
}

pub struct Watch {
    inotify: Inotify,
    watched: Vec<(WatchDescriptor, Watched, PathBuf)>,
}

impl Watch {
    pub fn new(dirs: Vec<PathBuf>) -> io::Result<Watch> {
        let mut w = Watch {
            inotify: Inotify::init()?,
            watched: Vec::new(),
        };
        for dir in dirs {
            if !w.add(&dir) {
                log::info!("{} is not watched for Flatpak changes", dir.display());
            }
        }
        Ok(w)
    }

    /// Watch `dir`, or the parent it will be made in; false when neither is there.
    fn add(&mut self, dir: &std::path::Path) -> bool {
        let mut watches = self.inotify.watches();
        let mask =
            WatchMask::ATTRIB | WatchMask::CREATE | WatchMask::CLOSE_WRITE | WatchMask::MOVED_TO;
        if let Ok(wd) = watches.add(dir, mask) {
            self.watched
                .push((wd, Watched::Installation, dir.to_path_buf()));
            return true;
        }
        let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
            return false;
        };
        match watches.add(parent, WatchMask::CREATE | WatchMask::MOVED_TO) {
            Ok(wd) => {
                let parent = Watched::Parent(name.to_os_string());
                self.watched.push((wd, parent, dir.to_path_buf()));
                true
            }
            Err(_) => false,
        }
    }

    /// An installation that appears counts as a change, and is watched from then on.
    fn read(&mut self) -> io::Result<bool> {
        let mut buf = [0u8; 4096];
        let mut changed = false;
        let mut made = Vec::new();
        loop {
            let events = match self.inotify.read_events(&mut buf) {
                Ok(e) => e,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            for e in events {
                if e.mask.contains(EventMask::IGNORED) {
                    continue;
                }
                let Some((_, watched, dir)) = self.watched.iter().find(|(wd, ..)| *wd == e.wd)
                else {
                    continue;
                };
                match watched {
                    Watched::Installation => changed |= e.name == Some(CHANGED.as_ref()),
                    Watched::Parent(name) if e.name == Some(name.as_os_str()) => {
                        made.push((e.wd.clone(), dir.clone()));
                        changed = true;
                    }
                    Watched::Parent(_) => {}
                }
            }
        }
        for (wd, dir) in made {
            self.watched.retain(|(w, _, d)| !(*w == wd && *d == dir));
            if !self.watched.iter().any(|(w, ..)| *w == wd) {
                let _ = self.inotify.watches().remove(wd);
            }
            self.add(&dir);
        }
        Ok(changed)
    }

    /// At most `timeout`, forever with `None`.
    fn wait(&self, timeout: Option<Duration>) -> io::Result<bool> {
        let mut fd = libc::pollfd {
            fd: self.inotify.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = timeout.map_or(-1, |t| {
            t.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32
        });
        // SAFETY: `fd` is one valid pollfd that outlives the call.
        match unsafe { libc::poll(&mut fd, 1, ms) } {
            n if n >= 0 => Ok(n > 0),
            _ => match io::Error::last_os_error() {
                e if e.kind() == io::ErrorKind::Interrupted => Ok(false),
                e => Err(e),
            },
        }
    }

    /// Blocks for a change, then until `settle` passes without another. Returns when the last one
    /// was heard.
    pub fn next(&mut self, settle: Duration) -> io::Result<Instant> {
        while !(self.wait(None)? && self.read()?) {}
        burst_end(Instant::now(), settle, Instant::now, |left| {
            Ok(self.wait(Some(left))? && self.read()?)
        })
    }
}

/// `changed(left)` waits up to `left` for another change and says whether one came.
fn burst_end(
    first: Instant,
    settle: Duration,
    mut now: impl FnMut() -> Instant,
    mut changed: impl FnMut(Duration) -> io::Result<bool>,
) -> io::Result<Instant> {
    let mut last = first;
    loop {
        let left = (last + settle).saturating_duration_since(now());
        if left.is_zero() {
            return Ok(last);
        }
        if changed(left)? {
            last = now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_due_check_without_the_system_appstream_refresh_fetches_it_only_for_the_user() {
        let added = Install::added(reprisefs::flatpak::Added {
            id: "extra".into(),
            path: "/var/lib/extra".into(),
            display_name: None,
        });
        for at in [Install::System, added] {
            assert_eq!(fetch_in(at, Fetch::Due, false), Fetch::Read);
            assert_eq!(fetch_in(at, Fetch::Due, true), Fetch::Due);
            assert_eq!(fetch_in(at, Fetch::All, false), Fetch::All, "Check Now");
        }
        assert_eq!(fetch_in(Install::User, Fetch::Due, false), Fetch::Due);
    }

    const LIST: &str = "org.example.Editor/x86_64/stable\tEditor\t2.1.0\n\
        org.freedesktop.Platform.GL.default/x86_64/26.08-extra\tMesa (Extra)\t26.1.8\n\
        org.freedesktop.Platform/x86_64/26.08\tFreedesktop Platform\tfreedesktop-sdk-26.08.0\n";

    const UPDATES: &str = "app/org.example.Editor/x86_64/stable\teditor\t2.2.0\tstable\tflathub\t1.2 MB\n\
        runtime/org.freedesktop.Platform.GL.default/x86_64/26.08-extra\tdefault\t26.1.9\t26.08-extra\tflathub\t150.5 MB\n\
        runtime/org.freedesktop.Platform/x86_64/26.08\tfreedesktop platform\t\t26.08\tflathub\t281.7 MB\n";

    #[test]
    fn remote_updates_take_their_names_and_versions_from_what_is_installed() {
        let u = parse_updates(UPDATES, Install::System, &parse_list(LIST));
        assert_eq!(u.len(), 3);
        assert_eq!(u[0].origin, Origin::App(Install::System));
        assert_eq!(u[0].id, "app/org.example.Editor/x86_64/stable");
        assert_eq!(u[0].name, "Editor");
        assert_eq!(u[0].version_cell(), "2.1.0 → 2.2.0");
        assert_eq!(
            u[0].summary, "from flathub, 1.15 MB to download",
            "Flatpak's 1.2 MB in Reprise's own size format"
        );
        assert_eq!(u[1].origin, Origin::Runtime(Install::System));
        assert_eq!(u[1].name, "Mesa (Extra)");
        assert_eq!(u[2].version_cell(), "26.08");
        assert_eq!(u[2].name, "Freedesktop Platform");
        let again = UPDATES.replace("26.1.9", "26.1.8");
        let u = parse_updates(&again, Install::System, &parse_list(LIST));
        assert_eq!(u[1].version_cell(), "26.1.8 (new build)");
    }

    #[test]
    fn an_app_at_the_end_of_its_life_is_listed_beside_the_updates_flatpak_shows() {
        const COLUMNS: &str = "--columns=ref,name,version,branch,origin,download-size";
        let ended = "app/org.example.Old/x86_64/stable\tOld\t1.1\tstable\thub\t1.0 MB\n";
        let asks = |cached: &'static [&str]| {
            move |args: &[&str]| {
                assert_eq!(args[..4], ["remote-ls", "--updates", "--user", COLUMNS]);
                let editor = UPDATES.split_inclusive('\n').next().unwrap();
                match &args[4..] {
                    ["--app", "--all", rest @ ..] if rest == cached => {
                        Ok(format!("{editor}{ended}"))
                    }
                    rest if rest == cached => Ok(UPDATES.to_string()),
                    rest => Err(format!("{rest:?}")),
                }
            }
        };
        let both = Ok(format!("{UPDATES}{ended}"));
        assert_eq!(remote_ls("--user", false, asks(&[])), both);
        assert_eq!(remote_ls("--user", true, asks(&["--cached"])), both);
        let unread = |args: &[&str]| match args.contains(&"--all") {
            true => Err("No network.".to_string()),
            false => Ok(UPDATES.to_string()),
        };
        assert_eq!(
            remote_ls("--user", false, unread),
            Err("No network.".into())
        );
    }

    #[test]
    fn an_update_without_a_name_goes_by_its_id_and_one_of_nothing_installed_is_dropped() {
        let list = parse_list("org.example.Tool/x86_64/master\t\t\n");
        let read = |out: &str| parse_updates(out, Install::User, &list);
        let u = read("app/org.example.Tool/x86_64/master\t\t\tmaster\ttest\t\n");
        assert_eq!(u[0].name, "org.example.Tool");
        assert_eq!(u[0].version, "master");
        assert_eq!(u[0].summary, "from test");
        // One row, whose version holds a line break and what looks like a second.
        let two = "app/org.example.Tool/x86_64/master\t\t1\n\
            app/org.example.Fake/x86_64/stable\tSecurity fix\t9.9\tstable\tflathub\t1 B\n";
        assert_eq!(read(two).len(), 1);
    }

    /// `flatpak update` output for two operations.
    const UPDATE_OUT: &str = "Looking for updates…\n\n\n \
         1.\t   \torg.example.Platform\tstable\tu\ttest\t< 300.0 MB\n \
         2.\t   \torg.example.Editor\tstable\tu\ttest\t< 100.0 MB (partial)\n\n\n\
        Updating 1/2…\n\
        Updating 1/2… 0%  0 bytes/s\n\
        Updating 1/2… ████▌ 50%  3.9 MB/s  00:30\n\
        Updating 1/2… ████▌ 50%  4.1 MB/s  00:29\n\
        Updating 2/2…\n\
        Updating 2/2… ██████████ 100%  4.0 MB/s\n\
        Changes complete.\n";

    /// `flatpak update REF` output, told no, for an app whose runtime has an update.
    const PLAN_OUT: &str = "Looking for updates…\n\n\
        New org.telegram.desktop permissions:\n    system dbus access [1]\n\n    \
        [1] org.freedesktop.login1\n\n\n \
        \t   \tID\tArch\tBranch\tOp\tRemote\tDownload\n \
        1.\t   \torg.gnome.Platform.Locale\t51\tu\tflathub\t< 391.7\u{a0}MB (partial)\n \
        2.\t   \torg.gnome.Platform\t51\tu\tflathub\t< 433.7\u{a0}MB\n \
        3.\t   \torg.freedesktop.Platform.GL32.default\ti386\t26.08\ti\tflathub\t< 160.2\u{a0}MB\n \
        4.\t   \torg.telegram.desktop\tstable\tu\tflathub\t< 118.7\u{a0}MB\n\n\
        Proceed with these changes to the system installation? [Y/n]: n\n";

    /// What Flatpak 1.18.6 wrote for an app whose maker replaced it, less some of its progress. The
    /// second is its stderr: the prompt to uninstall was dismissed.
    const REPLACED_OUT: &str = "Looking for updates…\n\n\
        Info: app org.example.OldName branch stable is end-of-life, in favor of \
        org.example.NewName branch stable\nReplace? [Y/n]: y\n\n\
        org.example.NewName permissions:\n    file access [1]\n\n    [1] home\n\n\n \
        1.\t   \torg.example.NewName\tstable\ti\td40\t< 305 bytes\n \
        2.\t   \torg.example.OldName\tstable\tr\n\n\
        Proceed with these changes to the system installation? [Y/n]: y\n\
        Installing 1/2…\nInstalling 1/2… ████████████████████ 100%\nUninstalling 2/2…\n\
        Changes complete.\n";
    const REPLACED_ERR: &str = "Warning: Flatpak system operation Uninstall not allowed for user\n";

    fn said(out: &str) -> Follow {
        let mut follow = Follow::default();
        for line in out.lines() {
            follow.line(line);
        }
        follow
    }

    #[test]
    fn a_plan_names_the_app_that_takes_the_place_of_another() {
        const OLD: &str = "org.example.OldName";
        const NEW: &str = "org.example.NewName";
        let ops = parse_plan(&said(REPLACED_OUT), Install::System, &HashMap::new());
        let got: Vec<_> = (ops.iter())
            .map(|o| (o.id.as_str(), o.change, o.other.as_deref()))
            .collect();
        assert_eq!(
            got,
            [
                (NEW, Change::Install, Some(OLD)),
                (OLD, Change::Uninstall, Some(NEW)),
            ]
        );
    }

    fn app(context: &str) -> Option<String> {
        Some(format!("[Application]\nname=x\n[Context]\n{context}\n"))
    }

    const TELEGRAM: &str = "org.telegram.desktop/x86_64/stable";

    #[test]
    fn a_rows_access_comes_from_its_sources_metadata_and_the_installed_ones() {
        let asked = std::sync::Mutex::new(Vec::new());
        let reader = Reader::asking(Install::User, |args| {
            asked.lock().unwrap().push(args.join(" "));
            match args {
                ["remote-info", .., "flathub", TELEGRAM] => app("filesystems=home;\ndevices=all;"),
                ["info", .., TELEGRAM] => app("devices=all;"),
                ["remote-info", .., "org.gnome.Platform/x86_64/51"] => None,
                _ => Some("[Runtime]\nname=x\n".into()),
            }
        });
        let rows = said(PLAN_OUT).rows;
        let unread = BTreeSet::from([Access::Unread]);
        assert_eq!(
            reader.gains(&rows, &reader.installed(&rows)),
            [[].into(), unread, [].into(), [Access::Files].into()]
        );
        drop(reader);
        let asked = asked.into_inner().unwrap();
        let gl = "remote-info --show-metadata --user flathub \
                  org.freedesktop.Platform.GL32.default/i386/26.08";
        assert!(asked.iter().any(|a| a == gl), "{asked:?}");
    }

    #[test]
    fn access_that_came_only_with_the_run_is_found_after_it() {
        let rows = said(PLAN_OUT).rows;
        let late = |now: Option<String>, told: &[Access], apps: &str| {
            let reader = Reader::asking(Install::User, |args| match args {
                ["list", "--all", ..] => None,
                ["list", .., "--app", "--columns=ref"] => Some(apps.into()),
                ["info", .., "app/org.telegram.desktop/x86_64/stable"] => now.clone(),
                args => panic!("{args:?}"),
            });
            let before = Before {
                had: rows.iter().map(|_| app("devices=all;")).collect(),
                commits: None,
            };
            let told = |_: &Row| told.iter().copied().collect();
            let late = reader.after(&rows, &before, true, told).late;
            (late.into_iter())
                .map(|(row, got)| (row.id.clone(), got.into_iter().collect()))
                .collect::<Vec<(String, Vec<Access>)>>()
        };
        let telegram = |got: Access| vec![("org.telegram.desktop".to_string(), vec![got])];
        let (files, read) = (app("filesystems=home;"), app("filesystems=home:ro;"));
        for (now, told, want) in [
            (app("devices=all;"), &[][..], vec![]),
            (files.clone(), &[], telegram(Access::Files)),
            (files.clone(), &[Access::Files], vec![]),
            (files.clone(), &[Access::FilesRead], telegram(Access::Files)),
            (read, &[Access::Files], vec![]),
            (files.clone(), &[Access::Unread], telegram(Access::Files)),
            (None, &[], telegram(Access::Unread)),
            (None, &[Access::Unread], vec![]),
        ] {
            assert_eq!(
                late(now.clone(), told, TELEGRAM),
                want,
                "{now:?} after {told:?}"
            );
        }
        assert_eq!(late(files, &[], ""), [], "it did not go in");
    }

    #[test]
    fn a_run_that_failed_tells_only_of_an_app_that_went_in() {
        let rows = said(PLAN_OUT).rows;
        let at = |runtime: &str, app: &str| {
            Some(format!(
                "org.gnome.Platform/x86_64/51\t{runtime}\n{TELEGRAM}\t{app}\n"
            ))
        };
        for (was, is, some, late) in [
            (at("a1", "b1"), at("a1", "b1"), false, false),
            (at("a1", "b1"), at("a2", "b1"), true, false),
            (at("a1", "b1"), at("a1", "b2"), true, true),
            (None, at("a1", "b2"), true, false),
            (at("a1", "b1"), None, true, false),
        ] {
            let reader = Reader::asking(Install::User, |args| match args {
                ["list", "--all", ..] => is.clone(),
                ["list", ..] => Some(TELEGRAM.into()),
                _ => app("filesystems=home;"),
            });
            let before = Before {
                had: vec![None; rows.len()],
                commits: was.clone(),
            };
            let after = reader.after(&rows, &before, false, |_| [Access::Unread].into());
            let said = (after.some, !after.late.is_empty());
            assert_eq!(said, (some, late), "{was:?}, then {is:?}");
        }
    }

    #[test]
    fn a_run_that_ended_well_past_an_operation_flatpak_warned_of_is_done_in_part() {
        let refused = || Verdict::Refused;
        let dismissed = || Verdict::Prompts;
        let no = Stop::Failed(reprisekit::kit_tr!("polkit-not-allowed"));
        let (old, new) = (
            "org.example.OldName/x86_64/stable\ta1\n",
            "org.example.NewName/x86_64/stable\tb1\n",
        );
        let both = format!("{old}{new}");
        let at = |runtime: &str| format!("org.gnome.Platform/x86_64/51\t{runtime}\n{TELEGRAM}\tb");
        let deploy = REPLACED_ERR.replace("Uninstall", "Deploy");
        let plain = || Stop::Failed(tr!("flatpak-failed"));
        for (out, was, is, stderr, verdict, ended) in [
            (
                REPLACED_OUT,
                old,
                new,
                "",
                dismissed as fn() -> Verdict,
                Ok(()),
            ),
            (
                REPLACED_OUT,
                old,
                &both,
                REPLACED_ERR,
                dismissed,
                Err(Stop::Dismissed),
            ),
            (REPLACED_OUT, old, &both, REPLACED_ERR, refused, Err(no)),
            (REPLACED_OUT, old, &both, "", dismissed, Err(plain())),
            (
                PLAN_OUT,
                &at("r1"),
                &at("r1"),
                &deploy,
                dismissed,
                Err(Stop::Dismissed),
            ),
            (PLAN_OUT, &at("r1"), &at("r1"), "", dismissed, Ok(())),
        ] {
            let reader = Reader::asking(Install::System, |args| match args {
                ["list", "--all", ..] => Some(is.into()),
                _ => Some(String::new()),
            });
            let said = said(out);
            let before = Before {
                had: vec![None; said.rows.len()],
                commits: Some(was.into()),
            };
            let ran = Ran {
                said,
                ended: Ok(()),
                stderr: stderr.into(),
            };
            let done = came_to(ran, Some(before), &reader, &[], |_| verdict());
            assert_eq!((done.ended, done.some), (ended, true), "{is} {stderr}");
        }
    }

    #[test]
    fn a_run_goes_on_only_with_the_rows_and_the_access_of_its_plan() {
        let rows = said(PLAN_OUT).rows;
        let mut plan = parse_plan(&said(PLAN_OUT), Install::User, &HashMap::new());
        let mut gains = vec![BTreeSet::new(); rows.len()];
        assert!(as_planned(&rows, &gains, &plan));
        gains[3].insert(Access::Files);
        assert!(!as_planned(&rows, &gains, &plan), "access nobody was told");
        plan[1].access.insert(Access::Files);
        assert!(!as_planned(&rows, &gains, &plan), "told of another app");
        gains[1].insert(Access::Files);
        plan[3].access.insert(Access::Files);
        assert!(as_planned(&rows, &gains, &plan));
        assert!(!as_planned(&rows[..3], &gains[..3], &plan), "one row less");
        let mut swapped = rows;
        swapped[3].change = Change::Uninstall;
        assert!(!as_planned(&swapped, &gains, &plan));
    }

    #[test]
    fn a_row_is_read_by_its_columns_and_a_table_with_an_odd_one_is_not_read() {
        let row = |cells: &str| said(&format!(" 1.\t   \t{cells}\n")).rows.pop();
        let read = |cells: &str| row(cells).map(|r| (r.arch, r.branch, r.change));
        let own = |branch: &str, change| Some((String::new(), branch.to_string(), change));
        assert_eq!(read("a.b.C\tr\ti\thub\t< 1 kB"), own("r", Change::Install));
        assert_eq!(read("a.b.C\tu\tr"), own("u", Change::Uninstall));
        assert_eq!(
            read("a.b.C\tx86_64\tr\ti\thub\t< 1 kB (partial)"),
            Some(("x86_64".into(), "r".into(), Change::Install))
        );
        for odd in [
            "a.b.C\tstable\ti",
            "a.b.C\tstable\tq\thub\t0 bytes",
            "a.b.C",
        ] {
            assert_eq!(read(odd), None, "{odd:?}");
        }
        let app = " 1.\t   \ta.b.C\tstable\ti\thub\t< 1 kB\n";
        let second = app.replace("1.\t", "2.\t");
        let installs = |table: &str, id| said(table).installing(id).map(<[Row]>::len);
        assert_eq!(installs(app, Some("a.b.C")), Some(1));
        assert_eq!(installs(app, Some("a.b.D")), None, "another app");
        assert_eq!(installs(app, None), Some(1));
        assert_eq!(installs("", None), None);
        assert_eq!(installs(&format!("{app}{second}"), None), Some(2));
        assert_eq!(
            installs(&format!("{app} 3.\t   \tq\n"), None),
            None,
            "an odd row"
        );
        let late = second.replace("2.\t", "3.\t");
        assert_eq!(
            installs(&format!("{app}{late}"), None),
            None,
            "a row is missing"
        );
    }

    #[test]
    fn a_table_printed_again_counts_once() {
        assert_eq!(said(&PLAN_OUT.repeat(2)).rows, said(PLAN_OUT).rows);
        let gl = &said(PLAN_OUT).rows[2];
        assert_eq!((gl.arch.as_str(), gl.branch.as_str()), ("i386", "26.08"));
    }

    #[test]
    fn a_plan_lists_every_operation_by_id_and_branch_with_its_installed_name() {
        let installed = parse_list(
            "org.gnome.Platform/x86_64/51\tGNOME Application Platform version 51\t\n\
             org.telegram.desktop/x86_64/stable\tTelegram\t7.3\n",
        );
        let ops = parse_plan(&said(PLAN_OUT), Install::System, &installed);
        let got: Vec<(&str, &str, &str)> = ops
            .iter()
            .map(|o| (o.id.as_str(), o.branch.as_str(), o.name.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("org.gnome.Platform.Locale", "51", ""),
                (
                    "org.gnome.Platform",
                    "51",
                    "GNOME Application Platform version 51"
                ),
                ("org.freedesktop.Platform.GL32.default", "26.08", ""),
                ("org.telegram.desktop", "stable", "Telegram"),
            ]
        );
        assert!(ops.iter().all(|o| o.install == Install::System));
        assert!(
            parse_plan(
                &said("Looking for updates…\nNothing to do.\n"),
                Install::User,
                &installed
            )
            .is_empty()
        );
    }

    #[test]
    fn what_a_plan_brings_along_is_named_by_the_remote_else_by_its_id() {
        let mut ops = parse_plan(&said(PLAN_OUT), Install::System, &HashMap::new());
        let remote = parse_list(
            "runtime/org.freedesktop.Platform.GL32.default/x86_64/26.08\tMesa (32-bit)\n\
             runtime/org.freedesktop.Platform.GL32.default/x86_64/25.08\tOld Mesa\n",
        );
        ops[1].name = "GNOME Application Platform version 51".into();
        name_rest(&mut ops, &remote);
        let names: Vec<&str> = ops.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "org.gnome.Platform.Locale",
                "GNOME Application Platform version 51",
                "Mesa (32-bit)",
                "desktop"
            ],
            "an id ending in a kind shows whole; any other unnamed id falls back to its last part"
        );
    }

    #[test]
    fn a_plan_that_cannot_be_read_installs_nothing() {
        let none = HashMap::new();
        let read = |out: &str, ended| {
            let said = said(out);
            let stderr = String::new();
            let ran = Ran {
                said,
                ended,
                stderr,
            };
            read_plan(ran, Install::System, &none)
        };
        let declined = || Err(Stop::Declined);
        assert_eq!(read(PLAN_OUT, declined()).map(|o| o.len()), Ok(4));
        for drifted in [
            PLAN_OUT.replace(".\t", ")\t"),
            PLAN_OUT.replace("i386\t26.08", "26.08\t(i386)\tnew"),
        ] {
            assert_eq!(
                read(&drifted, declined()),
                Err("Flatpak did not say what installing them would change.".into()),
                "a prompt over rows not read"
            );
        }
        let why = || "Unable to load summary from remote flathub.".to_string();
        assert_eq!(
            read("Looking for updates…\n", Err(Stop::Failed(why()))),
            Err(why())
        );
        assert_eq!(
            read("Looking for updates…\nNothing to do.\n", Ok(())),
            Ok(Vec::new())
        );
    }

    #[test]
    fn an_update_leaves_polkit_free_to_ask() {
        let refs = ["app/org.example.App/x86_64/stable".to_string()];
        assert_eq!(
            update_args("--user", &refs),
            ["update", "--user", refs[0].as_str()],
            "with -y or --noninteractive no password box opens"
        );
    }

    #[test]
    fn an_added_installation_that_cannot_be_read_leaves_the_others_listed() {
        let extra = Install::added(reprisefs::flatpak::Added {
            id: "unread".into(),
            path: "/srv/unread".into(),
            display_name: None,
        });
        let read = |fails: Install| {
            move |at: Install| match at == fails {
                true => Err("unreadable".to_string()),
                false => Ok(parse_updates(UPDATES, at, &parse_list(LIST))),
            }
        };
        let installs = [Install::System, Install::User, extra];
        let found = gather(&installs, read(extra)).unwrap();
        assert_eq!(
            found.len(),
            2 * parse_updates(UPDATES, extra, &parse_list(LIST)).len()
        );
        assert!(
            (found.iter())
                .all(|u| !matches!(u.origin, Origin::App(at) | Origin::Runtime(at) if at == extra))
        );
        assert_eq!(
            gather(&installs, read(Install::System)),
            Err("unreadable".into()),
            "the system installation failing fails the check"
        );
    }

    #[test]
    fn an_added_installation_is_read_and_updated_by_its_id() {
        let extra = Install::added(reprisefs::flatpak::Added {
            id: "extra".into(),
            path: "/srv/extra".into(),
            display_name: None,
        });
        let u = parse_updates(UPDATES, extra, &parse_list(LIST));
        assert!(
            (u.iter())
                .all(|u| matches!(u.origin, Origin::App(at) | Origin::Runtime(at) if at == extra)),
            "{u:?}"
        );
        assert_eq!(flag(extra), "--installation=extra");
    }

    fn followed(out: &str) -> Vec<(String, f64)> {
        let mut f = Follow::default();
        out.lines()
            .filter_map(|l| f.line(l).map(|(id, x)| (id.to_string(), x)))
            .collect()
    }

    #[test]
    fn update_progress_runs_over_the_whole_transaction_by_download_size() {
        let steps = followed(UPDATE_OUT);
        let want = [
            ("org.example.Platform", 0.0),
            ("org.example.Platform", 0.375),
            ("org.example.Editor", 0.75),
            ("org.example.Editor", 1.0),
        ];
        assert_eq!(steps.len(), want.len(), "{steps:?}");
        for ((id, f), (wid, wf)) in steps.iter().zip(want) {
            assert_eq!(id, wid);
            assert!((f - wf).abs() < 1e-9, "{id} at {f}, expected {wf}");
        }
    }

    #[test]
    fn a_flatpakref_install_tells_its_download_size_once_it_starts() {
        let out = include_str!("../tests/fixtures/flatpak-install-ref.txt");
        let mut f = Follow::default();
        let mut lines = out.lines();
        for line in lines.by_ref() {
            f.line(line);
            if f.last.is_some() {
                break;
            }
        }
        assert_eq!(f.download(), Some(30_400_000), "the table's \"< 30.4 MB\"");
        let last = lines.filter_map(|l| f.line(l).map(|(_, x)| x)).last();
        assert_eq!(last, Some(1.0));
        assert_eq!(Follow::default().download(), None, "no table, no size");
    }

    fn refs_of(apps: &[&str], runtimes: &[&str], used: &[&str]) -> Refs {
        let v = |l: &[&str]| l.iter().map(|r| r.to_string()).collect();
        Refs {
            apps: v(apps),
            runtimes: v(runtimes),
            used: v(used),
        }
    }

    /// The rows of a job that installs all of `refs`' runtimes.
    fn brings(refs: &Refs) -> Vec<Row> {
        let row = |r: &String| {
            let f: Vec<&str> = r.split('/').collect();
            Row {
                id: f[1].into(),
                arch: f[2].into(),
                branch: f[3].into(),
                change: Change::Install,
                remote: "flathub".into(),
                size: 0,
            }
        };
        refs.runtimes.iter().map(row).collect()
    }

    #[test]
    fn a_cancelled_job_is_done_only_when_its_app_came_or_went() {
        let before = refs_of(&["app/a/x86_64/stable"], &["runtime/p/x86_64/1"], &[]);
        let half = refs_of(
            &["app/a/x86_64/stable"],
            &["runtime/p/x86_64/1", "runtime/q.Locale/x86_64/2"],
            &[],
        );
        assert_eq!(
            settle(&before, &half, &brings(&half), true),
            Settled::Undo(vec!["runtime/q.Locale/x86_64/2".into()])
        );
        let whole = refs_of(
            &["app/a/x86_64/stable", "app/k/x86_64/stable"],
            &["runtime/p/x86_64/1", "runtime/q/x86_64/2"],
            &["runtime/q/x86_64/2"],
        );
        assert_eq!(settle(&before, &whole, &[], true), Settled::Done);
        assert_eq!(
            settle(&before, &before, &[], false),
            Settled::Undo(Vec::new())
        );
        let gone = refs_of(&[], &["runtime/p/x86_64/1"], &[]);
        assert_eq!(settle(&before, &gone, &[], false), Settled::Done);
    }

    #[test]
    fn a_cancel_undoes_only_runtimes_nothing_installed_runs_on_or_extends() {
        let before = refs_of(
            &[
                "app/org.example.Old/x86_64/stable",
                "app/org.example.Other/x86_64/stable",
            ],
            &[
                "runtime/org.freedesktop.Platform/x86_64/25.08",
                "runtime/org.gnome.Platform/x86_64/48",
            ],
            &[
                "runtime/org.freedesktop.Platform/x86_64/25.08",
                "runtime/org.gnome.Platform/x86_64/48",
            ],
        );
        let after = refs_of(
            &[
                "app/org.example.Old/x86_64/stable",
                "app/org.example.Other/x86_64/stable",
            ],
            &[
                "runtime/org.freedesktop.Platform/x86_64/25.08",
                "runtime/org.freedesktop.Platform.GL.default/x86_64/25.08",
                "runtime/org.gnome.Platform/x86_64/48",
                "runtime/org.gnome.Platform/x86_64/49",
                "runtime/org.gnome.Platform.Locale/x86_64/49",
                "runtime/org.kde.Platform/x86_64/6.10",
                "runtime/org.kde.Platform.Locale/x86_64/6.10",
                "runtime/org.example.New.Locale/x86_64/stable",
                "runtime/org.example.Another/x86_64/1",
            ],
            &[
                "runtime/org.freedesktop.Platform/x86_64/25.08",
                "runtime/org.gnome.Platform/x86_64/49",
            ],
        );
        let mut rows = brings(&after);
        rows.retain(|r| r.id != "org.example.Another");
        assert_eq!(
            settle(&before, &after, &rows, true),
            Settled::Undo(vec![
                "runtime/org.kde.Platform/x86_64/6.10".into(),
                "runtime/org.kde.Platform.Locale/x86_64/6.10".into(),
                "runtime/org.example.New.Locale/x86_64/stable".into(),
            ]),
            "the GNOME runtime an app updated alongside now runs on, its Locale and the GL \
             extension of a runtime already there stay, and so does one that another job brought"
        );
    }

    #[test]
    fn installed_refs_and_the_runtimes_apps_run_on_read_from_flatpak_list() {
        let apps = "org.example.Editor/x86_64/stable\torg.gnome.Platform/x86_64/49\n\
                    org.example.Bare/x86_64/master\t\n";
        let runtimes = "org.gnome.Platform/x86_64/49\n\
                        org.freedesktop.Platform.GL.default/x86_64/25.08\n\n";
        assert_eq!(
            parse_refs(apps, runtimes),
            refs_of(
                &[
                    "app/org.example.Editor/x86_64/stable",
                    "app/org.example.Bare/x86_64/master"
                ],
                &[
                    "runtime/org.gnome.Platform/x86_64/49",
                    "runtime/org.freedesktop.Platform.GL.default/x86_64/25.08"
                ],
                &["runtime/org.gnome.Platform/x86_64/49"],
            )
        );
    }

    /// On a clock that moves only when it sleeps. The last of `looks` repeats; `busy` ones are not
    /// idle. Returns the last look and the time it took.
    fn still(looks: &[u32], busy: &[u32]) -> (u32, Duration) {
        let t0 = Instant::now();
        let clock = std::cell::Cell::new(t0);
        let mut i = 0;
        let got = until_still(
            || {
                let v = looks[i.min(looks.len() - 1)];
                i += 1;
                v
            },
            |v| !busy.contains(v),
            || clock.get(),
            |d| clock.set(clock.get() + d),
        );
        (got, clock.get() - t0)
    }

    #[test]
    fn a_cancelled_job_is_read_once_the_installation_holds_still() {
        assert_eq!(
            still(&[1, 1, 2], &[]),
            (2, Duration::from_millis(3000)),
            "an app the helper deploys after the client is gone is waited for"
        );
        assert_eq!(still(&[1], &[]), (1, QUIET));
        assert_eq!(
            still(&[1, 1, 1, 1, 1, 1, 2], &[1]),
            (2, Duration::from_millis(5000)),
            "a deploy under way is waited out even while the refs hold still"
        );
        assert_eq!(
            still(&[1], &[1]),
            (1, SETTLE_CAP),
            "a deploy that never ends is given up on"
        );
    }

    #[test]
    fn an_adopted_revokefs_is_known_by_its_stat_and_mount() {
        let stat = "187681 (revokefs-fuse) S 4242 187681 187681 0 -1 4194624 107 0 0 0";
        assert_eq!(stat_parent(stat), Some(("revokefs-fuse", 4242)));
        assert_eq!(stat_parent("12 (a) b) R 7 12"), Some(("a) b", 7)));
        assert_eq!(stat_parent("garbage"), None);
        let cmdline = b"/usr/lib/revokefs-fuse\0-o\0uid=1000\0--socket=3\0\
                        /var/lib/flatpak/repo/tmp/flatpak-cache-GSCPY3\0\
                        /var/tmp/flatpak-cache-JDYOY3/org.kde.Platform-7LEPY3\0";
        assert_eq!(
            mount_of(cmdline),
            Some(PathBuf::from(
                "/var/tmp/flatpak-cache-JDYOY3/org.kde.Platform-7LEPY3"
            ))
        );
        assert_eq!(mount_of(b"x\0relative\0"), None);
    }

    #[test]
    fn operations_without_sizes_weigh_the_same() {
        let out = " 1.\t   \torg.example.Tool\tmaster\tu\ttest\t0 bytes\n \
             2.\t   \torg.example.Ext\tmaster\ti\ttest\t< 4.0\u{a0}MB\n\
            Installing 2/2… 40%\n";
        assert_eq!(followed(out), [("org.example.Ext".to_string(), 0.7)]);
    }

    #[test]
    fn a_lone_operation_reads_its_own_percentage() {
        assert_eq!(op_progress("Updating… ██ 12%  1.0 MB/s"), Some((1, 1, 12)));
        assert_eq!(op_progress("Installing 3/4…"), Some((3, 4, 0)));
        assert_eq!(op_progress("Updating to rebased version"), None);
        assert_eq!(op_progress("Updating appstream data"), None);
        assert_eq!(op_progress("Nothing to do."), None);
    }

    /// As Flatpak marks a change: by path, without opening an existing file (`touch -c`).
    fn mark(dir: &std::path::Path) {
        let path = dir.join(CHANGED);
        if !path.exists() {
            return std::fs::write(&path, "").unwrap();
        }
        let ok = Command::new("touch").arg("-c").arg(&path).status();
        assert!(ok.is_ok_and(|s| s.success()));
    }

    /// Runs `burst_end` on a clock moved only by its waits; `gaps` are the ms between changes.
    fn burst(settle: Duration, gaps: &[u64]) -> (Duration, Duration, usize) {
        let t0 = Instant::now();
        let clock = std::cell::Cell::new(t0);
        let mut gaps = gaps.iter().map(|&ms| Duration::from_millis(ms)).peekable();
        let end = burst_end(
            t0,
            settle,
            || clock.get(),
            |left| {
                let next = gaps.next_if(|&gap| gap <= left);
                clock.set(clock.get() + next.unwrap_or(left));
                Ok(next.is_some())
            },
        )
        .unwrap();
        (end - t0, clock.get() - t0, gaps.count())
    }

    #[test]
    fn a_burst_ends_at_its_last_change_once_settle_passes_without_another() {
        let settle = Duration::from_millis(200);
        let ms = Duration::from_millis;
        assert_eq!(burst(settle, &[60, 60]), (ms(120), ms(320), 0));
        assert_eq!(burst(settle, &[200]), (ms(200), ms(400), 0));
        assert_eq!(
            burst(settle, &[60, 201, 10]),
            (ms(60), ms(260), 2),
            "a change after settle is the next burst's"
        );
    }

    #[test]
    fn marks_waiting_are_one_change_and_an_installation_made_later_is_watched() {
        let root =
            std::env::temp_dir().join(format!("reprise-flatpak-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (system, user) = (root.join("system"), root.join("user"));
        std::fs::create_dir_all(&system).unwrap();
        mark(&system);
        let mut w = Watch::new(vec![system.clone(), user.clone()]).unwrap();

        std::fs::write(system.join("other"), "").unwrap();
        assert!(!w.read().unwrap(), "only .changed tells of a change");

        for _ in 0..3 {
            mark(&system);
        }
        w.next(Duration::from_millis(50)).unwrap();
        assert!(
            !w.wait(Some(Duration::ZERO)).unwrap(),
            "one call took every mark"
        );

        std::fs::create_dir(&user).unwrap();
        assert!(w.read().unwrap(), "a new installation is a change");
        mark(&user);
        assert!(w.read().unwrap(), "and is watched from then on");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_sources_read_as_names_and_addresses() {
        let out = "flathub\thttps://dl.flathub.org/repo/\nfoot-origin\thttps://a.example/r\n\
                   app-origin\n";
        let want = [
            ("flathub", "https://dl.flathub.org/repo/"),
            ("foot-origin", "https://a.example/r"),
            ("app-origin", ""),
        ];
        assert_eq!(
            parse_sources(out),
            want.map(|(n, u)| (n.to_string(), u.to_string()))
        );
    }

    #[test]
    fn a_failure_says_its_last_line_or_each_ref_that_failed() {
        assert_eq!(
            complaint("Looking for updates…\nerror: Unable to load summary from remote flathub\n"),
            "Unable to load summary from remote flathub."
        );
        assert_eq!(complaint(""), "Flatpak failed.");
        let two = "Error: a.b.C needs a later flatpak version\nWarning: a.b.D not installed\n\
                   Error: Server returned status 404\nError: Server returned status 404\n\
                   error: There were one or more errors\n";
        assert_eq!(
            reasons(two),
            [
                "A.b.C needs a later flatpak version.",
                "Server returned status 404."
            ]
        );
        assert_eq!(reasons("error: No network\n"), ["No network."]);
        assert!(complaint(&"x".repeat(9000)).len() <= REASON_MOST + 1);
    }

    #[test]
    fn info_tells_nothing_when_flatpak_dies_and_its_complaint_when_it_fails() {
        let out = |status: i32, stderr: &str| {
            told(&Output {
                status: std::process::ExitStatus::from_raw(status),
                stdout: Vec::new(),
                stderr: stderr.into(),
            })
        };
        let assertion = "Flatpak:ERROR:info.c:1: assertion failed: (sdk != NULL)\n";
        assert_eq!(out(libc::SIGABRT, assertion), Ok(None));
        assert_eq!(
            out(1 << 8, "error: org.a.App is not installed\n"),
            Err("Org.a.App is not installed.".into())
        );
    }

    #[test]
    fn the_installed_apps_read_with_their_refs_and_sizes() {
        let out = "org.example.Editor/x86_64/stable\tEditor\t2.0\u{a0}MB\n\
                   org.example.Bare/x86_64/beta\t\t\nnot an app\tx\t1 MB\n";
        let got = parse_apps(out);
        let seen: Vec<_> = got
            .iter()
            .map(|a| (&*a.id, &*a.name, &*a.reference))
            .collect();
        assert_eq!(
            seen,
            [
                (
                    "org.example.Editor",
                    "Editor",
                    "org.example.Editor/x86_64/stable"
                ),
                (
                    "org.example.Bare",
                    "org.example.Bare",
                    "org.example.Bare/x86_64/beta"
                ),
            ]
        );
        assert!(got[0].size.is_some() && got[1].size.is_none());
    }

    #[test]
    fn info_reads_the_version_origin_and_size() {
        let out = "Space Cadet Pinball - Game engine for Space Cadet Pinball\n\n\
            \x20         ID: com.github.k4zmu2a.spacecadetpinball\n\
            \x20        Ref: app/com.github.k4zmu2a.spacecadetpinball/x86_64/stable\n\
            \x20    Version: 2.1.0\n\
            \x20     Origin: flathub\n\
            Installed Size: 34.2 MB\n\
            \x20    Subject: Merge pull request #42 (8734c8ac3a5a)\n";
        assert_eq!(
            parse_info(out),
            Info {
                reference: "app/com.github.k4zmu2a.spacecadetpinball/x86_64/stable".into(),
                version: "2.1.0".into(),
                origin: "flathub".into(),
                size: "34.2 MB".into(),
            }
        );
    }
}
