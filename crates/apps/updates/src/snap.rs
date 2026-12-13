//! The snap side: refreshes snapd has waiting, read from and run through its REST API on
//! `/run/snapd.socket`. snapd asks polkit for the refresh itself.
//!
//! Each request is one HTTP/1.0 exchange (the reply runs to the connection's end, never
//! chunked) with a timeout on every read and write. A refresh is an async change, followed by
//! polling `/v2/changes/ID` until snapd calls it ready.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::ops::ControlFlow;
use std::os::unix::net::UnixStream;
use std::path::Path;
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
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    send(method, path, body, timeout).map_err(unreachable)
}

fn send(
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    timeout: Duration,
) -> std::io::Result<Vec<u8>> {
    let mut s = UnixStream::connect(SOCKET)?;
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(timeout))?;
    exchange(&mut s, method, path, body)
}

fn unreachable(e: std::io::Error) -> String {
    tr!("snap-unreachable", why = e.to_string())
}

/// Why the refresh request got no reply: past [`ASK_TIMEOUT`] snapd still waits on its
/// password prompt, which is no fault of the connection.
fn unanswered(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
            tr!("snap-prompt-unanswered")
        }
        _ => unreachable(e),
    }
}

/// Write the request on `s` and read the whole reply, returning its body. An `X-Allow-Interaction`
/// POST lets snapd's polkit check prompt for a password.
fn exchange(
    s: &mut (impl Read + Write),
    method: &str,
    path: &str,
    body: Option<&[u8]>,
) -> std::io::Result<Vec<u8>> {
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
    s.flush()?;
    let mut raw = Vec::new();
    s.take(MAX_REPLY as u64 + 1).read_to_end(&mut raw)?;
    if raw.len() > MAX_REPLY {
        return Err(std::io::Error::other("the reply is too long"));
    }
    let end = (raw.windows(4).position(|w| w == b"\r\n\r\n"))
        .ok_or_else(|| std::io::Error::other("the reply has no header end"))?;
    Ok(raw.split_off(end + 4))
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
        let installed = request("GET", "/v2/snaps", None, TIMEOUT).map_err(Error::Failed)?;
        let installed = parse_installed(&installed)?;
        let found =
            request("GET", "/v2/find?select=refresh", None, FIND_TIMEOUT).map_err(Error::Failed)?;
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
pub fn install(snaps: &[Update], progress: crate::packagekit::Progress<'_>) -> Result<(), Error> {
    let names: Vec<&str> = snaps.iter().map(|u| u.id.as_str()).collect();
    let body = serde_json::json!({ "action": "refresh", "snaps": names }).to_string();
    let reply = send("POST", "/v2/snaps", Some(body.as_bytes()), ASK_TIMEOUT)
        .map_err(|e| Error::Failed(unanswered(e)))?;
    let Some(id) = parse_started(&reply)? else {
        return Ok(());
    };
    let path = format!("/v2/changes/{id}");
    let mut follow = Follow::new(Instant::now());
    loop {
        let reply = request("GET", &path, None, TIMEOUT);
        match follow.next(reply, Instant::now()) {
            ControlFlow::Break(end) => return end,
            ControlFlow::Continue(Some(change)) => {
                let line = (change.doing())
                    .and_then(|label| snaps.iter().find(|u| u.id == label))
                    .map(|u| tr!("install-updating", name = u.name.as_str()));
                progress(change.fraction(), line);
            }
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
