//! Test support: a private bus daemon and connections to it.

use crate::view::View;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};
use zbus::ObjectPath;
use zbus::connection::Builder;
use zbus::names::OwnedUniqueName;
use zbus::object_server::Interface;

/// A test that sees a child killed starts one that would live longer than this.
pub const CEILING: Duration = Duration::from_secs(60);

/// Polls `done` every 5 ms until it holds; fails the test naming `what` after [`CEILING`].
#[track_caller]
pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + CEILING;
    while !done() {
        assert!(Instant::now() < end, "{what} within {CEILING:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The shortest of five runs of `f`: a wait inside it lengthens each, a busy machine hardly all.
pub fn quickest(mut f: impl FnMut()) -> Duration {
    let mut timed = || {
        let start = Instant::now();
        f();
        start.elapsed()
    };
    (0..5).map(|_| timed()).min().unwrap()
}

/// The calling thread's CPU time, which a busy host does not stretch the way it does wall time.
pub fn thread_cpu_time() -> Duration {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `t` is a valid timespec to write to.
    let r = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    assert_eq!(r, 0);
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

/// [`until`] in async code.
pub async fn until_async(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + CEILING;
    while !done() {
        assert!(Instant::now() < end, "{what} within {CEILING:?}");
        async_io::Timer::after(Duration::from_millis(5)).await;
    }
}

/// An 8x4 JPEG, red left and blue right, of Orientation 6: shown 4x8 with red on top.
pub const TURNED: &[u8] = include_bytes!("../tests/fixtures/turned.jpg");

/// Exif's TIFF header, big-endian, with one entry: the Orientation `v`.
pub fn oriented(v: u8) -> Vec<u8> {
    [&b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0"[..], &[v, 0, 0, 0, 0, 0, 0]].concat()
}

/// Runs `body` under sh. A child writes it: another test's fork would inherit a write handle opened
/// here, and the exec fails with ETXTBSY.
#[track_caller]
pub fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    let write = r#"printf '#!/bin/sh\n%s\n' "$1" >"$2" && chmod 755 "$2""#;
    let written = Command::new("sh").args(["-c", write, "sh", body]).arg(&path).status();
    assert!(written.is_ok_and(|s| s.success()), "{} is written", path.display());
    path
}

/// A named pipe, which blocks its reader as a file on a drive that stopped answering does.
#[track_caller]
pub fn mkfifo(path: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `c` is a NUL-terminated path that outlives the call.
    let made = unsafe { libc::mkfifo(c.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}: {}", path.display(), std::io::Error::last_os_error());
}

/// Holds `home` on a job it gave up on, as a drive that stopped answering does, until the returned
/// sender sends or drops.
#[track_caller]
pub fn held(home: &reprisexdg::worker::Worker) -> std::sync::mpsc::Sender<()> {
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let held = home.send(move || gate.recv().ok());
    assert_eq!(held.wait(Duration::ZERO), None);
    go
}

/// Gets a message each time the bus at `address` tells a peer that a name it asked about has no
/// owner (`NameHasNoOwner`): a peer's lookup started after this call has then been answered so.
pub fn told_no_owner(address: &str) -> std::sync::mpsc::Receiver<()> {
    use futures_util::StreamExt;
    let (conn, mut seen) = zbus::block_on(async {
        let conn = connect(address).await;
        let seen = zbus::MessageStream::from(&conn);
        let errors =
            zbus::MatchRule::builder().msg_type(zbus::message::Type::Error).build().unwrap();
        let monitoring = zbus::fdo::MonitoringProxy::new(&conn).await.unwrap();
        monitoring.become_monitor(&[errors], 0).await.unwrap();
        (conn, seen)
    });
    let (tx, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _conn = conn;
        zbus::block_on(async {
            while let Some(Ok(m)) = seen.next().await {
                let name = m.header().error_name().map(|n| n.to_string());
                if name.as_deref() == Some("org.freedesktop.DBus.Error.NameHasNoOwner")
                    && tx.send(()).is_err()
                {
                    return;
                }
            }
        });
    });
    told
}

/// What this process logged from Info up since the first call, each `LEVEL message`. A process has
/// one logger, so a test that reads the log reads it here.
pub fn logged() -> Vec<String> {
    static LINES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    struct Lines;
    impl log::Log for Lines {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, r: &log::Record) {
            crate::mutex::lock(&LINES).push(format!("{} {}", r.level(), r.args()));
        }
        fn flush(&self) {}
    }
    if log::set_logger(&Lines).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    crate::mutex::lock(&LINES).clone()
}

/// Whether the caller lets polkit show a password box for this call.
pub fn may_ask(hdr: &zbus::message::Header<'_>) -> bool {
    hdr.primary().flags().contains(zbus::message::Flags::ALLOW_INTERACTIVE_AUTH)
}

/// ` (may ask)` where [`may_ask`] holds, for a fake's note of a call.
pub fn may_ask_mark(hdr: &zbus::message::Header<'_>) -> &'static str {
    if may_ask(hdr) { " (may ask)" } else { "" }
}

/// The reply timeout on a [`connect`] connection, so an unanswered call fails its test soon.
pub const REPLY: Duration = Duration::from_secs(10);

pub async fn connect(address: &str) -> zbus::Connection {
    Builder::address(address).method_timeout(REPLY).build().await.unwrap()
}

/// A [`connect`] connection that owns `name` once what `objects` adds is served.
pub async fn service(
    address: &str,
    name: &str,
    objects: impl FnOnce(Builder<'static>) -> Builder<'static>,
) -> zbus::Connection {
    let builder = Builder::address(address).method_timeout(REPLY).name(name.to_string());
    objects(builder).build().await.unwrap()
}

/// Serves `iface` at `path` and returns once `conn` answers calls to it: zbus drops a call that
/// arrives before its object server's task, started on first use, has subscribed. `tests/served.rs`
/// keeps tests off `ObjectServer::at`.
pub async fn serve<'p, P, I>(conn: &zbus::Connection, path: P, iface: I)
where
    P: TryInto<ObjectPath<'p>>,
    P::Error: std::fmt::Debug,
    I: Interface,
{
    serve_to(conn, conn, path, iface).await;
}

/// [`serve`] for `peer`'s calls; on a peer-to-peer connection, `peer` is its other end.
pub async fn serve_to<'p, P, I>(conn: &zbus::Connection, peer: &zbus::Connection, path: P, iface: I)
where
    P: TryInto<ObjectPath<'p>>,
    P::Error: std::fmt::Debug,
    I: Interface,
{
    let path = path.try_into().expect("an object path");
    let served = conn.object_server().at(&path, iface).await;
    assert!(matches!(served, Ok(None)), "{path} is served");
    let end = Instant::now() + REPLY;
    while !pinged(peer, conn.unique_name(), &path).await {
        assert!(Instant::now() < end, "{path} answers within {REPLY:?}");
    }
}

/// Whether a `Peer.Ping` from `peer` to `path` on `to` is answered within a short wait.
async fn pinged(
    peer: &zbus::Connection,
    to: Option<&OwnedUniqueName>,
    path: &ObjectPath<'_>,
) -> bool {
    let ping = peer.call_method(to, path, Some("org.freedesktop.DBus.Peer"), "Ping", &());
    matches!(crate::or_late(Duration::from_millis(50), ping).await, Some(Ok(_)))
}

/// The compositor of a logind session on the bus, whose view a test changes.
pub struct Compositor(pub zbus::Connection);

struct Seen(View);

#[zbus::interface(name = "reprise.View")]
impl Seen {
    #[zbus(property)]
    fn viewed(&self) -> bool {
        self.0.viewed
    }

    #[zbus(property)]
    fn locked(&self) -> bool {
        self.0.locked
    }
}

impl Compositor {
    pub async fn on(address: &str, session: &str, view: View) -> Compositor {
        let compositor = Compositor(connect(address).await);
        compositor.answer(view).await;
        compositor.0.request_name(crate::view::name(session).unwrap()).await.unwrap();
        compositor
    }

    /// Serves `view`, at first and after [`Self::hang_up`]; nothing is signalled.
    pub async fn answer(&self, view: View) {
        serve(&self.0, crate::view::PATH, Seen(view)).await;
    }

    pub async fn show(&self, to: View) {
        let server = self.0.object_server();
        let seen = server.interface::<_, Seen>(crate::view::PATH).await.unwrap();
        let was = std::mem::replace(&mut seen.get_mut().await.0, to);
        let (now, emitter) = (seen.get().await, seen.signal_emitter());
        if was.viewed != to.viewed {
            now.viewed_changed(emitter).await.unwrap();
        }
        if was.locked != to.locked {
            now.locked_changed(emitter).await.unwrap();
        }
    }

    pub async fn hang_up(&self) {
        self.0.object_server().remove::<Seen, _>(crate::view::PATH).await.unwrap();
    }
}

/// A `dbus-daemon`, its address, and the folder of its socket. Drop kills the daemon, which then
/// leaves its socket behind, and removes the folder.
pub struct Bus(Child, pub String, PathBuf);

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.2);
    }
}

/// A new session bus of the test's own.
#[track_caller]
pub fn bus() -> Bus {
    spawn(Services::Session)
}

/// A [`bus`] that starts no service: [`bus`] reads this machine's session service files, so a
/// call to a name one of them covers starts the real service.
#[track_caller]
pub fn bus_with_no_services() -> Bus {
    spawn(Services::None)
}

/// A [`bus`] that starts only the services the `.service` files in `dir` describe.
#[track_caller]
pub fn bus_with_services_in(dir: &Path) -> Bus {
    spawn(Services::In(dir))
}

const NO_SERVICES: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

/// [`NO_SERVICES`] in the test binary's session folder ([`crate::testsession`]), written once.
fn no_services() -> &'static Path {
    static FILE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    FILE.get_or_init(|| {
        let file = crate::testsession::dir().join("no-services.conf");
        std::fs::create_dir_all(crate::testsession::dir()).unwrap();
        std::fs::write(&file, NO_SERVICES).unwrap();
        file
    })
}

enum Services<'a> {
    Session,
    None,
    In(&'a Path),
}

pub(crate) const NEEDED: &str = "dbus-daemon runs; the tests need it, see docs/install.md";

#[track_caller]
fn spawn(services: Services) -> Bus {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = crate::testsession::dir().join(format!("bus-{}", NEXT.fetch_add(1, Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    let mut command = Command::new("dbus-daemon");
    match services {
        Services::Session => command.arg("--session"),
        Services::None => command.arg("--config-file").arg(no_services()),
        Services::In(services) => {
            let dir_line =
                format!("  <servicedir>{}</servicedir>\n</busconfig>", services.display());
            let config = dir.join("bus.conf");
            std::fs::write(&config, NO_SERVICES.replace("</busconfig>", &dir_line)).unwrap();
            command.arg("--config-file").arg(config)
        }
    };
    let child = command
        .args(["--nofork", "--print-address"])
        .arg(format!("--address=unix:dir={}", dir.display()))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect(NEEDED);
    let mut bus = Bus(child, String::new(), dir);
    let mut line = String::new();
    BufReader::new(bus.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
    bus.1 = line.trim().to_string();
    bus
}

/// Reports a test that cannot run on this machine: panics under `REPRISE_TEST_STRICT`, else
/// prints `reason`. `reprisekit::pins::skipped` is the same for crates that don't link this one.
#[track_caller]
pub fn skipped(reason: &str) {
    skip(std::env::var_os("REPRISE_TEST_STRICT").is_some_and(|v| v != "0"), reason);
}

#[track_caller]
fn skip(strict: bool, reason: &str) {
    assert!(!strict, "REPRISE_TEST_STRICT is set, so this test may not skip: {reason}");
    eprintln!("skipped: {reason}");
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_skip_fails_only_under_strict() {
        assert!(std::panic::catch_unwind(|| super::skip(true, "a reason")).is_err());
        super::skip(false, "a reason");
    }
}
