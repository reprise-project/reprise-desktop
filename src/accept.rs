//! Accepting Wayland clients. The Wayland socket takes at most [`BATCH`] clients per wake, and a
//! sandbox's socket as many (the Smithay fork's listener source accepts 8 per call), so the loop
//! turns between batches; a process, or a sandboxed app across its processes, holds at most a cap
//! of live clients, and a connection past it is closed at once; an accept error pauses the socket
//! for [`PAUSE`] instead of ending the loop.

use std::cell::Cell;
use std::collections::HashMap;
use std::io;
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use smithay::reexports::calloop::{
    EventSource, Interest, LoopHandle, Mode, Poll, PostAction, Readiness, RegistrationToken, Token,
    TokenFactory,
    generic::Generic,
    timer::{TimeoutAction, Timer},
};
use smithay::reexports::wayland_server::ListeningSocket;

use crate::compositor::{ClientState, State};
use crate::sandbox::{ClientSandbox, FLATPAK_ENGINE, Process, Sandbox};

/// Clients one listening socket accepts per wake of the loop.
pub const BATCH: usize = 8;
/// Live clients one process, or one sandboxed app, may hold.
pub const PER_PEER: usize = 256;
/// How long a socket whose accept failed (out of descriptors, most likely) is left unread. Its
/// source is level-triggered, so reading it on would spin the loop.
const PAUSE: Duration = Duration::from_millis(200);

/// Who a client counts against: the sandboxed app it runs as, named by the engine of the sandbox
/// socket it came in on or by its process, else its process.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Peer {
    Pid(Option<i32>),
    App { engine: String, id: String },
}

impl Peer {
    /// The app the sandbox socket `context` was opened for, when it names one.
    pub fn of_context(context: &Sandbox) -> Option<Peer> {
        let id = context.app_id.as_deref().filter(|id| !id.is_empty())?;
        Some(Peer::App {
            engine: context.engine.clone().unwrap_or_default(),
            id: id.into(),
        })
    }

    pub fn of(sandbox: &ClientSandbox) -> Peer {
        if let Some(peer) = sandbox.context.as_ref().and_then(Peer::of_context) {
            return peer;
        }
        let app = sandbox.app_id.as_deref().filter(|id| !id.is_empty());
        match (sandbox.process, app) {
            (Process::Flatpak, Some(id)) => Peer::App {
                engine: FLATPAK_ENGINE.into(),
                id: id.into(),
            },
            // Every app and instance of one snap.
            (Process::Snap, Some(id)) => Peer::App {
                engine: "snap".into(),
                id: id.split('_').next().unwrap_or(id).into(),
            },
            _ => Peer::Pid(sandbox.pid),
        }
    }
}

#[derive(Default)]
struct Count {
    live: usize,
    /// A refusal was logged since `live` last fell to half the cap.
    told: bool,
}

/// Live clients by [`Peer`], shared by every listening socket.
#[derive(Clone, Default)]
pub struct Census(Arc<Mutex<HashMap<Peer, Count>>>);

impl Census {
    fn lock(&self) -> MutexGuard<'_, HashMap<Peer, Count>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A place for one more client of `peer`, or None when it holds `cap` already.
    pub fn admit(&self, peer: Peer, cap: usize) -> Option<Held> {
        let mut map = self.lock();
        let count = map.entry(peer.clone()).or_default();
        if count.live >= cap {
            if !std::mem::replace(&mut count.told, true) {
                log::warn!("{peer:?} holds {cap} Wayland connections: closing its next ones");
            }
            return None;
        }
        count.live += 1;
        Some(Held {
            census: self.clone(),
            peer,
            cap,
        })
    }

    #[cfg(test)]
    pub fn live(&self, peer: &Peer) -> usize {
        self.lock().get(peer).map_or(0, |c| c.live)
    }
}

/// One client's place in a [`Census`], given back when it drops.
pub struct Held {
    census: Census,
    peer: Peer,
    cap: usize,
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut map = self.census.lock();
        if let Some(count) = map.get_mut(&self.peer) {
            count.live = count.live.saturating_sub(1);
            if count.live <= self.cap / 2 {
                count.told = false;
            }
            if count.live == 0 {
                map.remove(&self.peer);
            }
        }
    }
}

/// Makes `stream` a client of the display, in the sandbox `context` when it came in on a
/// sandbox's socket, unless its peer holds `cap` clients already: then the stream is closed.
pub fn admit(state: &mut State, stream: UnixStream, context: Option<Sandbox>, cap: usize) {
    // A sandbox socket names its app without the reads of /proc that ClientState::of_stream does.
    if let Some(peer) = context.as_ref().and_then(Peer::of_context) {
        if let Some(place) = state.census.admit(peer, cap) {
            let data = ClientState::of_stream(&stream, context);
            insert_client(state, stream, data, place);
        }
        return;
    }
    let data = ClientState::of_stream(&stream, context);
    if let Some(place) = state.census.admit(Peer::of(&data.sandbox), cap) {
        insert_client(state, stream, data, place);
    }
}

fn insert_client(state: &mut State, stream: UnixStream, data: ClientState, place: Held) {
    if let Err(e) = state
        .dh
        .insert_client(stream, Arc::new(data.holding(place)))
    {
        log::warn!("client refused: {e}");
    }
}

/// Accepts clients on `socket`, [`BATCH`] per wake, each held to `cap` per peer.
pub fn listen(
    handle: &LoopHandle<'static, State>,
    socket: ListeningSocket,
    cap: usize,
) -> smithay::reexports::calloop::Result<RegistrationToken> {
    let run = Rc::new(FailRun::default());
    let accepts = run.clone();
    insert_with(
        handle,
        "Wayland socket",
        Generic::new(socket, Interest::READ, Mode::Level),
        run,
        move |_, socket, state| {
            for _ in 0..BATCH {
                match socket.accept()? {
                    Some(stream) => {
                        accepts.accepted();
                        admit(state, stream, None, cap);
                    }
                    None => break,
                }
            }
            Ok(PostAction::Continue)
        },
    )
}

/// Inserts `source`, which hands over each stream it accepts, so that an error from it pauses it
/// for [`PAUSE`] where it would have ended the loop; `what` names it in the log.
pub fn insert<D: 'static, S>(
    handle: &LoopHandle<'static, D>,
    what: &'static str,
    source: S,
    mut callback: impl FnMut(UnixStream, &mut S::Metadata, &mut D) -> S::Ret + 'static,
) -> smithay::reexports::calloop::Result<RegistrationToken>
where
    S: EventSource<Event = UnixStream, Error = io::Error> + 'static,
{
    let run = Rc::new(FailRun::default());
    let accepts = run.clone();
    insert_with(handle, what, source, run, move |stream, meta, data| {
        accepts.accepted();
        callback(stream, meta, data)
    })
}

/// [`insert`] for a source whose `callback` tells `run` of each accept itself.
fn insert_with<D: 'static, S>(
    handle: &LoopHandle<'static, D>,
    what: &'static str,
    source: S,
    run: Rc<FailRun>,
    callback: impl FnMut(S::Event, &mut S::Metadata, &mut D) -> S::Ret + 'static,
) -> smithay::reexports::calloop::Result<RegistrationToken>
where
    S: EventSource<Error = io::Error> + 'static,
{
    let me = Rc::new(Cell::new(None));
    let weak = handle.downgrade();
    let lenient = Lenient {
        inner: source,
        what,
        run,
        me: me.clone(),
        resume_later: Box::new(move |me: RegistrationToken| {
            let Some(handle) = weak.upgrade() else {
                return false;
            };
            let weak = handle.downgrade();
            let timer = handle.insert_source(Timer::from_duration(PAUSE), move |_, _, _| {
                if let Some(Err(e)) = weak.upgrade().map(|h| h.enable(&me)) {
                    log::warn!("listening socket not enabled again: {e}");
                }
                TimeoutAction::Drop
            });
            if let Err(e) = &timer {
                log::warn!("no timer to pause a listening socket: {}", e.error);
            }
            timer.is_ok()
        }),
    };
    let token = handle
        .insert_source(lenient, callback)
        .map_err(|e| e.error)?;
    me.set(Some(token));
    Ok(token)
}

/// A socket's run of failed accepts, logged once: a wake that finds no client does not end it,
/// only an accepted one or another error does.
#[derive(Default)]
struct FailRun {
    errno: Cell<Option<i32>>,
    #[cfg(test)]
    warnings: Cell<u32>,
}

impl FailRun {
    fn accepted(&self) {
        self.errno.set(None);
    }

    fn failed(&self, what: &str, e: &io::Error) {
        let errno = Some(e.raw_os_error().unwrap_or_default());
        if self.errno.replace(errno) == errno {
            return;
        }
        log::warn!("{what}: {e}: trying again every {PAUSE:?}");
        #[cfg(test)]
        self.warnings.set(self.warnings.get() + 1);
    }
}

struct Lenient<S> {
    inner: S,
    what: &'static str,
    run: Rc<FailRun>,
    /// This source's own registration, for the timer that enables it again.
    me: Rc<Cell<Option<RegistrationToken>>>,
    /// Sets a timer that enables the registration again after [`PAUSE`]; false when it could
    /// not. Holds the loop weakly, as the loop holds this source.
    resume_later: Box<dyn Fn(RegistrationToken) -> bool>,
}

impl<S> Lenient<S> {
    /// Disables the source until [`PAUSE`] has passed; Continue when no timer could be set, as a
    /// disabled source would then stay off.
    fn pause(&self, e: &io::Error) -> PostAction {
        self.run.failed(self.what, e);
        match self.me.get().is_some_and(|me| (self.resume_later)(me)) {
            true => PostAction::Disable,
            false => PostAction::Continue,
        }
    }
}

impl<S: EventSource<Error = io::Error>> EventSource for Lenient<S> {
    type Event = S::Event;
    type Metadata = S::Metadata;
    type Ret = S::Ret;
    type Error = io::Error;

    fn process_events<F>(
        &mut self,
        readiness: Readiness,
        token: Token,
        callback: F,
    ) -> io::Result<PostAction>
    where
        F: FnMut(S::Event, &mut S::Metadata) -> S::Ret,
    {
        match self.inner.process_events(readiness, token, callback) {
            Ok(action) => Ok(action),
            Err(e) => Ok(self.pause(&e)),
        }
    }

    fn register(
        &mut self,
        poll: &mut Poll,
        factory: &mut TokenFactory,
    ) -> smithay::reexports::calloop::Result<()> {
        self.inner.register(poll, factory)
    }

    fn reregister(
        &mut self,
        poll: &mut Poll,
        factory: &mut TokenFactory,
    ) -> smithay::reexports::calloop::Result<()> {
        self.inner.reregister(poll, factory)
    }

    fn unregister(&mut self, poll: &mut Poll) -> smithay::reexports::calloop::Result<()> {
        self.inner.unregister(poll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Harness;
    use smithay::reexports::calloop::EventLoop;
    use std::io::Read;
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;
    use std::time::Instant;

    fn socket_path(name: &str) -> PathBuf {
        let dir = crate::harness::scratch().join(format!("accept-{name}"));
        std::fs::create_dir_all(&dir).expect("socket dir");
        dir.join("wayland-test")
    }

    fn listening(h: &mut Harness, name: &str, cap: usize) -> PathBuf {
        let path = socket_path(name);
        let socket = ListeningSocket::bind_absolute(path.clone()).expect("bind");
        listen(&h.event_loop.handle(), socket, cap).expect("listen");
        path
    }

    fn us() -> Peer {
        Peer::Pid(Some(std::process::id() as i32))
    }

    fn closed(stream: &UnixStream) -> bool {
        stream.set_nonblocking(true).expect("nonblocking");
        matches!((&*stream).read(&mut [0u8; 1]), Ok(0))
    }

    fn client(context: Option<(&str, &str)>, process: Process, app: Option<&str>) -> ClientSandbox {
        ClientSandbox {
            context: context.map(|(engine, id)| Sandbox {
                engine: Some(engine.into()),
                app_id: Some(id.into()),
            }),
            process,
            app_id: app.map(Into::into),
            pid: Some(7),
            pidfd: None,
            comm: None,
        }
    }

    fn app(engine: &str, id: &str) -> Peer {
        Peer::App {
            engine: engine.into(),
            id: id.into(),
        }
    }

    #[test]
    fn a_sandboxed_app_counts_as_one_peer_across_its_processes_and_sockets() {
        let flatpak = app(FLATPAK_ENGINE, "org.example.App");
        let on_its_socket = client(
            Some((FLATPAK_ENGINE, "org.example.App")),
            Process::Flatpak,
            None,
        );
        assert_eq!(Peer::of(&on_its_socket), flatpak);
        let on_the_main_socket = client(None, Process::Flatpak, Some("org.example.App"));
        assert_eq!(Peer::of(&on_the_main_socket), flatpak);
        assert_eq!(
            Peer::of(&client(None, Process::Snap, Some("editor_cli"))),
            app("snap", "editor")
        );
        assert_eq!(
            Peer::of(&client(
                Some(("org.other", "org.example.App")),
                Process::Host,
                None
            )),
            app("org.other", "org.example.App"),
            "another engine's app id is its own peer"
        );
    }

    #[test]
    fn a_client_without_an_app_id_counts_as_its_process() {
        assert_eq!(
            Peer::of(&client(Some((FLATPAK_ENGINE, "")), Process::Host, None)),
            Peer::Pid(Some(7))
        );
        assert_eq!(
            Peer::of(&client(None, Process::Flatpak, None)),
            Peer::Pid(Some(7))
        );
        assert_eq!(
            Peer::of(&client(None, Process::Host, Some("org.example.App"))),
            Peer::Pid(Some(7)),
            "a host process is its own peer"
        );
    }

    #[test]
    fn one_turn_accepts_at_most_a_batch() {
        let mut h = Harness::new();
        let path = listening(&mut h, "batch", PER_PEER);
        let _streams: Vec<UnixStream> = (0..100)
            .map(|_| UnixStream::connect(&path).expect("connect"))
            .collect();
        h.dispatch();
        assert_eq!(h.state.census.live(&us()), BATCH);
        h.dispatch();
        assert_eq!(h.state.census.live(&us()), 2 * BATCH);
    }

    /// The socket `name` opened for the sandboxed app `id`, with the pipe end that keeps it.
    fn sandbox_socket(h: &mut Harness, name: &str, id: &str) -> (PathBuf, std::io::PipeWriter) {
        use wayland_protocols::wp::security_context::v1::client::wp_security_context_manager_v1::WpSecurityContextManagerV1;

        let mut c = h.connect();
        let manager: WpSecurityContextManagerV1 = c.bind("wp_security_context_manager_v1", 1);
        let path = socket_path(name);
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).expect("bind");
        let (close_read, close_write) = std::io::pipe().expect("pipe");
        let context = manager.create_listener(
            std::os::fd::AsFd::as_fd(&listener),
            std::os::fd::AsFd::as_fd(&close_read),
            &c.qh(),
            (),
        );
        context.set_sandbox_engine(FLATPAK_ENGINE.into());
        context.set_app_id(id.into());
        context.commit();
        h.roundtrip(&mut c);
        (path, close_write)
    }

    #[test]
    fn one_turn_accepts_at_most_a_batch_from_a_sandbox_socket() {
        let mut h = Harness::new();
        let (path, _open) = sandbox_socket(&mut h, "sandbox", "org.example.Batch");
        let sandboxed = app(FLATPAK_ENGINE, "org.example.Batch");
        let _streams: Vec<UnixStream> = (0..100)
            .map(|_| UnixStream::connect(&path).expect("connect"))
            .collect();
        h.dispatch();
        assert_eq!(h.state.census.live(&sandboxed), BATCH);
        h.dispatch();
        assert_eq!(h.state.census.live(&sandboxed), 2 * BATCH);
    }

    #[test]
    fn a_sandbox_that_ends_while_its_accepts_fail_loses_its_socket() {
        // The accepts fail for want of descriptors, which would starve the other tests.
        if !crate::harness::in_child(
            "accept::tests::a_sandbox_that_ends_while_its_accepts_fail_loses_its_socket",
        ) {
            return;
        }
        let mut h = Harness::new();
        let (path, open) = sandbox_socket(&mut h, "ends", "org.example.Ends");
        let waiting = UnixStream::connect(&path).expect("connect");
        waiting.set_nonblocking(true).expect("nonblocking");
        // The socket resets the clients it never accepted as it closes.
        let left_waiting = || {
            let read = (&waiting).read(&mut [0u8; 1]);
            matches!(read, Err(e) if e.kind() == io::ErrorKind::WouldBlock)
        };
        // Not 0: poll(2) refuses more descriptors than the limit.
        let spent = libc::rlimit {
            rlim_cur: 1,
            rlim_max: 1,
        };
        // SAFETY: `spent` is a valid rlimit.
        let r = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &spent) };
        assert_eq!(r, 0);

        let mut turn_for = |time: Duration| {
            let start = Instant::now();
            while start.elapsed() < time {
                h.dispatch();
                std::thread::sleep(PAUSE / 20);
            }
        };
        turn_for(PAUSE * 2);
        assert!(left_waiting(), "the socket stays while its sandbox runs");
        drop(open);
        turn_for(PAUSE * 3);
        assert!(!left_waiting(), "the socket closes with its sandbox");
    }

    #[test]
    fn connections_past_the_cap_are_closed_and_the_loop_turns() {
        let mut h = Harness::new();
        let path = listening(&mut h, "cap", 4);
        let mut streams: Vec<UnixStream> = (0..6)
            .map(|_| UnixStream::connect(&path).expect("connect"))
            .collect();
        h.dispatch();
        assert_eq!(h.state.census.live(&us()), 4);
        assert!(
            streams[..4].iter().all(|s| !closed(s)),
            "the first 4 stay open"
        );
        assert!(
            streams[4..].iter().all(closed),
            "the 5th and 6th are closed"
        );

        drop(streams.remove(0));
        h.until("a closed client gives back its place", |s| {
            s.census.live(&us()) == 3
        });
        let late = UnixStream::connect(&path).expect("connect");
        h.dispatch();
        assert_eq!(h.state.census.live(&us()), 4);
        assert!(!closed(&late), "a freed place takes the next connection");
    }

    /// What one read of a test socket finds.
    #[derive(Clone, Copy)]
    enum Found {
        Fails(i32),
        NoClient,
        Accepts,
    }
    use Found::{Accepts, Fails, NoClient};

    struct Reads {
        event_loop: EventLoop<'static, ()>,
        run: Rc<FailRun>,
        done: Rc<Cell<usize>>,
        _client: UnixStream,
    }

    impl Reads {
        /// A loop on a socket with a client waiting, whose reads find `script` in turn.
        fn of(name: &str, script: Vec<Found>) -> Reads {
            let event_loop = EventLoop::try_new().expect("loop");
            let path = socket_path(name);
            let _ = std::fs::remove_file(&path);
            let listener = UnixListener::bind(&path).expect("bind");
            let client = UnixStream::connect(&path).expect("connect");
            let run = Rc::new(FailRun::default());
            let done = Rc::new(Cell::new(0));
            let (accepts, at) = (run.clone(), done.clone());
            insert_with(
                &event_loop.handle(),
                "test socket",
                Generic::new(listener, Interest::READ, Mode::Level),
                run.clone(),
                move |_, _, _| {
                    let read = script[at.get()];
                    at.set(at.get() + 1);
                    match read {
                        Fails(errno) => return Err(io::Error::from_raw_os_error(errno)),
                        NoClient => {}
                        Accepts => accepts.accepted(),
                    }
                    Ok(PostAction::Continue)
                },
            )
            .expect("insert");
            Reads {
                event_loop,
                run,
                done,
                _client: client,
            }
        }

        fn turn(&mut self, wait: Duration) {
            self.event_loop
                .dispatch(Some(wait), &mut ())
                .expect("the loop runs on");
        }

        fn until_read(&mut self, n: usize) {
            let start = Instant::now();
            while self.done.get() < n && start.elapsed() < Duration::from_secs(5) {
                self.turn(PAUSE);
            }
            assert_eq!(self.done.get(), n);
        }
    }

    #[test]
    fn any_accept_error_pauses_the_socket_and_the_loop_runs_on() {
        for errno in [libc::EMFILE, libc::ENOMEM, libc::EACCES, libc::EINVAL] {
            let mut reads = Reads::of("error", vec![Fails(errno); 2]);
            for _ in 0..2 {
                reads.turn(Duration::ZERO);
                assert_eq!(
                    reads.done.get(),
                    1,
                    "errno {errno}: a failed socket is not read during the pause"
                );
            }
            reads.until_read(2);
        }
    }

    #[test]
    fn a_run_of_accept_errors_warns_once_until_an_accept_works_or_the_error_changes() {
        let steps = [
            (Fails(libc::EMFILE), 1),
            (Fails(libc::EMFILE), 1),
            (NoClient, 1),
            (Fails(libc::EMFILE), 1),
            (Accepts, 1),
            (Fails(libc::EMFILE), 2),
            (Fails(libc::EPERM), 3),
            (Fails(libc::EPERM), 3),
        ];
        let mut reads = Reads::of("error-run", steps.iter().map(|(read, _)| *read).collect());
        for (i, (_, warnings)) in steps.into_iter().enumerate() {
            reads.until_read(i + 1);
            assert_eq!(reads.run.warnings.get(), warnings, "after read {i}");
        }
    }
}
