//! The Services page's rows, read on a thread of their own ([`spawn`]). A job ([`run`]) and a log
//! read ([`read_log`]) each get a thread, since a system job may wait minutes on a password prompt.

use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use reprisebus::services::{Failed, Loaded, Manager, Reread, UnitFile, Verb, is_service_name};
use reprisekit::tr;

pub const LOG_LINES: u32 = 200;
const LOG_BYTES: u64 = 1 << 20;
const LOG_DEADLINE: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Running,
    /// Active with nothing left running: a one-shot service that did its work.
    Finished,
    Starting,
    Stopping,
    Stopped,
    Failed,
}

impl Status {
    pub const ALL: [Status; 6] = [
        Status::Running,
        Status::Finished,
        Status::Starting,
        Status::Stopping,
        Status::Stopped,
        Status::Failed,
    ];

    pub fn of(active: &str, sub: &str) -> Status {
        match active {
            "active" | "reloading" | "refreshing" if sub == "exited" => Status::Finished,
            "active" | "reloading" | "refreshing" => Status::Running,
            "activating" => Status::Starting,
            "deactivating" => Status::Stopping,
            "failed" => Status::Failed,
            _ => Status::Stopped,
        }
    }

    pub fn text(self) -> String {
        match self {
            Status::Running => tr!("svc-running"),
            Status::Finished => tr!("svc-finished"),
            Status::Starting => tr!("svc-starting"),
            Status::Stopping => tr!("svc-stopping"),
            Status::Stopped => tr!("svc-stopped"),
            Status::Failed => tr!("svc-failed"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Startup {
    /// Enabled: a user service starts at login, a system one at boot.
    Automatic,
    /// Disabled: it has an install section and starts only when asked.
    Manual,
    /// Masked: it cannot start.
    Disabled,
    /// No install section, or generated or transient: it starts when another unit or a socket asks.
    OnDemand,
}

impl Startup {
    pub const ALL: [Startup; 4] =
        [Startup::Automatic, Startup::Manual, Startup::Disabled, Startup::OnDemand];

    pub fn of(state: &str) -> Startup {
        match state {
            "enabled" => Startup::Automatic,
            "disabled" => Startup::Manual,
            "masked" | "masked-runtime" => Startup::Disabled,
            _ => Startup::OnDemand,
        }
    }

    pub fn text(self) -> String {
        match self {
            Startup::Automatic => tr!("startup-automatic"),
            Startup::Manual => tr!("startup-manual"),
            Startup::Disabled => tr!("startup-disabled"),
            Startup::OnDemand => tr!("startup-on-demand"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    pub name: String,
    pub description: String,
    pub manager: Manager,
    pub status: Status,
    pub startup: Startup,
}

impl Service {
    pub fn key(&self) -> (Manager, &str) {
        (self.manager, &self.name)
    }

    pub fn takes(&self, verb: Verb) -> bool {
        use Status::*;
        let installs = self.manager == Manager::User;
        match verb {
            Verb::Start => {
                matches!(self.status, Stopped | Failed) && self.startup != Startup::Disabled
            }
            Verb::Stop => matches!(self.status, Running | Finished | Starting),
            Verb::Restart => matches!(self.status, Running | Finished),
            Verb::Enable => installs && self.startup == Startup::Manual,
            Verb::Disable => installs && self.startup == Startup::Automatic,
        }
    }

    pub fn shown_name(&self) -> String {
        shown_name(&self.name)
    }

    pub fn group(&self) -> String {
        group(self.manager)
    }
}

pub fn group(manager: Manager) -> String {
    match manager {
        Manager::User => tr!("group-user"),
        Manager::System => tr!("group-system"),
    }
}

/// Unescaped and without `.service`.
pub fn shown_name(name: &str) -> String {
    reprisebus::services::unescape(name.strip_suffix(".service").unwrap_or(name))
}

/// `text` is looked for in the shown name and the description, case aside.
pub fn shows(s: &Service, text: &str, failed_only: bool) -> bool {
    if failed_only && s.status != Status::Failed {
        return false;
    }
    let text = text.trim().to_lowercase();
    text.is_empty()
        || s.shown_name().to_lowercase().contains(&text)
        || s.description.to_lowercase().contains(&text)
}

/// Units of systemd's XDG autostart generator (`app-<id>@autostart.service`): Reprise starts
/// autostart entries itself, so these would always read stopped.
fn from_autostart(name: &str) -> bool {
    name.starts_with("app-") && name.ends_with("@autostart.service")
}

/// The loaded services and, as stopped, each file not loaded, which `describe` reads. Templates,
/// aliases, units whose file is missing and the autostart generator's units are left out.
/// `instance` gives the state of a service made from a template, which has no file of its own.
pub fn rows(
    m: Manager,
    loaded: &[Loaded],
    files: &[UnitFile],
    mut instance: impl FnMut(&str) -> String,
    mut describe: impl FnMut(&str) -> String,
) -> Vec<Service> {
    let file_name = |f: &UnitFile| Path::new(&f.path).file_name()?.to_str().map(String::from);
    let states: HashMap<String, &str> =
        (files.iter()).filter_map(|f| Some((file_name(f)?, f.state.as_str()))).collect();
    let mut seen = HashSet::new();
    let mut out: Vec<Service> = (loaded.iter())
        .filter(|u| matches!(u.load.as_str(), "loaded" | "masked") && is_service_name(&u.name))
        .filter(|u| !from_autostart(&u.name))
        .filter(|u| seen.insert(u.name.clone()))
        .map(|u| Service {
            name: u.name.clone(),
            description: u.description.clone(),
            manager: m,
            status: Status::of(&u.active, &u.sub),
            startup: match states.get(&u.name) {
                Some(state) => Startup::of(state),
                None if u.name.contains('@') => Startup::of(&instance(&u.name)),
                None => Startup::OnDemand,
            },
        })
        .collect();
    for f in files.iter().filter(|f| f.state != "alias") {
        let Some(name) = file_name(f) else { continue };
        if name.ends_with("@.service")
            || !is_service_name(&name)
            || from_autostart(&name)
            || !seen.insert(name.clone())
        {
            continue;
        }
        out.push(Service {
            description: describe(&f.path),
            name,
            manager: m,
            status: Status::Stopped,
            startup: Startup::of(&f.state),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The last one set in `[Unit]`.
pub fn description(unit_file: &str) -> Option<String> {
    let mut section = "";
    let mut found = None;
    for line in unit_file.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
        } else if section == "[Unit]"
            && let Some(v) = (line.strip_prefix("Description"))
                .and_then(|rest| rest.trim_start().strip_prefix('='))
        {
            found = Some(v.trim().to_string());
        }
    }
    found.filter(|d| !d.is_empty())
}

/// Empty for a masked unit's link to `/dev/null` and anything but a plain file.
fn describe_file(path: &str) -> String {
    let read = || {
        let file = reprisefs::ops::open_regular(path.as_ref()).ok()?;
        let mut text = String::new();
        file.take(64 * 1024).read_to_string(&mut text).ok()?;
        description(&text)
    };
    read().unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub manager: Manager,
    pub name: String,
    pub verb: Verb,
}

pub enum Msg {
    /// `system`: the system manager's rows are in; `manage_system`: polkit may let the user manage
    /// them.
    Listed {
        rows: Vec<Service>,
        system: bool,
        manage_system: bool,
    },
    /// A read failed and no earlier one gave rows.
    Unread,
    Done(Job, Result<(), Failed>),
    Log {
        manager: Manager,
        name: String,
        /// An error is journalctl's own words, or empty.
        read: Result<String, String>,
    },
    /// The user manager signalled a change to its services ([`follow`]).
    Reread(Reread),
}

/// The event loop's channel, which a send wakes.
#[derive(Clone)]
pub struct Post {
    pub tx: Sender<Msg>,
    pub wake: repriseapp::Waker,
}

impl Post {
    pub fn send(&self, m: Msg) {
        if self.tx.send(m).is_ok() {
            self.wake.wake();
        }
    }
}

/// `files` reads the unit files again, else they are read once, as that walks the unit folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Read {
    pub system: bool,
    pub files: bool,
}

/// Posts what each [`Read`] changes ([`news`]); reads asked while one runs are taken together.
pub fn spawn(post: Post) -> Sender<Read> {
    let (tx, rx) = channel::<Read>();
    std::thread::spawn(move || reader(&rx, &post));
    tx
}

fn reader(rx: &Receiver<Read>, post: &Post) {
    let mut files: HashMap<Manager, Vec<UnitFile>> = HashMap::new();
    let mut described: HashMap<String, String> = HashMap::new();
    let mut instances: HashMap<(Manager, String), String> = HashMap::new();
    let mut kept = HashMap::new();
    let mut manage_system = true;
    while let Ok(first) = rx.recv() {
        let ask =
            rx.try_iter().fold(first, |a, b| Read { system: b.system, files: a.files || b.files });
        let managers = [Manager::User].into_iter().chain(ask.system.then_some(Manager::System));
        if ask.files {
            described.clear();
            instances.clear();
        }
        let mut got = Vec::new();
        for m in managers {
            let mut describe = |p: &str| {
                (described.entry(p.to_string())).or_insert_with(|| describe_file(p)).clone()
            };
            got.push((m, read(m, ask.files, &mut files, &mut instances, &mut describe)));
        }
        if ask.system && ask.files {
            manage_system = reprisebus::sessions::may(reprisebus::services::MANAGE_UNITS);
        }
        if let Some(m) = news(&mut kept, got, ask, manage_system) {
            post.send(m);
        }
    }
}

/// What to post after `got`: None when it changes nothing, unless `ask` read the files, as for a
/// page just opened. A manager that could not be read keeps its last rows, `kept`.
fn news(
    kept: &mut HashMap<Manager, Vec<Service>>,
    got: Vec<(Manager, Result<Vec<Service>, String>)>,
    ask: Read,
    manage_system: bool,
) -> Option<Msg> {
    let (mut changed, mut failed) = (ask.files, false);
    let mut rows = Vec::new();
    for (m, read) in got {
        match read {
            Ok(r) if kept.get(&m) == Some(&r) => {}
            Ok(r) => {
                kept.insert(m, r);
                changed = true;
            }
            Err(e) => {
                log::info!("{m:?} services: {e}");
                failed = true;
            }
        }
        rows.extend(kept.get(&m).into_iter().flatten().cloned());
    }
    changed.then(|| match failed && rows.is_empty() {
        true => Msg::Unread,
        false => Msg::Listed { rows, system: ask.system, manage_system },
    })
}

fn read(
    m: Manager,
    fresh: bool,
    files: &mut HashMap<Manager, Vec<UnitFile>>,
    instances: &mut HashMap<(Manager, String), String>,
    describe: &mut impl FnMut(&str) -> String,
) -> Result<Vec<Service>, String> {
    use reprisebus::services as bus;
    let conn = bus::connection(m).map_err(|e| e.to_string())?;
    let loaded = reprisebus::wait(bus::loaded(&conn)).map_err(|e| e.to_string())?;
    if fresh || !files.contains_key(&m) {
        let read = reprisebus::wait(bus::files(&conn)).map_err(|e| e.to_string())?;
        files.insert(m, read);
    }
    let instance = |name: &str| {
        let ask = || reprisebus::wait(bus::file_state(&conn, name)).unwrap_or_default();
        instances.entry((m, name.to_string())).or_insert_with(ask).clone()
    };
    Ok(rows(m, &loaded, &files[&m], instance, describe))
}

/// Posts a [`Msg::Reread`] for each change to the user manager's services.
pub fn follow(post: Post) {
    std::thread::spawn(move || {
        reprisebus::services::follow_rereads(|r| post.send(Msg::Reread(r)));
    });
}

pub fn run(job: Job, post: Post) {
    std::thread::spawn(move || {
        let r = reprisebus::services::carry_out(job.manager, &job.name, job.verb);
        post.send(Msg::Done(job, r));
    });
}

pub fn read_log(manager: Manager, name: String, post: Post) {
    std::thread::spawn(move || {
        let read = journal(manager, &name);
        post.send(Msg::Log { manager, name, read });
    });
}

/// The last [`LOG_LINES`] entries as [`reprisefs::journal::lines`] reads them.
pub fn journal_args(m: Manager, name: &str) -> Vec<String> {
    let unit = match m {
        Manager::User => format!("--user-unit={name}"),
        Manager::System => format!("--unit={name}"),
    };
    let args = [unit, format!("--lines={LOG_LINES}")].into_iter();
    (args.chain(["--no-pager", "--quiet"].map(String::from)))
        .chain(reprisefs::journal::JSON_ARGS.map(String::from))
        .collect()
}

/// As JSON lines, from the journals this user may read.
fn journal(m: Manager, name: &str) -> Result<String, String> {
    if !is_service_name(name) {
        log::warn!("no journal for a name that is no service's");
        return Err(String::new());
    }
    let mut cmd = Command::new("journalctl");
    cmd.args(journal_args(m, name));
    let out = capped(cmd, LOG_BYTES, LOG_DEADLINE)?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// The last `cap` bytes of `cmd`'s stdout, from the start of a line.
fn capped(mut cmd: Command, cap: u64, deadline: Duration) -> Result<Vec<u8>, String> {
    let failed = |e: std::io::Error| {
        log::warn!("journalctl: {e}");
        reprisekit::ioerr::why(&e)
    };
    let mut child = (cmd.stdin(Stdio::null()))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let out = child.stdout.take();
    let out = std::thread::spawn(move || out.map_or_else(Vec::new, |p| tail(p, cap as usize)));
    let err = child.stderr.take();
    let err = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(p) = err {
            let _ = p.take(16 * 1024).read_to_end(&mut buf);
        }
        buf
    });
    let end = Instant::now() + deadline;
    let status = loop {
        let late = match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            Ok(None) => std::io::ErrorKind::TimedOut.into(),
            Err(e) => e,
        };
        let _ = child.kill();
        let _ = child.wait();
        break Err(late);
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    let status = status.map_err(failed)?;
    if status.success() {
        return Ok(out);
    }
    let err = String::from_utf8_lossy(&err).trim().to_string();
    log::warn!("journalctl: {status}: {err}");
    Err(err)
}

/// Reads all of `pipe` and keeps its last `cap` bytes, from the first line that starts in them.
fn tail(mut pipe: impl std::io::Read, cap: usize) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    let mut cut = false;
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
        // One byte before the window stays, to tell whether a line starts right at it.
        if buf.len() > 2 * cap + 1 {
            buf.drain(..buf.len() - cap - 1);
            cut = true;
        }
    }
    if buf.len() > cap {
        buf.drain(..buf.len() - cap - 1);
        cut = true;
    }
    if cut {
        let line = buf.iter().position(|&b| b == b'\n').map_or(buf.len(), |i| i + 1);
        buf.drain(..line);
    }
    buf
}

#[cfg(test)]
mod tests;
