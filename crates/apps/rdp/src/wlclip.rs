//! The session's side of copy and paste: an ext-data-control-v1 client on its own Wayland
//! connection and thread, driving a [`Clipboard`] with what the CLIPRDR backend sends it.

use crate::clipboard::{self, Clipboard, Desktop, Kind};
use ironrdp_cliprdr::backend::ClipboardMessage;
use ironrdp_cliprdr::pdu::{ClipboardFormat, ClipboardFormatId, OwnedFormatDataResponse};
use ironrdp_server::ServerEvent;
use reprisefs::pipe::{PASTE_TIMEOUT, read_bounded, write_detached};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::Command;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::{oneshot, watch};
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop, event_created_child,
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};

/// What the thread hears: the client's side of CLIPRDR, and reads finished off the thread.
#[derive(Debug)]
pub enum Msg {
    ClientCopied(Vec<ClipboardFormat>),
    ClientAsks(ClipboardFormatId),
    ClientSent(Option<Vec<u8>>),
    Read(Option<Vec<u8>>),
    LockChanged,
    Stop,
}

#[derive(Clone, Debug)]
struct Mailbox {
    tx: mpsc::Sender<Msg>,
    wake: Option<Arc<UnixStream>>,
}

impl Mailbox {
    /// False once the thread is gone.
    fn send(&self, msg: Msg) -> bool {
        if self.tx.send(msg).is_err() {
            return false;
        }
        // A full socket already holds a wake-up.
        let _ = self.wake.as_deref().map(|mut w| w.write(&[1]));
        true
    }
}

/// The backend's end of the thread; dropping it stops the thread, which first gives up the
/// client's selection.
#[derive(Debug)]
pub struct Link {
    mailbox: Mailbox,
    rdp: UnboundedSender<ServerEvent>,
    answer_limit: Arc<AtomicUsize>,
    /// Ends the thread passing on the desktop's lock as it drops.
    _following: Option<oneshot::Sender<()>>,
}

impl Link {
    /// The most bytes the client's next answer can be used for.
    pub fn answer_limit(&self) -> usize {
        self.answer_limit.load(Ordering::Acquire)
    }

    pub fn send(&self, msg: Msg) {
        let ask = matches!(msg, Msg::ClientAsks(_));
        if !self.mailbox.send(msg) && ask {
            let _ = self.rdp.send(ServerEvent::Clipboard(ClipboardMessage::SendFormatData(
                OwnedFormatDataResponse::new_error(),
            )));
        }
    }
}

impl Link {
    pub fn stopper(&self) -> Stopper {
        Stopper(self.mailbox.clone())
    }

    #[cfg(test)]
    pub fn alive(&self) -> bool {
        self.mailbox.send(Msg::Read(None))
    }
}

/// Stops a [`Link`]'s thread while the link is still held.
#[derive(Debug)]
pub struct Stopper(Mailbox);

impl Stopper {
    pub fn stop(&self) {
        self.0.send(Msg::Stop);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.mailbox.send(Msg::Stop);
    }
}

/// Start the thread for one connection; its events go to `rdp`. It reaches the session's
/// clipboard once `shown` is true, and follows `locked`, the desktop's lock.
pub fn start(
    rdp: UnboundedSender<ServerEvent>,
    shown: watch::Receiver<bool>,
    locked: watch::Receiver<bool>,
) -> Link {
    let (tx, rx) = mpsc::channel();
    let mut link = Link {
        mailbox: Mailbox { tx, wake: None },
        rdp: rdp.clone(),
        answer_limit: Arc::default(),
        _following: None,
    };
    let pair = UnixStream::pair().and_then(|(woken, wake)| {
        woken.set_nonblocking(true)?;
        wake.set_nonblocking(true)?;
        Ok((woken, wake))
    });
    let (woken, wake) = match pair {
        Ok(pair) => pair,
        Err(e) => {
            log::warn!("clipboard: {e}; copy and paste with the client is off");
            return link;
        }
    };
    link.mailbox.wake = Some(Arc::new(wake));
    let mailbox = link.mailbox.clone();
    let answer_limit = link.answer_limit.clone();
    let follows = locked.clone();
    let spawned = std::thread::Builder::new()
        .name("clipboard".into())
        .spawn(move || run(rdp, mailbox, answer_limit, shown, locked, &rx, &woken));
    if let Err(e) = spawned {
        log::warn!("clipboard: cannot spawn: {e}; copy and paste with the client is off");
        return link;
    }
    link._following = follow(follows, link.mailbox.clone());
    link
}

/// Passes each change of `locked` to the thread until the returned sender drops.
fn follow(mut locked: watch::Receiver<bool>, mailbox: Mailbox) -> Option<oneshot::Sender<()>> {
    let (following, mut dropped) = oneshot::channel();
    let passes = mailbox.clone();
    let spawned = std::thread::Builder::new().name("clipboard-lock".into()).spawn(move || {
        zbus::block_on(async move {
            loop {
                tokio::select! {
                    changed = locked.changed() => {
                        locked.borrow_and_update();
                        if changed.is_err() || !passes.send(Msg::LockChanged) {
                            return;
                        }
                    }
                    _ = &mut dropped => return,
                }
            }
        });
    });
    match spawned {
        Ok(_) => Some(following),
        Err(e) => {
            mailbox.send(Msg::Stop);
            log::warn!(
                "clipboard: cannot follow the lock: {e}; copy and paste with the client is off"
            );
            None
        }
    }
}

fn run(
    rdp: UnboundedSender<ServerEvent>,
    mailbox: Mailbox,
    answer_limit: Arc<AtomicUsize>,
    shown: watch::Receiver<bool>,
    locked: watch::Receiver<bool>,
    rx: &mpsc::Receiver<Msg>,
    woken: &UnixStream,
) {
    // What the client sends meanwhile waits in `rx`.
    if zbus::block_on(crate::listen::shown(shown)) {
        let served = connect(mailbox).and_then(|(conn, queue, wl)| {
            let mut app = App {
                model: Clipboard::new(rdp.clone(), answer_limit),
                wl,
                locked,
                done: false,
                started: false,
            };
            app.follow_lock();
            serve(&conn, queue, app, rx, woken)
        });
        let Err(e) = served else {
            return;
        };
        log::warn!("clipboard: {e}; copy and paste with the client is off");
    }
    while let Ok(msg) = rx.recv() {
        match msg {
            Msg::ClientAsks(_) => {
                let _ = rdp.send(ServerEvent::Clipboard(ClipboardMessage::SendFormatData(
                    OwnedFormatDataResponse::new_error(),
                )));
            }
            Msg::Stop => return,
            _ => {}
        }
    }
}

fn connect(mailbox: Mailbox) -> Result<(Connection, EventQueue<App>, Wl), String> {
    let conn = crate::wayland::connect()?;
    let (globals, queue) = registry_queue_init::<App>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let manager: ExtDataControlManagerV1 = (globals.bind(&qh, 1..=1, ()))
        .map_err(|_| "the compositor offers no ext_data_control_manager_v1".to_string())?;
    let seat: WlSeat = (globals.bind(&qh, 1..=1, ())).map_err(|_| "no seat".to_string())?;
    let device = manager.get_data_device(&seat, &qh, ());
    let wl = Wl { manager, device, qh, mailbox, offer: None, source: None, awaited: None };
    Ok((conn, queue, wl))
}

/// Runs until [`Msg::Stop`]; an error means the connection broke.
fn serve(
    conn: &Connection,
    mut queue: EventQueue<App>,
    mut app: App,
    rx: &mpsc::Receiver<Msg>,
    woken: &UnixStream,
) -> Result<(), String> {
    // The desktop's current selection is held back until the client's first copy has landed,
    // so a client that connects with something copied keeps it.
    queue.roundtrip(&mut app).map_err(|e| e.to_string())?;
    let mut running = handle(&mut app, rx);
    app.started = true;
    if app.wl.source.is_none() {
        let mimes = mimes_of(app.wl.offer.as_ref());
        app.model.desktop_copied(mimes);
    }
    while running {
        queue.dispatch_pending(&mut app).map_err(|e| e.to_string())?;
        if app.done {
            return Err("the data control device finished".into());
        }
        match conn.flush() {
            Err(WaylandError::Io(e)) if e.kind() != ErrorKind::WouldBlock => {
                return Err(e.to_string());
            }
            Err(e @ WaylandError::Protocol(_)) => return Err(e.to_string()),
            _ => {}
        }
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let mut fds = [pollin(guard.connection_fd().as_raw_fd()), pollin(woken.as_raw_fd())];
        let timeout = app.model.deadline().map_or(-1, |due| {
            let left = due.saturating_duration_since(Instant::now());
            i32::try_from(left.as_nanos().div_ceil(1_000_000)).unwrap_or(i32::MAX)
        });
        // SAFETY: `fds` is two live `pollfd`s, matching the count.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) };
        if n < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() != ErrorKind::Interrupted {
                return Err(format!("poll: {e}"));
            }
            continue;
        }
        if fds[0].revents != 0 {
            match guard.read() {
                Err(WaylandError::Io(e)) if e.kind() != ErrorKind::WouldBlock => {
                    return Err(e.to_string());
                }
                Err(e @ WaylandError::Protocol(_)) => return Err(e.to_string()),
                _ => {}
            }
        } else {
            drop(guard);
        }
        let mut drain = [0u8; 64];
        while matches!((&*woken).read(&mut drain), Ok(n) if n > 0) {}
        running = handle(&mut app, rx);
        app.model.expire(Instant::now(), &mut app.wl);
    }
    app.model.stop(&mut app.wl);
    queue.roundtrip(&mut app).map_err(|e| e.to_string())?;
    Ok(())
}

fn pollin(fd: i32) -> libc::pollfd {
    libc::pollfd { fd, events: libc::POLLIN, revents: 0 }
}

/// Passes waiting messages to the model; false on [`Msg::Stop`].
fn handle(app: &mut App, rx: &mpsc::Receiver<Msg>) -> bool {
    loop {
        let msg = match rx.try_recv() {
            Ok(msg) => msg,
            Err(mpsc::TryRecvError::Empty) => return true,
            Err(mpsc::TryRecvError::Disconnected) => return false,
        };
        let (model, wl) = (&mut app.model, &mut app.wl);
        match msg {
            Msg::ClientCopied(formats) => model.client_copied(&formats, wl),
            Msg::ClientAsks(format) => model.client_asks(format, wl),
            Msg::ClientSent(bytes) => model.client_sent(bytes, wl),
            Msg::Read(bytes) => model.desktop_read(bytes, wl),
            Msg::LockChanged => app.follow_lock(),
            Msg::Stop => return false,
        }
    }
}

struct App {
    model: Clipboard<OwnedFd>,
    wl: Wl,
    /// The desktop's lock; each change comes as [`Msg::LockChanged`].
    locked: watch::Receiver<bool>,
    done: bool,
    /// False until the client's first messages are handled.
    started: bool,
}

impl App {
    /// Reads the lock now rather than from the message, so a change queued earlier never undoes a
    /// later one.
    fn follow_lock(&mut self) {
        if *self.locked.borrow() {
            self.model.lock(&mut self.wl);
        } else {
            self.model.unlock(&mut self.wl);
        }
    }

    fn selection(&mut self, offer: Option<ExtDataControlOfferV1>) {
        let mimes = mimes_of(offer.as_ref());
        if !others_copy(&mut self.wl.awaited, &mimes) {
            if let Some(o) = offer {
                o.destroy();
            }
            return;
        }
        // Someone else copied; the source's `cancelled` may come before or after this, and
        // destroys it then.
        self.wl.source = None;
        if let Some(old) = self.wl.offer.take() {
            old.destroy();
        }
        self.wl.offer = offer;
        if self.started {
            self.model.desktop_copied(mimes);
        }
    }
}

/// The `selection` event that this connection's newest `set_selection` request brings.
#[derive(Debug)]
enum Echo {
    /// A copy with this type, which only that request's source offers.
    Mark(String),
    /// No copy.
    Empty,
}

/// Whether a selection of `mimes` is a copy that somebody else made. All that comes before the
/// `awaited` echo is older than the request, which has replaced it.
fn others_copy(awaited: &mut Option<Echo>, mimes: &[String]) -> bool {
    let came = match awaited {
        None => return true,
        Some(Echo::Mark(mark)) => mimes.contains(mark),
        Some(Echo::Empty) => mimes.is_empty(),
    };
    if came {
        *awaited = None;
    }
    false
}

fn mimes_of(offer: Option<&ExtDataControlOfferV1>) -> Vec<String> {
    (offer.and_then(|o| o.data::<Mutex<Vec<String>>>()))
        .map(|m| m.lock().unwrap().clone())
        .unwrap_or_default()
}

struct Wl {
    manager: ExtDataControlManagerV1,
    device: ExtDataControlDeviceV1,
    qh: QueueHandle<App>,
    mailbox: Mailbox,
    /// The desktop's copy, while it is not the client's.
    offer: Option<ExtDataControlOfferV1>,
    /// The client's copy, while it holds the clipboard.
    source: Option<ExtDataControlSourceV1>,
    awaited: Option<Echo>,
}

impl Desktop for Wl {
    type Sink = OwnedFd;

    fn offer(&mut self, mimes: &[&'static str]) {
        // One count for all connections, which see each other's copies.
        static COPIES: AtomicU64 = AtomicU64::new(0);
        let copy = COPIES.fetch_add(1, Ordering::Relaxed);
        // The clipboard history reads no type without a slash.
        let mark = format!("x-reprise-rdp-{}-{copy}", std::process::id());
        let source = self.manager.create_data_source(&self.qh, ());
        for m in mimes {
            source.offer(m.to_string());
        }
        source.offer(mark.clone());
        self.device.set_selection(Some(&source));
        self.awaited = Some(Echo::Mark(mark));
        if let Some(old) = self.source.replace(source) {
            old.destroy();
        }
        if let Some(offer) = self.offer.take() {
            offer.destroy();
        }
    }

    fn clear(&mut self) {
        if let Some(source) = self.source.take() {
            self.device.set_selection(None);
            self.awaited = Some(Echo::Empty);
            source.destroy();
        }
    }

    fn read(&mut self, mime: &str, kind: Kind) {
        let mailbox = self.mailbox.clone();
        let pipe = std::io::pipe();
        let (Some(offer), Ok((pipe, end))) = (&self.offer, pipe) else {
            mailbox.send(Msg::Read(None));
            return;
        };
        offer.receive(mime.into(), end.as_fd());
        drop(end);
        let pipe = OwnedFd::from(pipe);
        let mime = mime.to_string();
        std::thread::spawn(move || mailbox.send(Msg::Read(read_for_client(&pipe, &mime, kind))));
    }

    fn deliver(&mut self, sink: OwnedFd, kind: Kind, bytes: Option<Vec<u8>>) {
        let Some(bytes) = bytes else {
            return;
        };
        std::thread::spawn(move || match kind.to_desktop(&bytes) {
            Ok(converted) => write_detached(sink, converted.into()),
            Err(e) => log::warn!("clipboard: the client's {}: {e}", kind.noun()),
        });
    }

    fn waits(&self, sink: &OwnedFd) -> bool {
        still_read(sink)
    }

    fn tell_late(&mut self) {
        std::thread::spawn(|| {
            let told =
                Command::new(crate::auth::helper()).arg("--remote-desktop-paste-late").status();
            if !told.as_ref().is_ok_and(|s| s.success()) {
                log::warn!("clipboard: no notice of the late paste: {told:?}");
            }
        });
    }
}

/// Whether the read end of the pipe `end` is still open.
fn still_read(end: impl AsFd) -> bool {
    reprisebus::ready(end, 0, Some(Duration::ZERO)).is_ok_and(|got| got == 0)
}

/// The desktop's copy of `mime` off `pipe`, converted for the client as `kind`; `None` when the
/// converted bytes are past the limit.
pub(crate) fn read_for_client(pipe: &OwnedFd, mime: &str, kind: Kind) -> Option<Vec<u8>> {
    // UTF-8 text is at most 3/2 the size of its UTF-16.
    let read_limit = match kind {
        Kind::Text => kind.limit() / 2 * 3,
        Kind::Dib | Kind::Png | Kind::Mark => kind.limit(),
    };
    match read_bounded(pipe, read_limit, PASTE_TIMEOUT) {
        Ok(bytes) => match kind.to_client(mime, &bytes) {
            Ok(wire) if wire.len() > kind.limit() => {
                clipboard::refuse(kind, "the desktop");
                None
            }
            Ok(wire) => Some(wire),
            Err(e) => {
                log::warn!("clipboard: the desktop's {}: {e}", kind.noun());
                None
            }
        },
        Err(e) if e.kind() == ErrorKind::FileTooLarge => {
            clipboard::refuse(kind, "the desktop");
            None
        }
        Err(e) => {
            log::warn!("clipboard: the desktop's {}: {e}", kind.noun());
            None
        }
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for App {
    fn event(
        app: &mut App,
        _: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        match event {
            ext_data_control_device_v1::Event::Selection { id } => app.selection(id),
            ext_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                offer.destroy();
            }
            ext_data_control_device_v1::Event::Finished => app.done = true,
            _ => {}
        }
    }

    event_created_child!(App, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, Mutex::new(Vec::new())),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, Mutex<Vec<String>>> for App {
    fn event(
        _: &mut App,
        _: &ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        mimes: &Mutex<Vec<String>>,
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event {
            mimes.lock().unwrap().push(mime_type);
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, ()> for App {
    fn event(
        app: &mut App,
        source: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                app.model.desktop_pastes(&mime_type, fd, &mut app.wl);
            }
            ext_data_control_source_v1::Event::Cancelled => {
                if app.wl.source.as_ref() == Some(source) {
                    app.wl.source = None;
                }
                source.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for App {
    fn event(
        _: &mut App,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
    }
}

delegate_noop!(App: ignore ExtDataControlManagerV1);
delegate_noop!(App: ignore WlSeat);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_gave_its_paste_up_no_longer_reads_it() {
        let (read, write) = std::io::pipe().unwrap();
        assert!(still_read(&write));
        drop(read);
        assert!(!still_read(&write));
    }

    #[test]
    fn a_copy_is_told_from_the_echo_of_a_request_by_its_mark() {
        let mimes = |list: &[&str]| -> Vec<String> { list.iter().map(|m| m.to_string()).collect() };
        let text = mimes(&["UTF8_STRING"]);
        let own = mimes(&["UTF8_STRING", "x-reprise-rdp-1-1"]);
        let older = mimes(&["UTF8_STRING", "x-reprise-rdp-1-0"]);
        for (awaited, events) in [
            (
                Some(Echo::Mark("x-reprise-rdp-1-1".into())),
                &[(&text, false), (&older, false), (&own, false), (&text, true)][..],
            ),
            (Some(Echo::Empty), &[(&own, false), (&mimes(&[]), false), (&mimes(&[]), true)][..]),
        ] {
            let what = format!("{awaited:?}");
            let mut awaited = awaited;
            for (i, (mimes, others)) in events.iter().enumerate() {
                assert_eq!(others_copy(&mut awaited, mimes), *others, "{what}, event {i}");
            }
        }
    }

    fn answered(
        rdp: &mut tokio::sync::mpsc::UnboundedReceiver<ServerEvent>,
        within: Duration,
    ) -> bool {
        let until = Instant::now() + within;
        while Instant::now() < until {
            if let Ok(ServerEvent::Clipboard(ClipboardMessage::SendFormatData(_))) = rdp.try_recv()
            {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn a_paste_asked_before_the_client_is_shown_the_session_waits_for_it() {
        let (tx, mut rdp) = tokio::sync::mpsc::unbounded_channel();
        let (shown, on_shown) = watch::channel(false);
        let link = start(tx, on_shown, watch::channel(false).1);
        link.send(Msg::ClientAsks(ClipboardFormatId::CF_UNICODETEXT));
        assert!(!answered(&mut rdp, Duration::from_millis(300)));
        shown.send_replace(true);
        // The test session has no Wayland display, so the paste then ends empty.
        assert!(answered(&mut rdp, Duration::from_secs(5)));
    }

    #[test]
    fn a_paste_on_a_connection_whose_display_went_unshown_ends_empty() {
        let (tx, mut rdp) = tokio::sync::mpsc::unbounded_channel();
        let (shown, on_shown) = watch::channel(false);
        let link = start(tx, on_shown, watch::channel(false).1);
        drop(shown);
        link.send(Msg::ClientAsks(ClipboardFormatId::CF_UNICODETEXT));
        assert!(answered(&mut rdp, Duration::from_secs(5)));
    }
}
