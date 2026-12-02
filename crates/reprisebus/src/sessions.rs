//! logind's sessions over the system bus: [`list`] reads them, [`follow`] tells when they
//! change, and [`terminate_session`], [`terminate_user`] and [`lock_session`] act on them,
//! letting polkit ask for an administrator's password, as [`stop_lingering`] does on a user.

use std::path::{Path, PathBuf};
use std::time::Duration;

use zbus::proxy::MethodFlags;
use zbus::{Connection, OwnedObjectPath, Proxy};

use crate::Props;
use crate::polkit::Told;

const DEST: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";
/// logind's flags of lingering users, a file named after each.
const LINGER_DIR: &str = "/var/lib/systemd/linger";
const SESSIONS: &str = "/org/freedesktop/login1/session";
/// polkit's action for ending another user's sessions.
pub const MANAGE: &str = "org.freedesktop.login1.manage";
/// polkit's action for locking another user's sessions.
pub const LOCK: &str = "org.freedesktop.login1.lock-sessions";

/// One logind session, as its object's properties have it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub uid: u32,
    /// The user's login name.
    pub user: String,
    /// "" for a session on no seat.
    pub seat: String,
    /// 0 for a session on no VT.
    pub vt: u32,
    /// "user", "greeter", "lock-screen", "background", "manager", or one of their variants.
    pub class: String,
    /// "online", "active" or "closing".
    pub state: String,
    /// The session is its seat's foreground one; logind says so of every session on no seat.
    pub active: bool,
    pub locked: bool,
    pub remote: bool,
    pub remote_host: String,
    /// The PAM service that opened it.
    pub service: String,
    /// logind's `Type`: "wayland", "x11", "tty", "mir" or "unspecified".
    pub kind: String,
}

impl Session {
    /// A session a person logged on with, not a login screen's or a service's, and not closing.
    pub fn is_person(&self) -> bool {
        self.class.starts_with("user") && self.state != "closing"
    }

    /// A desktop runs in it, which may hold unsaved work only its own compositor can ask about.
    pub fn is_graphical(&self) -> bool {
        matches!(self.kind.as_str(), "wayland" | "x11" | "mir")
    }
}

/// The [`Session`] a `GetAll` of a session object read; None without an id.
pub fn session_of(p: &Props) -> Option<Session> {
    let text = |k| crate::prop::<String>(p, k).unwrap_or_default();
    let flag = |k| crate::prop::<bool>(p, k).unwrap_or(false);
    let id = crate::prop::<String>(p, "Id").filter(|id| !id.is_empty())?;
    let uid = crate::prop::<(u32, OwnedObjectPath)>(p, "User").map_or(0, |(uid, _)| uid);
    let seat =
        crate::prop::<(String, OwnedObjectPath)>(p, "Seat").map_or_else(String::new, |s| s.0);
    Some(Session {
        id,
        uid,
        user: text("Name"),
        seat,
        vt: crate::prop::<u32>(p, "VTNr").unwrap_or(0),
        class: text("Class"),
        state: text("State"),
        active: flag("Active"),
        locked: flag("LockedHint"),
        remote: flag("Remote"),
        remote_host: text("RemoteHost"),
        service: text("Service"),
        kind: text("Type"),
    })
}

async fn call(
    conn: &Connection,
    method: &str,
    body: &(impl serde::Serialize + zbus::DynamicType),
) -> zbus::Result<zbus::Message> {
    conn.call_method(Some(DEST), PATH, Some(MANAGER), method, body)
        .await
}

/// Every session logind has. One that ends while it is read is left out.
pub async fn list(conn: &Connection) -> zbus::Result<Vec<Session>> {
    type Listed = Vec<(String, u32, String, String, OwnedObjectPath)>;
    let listed: Listed = call(conn, "ListSessions", &())
        .await?
        .body()
        .deserialize()?;
    let mut out = Vec::new();
    for (id, .., path) in listed {
        let read = conn
            .call_method(
                Some(DEST),
                path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &(SESSION,),
            )
            .await
            .and_then(|r| r.body().deserialize::<Props>());
        match read {
            Ok(p) => out.extend(session_of(&p)),
            Err(e) => log::info!("session {id}: {e}"),
        }
    }
    Ok(out)
}

/// [`list`] on the system bus, blocking.
pub fn read() -> zbus::Result<Vec<Session>> {
    let conn = crate::system()?;
    crate::wait(list(&conn))
}

/// Whether polkit may let this user take `action` ([`MANAGE`], [`LOCK`]) on other users'
/// sessions, at once or after a password. True when polkit does not answer, so logind itself
/// says no.
pub fn may(action: &str) -> bool {
    match crate::system() {
        Ok(conn) => {
            crate::wait(crate::polkit::verdict(&conn, action)) != crate::polkit::Verdict::Refused
        }
        Err(_) => true,
    }
}

/// Calls `changed` once subscribed and then each time a session starts, ends or changes state,
/// until it returns false, connecting again after the bus or logind goes. The first call covers
/// what changed before the subscription. Blocks.
pub fn follow(mut changed: impl FnMut() -> bool) {
    let mut pause = Duration::ZERO;
    loop {
        let start = std::time::Instant::now();
        let gone = match crate::system() {
            Ok(conn) => crate::wait(changes(&conn, &mut changed)),
            Err(e) => {
                log::info!("no system bus: {e}");
                false
            }
        };
        if gone {
            return;
        }
        pause = crate::reconnect_pause(pause, start.elapsed());
        std::thread::sleep(pause);
    }
}

/// [`follow`] on `conn` until logind leaves or the stream ends; true once `changed` returned
/// false.
async fn changes(conn: &Connection, changed: &mut impl FnMut() -> bool) -> bool {
    use futures_util::StreamExt as _;
    let manager = ["SessionNew", "SessionRemoved"].map(|member| {
        zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .path(PATH)
            .interface(MANAGER)
            .member(member)
            .build()
            .map(Into::into)
    });
    let props = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .path_namespace(SESSIONS)
        .interface("org.freedesktop.DBus.Properties")
        .member("PropertiesChanged")
        .add_arg(SESSION)
        .build()
        .map(Into::into);
    let rules = (manager.into_iter().chain([props]))
        .filter_map(|r| r.inspect_err(|e| log::warn!("no match rule: {e}")).ok())
        .collect();
    let mut signals = crate::signals(conn, DEST, rules).await;
    if !changed() {
        return true;
    }
    while let Some(signal) = signals.next().await {
        if matches!(signal, crate::Signal::OwnerChanged) {
            return false;
        }
        if !changed() {
            return true;
        }
    }
    false
}

/// How long [`terminate_user`] waits for logind to drop the user after it answered.
const USER_GONE: Duration = Duration::from_secs(5);
/// logind's answer to `TerminateUser` for a user with nothing left to end.
const NO_SUCH_USER: &str = "org.freedesktop.login1.NoSuchUser";

/// Calls `method` on logind's manager on `conn`, letting polkit ask for a password.
async fn interactive(
    conn: &Connection,
    method: &str,
    body: &(impl serde::Serialize + zbus::DynamicType),
) -> zbus::Result<()> {
    let manager = Proxy::new(conn, DEST, PATH, MANAGER).await?;
    let call =
        manager.call_with_flags::<_, _, ()>(method, MethodFlags::ALLOW_INTERACTIVE_AUTH, body);
    crate::polkit::asking(crate::polkit::PROMPT_TIMEOUT, true, call)
        .await
        .map(drop)
}

/// What to tell of `ran`, logind's answer to `method`: None for a dismissed prompt.
fn told(method: &str, ran: zbus::Result<()>) -> Result<(), Option<Told>> {
    ran.map_err(|e| {
        log::warn!("logind {method}: {e}");
        crate::error::to_tell(e, crate::polkit::dismissed)
    })
}

/// [`interactive`] on the system bus, blocking until logind answers.
fn act(
    method: &str,
    body: &(impl serde::Serialize + zbus::DynamicType),
) -> Result<(), Option<Told>> {
    let ran = crate::system().and_then(|conn| crate::wait(interactive(&conn, method, body)));
    told(method, ran)
}

/// Ends session `id`: logind stops its processes. Blocks until logind answers.
pub fn terminate_session(id: &str) -> Result<(), Option<Told>> {
    act("TerminateSession", &(id,))
}

/// Ends every session of user `uid`. logind answers once its processes are signalled, so this
/// then waits, at most [`USER_GONE`], for logind to drop the user. A lingering user stays. A
/// user logind no longer lists counts as ended.
pub fn terminate_user(uid: u32) -> Result<(), Option<Told>> {
    use futures_util::StreamExt as _;
    let ran = crate::system().and_then(|conn| {
        crate::wait(async {
            let rule = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .path(PATH)
                .interface(MANAGER)
                .member("UserRemoved")
                .build()?;
            // Subscribed before the call, so a removal while it runs is seen.
            let mut removed = crate::signals(&conn, DEST, vec![rule.into()]).await;
            match interactive(&conn, "TerminateUser", &(uid,)).await {
                Err(e) if crate::error::name(&e).is_some_and(|n| n == NO_SUCH_USER) => {
                    return Ok(());
                }
                r => r?,
            }
            let gone = async {
                while let Some(s) = removed.next().await {
                    let crate::Signal::Message(m) = s else {
                        break;
                    };
                    let body = m.body();
                    if body
                        .deserialize::<(u32, OwnedObjectPath)>()
                        .is_ok_and(|b| b.0 == uid)
                    {
                        break;
                    }
                }
                Ok(())
            };
            if crate::within(USER_GONE, gone).await.is_err() {
                log::info!("user {uid} is still listed {USER_GONE:?} after TerminateUser");
            }
            Ok(())
        })
    });
    told("TerminateUser", ran)
}

/// Locks session `id`: its desktop shows its lock. Blocks until logind answers.
pub fn lock_session(id: &str) -> Result<(), Option<Told>> {
    act("LockSession", &(id,))
}

/// Turns lingering off for user `uid`, named `login`, when its flag is in [`LINGER_DIR`]; true
/// when it was. logind no longer lists a lingering user whose sessions ended, so the file decides.
pub fn stop_lingering(uid: u32, login: &str) -> Result<bool, Option<Told>> {
    if !linger_flag(Path::new(LINGER_DIR), login).is_some_and(|f| f.exists()) {
        return Ok(false);
    }
    act("SetUserLinger", &(uid, false, true)).map(|()| true)
}

/// Turns lingering back on for user `uid`, which [`stop_lingering`] turned off.
pub fn resume_lingering(uid: u32) -> Result<(), Option<Told>> {
    act("SetUserLinger", &(uid, true, true))
}

/// The flag file of user `login` in `dir`; None for a name that is no plain file name there.
fn linger_flag(dir: &Path, login: &str) -> Option<PathBuf> {
    let plain = !login.is_empty() && !login.starts_with('.') && !login.contains('/');
    plain.then(|| dir.join(login))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linger_flag_is_a_plain_file_in_the_folder() {
        let dir = Path::new("/var/lib/systemd/linger");
        assert_eq!(linger_flag(dir, "jo"), Some(dir.join("jo")));
        for bad in ["", ".", "..", ".hidden", "a/b", "../etc"] {
            assert_eq!(linger_flag(dir, bad), None, "{bad:?}");
        }
    }
    use zbus::{ObjectPath, OwnedVariant, Variant};

    fn props(pairs: Vec<(&str, Variant<'_>)>) -> Props {
        pairs
            .into_iter()
            .map(|(k, v)| (k.to_string(), OwnedVariant::try_from(v).unwrap()))
            .collect()
    }

    #[test]
    fn a_session_object_reads_as_its_user_seat_and_state() {
        let p = props(vec![
            ("Id", "3".into()),
            (
                "User",
                Variant::from((1001u32, ObjectPath::try_from("/u").unwrap())),
            ),
            ("Name", "emma".into()),
            (
                "Seat",
                Variant::from(("seat0", ObjectPath::try_from("/s").unwrap())),
            ),
            ("VTNr", 2u32.into()),
            ("Class", "user".into()),
            ("State", "online".into()),
            ("Active", false.into()),
            ("LockedHint", true.into()),
            ("Remote", false.into()),
            ("RemoteHost", "".into()),
            ("Service", "reprise-login".into()),
            ("Type", "wayland".into()),
        ]);
        assert_eq!(
            session_of(&p),
            Some(Session {
                id: "3".into(),
                uid: 1001,
                user: "emma".into(),
                seat: "seat0".into(),
                vt: 2,
                class: "user".into(),
                state: "online".into(),
                active: false,
                locked: true,
                remote: false,
                remote_host: String::new(),
                service: "reprise-login".into(),
                kind: "wayland".into(),
            })
        );
        assert_eq!(
            session_of(&props(vec![("Name", "x".into())])),
            None,
            "no id"
        );
    }

    #[test]
    fn only_a_person_s_open_sessions_count() {
        let s = |class: &str, state: &str| Session {
            class: class.into(),
            state: state.into(),
            ..Session::default()
        };
        assert!(s("user", "active").is_person());
        assert!(s("user-early", "online").is_person());
        assert!(
            !s("user", "closing").is_person(),
            "logged off, processes left"
        );
        assert!(!s("greeter", "active").is_person());
        assert!(!s("manager", "online").is_person());
        assert!(!s("background", "online").is_person());
    }
}
