//! The census that may take the sandbox mark off an X11 file copy or drag (docs/security.md,
//! "X11"). It runs on a connection and thread of its own, so the event loop never waits for it:
//! each ask parks what it was taken for, and its verdict comes back through `answer`.
//!
//! A census lists every X client's pid (X-Resource `LOCAL_CLIENT_PID`) and the pid of the client
//! that created the window owning the asked-for selection, and places each process
//! ([`crate::sandbox::x11_census_clears`]). Asks that come while one is taken wait for the next,
//! which answers all of them, so no verdict predates its ask. While the connection is down every
//! ask is answered "marked" at once, and it is made again on the next ask after a backoff.
//!
//! An ask is dropped unanswered past [`Limits::wait`], or when [`Limits::parked`] asks already
//! wait: every ask fails safe dropped (a claim stays marked, a read's pipe closes), so a stalled
//! server holds no more than that many readers' pipes, for no longer than that.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use x11rb::{
    NONE,
    connection::{Connection, RequestConnection},
    protocol::{
        res::{self, ConnectionExt as _},
        xproto::ConnectionExt as _,
    },
    rust_connection::RustConnection,
};

use super::helper::{client_pid, local_pid};
use crate::sandbox::{X11Client, x11_census_clears};

pub type Error = Box<dyn std::error::Error>;

/// The selection whose owner a census places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    Clipboard,
    Primary,
    Xdnd,
}

/// What an X server tells a census: the X connection, or a fake in tests.
pub trait Server {
    /// Each client's pid as X-Resource recorded it at connect, the server's own left out.
    fn pids(&mut self) -> Result<Vec<Option<u32>>, Error>;
    /// The pid of the client that created the window owning `owner`, None for no owner.
    fn owner_pid(&mut self, owner: Owner) -> Result<Option<u32>, Error>;
}

/// The wait before the first reconnection after a failure, doubled up to [`RETRY_MAX`].
const RETRY_FIRST: Duration = Duration::from_millis(100);
const RETRY_MAX: Duration = Duration::from_secs(10);

/// How many asks may wait, and for how long.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub parked: usize,
    pub wait: Duration,
}

impl Limits {
    /// A paste's own wait, and a few dozen reads at once.
    pub const DEFAULT: Limits = Limits {
        parked: 64,
        wait: Duration::from_secs(5),
    };
}

/// Where asks go; cloned into each X11 drag, which asks again when its files are read. The
/// threads end once every handle is gone.
pub struct Census<T> {
    shared: Arc<Shared<T>>,
    _handles: Arc<Handles<T>>,
}

impl<T> Clone for Census<T> {
    fn clone(&self) -> Self {
        Census {
            shared: Arc::clone(&self.shared),
            _handles: Arc::clone(&self._handles),
        }
    }
}

struct Shared<T> {
    queue: Mutex<Queue<T>>,
    changed: Condvar,
    limits: Limits,
}

struct Queue<T> {
    last: u64,
    parked: Vec<Parked<T>>,
    closed: bool,
}

struct Parked<T> {
    ticket: u64,
    owner: Owner,
    then: T,
    until: Instant,
    /// A census for it is being taken.
    taken: bool,
}

impl<T> Shared<T> {
    fn queue(&self) -> MutexGuard<'_, Queue<T>> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Dropped with the last [`Census`] handle: the threads end.
struct Handles<T>(Arc<Shared<T>>);

impl<T> Drop for Handles<T> {
    fn drop(&mut self) {
        self.0.queue().closed = true;
        self.0.changed.notify_all();
    }
}

impl<T: Send + 'static> Census<T> {
    /// The census thread, reaching its server through `connect` and placing pids with `place`,
    /// and the thread dropping asks past their wait.
    pub fn spawn<S, C, P, A>(
        limits: Limits,
        connect: C,
        place: P,
        answer: A,
    ) -> std::io::Result<Census<T>>
    where
        S: Server,
        C: FnMut() -> Result<S, Error> + Send + 'static,
        P: Fn(Option<u32>) -> X11Client + Send + 'static,
        A: FnMut(bool, T) + Send + 'static,
    {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue {
                last: 0,
                parked: Vec::new(),
                closed: false,
            }),
            changed: Condvar::new(),
            limits,
        });
        let census = Census {
            shared: Arc::clone(&shared),
            _handles: Arc::new(Handles(Arc::clone(&shared))),
        };
        let serving = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("x11-census".into())
            .spawn(move || serve(&serving, connect, &place, answer))?;
        std::thread::Builder::new()
            .name("x11-census-wait".into())
            .spawn(move || expire(&shared))?;
        Ok(census)
    }

    /// Ask whether a copy or drag of `owner` may go unmarked; `then` comes back with the verdict,
    /// or is dropped unanswered (see the module). Never blocks on the server.
    pub fn ask(&self, owner: Owner, then: T) {
        let mut q = self.shared.queue();
        if q.parked.len() >= self.shared.limits.parked {
            drop(q);
            log::info!("X11 census: too many asks wait; one is refused");
            return;
        }
        q.last += 1;
        let ticket = q.last;
        let until = Instant::now() + self.shared.limits.wait;
        q.parked.push(Parked {
            ticket,
            owner,
            then,
            until,
            taken: false,
        });
        drop(q);
        self.shared.changed.notify_all();
    }
}

fn serve<T, S: Server>(
    shared: &Shared<T>,
    connect: impl FnMut() -> Result<S, Error>,
    place: &impl Fn(Option<u32>) -> X11Client,
    mut answer: impl FnMut(bool, T),
) {
    let mut link = Link {
        connect,
        server: None,
        retry_at: Instant::now(),
        retry: RETRY_FIRST,
    };
    loop {
        let batch: Vec<(u64, Owner)> = {
            let mut q = shared.queue();
            while !q.closed && q.parked.iter().all(|p| p.taken) {
                q = shared.changed.wait(q).unwrap_or_else(|e| e.into_inner());
            }
            if q.closed {
                return;
            }
            (q.parked.iter_mut())
                .filter(|p| !p.taken)
                .map(|p| {
                    p.taken = true;
                    (p.ticket, p.owner)
                })
                .collect()
        };
        let mut owners = Vec::new();
        for (_, o) in &batch {
            if !owners.contains(o) {
                owners.push(*o);
            }
        }
        let verdicts = link.census(&owners, place);
        let answered: Vec<(Owner, T)> = {
            let mut q = shared.queue();
            let tickets: Vec<u64> = batch.iter().map(|(t, _)| *t).collect();
            let (done, rest) = std::mem::take(&mut q.parked)
                .into_iter()
                .partition(|p| tickets.contains(&p.ticket));
            q.parked = rest;
            done.into_iter()
                .map(|p: Parked<T>| (p.owner, p.then))
                .collect()
        };
        for (owner, then) in answered {
            let clears = (verdicts.iter().flatten()).any(|&(o, clears)| o == owner && clears);
            answer(clears, then);
        }
    }
}

/// Drop each ask still parked past its wait.
fn expire<T>(shared: &Shared<T>) {
    let mut q = shared.queue();
    loop {
        if q.closed {
            return;
        }
        let now = Instant::now();
        let (gone, kept) = std::mem::take(&mut q.parked)
            .into_iter()
            .partition(|p: &Parked<T>| p.until <= now);
        q.parked = kept;
        if !gone.is_empty() {
            drop(q);
            log::info!("X11 census: {} asks went unanswered in time", gone.len());
            drop(gone);
            q = shared.queue();
            continue;
        }
        q = match q.parked.iter().map(|p| p.until).min() {
            Some(until) => {
                let wait = until.saturating_duration_since(now);
                shared
                    .changed
                    .wait_timeout(q, wait)
                    .unwrap_or_else(|e| e.into_inner())
                    .0
            }
            None => shared.changed.wait(q).unwrap_or_else(|e| e.into_inner()),
        };
    }
}

/// The census connection, made again after a failure.
struct Link<S, C> {
    connect: C,
    server: Option<S>,
    retry_at: Instant,
    retry: Duration,
}

impl<S: Server, C: FnMut() -> Result<S, Error>> Link<S, C> {
    /// Whether each of `owners` clears, None while no census can be taken. A connection that
    /// fails is made again at once for one more try, and after a backoff once that fails too.
    fn census(
        &mut self,
        owners: &[Owner],
        place: &impl Fn(Option<u32>) -> X11Client,
    ) -> Option<Vec<(Owner, bool)>> {
        for retried in [false, true] {
            let server = match &mut self.server {
                Some(s) => s,
                None if Instant::now() < self.retry_at => return None,
                None => match (self.connect)() {
                    Ok(s) => self.server.insert(s),
                    Err(e) => {
                        self.failed(&e);
                        return None;
                    }
                },
            };
            match take(server, owners, place) {
                Ok(v) => {
                    self.retry = RETRY_FIRST;
                    return Some(v);
                }
                Err(e) => {
                    self.server = None;
                    if retried {
                        self.failed(&e);
                        return None;
                    }
                    log::warn!("X11 census connection lost, copies stay marked: {e}");
                }
            }
        }
        None
    }

    fn failed(&mut self, e: &Error) {
        log::warn!("X11 census connection: {e}; copies stay marked");
        self.retry_at = Instant::now() + self.retry;
        self.retry = (self.retry * 2).min(RETRY_MAX);
    }
}

fn take(
    server: &mut impl Server,
    owners: &[Owner],
    place: &impl Fn(Option<u32>) -> X11Client,
) -> Result<Vec<(Owner, bool)>, Error> {
    let clients: Vec<X11Client> = server.pids()?.into_iter().map(place).collect();
    owners
        .iter()
        .map(|&o| Ok((o, x11_census_clears(&clients, place(server.owner_pid(o)?)))))
        .collect()
}

/// The census's own connection to the X server.
pub struct Xserver {
    conn: RustConnection,
    /// `CLIPBOARD`, `PRIMARY` and `XdndSelection`, as [`Owner`] orders them.
    atoms: [u32; 3],
}

impl Xserver {
    /// Connect to display `display`, storing the connection's resource base in `base`.
    pub fn connect(display: u32, cookie: [u8; 16], base: &AtomicU32) -> Result<Xserver, Error> {
        let conn = super::helper::connect(display, cookie)?;
        base.store(conn.setup().resource_id_base, Ordering::Relaxed);
        if conn
            .extension_information(res::X11_EXTENSION_NAME)?
            .is_none()
        {
            return Err("the server has no X-Resource".into());
        }
        let mut atoms = [0; 3];
        for (atom, name) in atoms
            .iter_mut()
            .zip([&b"CLIPBOARD"[..], b"PRIMARY", b"XdndSelection"])
        {
            *atom = conn.intern_atom(false, name)?.reply()?.atom;
        }
        Ok(Xserver { conn, atoms })
    }
}

impl Server for Xserver {
    fn pids(&mut self) -> Result<Vec<Option<u32>>, Error> {
        let clients = self.conn.res_query_clients()?.reply()?.clients;
        let every = res::ClientIdSpec {
            client: NONE,
            mask: res::ClientIdMask::LOCAL_CLIENT_PID,
        };
        let ids = self.conn.res_query_client_ids(&[every])?.reply()?.ids;
        Ok((clients.iter())
            .filter(|c| c.resource_base != 0)
            .map(|c| local_pid(ids.iter().filter(|id| id.spec.client == c.resource_base)))
            .collect())
    }

    fn owner_pid(&mut self, owner: Owner) -> Result<Option<u32>, Error> {
        let atom = self.atoms[owner as usize];
        let window = self.conn.get_selection_owner(atom)?.reply()?.owner;
        Ok((window != NONE)
            .then(|| client_pid(&self.conn, window))
            .flatten())
    }
}

/// A server of host processes alone, for tests that need a census to clear.
#[cfg(test)]
struct AllHost;

#[cfg(test)]
impl Server for AllHost {
    fn pids(&mut self) -> Result<Vec<Option<u32>>, Error> {
        Ok(vec![Some(1)])
    }

    fn owner_pid(&mut self, _: Owner) -> Result<Option<u32>, Error> {
        Ok(Some(1))
    }
}

#[cfg(test)]
impl<T: Send + 'static> Census<T> {
    /// A census that always clears, answering through `answer`.
    pub fn clearing(answer: impl FnMut(bool, T) + Send + 'static) -> Census<T> {
        let host = |_| X11Client::Host;
        Census::spawn(Limits::DEFAULT, || Ok(AllHost), host, answer).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// Where a gated census says it started, and where it waits for a go.
    type Gate = (mpsc::Sender<()>, Arc<Mutex<mpsc::Receiver<()>>>);

    /// A server whose clients are `pids`, failing when None. With `gate`, each census says it
    /// started and waits for a go.
    struct Fake {
        pids: Option<Vec<Option<u32>>>,
        gate: Option<Gate>,
        censuses: Arc<Mutex<usize>>,
    }

    impl Server for Fake {
        fn pids(&mut self) -> Result<Vec<Option<u32>>, Error> {
            if let Some((started, go)) = &self.gate {
                started.send(())?;
                go.lock().unwrap().recv()?;
            }
            *self.censuses.lock().unwrap() += 1;
            self.pids.clone().ok_or_else(|| "killed".into())
        }

        fn owner_pid(&mut self, _: Owner) -> Result<Option<u32>, Error> {
            Ok(Some(HOST))
        }
    }

    const HOST: u32 = 10;
    const FLATPAK: u32 = 20;

    fn place(pid: Option<u32>) -> X11Client {
        match pid {
            Some(HOST) => X11Client::Host,
            Some(FLATPAK) => X11Client::Sandboxed,
            _ => X11Client::Unplaced,
        }
    }

    fn fake(pids: Option<Vec<Option<u32>>>) -> Fake {
        Fake {
            pids,
            gate: None,
            censuses: Arc::default(),
        }
    }

    type Answers<T = u32> = mpsc::Receiver<(bool, T)>;

    const ROOMY: Limits = Limits {
        parked: 1000,
        wait: Duration::from_secs(60),
    };

    fn spawn_with<T: Send + 'static>(
        limits: Limits,
        connect: impl FnMut() -> Result<Fake, Error> + Send + 'static,
    ) -> (Census<T>, Answers<T>) {
        let (tx, rx) = mpsc::channel();
        let census = Census::spawn(limits, connect, place, move |clears, then| {
            let _ = tx.send((clears, then));
        })
        .unwrap();
        (census, rx)
    }

    fn spawn(
        connect: impl FnMut() -> Result<Fake, Error> + Send + 'static,
    ) -> (Census<u32>, Answers) {
        spawn_with(ROOMY, connect)
    }

    /// A gated server, the census start signal and the go.
    fn gated() -> (
        impl FnMut() -> Result<Fake, Error> + Send + 'static,
        mpsc::Receiver<()>,
        mpsc::Sender<()>,
    ) {
        let (started_tx, started) = mpsc::channel();
        let (go, gate) = mpsc::channel();
        let gate = Arc::new(Mutex::new(gate));
        let connect = move || {
            Ok(Fake {
                pids: Some(vec![Some(HOST)]),
                gate: Some((started_tx.clone(), Arc::clone(&gate))),
                censuses: Arc::default(),
            })
        };
        (connect, started, go)
    }

    /// An ask that says when it is dropped.
    struct Probe(u32, mpsc::Sender<u32>);

    impl Drop for Probe {
        fn drop(&mut self) {
            let _ = self.1.send(self.0);
        }
    }

    fn next(answers: &Answers) -> (bool, u32) {
        answers.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    #[test]
    fn a_census_clears_only_while_every_client_is_a_host_process() {
        let (census, answers) = spawn(|| Ok(fake(Some(vec![Some(HOST), Some(FLATPAK)]))));
        census.ask(Owner::Clipboard, 1);
        assert_eq!(next(&answers), (false, 1), "a Flatpak is connected");
        let (census, answers) = spawn(|| Ok(fake(Some(vec![Some(HOST), None]))));
        census.ask(Owner::Clipboard, 2);
        assert_eq!(next(&answers), (false, 2), "a client with no pid");
        let (census, answers) = spawn(|| Ok(fake(Some(vec![Some(HOST)]))));
        census.ask(Owner::Clipboard, 3);
        assert_eq!(next(&answers), (true, 3));
    }

    #[test]
    fn asks_never_wait_for_a_slow_census_and_those_during_one_share_the_next() {
        let (started_tx, started) = mpsc::channel();
        let (go, gate) = mpsc::channel();
        let gate = Arc::new(Mutex::new(gate));
        let censuses = Arc::new(Mutex::new(0));
        let counted = Arc::clone(&censuses);
        let (census, answers) = spawn(move || {
            Ok(Fake {
                pids: Some(vec![Some(HOST)]),
                gate: Some((started_tx.clone(), Arc::clone(&gate))),
                censuses: Arc::clone(&counted),
            })
        });
        census.ask(Owner::Clipboard, 0);
        started.recv().unwrap();
        let asking = Instant::now();
        for n in 1..200 {
            census.ask(Owner::Clipboard, n);
        }
        assert!(
            asking.elapsed() < Duration::from_secs(1),
            "asking never waits"
        );
        assert!(answers.try_recv().is_err(), "no verdict before its census");
        go.send(()).unwrap();
        assert_eq!(next(&answers), (true, 0));
        started.recv().unwrap();
        go.send(()).unwrap();
        for n in 1..200 {
            assert_eq!(next(&answers), (true, n));
        }
        assert_eq!(
            *censuses.lock().unwrap(),
            2,
            "one census for the asks that waited"
        );
    }

    #[test]
    fn a_lost_connection_marks_and_is_made_again_after_a_backoff() {
        let connects = Arc::new(Mutex::new(0));
        let counted = Arc::clone(&connects);
        let (census, answers) = spawn(move || {
            let n = {
                let mut c = counted.lock().unwrap();
                *c += 1;
                *c
            };
            match n {
                1 => Ok(fake(None)),
                2 => Err("the server is restarting".into()),
                _ => Ok(fake(Some(vec![Some(HOST)]))),
            }
        });
        census.ask(Owner::Xdnd, 1);
        assert_eq!(next(&answers), (false, 1), "killed, and not back at once");
        census.ask(Owner::Xdnd, 2);
        assert_eq!(next(&answers), (false, 2), "inside the backoff");
        assert_eq!(
            *connects.lock().unwrap(),
            2,
            "no connection tried inside it"
        );
        std::thread::sleep(RETRY_FIRST * 2);
        census.ask(Owner::Xdnd, 3);
        assert_eq!(next(&answers), (true, 3), "connected again");
    }

    #[test]
    fn asks_past_the_cap_are_refused_at_once() {
        let (connect, started, go) = gated();
        let limits = Limits {
            parked: 3,
            wait: Duration::from_secs(60),
        };
        let (census, answers) = spawn_with(limits, connect);
        let (dropped_tx, dropped) = mpsc::channel();
        census.ask(Owner::Clipboard, Probe(1, dropped_tx.clone()));
        started.recv().unwrap();
        for n in 2..=4 {
            census.ask(Owner::Clipboard, Probe(n, dropped_tx.clone()));
        }
        assert_eq!(
            dropped.recv_timeout(Duration::from_secs(10)),
            Ok(4),
            "the fourth"
        );
        go.send(()).unwrap();
        let (clears, probe) = answers.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(clears && probe.0 == 1);
    }

    #[test]
    fn asks_a_stalled_census_holds_past_their_wait_are_refused() {
        let (connect, started, go) = gated();
        let limits = Limits {
            parked: 10,
            wait: Duration::from_millis(100),
        };
        let (census, answers) = spawn_with(limits, connect);
        let (dropped_tx, dropped) = mpsc::channel();
        census.ask(Owner::Clipboard, Probe(1, dropped_tx.clone()));
        started.recv().unwrap();
        census.ask(Owner::Clipboard, Probe(2, dropped_tx));
        let mut gone = [0; 2];
        for g in &mut gone {
            *g = dropped.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        gone.sort();
        assert_eq!(gone, [1, 2], "both dropped while the census stalls");
        go.send(()).unwrap();
        assert!(
            answers.recv_timeout(Duration::from_millis(500)).is_err(),
            "nothing answered late"
        );
    }
}
