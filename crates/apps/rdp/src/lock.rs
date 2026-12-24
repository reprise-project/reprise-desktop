//! Locking the session once the last logged-in client has left, so the computer is not left open.
//!
//! The last client shown the session leaving locks it through logind. One that left because its
//! screen went waits `lock_grace_s` for a client to be shown the session again, from any
//! address. Under `second_client = "replace"` a login that ends a shown client counts as shown
//! from its login, so the replaced client's leave doesn't lock; any other counts from its first
//! frame. A stop locks before a shown client's connection closes, at once during a grace. The
//! marker is there from a client being shown the session until the lock after it, whatever
//! `lock_on_leave` says, so a server that died in between locks at its next start. A lock
//! logind refuses or doesn't answer is tried again every [`RELOCK`] until it takes or a client
//! is shown the session again, and as soon as the display is found when it wasn't yet; one at a
//! stop is tried at the next start. `lock_on_leave = false`, read as each lock is due, turns
//! every one of these off, and a lock-mode connection locks nothing, as the session stayed
//! locked here all through it.

use crate::listen::{End, Leave};
use crate::wayland;
use repriseconf::remote::RemoteDesktop;
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{Notify, watch};
use zbus::Connection;
use zbus::{OwnedObjectPath, OwnedVariant};

const LOGIN1: &str = "org.freedesktop.login1";

/// How long the portal session may take to close before the lock goes ahead anyway.
const CLOSE_WAIT: Duration = Duration::from_secs(5);
/// How long logind may take to lock.
const LOCK_WAIT: Duration = Duration::from_secs(5);
/// How often a lock logind refused or didn't answer is tried again.
const RELOCK: Duration = Duration::from_secs(10);
/// How long a console unlock may take to clear `LockedHint` after lock mode's screens went, and
/// how often it is read meanwhile.
const HINT_WAIT: Duration = Duration::from_millis(500);
const HINT_POLL: Duration = Duration::from_millis(50);

/// `Session.Lock` on the [`served_session`]; no `Lock` once `given_up` is set, as a client may be
/// shown the session by then. A sent `Lock` can't be recalled, so one that lands after `given_up`
/// is logged.
pub async fn lock_session(
    conn: &Connection,
    compositors: Option<&str>,
    given_up: &AtomicBool,
) -> zbus::Result<()> {
    let session = served_session(conn, compositors).await?;
    if given_up.load(Ordering::SeqCst) {
        return Err(zbus::Error::Failure("given up on".into()));
    }
    let locked = conn
        .call_method(
            Some(LOGIN1),
            &session,
            Some("org.freedesktop.login1.Session"),
            "Lock",
            &(),
        )
        .await;
    if locked.is_ok() && given_up.load(Ordering::SeqCst) {
        log::warn!(
            "logind locked the session more than {} s after it was asked to",
            LOCK_WAIT.as_secs()
        );
    }
    locked.map(drop)
}

/// The object path of the session this server shows: `compositors`, the id
/// [`crate::wayland::compositor_session`] gives, else the user's display session. One user may
/// have several sessions, and logind's `Display` is the one it elected first.
pub(crate) async fn served_session(
    conn: &Connection,
    compositors: Option<&str>,
) -> zbus::Result<OwnedObjectPath> {
    let Some(id) = compositors else {
        return display_session(conn).await;
    };
    conn.call_method(
        Some(LOGIN1),
        "/org/freedesktop/login1",
        Some("org.freedesktop.login1.Manager"),
        "GetSession",
        &(id,),
    )
    .await?
    .body()
    .deserialize()
}

/// The user's display session's object path: logind's `GetUser(uid)`, then its `Display`.
async fn display_session(conn: &Connection) -> zbus::Result<OwnedObjectPath> {
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    let user: OwnedObjectPath = conn
        .call_method(
            Some(LOGIN1),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "GetUser",
            &(uid,),
        )
        .await?
        .body()
        .deserialize()?;
    let display: OwnedVariant = conn
        .call_method(
            Some(LOGIN1),
            &user,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.login1.User", "Display"),
        )
        .await?
        .body()
        .deserialize()?;
    let (id, session) = <(String, OwnedObjectPath)>::try_from(display)?;
    if id.is_empty() {
        return Err(zbus::Error::Failure(
            "the user has no display session".into(),
        ));
    }
    Ok(session)
}

/// Whether logind's `LockedHint` on the [`served_session`] is false, or turns false within
/// [`HINT_WAIT`].
async fn hint_unlocked(conn: &Connection, compositors: Option<&str>) -> zbus::Result<bool> {
    let session = served_session(conn, compositors).await?;
    let until = std::time::Instant::now() + HINT_WAIT;
    loop {
        let hint: OwnedVariant = conn
            .call_method(
                Some(LOGIN1),
                &session,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.freedesktop.login1.Session", "LockedHint"),
            )
            .await?
            .body()
            .deserialize()?;
        if !bool::try_from(hint)? {
            return Ok(true);
        }
        if std::time::Instant::now() >= until {
            return Ok(false);
        }
        std::thread::sleep(HINT_POLL);
    }
}

/// [`hint_unlocked`] on the system bus, from a thread of its own; false when it cannot tell.
pub async fn console_unlocked() -> bool {
    let read = on_thread(LOCK_WAIT, |_| {
        let compositors = crate::wayland::compositor_session()?;
        zbus::block_on(async {
            let conn = Connection::system().await?;
            hint_unlocked(&conn, compositors.as_deref()).await
        })
        .map_err(|e| e.to_string())
    });
    read.await.unwrap_or_else(|e| {
        log::warn!("cannot read whether the console is locked: {e}");
        false
    })
}

/// [`lock_session`] on the system bus, from a thread of its own.
pub async fn lock() -> Result<(), String> {
    on_thread(LOCK_WAIT, |given_up| {
        let compositors = crate::wayland::compositor_session()?;
        zbus::block_on(async {
            let conn = Connection::system().await?;
            lock_session(&conn, compositors.as_deref(), given_up).await
        })
        .map_err(|e| e.to_string())
    })
    .await
}

/// Whether `lock` locked, logged; a failure at warn unless `quiet`.
async fn locked(lock: &impl AsyncFn() -> Result<(), String>, quiet: bool) -> bool {
    match lock().await {
        Ok(()) => {
            log::info!("locked the session");
            true
        }
        Err(e) if quiet => {
            log::debug!("cannot lock the session: {e}");
            false
        }
        Err(e) => {
            log::warn!("cannot lock the session: {e}");
            false
        }
    }
}

/// `$XDG_RUNTIME_DIR/reprise/rdp/logged-in`: there from a client being shown the session until
/// it locked after, so a server stopped or killed in between locks on its way out or next start.
pub fn marker_path() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
        .map(|d| d.join("reprise/rdp/logged-in"))
}

fn mark(marker: &Path) {
    let written = marker
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(marker, b""));
    if let Err(e) = written {
        log::warn!("{}: {e}", marker.display());
    }
}

/// `job` on a thread of its own, given up on after `wait`; the flag it is passed is set then.
async fn on_thread<T: Send + 'static>(
    wait: Duration,
    job: impl FnOnce(&AtomicBool) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let given_up = Arc::new(AtomicBool::new(false));
    let flag = given_up.clone();
    std::thread::Builder::new()
        .name("reprise-rdp-lock".into())
        .spawn(move || {
            let _ = tx.send(job(&flag));
        })
        .map_err(|e| e.to_string())?;
    match tokio::time::timeout(wait, rx).await {
        Ok(Ok(done)) => done,
        Ok(Err(_)) => Err("the lock thread ended".into()),
        Err(_) => {
            given_up.store(true, Ordering::SeqCst);
            Err(format!("no answer in {} s", wait.as_secs()))
        }
    }
}

/// Locks once the last client shown the session ([`Leave`]) has left and the portal sessions are
/// closed, by the module doc's rules.
pub struct LockOnLeave<F> {
    marker: Option<PathBuf>,
    present: Rc<Cell<usize>>,
    /// Wakes a last leaver's close wait: a login there means no lock.
    arrival: Notify,
    /// Counts the last leaves; a grace that ends after a later one leaves the lock to it.
    last_leaves: Cell<u64>,
    /// Counts arrivals and relocks; a relock ends once a later one of either comes.
    relocks: Rc<Cell<u64>>,
    owed: Owed,
    /// Whether the display, and with it the session to lock, is still being looked for.
    pending: Rc<dyn Fn() -> bool>,
    config: watch::Receiver<RemoteDesktop>,
    lock: F,
}

impl LockOnLeave<()> {
    pub fn new(
        marker: Option<PathBuf>,
        config: watch::Receiver<RemoteDesktop>,
    ) -> LockOnLeave<impl AsyncFn() -> Result<(), String> + Clone + 'static> {
        LockOnLeave {
            config,
            ..LockOnLeave::with_lock(marker, lock)
        }
    }
}

impl<F: AsyncFn() -> Result<(), String> + Clone + 'static> LockOnLeave<F> {
    fn with_lock(marker: Option<PathBuf>, lock: F) -> Self {
        Self {
            marker,
            present: Rc::default(),
            arrival: Notify::new(),
            last_leaves: Cell::new(0),
            relocks: Rc::default(),
            owed: Owed::default(),
            pending: Rc::new(wayland::display_pending),
            config: watch::channel(RemoteDesktop::default()).1,
            lock,
        }
    }

    /// Locks when the marker is there and removes it once locked, or at once with `lock_on_leave`
    /// off; `relock` tries a failed lock again as [`Self::relock`] does.
    pub async fn lock_if_marked(&self, relock: bool) {
        let Some(marker) = self.marker.as_deref().filter(|m| m.exists()) else {
            return;
        };
        if !self.config.borrow().lock_on_leave {
            let _ = fs::remove_file(marker);
            return;
        }
        log::info!("{}: no lock followed a login; locking", marker.display());
        let pending = (self.pending)();
        if locked(&self.lock, false).await {
            let _ = fs::remove_file(marker);
        } else if relock {
            self.relock(pending);
        }
    }

    /// The relocks running, which an idle stop waits out.
    pub fn owed(&self) -> Owed {
        self.owed.clone()
    }

    /// Tries the lock again every [`RELOCK`] on a local task, until it takes, a client is shown
    /// the session, the marker goes or `lock_on_leave` is turned off. `pending` says the display
    /// was not found before the lock that failed: the next try comes as soon as it is.
    fn relock(&self, mut pending: bool) {
        let turn = self.relocks.get() + 1;
        self.relocks.set(turn);
        log::warn!(
            "trying the lock again every {} s until it takes",
            RELOCK.as_secs()
        );
        let relocks = self.relocks.clone();
        let present = self.present.clone();
        let marker = self.marker.clone();
        let config = self.config.clone();
        let lock = self.lock.clone();
        let display_pending = self.pending.clone();
        let running = self.owed.start();
        tokio::task::spawn_local(async move {
            let _running = running;
            loop {
                let next = tokio::time::sleep(RELOCK);
                let found = async {
                    while display_pending() {
                        tokio::time::sleep(wayland::FOUND_POLL).await;
                    }
                };
                tokio::select! {
                    () = next => {}
                    () = found, if pending => {}
                }
                pending = display_pending();
                let owed = relocks.get() == turn
                    && present.get() == 0
                    && config.borrow().lock_on_leave
                    && marker.as_deref().is_none_or(Path::exists);
                if !owed {
                    return;
                }
                if locked(&lock, true).await {
                    if present.get() == 0
                        && let Some(m) = &marker
                    {
                        let _ = fs::remove_file(m);
                    }
                    return;
                }
            }
        });
    }
}

impl<F: AsyncFn() -> Result<(), String> + Clone + 'static> Leave for LockOnLeave<F> {
    fn arrived(&self) {
        self.present.set(self.present.get() + 1);
        self.relocks.set(self.relocks.get() + 1);
        self.arrival.notify_waiters();
        if let Some(m) = &self.marker {
            mark(m);
        }
    }

    async fn left(&self, why: End) {
        let present = self.present.get().checked_sub(1).unwrap_or_else(|| {
            log::error!("a client left with none logged in; locking");
            0
        });
        self.present.set(present);
        if present > 0 {
            return;
        }
        let turn = self.last_leaves.get() + 1;
        self.last_leaves.set(turn);
        if why == End::LockMode {
            log::info!("the last client left lock mode; no lock");
            if let Some(m) = &self.marker {
                let _ = fs::remove_file(m);
            }
            return;
        }
        let RemoteDesktop {
            lock_on_leave,
            lock_grace_s,
            ..
        } = *self.config.borrow();
        if lock_on_leave && why == End::ScreenGone && lock_grace_s > 0 {
            log::info!(
                "the last client's screen went; locking in {lock_grace_s} s unless a client is shown the session"
            );
            tokio::time::sleep(Duration::from_secs(lock_grace_s.into())).await;
            if self.last_leaves.get() != turn {
                return;
            }
            if self.present.get() > 0 {
                log::info!("a client was shown the session in the grace; no lock");
                return;
            }
        }
        if !self.config.borrow().lock_on_leave {
            log::info!("the last client left; lock_on_leave is off");
            if let Some(m) = &self.marker {
                let _ = fs::remove_file(m);
            }
            return;
        }
        tokio::select! {
            biased;
            () = self.arrival.notified() => return,
            () = close_wait() => {}
        }
        let took = locked(&self.lock, false).await;
        // A client may log in while logind locks.
        if self.present.get() > 0 {
            return;
        }
        if !took {
            self.relock(false);
        } else if let Some(m) = &self.marker {
            let _ = fs::remove_file(m);
        }
    }

    /// Locks if a client is still logged in, while its connection is open.
    async fn stopping(&self) {
        self.lock_if_marked(false).await;
    }

    async fn console_unlocked(&self) -> bool {
        console_unlocked().await
    }
}

/// Counts the relocks running.
#[derive(Clone, Default)]
pub struct Owed(Rc<(Cell<usize>, Notify)>);

impl Owed {
    pub(crate) fn start(&self) -> Running {
        self.0.0.set(self.0.0.get() + 1);
        Running(self.clone())
    }

    /// Ends once no relock is running.
    pub async fn settled(&self) {
        loop {
            let done = self.0.1.notified();
            tokio::pin!(done);
            done.as_mut().enable();
            if self.0.0.get() == 0 {
                return;
            }
            done.await;
        }
    }
}

/// One relock's place in [`Owed`], given back when its task ends or is dropped.
pub(crate) struct Running(Owed);

impl Drop for Running {
    fn drop(&mut self) {
        let (running, done) = &*self.0.0;
        running.set(running.get() - 1);
        done.notify_waiters();
    }
}

/// `then`, once every portal session is closed or [`CLOSE_WAIT`] has passed.
#[cfg(test)]
pub async fn after_close(then: impl Future<Output = ()>) {
    close_wait().await;
    then.await;
}

/// Until every portal session is closed or [`CLOSE_WAIT`] has passed.
async fn close_wait() {
    if tokio::time::timeout(CLOSE_WAIT, crate::portal::closed())
        .await
        .is_err()
    {
        log::warn!(
            "the screen share did not close in {} s; locking anyway",
            CLOSE_WAIT.as_secs()
        );
    }
}

/// A logind on a test bus whose user has two sessions, `Display` being the one not served.
#[cfg(test)]
pub(crate) mod fakelogind {
    use std::sync::{Arc, Mutex};
    use zbus::connection::Builder;
    use zbus::{Connection, OwnedObjectPath, fdo};

    pub const ELECTED: &str = "2";
    /// On its seat, and locked.
    pub const SERVED: &str = "5";
    const USER: &str = "/org/freedesktop/login1/user/_1000";

    pub struct Served {
        locked: Arc<Mutex<Vec<&'static str>>>,
        _conn: Connection,
    }

    impl Served {
        /// The sessions `Lock` was called on, in order.
        pub fn locked(&self) -> Vec<&'static str> {
            self.locked.lock().unwrap().clone()
        }
    }

    fn path(id: &str) -> OwnedObjectPath {
        OwnedObjectPath::try_from(format!("/org/freedesktop/login1/session/_3{id}")).unwrap()
    }

    struct Manager;

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl Manager {
        fn get_user(&self, _uid: u32) -> OwnedObjectPath {
            OwnedObjectPath::try_from(USER).unwrap()
        }

        fn get_session(&self, id: &str) -> fdo::Result<OwnedObjectPath> {
            match id {
                ELECTED | SERVED => Ok(path(id)),
                _ => Err(fdo::Error::Failed(format!("no session {id}"))),
            }
        }
    }

    struct User;

    #[zbus::interface(name = "org.freedesktop.login1.User")]
    impl User {
        #[zbus(property)]
        fn display(&self) -> (String, OwnedObjectPath) {
            (ELECTED.into(), path(ELECTED))
        }
    }

    struct Session {
        id: &'static str,
        locked: Arc<Mutex<Vec<&'static str>>>,
    }

    #[zbus::interface(name = "org.freedesktop.login1.Session")]
    impl Session {
        fn lock(&self) {
            self.locked.lock().unwrap().push(self.id);
        }

        #[zbus(property)]
        fn active(&self) -> bool {
            self.id == SERVED
        }

        #[zbus(property)]
        fn locked_hint(&self) -> bool {
            self.id == SERVED
        }
    }

    pub fn serve(address: &str) -> Served {
        let locked = Arc::<Mutex<Vec<_>>>::default();
        let session = |id| Session {
            id,
            locked: locked.clone(),
        };
        let conn = zbus::block_on(async {
            Builder::address(address)
                .name(super::LOGIN1)
                .serve_at("/org/freedesktop/login1", Manager)
                .serve_at(USER, User)
                .serve_at(path(ELECTED), session(ELECTED))
                .serve_at(path(SERVED), session(SERVED))
                .build()
                .await
        })
        .unwrap();
        Served {
            locked,
            _conn: conn,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listen::Ending;
    use crate::portal::Screen;
    use futures_util::FutureExt;
    use tokio::task::LocalSet;

    #[tokio::test]
    async fn a_start_after_a_login_left_unlocked_locks_and_clears_the_marker() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("reprise/rdp/logged-in");
        let locks = Rc::new(Cell::new(0));
        let leave = LockOnLeave::with_lock(Some(marker.clone()), counted(&locks));
        leave.lock_if_marked(true).await;
        assert_eq!(locks.get(), 0, "no marker, no lock");

        leave.arrived();
        assert!(marker.exists(), "a login leaves the marker");
        leave.lock_if_marked(true).await;
        assert_eq!(locks.get(), 1, "the marker locks");
        assert!(!marker.exists(), "the lock clears the marker");

        mark(&marker);
        let failing = LockOnLeave::with_lock(Some(marker.clone()), scripted(&[false], &locks));
        failing.lock_if_marked(false).await;
        assert!(
            marker.exists(),
            "a failed lock keeps the marker for next time"
        );
        LockOnLeave::with_lock(None, counted(&locks))
            .lock_if_marked(true)
            .await;
        assert_eq!(locks.get(), 2, "no runtime dir, no lock");
    }

    #[tokio::test(start_paused = true)]
    async fn a_start_whose_lock_fails_tries_again_without_holding_up_serving() {
        LocalSet::new()
            .run_until(async {
                let dir = tempfile::tempdir().unwrap();
                let marker = dir.path().join("logged-in");
                mark(&marker);
                let locks = Rc::new(Cell::new(0));
                let leave =
                    LockOnLeave::with_lock(Some(marker.clone()), scripted(&[false, true], &locks));
                let started = tokio::time::Instant::now();
                leave.lock_if_marked(true).await;
                assert_eq!(
                    started.elapsed(),
                    Duration::ZERO,
                    "serving starts after one try"
                );
                assert_eq!(locks.get(), 1);
                assert!(marker.exists());
                tokio::time::sleep(RELOCK + Duration::from_millis(1)).await;
                assert_eq!(locks.get(), 2, "tried again after RELOCK");
                assert!(!marker.exists(), "the lock that took clears the marker");
            })
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_lock_that_failed_before_the_display_was_found_runs_again_once_it_is() {
        LocalSet::new()
            .run_until(async {
                let dir = tempfile::tempdir().unwrap();
                let marker = dir.path().join("logged-in");
                mark(&marker);
                let locks = Rc::new(Cell::new(0));
                let pending = Rc::new(Cell::new(true));
                let leave = LockOnLeave {
                    pending: {
                        let pending = pending.clone();
                        Rc::new(move || pending.get())
                    },
                    ..LockOnLeave::with_lock(Some(marker.clone()), scripted(&[false, true], &locks))
                };
                leave.lock_if_marked(true).await;
                tokio::time::sleep(Duration::from_secs(3)).await;
                assert_eq!(locks.get(), 1, "nothing to lock yet");
                pending.set(false);
                tokio::time::sleep(2 * wayland::FOUND_POLL).await;
                assert_eq!(locks.get(), 2);
                assert!(!marker.exists());
            })
            .await;
    }

    #[tokio::test]
    async fn a_stop_with_a_client_logged_in_locks_and_clears_the_marker() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("logged-in");
        let locks = Rc::new(Cell::new(0));
        let leave = LockOnLeave::with_lock(Some(marker.clone()), counted(&locks));
        leave.stopping().await;
        assert_eq!(locks.get(), 0, "no client logged in, no lock");
        leave.arrived();
        leave.stopping().await;
        assert_eq!(locks.get(), 1);
        assert!(!marker.exists());
    }

    /// A lock that counts its calls and succeeds.
    fn counted(locks: &Rc<Cell<usize>>) -> impl AsyncFn() -> Result<(), String> + Clone + use<> {
        let locks = locks.clone();
        async move || {
            locks.set(locks.get() + 1);
            Ok(())
        }
    }

    #[tokio::test]
    async fn the_first_leaver_of_two_does_not_lock() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("logged-in");
        let locks = Rc::new(Cell::new(0));
        let leave = LockOnLeave::with_lock(Some(marker.clone()), counted(&locks));
        leave.arrived();
        leave.arrived();
        leave.left(End::Left).await;
        assert_eq!(locks.get(), 0, "one viewer is still logged in");
        assert!(
            marker.exists(),
            "the marker stays while a viewer is logged in"
        );
    }

    #[tokio::test]
    async fn the_last_leaver_locks_and_clears_the_marker() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("logged-in");
        let locks = Rc::new(Cell::new(0));
        let leave = LockOnLeave::with_lock(Some(marker.clone()), counted(&locks));
        leave.arrived();
        leave.arrived();
        leave.left(End::Left).await;
        leave.left(End::Left).await;
        assert_eq!(locks.get(), 1, "the last leaver locks once");
        assert!(!marker.exists(), "the lock clears the marker");
    }

    #[tokio::test]
    async fn with_lock_on_leave_off_the_last_leaver_does_not_lock() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("logged-in");
        let locks = Rc::new(Cell::new(0));
        let (config, rx) = watch::channel(RemoteDesktop::default());
        let leave = LockOnLeave {
            config: rx,
            ..LockOnLeave::with_lock(Some(marker.clone()), counted(&locks))
        };
        leave.arrived();
        config.send_modify(|c| c.lock_on_leave = false);
        leave.left(End::Left).await;
        assert_eq!(locks.get(), 0, "no lock with lock_on_leave off");
        assert!(!marker.exists(), "the leave clears the login's marker");
        leave.arrived();
        config.send_modify(|c| c.lock_on_leave = true);
        leave.left(End::Left).await;
        assert_eq!(locks.get(), 1, "the next leave reads lock_on_leave again");
    }

    #[tokio::test]
    async fn a_stop_follows_lock_on_leave_as_it_is_then() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("logged-in");
        for on_at_the_stop in [true, false] {
            let locks = Rc::new(Cell::new(0));
            let (config, rx) = watch::channel(RemoteDesktop::default());
            config.send_modify(|c| c.lock_on_leave = !on_at_the_stop);
            let leave = configured(&marker, &locks, rx);
            leave.arrived();
            config.send_modify(|c| c.lock_on_leave = on_at_the_stop);
            leave.stopping().await;
            assert_eq!(locks.get(), usize::from(on_at_the_stop));
            assert!(!marker.exists(), "on at the stop: {on_at_the_stop}");
        }
    }

    #[test]
    fn the_compositors_session_is_locked_not_the_one_logind_elected() {
        let Some(bus) = reprisebus::testbus::bus() else {
            return;
        };
        let logind = fakelogind::serve(bus.1.as_str());
        zbus::block_on(async {
            let conn = reprisebus::testbus::connect(bus.1.as_str()).await;
            let going = AtomicBool::new(false);
            lock_session(&conn, Some(fakelogind::SERVED), &going)
                .await
                .unwrap();
            assert_eq!(logind.locked(), [fakelogind::SERVED]);
            assert!(
                !hint_unlocked(&conn, Some(fakelogind::SERVED))
                    .await
                    .unwrap()
            );
            assert!(
                hint_unlocked(&conn, Some(fakelogind::ELECTED))
                    .await
                    .unwrap()
            );
            assert!(
                lock_session(&conn, Some("gone"), &going).await.is_err(),
                "a session logind lacks locks no other"
            );
            lock_session(&conn, None, &going).await.unwrap();
            assert_eq!(
                logind.locked(),
                [fakelogind::SERVED, fakelogind::ELECTED],
                "without a session of the compositor's, the user's display session"
            );
        });
    }

    #[tokio::test]
    async fn a_leave_without_an_arrival_still_locks() {
        let locks = Rc::new(Cell::new(0));
        let leave = LockOnLeave::with_lock(None, counted(&locks));
        leave.left(End::Left).await;
        assert_eq!(locks.get(), 1, "an unpaired leave locks");
        leave.arrived();
        leave.left(End::Left).await;
        assert_eq!(locks.get(), 2, "the next viewer's leave still locks");
    }

    #[tokio::test]
    async fn a_login_during_the_lock_call_keeps_the_marker() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("logged-in");
        let started = Rc::new(tokio::sync::Notify::new());
        let gate = Rc::new(tokio::sync::Notify::new());
        let lock = {
            let (started, gate) = (started.clone(), gate.clone());
            async move || {
                started.notify_one();
                gate.notified().await;
                Ok(())
            }
        };
        let leave = LockOnLeave::with_lock(Some(marker.clone()), lock);
        leave.arrived();
        let mut left = std::pin::pin!(leave.left(End::Left));
        tokio::select! {
            biased;
            () = &mut left => panic!("the lock call is held"),
            () = started.notified() => {}
        }
        leave.arrived();
        gate.notify_one();
        tokio::time::timeout(Duration::from_secs(10), left)
            .await
            .expect("the leave ends once the lock call returns");
        assert!(
            marker.exists(),
            "the viewer logged in during the lock keeps the marker"
        );
    }

    #[tokio::test]
    async fn a_login_during_the_last_leavers_close_wait_skips_the_lock() {
        crate::listen::tests::capture_log();
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("logged-in");
        let locks = Rc::new(Cell::new(0));
        let leave = LockOnLeave::with_lock(Some(marker.clone()), counted(&locks));
        let held = crate::portal::tests::grant();
        leave.arrived();
        let mut left = std::pin::pin!(leave.left(End::Left));
        assert!(
            (&mut left).now_or_never().is_none(),
            "the leave waits for the portal session to close"
        );
        leave.arrived();
        let ended = (&mut left).now_or_never().is_some();
        drop(held);
        assert!(
            ended,
            "the login ends the wait with the portal session open"
        );
        assert_eq!(locks.get(), 0, "a viewer logged in during the wait");
        assert!(marker.exists(), "the new viewer keeps the marker");
        let timed_out = "the screen share did not close in 5 s; locking anyway";
        assert!(
            !crate::listen::tests::logged(timed_out),
            "no timeout is logged"
        );
    }

    /// `leave.left(why)` on a task of its own, in the LocalSet the test runs in.
    fn leaving<F: AsyncFn() -> Result<(), String> + Clone + 'static>(
        leave: &Rc<LockOnLeave<F>>,
        why: End,
    ) -> tokio::task::JoinHandle<()> {
        let leave = leave.clone();
        tokio::task::spawn_local(async move { leave.left(why).await })
    }

    /// A [`LockOnLeave`] with a counted lock and `[remote_desktop]` from `config`.
    fn configured(
        marker: &Path,
        locks: &Rc<Cell<usize>>,
        config: watch::Receiver<RemoteDesktop>,
    ) -> Rc<LockOnLeave<impl AsyncFn() -> Result<(), String> + Clone + use<>>> {
        Rc::new(LockOnLeave {
            config,
            ..LockOnLeave::with_lock(Some(marker.to_path_buf()), counted(locks))
        })
    }

    /// The end of a connection in a run that `locks` the console or not, granted screens cast
    /// from a virtual output or a monitor, as `virtual_outputs` says, that went as `gone` says.
    fn granted(locks: bool, virtual_outputs: &[bool], gone: bool) -> End {
        let ending = Ending::default();
        let screens: Vec<Screen> = (virtual_outputs.iter())
            .map(|&virtual_output| Screen {
                node: 0,
                position: (0, 0),
                size: (1920, 1080),
                mapping_id: None,
                virtual_output,
            })
            .collect();
        ending.granted(locks, &screens);
        if gone {
            ending.screen_gone();
        }
        ending.end()
    }

    #[tokio::test]
    async fn a_lock_mode_run_never_locks_on_leave() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("logged-in");
        let locks = Rc::new(Cell::new(0));
        let leave = LockOnLeave::with_lock(Some(marker.clone()), counted(&locks));
        for gone in [false, true] {
            leave.arrived();
            assert!(marker.exists());
            leave.left(granted(true, &[true, true], gone)).await;
            assert_eq!(locks.get(), 0, "no lock, the screen gone: {gone}");
            assert!(!marker.exists(), "the marker is cleared");
        }
    }

    #[tokio::test]
    async fn a_run_that_fell_back_to_screens_locks_on_leave() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("logged-in");
        let locks = Rc::new(Cell::new(0));
        let leave = LockOnLeave::with_lock(Some(marker.clone()), counted(&locks));
        leave.arrived();
        let why = granted(true, &[true, false], false);
        assert_eq!(why, End::Left, "a monitor among the screens is show mode");
        leave.left(why).await;
        assert_eq!(locks.get(), 1);
        assert!(!marker.exists());
    }

    #[tokio::test]
    async fn a_show_mode_run_granted_only_virtual_screens_still_locks_on_leave() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("logged-in");
        let locks = Rc::new(Cell::new(0));
        let leave = LockOnLeave::with_lock(Some(marker.clone()), counted(&locks));
        leave.arrived();
        let why = granted(false, &[true], false);
        assert_eq!(why, End::Left, "a run that doesn't lock is show mode");
        leave.left(why).await;
        assert_eq!(locks.get(), 1);
        assert!(!marker.exists());
    }

    #[tokio::test(start_paused = true)]
    async fn a_last_leave_because_the_screen_went_locks_after_the_grace() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("logged-in");
        let locks = Rc::new(Cell::new(0));
        let leave = LockOnLeave::with_lock(Some(marker.clone()), counted(&locks));
        leave.arrived();
        let mut left = std::pin::pin!(leave.left(End::ScreenGone));
        assert!(
            tokio::time::timeout(Duration::from_millis(4900), &mut left)
                .await
                .is_err(),
            "the lock waits the 5 s grace"
        );
        assert_eq!(locks.get(), 0, "no lock in the grace");
        assert!(marker.exists(), "the marker stays through the grace");
        tokio::time::timeout(Duration::from_secs(60), left)
            .await
            .expect("the grace ends");
        assert_eq!(
            locks.get(),
            1,
            "no client was shown the session in the grace"
        );
        assert!(!marker.exists(), "the lock clears the marker");
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_shown_the_session_in_the_grace_keeps_it_unlocked() {
        LocalSet::new()
            .run_until(async {
                let dir = tempfile::tempdir().unwrap();
                let marker = dir.path().join("logged-in");
                let locks = Rc::new(Cell::new(0));
                let leave = configured(&marker, &locks, watch::channel(RemoteDesktop::default()).1);
                leave.arrived();
                let gone = leaving(&leave, End::ScreenGone);
                tokio::time::sleep(Duration::from_secs(2)).await;
                leave.arrived();
                tokio::time::timeout(Duration::from_secs(60), gone)
                    .await
                    .expect("the grace ends")
                    .unwrap();
                assert_eq!(locks.get(), 0, "the client reconnected in the grace");
                assert!(marker.exists(), "the reconnected client keeps the marker");
                leave.left(End::Left).await;
                assert_eq!(locks.get(), 1, "its own leave locks");
            })
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_leave_that_is_not_the_screen_going_locks_without_the_grace() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("logged-in");
        let locks = Rc::new(Cell::new(0));
        let (config, rx) = watch::channel(RemoteDesktop::default());
        config.send_modify(|c| c.lock_grace_s = 60);
        let leave = LockOnLeave {
            config: rx,
            ..LockOnLeave::with_lock(Some(marker.clone()), counted(&locks))
        };
        leave.arrived();
        tokio::time::timeout(Duration::from_secs(10), leave.left(End::Left))
            .await
            .expect("a client that closed its connection locks without the 60 s grace");
        assert_eq!(locks.get(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_grace_of_0_locks_when_the_screen_goes() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("logged-in");
        let locks = Rc::new(Cell::new(0));
        let (config, rx) = watch::channel(RemoteDesktop::default());
        config.send_modify(|c| c.lock_grace_s = 0);
        let leave = LockOnLeave {
            config: rx,
            ..LockOnLeave::with_lock(Some(marker.clone()), counted(&locks))
        };
        leave.arrived();
        tokio::time::timeout(Duration::from_secs(10), leave.left(End::ScreenGone))
            .await
            .expect("no grace to wait");
        assert_eq!(locks.get(), 1);
        assert!(!marker.exists());
    }

    #[tokio::test(start_paused = true)]
    async fn a_second_screen_going_in_the_grace_starts_a_grace_of_its_own() {
        LocalSet::new()
            .run_until(async {
                let dir = tempfile::tempdir().unwrap();
                let marker = dir.path().join("logged-in");
                let locks = Rc::new(Cell::new(0));
                let leave = configured(&marker, &locks, watch::channel(RemoteDesktop::default()).1);
                leave.arrived();
                let first = leaving(&leave, End::ScreenGone);
                tokio::time::sleep(Duration::from_secs(3)).await;
                leave.arrived();
                let second = leaving(&leave, End::ScreenGone);
                tokio::time::sleep(Duration::from_millis(2500)).await;
                assert!(first.is_finished(), "the first grace ran out at 5 s");
                assert_eq!(locks.get(), 0, "the second leave decides the lock");
                tokio::time::sleep(Duration::from_secs(2)).await;
                assert_eq!(locks.get(), 0, "the second grace runs to 8 s");
                assert!(marker.exists());
                second.await.unwrap();
                assert_eq!(locks.get(), 1, "the second grace locks once it runs out");
                assert!(!marker.exists());
            })
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_leaves_in_the_grace_locks_once() {
        LocalSet::new()
            .run_until(async {
                let dir = tempfile::tempdir().unwrap();
                let marker = dir.path().join("logged-in");
                let locks = Rc::new(Cell::new(0));
                let leave = configured(&marker, &locks, watch::channel(RemoteDesktop::default()).1);
                leave.arrived();
                let gone = leaving(&leave, End::ScreenGone);
                tokio::time::sleep(Duration::from_secs(1)).await;
                leave.arrived();
                leave.left(End::Left).await;
                assert_eq!(locks.get(), 1, "the other client's leave locks at once");
                tokio::time::sleep(Duration::from_secs(20)).await;
                assert!(gone.is_finished());
                assert_eq!(
                    locks.get(),
                    1,
                    "the grace leaves the lock to the later leave"
                );
            })
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_stop_in_the_grace_locks_at_once() {
        LocalSet::new()
            .run_until(async {
                let dir = tempfile::tempdir().unwrap();
                let marker = dir.path().join("logged-in");
                let locks = Rc::new(Cell::new(0));
                let leave = configured(&marker, &locks, watch::channel(RemoteDesktop::default()).1);
                leave.arrived();
                let _gone = leaving(&leave, End::ScreenGone);
                tokio::time::sleep(Duration::from_secs(1)).await;
                let started = tokio::time::Instant::now();
                leave.stopping().await;
                assert_eq!(locks.get(), 1, "the stop locks");
                assert_eq!(
                    started.elapsed(),
                    Duration::ZERO,
                    "without waiting the grace out"
                );
                assert!(!marker.exists());
            })
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn with_lock_on_leave_off_the_screen_going_neither_waits_nor_locks() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("logged-in");
        let locks = Rc::new(Cell::new(0));
        let (config, rx) = watch::channel(RemoteDesktop::default());
        config.send_modify(|c| c.lock_on_leave = false);
        let leave = LockOnLeave {
            config: rx,
            ..LockOnLeave::with_lock(Some(marker.clone()), counted(&locks))
        };
        leave.arrived();
        let started = tokio::time::Instant::now();
        leave.left(End::ScreenGone).await;
        assert_eq!(started.elapsed(), Duration::ZERO);
        assert_eq!(locks.get(), 0);
        assert!(!marker.exists());
    }

    /// A lock that counts its calls and answers each as `answers` says, the last one for any after.
    fn scripted(
        answers: &'static [bool],
        locks: &Rc<Cell<usize>>,
    ) -> impl AsyncFn() -> Result<(), String> + Clone + use<> {
        let locks = locks.clone();
        async move || {
            let n = locks.get();
            locks.set(n + 1);
            if answers[n.min(answers.len() - 1)] {
                Ok(())
            } else {
                Err("refused".into())
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_lock_on_leave_is_tried_again_until_it_locks() {
        LocalSet::new()
            .run_until(async {
                let dir = tempfile::tempdir().unwrap();
                let marker = dir.path().join("logged-in");
                let locks = Rc::new(Cell::new(0));
                let leave = LockOnLeave::with_lock(
                    Some(marker.clone()),
                    scripted(&[false, false, true], &locks),
                );
                leave.arrived();
                leave.left(End::Left).await;
                assert_eq!(locks.get(), 1, "the leave returns after its own try");
                assert!(marker.exists(), "the failed lock keeps the marker");
                tokio::time::sleep(RELOCK * 2 + Duration::from_millis(1)).await;
                assert_eq!(locks.get(), 3, "tried again every RELOCK");
                assert!(!marker.exists(), "the lock that took clears the marker");
                tokio::time::sleep(RELOCK * 3).await;
                assert_eq!(locks.get(), 3, "no try after the lock took");
            })
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_leave_lock_stays_owed_until_a_retry_takes() {
        LocalSet::new()
            .run_until(async {
                let dir = tempfile::tempdir().unwrap();
                let marker = dir.path().join("logged-in");
                let locks = Rc::new(Cell::new(0));
                let leave = LockOnLeave::with_lock(
                    Some(marker.clone()),
                    scripted(&[false, false, true], &locks),
                );
                let owed = leave.owed();
                assert!(owed.settled().now_or_never().is_some(), "nothing owed yet");
                leave.arrived();
                leave.left(End::Left).await;
                let settled = tokio::task::spawn_local(async move { owed.settled().await });
                tokio::time::sleep(RELOCK + Duration::from_millis(1)).await;
                assert!(!settled.is_finished(), "owed while logind refuses");
                tokio::time::sleep(RELOCK).await;
                assert_eq!(locks.get(), 3);
                settled.await.unwrap();
                assert!(!marker.exists());
            })
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_shown_the_session_stops_the_relocks() {
        LocalSet::new()
            .run_until(async {
                let dir = tempfile::tempdir().unwrap();
                let marker = dir.path().join("logged-in");
                let locks = Rc::new(Cell::new(0));
                let leave =
                    LockOnLeave::with_lock(Some(marker.clone()), scripted(&[false], &locks));
                leave.arrived();
                leave.left(End::Left).await;
                tokio::time::sleep(RELOCK + Duration::from_millis(1)).await;
                assert_eq!(locks.get(), 2, "the lock is tried again");
                leave.arrived();
                tokio::time::sleep(RELOCK * 3).await;
                assert_eq!(locks.get(), 2, "no try while a client is shown the session");
                assert!(marker.exists());
            })
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_hung_logind_is_given_up_after_5_s() {
        let (_hold, hung) = std::sync::mpsc::channel::<()>();
        let started = tokio::time::Instant::now();
        let lock = on_thread(LOCK_WAIT, move |_| {
            let _ = hung.recv();
            Ok(())
        });
        let locked = tokio::time::timeout(Duration::from_secs(60), lock)
            .await
            .expect("the lock is given up on");
        assert_eq!(locked, Err("no answer in 5 s".into()));
        assert_eq!(started.elapsed(), LOCK_WAIT);
    }

    #[tokio::test(start_paused = true)]
    async fn a_lock_that_answers_after_being_given_up_on_sees_the_flag() {
        let (late, answer) = std::sync::mpsc::channel::<()>();
        let (saw, seen) = std::sync::mpsc::channel();
        let lock = on_thread(LOCK_WAIT, move |given_up| {
            let _ = answer.recv();
            let _ = saw.send(given_up.load(Ordering::SeqCst));
            Ok(())
        });
        assert_eq!(lock.await, Err("no answer in 5 s".into()));
        late.send(()).unwrap();
        assert_eq!(seen.recv(), Ok(true), "the job is told it was given up on");
    }

    #[tokio::test]
    async fn a_lock_that_answers_in_time_is_not_given_up_on() {
        let (saw, seen) = std::sync::mpsc::channel();
        let lock = on_thread(LOCK_WAIT, move |given_up| {
            let _ = saw.send(given_up.load(Ordering::SeqCst));
            Ok(())
        });
        assert_eq!(lock.await, Ok(()));
        assert_eq!(seen.recv(), Ok(false));
    }
}
