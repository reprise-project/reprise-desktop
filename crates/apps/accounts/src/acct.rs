//! AccountsService over the system bus. Calls block until polkit is answered through the session agent; run them off the event loop.

use reprisekit::tr;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use futures_util::StreamExt;

use zbus::{OwnedObjectPath, OwnedVariant};
use zeroize::Zeroizing;

use reprisebus::logind;

use crate::passwd;

const DEST: &str = "org.freedesktop.Accounts";
const PATH: &str = "/org/freedesktop/Accounts";
const IFACE: &str = "org.freedesktop.Accounts";
const USER_IFACE: &str = "org.freedesktop.Accounts.User";

const READ_TIMEOUT: Duration = Duration::from_secs(5);
const APPLY_TIMEOUT: Duration = reprisebus::polkit::PROMPT_TIMEOUT;
/// DeleteUser with its files returns once `userdel -r` has removed the home.
const DELETE_TIMEOUT: Duration = Duration::from_secs(3600);

/// The first and past-the-last uid of a person's account, as login.defs
/// hands them out.
const UID_MIN: u32 = 1000;
const UID_MAX: u32 = 60000;

const TYPE_STANDARD: i32 = 0;
const TYPE_ADMIN: i32 = 1;

const PKEXEC: &str = "/usr/bin/pkexec";
const CHAGE: &str = "/usr/bin/chage";
const INSTALL: &str = "/usr/bin/install";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct User {
    pub path: String,
    pub uid: u32,
    pub login: String,
    pub real_name: String,
    pub admin: bool,
    pub icon: String,
    pub home: String,
    pub you: bool,
    /// The account has a session a person logged on with open.
    pub logged_on: bool,
    /// logind lists a session of the account that is not closing, of any class: a log on, the
    /// user manager of a lingering account, a cron or at job. Delete waits until none is left.
    pub online: bool,
    pub password_mode: PasswordMode,
}

/// AccountsService's `PasswordMode`, read from the shadow entry; on your own account
/// [`yours`] tells an `AtLogin` with no password as `Empty`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PasswordMode {
    #[default]
    Regular,
    /// The password was last changed on day 0: it must be changed at the next login. On
    /// another's account it may be empty until then.
    AtLogin,
    /// An empty password.
    Empty,
}

impl User {
    pub fn shown_name(&self) -> &str {
        if self.real_name.trim().is_empty() {
            &self.login
        } else {
            &self.real_name
        }
    }

    /// The name and, after a full name, the user name: "Jo Doe (jo)".
    pub fn named(&self) -> String {
        match self.real_name.trim() {
            "" => self.login.clone(),
            name => format!("{name} ({})", self.login),
        }
    }

    pub fn kind(&self) -> String {
        if self.admin {
            tr!("account-administrator")
        } else {
            tr!("account-standard")
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    RealName {
        path: String,
        name: String,
    },
    Admin {
        path: String,
        admin: bool,
    },
    /// A PNG at `file`, which the daemon copies in. For your own account
    /// an existing `~/.face` and `~/.face.icon` take the same picture.
    Picture {
        path: String,
        file: PathBuf,
        you: bool,
    },
    Password {
        path: String,
        password: Zeroizing<String>,
    },
    /// The account keeps its password and must pick a new one at its next login.
    Expire {
        path: String,
    },
    OwnPassword {
        current: Zeroizing<String>,
        new: Zeroizing<String>,
    },
    Create {
        login: String,
        real_name: String,
        admin: bool,
        password: Zeroizing<String>,
        /// Ask for a new password at the first login.
        expire: bool,
    },
    /// Turns the account's lingering off, then deletes it; a delete that fails turns it back on.
    /// Kept files are handed to root, as the next account may be given the same uid.
    Delete {
        uid: u32,
        remove_files: bool,
    },
    /// Ends every session of account `uid`.
    LogOff {
        uid: u32,
    },
}

async fn connect(timeout: Duration) -> zbus::Result<zbus::Connection> {
    zbus::connection::Builder::system()
        .method_timeout(timeout)
        .build()
        .await
}

pub fn people(passwd: &str) -> Vec<String> {
    passwd
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            let uid: u32 = f.get(2)?.parse().ok()?;
            let shell = f.get(6).copied().unwrap_or("");
            let nologin = shell.ends_with("/nologin") || shell.ends_with("/false");
            ((UID_MIN..UID_MAX).contains(&uid) && !nologin).then(|| f[0].to_string())
        })
        .collect()
}

fn text(m: &HashMap<String, OwnedVariant>, k: &str) -> String {
    m.get(k)
        .and_then(|v| v.downcast_ref::<&str>().ok())
        .unwrap_or_default()
        .to_string()
}

fn user_of(path: &str, m: &HashMap<String, OwnedVariant>, me: u32) -> Option<User> {
    let system = m
        .get("SystemAccount")
        .and_then(|v| v.downcast_ref::<bool>().ok())
        .unwrap_or(false);
    if system {
        return None;
    }
    let uid = m.get("Uid").and_then(|v| v.downcast_ref::<u64>().ok())? as u32;
    let kind = m
        .get("AccountType")
        .and_then(|v| v.downcast_ref::<i32>().ok())
        .unwrap_or(TYPE_STANDARD);
    let password_mode = mode_of(m.get("PasswordMode"));
    Some(User {
        path: path.into(),
        uid,
        login: text(m, "UserName"),
        real_name: text(m, "RealName"),
        admin: kind == TYPE_ADMIN,
        icon: text(m, "IconFile"),
        home: text(m, "HomeDirectory"),
        you: uid == me,
        logged_on: false,
        online: false,
        password_mode,
    })
}

/// Your own account's mode: AccountsService reports `AtLogin` whenever the password was last
/// changed on day 0, with or without one, so `has_none` is asked then.
pub fn yours(mode: PasswordMode, has_none: impl FnOnce() -> bool) -> PasswordMode {
    match mode {
        PasswordMode::AtLogin if has_none() => PasswordMode::Empty,
        _ => mode,
    }
}

fn mode_of(v: Option<&OwnedVariant>) -> PasswordMode {
    match v.and_then(|v| v.downcast_ref::<i32>().ok()) {
        Some(1) => PasswordMode::AtLogin,
        Some(2) => PasswordMode::Empty,
        _ => PasswordMode::Regular,
    }
}

pub fn sort(users: &mut [User]) {
    users.sort_by(|a, b| {
        b.you.cmp(&a.you).then_with(|| {
            a.shown_name()
                .to_lowercase()
                .cmp(&b.shown_name().to_lowercase())
        })
    });
}

/// Your own account, without its sessions and password mode.
pub fn own() -> zbus::Result<User> {
    // SAFETY: getuid cannot fail and touches no memory.
    let me = unsafe { libc::getuid() };
    zbus::block_on(async {
        let conn = connect(READ_TIMEOUT).await?;
        let found = conn
            .call_method(
                Some(DEST),
                PATH,
                Some(IFACE),
                "FindUserById",
                &(i64::from(me),),
            )
            .await?;
        let path: OwnedObjectPath = found.body().deserialize()?;
        let props = conn
            .call_method(
                Some(DEST),
                path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &(USER_IFACE,),
            )
            .await?;
        let m: HashMap<String, OwnedVariant> = props.body().deserialize()?;
        user_of(path.as_str(), &m, me)
            .ok_or_else(|| zbus::Error::Failure("a system account has no picture".into()))
    })
}

/// Every person's account. AccountsService lists the ones it has seen;
/// the rest of passwd's people are looked up by name, which makes it
/// know them too.
pub fn read() -> zbus::Result<Vec<User>> {
    // SAFETY: getuid cannot fail and touches no memory.
    let me = unsafe { libc::getuid() };
    zbus::block_on(async {
        let conn = connect(READ_TIMEOUT).await?;
        let reply = conn
            .call_method(Some(DEST), PATH, Some(IFACE), "ListCachedUsers", &())
            .await?;
        let mut paths: Vec<OwnedObjectPath> = reply.body().deserialize()?;
        let mut extra: Vec<OwnedObjectPath> = Vec::new();
        let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        for login in people(&passwd) {
            match conn
                .call_method(
                    Some(DEST),
                    PATH,
                    Some(IFACE),
                    "FindUserByName",
                    &(login.as_str(),),
                )
                .await
            {
                Ok(r) => extra.push(r.body().deserialize()?),
                Err(e) => log::warn!("FindUserByName {login}: {e}"),
            }
        }
        if let Ok(r) = conn
            .call_method(
                Some(DEST),
                PATH,
                Some(IFACE),
                "FindUserById",
                &(i64::from(me),),
            )
            .await
        {
            extra.push(r.body().deserialize()?);
        }
        for p in extra {
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
        let mut users = Vec::new();
        for p in paths {
            // A user deleted since the listing is left out, not the whole list.
            let read = conn
                .call_method(
                    Some(DEST),
                    p.as_str(),
                    Some("org.freedesktop.DBus.Properties"),
                    "GetAll",
                    &(USER_IFACE,),
                )
                .await
                .and_then(|r| r.body().deserialize::<HashMap<String, OwnedVariant>>());
            match read {
                Ok(m) => users.extend(user_of(p.as_str(), &m, me)),
                Err(e) => log::warn!("GetAll {}: {e}", p.as_str()),
            }
        }
        for u in &mut users {
            (u.logged_on, u.online) =
                sessions_open(&logind::user_record(u.uid), logind::session_record);
            if u.you {
                u.password_mode = yours(u.password_mode, passwd::own_has_none);
            }
        }
        sort(&mut users);
        Ok(users)
    })
}

/// The password mode of the account at `path` as AccountsService has it now, told apart
/// through [`yours`] when it is `you`.
pub fn password_mode(path: &str, you: bool) -> zbus::Result<PasswordMode> {
    zbus::block_on(async {
        let conn = connect(READ_TIMEOUT).await?;
        let reply = conn
            .call_method(
                Some(DEST),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(USER_IFACE, "PasswordMode"),
            )
            .await?;
        let v: OwnedVariant = reply.body().deserialize()?;
        let mode = mode_of(Some(&v));
        Ok(if you {
            yours(mode, passwd::own_has_none)
        } else {
            mode
        })
    })
}

/// What AccountsService announced while the program is open.
#[derive(Debug, PartialEq, Eq)]
pub enum Told {
    /// The `PasswordMode` of the account at this object path changed.
    Mode(String),
    /// An account was added or deleted, here or by another program.
    Accounts,
}

/// Send what AccountsService announces about the accounts, until `told` is dropped, waking the
/// host after each.
pub fn follow(told: Sender<Told>, waker: repriseapp::Waker) {
    let spawned = std::thread::Builder::new()
        .name("reprise-accounts-follow".into())
        .spawn(move || zbus::block_on(follow_bus(told, waker)));
    if let Err(e) = spawned {
        log::warn!("could not start the account signal thread: {e}");
    }
}

async fn follow_bus(told: Sender<Told>, waker: repriseapp::Waker) {
    let conn = match connect(READ_TIMEOUT).await {
        Ok(c) => c,
        Err(e) => {
            log::info!("account changes are not followed: {e}");
            return;
        }
    };
    let signal = || zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal);
    let rules = [
        signal()
            .interface("org.freedesktop.DBus.Properties")
            .member("PropertiesChanged")
            .add_arg(USER_IFACE),
        signal().interface(IFACE).member("UserAdded"),
        signal().interface(IFACE).member("UserDeleted"),
    ];
    let rules = rules.into_iter().map(|r| r.build().map(Into::into));
    let rules: Vec<zbus::OwnedMatchRule> = match rules.collect() {
        Ok(r) => r,
        Err(e) => {
            log::warn!("no match rule for account changes: {e}");
            return;
        }
    };
    let mut signals = reprisebus::signals(&conn, DEST, rules).await;
    while let Some(signal) = signals.next().await {
        let reprisebus::Signal::Message(m) = signal else {
            continue;
        };
        let Some(t) = told_by(&m) else {
            continue;
        };
        if told.send(t).is_err() {
            return;
        }
        waker.wake();
    }
}

fn told_by(m: &zbus::Message) -> Option<Told> {
    let h = m.header();
    match (
        h.interface().map(|i| i.as_str()),
        h.member().map(|m| m.as_str()),
    ) {
        (Some(IFACE), Some("UserAdded" | "UserDeleted")) => Some(Told::Accounts),
        _ => h
            .path()
            .filter(|_| names_mode(m))
            .map(|p| Told::Mode(p.to_string())),
    }
}

/// Whether a `PropertiesChanged` changes or invalidates `PasswordMode`.
fn names_mode(m: &zbus::Message) -> bool {
    type Changed = (String, HashMap<String, OwnedVariant>, Vec<String>);
    m.body()
        .deserialize::<Changed>()
        .is_ok_and(|(_, changed, invalidated)| {
            changed.contains_key("PasswordMode") || invalidated.iter().any(|p| p == "PasswordMode")
        })
}

/// Where the accounts are read and changed. Under test none, so nothing reaches the system
/// bus or `passwd`.
#[derive(Clone, Copy)]
pub struct Sources {
    pub read: fn() -> zbus::Result<Vec<User>>,
    pub password_mode: fn(&str, bool) -> zbus::Result<PasswordMode>,
    pub apply: fn(&[Op]) -> Result<(), Failure>,
}

impl Default for Sources {
    fn default() -> Sources {
        if cfg!(test) {
            Sources {
                read: || Err(zbus::Error::Failure("no accounts under test".into())),
                password_mode: |_, _| Err(zbus::Error::Failure("no accounts under test".into())),
                apply: |_| Err(Failure::Text("no accounts under test".into())),
            }
        } else {
            Sources {
                read,
                password_mode,
                apply,
            }
        }
    }
}

/// Why [`apply`] stopped.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The password prompt was dismissed: nothing to tell.
    Dismissed,
    Text(String),
}

impl From<String> for Failure {
    fn from(text: String) -> Failure {
        Failure::Text(text)
    }
}

/// Why an only administrator cannot be made standard or deleted.
pub fn only_admin() -> String {
    tr!("account-only-admin")
}

/// Whether logind's user `record` lists a session a person logged on with, and whether it lists
/// any session, reading each session's record with `session_record`.
pub fn sessions_open(record: &str, session_record: impl Fn(&str) -> String) -> (bool, bool) {
    let online = logind::online_sessions(record);
    let person = (online.iter()).any(|id| logind::is_person_session(&session_record(id)));
    (person, !online.is_empty())
}

/// Why `u` cannot be deleted while it has sessions.
pub fn logged_on_text(u: &User) -> String {
    let on = if u.logged_on { "yes" } else { "no" };
    tr!("account-logged-on", name = u.named(), on = on)
}

/// Why `ops` must not run against the accounts as `rows` has them: a Delete of a logged-on
/// account, or a demotion or Delete that leaves no administrator.
pub fn refusal(ops: &[Op], rows: &[User]) -> Option<String> {
    let deleted = |u: &User| {
        ops.iter()
            .any(|op| matches!(op, Op::Delete { uid, .. } if *uid == u.uid))
    };
    let demoted = |u: &User| {
        ops.iter()
            .any(|op| matches!(op, Op::Admin { path, admin: false } if *path == u.path))
    };
    if let Some(u) = rows.iter().find(|u| deleted(u) && u.online) {
        return Some(logged_on_text(u));
    }
    let admins = rows.iter().filter(|u| u.admin);
    if admins.clone().next().is_some() && admins.clone().all(|u| deleted(u) || demoted(u)) {
        return Some(only_admin());
    }
    None
}

pub fn apply(ops: &[Op]) -> Result<(), Failure> {
    removing_pictures(ops, |ops| {
        check_fresh(ops)?;
        zbus::block_on(async {
            let conn = connect(APPLY_TIMEOUT).await.map_err(|e| e.to_string())?;
            for (i, op) in ops.iter().enumerate() {
                run(&conn, op).await.map_err(|why| told(ops, i, why))?;
            }
            Ok(())
        })
    })
}

/// Why an expiry failed after the new password before it was set.
pub fn password_kept() -> String {
    tr!("account-password-kept")
}

/// What to tell of `why`, the failure of `ops[i]`. An expiry after a new password says that
/// password was set, even for a dismissed prompt.
fn told(ops: &[Op], i: usize, why: Failure) -> Failure {
    let set = ops[..i].iter().any(|op| matches!(op, Op::Password { .. }));
    match &ops[i] {
        Op::Expire { .. } if set => Failure::Text(format!("{}{}", password_kept(), and_why(why))),
        _ => why,
    }
}

/// AccountsService refuses none of what [`refusal`] does, so `ops` that delete or demote are
/// checked against a fresh read.
fn check_fresh(ops: &[Op]) -> Result<(), Failure> {
    let risky = ops
        .iter()
        .any(|op| matches!(op, Op::Delete { .. } | Op::Admin { admin: false, .. }));
    if !risky {
        return Ok(());
    }
    let rows = read().map_err(|e| {
        log::error!("reading the accounts before a change: {e}");
        tr!("account-unreadable")
    })?;
    match refusal(ops, &rows) {
        Some(why) => Err(Failure::Text(why)),
        None => Ok(()),
    }
}

/// Runs `call`, then deletes the saved pictures its `Op::Picture`s name: the daemon has copied
/// them by the time `SetIconFile` returns, and a retried Apply saves a new one.
fn removing_pictures(
    ops: &[Op],
    call: impl FnOnce(&[Op]) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let done = call(ops);
    remove_pictures(ops);
    done
}

/// Deletes the saved pictures `ops` name, for ops that ran or were dropped.
pub fn remove_pictures(ops: &[Op]) {
    for op in ops {
        if let Op::Picture { file, .. } = op {
            let _ = std::fs::remove_file(file);
        }
    }
}

async fn run(conn: &zbus::Connection, op: &Op) -> Result<(), Failure> {
    match op {
        Op::RealName { path, name } => {
            user_call(conn, path, "SetRealName", &(name.as_str(),)).await
        }
        Op::Admin { path, admin } => {
            let t = if *admin { TYPE_ADMIN } else { TYPE_STANDARD };
            user_call(conn, path, "SetAccountType", &(t,)).await
        }
        Op::Picture { path, file, you } => {
            if *you {
                update_face(file);
            }
            let f = file.to_string_lossy();
            user_call(conn, path, "SetIconFile", &(f.as_ref(),)).await
        }
        Op::Password { path, password } => {
            let hash = passwd::crypt(password)?;
            user_call(conn, path, "SetPassword", &(hash.as_str(), "")).await
        }
        Op::Expire { path } => expire(&user_name(conn, path).await?),
        Op::OwnPassword { current, new } => {
            let (current, new) = (current.clone(), new.clone());
            // passwd talks over a terminal and waits on its own pace:
            // it runs on a thread of its own, off the bus's executor.
            let changed = std::thread::spawn(move || passwd::change_own(&current, &new))
                .join()
                .map_err(|_| tr!("account-passwd-stopped"))?;
            Ok(changed?)
        }
        Op::Create {
            login,
            real_name,
            admin,
            password,
            expire: then_expire,
        } => {
            let t = if *admin { TYPE_ADMIN } else { TYPE_STANDARD };
            let path: OwnedObjectPath = interactive(
                conn,
                PATH,
                IFACE,
                "CreateUser",
                &(login.as_str(), real_name.as_str(), t),
                APPLY_TIMEOUT,
            )
            .await?;
            // A new account is locked until SetPassword gives it one.
            let path = path.as_str().to_string();
            let unset = |why| {
                Failure::Text(tr!(
                    "account-made-password-unset",
                    login = login.as_str(),
                    why = and_why(why)
                ))
            };
            let hash = passwd::crypt(password).map_err(|e| unset(e.into()))?;
            user_call(conn, &path, "SetPassword", &(hash.as_str(), ""))
                .await
                .map_err(unset)?;
            if *then_expire {
                expire(login).map_err(|why| {
                    Failure::Text(tr!(
                        "account-made-not-expired",
                        login = login.as_str(),
                        why = and_why(why)
                    ))
                })?;
            }
            Ok(())
        }
        Op::LogOff { uid } => {
            reprisebus::sessions::terminate_user(*uid).map_err(|told| match told {
                None => Failure::Dismissed,
                Some(told) => Failure::Text(tr!(
                    "account-log-off-failed",
                    why = reprisebus::told_text!(told)
                )),
            })
        }
        Op::Delete { uid, remove_files } => {
            let (login, home) = match repriselogin::users::by_uid(*uid) {
                Ok(entry) => entry.map(|e| (e.name, e.home)).unwrap_or_default(),
                Err(e) => {
                    let why = e.to_string();
                    return Err(Failure::Text(tr!("account-name-unreadable", why = why)));
                }
            };
            let stopped =
                reprisebus::sessions::stop_lingering(*uid, &login).map_err(|told| match told {
                    None => Failure::Dismissed,
                    Some(told) => Failure::Text(tr!(
                        "account-linger-failed",
                        why = reprisebus::told_text!(told)
                    )),
                })?;
            let answer = ask::<_, ()>(
                conn,
                PATH,
                IFACE,
                "DeleteUser",
                &(i64::from(*uid), *remove_files),
                if *remove_files {
                    DELETE_TIMEOUT
                } else {
                    APPLY_TIMEOUT
                },
            )
            .await;
            let definite = (answer.as_ref().err())
                .is_some_and(|e| answered(reprisebus::error::name(e).as_deref()));
            let Err(why) = replied("DeleteUser", answer) else {
                if *remove_files {
                    return Ok(());
                }
                return lock_kept(&home, *uid, &login, may_lock, pkexec);
            };
            let names = repriselogin::users::by_uid(*uid).map(|e| e.map(|e| e.name));
            let left = left_behind(&login, names);
            // A timeout or a lost connection after userdel ran still leaves the home to lock.
            if left == Left::Gone && !*remove_files {
                lock_kept(&home, *uid, &login, may_lock, pkexec)?;
            }
            if !stopped {
                return Err(why);
            }
            Err(relinger(why, definite, left, || {
                reprisebus::sessions::resume_lingering(*uid)
            }))
        }
    }
}

/// Where an account named `login` stands after a delete that failed, from the name its uid now
/// has in passwd: a uid gone or given to another name is no account left behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Left {
    Kept,
    Gone,
    Unknown,
}

fn left_behind(login: &str, now: std::io::Result<Option<String>>) -> Left {
    match now {
        Ok(Some(name)) if name == login => Left::Kept,
        Ok(_) => Left::Gone,
        Err(_) => Left::Unknown,
    }
}

/// Whether the error `name` a call ended with is AccountsService's own refusal or failure, which
/// leaves the account as it was; a timeout or a lost connection says nothing of how far it got.
fn answered(name: Option<&str>) -> bool {
    matches!(
        name,
        Some(
            "org.freedesktop.Accounts.Error.PermissionDenied"
                | "org.freedesktop.Accounts.Error.Failed"
        )
    )
}

/// What to tell of a delete that failed with `why` after lingering was turned off: an account
/// `left` as a `definite` answer left it gets lingering back through `resume`; any other account
/// still there is told lingering is off.
fn relinger(
    why: Failure,
    definite: bool,
    left: Left,
    resume: impl FnOnce() -> Result<(), Option<reprisebus::polkit::Told>>,
) -> Failure {
    let not_restored = |case: &str, why: String| {
        Failure::Text(tr!("account-linger-not-restored", case = case, why = why))
    };
    match left {
        Left::Gone => why,
        Left::Kept if definite => match resume() {
            Ok(()) => why,
            Err(None) => not_restored("dismissed", String::new()),
            Err(Some(told)) => not_restored("failed", reprisebus::told_text!(told)),
        },
        Left::Kept | Left::Unknown => match why {
            Failure::Text(text) => not_restored("unsure", text),
            Failure::Dismissed => not_restored("unsure", String::new()),
        },
    }
}

/// `chage -d 0` through pkexec: the password stays, and PAM asks for a new one once it is
/// typed. AccountsService has no call that expires a password and keeps it.
fn expire_command(login: &str) -> Command {
    let mut c = Command::new(PKEXEC);
    c.args([CHAGE, "-d", "0", "--", login])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    c
}

fn expire(login: &str) -> Result<(), Failure> {
    pkexec(expire_command(login))?.map_err(|why| {
        Failure::Text(tr!(
            "account-expire-failed",
            login = login,
            why = and_why(Failure::Text(why))
        ))
    })
}

/// `install -d` through pkexec on an existing folder: one prompt sets both owner and mode.
fn lock_command(home: &Path) -> Command {
    let mut c = Command::new(PKEXEC);
    c.args([
        INSTALL, "-d", "-o", "root", "-g", "root", "-m", "0700", "--",
    ])
    .arg(home)
    .env("LC_ALL", "C")
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    c
}

/// Whether `home` is a folder, not a link, that the deleted account `uid` owned: the one
/// Keep Files hands to root. Any other is left as it is.
fn kept_home(home: &Path, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(home).is_ok_and(|m| m.is_dir() && m.uid() == uid)
}

/// `home`'s real path, when each folder above it is root's alone: `install -d` follows links
/// and the prompt leaves time to plant one, which there only root can do. `owner` gives a
/// folder's uid and mode.
fn real_home(home: &Path, owner: impl Fn(&Path) -> Option<(u32, u32)>) -> Option<PathBuf> {
    let real = std::fs::canonicalize(home).ok()?;
    let held = |dir| owner(dir).is_some_and(|(uid, mode)| root_held(uid, mode));
    real.ancestors().skip(1).all(held).then_some(real)
}

fn owner(dir: &Path) -> Option<(u32, u32)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(dir)
        .ok()
        .map(|m| (m.uid(), m.mode()))
}

fn root_held(uid: u32, mode: u32) -> bool {
    uid == 0 && mode & 0o022 == 0
}

/// A setgid bit `install -m` keeps on a folder still leaves it root's alone.
fn locked(uid: u32, gid: u32, mode: u32) -> bool {
    uid == 0 && gid == 0 && mode & 0o077 == 0
}

/// Whether a kept home may be handed to root now.
#[derive(Debug, PartialEq, Eq)]
enum Lockable {
    /// Its real path, safe to hand over.
    Yes(PathBuf),
    /// A folder above it others can write, or passwd unread.
    Unsafe,
    /// passwd gave its uid to this account while the prompts were up.
    Taken(String),
}

fn may_lock(home: &Path, uid: u32) -> Lockable {
    match repriselogin::users::by_uid(uid) {
        Ok(None) => real_home(home, owner).map_or(Lockable::Unsafe, Lockable::Yes),
        Ok(Some(e)) => Lockable::Taken(e.name),
        Err(_) => Lockable::Unsafe,
    }
}

/// Hands the kept `home` of the deleted account `uid` to root:root, mode 0700, through `run`, so
/// the next account given `uid` cannot open it. A home `may` refuses is told rather than
/// changed; so is a dismissed prompt, as the files stay open to that next account.
fn lock_kept(
    home: &Path,
    uid: u32,
    login: &str,
    may: impl FnOnce(&Path, u32) -> Lockable,
    run: impl FnOnce(Command) -> Result<Result<(), String>, Failure>,
) -> Result<(), Failure> {
    use std::os::unix::fs::MetadataExt;
    if !kept_home(home, uid) {
        return Ok(());
    }
    let told = |why: String, taken: Option<&str>| {
        Failure::Text(tr!(
            "account-kept-files-open",
            login = login,
            home = home.display().to_string(),
            given = if taken.is_some() { "yes" } else { "no" },
            taken = taken.unwrap_or_default(),
            why = and_why(Failure::Text(why))
        ))
    };
    let open = |why: String| told(why, None);
    let real = match may(home, uid) {
        Lockable::Yes(real) => real,
        Lockable::Unsafe => return Err(open(String::new())),
        Lockable::Taken(name) => return Err(told(String::new(), Some(&name))),
    };
    match run(lock_command(&real)) {
        Ok(Ok(())) => {}
        Ok(Err(why)) | Err(Failure::Text(why)) => return Err(open(why)),
        Err(Failure::Dismissed) => return Err(open(String::new())),
    }
    match std::fs::symlink_metadata(&real) {
        Ok(m) if locked(m.uid(), m.gid(), m.mode()) => Ok(()),
        Ok(_) => Err(open(String::new())),
        Err(e) => Err(open(e.to_string())),
    }
}

/// Runs the pkexec command `c`. The outer error is pkexec's own (dismissed, not allowed, given
/// up); the inner one is the stderr of the program it ran, which failed.
fn pkexec(mut c: Command) -> Result<Result<(), String>, Failure> {
    let what = std::iter::once(c.get_program())
        .chain(c.get_args())
        .map(|a| a.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    let ran = c
        .spawn()
        .and_then(|child| finished(child, APPLY_TIMEOUT))
        .map_err(|e| format!("{PKEXEC}: {e}"))?;
    let Some(out) = ran else {
        log::warn!("{what}: stopped after {APPLY_TIMEOUT:?}");
        return Err(Failure::Text(reprisekit::kit_tr!("polkit-gave-up")));
    };
    let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
    match out.status.code() {
        Some(0) => Ok(Ok(())),
        // pkexec's 126: the prompt dismissed; 127: not authorized, or pkexec failed.
        Some(126) => Err(Failure::Dismissed),
        Some(127) if why.is_empty() || why.contains("Not authorized") => {
            Err(Failure::Text(reprisekit::kit_tr!("polkit-not-allowed")))
        }
        _ => {
            log::error!("{what}: {}: {why}", out.status);
            Ok(Err(why))
        }
    }
}

/// `child`'s output once it exits within `limit`; None once `limit` passed and it was killed.
/// polkitd drops the prompt of a pkexec whose bus connection closed.
fn finished(mut child: Child, limit: Duration) -> std::io::Result<Option<Output>> {
    let until = Instant::now() + limit;
    while child.try_wait()?.is_none() {
        if Instant::now() >= until {
            let _ = child.kill();
            child.wait()?;
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.wait_with_output().map(Some)
}

/// `why` after a blank line, for the end of a message; nothing for a dismissed prompt.
fn and_why(why: Failure) -> String {
    match why {
        Failure::Text(t) if !t.is_empty() => format!("\n\n{t}"),
        _ => String::new(),
    }
}

/// The account's user name as it is now, which a rename since the sheet opened changed.
async fn user_name(conn: &zbus::Connection, path: &str) -> Result<String, Failure> {
    let reply = conn
        .call_method(
            Some(DEST),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(USER_IFACE, "UserName"),
        )
        .await
        .map_err(|e| describe("UserName", e))?;
    let v: OwnedVariant = reply.body().deserialize().map_err(|e| e.to_string())?;
    match v.downcast_ref::<&str>() {
        Ok(name) if !name.is_empty() => Ok(name.to_string()),
        _ => Err(Failure::Text(format!("{path} has no user name"))),
    }
}

async fn user_call<B>(
    conn: &zbus::Connection,
    path: &str,
    method: &str,
    body: &B,
) -> Result<(), Failure>
where
    B: serde::Serialize + zbus::DynamicType,
{
    interactive::<_, ()>(conn, path, USER_IFACE, method, body, APPLY_TIMEOUT).await
}

/// Call `method` with the flag that lets the daemon's polkit check ask
/// for a password; without it, a change that needs one is refused
/// outright. The call waits `limit` at most.
async fn interactive<B, R>(
    conn: &zbus::Connection,
    path: &str,
    iface: &'static str,
    method: &str,
    body: &B,
    limit: Duration,
) -> Result<R, Failure>
where
    B: serde::Serialize + zbus::DynamicType,
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    replied(method, ask(conn, path, iface, method, body, limit).await)
}

/// [`interactive`]'s call, its error as the bus gave it.
async fn ask<B, R>(
    conn: &zbus::Connection,
    path: &str,
    iface: &'static str,
    method: &str,
    body: &B,
    limit: Duration,
) -> zbus::Result<Option<R>>
where
    B: serde::Serialize + zbus::DynamicType,
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    let proxy: zbus::Proxy<'_> = zbus::proxy::Builder::new(conn)
        .destination(DEST)
        .path(path.to_string())
        .interface(iface)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    let call = proxy.call_with_flags(
        method,
        zbus::proxy::MethodFlags::ALLOW_INTERACTIVE_AUTH,
        body,
    );
    reprisebus::polkit::asking(limit, true, call).await
}

/// [`ask`]'s `answer` to `method` in the words told to the user.
fn replied<R>(method: &str, answer: zbus::Result<Option<R>>) -> Result<R, Failure> {
    answer
        .map_err(|e| describe(method, e))?
        .ok_or_else(|| Failure::Text(format!("{method} sent no reply")))
}

fn describe(method: &str, e: zbus::Error) -> Failure {
    log::error!("{method}: {e}");
    if reprisebus::polkit::gave_up(&e) {
        return Failure::Text(reprisekit::kit_tr!("polkit-gave-up"));
    }
    match reprisebus::error::name(&e) {
        Some(name) => failure(
            &name,
            reprisebus::error::message(&e),
            reprisebus::polkit::dismissed,
        ),
        None => Failure::Text(e.to_string()),
    }
}

/// AccountsService answers PermissionDenied for a dismissed prompt and a
/// refused password alike; `dismissed` tells them apart.
fn failure(name: &str, msg: Option<&str>, dismissed: impl FnOnce() -> bool) -> Failure {
    if !name.ends_with("PermissionDenied") {
        return Failure::Text(msg.unwrap_or(name).to_string());
    }
    if dismissed() {
        return Failure::Dismissed;
    }
    Failure::Text(reprisekit::kit_tr!("polkit-not-allowed"))
}

/// Your `~/.face` and `~/.face.icon`, when you keep them, take the new
/// picture too: the Start panel reads `~/.face` first, SDDM's greeter
/// `~/.face.icon`.
fn update_face(file: &Path) {
    if let Some(home) = std::env::var_os("HOME") {
        update_faces_in(Path::new(&home), file);
    }
}

fn update_faces_in(home: &Path, file: &Path) {
    let face = home.join(".face");
    for name in [".face", ".face.icon"] {
        let dest = home.join(name);
        let Ok(meta) = std::fs::symlink_metadata(&dest) else {
            continue;
        };
        // A `.face.icon` linked to `.face` already follows it; replacing the
        // link would only break the pairing.
        let linked = || match (std::fs::canonicalize(&dest), std::fs::canonicalize(&face)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        if name == ".face.icon" && meta.file_type().is_symlink() && linked() {
            continue;
        }
        let tmp = home.join(format!("{name}.new"));
        let done = std::fs::copy(file, &tmp).and_then(|_| std::fs::rename(&tmp, &dest));
        if let Err(e) = done {
            log::warn!("~/{name}: {e}");
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Variant;

    #[test]
    fn user_added_or_deleted_tells_of_the_accounts_and_a_mode_change_of_its_account() {
        let user = zbus::ObjectPath::try_from("/org/freedesktop/Accounts/User1001").unwrap();
        let added = |member| {
            zbus::Message::signal(PATH, IFACE, member)
                .build(&(&user,))
                .unwrap()
        };
        assert_eq!(told_by(&added("UserAdded")), Some(Told::Accounts));
        assert_eq!(told_by(&added("UserDeleted")), Some(Told::Accounts));
        let changed = |name: &str| {
            let props: HashMap<&str, Variant> = HashMap::from([(name, Variant::from(1i32))]);
            zbus::Message::signal(
                user.clone(),
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
            )
            .build(&(USER_IFACE, props, Vec::<String>::new()))
            .unwrap()
        };
        assert_eq!(
            told_by(&changed("PasswordMode")),
            Some(Told::Mode(user.to_string()))
        );
        assert_eq!(told_by(&changed("RealName")), None);
    }

    #[test]
    fn an_applied_picture_is_deleted_once_the_call_returns() {
        let file = std::env::temp_dir().join(format!(
            "reprise-accounts-applied-{}.png",
            std::process::id()
        ));
        std::fs::write(&file, "png").expect("write");
        let ops = [Op::Picture {
            path: "/org/freedesktop/Accounts/User1000".into(),
            file: file.clone(),
            you: false,
        }];
        let done = removing_pictures(&ops, |_| {
            assert!(file.exists(), "the file is there for the call");
            Err(Failure::Dismissed)
        });
        assert_eq!(done, Err(Failure::Dismissed));
        assert!(!file.exists(), "the saved picture is gone after the call");
    }

    #[test]
    fn a_change_leaving_no_administrator_or_deleting_an_account_with_a_session_is_refused() {
        let u = |uid: u32, admin, logged_on| User {
            path: format!("/u/{uid}"),
            uid,
            login: format!("u{uid}"),
            admin,
            logged_on,
            online: logged_on,
            ..User::default()
        };
        let rows = [
            u(1000, true, true),
            u(1001, true, false),
            u(1002, false, true),
            User {
                online: true,
                ..u(1003, false, false)
            },
        ];
        let demote = |uid: u32| Op::Admin {
            path: format!("/u/{uid}"),
            admin: false,
        };
        let delete = |uid| Op::Delete {
            uid,
            remove_files: true,
        };
        assert_eq!(refusal(&[demote(1000)], &rows), None, "u1001 stays one");
        assert_eq!(refusal(&[delete(1001)], &rows), None);
        assert_eq!(
            refusal(&[demote(1000)], &rows[..1]),
            Some(only_admin()),
            "a fresh read found the other one gone"
        );
        assert_eq!(refusal(&[delete(1001)], &rows[1..]), Some(only_admin()));
        assert_eq!(
            refusal(&[delete(1002)], &rows),
            Some("u1002 is logged on. Delete the account once they have logged off.".into())
        );
        assert_eq!(
            refusal(&[delete(1003)], &rows),
            Some(
                "u1003 still has programs running. Delete the account once they have ended.".into()
            ),
            "a lingering user manager or a cron job counts"
        );
    }

    #[test]
    fn any_open_session_counts_as_online_and_only_a_person_s_as_logged_on() {
        let sessions = |id: &str| match id {
            "3" => "CLASS=user\n".to_string(),
            "4" => "CLASS=manager\n".to_string(),
            _ => "CLASS=background\n".to_string(),
        };
        let open = |ids: &str| sessions_open(&format!("ONLINE_SESSIONS={ids}\n"), sessions);
        assert_eq!(open("3 4"), (true, true));
        assert_eq!(
            open("4"),
            (false, true),
            "the user manager of a lingering user"
        );
        assert_eq!(open("c7"), (false, true), "a cron job");
        assert_eq!(open(""), (false, false));
        assert_eq!(sessions_open("", sessions), (false, false), "no record");
    }

    #[test]
    fn expiring_runs_chage_through_pkexec_with_the_name_after_the_options() {
        let c = expire_command("-bert");
        assert_eq!(c.get_program(), PKEXEC);
        let args: Vec<_> = c.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, [CHAGE, "-d", "0", "--", "-bert"]);
    }

    #[test]
    fn kept_files_are_handed_to_root_with_mode_0700_through_one_pkexec() {
        let c = lock_command(Path::new("/srv/-sam"));
        assert_eq!(c.get_program(), PKEXEC);
        let args: Vec<_> = c.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args,
            [
                INSTALL,
                "-d",
                "-o",
                "root",
                "-g",
                "root",
                "-m",
                "0700",
                "--",
                "/srv/-sam"
            ]
        );
    }

    #[test]
    fn only_a_folder_the_deleted_account_owned_is_handed_to_root() {
        use std::os::unix::fs::MetadataExt;
        let d = scratch("kept");
        let home = d.join("sam");
        std::fs::create_dir(&home).unwrap();
        let uid = std::fs::metadata(&home).unwrap().uid();
        let link = d.join("link");
        std::os::unix::fs::symlink(&home, &link).unwrap();
        assert!(kept_home(&home, uid));
        assert!(!kept_home(&home, uid + 1), "another account's folder");
        assert!(!kept_home(&link, uid), "a link is not followed");
        assert!(!kept_home(&d.join("gone"), uid));
        let untouched = lock_kept(
            &home,
            uid + 1,
            "sam",
            |_, _| Lockable::Yes(home.clone()),
            |_| panic!("nothing to run"),
        );
        assert_eq!(untouched, Ok(()));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_kept_home_not_left_root_s_with_mode_0700_is_told() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let d = scratch("open");
        let home = d.join("sam");
        std::fs::create_dir(&home).unwrap();
        let uid = std::fs::metadata(&home).unwrap().uid();
        let yes = |_: &Path, _| Lockable::Yes(home.clone());
        let open = |why: &str| {
            Err(Failure::Text(format!(
                "The account sam was deleted, but its files in {} still belong to its old user \
                 ID, which the next account added may be given. Make root their owner, with mode \
                 700, before adding an account.{why}",
                home.display()
            )))
        };
        assert_eq!(
            lock_kept(&home, uid, "sam", yes, |_| Err(Failure::Dismissed)),
            open(""),
            "a dismissed prompt is told once the account is gone"
        );
        assert_eq!(
            lock_kept(&home, uid, "sam", yes, |_| Ok(
                Err("install: denied".into())
            )),
            open("\n\ninstall: denied")
        );
        let chmod_only = |_| {
            std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
            Ok(Ok(()))
        };
        assert_eq!(
            lock_kept(&home, uid, "sam", yes, chmod_only),
            open(""),
            "mode 0700 alone leaves the old owner"
        );
        assert_eq!(
            lock_kept(
                &home,
                uid,
                "sam",
                |_, _| Lockable::Unsafe,
                |_| panic!("nothing to run")
            ),
            open(""),
            "a home that may not be handed over is told and left as it is"
        );
        assert_eq!(
            lock_kept(
                &home,
                uid,
                "sam",
                |_, _| Lockable::Taken("al".into()),
                |_| panic!("nothing to run")
            ),
            Err(Failure::Text(format!(
                "The account sam was deleted, but its files in {} still belong to its old user \
                 ID, which the account al has been given. Make root their owner, with mode 700.",
                home.display()
            ))),
            "a uid passwd gave away while the prompts were up is named"
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_home_is_handed_over_by_its_real_path_when_each_folder_above_it_is_root_s() {
        let d = scratch("real");
        std::fs::create_dir_all(d.join("data/sam")).unwrap();
        std::fs::create_dir(d.join("links")).unwrap();
        std::os::unix::fs::symlink(d.join("data"), d.join("links/home")).unwrap();
        let real = std::fs::canonicalize(d.join("data/sam")).unwrap();
        let linked = d.join("links/home/sam");
        let root_s = |_: &Path| Some((0, 0o40755));
        assert_eq!(
            real_home(&linked, root_s),
            Some(real.clone()),
            "a linked folder above the home resolves to the real one"
        );
        let data = real.parent().unwrap().to_path_buf();
        let user_s = |dir: &Path| {
            Some(if dir == data {
                (1000, 0o40755)
            } else {
                (0, 0o40755)
            })
        };
        assert_eq!(real_home(&linked, user_s), None, "a parent a user owns");
        let open = |dir: &Path| {
            Some(if dir == data {
                (0, 0o41777)
            } else {
                (0, 0o40755)
            })
        };
        assert_eq!(real_home(&linked, open), None, "a parent anyone can write");
        let unread = |dir: &Path| (dir != data).then_some((0, 0o40755));
        assert_eq!(
            real_home(&linked, unread),
            None,
            "a parent that cannot be read"
        );
        assert_eq!(real_home(&d.join("gone"), root_s), None);
        assert!(root_held(0, 0o40755));
        assert!(!root_held(0, 0o41777), "world-writable, sticky or not");
        assert!(!root_held(0, 0o40775), "group-writable");
        assert!(!root_held(1000, 0o40755));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_home_counts_as_handed_over_once_root_s_with_no_group_or_other_bits() {
        assert!(locked(0, 0, 0o40700));
        assert!(locked(0, 0, 0o42700), "a setgid bit install kept");
        assert!(!locked(0, 0, 0o40750));
        assert!(!locked(1002, 0, 0o40700));
        assert!(!locked(0, 1002, 0o40700));
    }

    #[test]
    fn an_expiry_failing_after_a_new_password_says_the_password_was_set() {
        let set = Op::Password {
            path: "/u/1001".into(),
            password: Zeroizing::new("temp-pw1".into()),
        };
        let expire = Op::Expire {
            path: "/u/1001".into(),
        };
        let both = [set, expire.clone()];
        assert_eq!(
            told(&both, 1, Failure::Dismissed),
            Failure::Text(password_kept())
        );
        assert_eq!(
            told(&both, 1, Failure::Text("chage failed".into())),
            Failure::Text(format!("{}\n\nchage failed", password_kept()))
        );
        assert_eq!(
            told(&[expire], 0, Failure::Dismissed),
            Failure::Dismissed,
            "nothing changed without a new password"
        );
        assert_eq!(
            told(&both, 0, Failure::Dismissed),
            Failure::Dismissed,
            "the password itself was dismissed"
        );
    }

    #[test]
    fn only_an_account_a_refused_delete_left_as_it_was_lingers_again() {
        use reprisebus::polkit::Told;
        let calls = std::cell::Cell::new(0);
        let resume = |r: Result<(), Option<Told>>| {
            let calls = &calls;
            move || {
                calls.set(calls.get() + 1);
                r
            }
        };
        let refused = || Failure::Text("refused".into());
        let jo = |now: &str| left_behind("jo", Ok(Some(now.into())));
        assert_eq!(jo("jo"), Left::Kept);
        assert_eq!(jo("al"), Left::Gone, "a uid given to another name");
        assert_eq!(left_behind("jo", Ok(None)), Left::Gone);

        assert_eq!(
            relinger(refused(), true, jo("jo"), resume(Ok(()))),
            refused()
        );
        assert_eq!(
            relinger(Failure::Dismissed, true, jo("jo"), resume(Ok(()))),
            Failure::Dismissed
        );
        assert_eq!(calls.get(), 2, "a refusal and a dismissal restore it");

        let gone = relinger(refused(), true, jo("al"), resume(Ok(())));
        assert_eq!(gone, refused(), "a deleted account is not told it stays");
        let Failure::Text(late) = relinger(refused(), false, jo("jo"), resume(Ok(()))) else {
            panic!("a timeout is told");
        };
        assert!(late.contains("may not have been deleted"), "{late}");
        assert_eq!(
            calls.get(),
            2,
            "a timeout or a gone account is not restored"
        );

        let restore = |r| match relinger(refused(), true, jo("jo"), resume(r)) {
            Failure::Text(t) => t,
            Failure::Dismissed => String::new(),
        };
        assert!(restore(Err(None)).contains("password prompt was cancelled"));
        let failed = restore(Err(Some(Told::Text("no".into()))));
        assert!(failed.contains("no longer starts its programs") && failed.ends_with("no"));
    }

    #[test]
    fn only_the_service_s_own_refusal_is_a_definite_answer() {
        assert!(answered(Some(
            "org.freedesktop.Accounts.Error.PermissionDenied"
        )));
        assert!(answered(Some("org.freedesktop.Accounts.Error.Failed")));
        assert!(!answered(Some("org.freedesktop.DBus.Error.NoReply")));
        assert!(!answered(None), "a timeout or a lost connection");
    }

    #[test]
    fn a_dismissed_prompt_is_silent_and_a_refusal_is_told() {
        const DENIED: &str = "org.freedesktop.Accounts.Error.PermissionDenied";
        assert_eq!(
            failure(DENIED, Some("Not authorized"), || true),
            Failure::Dismissed
        );
        assert_eq!(
            failure(DENIED, Some("Not authorized"), || false),
            Failure::Text(reprisekit::kit_tr!("polkit-not-allowed"))
        );
        let other = failure(
            "org.freedesktop.Accounts.Error.Failed",
            Some("running 'useradd' failed"),
            || panic!("only a PermissionDenied asks whether the prompt was dismissed"),
        );
        assert_eq!(other, Failure::Text("running 'useradd' failed".into()));
        let unreached = reprisebus::error::reply(
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "The name is not activatable",
        );
        assert_eq!(
            describe("CreateUser", unreached),
            Failure::Text("The name is not activatable".into())
        );
        let late = zbus::Error::from(std::io::Error::from(std::io::ErrorKind::TimedOut));
        assert_eq!(
            describe("CreateUser", late),
            Failure::Text(reprisekit::kit_tr!("polkit-gave-up"))
        );
    }

    #[test]
    fn a_command_past_its_limit_is_killed() {
        let sleeping = Command::new("sleep").arg("30").spawn().unwrap();
        let start = Instant::now();
        assert!(
            finished(sleeping, Duration::from_millis(100))
                .unwrap()
                .is_none()
        );
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "killed, not waited for"
        );
        let quick = Command::new("true").spawn().unwrap();
        let out = finished(quick, Duration::from_secs(30)).unwrap();
        assert!(out.is_some_and(|o| o.status.success()));
    }

    #[test]
    fn people_are_the_login_accounts_in_the_people_range() {
        let passwd = "root:x:0:0::/root:/bin/bash\n\
                      user:x:1000:1000:Jo Doe:/home/user:/bin/fish\n\
                      svc:x:1001:1001::/:/usr/bin/nologin\n\
                      old:x:1002:1002::/home/old:/bin/false\n\
                      nobody:x:65534:65534:Kernel Overflow User:/:/usr/bin/nologin\n\
                      sam:x:1003:1003::/home/sam:/bin/bash\n\
                      broken line\n";
        assert_eq!(people(passwd), ["user", "sam"]);
    }

    fn props(
        uid: u64,
        login: &str,
        name: &str,
        kind: i32,
        system: bool,
    ) -> HashMap<String, OwnedVariant> {
        let mut m = HashMap::new();
        let mut put = |k: &str, v: Variant| {
            m.insert(k.to_string(), OwnedVariant::try_from(v).unwrap());
        };
        put("Uid", Variant::from(uid));
        put("UserName", Variant::from(login));
        put("RealName", Variant::from(name));
        put("AccountType", Variant::from(kind));
        put("SystemAccount", Variant::from(system));
        put(
            "IconFile",
            Variant::from("/var/lib/AccountsService/icons/x"),
        );
        put("HomeDirectory", Variant::from("/home/x"));
        put("PasswordMode", Variant::from(2i32));
        m
    }

    #[test]
    fn your_account_to_change_at_login_without_a_password_has_none() {
        assert_eq!(yours(PasswordMode::AtLogin, || true), PasswordMode::Empty);
        assert_eq!(
            yours(PasswordMode::AtLogin, || false),
            PasswordMode::AtLogin
        );
        for mode in [PasswordMode::Regular, PasswordMode::Empty] {
            assert_eq!(yours(mode, || panic!("{mode:?} is not asked again")), mode);
        }
    }

    #[test]
    fn properties_become_a_user_and_system_accounts_drop_out() {
        let u = user_of("/u/1000", &props(1000, "jo", "Jo Doe", 1, false), 1000).unwrap();
        assert_eq!(
            (
                u.uid,
                u.login.as_str(),
                u.real_name.as_str(),
                u.admin,
                u.you
            ),
            (1000, "jo", "Jo Doe", true, true)
        );
        assert_eq!(u.kind(), "Administrator");
        assert_eq!(u.password_mode, PasswordMode::Empty);
        assert_eq!(user_of("/u/5", &props(5, "svc", "", 0, true), 1000), None);
        let sam = user_of("/u/1001", &props(1001, "sam", " ", 0, false), 1000).unwrap();
        assert_eq!(
            (sam.shown_name(), sam.kind(), sam.you),
            ("sam", "Standard user".to_string(), false)
        );
    }

    #[test]
    fn your_account_sorts_first_then_by_name() {
        let u = |login: &str, name: &str, you: bool| User {
            login: login.into(),
            real_name: name.into(),
            you,
            ..User::default()
        };
        let mut v = vec![
            u("zed", "", false),
            u("me", "Zoe", true),
            u("al", "Bea", false),
        ];
        sort(&mut v);
        let order: Vec<&str> = v.iter().map(|u| u.login.as_str()).collect();
        assert_eq!(order, ["me", "al", "zed"]);
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("accounts-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_new_picture_replaces_only_the_face_files_you_keep() {
        let d = scratch("faces");
        let pic = d.join("pic.png");
        std::fs::write(&pic, b"new").unwrap();
        std::fs::write(d.join(".face.icon"), b"old").unwrap();
        update_faces_in(&d, &pic);
        assert_eq!(std::fs::read(d.join(".face.icon")).unwrap(), b"new");
        assert!(!d.join(".face").exists(), "a missing ~/.face stays missing");
        std::fs::write(d.join(".face"), b"old").unwrap();
        std::fs::remove_file(d.join(".face.icon")).unwrap();
        update_faces_in(&d, &pic);
        assert_eq!(std::fs::read(d.join(".face")).unwrap(), b"new");
        assert!(
            !d.join(".face.icon").exists(),
            "a missing ~/.face.icon stays missing"
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_face_icon_linked_to_face_stays_a_link() {
        let d = scratch("link");
        let pic = d.join("pic.png");
        std::fs::write(&pic, b"new").unwrap();
        std::fs::write(d.join(".face"), b"old").unwrap();
        std::os::unix::fs::symlink(".face", d.join(".face.icon")).unwrap();
        update_faces_in(&d, &pic);
        let icon = d.join(".face.icon");
        assert!(
            std::fs::symlink_metadata(&icon)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(&icon).unwrap(), b"new");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
