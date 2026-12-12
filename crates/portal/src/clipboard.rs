//! `org.freedesktop.impl.portal.Clipboard` v1 for RemoteDesktop sessions. A session asks with
//! RequestClipboard before Start, the Start prompt then offers "Share the clipboard" (off), and
//! only a started session granted it reaches the clipboard, through a data control device of its
//! own on the input link, until it closes. The session neither reads nor sets the clipboard while
//! the desktop is locked; a copy marked for a password manager shows it no types; its own copies
//! offer no file lists and none of Reprise's marks. Every transfer passes through the portal on a
//! thread of its own, at most [`MAX_PASTE_BYTES`] within [`PASTE_TIMEOUT`].

use crate::inputlink::{ClipEvent, ClipboardHandle, Link};
use crate::{SessionData, Sessions};
use reprisefs::pipe::{MAX_PASTE_BYTES, PASTE_TIMEOUT, WRITE_TIMEOUT, read_bounded, write_bounded};
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;
use zbus::object_server::SignalEmitter;
use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant, Variant};

/// A password manager's mark on a copy.
const SECRET_HINT: &str = "x-kde-passwordManagerHint";
/// The types a session's copy offers at most, and the longest type taken.
const MAX_MIMES: usize = 64;
const MAX_MIME_LEN: usize = 255;
/// Pastes a session has waiting, and copies running; a paste past it ends empty, a read or write
/// fails.
pub(crate) const MAX_TRANSFERS: usize = 16;

/// How far a RemoteDesktop session has come to the clipboard.
#[derive(Default)]
pub(crate) enum Access {
    #[default]
    Off,
    /// RequestClipboard came before Start.
    Asked,
    Granted(Box<Granted>),
}

/// A started session's clipboard, granted at Start.
pub(crate) struct Granted {
    handle: ClipboardHandle,
    _relay: zruntime::Task<(), zruntime::Shared>,
    /// The types of the clipboard's copy the session may read; none while the copy is its own.
    readable: Vec<String>,
    transfers: Transfers,
}

/// Pastes of the session's copy, by the serial SelectionTransfer gave them.
#[derive(Default)]
struct Transfers {
    next: u32,
    waiting: HashMap<u32, (Instant, Waiting)>,
    /// Copies running on their own threads, reads included.
    running: Arc<AtomicUsize>,
}

enum Waiting {
    /// The pasting program reads `sink`; SelectionWrite has not come.
    Asked(OwnedFd),
    /// SelectionWrite came; its copy waits for SelectionWriteDone.
    Writing(mpsc::Sender<bool>),
}

impl Transfers {
    /// A serial for a paste into `sink`, None when [`MAX_TRANSFERS`] wait already. Pastes
    /// unanswered past [`PASTE_TIMEOUT`] end first.
    fn ask(&mut self, sink: OwnedFd, now: Instant) -> Option<u32> {
        self.waiting
            .retain(|_, (at, _)| now.duration_since(*at) < PASTE_TIMEOUT);
        if self.waiting.len() >= MAX_TRANSFERS {
            return None;
        }
        self.next = self.next.wrapping_add(1);
        self.waiting.insert(self.next, (now, Waiting::Asked(sink)));
        Some(self.next)
    }

    /// Take a running place, None when [`MAX_TRANSFERS`] run already.
    fn run(&self) -> Option<Running> {
        let n = self.running.fetch_add(1, Ordering::AcqRel);
        let place = Running(self.running.clone());
        (n < MAX_TRANSFERS).then_some(place)
    }
}

/// One copy's place among a session's running ones, given back as it drops.
struct Running(Arc<AtomicUsize>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The clipboard for session `key` of `owner` (the frontend's unique name): a clipboard object on
/// `link` and the task passing its events on as signals. None when the compositor has none.
pub(crate) fn grant(
    conn: &zbus::Connection,
    sessions: &Sessions,
    key: &str,
    owner: String,
    link: &Link,
) -> Option<Access> {
    let handle = link.create_clipboard()?;
    let path = OwnedObjectPath::try_from(key).ok()?;
    let events = handle.events();
    let relay = relay(conn.clone(), sessions.clone(), path, owner, events);
    Some(Access::Granted(Box::new(Granted {
        handle,
        _relay: zruntime::spawn(relay),
        readable: Vec::new(),
        transfers: Transfers::default(),
    })))
}

/// The clipboard of `key`, a started session granted it.
fn granted<'a>(
    sessions: &'a mut HashMap<String, SessionData>,
    key: &str,
) -> zbus::fdo::Result<&'a mut Granted> {
    match sessions.get_mut(key).and_then(SessionData::remote_mut) {
        Some(s) => match (s.started(), &mut s.clipboard) {
            (true, Access::Granted(g)) => Ok(g),
            _ => Err(zbus::fdo::Error::AccessDenied(
                "the session was not granted the clipboard".into(),
            )),
        },
        None => Err(zbus::fdo::Error::Failed("no such session".into())),
    }
}

/// What the session is shown of a copy offering `mimes`: no types for a password manager's copy,
/// and none of Reprise's own marks.
pub(crate) fn shown(mimes: &[String]) -> Vec<String> {
    if mimes.iter().any(|m| m == SECRET_HINT) {
        return Vec::new();
    }
    let shown = mimes.iter().filter(|m| !reprise_mark(m));
    shown.take(MAX_MIMES).cloned().collect()
}

/// File lists other file managers read beside [`reprisefs::dropdata::FILE_TYPES`].
const OTHER_FILE_TYPES: [&str; 2] = ["application/x-kde4-urilist", "x-special/mate-copied-files"];

/// The types a session's copy offers of `asked`: well formed, and no file list, cut marker or
/// Reprise mark, which the desktop would take as a host program's files.
fn offerable(asked: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in asked {
        let well_formed = !m.is_empty()
            && m.len() <= MAX_MIME_LEN
            && m.bytes().all(|b| b.is_ascii_graphic() || b == b' ');
        let taken = well_formed
            && !reprisefs::dropdata::is_file_type(&m)
            && !OTHER_FILE_TYPES.contains(&m.as_str())
            && !reprise_mark(&m)
            && !out.contains(&m);
        if taken && out.len() < MAX_MIMES {
            out.push(m);
        }
    }
    out
}

pub(crate) fn reprise_mark(mime: &str) -> bool {
    mime.starts_with("application/x-reprise-")
}

/// Pass what comes from `from` to `to` once `go` agrees: at most [`MAX_PASTE_BYTES`], read within
/// [`PASTE_TIMEOUT`] and written within [`WRITE_TIMEOUT`]. A copy that fails to read or `go`
/// refuses closes `to` unwritten, so its reader gets nothing.
fn pass(from: OwnedFd, to: OwnedFd, go: impl FnOnce() -> bool) {
    let passed = read_bounded(&from, MAX_PASTE_BYTES, PASTE_TIMEOUT).and_then(|bytes| match go() {
        true => write_bounded(&to, &bytes, WRITE_TIMEOUT),
        false => Ok(()),
    });
    if let Err(e) = passed {
        log::info!("Clipboard: a transfer ended short: {e}");
    }
}

/// [`pass`] on a thread of its own, holding `place` until its last byte is written, so the
/// running cap also bounds the bytes held.
fn spawn_pass(
    place: Running,
    from: OwnedFd,
    to: OwnedFd,
    go: impl FnOnce() -> bool + Send + 'static,
) -> zbus::fdo::Result<()> {
    std::thread::Builder::new()
        .name("clipboard-transfer".into())
        .spawn(move || {
            pass(from, to, go);
            drop(place);
        })
        .map(drop)
        .map_err(|e| zbus::fdo::Error::Failed(format!("thread: {e}")))
}

fn pipe() -> zbus::fdo::Result<(OwnedFd, OwnedFd)> {
    let (r, w) = std::io::pipe().map_err(|e| zbus::fdo::Error::Failed(format!("pipe: {e}")))?;
    Ok((r.into(), w.into()))
}

fn busy() -> zbus::fdo::Error {
    zbus::fdo::Error::LimitsExceeded("too many clipboard transfers".into())
}

pub struct Clipboard {
    pub sessions: Sessions,
    pub frontend: crate::Frontend,
    pub lock: crate::inhibit::Shared,
}

impl Clipboard {
    fn unlocked(&self) -> zbus::fdo::Result<()> {
        match self.lock.known_locked() {
            true => Err(zbus::fdo::Error::AccessDenied(
                "the desktop is locked".into(),
            )),
            false => Ok(()),
        }
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Clipboard")]
impl Clipboard {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }

    async fn request_clipboard(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        session_handle: ObjectPath<'_>,
        _options: HashMap<String, Variant<'_>>,
    ) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        let mut sessions = self.sessions.lock().unwrap();
        let session = (sessions.get_mut(session_handle.as_str())).and_then(SessionData::remote_mut);
        match session {
            Some(s) if !s.started() => {
                if matches!(s.clipboard, Access::Off) {
                    s.clipboard = Access::Asked;
                }
                log::info!("Clipboard.RequestClipboard {}", session_handle.as_str());
                Ok(())
            }
            _ => Err(zbus::fdo::Error::Failed(
                "the clipboard is asked for on a RemoteDesktop session before Start".into(),
            )),
        }
    }

    async fn set_selection(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        session_handle: ObjectPath<'_>,
        options: HashMap<String, Variant<'_>>,
    ) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        let mimes = (options.get("mime_types"))
            .and_then(|v| Vec::<String>::try_from(v.try_clone().ok()?).ok())
            .unwrap_or_default();
        let mut sessions = self.sessions.lock().unwrap();
        let g = granted(&mut sessions, session_handle.as_str())?;
        self.unlocked()?;
        g.readable.clear();
        g.handle.offer(offerable(mimes));
        Ok(())
    }

    async fn selection_write(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        session_handle: ObjectPath<'_>,
        serial: u32,
    ) -> zbus::fdo::Result<zbus::OwnedFd> {
        self.frontend.check(&hdr).await?;
        let mut sessions = self.sessions.lock().unwrap();
        let g = granted(&mut sessions, session_handle.as_str())?;
        let t = &mut g.transfers;
        let Some((at, Waiting::Asked(_))) = t.waiting.get(&serial) else {
            return Err(zbus::fdo::Error::InvalidArgs("no such transfer".into()));
        };
        let at = *at;
        let place = t.run().ok_or_else(busy)?;
        let (from, theirs) = pipe()?;
        let (done, outcome) = mpsc::channel();
        let Some((_, Waiting::Asked(sink))) = t.waiting.remove(&serial) else {
            unreachable!("checked above");
        };
        spawn_pass(place, from, sink, move || {
            let left = PASTE_TIMEOUT.saturating_sub(at.elapsed());
            outcome.recv_timeout(left) == Ok(true)
        })?;
        t.waiting.insert(serial, (at, Waiting::Writing(done)));
        Ok(theirs.into())
    }

    async fn selection_write_done(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        session_handle: ObjectPath<'_>,
        serial: u32,
        success: bool,
    ) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        let mut sessions = self.sessions.lock().unwrap();
        let g = granted(&mut sessions, session_handle.as_str())?;
        match g.transfers.waiting.remove(&serial) {
            // An unanswered paste ends empty as its sink drops.
            Some((_, Waiting::Asked(_))) => Ok(()),
            Some((_, Waiting::Writing(done))) => {
                let _ = done.send(success);
                Ok(())
            }
            None => Err(zbus::fdo::Error::InvalidArgs("no such transfer".into())),
        }
    }

    async fn selection_read(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        session_handle: ObjectPath<'_>,
        mime_type: String,
    ) -> zbus::fdo::Result<zbus::OwnedFd> {
        self.frontend.check(&hdr).await?;
        let mut sessions = self.sessions.lock().unwrap();
        let g = granted(&mut sessions, session_handle.as_str())?;
        self.unlocked()?;
        if !g.readable.contains(&mime_type) {
            return Err(zbus::fdo::Error::InvalidArgs(
                "the clipboard offers no such type".into(),
            ));
        }
        let place = g.transfers.run().ok_or_else(busy)?;
        let (from, sink) = pipe()?;
        let (theirs, to) = pipe()?;
        g.handle.receive(mime_type, sink);
        spawn_pass(place, from, to, || true)?;
        Ok(theirs.into())
    }

    #[zbus(signal)]
    async fn selection_owner_changed(
        emitter: &SignalEmitter<'_>,
        session_handle: OwnedObjectPath,
        options: HashMap<String, OwnedVariant>,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn selection_transfer(
        emitter: &SignalEmitter<'_>,
        session_handle: OwnedObjectPath,
        mime_type: String,
        serial: u32,
    ) -> zbus::Result<()>;
}

/// Pass `events` on as signals to `owner` for as long as session `path` holds its clipboard.
async fn relay(
    conn: zbus::Connection,
    sessions: Sessions,
    path: OwnedObjectPath,
    owner: String,
    events: async_channel::Receiver<ClipEvent>,
) {
    let emitter = (zbus::names::BusName::try_from(owner).ok()).and_then(|to| {
        Some(
            SignalEmitter::new(&conn, crate::PATH)
                .ok()?
                .set_destination(to),
        )
    });
    let Some(emitter) = emitter else {
        return;
    };
    while let Ok(ev) = events.recv().await {
        let sent = match ev {
            ClipEvent::Owner { mimes, own } => {
                {
                    let mut sessions = sessions.lock().unwrap();
                    let Ok(g) = granted(&mut sessions, path.as_str()) else {
                        return;
                    };
                    g.readable = if own { Vec::new() } else { mimes.clone() };
                }
                let options = HashMap::from([
                    ("mime_types".to_string(), owned(Variant::from(mimes))),
                    ("session_is_owner".to_string(), owned(Variant::from(own))),
                ]);
                Clipboard::selection_owner_changed(&emitter, path.clone(), options).await
            }
            ClipEvent::Paste { mime, sink } => {
                let serial = {
                    let mut sessions = sessions.lock().unwrap();
                    let Ok(g) = granted(&mut sessions, path.as_str()) else {
                        return;
                    };
                    g.transfers.ask(sink, Instant::now())
                };
                match serial {
                    Some(serial) => {
                        Clipboard::selection_transfer(&emitter, path.clone(), mime, serial).await
                    }
                    None => Ok(()),
                }
            }
        };
        if let Err(e) = sent {
            log::warn!("Clipboard signal: {e}");
        }
    }
}

fn owned(v: Variant<'_>) -> OwnedVariant {
    v.try_to_owned().expect("holds no file descriptor")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn strings(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    /// What a reader of `pass`'s output gets of `bytes`, with `go` answering.
    fn passed(bytes: Vec<u8>, go: bool) -> Vec<u8> {
        let (from, mut into) = std::io::pipe().unwrap();
        let (mut out, to) = std::io::pipe().unwrap();
        let writer = std::thread::spawn(move || {
            let _ = into.write_all(&bytes);
        });
        let passing = std::thread::spawn(move || pass(from.into(), to.into(), move || go));
        let mut got = Vec::new();
        out.read_to_end(&mut got).unwrap();
        writer.join().unwrap();
        passing.join().unwrap();
        got
    }

    #[test]
    fn a_transfer_passes_whole_once_agreed_and_empty_past_the_paste_cap() {
        assert_eq!(passed(b"hello".to_vec(), true), b"hello");
        assert!(
            passed(b"hello".to_vec(), false).is_empty(),
            "a failed write"
        );
        assert_eq!(
            passed(vec![7; MAX_PASTE_BYTES], true).len(),
            MAX_PASTE_BYTES
        );
        assert!(
            passed(vec![7; MAX_PASTE_BYTES + 1], true).is_empty(),
            "one byte past the cap reaches the reader as nothing"
        );
    }

    #[test]
    fn a_password_copy_shows_no_types_and_reprise_marks_never_show() {
        let copy = strings(&["text/plain", "application/x-reprise-sandboxed", "image/png"]);
        assert_eq!(shown(&copy), strings(&["text/plain", "image/png"]));
        let secret = strings(&["text/plain", SECRET_HINT]);
        assert!(shown(&secret).is_empty());
    }

    #[test]
    fn a_session_copy_offers_no_file_list_mark_or_malformed_type() {
        let asked = strings(&[
            "text/plain",
            "text/plain",
            "text/uri-list",
            "x-special/gnome-copied-files",
            "application/x-kde-cutselection",
            "application/x-kde4-urilist",
            "x-special/mate-copied-files",
            "application/vnd.portal.filetransfer",
            "application/x-reprise-host-files",
            "",
            "bad\ntype",
            &"a".repeat(MAX_MIME_LEN + 1),
            "text/html",
        ]);
        assert_eq!(offerable(asked), strings(&["text/plain", "text/html"]));
        let many = (0..MAX_MIMES + 5).map(|i| format!("text/x-{i}")).collect();
        assert_eq!(offerable(many).len(), MAX_MIMES);
    }

    #[test]
    fn pastes_wait_at_most_sixteen_and_go_once_unanswered_too_long() {
        let mut t = Transfers::default();
        let now = Instant::now();
        let sink = || OwnedFd::from(std::io::pipe().unwrap().1);
        let serials: Vec<_> = (0..MAX_TRANSFERS).map(|_| t.ask(sink(), now)).collect();
        assert!(serials.iter().all(Option::is_some));
        assert_eq!(t.ask(sink(), now), None, "one past the cap ends empty");
        let later = now + PASTE_TIMEOUT;
        assert!(t.ask(sink(), later).is_some(), "the stale ones went");
        assert_eq!(t.waiting.len(), 1);
    }

    #[test]
    fn at_most_sixteen_transfers_run_at_once() {
        let t = Transfers::default();
        let places: Vec<_> = (0..MAX_TRANSFERS).map(|_| t.run()).collect();
        assert!(places.iter().all(Option::is_some));
        assert!(t.run().is_none());
        drop(places);
        assert!(t.run().is_some(), "an ended transfer gives its place back");
    }

    #[test]
    fn a_transfer_keeps_its_place_until_its_reader_took_every_byte() {
        let t = Transfers::default();
        let (read_tx, read_rx) = mpsc::channel();
        let mut readers = Vec::new();
        for _ in 0..MAX_TRANSFERS {
            let (from, mut into) = std::io::pipe().unwrap();
            let (out, to) = std::io::pipe().unwrap();
            std::thread::spawn(move || into.write_all(&[7; 1 << 20]));
            let read = read_tx.clone();
            let place = t.run().unwrap();
            spawn_pass(place, from.into(), to.into(), move || read.send(()).is_ok()).unwrap();
            readers.push(out);
        }
        for _ in 0..MAX_TRANSFERS {
            read_rx.recv_timeout(PASTE_TIMEOUT).unwrap();
        }
        assert!(
            t.run().is_none(),
            "copies read whole and not yet taken hold every place"
        );
        for mut out in readers {
            let mut got = Vec::new();
            out.read_to_end(&mut got).unwrap();
            assert_eq!(got.len(), 1 << 20);
        }
    }
}
