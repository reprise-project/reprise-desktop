//! Links to each user's hand-over socket, `/run/user/<uid>/reprise-rdp/handover.sock`, whose
//! peer must run as that user: hand-overs go out with their sockets, viewer counts come back.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ffi::CString;
use std::future::Future;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream as StdStream;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::Duration;

use repriselogin::fdpass::{self, FdFrameReader};
use repriselogin::frame;
use repriselogin::handover::{HandOver, IntakeMessage, IntakeReport};
use tokio::io::Interest;
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::daemon::Input;
use crate::running::Running;

const RUNTIME: &str = "/run/user";
const DIR: &str = "reprise-rdp";
const SOCKET: &str = "handover.sock";
/// The wait before a hand-over is tried with the next server, and before a broken link is
/// reported lost, so a server that closes each connection is not opened in a loop.
const RETRY: Duration = Duration::from_millis(50);
/// The wait before a link that did not open is tried again.
const LINK_RETRY: Duration = Duration::from_millis(250);
/// How long a link is tried. Its session may have clients, which go uncounted without it.
const LINK_WITHIN: Duration = Duration::from_secs(30);
/// A link passes a viewer count on at most this often; meanwhile only the latest is kept.
pub const VIEWERS_EVERY: Duration = Duration::from_millis(250);
/// Reports a link may send within one `VIEWERS_EVERY`, and a server before it reports a hand-over
/// taken; one past it is dropped.
const MAX_REPORTS: u32 = 1024;

/// Whether `uid`'s hand-over server runs, which its unit's cgroup tells.
pub fn serving(uid: u32) -> bool {
    reprisebus::appslice::user_slice("", uid, Path::new("/sys/fs/cgroup"))
        .join("reprise-rdp-handover.service")
        .exists()
}

pub async fn open(uid: u32) -> io::Result<UnixStream> {
    open_at(&Path::new(RUNTIME).join(uid.to_string()), uid).await
}

/// [`open`] with `dir` for `/run/user/<uid>`. Both directories must be `uid`'s, writable by
/// nobody else and no symlinks; the socket must be `uid`'s, and so must its peer.
pub async fn open_at(dir: &Path, uid: u32) -> io::Result<UnixStream> {
    // On a thread of its own: a FUSE mount over the directory can hang the lookups and the
    // connect's permission check for good, and a caller's timeout then abandons that thread,
    // not the loop or the blocking pool.
    let Some(opening) = OPENING.hold(dir.to_owned()) else {
        let why = format!("an earlier open of {} still runs", dir.display());
        return Err(io::Error::new(io::ErrorKind::WouldBlock, why));
    };
    let (tx, rx) = oneshot::channel();
    let dir = dir.to_owned();
    std::thread::Builder::new().name("intake-open".into()).spawn(move || {
        let opened = socket_at(&dir, uid).and_then(|socket| connect_to(&socket));
        drop(opening);
        let _ = tx.send(opened);
    })?;
    own_peer(UnixStream::from_std(rx.await.map_err(io::Error::other)??)?, uid)
}

/// The runtime directories with an open still on its thread: a stalled one is abandoned with its
/// thread and fds, so a user can strand at most one.
static OPENING: LazyLock<Running<PathBuf>> = LazyLock::new(Running::default);

/// An `O_PATH` fd of `dir`'s hand-over socket after checking it and both directories.
fn socket_at(dir: &Path, uid: u32) -> io::Result<OwnedFd> {
    let runtime = open_owned(None, dir, libc::S_IFDIR, uid)?;
    let rdp = open_owned(Some(runtime.as_fd()), Path::new(DIR), libc::S_IFDIR, uid)?;
    open_owned(Some(rdp.as_fd()), Path::new(SOCKET), libc::S_IFSOCK, uid)
}

fn refused(why: String) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, why)
}

/// An `O_PATH` fd of `path`, which must be a `kind` owned by `uid` and, for a directory,
/// writable by nobody else. Below `at`, a symlink or a mount crossing anywhere is refused.
fn open_owned(
    at: Option<BorrowedFd<'_>>,
    path: &Path,
    kind: libc::mode_t,
    uid: u32,
) -> io::Result<OwnedFd> {
    let cpath = CString::new(path.as_os_str().as_bytes())?;
    let flags = libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let fd = match at {
        // SAFETY: `cpath` is a NUL-terminated string that outlives the call.
        None => unsafe { libc::openat(libc::AT_FDCWD, cpath.as_ptr(), flags) },
        Some(at) => {
            // SAFETY: `open_how` is a plain C struct; all zeroes is a valid value.
            let mut how: libc::open_how = unsafe { std::mem::zeroed() };
            how.flags = flags as u64;
            how.resolve = libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_XDEV;
            // SAFETY: `cpath` and `how` outlive the call, and `how`'s size is passed with it.
            let fd = unsafe {
                libc::syscall(
                    libc::SYS_openat2,
                    at.as_raw_fd(),
                    cpath.as_ptr(),
                    &how,
                    std::mem::size_of::<libc::open_how>(),
                )
            };
            fd as libc::c_int
        }
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the open just returned this fd, and nothing else owns it.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    // SAFETY: `libc::stat` is a plain C struct; all zeroes is a valid value.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `fd` is open and `st` outlives the call.
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let shared = kind == libc::S_IFDIR && st.st_mode & 0o022 != 0;
    if st.st_mode & libc::S_IFMT != kind || st.st_uid != uid || shared {
        return Err(refused(format!("{} is not uid {uid}'s alone", path.display())));
    }
    Ok(fd)
}

/// Connects to the socket `socket` names through its `/proc/self/fd` link, which resolves to
/// that inode with no further lookup.
fn connect_to(socket: &OwnedFd) -> io::Result<StdStream> {
    let path = PathBuf::from(format!("/proc/self/fd/{}", socket.as_raw_fd()));
    connect(&path)
}

/// Connects to `path`. The socket is non-blocking from the start, so a listener with a full
/// backlog refuses rather than holds the thread.
fn connect(path: &Path) -> io::Result<StdStream> {
    // SAFETY: `sockaddr_un` is a plain C struct; all zeroes is a valid value.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() >= addr.sun_path.len() || bytes.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (to, &from) in addr.sun_path.iter_mut().zip(bytes) {
        *to = from as libc::c_char;
    }
    let kind = libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC;
    // SAFETY: socket has no preconditions.
    let fd = unsafe { libc::socket(libc::AF_UNIX, kind, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call just returned this fd, and nothing else owns it.
    let stream = StdStream::from(unsafe { OwnedFd::from_raw_fd(fd) });
    let len = std::mem::size_of::<libc::sa_family_t>() + bytes.len() + 1;
    // SAFETY: `addr` outlives the call and `len` is within it.
    let r = unsafe {
        libc::connect(stream.as_raw_fd(), (&raw const addr).cast(), len as libc::socklen_t)
    };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(stream)
}

/// `stream`, unless its peer runs as another than `uid`.
fn own_peer(stream: UnixStream, uid: u32) -> io::Result<UnixStream> {
    match stream.peer_cred()?.uid() {
        peer if peer == uid => Ok(stream),
        peer => Err(refused(format!("the hand-over socket's peer is uid {peer}"))),
    }
}

/// Connects to a uid's server; production passes [`open`].
pub type Opener = Rc<dyn Fn(u32) -> Pin<Box<dyn Future<Output = io::Result<UnixStream>>>>>;

/// Follows each uid's viewer count over one link, and gives each hand-over a connection of its
/// own, which is the uid's link from when its server took it. In tasks of the current `LocalSet`.
#[derive(Clone)]
pub struct Links {
    state: Rc<RefCell<State>>,
    input: mpsc::Sender<Input>,
    open: Opener,
}

#[derive(Default)]
struct State {
    links: HashMap<u32, Link>,
    /// The hand-overs no server has taken yet, by conn.
    forwards: HashMap<u64, AbortHandle>,
}

struct Link {
    /// Its server has reported, and the link has not broken since.
    up: bool,
    task: AbortHandle,
}

impl Links {
    pub fn new(input: mpsc::Sender<Input>, open: Opener) -> Links {
        Links { state: Rc::default(), input, open }
    }

    /// Opens `uid`'s link, trying for [`LINK_WITHIN`]; answered once by `IntakeOpen` after the
    /// server's first report or by `IntakeLost`, and at once by `IntakeOpen` when the link is up.
    pub fn open(&self, uid: u32) {
        let links = self.clone();
        let mut st = self.state.borrow_mut();
        match st.links.get(&uid) {
            None => {
                let task = tokio::task::spawn_local(links.follow(uid)).abort_handle();
                st.links.insert(uid, Link { up: false, task });
            }
            Some(Link { up: true, .. }) => {
                tokio::task::spawn_local(async move {
                    // A link that breaks before this runs sends its IntakeLost, the answer.
                    if links.state.borrow().links.get(&uid).is_some_and(|l| l.up) {
                        let _ = links.input.send(Input::IntakeOpen { uid }).await;
                    }
                });
            }
            Some(_) => {}
        }
    }

    /// Hands `handover` with `fd` to `uid`'s server or a later one, until [`Links::drop_conn`];
    /// answered by `Forwarded`. False, closing `fd`, when it doesn't fit a frame.
    pub fn forward(&self, uid: u32, conn: u64, fd: OwnedFd, handover: Box<HandOver>) -> bool {
        let frame = match frame::encode(&IntakeMessage::HandOver(handover)) {
            Ok(frame) => frame,
            Err(e) => {
                log::warn!("the hand-over of conn {conn}: {e}");
                return false;
            }
        };
        let links = self.clone();
        let task = tokio::task::spawn_local(async move {
            let mut level = log::Level::Info;
            let server = loop {
                match links.hand_over(uid, conn, &frame, fd.as_fd()).await {
                    Ok(server) => break server,
                    Err(e) => log::log!(
                        level,
                        "uid {uid}'s hand-over server left conn {conn} untaken ({e}); \
                         trying the next"
                    ),
                }
                level = log::Level::Debug;
                tokio::time::sleep(RETRY).await;
            };
            drop((frame, fd));
            links.taken(uid, conn, server).await;
        });
        self.state.borrow_mut().forwards.insert(conn, task.abort_handle());
        true
    }

    /// Closes its socket, unless a server took it.
    pub fn drop_conn(&self, conn: u64) {
        if let Some(task) = self.state.borrow_mut().forwards.remove(&conn) {
            task.abort();
        }
    }

    /// None reports itself lost.
    pub fn close_all_but(&self, keep: &BTreeSet<u32>) {
        self.state.borrow_mut().links.retain(|uid, link| {
            let kept = keep.contains(uid);
            if !kept {
                link.task.abort();
            }
            kept
        });
    }

    async fn follow(self, uid: u32) {
        let until = Instant::now() + LINK_WITHIN;
        let server = loop {
            let tried = tokio::time::timeout_at(until, self.connect(uid)).await;
            match tried.unwrap_or_else(|e| Err(e.into())) {
                Ok(server) => break server,
                Err(e) if Instant::now() + LINK_RETRY >= until => {
                    log::warn!("uid {uid}'s hand-over socket: {e}");
                    return self.lost(uid).await;
                }
                Err(_) => tokio::time::sleep(LINK_RETRY).await,
            }
        };
        self.set_up(uid, true);
        self.serve(uid, server).await;
    }

    /// `server` took `conn`, so it counts the session's clients from here on: its connection
    /// takes the place of `uid`'s link, which may lead to a server that is gone.
    async fn taken(&self, uid: u32, conn: u64, server: Server) {
        let older = {
            let mut st = self.state.borrow_mut();
            let task = st.forwards.remove(&conn).expect("drop_conn aborts the task it takes out");
            st.links.insert(uid, Link { up: true, task })
        };
        if let Some(older) = older {
            older.task.abort();
        }
        if self.input.send(Input::Forwarded { conn, ok: true }).await.is_ok() {
            self.serve(uid, server).await;
        }
    }

    /// Passes `server`'s counts on until its link breaks.
    async fn serve(&self, uid: u32, server: Server) {
        let count = server.count;
        if self.input.send(Input::IntakeOpen { uid }).await.is_ok()
            && self.input.send(Input::Viewers { uid, count }).await.is_ok()
            && let Err(e) = relay(uid, server, &self.input).await
        {
            log::warn!("dropped uid {uid}'s hand-over link: {e}");
        }
        self.set_up(uid, false);
        tokio::time::sleep(RETRY).await;
        self.lost(uid).await;
    }

    fn set_up(&self, uid: u32, up: bool) {
        if let Some(link) = self.state.borrow_mut().links.get_mut(&uid) {
            link.up = up;
        }
    }

    async fn lost(&self, uid: u32) {
        self.state.borrow_mut().links.remove(&uid);
        let _ = self.input.send(Input::IntakeLost { uid }).await;
    }

    /// Done once the server reports, as a connect alone proves nothing: systemd holds the socket
    /// while the server is down or restarting.
    async fn connect(&self, uid: u32) -> io::Result<Server> {
        let stream = (self.open)(uid).await?;
        let mut server = Server { stream, reader: FdFrameReader::new(), count: 0 };
        match server.next().await? {
            IntakeReport::Viewers { count } => server.count = count,
            IntakeReport::Took { conn } => {
                return Err(io::Error::other(format!("conn {conn} reported taken on a new link")));
            }
        }
        Ok(server)
    }

    /// Done once the server reports it took `conn`.
    async fn hand_over(
        &self,
        uid: u32,
        conn: u64,
        frame: &[u8],
        fd: BorrowedFd<'_>,
    ) -> io::Result<Server> {
        let mut server = self.connect(uid).await?;
        send_with_fd(&server.stream, frame, fd).await?;
        for _ in 0..MAX_REPORTS {
            match server.next().await? {
                IntakeReport::Took { conn: took } if took == conn => return Ok(server),
                IntakeReport::Took { .. } => {}
                IntakeReport::Viewers { count } => server.count = count,
            }
        }
        Err(io::Error::other(format!("{MAX_REPORTS} reports and none that it took it")))
    }
}

/// A connection to a hand-over server that has reported.
struct Server {
    stream: UnixStream,
    reader: FdFrameReader,
    /// The viewer count it reported last.
    count: u32,
}

impl Server {
    async fn next(&mut self) -> io::Result<IntakeReport> {
        let Server { stream, reader, .. } = self;
        loop {
            if let Some((body, fd)) = reader.next().map_err(io::Error::other)? {
                if fd.is_some() {
                    return Err(io::Error::other("a socket came with a report"));
                }
                return frame::decode(&body).map_err(io::Error::other);
            }
            stream.readable().await?;
            match stream.try_io(Interest::READABLE, || reader.read_from(stream.as_fd())) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                // A socket that stays readable never makes this task wait, so each read spends
                // from its budget to let the daemon's other tasks run.
                Ok(_) => tokio::task::consume_budget().await,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
        }
    }
}

/// Passes the counts after `server`'s first on until its link breaks: the latest, at most one
/// each [`VIEWERS_EVERY`], and the one held at the end.
async fn relay(uid: u32, mut server: Server, input: &mpsc::Sender<Input>) -> io::Result<()> {
    let mut held = None;
    let mut next = Instant::now() + VIEWERS_EVERY;
    let (mut left, mut window) = (MAX_REPORTS, next);
    let ended = loop {
        tokio::select! {
            biased;
            () = tokio::time::sleep_until(next), if held.is_some() => {
                if let Some(count) = held.take()
                    && input.send(Input::Viewers { uid, count }).await.is_err()
                {
                    return Ok(());
                }
                next = Instant::now() + VIEWERS_EVERY;
            }
            report = server.next() => {
                let now = Instant::now();
                if now >= window {
                    (left, window) = (MAX_REPORTS, now + VIEWERS_EVERY);
                }
                match report {
                    Ok(_) if left == 0 => {
                        break Err(io::Error::other(format!(
                            "more than {MAX_REPORTS} reports within {VIEWERS_EVERY:?}"
                        )));
                    }
                    Ok(IntakeReport::Viewers { count }) => held = Some(count),
                    Ok(IntakeReport::Took { .. }) => {}
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break Ok(()),
                    Err(e) => break Err(e),
                }
                left -= 1;
            }
        }
    };
    if let Some(count) = held {
        let _ = input.send(Input::Viewers { uid, count }).await;
    }
    ended
}

/// Writes `frame` with `fd` on its first `sendmsg`.
async fn send_with_fd(stream: &UnixStream, frame: &[u8], fd: BorrowedFd<'_>) -> io::Result<()> {
    let mut sent = 0;
    while sent < frame.len() {
        stream.writable().await?;
        let pass = (sent == 0).then_some(fd);
        let rest = &frame[sent..];
        match stream.try_io(Interest::WRITABLE, || fdpass::send(stream.as_fd(), rest, pass)) {
            Ok(n) => sent += n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::Cell;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::os::unix::fs::{PermissionsExt, symlink};

    use repriselogin::handover::{Cipher, DirectionKeys, TlsState, TlsVersion};
    use tokio::net::UnixListener;
    use tokio::sync::mpsc::Receiver;
    use zeroize::Zeroizing;

    use super::*;
    use crate::daemon::HANDOVER_DEADLINE;
    use crate::ipc;

    pub(crate) const WAIT: Duration = Duration::from_secs(60);

    pub(crate) fn hand_over(conn: u64) -> HandOver {
        let keys = || DirectionKeys {
            seq: 1,
            key: Zeroizing::new(vec![7; 16]),
            iv: Zeroizing::new(vec![9; 12]),
            secret: None,
        };
        HandOver {
            conn,
            user: "anna".into(),
            peer: "192.0.2.1:50000".parse().unwrap(),
            security: 1,
            steps: Vec::new(),
            tls: TlsState {
                version: TlsVersion::Tls12,
                cipher: Cipher::Aes128Gcm,
                tx: keys(),
                rx: keys(),
                record_limit: 1 << 24,
            },
        }
    }

    /// A pipe's read end, and its write end, which sees EPIPE once every read end closes.
    pub(crate) fn watched_pipe() -> (OwnedFd, io::PipeWriter) {
        let (r, w) = io::pipe().unwrap();
        (r.into(), w)
    }

    pub(crate) fn assert_closed(w: &mut io::PipeWriter) {
        let e = w.write(b"x").unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::EPIPE), "the read end is open");
    }

    pub(crate) fn own_uid() -> u32 {
        rustix::process::getuid().as_raw()
    }

    /// A stand-in for `/run/user/<uid>` with `reprise-rdp/handover.sock` listening.
    fn runtime_dir() -> (tempfile::TempDir, UnixListener) {
        let dir = tempfile::tempdir().unwrap();
        let rdp = dir.path().join(DIR);
        std::fs::create_dir(&rdp).unwrap();
        std::fs::set_permissions(&rdp, std::fs::Permissions::from_mode(0o700)).unwrap();
        let listener = UnixListener::bind(rdp.join(SOCKET)).unwrap();
        (dir, listener)
    }

    fn mode(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[tokio::test]
    async fn intake_refuses_a_socket_not_owned_by_the_user() {
        let (dir, _l) = runtime_dir();
        assert!(open_at(dir.path(), own_uid()).await.is_ok());
        let e = open_at(dir.path(), own_uid() + 1).await.unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{e}");

        mode(dir.path(), 0o777);
        let e = open_at(dir.path(), own_uid()).await.unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{e}");
        mode(dir.path(), 0o700);

        let rdp = dir.path().join(DIR);
        mode(&rdp, 0o770);
        let e = open_at(dir.path(), own_uid()).await.unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{e}");
        mode(&rdp, 0o700);

        let (elsewhere, _l2) = runtime_dir();
        let linked = tempfile::tempdir().unwrap();
        mode(linked.path(), 0o700);
        symlink(elsewhere.path().join(DIR), linked.path().join(DIR)).unwrap();
        assert!(
            open_at(linked.path(), own_uid()).await.is_err(),
            "reprise-rdp as a symlink is refused"
        );

        let plain = tempfile::tempdir().unwrap();
        mode(plain.path(), 0o700);
        std::fs::create_dir(plain.path().join(DIR)).unwrap();
        mode(&plain.path().join(DIR), 0o700);
        std::fs::write(plain.path().join(DIR).join(SOCKET), b"").unwrap();
        let e = open_at(plain.path(), own_uid()).await.unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{e}");

        let (other, other_l) = runtime_dir();
        let socket = plain.path().join(DIR).join(SOCKET);
        std::fs::remove_file(&socket).unwrap();
        symlink(other.path().join(DIR).join(SOCKET), &socket).unwrap();
        assert!(
            open_at(plain.path(), own_uid()).await.is_err(),
            "handover.sock as a symlink is refused"
        );
        no_connection(&other_l).await;

        let root = std::fs::File::open("/").unwrap();
        let mounted = open_owned(Some(root.as_fd()), Path::new("proc"), libc::S_IFDIR, 0);
        assert_eq!(mounted.unwrap_err().raw_os_error(), Some(libc::EXDEV), "a mount is refused");
    }

    async fn no_connection(listener: &UnixListener) {
        let got = tokio::time::timeout(Duration::from_millis(200), listener.accept()).await;
        assert!(got.is_err(), "nothing connects to the other socket");
    }

    #[tokio::test]
    async fn a_socket_swapped_for_a_symlink_after_its_check_is_not_followed() {
        let (dir, checked) = runtime_dir();
        let (other, other_l) = runtime_dir();
        let socket = socket_at(dir.path(), own_uid()).unwrap();
        let path = dir.path().join(DIR).join(SOCKET);
        std::fs::rename(&path, dir.path().join(DIR).join("moved.sock")).unwrap();
        symlink(other.path().join(DIR).join(SOCKET), &path).unwrap();
        let _stream = connect_to(&socket).unwrap();
        let reached = tokio::time::timeout(WAIT, checked.accept()).await;
        assert!(reached.is_ok(), "the checked socket is the one reached");
        no_connection(&other_l).await;
    }

    #[tokio::test]
    async fn an_intake_peer_of_another_uid_is_refused() {
        let (dir, _l) = runtime_dir();
        let path = dir.path().join(DIR).join(SOCKET);
        let peer = |uid| own_peer(UnixStream::from_std(connect(&path).unwrap()).unwrap(), uid);
        assert!(peer(own_uid()).is_ok());
        let e = peer(own_uid() + 1).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{e}");
    }

    #[tokio::test]
    async fn a_second_open_of_a_directory_is_refused_while_one_runs() {
        let (dir, _l) = runtime_dir();
        let held = OPENING.hold(dir.path().to_owned()).unwrap();
        let e = open_at(dir.path(), own_uid()).await.unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::WouldBlock, "{e}");
        drop(held);
        assert!(open_at(dir.path(), own_uid()).await.is_ok());
        assert!(open_at(dir.path(), own_uid()).await.is_ok(), "a finished open leaves no mark");
    }

    #[tokio::test]
    async fn the_intake_connects_while_the_loop_is_busy() {
        let dir = tempfile::tempdir().unwrap();
        let rdp = dir.path().join(DIR);
        std::fs::create_dir(&rdp).unwrap();
        mode(&rdp, 0o700);
        let listener = std::os::unix::net::UnixListener::bind(rdp.join(SOCKET)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let at = dir.path().to_owned();
        let opening = tokio::spawn(async move { open_at(&at, own_uid()).await });
        tokio::task::yield_now().await;
        let busy_until = std::time::Instant::now() + WAIT;
        let reached = loop {
            match listener.accept() {
                Ok(_) => break true,
                Err(_) if std::time::Instant::now() >= busy_until => break false,
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        };
        assert!(reached, "the connect is made off the loop's thread");
        assert!(opening.await.unwrap().is_ok());
    }

    pub(crate) async fn next(rx: &mut Receiver<Input>) -> Input {
        tokio::time::timeout(WAIT, rx.recv())
            .await
            .expect("an input in time")
            .expect("the channel is open")
    }

    fn links_at(dir: &Path) -> (Links, Receiver<Input>) {
        let (tx, rx) = mpsc::channel(ipc::QUEUE);
        let dir = dir.to_path_buf();
        let open: Opener = Rc::new(move |uid| {
            let dir = dir.clone();
            Box::pin(async move { open_at(&dir, uid).await })
        });
        (Links::new(tx, open), rx)
    }

    type Ends = Rc<RefCell<Vec<UnixStream>>>;

    /// Links to servers that report `first` as they accept; their ends are kept in the list.
    fn paired_links(first: Option<u32>) -> (Links, Receiver<Input>, Ends) {
        let (tx, rx) = mpsc::channel(ipc::QUEUE);
        let ends = Ends::default();
        let kept = ends.clone();
        let open: Opener = Rc::new(move |_uid| {
            let (ours, end) = UnixStream::pair().unwrap();
            let kept = kept.clone();
            Box::pin(async move {
                if let Some(count) = first {
                    report(&end, count).await;
                }
                kept.borrow_mut().push(end);
                Ok(ours)
            })
        });
        (Links::new(tx, open), rx, ends)
    }

    async fn report(stream: &UnixStream, count: u32) {
        send_report(stream, &IntakeReport::Viewers { count }).await;
    }

    async fn took(stream: &UnixStream, conn: u64) {
        send_report(stream, &IntakeReport::Took { conn }).await;
    }

    async fn send_report(stream: &UnixStream, report: &IntakeReport) {
        let frame = frame::encode(report).unwrap();
        stream.writable().await.unwrap();
        assert_eq!(stream.try_write(&frame).unwrap(), frame.len());
    }

    async fn read_hand_over(rdp: &UnixStream) -> (HandOver, Option<OwnedFd>) {
        let mut reader = FdFrameReader::new();
        let (body, fd) = loop {
            if let Some(got) = reader.next().unwrap() {
                break got;
            }
            tokio::time::timeout(WAIT, rdp.readable()).await.expect("a hand-over in time").unwrap();
            let read = rdp.try_io(Interest::READABLE, || reader.read_from(rdp.as_fd()));
            match read {
                Ok(n) => assert_ne!(n, 0, "the link stays open"),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(e) => panic!("{e}"),
            }
        };
        let IntakeMessage::HandOver(got) = frame::decode(&body).unwrap();
        (*got, fd)
    }

    #[tokio::test(start_paused = true)]
    async fn a_link_passes_on_its_latest_viewer_count_at_most_every_viewers_every() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let (links, mut rx, ends) = paired_links(Some(0));
                let uid = own_uid();
                links.open(uid);
                opened(&mut rx, uid).await;
                let rdp = ends.borrow_mut().remove(0);
                let mut flips = Vec::new();
                for count in (0..400).map(|n| 1 - n % 2).chain([3]) {
                    flips.extend_from_slice(
                        &frame::encode(&IntakeReport::Viewers { count }).unwrap(),
                    );
                }
                let rdp = Rc::new(rdp);
                let writer = rdp.clone();
                tokio::task::spawn_local(async move {
                    let mut sent = 0;
                    while sent < flips.len() {
                        writer.writable().await.unwrap();
                        match writer.try_write(&flips[sent..]) {
                            Ok(n) => sent += n,
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                            Err(e) => panic!("{e}"),
                        }
                    }
                });
                let mut got = Vec::new();
                let until = tokio::time::Instant::now() + VIEWERS_EVERY * 3;
                while let Ok(Some(input)) = tokio::time::timeout_at(until, rx.recv()).await {
                    got.push(input);
                }
                assert!(got.len() <= 3, "{} inputs: {got:?}", got.len());
                assert_eq!(got.last(), Some(&Input::Viewers { uid, count: 3 }));

                report(&rdp, 1).await;
                report(&rdp, 0).await;
                drop(Rc::try_unwrap(rdp).expect("the writer is done"));
                let mut got = Vec::new();
                while let Ok(Some(input)) = tokio::time::timeout(WAIT, rx.recv()).await {
                    got.push(input);
                    if got.last() == Some(&Input::IntakeLost { uid }) {
                        break;
                    }
                }
                assert_eq!(
                    got[got.len() - 2..],
                    [Input::Viewers { uid, count: 0 }, Input::IntakeLost { uid }],
                    "the count held when the link drops goes first"
                );
            })
            .await;
    }

    #[tokio::test]
    async fn a_link_opens_with_its_servers_first_report_and_answers_again_while_it_is_up() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let (dir, listener) = runtime_dir();
                let (links, mut rx) = links_at(dir.path());
                let uid = own_uid();
                links.open(uid);
                let (rdp, _) = listener.accept().await.unwrap();
                nothing_within(&mut rx, Duration::from_millis(100)).await;
                report(&rdp, 2).await;
                assert_eq!(next(&mut rx).await, Input::IntakeOpen { uid });
                assert_eq!(next(&mut rx).await, Input::Viewers { uid, count: 2 });
                links.open(uid);
                assert_eq!(next(&mut rx).await, Input::IntakeOpen { uid });
                drop(rdp);
                assert_eq!(next(&mut rx).await, Input::IntakeLost { uid });
            })
            .await;
    }

    async fn opened(rx: &mut Receiver<Input>, uid: u32) {
        assert_eq!(next(rx).await, Input::IntakeOpen { uid });
        assert_eq!(next(rx).await, Input::Viewers { uid, count: 0 });
    }

    pub(crate) async fn nothing_within(rx: &mut Receiver<Input>, wait: Duration) {
        if let Ok(got) = tokio::time::timeout(wait, rx.recv()).await {
            panic!("no input was due, got {got:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_forward_dropped_at_its_deadline_closes_its_socket() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let (links, mut rx, _ends) = paired_links(None);
                let (pipe, mut dropped) = watched_pipe();
                assert!(links.forward(own_uid(), 1, pipe, Box::new(hand_over(1))));
                let (pipe, mut held) = watched_pipe();
                assert!(links.forward(own_uid(), 2, pipe, Box::new(hand_over(2))));
                nothing_within(&mut rx, Duration::from_millis(100)).await;

                links.drop_conn(1);
                nothing_within(&mut rx, Duration::from_millis(100)).await;
                assert_closed(&mut dropped);
                assert!(held.write(b"x").is_ok(), "the other one still waits for its server");
            })
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn an_open_asked_as_its_link_drops_is_answered_lost_only() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let (links, mut rx, ends) = paired_links(Some(0));
                let uid = own_uid();
                links.open(uid);
                opened(&mut rx, uid).await;
                ends.borrow_mut().clear();
                tokio::time::sleep(RETRY / 2).await;
                links.open(uid);
                assert_eq!(next(&mut rx).await, Input::IntakeLost { uid });
                nothing_within(&mut rx, Duration::from_millis(200)).await;
            })
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_link_that_does_not_open_is_tried_for_longer_than_a_login_waits_and_lost_once() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let (tx, rx) = mpsc::channel(ipc::QUEUE);
                let missing: Opener =
                    Rc::new(|_uid| Box::pin(async { Err(io::ErrorKind::NotFound.into()) }));
                let (silent, silent_rx, _ends) = paired_links(None);
                for (links, mut rx) in [(Links::new(tx, missing), rx), (silent, silent_rx)] {
                    let uid = own_uid();
                    let asked = Instant::now();
                    links.open(uid);
                    links.open(uid);
                    assert_eq!(rx.recv().await, Some(Input::IntakeLost { uid }));
                    assert!(
                        asked.elapsed() > 3 * HANDOVER_DEADLINE,
                        "a session whose clients are not counted may end under them"
                    );
                    nothing_within(&mut rx, LINK_WITHIN * 2).await;
                }
            })
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_server_that_closes_each_connection_gets_one_every_retry_at_most() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                for hands_over in [false, true] {
                    let (tx, mut rx) = mpsc::channel(ipc::QUEUE);
                    let opens = Rc::new(Cell::new(0));
                    let counted = opens.clone();
                    let open: Opener = Rc::new(move |_uid| {
                        counted.set(counted.get() + 1);
                        let (ours, end) = UnixStream::pair().unwrap();
                        Box::pin(async move {
                            report(&end, 1).await;
                            Ok(ours)
                        })
                    });
                    let links = Links::new(tx, open);
                    let uid = own_uid();
                    if hands_over {
                        let (pipe, _w) = watched_pipe();
                        assert!(links.forward(uid, 1, pipe, Box::new(hand_over(1))));
                    } else {
                        links.open(uid);
                    }
                    let until = Instant::now() + Duration::from_secs(1);
                    while let Ok(input) = tokio::time::timeout_at(until, rx.recv()).await {
                        if input == Some(Input::IntakeLost { uid }) {
                            links.open(uid);
                        }
                    }
                    assert!((15..=21).contains(&opens.get()), "{hands_over}: {}", opens.get());
                }
            })
            .await;
    }

    #[tokio::test]
    async fn a_link_opens_once_its_socket_is_there() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let dir = tempfile::tempdir().unwrap();
                let (links, mut rx) = links_at(dir.path());
                let uid = own_uid();
                links.open(uid);
                nothing_within(&mut rx, Duration::from_millis(300)).await;
                let rdp = dir.path().join(DIR);
                std::fs::create_dir(&rdp).unwrap();
                mode(&rdp, 0o700);
                let listener = UnixListener::bind(rdp.join(SOCKET)).unwrap();
                let (stream, _) = listener.accept().await.unwrap();
                report(&stream, 0).await;
                assert_eq!(next(&mut rx).await, Input::IntakeOpen { uid });
            })
            .await;
    }

    #[tokio::test]
    async fn closing_links_keeps_those_named() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let (links, mut rx, ends) = paired_links(Some(0));
                let uid = own_uid();
                for uid in [uid, uid + 1] {
                    links.open(uid);
                    opened(&mut rx, uid).await;
                }
                links.close_all_but(&BTreeSet::from([uid]));
                let kept = ends.borrow_mut().remove(0);
                report(&kept, 1).await;
                assert_eq!(next(&mut rx).await, Input::Viewers { uid, count: 1 });
                links.open(uid + 1);
                opened(&mut rx, uid + 1).await;
                assert_eq!(ends.borrow().len(), 2, "the closed link's uid gets a new one");
            })
            .await;
    }

    #[tokio::test]
    async fn a_hand_over_written_to_a_stopping_server_reaches_the_next_one() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let (dir, listener) = runtime_dir();
                let (links, mut rx) = links_at(dir.path());
                let uid = own_uid();
                let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
                let mut client = TcpStream::connect(tcp.local_addr().unwrap()).unwrap();
                let (server, _) = tcp.accept().unwrap();
                assert!(links.forward(uid, 9, server.into(), Box::new(hand_over(9))));
                let (stopping, _) = listener.accept().await.unwrap();
                report(&stopping, 1).await;
                let (_, fd) = read_hand_over(&stopping).await;
                drop(fd);
                report(&stopping, 0).await;
                drop(stopping);

                let (rdp, _) = tokio::time::timeout(WAIT, listener.accept())
                    .await
                    .expect("the next server is asked")
                    .unwrap();
                report(&rdp, 0).await;
                let (got, fd) = read_hand_over(&rdp).await;
                assert_eq!(got, hand_over(9));
                nothing_within(&mut rx, Duration::from_millis(100)).await;
                took(&rdp, 9).await;
                assert_eq!(next(&mut rx).await, Input::Forwarded { conn: 9, ok: true });
                opened(&mut rx, uid).await;
                let mut handed = TcpStream::from(fd.expect("the client's socket came along"));
                handed.write_all(b"hello").unwrap();
                let mut text = [0u8; 5];
                client.read_exact(&mut text).unwrap();
                assert_eq!(&text, b"hello");
            })
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn the_server_that_took_a_hand_over_counts_the_clients_from_then_on() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let (links, mut rx, ends) = paired_links(Some(0));
                let uid = own_uid();
                links.open(uid);
                opened(&mut rx, uid).await;
                let older = ends.borrow_mut().remove(0);
                let (pipe, _w) = watched_pipe();
                assert!(links.forward(uid, 9, pipe, Box::new(hand_over(9))));
                nothing_within(&mut rx, Duration::from_millis(100)).await;
                let rdp = ends.borrow_mut().remove(0);
                assert_eq!(read_hand_over(&rdp).await.0.conn, 9);
                took(&rdp, 9).await;
                assert_eq!(next(&mut rx).await, Input::Forwarded { conn: 9, ok: true });
                opened(&mut rx, uid).await;

                drop(older);
                report(&rdp, 1).await;
                assert_eq!(next(&mut rx).await, Input::Viewers { uid, count: 1 });
                nothing_within(&mut rx, RETRY * 4).await;
                drop(rdp);
                assert_eq!(next(&mut rx).await, Input::IntakeLost { uid });
            })
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_took_the_server_sent_before_its_link_broke_is_not_sent_again() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let (links, mut rx, ends) = paired_links(Some(0));
                let uid = own_uid();
                let (pipe, mut taken) = watched_pipe();
                assert!(links.forward(uid, 9, pipe, Box::new(hand_over(9))));
                nothing_within(&mut rx, Duration::from_millis(100)).await;
                let rdp = ends.borrow_mut().remove(0);
                assert_eq!(read_hand_over(&rdp).await.0.conn, 9);
                took(&rdp, 8).await;
                nothing_within(&mut rx, Duration::from_millis(100)).await;

                took(&rdp, 9).await;
                drop(rdp);
                assert_eq!(next(&mut rx).await, Input::Forwarded { conn: 9, ok: true });
                assert_closed(&mut taken);
                opened(&mut rx, uid).await;
                assert_eq!(next(&mut rx).await, Input::IntakeLost { uid });
                assert!(ends.borrow().is_empty(), "no other server is asked");
            })
            .await;
    }

    #[test]
    fn a_report_flood_does_not_starve_the_loop() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let (ours, theirs) = StdStream::pair().unwrap();
        ours.set_nonblocking(true).unwrap();
        let took = frame::encode(&IntakeReport::Took { conn: 0 }).unwrap();
        let block = took.repeat(16384 / took.len());
        let stop = Arc::new(AtomicBool::new(false));
        let flooding = stop.clone();
        let writer = std::thread::spawn(move || {
            let mut theirs = theirs;
            while !flooding.load(Ordering::Relaxed) && theirs.write_all(&block).is_ok() {}
        });
        let (tick, ticks) = std::sync::mpsc::channel();
        let daemon = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            let local = tokio::task::LocalSet::new();
            local.block_on(&rt, async move {
                tokio::task::spawn_local(async move {
                    loop {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                        if tick.send(()).is_err() {
                            break;
                        }
                    }
                });
                let stream = UnixStream::from_std(ours).unwrap();
                let mut server = Server { stream, reader: FdFrameReader::new(), count: 0 };
                while server.next().await.is_ok() {}
            });
        });
        // A starved loop never ticks; a busy machine only ticks late, so wait for a few ticks
        // instead of timing the gaps between them or counting them in a fixed time.
        let until = std::time::Instant::now() + Duration::from_secs(30);
        let mut ticked = 0;
        while ticked < 3 {
            let Some(left) = until.checked_duration_since(std::time::Instant::now()) else {
                break;
            };
            if ticks.recv_timeout(left).is_ok() {
                ticked += 1;
            }
        }
        stop.store(true, Ordering::Relaxed);
        writer.join().unwrap();
        drop(ticks);
        daemon.join().expect("the reads end at the server's hang-up");
        assert_eq!(ticked, 3, "the loop ticks 3 times within 30 s while the server floods");
    }

    #[tokio::test(start_paused = true)]
    async fn a_server_past_max_reports_is_dropped() {
        let (ours, theirs) = StdStream::pair().unwrap();
        ours.set_nonblocking(true).unwrap();
        let took = frame::encode(&IntakeReport::Took { conn: 0 }).unwrap();
        let flood = took.repeat(MAX_REPORTS as usize);
        (&theirs).write_all(&flood).unwrap();
        let stream = UnixStream::from_std(ours).unwrap();
        let (tx, _rx) = mpsc::channel(ipc::QUEUE);
        let server = Server { stream, reader: FdFrameReader::new(), count: 0 };
        let mut relayed = std::pin::pin!(relay(1, server, &tx));
        let first = tokio::time::timeout(Duration::from_millis(100), &mut relayed).await;
        assert!(first.is_err(), "{MAX_REPORTS} reports within {VIEWERS_EVERY:?} keep the link");
        (&theirs).write_all(&took).unwrap();
        let relayed = tokio::time::timeout(WAIT, relayed).await.expect("dropped at once");
        assert!(relayed.is_err(), "one report more drops the link");

        let (links, _rx, ends) = paired_links(Some(0));
        let (pipe, _w) = watched_pipe();
        let handing = links.hand_over(1, 9, b"a hand-over", pipe.as_fd());
        let flooding = async {
            while ends.borrow().is_empty() {
                tokio::task::yield_now().await;
            }
            let end = ends.borrow_mut().remove(0);
            end.writable().await.unwrap();
            assert_eq!(end.try_write(&flood).unwrap(), flood.len());
            end
        };
        let (handed, _end) = tokio::join!(tokio::time::timeout(WAIT, handing), flooding);
        assert!(handed.expect("given up at once").is_err(), "none of them says it took conn 9");
    }
}
