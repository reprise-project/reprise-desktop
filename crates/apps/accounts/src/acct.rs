//! Calls block until polkit is answered through the session agent: run them off the event loop.

use reprisekit::{ioerr, tr};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use futures_util::StreamExt;

use zbus::{OwnedObjectPath, OwnedVariant};
use zeroize::Zeroizing;

use reprisebus::logind;
use reprisefs::owners::Others;
use repriselogin::stock::Stock;

use crate::passwd;
use reprise_accounts_helper::remote::{Account, Group, REMOTE_GROUP};
use reprise_accounts_helper::switch::Turn;
use reprise_accounts_helper::{self as helper, SHARED};

const DEST: &str = "org.freedesktop.Accounts";
const PATH: &str = "/org/freedesktop/Accounts";
const IFACE: &str = "org.freedesktop.Accounts";
const USER_IFACE: &str = "org.freedesktop.Accounts.User";

const READ_TIMEOUT: Duration = Duration::from_secs(5);
const APPLY_TIMEOUT: Duration = reprisebus::polkit::PROMPT_TIMEOUT;
/// DeleteUser with its files returns once `userdel -r` has removed the home.
const DELETE_TIMEOUT: Duration = Duration::from_secs(3600);

/// As login.defs hands them out; the maximum is past the end.
const UID_MIN: u32 = 1000;
const UID_MAX: u32 = 60000;

const TYPE_STANDARD: i32 = 0;
const TYPE_ADMIN: i32 = 1;

const PKEXEC: &str = "/usr/bin/pkexec";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct User {
    pub path: String,
    pub uid: u32,
    pub login: String,
    pub real_name: String,
    pub admin: bool,
    pub icon: String,
    /// An index into `userpic::ALL`.
    pub stock: usize,
    pub home: String,
    pub you: bool,
    /// The account has a session a person logged on with open.
    pub logged_on: bool,
    /// logind lists a session of the account that is not closing, of any class: a log on, the
    /// user manager of a lingering account, a cron or at job. Delete waits until none is left.
    pub online: bool,
    pub password_mode: PasswordMode,
    /// The password is locked. A key may still open an account that is only locked.
    pub off: bool,
    /// The account is known to have expired too, so nothing opens it: User Accounts switched it off
    /// since it started. AccountsService tells no expiry without a password.
    pub expired: bool,
    /// May log on from another computer; `None` when the group could not be read.
    pub remote: Option<bool>,
}

/// On your own account [`yours`] tells an `AtLogin` with no password as `Empty`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PasswordMode {
    #[default]
    Regular,
    /// It must be changed at the next login; another's account may have none until then.
    AtLogin,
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
        reprisekit::person::named(&self.real_name, &self.login).text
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
    /// A PNG the daemon copies in. An existing `~/.face` and `~/.face.icon` of yours take it too.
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
    /// A session it has open stays.
    RemoteLogOn {
        login: String,
        on: bool,
    },
    SwitchOff {
        path: String,
        login: String,
    },
    /// Sets the new password too: AccountsService would set it and leave the account expired.
    SwitchOn {
        path: String,
        login: String,
        password: Option<Zeroizing<String>>,
    },
    Create {
        login: String,
        real_name: String,
        admin: bool,
        password: Zeroizing<String>,
        /// Ask for a new password at the first login.
        expire: bool,
    },
    /// Turns lingering off first; a delete that fails turns it back on. Kept files change owner, as
    /// the next account made may be given the same uid.
    Delete {
        uid: u32,
        files: Files,
    },
    /// Another try for what a [`Op::Delete`] left ([`Failure::Open`]).
    HandOver(Gone),
    LogOff {
        uid: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Files {
    Remove,
    /// It stays, for an administrator to open as root.
    Keep,
    /// It stays, and the account of this user name owns it.
    Give(String),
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
        stock: 0,
        home: text(m, "HomeDirectory"),
        you: uid == me,
        logged_on: false,
        online: false,
        password_mode,
        off: (m.get("Locked"))
            .and_then(|v| v.downcast_ref::<bool>().ok())
            .unwrap_or(false),
        expired: false,
        remote: None,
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
        let mut you = user_of(path.as_str(), &m, me)
            .ok_or_else(|| zbus::Error::Failure("a system account has no picture".into()))?;
        you.stock = Stock::stored().of(&you.login);
        Ok(you)
    })
}

/// AccountsService lists only the accounts it has seen: looking the rest of passwd's people up by
/// name makes it know them too.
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
        let remote = helper::remote::group(REMOTE_GROUP)
            .inspect_err(|e| log::warn!("group {REMOTE_GROUP}: {e}"));
        let stock = Stock::now();
        for u in &mut users {
            u.stock = stock.of(&u.login);
            u.remote = in_group(remote.as_ref(), &u.login, helper::remote::account);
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

/// False where this computer has no such group; `None` when it or the account could not be read.
fn in_group<E>(
    group: Result<&Option<Group>, E>,
    login: &str,
    account: impl FnOnce(&str) -> std::io::Result<Option<Account>>,
) -> Option<bool> {
    let Some(group) = group.ok()? else {
        return Some(false);
    };
    let account = account(login)
        .inspect_err(|e| log::warn!("account {login}: {e}"))
        .ok()??;
    Some(group.holds(&account))
}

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

#[derive(Debug, PartialEq, Eq)]
pub enum Told {
    /// The `PasswordMode` of the account at this object path changed.
    Mode(String),
    /// An account was added, deleted, or switched off or on, here or by another program.
    Accounts,
}

/// Sends until `told` is dropped, waking the host after each.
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
        _ if names(m, "Locked") => Some(Told::Accounts),
        _ => h
            .path()
            .filter(|_| names(m, "PasswordMode"))
            .map(|p| Told::Mode(p.to_string())),
    }
}

fn names(m: &zbus::Message, property: &str) -> bool {
    type Changed = (String, HashMap<String, OwnedVariant>, Vec<String>);
    m.body()
        .deserialize::<Changed>()
        .is_ok_and(|(_, changed, invalidated)| {
            changed.contains_key(property) || invalidated.iter().any(|p| p == property)
        })
}

/// None under test, so nothing reaches the system bus or `passwd`.
#[derive(Clone, Copy)]
pub struct Sources {
    pub read: fn() -> zbus::Result<Vec<User>>,
    pub password_mode: fn(&str, bool) -> zbus::Result<PasswordMode>,
    pub apply: fn(&[Op], Said<'_>) -> Result<(), Failure>,
    /// What in the folders is not the account's with that user ID.
    pub others: fn(&[PathBuf], u32) -> Others,
}

pub type Said<'a> = &'a dyn Fn(Step);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// A deleted account's files are being handed over.
    Handing,
}

impl Default for Sources {
    fn default() -> Sources {
        if cfg!(test) {
            Sources {
                read: || Err(zbus::Error::Failure("no accounts under test".into())),
                password_mode: |_, _| Err(zbus::Error::Failure("no accounts under test".into())),
                apply: |_, _| Err(Failure::Text("no accounts under test".into())),
                others: |_, _| Others::default(),
            }
        } else {
            Sources {
                read,
                password_mode,
                apply,
                others: reprisefs::owners::others_than,
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The password prompt was dismissed: nothing to tell.
    Dismissed,
    Text(String),
    /// The changes before the one that failed were made. `picture`: a new picture is one of them.
    Partly {
        text: String,
        picture: bool,
    },
    /// The account is gone, and its files could not be handed over.
    Open {
        text: String,
        left: Box<Gone>,
    },
}

impl Failure {
    /// What to tell; None for a dismissed prompt.
    pub fn text(self) -> Option<String> {
        match self {
            Failure::Dismissed => None,
            Failure::Text(text) | Failure::Partly { text, .. } | Failure::Open { text, .. } => {
                Some(text)
            }
        }
    }
}

impl From<String> for Failure {
    fn from(text: String) -> Failure {
        Failure::Text(text)
    }
}

pub fn only_admin() -> String {
    tr!("account-only-admin")
}

/// Whether logind's user `record` lists a session a person logged on with, and any session at all.
pub fn sessions_open(record: &str, session_record: impl Fn(&str) -> String) -> (bool, bool) {
    let online = logind::online_sessions(record);
    let person = (online.iter()).any(|id| logind::is_person_session(&session_record(id)));
    (person, !online.is_empty())
}

pub fn logged_on_text(u: &User) -> String {
    let on = if u.logged_on { "yes" } else { "no" };
    tr!("account-logged-on", name = u.named(), on = on)
}

pub fn switches_off(ops: &[Op], u: &User) -> bool {
    ops.iter()
        .any(|op| matches!(op, Op::SwitchOff { path, .. } if *path == u.path))
}

/// Why `ops` must not run on the accounts as `rows` has them.
pub fn refusal(ops: &[Op], rows: &[User]) -> Option<String> {
    let deleted = |u: &User| {
        ops.iter()
            .any(|op| matches!(op, Op::Delete { uid, .. } if *uid == u.uid))
    };
    let demoted = |u: &User| {
        ops.iter()
            .any(|op| matches!(op, Op::Admin { path, admin: false } if *path == u.path))
    };
    let switched_off = |u: &User| switches_off(ops, u);
    if let Some(u) = rows.iter().find(|u| deleted(u) && u.online) {
        return Some(logged_on_text(u));
    }
    // Its lock screen could not be opened again.
    if let Some(u) = rows.iter().find(|u| switched_off(u) && u.logged_on) {
        return Some(tr!("account-off-logged-on", name = u.named()));
    }
    let admins = rows.iter().filter(|u| u.admin && !u.off);
    let lost = |u: &User| deleted(u) || demoted(u) || switched_off(u);
    if admins.clone().next().is_some() && admins.clone().all(lost) {
        return Some(only_admin());
    }
    None
}

pub fn apply(ops: &[Op], said: Said<'_>) -> Result<(), Failure> {
    removing_pictures(ops, |ops| {
        check_fresh(ops)?;
        zbus::block_on(async {
            let conn = connect(APPLY_TIMEOUT).await.map_err(|e| e.to_string())?;
            for (i, op) in ops.iter().enumerate() {
                run(&conn, op, said)
                    .await
                    .map_err(|why| told(ops, i, why))?;
            }
            Ok(())
        })
    })
}

/// Why `ops[i]` failed, a dismissed prompt too, with what came of the changes beside it, a typed
/// password first, as the sheet drops it.
fn told(ops: &[Op], i: usize, why: Failure) -> Failure {
    let (made, unmade) = ops.split_at(i);
    if made.is_empty() {
        return match (unmade, why) {
            // The helper sets the password before the rest of a switch-on.
            (
                [
                    Op::SwitchOn {
                        password: Some(_), ..
                    },
                    ..,
                ],
                Failure::Text(why),
            ) => Failure::Text(format!("{why}\n\n{}", tr!("account-switch-on-unsure"))),
            (_, why) => why,
        };
    }
    let password = |op: &Op| {
        matches!(
            op,
            Op::Password { .. }
                | Op::OwnPassword { .. }
                | Op::SwitchOn {
                    password: Some(_),
                    ..
                }
        )
    };
    let expires = unmade.iter().any(|op| matches!(op, Op::Expire { .. }));
    let beside = if expires && made.iter().any(password) {
        let others = if unmade.len() == 1 { "made" } else { "some" };
        tr!("account-password-kept", others = others)
    } else {
        let left = match unmade {
            // The helper may fail after it set the password, and a call given up may still land.
            [failed, ..] if password(failed) && why != Failure::Dismissed => "password-unsure",
            _ if unmade.iter().any(password) => "password",
            _ if expires => "expire",
            [_] => "none",
            _ => "some",
        };
        tr!("account-partly-changed", left = left)
    };
    Failure::Partly {
        text: format!("{beside}{}", and_why(why)),
        picture: made.iter().any(|op| matches!(op, Op::Picture { .. })),
    }
}

/// AccountsService itself refuses none of what [`refusal`] does.
fn check_fresh(ops: &[Op]) -> Result<(), Failure> {
    let risky = ops.iter().any(|op| {
        matches!(
            op,
            Op::Delete { .. } | Op::Admin { admin: false, .. } | Op::SwitchOff { .. }
        )
    });
    if !risky {
        return Ok(());
    }
    let rows = read().map_err(|e| {
        log::error!("reading the accounts before a change: {e}");
        tr!("account-unreadable")
    })?;
    match refusal(ops, &rows) {
        Some(why) => Err(Failure::Text(why)),
        None => one_stays(ops, &rows, expired),
    }
}

/// An expired administrator does not count, which [`read`] cannot tell. Only the administrators
/// left are asked about, as that may take a password. A switch-off is not looked at here: the
/// helper checks for itself.
fn one_stays(
    ops: &[Op],
    rows: &[User],
    expired: impl Fn(&User) -> Result<bool, Failure>,
) -> Result<(), Failure> {
    let lost = |u: &User| {
        ops.iter().any(|op| match op {
            Op::Delete { uid, .. } => *uid == u.uid,
            Op::Admin { path, admin: false } => *path == u.path,
            _ => false,
        })
    };
    let admins = || rows.iter().filter(|u| u.admin && !u.off);
    if !admins().any(lost) {
        return Ok(());
    }
    for u in admins().filter(|u| !lost(u)) {
        if !expired(u)? {
            return Ok(());
        }
    }
    Err(Failure::Text(only_admin()))
}

/// AccountsService asks for the password the change itself would need, and then keeps it.
fn expired(u: &User) -> Result<bool, Failure> {
    const METHOD: &str = "GetPasswordExpirationPolicy";
    zbus::block_on(async {
        let conn = connect(APPLY_TIMEOUT).await.map_err(|e| e.to_string())?;
        let answer = ask::<_, (i64, i64, i64, i64, i64, i64)>(
            &conn,
            &u.path,
            USER_IFACE,
            METHOD,
            &(),
            APPLY_TIMEOUT,
        )
        .await;
        // An account with no shadow entry has no day to expire on.
        if let Err(e) = &answer
            && reprisebus::error::name(e).as_deref()
                == Some("org.freedesktop.Accounts.Error.NotSupported")
        {
            return Ok(false);
        }
        let (at, ..) = replied(METHOD, answer)?;
        let day = (at >= 0).then_some(at / 86400);
        Ok(helper::switch::expired(day, helper::switch::today()))
    })
}

/// The daemon has copied the pictures by the time `SetIconFile` returns; a retry saves new ones.
fn removing_pictures(
    ops: &[Op],
    call: impl FnOnce(&[Op]) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let done = call(ops);
    remove_pictures(ops);
    done
}

pub fn remove_pictures(ops: &[Op]) {
    for op in ops {
        if let Op::Picture { file, .. } = op {
            let _ = std::fs::remove_file(file);
        }
    }
}

async fn run(conn: &zbus::Connection, op: &Op, said: Said<'_>) -> Result<(), Failure> {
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
            // passwd waits on a terminal: a thread of its own keeps it off the bus's executor.
            let changed = std::thread::spawn(move || passwd::change_own(&current, &new))
                .join()
                .map_err(|_| tr!("account-passwd-stopped"))?;
            Ok(changed?)
        }
        Op::RemoteLogOn { login, on } => remote_log_on(login, *on),
        Op::SwitchOff { path, login } => {
            switch(login, Turn::Off, None)?;
            follow_switch(conn, path, false).await;
            Ok(())
        }
        Op::SwitchOn {
            path,
            login,
            password,
        } => {
            match password {
                Some(password) => {
                    switch(login, Turn::NewPassword, Some(&passwd::crypt(password)?))?
                }
                None => switch(login, Turn::On, None)?,
            }
            follow_switch(conn, path, true).await;
            Ok(())
        }
        Op::Create {
            login,
            real_name,
            admin,
            password,
            expire: then_expire,
        } => {
            let hash = passwd::crypt(password)?;
            let account = helper::add::Add {
                login: login.clone(),
                admin: *admin,
                expire: *then_expire,
                full_name: real_name.clone(),
            };
            let made = pkexec_with(helper_command(&account.args()), Some(&hash), APPLY_TIMEOUT)?;
            made.map_err(|(code, why)| not_made(login, code, why))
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
        Op::HandOver(gone) => hand_over(gone.clone(), said),
        Op::Delete { uid, files } => {
            let remove_files = *files == Files::Remove;
            let (login, gid, home) = match repriselogin::users::by_uid(*uid) {
                Ok(entry) => entry.map(|e| (e.name, e.gid, e.home)).unwrap_or_default(),
                Err(e) => {
                    let why = ioerr::why(&e);
                    return Err(Failure::Text(tr!("account-name-unreadable", why = why)));
                }
            };
            let kept = kept_for(files, &home, *uid, &login)?;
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
                &(i64::from(*uid), remove_files),
                if remove_files {
                    DELETE_TIMEOUT
                } else {
                    APPLY_TIMEOUT
                },
            )
            .await;
            let definite = (answer.as_ref().err())
                .is_some_and(|e| answered(reprisebus::error::name(e).as_deref()));
            let hand = || {
                let to = match files {
                    Files::Give(to) => Some(to.clone()),
                    Files::Remove | Files::Keep => None,
                };
                let gone = Gone {
                    uid: *uid,
                    gid: Some(gid),
                    login: login.clone(),
                    home: kept.map(Path::to_path_buf),
                    to,
                };
                hand_over(gone, said)
            };
            let Err(why) = replied("DeleteUser", answer) else {
                return hand();
            };
            let names = repriselogin::users::by_uid(*uid).map(|e| e.map(|e| e.name));
            let left = left_behind(&login, names);
            // A timeout or a lost connection after userdel ran still leaves its files to hand over.
            if left == Left::Gone {
                hand()?;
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

/// Read from the name the uid now has in passwd: a uid gone or renamed is no account left behind.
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

/// AccountsService's own error leaves the account as it was; a timeout says nothing of how far
/// the call got.
fn answered(name: Option<&str>) -> bool {
    matches!(
        name,
        Some(
            "org.freedesktop.Accounts.Error.PermissionDenied"
                | "org.freedesktop.Accounts.Error.Failed"
        )
    )
}

/// An account a `definite` answer left as it was gets lingering back through `resume`; any other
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
        Left::Kept | Left::Unknown => not_restored("unsure", why.text().unwrap_or_default()),
    }
}

fn not_made(login: &str, code: Option<i32>, why: String) -> Failure {
    use helper::add::Reached;
    let after = and_why(Failure::Text(why.clone()));
    Failure::Text(match code.and_then(Reached::of_code) {
        Some(Reached::Made) => tr!("account-made-password-unset", login = login, why = after),
        Some(Reached::Password) => tr!("account-made-not-expired", login = login, why = after),
        Some(Reached::Standard) => tr!("account-made-standard", login = login, why = after),
        Some(Reached::HomeThere) => tr!("account-home-there", login = login, why = after),
        Some(Reached::NoHome) => tr!("account-made-no-home", login = login, why = after),
        Some(Reached::Nothing) | None => tr!("account-not-made", login = login, why = after),
    })
}

fn expire(login: &str) -> Result<(), Failure> {
    let change = helper::expire::Expire {
        login: login.into(),
    };
    pkexec(helper_command(&change.args()))?.map_err(|why| {
        Failure::Text(tr!(
            "account-expire-failed",
            login = login,
            why = and_why(Failure::Text(why))
        ))
    })
}

fn remote_command(login: &str, on: bool) -> Command {
    let change = helper::remote::LogOn {
        login: login.into(),
        on,
    };
    helper_command(&change.args())
}

fn remote_log_on(login: &str, on: bool) -> Result<(), Failure> {
    pkexec(remote_command(login, on))?.map_err(|why| {
        Failure::Text(tr!(
            "account-remote-failed",
            login = login,
            why = and_why(Failure::Text(why))
        ))
    })
}

fn switch(login: &str, to: Turn, hash: Option<&str>) -> Result<(), Failure> {
    let change = helper::switch::Switch {
        login: login.into(),
        to,
    };
    pkexec_with(helper_command(&change.args()), hash, APPLY_TIMEOUT)?
        .map_err(|(code, why)| not_switched(login, to, code, why))
}

fn not_switched(login: &str, to: Turn, code: Option<i32>, why: String) -> Failure {
    if code == Some(i32::from(helper::switch::Failed::NoPassword.code())) {
        return Failure::Text(tr!("account-switch-no-password", login = login));
    }
    let on = if to == Turn::Off { "no" } else { "yes" };
    let why = and_why(Failure::Text(why));
    Failure::Text(tr!(
        "account-switch-failed",
        login = login,
        on = on,
        why = why
    ))
}

/// Waits until AccountsService has read the change, so the next list is not the old one.
async fn follow_switch(conn: &zbus::Connection, path: &str, on: bool) {
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        let locked = conn
            .call_method(
                Some(DEST),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(USER_IFACE, "Locked"),
            )
            .await
            .and_then(|r| r.body().deserialize::<OwnedVariant>())
            .map(|v| v.downcast_ref::<bool>());
        match locked {
            Ok(Ok(locked)) if locked == on => std::thread::sleep(Duration::from_millis(100)),
            _ => return,
        }
    }
}

fn helper_command(args: &[OsString]) -> Command {
    let mut c = Command::new(PKEXEC);
    c.arg(helper::PATH)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    c
}

/// One pkexec prompt runs the accounts helper, which hands the deleted account `uid`'s files in
/// [`SHARED`] to root (removing its crontabs, at jobs, links, FIFOs and sockets), those of its
/// primary group `gid` to group root, and its kept `home`, if any, to root:root with mode 0700.
/// It removes the crontabs named `login` and the fingerprints stored under it too.
fn hand_command(uid: u32, gid: Option<u32>, home: Option<&Path>, login: &str) -> Command {
    let order = helper::Order {
        uid,
        gid,
        home: home.map(Path::to_path_buf),
        login: helper::plain_login(login).then(|| login.to_string()),
    };
    helper_command(&order.args())
}

fn give_command(uid: u32, gid: Option<u32>, home: &Path, login: &str, to: &str) -> Command {
    let give = helper::Give {
        order: helper::Order {
            uid,
            gid,
            home: Some(home.to_path_buf()),
            login: helper::plain_login(login).then(|| login.to_string()),
        },
        to: to.to_string(),
    };
    helper_command(&give.args())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HomeNow {
    Root,
    /// The account's that was to have it.
    Given,
    /// Neither's alone.
    Open,
}

fn home_now(home: &Path, to: Option<&str>) -> HomeNow {
    match to {
        _ if home_locked(home) => HomeNow::Root,
        Some(to) if home_given(home, to) => HomeNow::Given,
        _ => HomeNow::Open,
    }
}

fn home_given(home: &Path, to: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(Some(to)) = helper::remote::account(to) else {
        return false;
    };
    std::fs::symlink_metadata(home).is_ok_and(|m| m.uid() == to.uid && m.mode() & 0o077 == 0)
}

/// Keep Files locks only a folder, not a link, that the deleted account owned.
fn kept_home(home: &Path, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(home).is_ok_and(|m| m.is_dir() && m.uid() == uid)
}

/// A folder of the account's own or nothing at all: `userdel` deletes whatever is there.
fn removable_home(home: &Path, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    match std::fs::symlink_metadata(home) {
        Ok(m) => m.is_dir() && m.uid() == uid,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// None for root where the home is no folder of the account's. Giving such a home would hand over
/// nothing, and Delete Files would take somebody else's, so both are refused.
fn kept_for<'a>(
    files: &Files,
    home: &'a Path,
    uid: u32,
    login: &str,
) -> Result<Option<&'a Path>, Failure> {
    let kept = kept_home(home, uid).then_some(home);
    match files {
        Files::Remove if removable_home(home, uid) => Ok(None),
        Files::Remove => Err(Failure::Text(tr!(
            "account-files-not-its-own",
            login = login,
            home = home.display().to_string()
        ))),
        Files::Keep => Ok(kept),
        Files::Give(_) if kept.is_some() => Ok(kept),
        Files::Give(to) => Err(Failure::Text(tr!(
            "account-home-not-its-own",
            login = login,
            to = to,
            home = home.display().to_string()
        ))),
    }
}

/// The helper follows no link and refuses a home under a folder others can write.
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

/// A setgid bit on a folder still leaves it root's alone.
fn locked(uid: u32, gid: u32, mode: u32) -> bool {
    uid == 0 && gid == 0 && mode & 0o077 == 0
}

fn home_locked(home: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(home).is_ok_and(|m| locked(m.uid(), m.gid(), m.mode()))
}

#[derive(Debug, PartialEq, Eq)]
enum Handable {
    /// Yes, with the real path of its kept home, if any.
    Yes(Option<PathBuf>),
    /// Yes for the shared folders, but a folder above its home others can write.
    HomeUnsafe,
    /// A uid outside the accounts' range, or passwd unread.
    Unsafe,
    /// passwd gave its uid to this account while the prompts were up.
    Taken(String),
}

fn may_hand(home: Option<&Path>, uid: u32) -> Handable {
    if !(UID_MIN..UID_MAX).contains(&uid) {
        return Handable::Unsafe;
    }
    match repriselogin::users::by_uid(uid) {
        Ok(None) => match home {
            None => Handable::Yes(None),
            Some(h) => real_home(h, owner).map_or(Handable::HomeUnsafe, |r| Handable::Yes(Some(r))),
        },
        Ok(Some(e)) => Handable::Taken(e.name),
        Err(_) => Handable::Unsafe,
    }
}

/// `free`: no group has the gid any more.
fn own_group(gid: u32, free: impl Fn(u32) -> bool) -> Option<u32> {
    ((UID_MIN..UID_MAX).contains(&gid) && free(gid)).then_some(gid)
}

/// A deleted account whose files still are its old user ID's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gone {
    pub uid: u32,
    /// Its primary group as [`own_group`] gives it.
    pub gid: Option<u32>,
    pub login: String,
    /// The folder Keep Files left.
    pub home: Option<PathBuf>,
    /// The account that gets `home`; None for root.
    pub to: Option<String>,
}

/// Each try looks at passwd, group and the folder anew: much can have changed since the last one.
fn hand_over(mut gone: Gone, said: Said<'_>) -> Result<(), Failure> {
    said(Step::Handing);
    let free = |g| helper::free(helper::Db::Group, g).is_ok_and(|free| free);
    gone.gid = gone.gid.and_then(|g| own_group(g, free));
    let missing = |e: std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    (gone.home).take_if(|h| h.symlink_metadata().is_err_and(missing));
    hand_to_root(&gone, may_hand, home_now, |c| {
        pkexec_with(c, None, APPLY_TIMEOUT)
    })
}

/// `may`: whether the files may be handed over, and after a failure whether the uid was taken
/// since. `now`: whose the home is after the run.
fn hand_to_root(
    gone: &Gone,
    may: impl Fn(Option<&Path>, u32) -> Handable,
    now: impl Fn(&Path, Option<&str>) -> HomeNow,
    run: impl FnOnce(Command) -> Ran,
) -> Result<(), Failure> {
    let (uid, gid, login) = (gone.uid, gone.gid, gone.login.as_str());
    let (home, to) = (gone.home.as_deref(), gone.to.as_deref());
    let verdict = may(home, uid);
    let home_unsafe = verdict == Handable::HomeUnsafe;
    let real = match &verdict {
        Handable::Yes(real) => real.clone(),
        _ => None,
    };
    let order = || match (&real, to) {
        (Some(home), Some(to)) => give_command(uid, gid, home, login, to),
        _ => hand_command(uid, gid, real.as_deref(), login),
    };
    let told = |why: String, taken: Option<&str>, home_open: bool, shared_open: bool| {
        let case = match (taken.is_some(), gid.is_some()) {
            (true, true) => "taken-group",
            (true, false) => "taken",
            (false, true) => "free-group",
            (false, false) => "free",
        };
        let account = taken.unwrap_or_default();
        let (uid, gid) = (
            uid.to_string(),
            gid.map(|g| g.to_string()).unwrap_or_default(),
        );
        let places = (SHARED.iter().map(|(p, _)| *p))
            .collect::<Vec<_>>()
            .join(", ");
        let home = home.filter(|_| home_open);
        let mut text = match (home, shared_open) {
            (Some(h), true) => tr!(
                "account-kept-files-open",
                login = login,
                uid = uid,
                gid = gid,
                home = h.display().to_string(),
                places = places,
                case = case,
                taken = account
            ),
            (Some(h), false) if home_unsafe => tr!(
                "account-home-unsafe",
                login = login,
                uid = uid,
                home = h.display().to_string()
            ),
            (Some(h), false) => tr!(
                "account-home-open",
                login = login,
                uid = uid,
                home = h.display().to_string()
            ),
            (None, _) => tr!(
                "account-left-files-open",
                login = login,
                uid = uid,
                gid = gid,
                places = places,
                case = case,
                taken = account
            ),
        };
        text.push_str(&and_why(Failure::Text(why)));
        // The helper itself, as it looks at everything again when the command is run.
        if let (Some(home), Some(_), None) = (home, &real, taken) {
            let words = order();
            let words = words.get_args().map(Path::new);
            text.push_str("\n\n");
            text.push_str(&tr!(
                "account-by-hand",
                home = home.display().to_string(),
                command = format!("sudo {}", reprisefs::ops::shell_paths(words))
            ));
        }
        // The helper hands over nothing that has an owner again, nor a home others can swap.
        if taken.is_some() || (home_unsafe && !shared_open) {
            return Failure::Text(text);
        }
        Failure::Open {
            text,
            left: Box::new(gone.clone()),
        }
    };
    match &verdict {
        Handable::Yes(_) | Handable::HomeUnsafe => {}
        Handable::Unsafe => return Err(told(String::new(), None, true, true)),
        Handable::Taken(name) => return Err(told(String::new(), Some(name), true, true)),
    }
    let ran = run(order());
    let now = real.as_deref().map(|h| now(h, to));
    let home_open = home_unsafe || now == Some(HomeNow::Open);
    match ran {
        Ok(Ok(())) if !home_open => Ok(()),
        Ok(Ok(())) => Err(told(String::new(), None, true, false)),
        Err(Failure::Dismissed) => Err(told(String::new(), None, home_open, true)),
        Ok(Err(_)) | Err(_) => {
            let (code, why) = match ran {
                Ok(done) => done.err().unwrap_or_default(),
                Err(why) => (None, why.text().unwrap_or_default()),
            };
            let taken = match may(None, uid) {
                Handable::Taken(name) => Some(name),
                _ => None,
            };
            let (Some(to), Some(home), Some(now @ (HomeNow::Given | HomeNow::Root))) =
                (to, &real, now)
            else {
                return Err(told(why, taken.as_deref(), home_open, true));
            };
            // The shared folders were not all searched once the uid was taken.
            let why = and_why(match taken {
                Some(name) => told(why, Some(&name), false, true),
                None => Failure::Text(why),
            });
            let now = match now {
                HomeNow::Given if code == Some(i32::from(helper::HOME_WHOLE)) => "whole",
                HomeNow::Given => "given",
                _ => "root",
            };
            Err(Failure::Text(tr!(
                "account-not-all-given",
                login = login,
                to = to,
                home = home.display().to_string(),
                now = now,
                why = why
            )))
        }
    }
}

/// The outer error is [`pkexec`]'s; the inner one the program's exit code and stderr.
type Ran = Result<Result<(), (Option<i32>, String)>, Failure>;

/// Runs the pkexec command `c`. The outer error is pkexec's own (dismissed, not allowed, given
/// up); the inner one is the stderr of the program it ran, which failed.
fn pkexec(c: Command) -> Result<Result<(), String>, Failure> {
    pkexec_within(c, APPLY_TIMEOUT)
}

fn pkexec_within(c: Command, limit: Duration) -> Result<Result<(), String>, Failure> {
    Ok(pkexec_with(c, None, limit)?.map_err(|(_, why)| why))
}

/// [`pkexec`] with `stdin` as a line of the program's standard input, telling its exit code too.
fn pkexec_with(mut c: Command, stdin: Option<&str>, limit: Duration) -> Ran {
    let what = std::iter::once(c.get_program())
        .chain(c.get_args())
        .map(|a| a.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    let hands_over = (c.get_args()).any(|a| a == helper::HAND_OVER || a == helper::GIVE);
    // pkexec refuses to start with a shell that /etc/shells does not list.
    c.env_remove("SHELL");
    if stdin.is_some() {
        c.stdin(Stdio::piped());
    }
    let ran = c
        .spawn()
        .and_then(|mut child| {
            // A line fits the pipe before anything reads it. A pkexec that ended without reading
            // it is told by its exit.
            if let (Some(mut pipe), Some(line)) = (child.stdin.take(), stdin) {
                let _ = std::io::Write::write_all(&mut pipe, format!("{line}\n").as_bytes());
            }
            finished(child, limit)
        })
        .map_err(|e| format!("{PKEXEC}: {}", ioerr::why(&e)))?;
    let Some(out) = ran else {
        log::warn!("{what}: stopped after {limit:?}");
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
        // The helper's 2: it refused its command line, in words meant for the log.
        Some(2) if hands_over => {
            log::error!("{what}: {}: {why}", out.status);
            Ok(Err((Some(2), tr!("account-hand-refused"))))
        }
        code => {
            log::error!("{what}: {}: {why}", out.status);
            Ok(Err((code, why)))
        }
    }
}

/// None once `limit` passed and the child was killed: polkitd then drops its prompt. A pkexec past
/// the prompt runs as root and cannot be killed: it is waited for however long it takes.
fn finished(mut child: Child, limit: Duration) -> std::io::Result<Option<Output>> {
    use std::os::unix::process::ExitStatusExt;
    let (stdout, stderr) = (drained(child.stdout.take()), drained(child.stderr.take()));
    let until = Instant::now() + limit;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() >= until {
            let killed = child.kill().is_ok();
            let s = child.wait()?;
            if killed && s.signal() == Some(libc::SIGKILL) {
                return Ok(None);
            }
            break s;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let joined = |h: Option<std::thread::JoinHandle<Vec<u8>>>| {
        h.and_then(|h| h.join().ok()).unwrap_or_default()
    };
    Ok(Some(Output {
        status,
        stdout: joined(stdout),
        stderr: joined(stderr),
    }))
}

/// Read on a thread, so a full pipe never stalls the child.
fn drained(
    pipe: Option<impl std::io::Read + Send + 'static>,
) -> Option<std::thread::JoinHandle<Vec<u8>>> {
    let mut pipe = pipe?;
    Some(std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        bytes
    }))
}

/// `why` after a blank line, for the end of a message; nothing for a dismissed prompt.
fn and_why(why: Failure) -> String {
    let text = why.text().filter(|t| !t.is_empty());
    text.map_or_else(String::new, |t| format!("\n\n{t}"))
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

/// Sets the flag that lets the daemon's polkit check ask for a password; without it, a change that
/// needs one is refused outright.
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

/// The Start panel reads `~/.face` first, SDDM's greeter `~/.face.icon`: the ones you keep take the
/// new picture too.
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
        // A `.face.icon` linked to `.face` already follows it.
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
            files: Files::Remove,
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
    fn an_account_is_switched_off_only_while_another_administrator_can_log_on_and_it_is_logged_off()
    {
        let row = |uid, admin, off, logged_on| User {
            uid,
            path: format!("/u{uid}"),
            login: format!("u{uid}"),
            admin,
            off,
            logged_on,
            ..Default::default()
        };
        let switch = |uid: u32, on| {
            let (path, login) = (format!("/u{uid}"), format!("u{uid}"));
            [match on {
                false => Op::SwitchOff { path, login },
                true => Op::SwitchOn {
                    path,
                    login,
                    password: None,
                },
            }]
        };
        let rows = [
            row(1, true, false, true),
            row(2, true, true, false),
            row(3, false, false, false),
        ];
        assert_eq!(refusal(&switch(3, false), &rows), None);
        assert_eq!(refusal(&switch(1, true), &rows), None);
        assert!(
            refusal(&switch(1, false), &rows)
                .unwrap()
                .contains("is logged on"),
            "its lock screen could not be opened"
        );
        let rows = [row(1, true, false, false), row(2, true, true, false)];
        assert_eq!(refusal(&switch(1, false), &rows), Some(only_admin()));
        let demote = Op::Admin {
            path: "/u1".into(),
            admin: false,
        };
        assert_eq!(
            refusal(&[demote], &rows),
            Some(only_admin()),
            "the other one is switched off"
        );
    }

    #[test]
    fn an_expired_administrator_is_none_who_can_log_on_when_another_is_deleted_or_demoted() {
        let row = |uid, admin| User {
            uid,
            path: format!("/u{uid}"),
            admin,
            ..Default::default()
        };
        let rows = [row(1, true), row(2, true), row(3, true), row(4, false)];
        let demote = |uid| Op::Admin {
            path: format!("/u{uid}"),
            admin: false,
        };
        let delete = |uid| Op::Delete {
            uid,
            files: Files::Keep,
        };
        let left = |ops: &[Op], gone: &[u32]| {
            let asked = std::cell::RefCell::new(Vec::new());
            let done = one_stays(ops, &rows, |u| {
                asked.borrow_mut().push(u.uid);
                Ok(gone.contains(&u.uid))
            });
            (done, asked.into_inner())
        };
        let only = || Err(Failure::Text(only_admin()));
        assert_eq!(left(&[demote(1)], &[2, 3]), (only(), vec![2, 3]));
        assert_eq!(left(&[delete(1)], &[2, 3]), (only(), vec![2, 3]));
        assert_eq!(left(&[delete(1)], &[2]), (Ok(()), vec![2, 3]));
        assert_eq!(left(&[delete(2)], &[]), (Ok(()), vec![1]), "one is enough");
        assert_eq!(left(&[delete(4)], &[1, 2, 3]), (Ok(()), vec![]));
        let refused = one_stays(&[delete(1)], &rows, |_| Err(Failure::Dismissed));
        assert_eq!(refused, Err(Failure::Dismissed), "nothing is changed");
    }

    #[test]
    fn an_account_left_without_a_home_of_its_own_is_only_to_be_deleted() {
        let told = |code| not_made("mia", Some(code), "denied".into()).text().unwrap();
        assert_eq!(
            told(8),
            "The account mia was made, but the folder for its files is missing or belongs to \
             somebody else. Delete the account again before anybody uses it.\n\ndenied"
        );
        assert!(told(4).contains("Set one on the Password tab"));
    }

    #[test]
    fn a_switch_the_helper_refused_for_want_of_a_password_says_where_to_set_one() {
        let told = |to, code| {
            let failed = not_switched("mia", to, Some(code), "denied".into());
            failed.text().unwrap()
        };
        assert_eq!(
            told(Turn::On, 4),
            "The account mia has no password, so it cannot be switched on. Type a new password for \
             it on the Password tab, which switches it on too."
        );
        assert_eq!(
            told(Turn::NewPassword, 1),
            "The account mia could not be switched on.\n\ndenied"
        );
        assert_eq!(
            told(Turn::Off, 1),
            "The account mia could not be switched off.\n\ndenied"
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
    fn remote_log_on_changes_through_pkexec_of_the_helper_which_names_the_group() {
        for (on, word) in [(true, "on"), (false, "off")] {
            let c = remote_command("mia", on);
            assert_eq!(c.get_program(), PKEXEC);
            let args: Vec<_> = c.get_args().collect();
            assert_eq!(args, [helper::PATH, "--remote-log-on", "mia", word]);
        }
    }

    #[test]
    fn whether_an_account_may_log_on_remotely_is_unknown_when_a_read_fails() {
        let failed = || std::io::Error::from_raw_os_error(libc::EIO);
        let mia = |gid| {
            move |name: &str| {
                Ok(Some(Account {
                    name: name.into(),
                    uid: 1001,
                    gid,
                }))
            }
        };
        let group = |members: &[&str]| {
            Some(Group {
                gid: 970,
                members: members.iter().map(|m| m.to_string()).collect(),
            })
        };
        type Read<'a> = Result<&'a Option<Group>, std::io::Error>;
        let (with, without) = (group(&["leo", "mia"]), group(&["leo"]));
        assert_eq!(in_group(Read::Ok(&with), "mia", mia(1001)), Some(true));
        assert_eq!(in_group(Read::Ok(&without), "mia", mia(1001)), Some(false));
        assert_eq!(in_group(Read::Ok(&without), "mia", mia(970)), Some(true));
        assert_eq!(
            in_group(Read::Ok(&None), "mia", mia(1001)),
            Some(false),
            "no group"
        );
        assert_eq!(in_group(Read::Err(failed()), "mia", mia(1001)), None);
        assert_eq!(in_group(Read::Ok(&with), "mia", |_| Err(failed())), None);
        assert_eq!(
            in_group(Read::Ok(&with), "mia", |_| Ok(None)),
            None,
            "no entry"
        );
    }

    #[test]
    fn what_pkexec_and_the_helper_end_with_is_told_in_words() {
        let not_allowed = || Err(Failure::Text(reprisekit::kit_tr!("polkit-not-allowed")));
        for (script, ended) in [
            (
                "echo 'uid 5 is outside' >&2; exit 2",
                Ok(Err(tr!("account-hand-refused"))),
            ),
            ("echo dismissed >&2; exit 126", Err(Failure::Dismissed)),
            ("exit 127", not_allowed()),
            ("echo 'Error: Not authorized' >&2; exit 127", not_allowed()),
            (
                "echo 'Cannot run program' >&2; exit 127",
                Ok(Err("Cannot run program".into())),
            ),
            (
                "printenv SHELL >&2 || echo 'no shell' >&2; exit 1",
                Ok(Err("no shell".into())),
            ),
        ] {
            let mut c = Command::new("/bin/sh");
            c.args(["-c", script, helper::HAND_OVER])
                .env("SHELL", "/opt/odd/shell")
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            let limit = Duration::from_secs(60);
            assert_eq!(pkexec_within(c, limit), ended, "{script}");
        }
    }

    fn sam(uid: u32, gid: Option<u32>) -> Gone {
        Gone {
            uid,
            gid,
            login: "sam".into(),
            home: None,
            to: None,
        }
    }

    #[test]
    fn files_are_handed_to_root_through_one_pkexec_of_the_helper() {
        let c = hand_command(1001, Some(1002), Some(Path::new("/srv/-sam")), "sam");
        assert_eq!(c.get_program(), PKEXEC);
        let args: Vec<_> = c.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args,
            [
                helper::PATH,
                "--hand-over",
                "1001",
                "1002",
                "/srv/-sam",
                "sam"
            ]
        );
        let c = hand_command(1001, None, None, "s/m");
        let args: Vec<_> = c.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args[1..],
            ["--hand-over", "1001", "-", "-", "-"],
            "no own group, no home to lock, no login a crontab can be named after"
        );
    }

    #[test]
    fn a_kept_home_is_given_through_the_same_one_pkexec() {
        let home = scratch("give");
        let yes = |h: Option<&Path>, _| Handable::Yes(h.map(Path::to_path_buf));
        let ran = std::cell::RefCell::new(Vec::new());
        let me = helper::remote::account("root").unwrap().unwrap().name;
        let gone = Gone {
            home: Some(home.clone()),
            to: Some(me),
            ..sam(1001, Some(1001))
        };
        let done = hand_to_root(&gone, yes, home_now, |c| {
            ran.borrow_mut()
                .extend(c.get_args().map(|a| a.to_string_lossy().into_owned()));
            Ok(Ok(()))
        });
        let home_text = home.to_str().unwrap();
        assert_eq!(
            ran.into_inner(),
            [
                helper::PATH,
                "--give-files",
                "1001",
                "1001",
                home_text,
                "sam",
                "root"
            ]
        );
        let Err(Failure::Open { text, left }) = done else {
            panic!("a home that is still open is told")
        };
        let by_hand = format!(
            "sudo {} --give-files 1001 1001 {home_text} sam root",
            helper::PATH
        );
        assert_eq!(text.lines().last(), Some(&*by_hand));
        assert_eq!(*left, gone, "another try gives it to the same account");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_home_that_was_not_all_given_says_whose_it_is_and_why() {
        let gone = Gone {
            home: Some("/home/sam".into()),
            to: Some("mia".into()),
            ..sam(1001, None)
        };
        let yes = |h: Option<&Path>, _| Handable::Yes(h.map(Path::to_path_buf));
        let ended = |code, now, may: &dyn Fn(Option<&Path>, u32) -> Handable| {
            let run = |_| Ok(Err((Some(code), "uid 1001 is in use".to_string())));
            let failed = hand_to_root(&gone, may, |_, _| now, run).unwrap_err();
            failed.text().unwrap()
        };
        let told = |now, may: &dyn Fn(Option<&Path>, u32) -> Handable| ended(1, now, may);
        let whole = i32::from(helper::HOME_WHOLE);
        assert_eq!(
            ended(whole, HomeNow::Given, &yes),
            "The account sam was deleted, and its folder /home/sam is mia's now with all the files \
             in it. Something outside that folder could not be done.\n\nuid 1001 is in use"
        );
        assert_eq!(
            ended(whole, HomeNow::Root, &yes),
            told(HomeNow::Root, &yes),
            "a folder that is root's was not given"
        );
        assert_eq!(
            told(HomeNow::Root, &yes),
            "The account sam was deleted, but giving its files to mia stopped before the end. They \
             are in /home/sam, which only an administrator can open now, as root.\n\nuid 1001 is \
             in use"
        );
        assert_eq!(
            told(HomeNow::Given, &yes),
            "The account sam was deleted and its folder /home/sam is mia's now, but not all of the \
             files in it.\n\nuid 1001 is in use"
        );
        assert!(told(HomeNow::Open, &yes).contains("still belong to its old user ID 1001"));
        let then_taken = |h: Option<&Path>, _| match h {
            Some(h) => Handable::Yes(Some(h.into())),
            None => Handable::Taken("al".into()),
        };
        let taken = told(HomeNow::Root, &then_taken);
        assert!(
            taken.contains("only an administrator can open now"),
            "{taken}"
        );
        assert!(
            taken.contains("the account al, which has been given"),
            "{taken}"
        );
        assert!(taken.ends_with("\n\nuid 1001 is in use"), "{taken}");
        let taken = told(HomeNow::Open, &then_taken);
        assert!(
            taken.contains("now belong to the account al") && !taken.contains("sudo"),
            "no command for files that have an owner again: {taken}"
        );
    }

    #[test]
    fn a_home_that_cannot_go_to_the_account_picked_for_it_refuses_the_delete() {
        use std::os::unix::fs::MetadataExt;
        let d = scratch("give-refused");
        let home = d.join("sam");
        std::fs::create_dir(&home).unwrap();
        let uid = std::fs::metadata(&home).unwrap().uid();
        let link = d.join("link");
        std::os::unix::fs::symlink(&home, &link).unwrap();
        let give = Files::Give("mia".into());
        assert_eq!(kept_for(&give, &home, uid, "sam"), Ok(Some(home.as_path())));
        for (odd, uid) in [(&link, uid), (&home, uid + 1), (&d.join("gone"), uid)] {
            assert_eq!(
                kept_for(&give, odd, uid, "sam"),
                Err(Failure::Text(format!(
                    "The account sam was not deleted, because its files cannot go to mia: {} is a \
                     link, or no folder of that account. Pick who can open them again, or delete \
                     them.",
                    odd.display()
                )))
            );
            assert_eq!(kept_for(&Files::Keep, odd, uid, "sam"), Ok(None));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn delete_files_refuses_a_home_that_is_a_link_or_somebody_elses() {
        use std::os::unix::fs::MetadataExt;
        let d = scratch("remove-refused");
        let home = d.join("ann");
        std::fs::create_dir(&home).unwrap();
        let uid = std::fs::metadata(&home).unwrap().uid();
        let link = d.join("link");
        std::os::unix::fs::symlink(&home, &link).unwrap();
        for (home, uid) in [(&home, uid), (&d.join("gone"), uid)] {
            assert_eq!(kept_for(&Files::Remove, home, uid, "sam"), Ok(None));
        }
        let root = PathBuf::from("/");
        for (odd, uid) in [(&home, uid + 1), (&link, uid), (&root, uid + 1)] {
            assert_eq!(
                kept_for(&Files::Remove, odd, uid, "sam"),
                Err(Failure::Text(format!(
                    "The account sam was not deleted: {} is a link, or belongs to somebody else, \
                     and Delete Files would delete what is in it. Choose Keep Files to delete the \
                     account alone.",
                    odd.display()
                )))
            );
            assert_eq!(kept_for(&Files::Keep, odd, uid, "sam"), Ok(None));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_group_is_handed_over_only_when_it_was_a_person_s_and_no_group_has_its_gid() {
        assert_eq!(own_group(1001, |_| true), Some(1001));
        assert_eq!(own_group(1001, |_| false), None, "a group still there");
        assert_eq!(own_group(100, |_| true), None, "a system group");
        assert_eq!(own_group(60000, |_| true), None);
    }

    #[test]
    fn only_a_folder_the_deleted_account_owned_is_locked() {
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
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_a_hand_over_leaves_open_is_told() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let d = scratch("open");
        let home = d.join("sam");
        std::fs::create_dir(&home).unwrap();
        let uid = std::fs::metadata(&home).unwrap().uid();
        let places = "/tmp, /var/tmp, /dev/shm, /var/spool/mail, /var/mail, /var/spool/cron, \
                      /var/spool/atd, /var/spool/at";
        let at_home = Gone {
            home: Some(home.clone()),
            ..sam(uid, None)
        };
        let yes = |_: Option<&Path>, _| Handable::Yes(Some(home.clone()));
        let open = |text: String, left: &Gone| {
            let left = Box::new(left.clone());
            Err(Failure::Open { text, left })
        };
        let h = home.display();
        let command = format!(
            "\n\nAn administrator can change the owner of {h} in a terminal with this command:\nsudo {} \
             --hand-over {uid} - {h} sam",
            helper::PATH
        );
        let kept = |why: &str, command: &str| {
            let text = format!(
                "The account sam was deleted, but its files in {h}, and any it left in {places}, \
                 still belong to its old user ID {uid}, which the next account added may be given. \
                 Try again before you add an account.{why}{command}"
            );
            open(text, &at_home)
        };
        let home_only = || {
            let text = format!(
                "The account sam was deleted, but its files in {h} still belong to its old user ID \
                 {uid}, which the next account added may be given. Try again before you add an \
                 account.{command}"
            );
            open(text, &at_home)
        };
        assert_eq!(
            hand_to_root(&at_home, yes, home_now, |_| Err(Failure::Dismissed)),
            kept("", &command),
            "a dismissed prompt is told once the account is gone"
        );
        let on_home = |c: Command| {
            let args: Vec<_> = c.get_args().map(|a| a.to_owned()).collect();
            assert_eq!(args[2], *uid.to_string());
            assert_eq!(args[4], *home);
            Ok(Err((Some(1), "/home/sam: denied".into())))
        };
        assert_eq!(
            hand_to_root(&at_home, yes, home_now, on_home),
            kept("\n\n/home/sam: denied", &command)
        );
        let chmod_only = |_| {
            std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
            Ok(Ok(()))
        };
        assert_eq!(
            hand_to_root(&at_home, yes, home_now, chmod_only),
            home_only(),
            "mode 0700 alone leaves the old owner"
        );
        let unsafe_home = |_: Option<&Path>, _| Handable::HomeUnsafe;
        let walk_only = |c: Command| {
            let home_arg = c.get_args().nth(4).map(|a| a.to_owned());
            assert_eq!(home_arg.as_deref(), Some(std::ffi::OsStr::new("-")));
            Ok(Ok(()))
        };
        assert_eq!(
            hand_to_root(&at_home, unsafe_home, home_now, walk_only),
            Err(Failure::Text(format!(
                "The account sam was deleted, but its files in {h} still belong to its old user ID \
                 {uid}, which the next account added may be given. They were left as they are, \
                 because it is not certain that only root can change the folders above them. Before \
                 you add an account, have an administrator delete them or move them to a folder \
                 that only root can open."
            ))),
            "the shared folders are walked without a home others could swap, which no try can help"
        );
        assert_eq!(
            hand_to_root(&at_home, unsafe_home, home_now, |_| Err(Failure::Dismissed)),
            kept("", ""),
            "another try is left for the shared folders"
        );
        let refused = |may: Handable| {
            let may = std::cell::RefCell::new(Some(may));
            let may = |_: Option<&Path>, _| may.borrow_mut().take().unwrap();
            hand_to_root(&at_home, may, home_now, |_| panic!("nothing to run"))
        };
        assert_eq!(refused(Handable::Unsafe), kept("", ""));
        assert_eq!(
            refused(Handable::Taken("al".into())),
            Err(Failure::Text(format!(
                "The account sam was deleted, but its files in {h}, and any it left in {places}, \
                 now belong to the account al, which has been given the old user ID {uid}."
            ))),
            "a uid passwd gave away while the prompts were up is named, and no try can help"
        );
        std::fs::remove_dir_all(&d).unwrap();

        let none = |_: Option<&Path>, _| Handable::Yes(None);
        let left_only = sam(uid, None);
        assert_eq!(
            hand_to_root(&left_only, none, home_now, |_| Ok(Ok(()))),
            Ok(())
        );
        assert_eq!(
            hand_to_root(&left_only, none, home_now, |_| Ok(Err((
                Some(1),
                "chown: busy".into()
            )))),
            open(
                format!(
                    "The account sam was deleted, but files it left in {places} may still belong \
                     to its old user ID {uid}, which the next account added may be given. Try again \
                     before you add an account.\n\nchown: busy"
                ),
                &left_only
            )
        );
        let with_group = sam(uid, Some(1001));
        assert_eq!(
            hand_to_root(&with_group, none, home_now, |_| Ok(Err((
                Some(3),
                String::new()
            )))),
            open(
                format!(
                    "The account sam was deleted, but files it left in {places} may still belong \
                     to its old user ID {uid} or group ID 1001, which the next account or group \
                     added may be given. Try again before you add an account."
                ),
                &with_group
            ),
            "the account's own group is named with its user ID"
        );
        let gid_arg = |gid: Option<u32>| {
            let seen = std::cell::RefCell::new(String::new());
            let _ = hand_to_root(&sam(uid, gid), none, home_now, |c| {
                *seen.borrow_mut() = c.get_args().nth(3).unwrap().to_string_lossy().into();
                Ok(Ok(()))
            });
            seen.into_inner()
        };
        assert_eq!(gid_arg(Some(1001)), "1001");
        assert_eq!(gid_arg(None), "-");
        let asked = std::cell::Cell::new(0);
        let then_taken = |_: Option<&Path>, _| {
            asked.set(asked.get() + 1);
            match asked.get() {
                1 => Handable::Yes(None),
                _ => Handable::Taken("al".into()),
            }
        };
        assert_eq!(
            hand_to_root(&left_only, then_taken, home_now, |_| Ok(Err((
                Some(3),
                String::new()
            )))),
            Err(Failure::Text(format!(
                "The account sam was deleted, but files it left in {places} may now belong to the \
                 account al, which has been given the old user ID {uid}."
            ))),
            "the helper stopped on a uid an account was given since"
        );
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
        assert!(locked(0, 0, 0o42700), "a setgid bit");
        assert!(!locked(0, 0, 0o40750));
        assert!(!locked(1002, 0, 0o40700));
        assert!(!locked(0, 1002, 0o40700));
    }

    #[test]
    fn a_failure_after_other_changes_says_what_came_of_them() {
        let path = || "/u/1001".to_string();
        let pw = || Zeroizing::new("temp-pw1".to_string());
        let on = |password| Op::SwitchOn {
            path: path(),
            login: "mia".into(),
            password,
        };
        let set = Op::Password {
            path: path(),
            password: pw(),
        };
        let own = Op::OwnPassword {
            current: pw(),
            new: pw(),
        };
        let expire = Op::Expire { path: path() };
        let admin = Op::Admin {
            path: path(),
            admin: true,
        };
        let picture = Op::Picture {
            path: path(),
            file: "/run/face.png".into(),
            you: false,
        };
        let remote = Op::RemoteLogOn {
            login: "mia".into(),
            on: true,
        };
        let off = Op::SwitchOff {
            path: path(),
            login: "mia".into(),
        };
        let name = Op::RealName {
            path: path(),
            name: "Mia Bo".into(),
        };
        const REST: &str = "The other changes to the account were made.";
        const SOME: &str = "Some of the changes to the account were made, but not all of them.";
        const NO_PASSWORD: &str =
            "Some of the changes to the account were made. The password was not changed.";
        const UNSURE: &str =
            "Some of the changes to the account were made. The password may not have been changed.";
        const NOT_ASKED: &str = "Some of the changes to the account were made. The account will not \
                                 be asked for a new password at the next log on.";
        const KEPT: &str = "The new password was set, but the account will not be asked for a new \
                            one at the next log on.";
        const KEPT_SOME: &str = "The new password was set, but the account will not be asked for a \
                                 new one at the next log on. Some of the other changes to the \
                                 account were not made.";
        let with_pw = on(Some(pw()));
        // What is told of a dismissed prompt, and of a failure with a reason.
        for (ops, failed, dismissed, refused, has_picture) in [
            (vec![&set, &expire], 1, KEPT, KEPT, false),
            (vec![&with_pw, &expire], 1, KEPT, KEPT, false),
            (vec![&set, &expire, &remote], 1, KEPT_SOME, KEPT_SOME, false),
            (
                vec![&with_pw, &picture, &expire],
                1,
                KEPT_SOME,
                KEPT_SOME,
                false,
            ),
            (vec![&on(None), &expire], 1, NOT_ASKED, NOT_ASKED, false),
            (vec![&name, &admin, &expire], 1, NOT_ASKED, NOT_ASKED, false),
            (vec![&admin, &remote], 1, REST, REST, false),
            (vec![&set, &remote, &off], 1, SOME, SOME, false),
            (vec![&picture, &set, &remote], 2, REST, REST, true),
            (
                vec![&admin, &picture, &own],
                1,
                NO_PASSWORD,
                NO_PASSWORD,
                false,
            ),
            (
                vec![&name, &with_pw, &expire],
                1,
                NO_PASSWORD,
                UNSURE,
                false,
            ),
            (vec![&name, &set, &expire], 1, NO_PASSWORD, UNSURE, false),
            (vec![&name, &own], 1, NO_PASSWORD, UNSURE, false),
        ] {
            let ops: Vec<Op> = ops.into_iter().cloned().collect();
            let partly = |text: String| Failure::Partly {
                text,
                picture: has_picture,
            };
            let what = format!("step {failed} of {}", ops.len());
            let said = told(&ops, failed, Failure::Dismissed);
            assert_eq!(said, partly(dismissed.into()), "{what}");
            let said = told(&ops, failed, Failure::Text("denied".into()));
            assert_eq!(said, partly(format!("{refused}\n\ndenied")), "{what}");
            let first = told(&ops, 0, Failure::Dismissed);
            assert_eq!(first, Failure::Dismissed, "nothing changed");
        }
        for (op, unsure) in [(with_pw, true), (on(None), false), (name, false)] {
            let first = told(&[op, expire.clone()], 0, Failure::Text("denied".into()));
            let text = first.text().unwrap_or_default();
            assert!(text.starts_with("denied"), "{text}");
            assert_eq!(
                text.contains("may already have been changed"),
                unsure,
                "{text}"
            );
        }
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

        let restore = |r| {
            let failed = relinger(refused(), true, jo("jo"), resume(r));
            failed.text().unwrap_or_default()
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
        let sleeping = Command::new("sleep").arg("300").spawn().unwrap();
        let start = Instant::now();
        assert!(
            finished(sleeping, Duration::from_millis(100))
                .unwrap()
                .is_none()
        );
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "killed, not waited for"
        );
        let quick = Command::new("true").spawn().unwrap();
        let out = finished(quick, Duration::from_secs(60)).unwrap();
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
