//! The snap side: refreshes snapd has waiting, read from and run through its REST API on
//! `/run/snapd.socket`, and the removal of a snap. snapd asks polkit for either itself.
//!
//! Each request is one HTTP/1.0 exchange (the reply runs to the connection's end, never
//! chunked) with a timeout on every read and write. A refresh is an async change, followed by
//! polling `/v2/changes/ID` until snapd calls it ready.

use std::collections::{BTreeSet, HashMap};
use std::io::{Read, Write};
use std::ops::ControlFlow;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use reprisekit::tr;
use serde::Deserialize;

use crate::model::{Kind, Origin, Update};

const SOCKET: &str = "/run/snapd.socket";
/// The refresh list asks the store, which may be slow to answer.
const FIND_TIMEOUT: Duration = Duration::from_secs(60);
const TIMEOUT: Duration = Duration::from_secs(10);
/// The refresh request waits on snapd's polkit prompt, so on the person typing the password.
const ASK_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// How much longer a prompt left open past [`ASK_TIMEOUT`] keeps its request.
const LATE_ASK: Duration = Duration::from_secs(60 * 60);
const POLL_EVERY: Duration = Duration::from_millis(500);
/// A change whose state stays the same this long is given up on.
const STALL: Duration = Duration::from_secs(10 * 60);
/// How long snapd may stay unreachable while a change runs: refreshing snapd restarts it.
const UNREACHABLE: Duration = Duration::from_secs(5 * 60);
/// The longest reply read; a refresh list with every snap's store details is well under 1 MB.
const MAX_REPLY: usize = 16 << 20;

pub fn present() -> bool {
    Path::new(SOCKET).exists()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The polkit prompt was dismissed: nothing to tell.
    Dismissed,
    Failed(String),
}

/// One request to snapd: its reply's body, or why there is none.
fn request(
    socket: &Path,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    send(socket, method, path, body, timeout).map_err(unreachable)
}

fn send(
    socket: &Path,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    timeout: Duration,
) -> std::io::Result<Vec<u8>> {
    let mut s = connect(socket, timeout)?;
    exchange(&mut s, method, path, body)
}

fn connect(socket: &Path, timeout: Duration) -> std::io::Result<UnixStream> {
    let s = UnixStream::connect(socket)?;
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(timeout))?;
    Ok(s)
}

fn unreachable(e: std::io::Error) -> String {
    tr!("snap-unreachable", why = e.to_string())
}

fn timed_out(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

/// Write the request on `s` and read the whole reply, returning its body.
fn exchange(
    s: &mut (impl Read + Write),
    method: &str,
    path: &str,
    body: Option<&[u8]>,
) -> std::io::Result<Vec<u8>> {
    ask(s, method, path, body)?;
    reply(s, &mut Vec::new())
}

/// Write the request on `s`. An `X-Allow-Interaction` POST lets snapd's polkit check prompt for
/// a password.
fn ask(s: &mut impl Write, method: &str, path: &str, body: Option<&[u8]>) -> std::io::Result<()> {
    let mut head = format!("{method} {path} HTTP/1.0\r\nHost: localhost\r\n");
    if let Some(b) = body {
        head.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\nX-Allow-Interaction: true\r\n",
            b.len()
        ));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes())?;
    if let Some(b) = body {
        s.write_all(b)?;
    }
    s.flush()
}

/// Read the rest of the reply into `raw` and return its body. A read that times out leaves what
/// came so far in `raw`, so a later call carries on from there.
fn reply(s: &mut impl Read, raw: &mut Vec<u8>) -> std::io::Result<Vec<u8>> {
    let left = (MAX_REPLY + 1).saturating_sub(raw.len());
    s.take(left as u64).read_to_end(raw)?;
    if raw.len() > MAX_REPLY {
        return Err(std::io::Error::other("the reply is too long"));
    }
    let end = (raw.windows(4).position(|w| w == b"\r\n\r\n"))
        .ok_or_else(|| std::io::Error::other("the reply has no header end"))?;
    Ok(raw[end + 4..].to_vec())
}

/// snapd's reply envelope: `sync` with a result, `async` with a change id, or `error`.
#[derive(Deserialize)]
struct Envelope {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    result: serde_json::Value,
    #[serde(default)]
    change: Option<String>,
}

#[derive(Deserialize, Default)]
struct Problem {
    #[serde(default)]
    message: String,
    #[serde(default)]
    kind: String,
}

/// The result of a `sync` or `async` reply, or snapd's error.
fn envelope(body: &[u8]) -> Result<Envelope, Error> {
    let e: Envelope = serde_json::from_slice(body).map_err(|e| {
        log::info!("unreadable snapd reply: {e}");
        Error::Failed(tr!("snap-unreadable"))
    })?;
    if e.kind != "error" {
        return Ok(e);
    }
    let p = Problem::deserialize(&e.result).unwrap_or_default();
    Err(match p.kind.as_str() {
        "auth-cancelled" => Error::Dismissed,
        _ if p.message.is_empty() => Error::Failed(tr!("snap-failed")),
        _ => Error::Failed(sentence(&p.message)),
    })
}

/// Whether `body` is snapd's error of kind `kind`.
fn is_error(body: &[u8], kind: &str) -> bool {
    serde_json::from_slice::<Envelope>(body).is_ok_and(|e| {
        e.kind == "error" && e.result.get("kind").and_then(|k| k.as_str()) == Some(kind)
    })
}

/// snapd's message as a sentence: its first letter capital, a full stop at the end.
fn sentence(text: &str) -> String {
    let mut s = text.trim().to_string();
    if let Some(first) = s.get(..1) {
        s.replace_range(..1, &first.to_uppercase());
    }
    if !s.is_empty() && !s.ends_with('.') {
        s.push('.');
    }
    s
}

fn result<T: for<'de> Deserialize<'de>>(e: Envelope) -> Result<T, Error> {
    T::deserialize(e.result).map_err(|e| {
        log::info!("unreadable snapd result: {e}");
        Error::Failed(tr!("snap-unreadable"))
    })
}

#[derive(Deserialize)]
struct Installed {
    name: String,
    #[serde(default)]
    version: String,
}

#[derive(Deserialize)]
struct Found {
    name: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    version: String,
    #[serde(default, rename = "download-size")]
    download_size: u64,
    #[serde(default)]
    publisher: Publisher,
}

#[derive(Deserialize, Default)]
struct Publisher {
    #[serde(default, rename = "display-name")]
    display_name: String,
    #[serde(default)]
    username: String,
}

/// The installed snaps' versions by name, from `GET /v2/snaps`.
fn parse_installed(body: &[u8]) -> Result<HashMap<String, String>, Error> {
    let snaps: Vec<Installed> = result(envelope(body)?)?;
    Ok(snaps.into_iter().map(|s| (s.name, s.version)).collect())
}

/// The refreshes in `GET /v2/find?select=refresh`, with the versions in `installed`. snapd
/// answers a search that found nothing with `snap-not-found`, which is no refresh.
fn parse_refreshes(body: &[u8], installed: &HashMap<String, String>) -> Result<Vec<Update>, Error> {
    if is_error(body, "snap-not-found") {
        return Ok(Vec::new());
    }
    let found: Vec<Found> = result(envelope(body)?)?;
    Ok(found
        .into_iter()
        .map(|f| {
            let publisher = match f.publisher.display_name.as_str() {
                "" => f.publisher.username,
                d => d.to_string(),
            };
            let size = reprisefs::props::short_size(f.download_size);
            let summary = match (publisher.as_str(), f.download_size) {
                ("", 0) => String::new(),
                ("", _) => tr!("snap-size", size = size),
                (p, 0) => tr!("update-from", origin = p),
                (p, _) => tr!("update-from-size", origin = p, size = size),
            };
            Update {
                current: installed.get(&f.name).cloned().unwrap_or_default(),
                name: if f.title.is_empty() {
                    f.name.clone()
                } else {
                    f.title
                },
                id: f.name,
                version: f.version,
                summary,
                kind: Kind::Normal,
                origin: Origin::Snap,
            }
        })
        .collect())
}

/// The refreshes snapd has waiting. It asks the store for them.
pub fn updates() -> Result<Vec<Update>, String> {
    let read = || -> Result<Vec<Update>, Error> {
        let socket = Path::new(SOCKET);
        let installed =
            request(socket, "GET", "/v2/snaps", None, TIMEOUT).map_err(Error::Failed)?;
        let installed = parse_installed(&installed)?;
        let found = request(socket, "GET", "/v2/find?select=refresh", None, FIND_TIMEOUT)
            .map_err(Error::Failed)?;
        parse_refreshes(&found, &installed)
    };
    read().map_err(|e| match e {
        Error::Failed(why) => why,
        Error::Dismissed => tr!("snap-failed"),
    })
}

/// The id of the change an `async` reply started; a `sync` reply did all there was to do, as
/// does `snap-no-update-available` for a snap snapd refreshed on its own since the list was read.
fn parse_started(body: &[u8]) -> Result<Option<String>, Error> {
    if is_error(body, "snap-no-update-available") {
        return Ok(None);
    }
    let e = envelope(body)?;
    if e.kind != "async" {
        return Ok(None);
    }
    match e.change {
        Some(id) if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) => Ok(Some(id)),
        _ => Err(Error::Failed(tr!("snap-unreadable"))),
    }
}

#[derive(Deserialize, Debug, PartialEq)]
struct Change {
    #[serde(default)]
    status: String,
    #[serde(default)]
    ready: bool,
    #[serde(default)]
    err: String,
    #[serde(default)]
    tasks: Vec<Task>,
}

#[derive(Deserialize, Debug, PartialEq)]
struct Task {
    #[serde(default)]
    status: String,
    #[serde(default)]
    progress: Progress,
}

#[derive(Deserialize, Debug, PartialEq, Default)]
struct Progress {
    #[serde(default)]
    label: String,
    #[serde(default)]
    done: u64,
    #[serde(default)]
    total: u64,
}

impl Change {
    /// The share of its tasks done, a running one counting by its own progress.
    fn fraction(&self) -> Option<f64> {
        if self.tasks.is_empty() {
            return None;
        }
        let part = |t: &Task| match t.status.as_str() {
            "Done" | "Undone" | "Error" | "Hold" => 1.0,
            "Doing" | "Undoing" if t.progress.total > 0 => {
                (t.progress.done.min(t.progress.total) as f64) / t.progress.total as f64
            }
            _ => 0.0,
        };
        Some(self.tasks.iter().map(part).sum::<f64>() / self.tasks.len() as f64)
    }

    /// The snap a running task works on, by the label its progress carries: the snap's name,
    /// followed by ` (delta)` for a delta download.
    fn doing(&self) -> Option<&str> {
        (self.tasks.iter())
            .filter(|t| t.status == "Doing")
            .find_map(|t| t.progress.label.split_whitespace().next())
    }

    /// How a ready change ended: snapd's error is several lines, the last naming what failed.
    fn outcome(&self) -> Result<(), Error> {
        if self.status == "Done" {
            return Ok(());
        }
        let last = (self.err.lines().map(str::trim))
            .rfind(|l| !l.is_empty())
            .map(|l| l.trim_start_matches("- "));
        Err(Error::Failed(
            last.map_or_else(|| tr!("snap-failed"), sentence),
        ))
    }
}

/// Refresh the snaps in `snaps`, reporting progress and the snap being updated by its name.
///
/// snapd drops a request whose connection closes, so a password prompt still open after
/// [`ASK_TIMEOUT`] keeps its connection: a thread waits for the answer, follows the refresh it
/// starts and calls `ended` once that is over; this returns the unanswered note. Snaps of a
/// request still waiting this way are left out of a later call, which asks for the rest.
pub fn install(
    snaps: &[Update],
    progress: crate::packagekit::Progress<'_>,
    ended: impl FnOnce() + Send + 'static,
) -> Result<(), Error> {
    install_on(Path::new(SOCKET), ASK_TIMEOUT, snaps, progress, ended)
}

fn install_on(
    socket: &Path,
    ask_timeout: Duration,
    snaps: &[Update],
    progress: crate::packagekit::Progress<'_>,
    ended: impl FnOnce() + Send + 'static,
) -> Result<(), Error> {
    let snaps: Vec<&Update> = {
        let waiting = waiting();
        let open = |u: &&Update| !waiting.contains(&(socket.to_path_buf(), u.id.clone()));
        snaps.iter().filter(open).collect()
    };
    if snaps.is_empty() {
        return Err(Error::Failed(tr!("snap-prompt-unanswered")));
    }
    let names: Vec<&str> = snaps.iter().map(|u| u.id.as_str()).collect();
    let body = serde_json::json!({ "action": "refresh", "snaps": names }).to_string();
    progress(Some(0.0), Some(tr!("snap-asking")));
    let mut s = connect(socket, ask_timeout)
        .and_then(|mut s| ask(&mut s, "POST", "/v2/snaps", Some(body.as_bytes())).map(|()| s))
        .map_err(|e| Error::Failed(unreachable(e)))?;
    let mut raw = Vec::new();
    let body = match reply(&mut s, &mut raw) {
        Ok(body) => body,
        Err(e) if timed_out(&e) => {
            let open = names
                .iter()
                .map(|id| (socket.to_path_buf(), id.to_string()));
            wait_late(
                socket.to_path_buf(),
                Waiting::new(open.collect()),
                s,
                raw,
                ended,
            );
            return Err(Error::Failed(tr!("snap-prompt-unanswered")));
        }
        Err(e) => return Err(Error::Failed(unreachable(e))),
    };
    drop(s);
    let Some(id) = parse_started(&body)? else {
        return Ok(());
    };
    follow(socket, &id, &mut |change| {
        let line = (change.doing())
            .and_then(|label| snaps.iter().find(|u| u.id == label))
            .map(|u| tr!("install-updating", name = u.name.as_str()));
        progress(change.fraction(), line);
    })
}

/// An installed snap as snapd describes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub version: String,
    /// Its size on disk, in bytes.
    pub size: Option<u64>,
    pub publisher: String,
    /// It has a service, which runs in the background.
    pub runs_by_itself: bool,
}

#[derive(Deserialize)]
struct Details {
    #[serde(default)]
    version: String,
    #[serde(default, rename = "installed-size")]
    size: Option<u64>,
    #[serde(default)]
    publisher: Publisher,
    #[serde(default)]
    apps: Vec<HeldApp>,
}

fn parse_info(body: &[u8]) -> Result<Info, Error> {
    let d: Details = result(envelope(body)?)?;
    Ok(Info {
        runs_by_itself: d.apps.iter().any(|a| a.daemon.is_some()),
        version: d.version,
        size: d.size,
        publisher: match d.publisher.display_name.is_empty() {
            true => d.publisher.username,
            false => d.publisher.display_name,
        },
    })
}

/// What is installed of snap `name` ([`reprisefs::software::snap_name`]).
pub fn info(name: &str) -> Result<Info, Error> {
    let path = format!("/v2/snaps/{name}");
    let body = request(Path::new(SOCKET), "GET", &path, None, TIMEOUT).map_err(Error::Failed)?;
    parse_info(&body)
}

/// An installed snap that holds a program somebody starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    pub title: String,
    pub size: Option<u64>,
    /// The desktop files snapd wrote for it.
    pub files: Vec<PathBuf>,
}

#[derive(Deserialize)]
struct Held {
    name: String,
    #[serde(default)]
    title: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default, rename = "installed-size")]
    size: Option<u64>,
    #[serde(default)]
    apps: Vec<HeldApp>,
}

#[derive(Deserialize)]
struct HeldApp {
    #[serde(default, rename = "desktop-file")]
    file: Option<PathBuf>,
    /// Set for a service.
    #[serde(default)]
    daemon: Option<String>,
}

/// The programs in `GET /v2/snaps`: snapd, its bases and what only serves other snaps are left out.
fn parse_programs(body: &[u8]) -> Result<Vec<Program>, Error> {
    let snaps: Vec<Held> = result(envelope(body)?)?;
    Ok((snaps.into_iter())
        .filter(|s| s.kind == "app" && s.apps.iter().any(|a| a.daemon.is_none()))
        .map(|s| {
            let title = if s.title.is_empty() {
                &s.name
            } else {
                &s.title
            };
            Program {
                title: reprisefs::names::shown_line(title, 60),
                name: s.name,
                size: s.size,
                files: s.apps.into_iter().filter_map(|a| a.file).collect(),
            }
        })
        .collect())
}

pub fn programs() -> Result<Vec<Program>, Error> {
    let body = request(Path::new(SOCKET), "GET", "/v2/snaps", None, TIMEOUT);
    parse_programs(&body.map_err(Error::Failed)?)
}

/// Remove snap `name`; snapd asks for a password through polkit. An answer after this gave up
/// waiting still removes it, so it waits as long as a prompt may stand.
pub fn remove(name: &str, progress: crate::packagekit::Progress<'_>) -> Result<(), Error> {
    remove_on(Path::new(SOCKET), LATE_ASK, name, progress)
}

fn remove_on(
    socket: &Path,
    ask_timeout: Duration,
    name: &str,
    progress: crate::packagekit::Progress<'_>,
) -> Result<(), Error> {
    let path = format!("/v2/snaps/{name}");
    progress(None, Some(tr!("snap-remove-asking")));
    let ask = Some(br#"{"action":"remove"}"#.as_slice());
    let body = send(socket, "POST", &path, ask, ask_timeout).map_err(|e| {
        Error::Failed(match timed_out(&e) {
            true => tr!("snap-remove-unanswered"),
            false => unreachable(e),
        })
    })?;
    let Some(id) = parse_started(&body)? else {
        return Ok(());
    };
    follow(socket, &id, &mut |change| {
        progress(change.fraction(), Some(tr!("step-remove", name = name)));
    })
}

/// Snaps whose refresh request is still open past [`ASK_TIMEOUT`], by snapd socket. A second
/// request for them opens a second prompt, and snapd refuses whichever is answered last.
static WAITING: Mutex<BTreeSet<(PathBuf, String)>> = Mutex::new(BTreeSet::new());

fn waiting() -> std::sync::MutexGuard<'static, BTreeSet<(PathBuf, String)>> {
    WAITING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Holds its snaps in [`WAITING`] until dropped.
struct Waiting(Vec<(PathBuf, String)>);

impl Waiting {
    fn new(snaps: Vec<(PathBuf, String)>) -> Self {
        waiting().extend(snaps.iter().cloned());
        Self(snaps)
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let mut waiting = waiting();
        for snap in &self.0 {
            waiting.remove(snap);
        }
    }
}

/// Waits on `s` up to [`LATE_ASK`] for snapd's answer to a refresh whose prompt outlived
/// [`ASK_TIMEOUT`], follows the change it starts, then calls `ended`.
fn wait_late(
    socket: PathBuf,
    held: Waiting,
    mut s: UnixStream,
    mut raw: Vec<u8>,
    ended: impl FnOnce() + Send + 'static,
) {
    let late = move || {
        let started = (s.set_read_timeout(Some(LATE_ASK)))
            .and_then(|()| reply(&mut s, &mut raw))
            .map_err(|e| Error::Failed(unreachable(e)))
            .and_then(|body| parse_started(&body));
        drop(s);
        let done = match started {
            Ok(Some(id)) => follow(&socket, &id, &mut |_| {}),
            other => other.map(|_| ()),
        };
        match done {
            Ok(()) => log::info!("the snap refresh answered late is over"),
            Err(Error::Dismissed) => log::info!("the late snap password prompt was dismissed"),
            Err(Error::Failed(why)) => log::warn!("the snap refresh answered late: {why}"),
        }
        drop(held);
        ended();
    };
    let spawned = (std::thread::Builder::new())
        .name("reprise-updates-snap".into())
        .spawn(late);
    if let Err(e) = spawned {
        log::warn!("could not wait on the snap password prompt: {e}");
    }
}

/// Polls change `id` until snapd calls it ready, handing each running state to `running`.
fn follow(socket: &Path, id: &str, running: &mut dyn FnMut(&Change)) -> Result<(), Error> {
    let path = format!("/v2/changes/{id}");
    let mut follow = Follow::new(Instant::now());
    loop {
        let reply = request(socket, "GET", &path, None, TIMEOUT);
        match follow.next(reply, Instant::now()) {
            ControlFlow::Break(end) => return end,
            ControlFlow::Continue(Some(change)) => running(&change),
            ControlFlow::Continue(None) => {}
        }
        std::thread::sleep(POLL_EVERY);
    }
}

/// Follows a running change through its polled replies and decides when it is over.
struct Follow {
    last: Vec<u8>,
    moved: Instant,
    /// When the polls started failing, None while snapd answers.
    down: Option<Instant>,
}

impl Follow {
    fn new(now: Instant) -> Self {
        Self {
            last: Vec::new(),
            moved: now,
            down: None,
        }
    }

    /// One poll's reply at `now`: the change while it runs, None for a poll snapd did not
    /// answer, or how the change ended.
    fn next(
        &mut self,
        reply: Result<Vec<u8>, String>,
        now: Instant,
    ) -> ControlFlow<Result<(), Error>, Option<Change>> {
        let body = match reply {
            Ok(body) => body,
            Err(why) => {
                let down = *self.down.get_or_insert(now);
                if now.duration_since(down) > UNREACHABLE {
                    return ControlFlow::Break(Err(Error::Failed(why)));
                }
                return ControlFlow::Continue(None);
            }
        };
        self.down = None;
        let change = match envelope(&body).and_then(result::<Change>) {
            Ok(c) => c,
            Err(e) => return ControlFlow::Break(Err(e)),
        };
        if change.ready {
            return ControlFlow::Break(change.outcome());
        }
        if body != self.last {
            (self.last, self.moved) = (body, now);
        } else if now.duration_since(self.moved) > STALL {
            return ControlFlow::Break(Err(Error::Failed(tr!("snap-stalled"))));
        }
        ControlFlow::Continue(Some(change))
    }
}

#[cfg(test)]
mod tests;
