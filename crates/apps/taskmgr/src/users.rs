//! The Users page's rows, one per logind session a person logged on with, and the threads behind
//! the page.

use std::sync::mpsc::{Receiver, Sender, channel};

use reprisebus::polkit::Told;
use reprisebus::remote::Status as RemoteStatus;
use reprisebus::sessions::Session;
use reprisekit::tr;

pub const ID: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub session: Session,
    pub full_name: String,
    /// The Remote Desktop client viewing it; known only for the session Task Manager runs in.
    pub viewer: Option<Viewer>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Viewer {
    pub host: String,
    /// Whether the desktop the client is shown is locked.
    pub locked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Active,
    Locked,
    /// Running behind another session on its seat.
    Disconnected,
}

impl Row {
    pub fn status(&self) -> Status {
        // In lock mode the console keeps its lock, so logind reads the session locked for as long
        // as the client works in it; the server tells the client's side apart.
        if let Some(viewer) = &self.viewer {
            return if viewer.locked {
                Status::Locked
            } else {
                Status::Active
            };
        }
        match (self.session.active, self.session.locked) {
            (false, _) => Status::Disconnected,
            (true, true) => Status::Locked,
            (true, false) => Status::Active,
        }
    }

    /// Where the session is used from: the computer's console (on its VT), or a remote client.
    pub fn client(&self) -> String {
        let s = &self.session;
        if let Some(viewer) = &self.viewer {
            return tr!(
                "user-session",
                kind = "rdp-from",
                vt = "",
                host = viewer.host.as_str()
            );
        }
        let rdp = s.service.starts_with("reprise-login-remote");
        let kind = match (s.remote, rdp, s.remote_host.is_empty(), s.vt) {
            (true, true, true, _) => "rdp",
            (true, true, false, _) => "rdp-from",
            (true, false, true, _) => "remote",
            (true, false, false, _) => "remote-from",
            (false, _, _, 0) => "console",
            (false, ..) => "vt",
        };
        tr!(
            "user-session",
            kind = kind,
            vt = s.vt.to_string(),
            host = s.remote_host.as_str()
        )
    }

    pub fn cells(&self) -> Vec<String> {
        let status = match self.status() {
            Status::Active => "active",
            Status::Locked => "locked",
            Status::Disconnected => "disconnected",
        };
        vec![
            self.session.user.clone(),
            self.full_name.clone(),
            self.session.id.clone(),
            tr!("user-status", status = status),
            self.client(),
        ]
    }
}

/// The sessions people logged on with. Only `own`, the session Task Manager runs in, takes a viewer
/// from `remote`, its Remote Desktop server's status.
pub fn rows(
    sessions: Vec<Session>,
    full_name: impl Fn(u32) -> Option<String>,
    own: Option<&str>,
    remote: Option<&RemoteStatus>,
) -> Vec<Row> {
    let viewer = remote.and_then(|r| {
        r.clients.first().map(|c| Viewer {
            host: client_host(&c.address),
            locked: r.locked,
        })
    });
    (sessions.into_iter())
        .filter(Session::is_person)
        .map(|session| Row {
            full_name: full_name(session.uid).unwrap_or_default(),
            viewer: viewer.clone().filter(|_| own == Some(session.id.as_str())),
            session,
        })
        .collect()
}

/// Without its port, IPv4-mapped addresses as IPv4.
fn client_host(address: &str) -> String {
    match address.parse::<std::net::SocketAddr>() {
        Ok(a) => a.ip().to_canonical().to_string(),
        Err(_) => address.to_owned(),
    }
}

pub fn sort_key(row: &Row, col: usize) -> (String, u64) {
    let id = row.session.id.parse().unwrap_or(u64::MAX);
    match col {
        ID => (String::new(), id),
        _ => (row.cells().swap_remove(col).to_lowercase(), id),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Allowed {
    pub log_off: bool,
    pub disconnect: bool,
}

/// What polkit may let this user do to other users' sessions, at once or after a password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct May {
    /// `org.freedesktop.login1.manage`, for Log Off.
    pub log_off: bool,
    /// `org.freedesktop.login1.lock-sessions`, for Disconnect.
    pub lock: bool,
}

impl May {
    pub const ALL: May = May {
        log_off: true,
        lock: true,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    LogOff,
    Disconnect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The session the compositor runs in: it asks its programs to close before it logs off.
    Compositor,
    /// logind: polkit's check for another user's session, none for one of this user's own.
    Logind,
    /// Not offered: logind would end a desktop of this user without asking its programs.
    Refused,
}

/// Another desktop of `uid` is not logged off, as only its own compositor asks its programs to
/// close; with `own` unknown, any session of `uid` may be one. Locking loses nothing.
pub fn route(s: &Session, verb: Verb, own: Option<&str>, uid: u32) -> Route {
    let another_desktop = own.is_none() || s.is_graphical();
    match own {
        Some(own) if own == s.id => Route::Compositor,
        _ if verb == Verb::LogOff && s.uid == uid && another_desktop => Route::Refused,
        _ => Route::Logind,
    }
}

/// The desktop's own session disconnects only when reprise-login opened it, which has a login
/// screen to go to. logind lets a user end and lock their own other sessions.
pub fn allowed(row: &Row, own: Option<&str>, uid: u32, may: May) -> Allowed {
    let s = &row.session;
    let mine = s.uid == uid;
    let log_off = match route(s, Verb::LogOff, own, uid) {
        Route::Compositor => true,
        Route::Logind => mine || may.log_off,
        Route::Refused => false,
    };
    let disconnect = match route(s, Verb::Disconnect, own, uid) {
        Route::Compositor => repriselogin::USER_SERVICES.contains(&s.service.as_str()),
        Route::Logind => !s.locked && (mine || may.lock),
        Route::Refused => false,
    };
    Allowed {
        log_off,
        disconnect,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub verb: Verb,
    pub id: String,
    pub user: String,
    pub route: Route,
    pub mine: bool,
}

pub enum Msg {
    Listed {
        rows: Vec<Row>,
        may: May,
    },
    /// logind signalled a change to its sessions ([`follow`]).
    Changed,
    /// A job ended; what to tell of a failure, None for a dismissed prompt.
    Done(Job, Result<(), Option<Told>>),
}

/// The event loop's channel, which a send wakes.
#[derive(Clone)]
pub struct Post {
    pub tx: Sender<Msg>,
    pub wake: repriseapp::Waker,
}

impl Post {
    /// False once the receiver is gone.
    pub fn send(&self, m: Msg) -> bool {
        let sent = self.tx.send(m).is_ok();
        if sent {
            self.wake.wake();
        }
        sent
    }
}

/// Posts [`Msg::Listed`] each time it is asked; reads asked while one runs are taken together.
pub fn spawn(post: Post, own: Option<String>) -> Sender<()> {
    let (tx, rx) = channel::<()>();
    std::thread::spawn(move || reader(&rx, &post, own.as_deref()));
    tx
}

fn reader(rx: &Receiver<()>, post: &Post, own: Option<&str>) {
    while rx.recv().is_ok() {
        rx.try_iter().for_each(drop);
        let sessions = reprisebus::sessions::read().unwrap_or_else(|e| {
            log::info!("logind sessions: {e}");
            Vec::new()
        });
        let remote = own.and_then(|_| reprisebus::remote::status());
        let rows = rows(
            sessions,
            reprisefs::sysinfo::full_name,
            own,
            remote.as_ref(),
        );
        let may = May {
            log_off: reprisebus::sessions::may(reprisebus::sessions::MANAGE),
            lock: reprisebus::sessions::may(reprisebus::sessions::LOCK),
        };
        if !post.send(Msg::Listed { rows, may }) {
            return;
        }
    }
}

/// Posts a [`Msg::Changed`] for each change logind or the Remote Desktop server signals, until the
/// window is gone.
pub fn follow(post: Post) {
    let remote = post.clone();
    std::thread::spawn(move || {
        reprisebus::sessions::follow(|| post.send(Msg::Changed));
    });
    std::thread::spawn(move || {
        reprisebus::remote::follow(|| remote.send(Msg::Changed));
    });
}

pub fn run(job: Job, post: Post) {
    std::thread::spawn(move || {
        let r = match (job.route, job.verb) {
            (Route::Compositor, Verb::LogOff) => {
                compositor(reprisebus::tray::log_off(&job.id), job.verb)
            }
            (Route::Compositor, Verb::Disconnect) => {
                compositor(reprisebus::tray::disconnect(&job.id), job.verb)
            }
            (Route::Logind, Verb::LogOff) => reprisebus::sessions::terminate_session(&job.id),
            (Route::Logind, Verb::Disconnect) => reprisebus::sessions::lock_session(&job.id),
            (Route::Refused, _) => Err(Some(Told::NotAllowed)),
        };
        post.send(Msg::Done(job, r));
    });
}

/// False: the desktop is locked, has no login screen to go to, or runs in another session.
fn compositor(
    answer: Result<bool, impl std::fmt::Display>,
    verb: Verb,
) -> Result<(), Option<Told>> {
    match answer {
        Ok(true) => Ok(()),
        Ok(false) => {
            let verb = match verb {
                Verb::LogOff => "log-off",
                Verb::Disconnect => "disconnect",
            };
            Err(Some(Told::Text(tr!("own-session-refused", verb = verb))))
        }
        Err(e) => {
            log::warn!("the compositor: {e}");
            Err(Some(Told::Text(e.to_string())))
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
