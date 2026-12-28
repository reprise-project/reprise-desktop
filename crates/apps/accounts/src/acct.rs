//! Calls block until polkit is answered through the session agent: run them off the event loop.

use reprisekit::raster::Canvas;
use reprisekit::{ioerr, tr};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures_util::StreamExt;

use zbus::{OwnedObjectPath, OwnedVariant};
use zeroize::Zeroizing;

use repriseapp::Poster;
use reprisebus::{On, logind, polkit};
use reprisefs::owners::Others;
use repriselogin::machine::MACHINE_CONFIG;
use repriselogin::stock::Stock;

use crate::{passwd, picture};
use reprise_accounts_helper::change::Change;
pub use reprise_accounts_helper::delete::Files;
use reprise_accounts_helper::delete::{Delete, Ended, Refused};
use reprise_accounts_helper::remote::{Account, Group};
use reprise_accounts_helper::switch::Turn;
use reprise_accounts_helper::{self as helper, SHARED};

const DEST: &str = "org.freedesktop.Accounts";
const PATH: &str = "/org/freedesktop/Accounts";
const IFACE: &str = "org.freedesktop.Accounts";
const USER_IFACE: &str = "org.freedesktop.Accounts.User";

const READ_TIMEOUT: Duration = Duration::from_secs(5);
const APPLY_TIMEOUT: Duration = reprisebus::polkit::PROMPT_TIMEOUT;

const TYPE_STANDARD: i32 = 0;
const TYPE_ADMIN: i32 = 1;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct User {
    pub path: String,
    pub uid: u32,
    pub login: String,
    pub real_name: String,
    pub admin: bool,
    pub icon: String,
    /// What the account's file holds; None without one that can be read.
    pub face: Option<Canvas>,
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
        if self.real_name.trim().is_empty() { &self.login } else { &self.real_name }
    }

    /// The name and, after a full name, the user name: "Jo Doe (jo)".
    pub fn named(&self) -> String {
        reprisekit::person::named(&self.real_name, &self.login).text
    }

    pub fn kind(&self) -> String {
        if self.admin { tr!("account-administrator") } else { tr!("account-standard") }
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
        path: String,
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
    Delete {
        uid: u32,
        files: Files,
    },
    LogOff {
        uid: u32,
    },
}

impl Op {
    pub fn sets_password(&self) -> bool {
        matches!(
            self,
            Op::Password { .. } | Op::OwnPassword { .. } | Op::SwitchOn { password: Some(_), .. }
        )
    }
}

async fn connect(timeout: Duration) -> zbus::Result<zbus::Connection> {
    zbus::connection::Builder::system().method_timeout(timeout).build().await
}

fn names_in_use() -> Vec<String> {
    let of =
        |file| first_fields(&String::from_utf8_lossy(&std::fs::read(file).unwrap_or_default()));
    ["/etc/passwd", "/etc/group"].into_iter().flat_map(of).collect()
}

pub fn first_fields(text: &str) -> Vec<String> {
    text.lines().filter_map(|l| Some(l.split_once(':')?.0.to_string())).collect()
}

fn text(m: &HashMap<String, OwnedVariant>, k: &str) -> String {
    m.get(k).and_then(|v| v.downcast_ref::<&str>().ok()).unwrap_or_default().to_string()
}

fn user_of(path: &str, m: &HashMap<String, OwnedVariant>, me: u32) -> Option<User> {
    let system =
        m.get("SystemAccount").and_then(|v| v.downcast_ref::<bool>().ok()).unwrap_or(false);
    if system {
        return None;
    }
    let uid = m.get("Uid").and_then(|v| v.downcast_ref::<u64>().ok())? as u32;
    let kind =
        m.get("AccountType").and_then(|v| v.downcast_ref::<i32>().ok()).unwrap_or(TYPE_STANDARD);
    let password_mode = mode_of(reprisebus::prop(m, "PasswordMode"));
    Some(User {
        path: path.into(),
        uid,
        login: text(m, "UserName"),
        real_name: text(m, "RealName"),
        admin: kind == TYPE_ADMIN,
        icon: text(m, "IconFile"),
        face: None,
        stock: 0,
        home: text(m, "HomeDirectory"),
        you: uid == me,
        logged_on: false,
        online: false,
        password_mode,
        off: (m.get("Locked")).and_then(|v| v.downcast_ref::<bool>().ok()).unwrap_or(false),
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

fn mode_of(v: Option<i32>) -> PasswordMode {
    match v {
        Some(1) => PasswordMode::AtLogin,
        Some(2) => PasswordMode::Empty,
        _ => PasswordMode::Regular,
    }
}

pub fn sort(users: &mut [User]) {
    users.sort_by_cached_key(|u| (!u.you, reprisekit::names::natural_key(u.shown_name())));
}

async fn find_me(conn: &zbus::Connection, me: u32) -> zbus::Result<OwnedObjectPath> {
    let found =
        conn.call_method(Some(DEST), PATH, Some(IFACE), "FindUserById", &(i64::from(me),)).await?;
    found.body().deserialize()
}

/// Your own account, without its sessions and password mode.
pub fn own() -> zbus::Result<User> {
    let me = rustix::process::getuid().as_raw();
    zbus::block_on(async {
        let conn = connect(READ_TIMEOUT).await?;
        let path = find_me(&conn, me).await?;
        let m = reprisebus::props(&conn, DEST, path.as_str(), USER_IFACE).await?;
        let mut you = user_of(path.as_str(), &m, me)
            .ok_or_else(|| zbus::Error::Failure("a system account has no picture".into()))?;
        you.face = picture::file_of(&you);
        you.stock = Stock::stored().of(&you.login);
        Ok(you)
    })
}

/// AccountsService lists only the accounts it has seen: looking the rest of passwd's people up by
/// name makes it know them too.
pub fn read() -> zbus::Result<Vec<User>> {
    let me = rustix::process::getuid().as_raw();
    zbus::block_on(async {
        let conn = connect(READ_TIMEOUT).await?;
        let reply = conn.call_method(Some(DEST), PATH, Some(IFACE), "ListCachedUsers", &()).await?;
        let mut paths: Vec<OwnedObjectPath> = reply.body().deserialize()?;
        let mut extra: Vec<OwnedObjectPath> = Vec::new();
        let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        for login in reprisefs::opened::people(&passwd).into_iter().map(|p| p.login) {
            match conn
                .call_method(Some(DEST), PATH, Some(IFACE), "FindUserByName", &(login.as_str(),))
                .await
            {
                Ok(r) => extra.push(r.body().deserialize()?),
                Err(e) => log::warn!("FindUserByName {login}: {e}"),
            }
        }
        extra.extend(find_me(&conn, me).await);
        for p in extra {
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
        let mut users = Vec::new();
        for p in paths {
            // A user deleted since the listing is left out, not the whole list.
            match reprisebus::props(&conn, DEST, p.as_str(), USER_IFACE).await {
                Ok(m) => users.extend(user_of(p.as_str(), &m, me)),
                Err(e) => log::warn!("GetAll {}: {e}", p.as_str()),
            }
        }
        let asked = crate::remote::settings(Path::new(MACHINE_CONFIG)).group;
        let remote =
            helper::remote::group(&asked).inspect_err(|e| log::warn!("group {asked}: {e}"));
        let stock = Stock::now();
        for u in &mut users {
            u.face = picture::file_of(u);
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
    let account = account(login).inspect_err(|e| log::warn!("account {login}: {e}")).ok()??;
    Some(group.holds(&account))
}

pub fn password_mode(path: &str, you: bool) -> zbus::Result<PasswordMode> {
    zbus::block_on(async {
        let conn = connect(READ_TIMEOUT).await?;
        let mode = reprisebus::property(&conn, DEST, path, USER_IFACE, "PasswordMode").await?;
        let mode = mode_of(Some(mode));
        Ok(if you { yours(mode, passwd::own_has_none) } else { mode })
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum Told {
    /// The `PasswordMode` of the account at this object path changed.
    Mode(String),
    /// An account was added, deleted, or switched off or on, here or by another program, or a
    /// session began, ended or changed.
    Accounts,
}

pub fn follow(told: Poster<Told>) {
    let sessions = told.clone();
    reprisebus::thread::start("reprise-accounts-sessions", move || {
        reprisebus::sessions::follow(|| sessions.post(Told::Accounts));
    });
    reprisebus::thread::start("reprise-accounts-follow", move || zbus::block_on(follow_bus(told)));
}

async fn follow_bus(told: Poster<Told>) {
    let conn = match connect(READ_TIMEOUT).await {
        Ok(c) => c,
        Err(e) => {
            log::info!("account changes are not followed: {e}");
            return;
        }
    };
    let rules = [
        On::changed("", USER_IFACE),
        On::signal("", IFACE, "UserAdded"),
        On::signal("", IFACE, "UserDeleted"),
    ];
    let mut signals = reprisebus::signals(&conn, DEST, &rules).await;
    while let Some(signal) = signals.next().await {
        let reprisebus::Signal::Message(m) = signal else {
            continue;
        };
        let Some(t) = told_by(&m) else {
            continue;
        };
        if !told.send(t) {
            return;
        }
    }
}

fn told_by(m: &zbus::Message) -> Option<Told> {
    let h = m.header();
    match (h.interface().map(|i| i.as_str()), h.member().map(|m| m.as_str())) {
        (Some(IFACE), Some("UserAdded" | "UserDeleted")) => Some(Told::Accounts),
        _ if names(m, "Locked") => Some(Told::Accounts),
        _ => h.path().filter(|_| names(m, "PasswordMode")).map(|p| Told::Mode(p.to_string())),
    }
}

fn names(m: &zbus::Message, property: &str) -> bool {
    reprisebus::Changed::of(m).is_some_and(|c| c.names(property))
}

/// None under test, so nothing reaches the system bus or `passwd`.
#[derive(Clone, Copy)]
pub struct Sources {
    pub read: fn() -> zbus::Result<Vec<User>>,
    /// Every account's and every group's, as a new account gets a group of its own name.
    pub names: fn() -> Vec<String>,
    pub password_mode: fn(&str, bool) -> zbus::Result<PasswordMode>,
    pub apply: fn(&[Op]) -> Result<(), Failure>,
    /// Takes the password prompt of the changes under way.
    pub withdraw: fn(),
    /// What in the folders is not the account's with that user ID.
    pub others: fn(&[PathBuf], u32) -> Others,
    /// The folders next to that home which are the account's with that user ID too.
    pub beside: fn(&Path, u32) -> Vec<PathBuf>,
}

impl Default for Sources {
    fn default() -> Sources {
        if cfg!(test) {
            Sources {
                read: || Err(zbus::Error::Failure("no accounts under test".into())),
                names: Vec::new,
                password_mode: |_, _| Err(zbus::Error::Failure("no accounts under test".into())),
                apply: |_| Err(Failure::Text("no accounts under test".into())),
                withdraw: || {},
                others: |_, _| Others::default(),
                beside: |_, _| Vec::new(),
            }
        } else {
            Sources {
                read,
                names: names_in_use,
                password_mode,
                apply,
                withdraw,
                others: reprisefs::owners::others_than,
                beside: reprisefs::owners::beside,
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The password prompt was dismissed: nothing to tell.
    Dismissed,
    /// The password prompt was withdrawn, and the call it was for changed nothing.
    TimedOut,
    Text(String),
    /// As [`Failure::Text`], and the change that failed was certainly not made.
    Refused(String),
    /// The changes before the one that failed were made. `picture`: a new picture is one of them,
    /// `expired`: a new password at the next log on is.
    Partly {
        text: String,
        picture: bool,
        expired: bool,
    },
}

impl Failure {
    /// What to tell; None for a dismissed prompt.
    pub fn text(self) -> Option<String> {
        match self {
            Failure::Dismissed => None,
            Failure::TimedOut => Some(reprisekit::kit_tr!("polkit-timed-out")),
            Failure::Text(text) | Failure::Refused(text) | Failure::Partly { text, .. } => {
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
    ops.iter().any(|op| matches!(op, Op::SwitchOff { path, .. } if *path == u.path))
}

/// Why `ops` must not run on the accounts as `rows` has them.
pub fn refusal(ops: &[Op], rows: &[User]) -> Option<String> {
    let deleted =
        |u: &User| ops.iter().any(|op| matches!(op, Op::Delete { uid, .. } if *uid == u.uid));
    let demoted = |u: &User| {
        ops.iter().any(|op| matches!(op, Op::Admin { path, admin: false } if *path == u.path))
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

/// A Cancel withdrew the prompt of the changes under way, so its refusal is no news.
static CANCELLED: AtomicBool = AtomicBool::new(false);

fn withdraw() {
    CANCELLED.store(true, Ordering::Relaxed);
    std::thread::spawn(polkit::withdraw);
}

fn dismissed() -> bool {
    CANCELLED.load(Ordering::Relaxed) || polkit::dismissed()
}

pub fn apply(ops: &[Op]) -> Result<(), Failure> {
    CANCELLED.store(false, Ordering::Relaxed);
    removing_pictures(ops, |ops| {
        check_fresh(ops)?;
        zbus::block_on(async {
            let conn = connect(APPLY_TIMEOUT).await.map_err(|e| e.to_string())?;
            let mut made = 0;
            for some in runs(ops) {
                let done = match changed(&some[0]) {
                    Some(path) if some.len() > 1 => change(&conn, path, some).await,
                    _ => run(&conn, &some[0]).await.map_err(|why| (0, why)),
                };
                done.map_err(|(more, why)| told(ops, made + more, why))?;
                made += some.len();
            }
            Ok(())
        })
    })
}

/// `ops`, with those together that the helper makes in one run, after one password box.
fn runs(ops: &[Op]) -> impl Iterator<Item = &[Op]> {
    ops.chunk_by(|a, b| changed(a).is_some() && changed(a) == changed(b))
}

/// The account that a [`Change`] can make `op` to. A new password alone stays AccountsService's,
/// whose box lets a new name, type and picture through too.
fn changed(op: &Op) -> Option<&str> {
    match op {
        Op::Password { path, .. } | Op::Expire { path } | Op::RemoteLogOn { path, .. } => {
            Some(path)
        }
        _ => None,
    }
}

/// Why `ops[i]` failed, a dismissed prompt too, with what came of the changes beside it, a typed
/// password first, as the sheet drops it.
fn told(ops: &[Op], i: usize, why: Failure) -> Failure {
    let (made, unmade) = ops.split_at(i);
    if made.is_empty() {
        return match (unmade, why) {
            // The helper sets the password before the rest of a switch-on.
            ([Op::SwitchOn { password: Some(_), .. }, ..], Failure::Text(why)) => {
                Failure::Text(format!("{why}\n\n{}", tr!("account-switch-on-unsure")))
            }
            (_, why) => why,
        };
    }
    // Its text says that nothing was changed.
    let why = match why {
        Failure::TimedOut => Failure::Text(reprisekit::kit_tr!("polkit-gave-up")),
        why => why,
    };
    let expires = unmade.iter().any(|op| matches!(op, Op::Expire { .. }));
    let beside = if expires && made.iter().any(Op::sets_password) {
        let others = if unmade.len() == 1 { "made" } else { "some" };
        tr!("account-password-kept", others = others)
    } else {
        let left = match unmade {
            // The helper may fail after it set the password, and a call given up may still land.
            [failed, ..]
                if failed.sets_password()
                    && !matches!(why, Failure::Dismissed | Failure::Refused(_)) =>
            {
                "password-unsure"
            }
            _ if unmade.iter().any(Op::sets_password) => "password",
            _ if expires => "expire",
            [_] => "none",
            _ => "some",
        };
        tr!("account-partly-changed", left = left)
    };
    Failure::Partly {
        text: format!("{beside}{}", and_why(why)),
        picture: made.iter().any(|op| matches!(op, Op::Picture { .. })),
        expired: made.iter().any(|op| matches!(op, Op::Expire { .. })),
    }
}

/// AccountsService itself refuses none of what [`refusal`] does.
fn check_fresh(ops: &[Op]) -> Result<(), Failure> {
    let risky = ops.iter().any(|op| {
        matches!(op, Op::Delete { .. } | Op::Admin { admin: false, .. } | Op::SwitchOff { .. })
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

/// An expired administrator does not count, which [`read`] cannot tell and asking may take a
/// password for. The helper checks this itself for a delete and a switch-off.
fn one_stays(
    ops: &[Op],
    rows: &[User],
    expired: impl Fn(&User) -> Result<bool, Failure>,
) -> Result<(), Failure> {
    let lost = |u: &User| {
        ops.iter().any(|op| matches!(op, Op::Admin { path, admin: false } if *path == u.path))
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
        let (at, ..) = answer.map_err(|e| describe(METHOD, e, dismissed))?;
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
        Op::Expire { path } | Op::RemoteLogOn { path, .. } => {
            change(conn, path, std::slice::from_ref(op)).await.map_err(|(_, why)| why)
        }
        Op::OwnPassword { current, new } => {
            let (current, new) = (current.clone(), new.clone());
            // passwd waits on a terminal: a thread of its own keeps it off the bus's executor.
            std::thread::spawn(move || passwd::change_own(&current, &new))
                .join()
                .map_err(|_| tr!("account-passwd-stopped"))?
        }
        Op::SwitchOff { path, login } => {
            switch(login, Turn::Off, None)?;
            follow_switch(conn, path, false).await;
            Ok(())
        }
        Op::SwitchOn { path, login, password } => {
            match password {
                Some(password) => {
                    switch(login, Turn::NewPassword, Some(&passwd::crypt(password)?))?
                }
                None => switch(login, Turn::On, None)?,
            }
            follow_switch(conn, path, true).await;
            Ok(())
        }
        Op::Create { login, real_name, admin, password, expire: then_expire } => {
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
                Some(told) => {
                    Failure::Text(tr!("account-log-off-failed", why = reprisebus::told_text!(told)))
                }
            })
        }
        Op::Delete { uid, files } => delete(*uid, files.clone()),
    }
}

fn delete(uid: u32, files: Files) -> Result<(), Failure> {
    let entry = repriselogin::users::by_uid(uid)
        .and_then(|entry| entry.ok_or_else(|| std::io::ErrorKind::NotFound.into()))
        .map_err(|e| Failure::Text(tr!("account-name-unreadable", why = ioerr::why(&e))))?;
    let account = Delete { login: entry.name, files };
    // Before the password box; the helper asks again.
    let home = match account.home() {
        Ok(home) => home,
        Err(refused) => match refusal_text(&account, &entry.home, &refused) {
            Some(text) => return Err(Failure::Text(text)),
            None => Some(entry.home),
        },
    };
    pkexec_with(helper_command(&account.args()), None, APPLY_TIMEOUT)?.map_err(|(code, why)| {
        let ended = match code.and_then(Ended::of_code) {
            Some(ended) => ended,
            None if matches!(helper::remote::account(&account.login), Ok(None)) => Ended::HomeOpen,
            None => Ended::NotDeleted,
        };
        Failure::Text(not_all_deleted(&account, uid, home.as_deref(), ended, why))
    })
}

/// None when Keep Files goes on: the helper leaves the folder as it is, and as root it may see one
/// that this program cannot.
fn refusal_text(account: &Delete, home: &Path, refused: &Refused) -> Option<String> {
    let (login, home) = (account.login.as_str(), home.display().to_string());
    match (refused, &account.files) {
        (Refused::Shared(other), _) => {
            Some(tr!("account-home-shared", login = login, home = home, other = other))
        }
        (Refused::Odd(_) | Refused::Unsafe(_), Files::Give(to)) => {
            Some(tr!("account-home-not-its-own", login = login, to = to, home = home))
        }
        (Refused::Odd(_) | Refused::Unsafe(_), Files::Remove) => {
            Some(tr!("account-files-not-its-own", login = login, home = home))
        }
        (Refused::Odd(_) | Refused::Unsafe(_), Files::Keep) => None,
    }
}

/// `home`: None when there is no folder of the account's own, so that no text names somebody
/// else's. `why`: what the helper told, a line for each thing left.
fn not_all_deleted(
    account: &Delete,
    uid: u32,
    home: Option<&Path>,
    ended: Ended,
    why: String,
) -> String {
    let login = account.login.as_str();
    let (uid, why) = (uid.to_string(), and_why(Failure::Text(why)));
    let ended = match ended {
        Ended::HomeOpen if home.is_none() => Ended::OutsideLeft,
        ended => ended,
    };
    let home = home.unwrap_or(Path::new("")).display().to_string();
    match (ended, &account.files) {
        (Ended::PartlyGiven, Files::Give(to)) => {
            tr!("account-partly-given", login = login, uid = uid, home = home, to = to, why = why)
        }
        (Ended::HomeRoots, _) => tr!("account-home-roots", login = login, home = home, why = why),
        (Ended::OutsideLeft, _) => {
            let places = (SHARED.iter().map(|(p, _)| *p)).collect::<Vec<_>>().join(", ");
            tr!("account-outside-left", login = login, uid = uid, places = places, why = why)
        }
        (Ended::HomeOpen, _) => {
            tr!("account-home-open", login = login, uid = uid, home = home, why = why)
        }
        (Ended::NotDeleted | Ended::Done | Ended::PartlyGiven, _) => {
            tr!("account-not-deleted", login = login, why = why)
        }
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

/// Makes one of the [`runs`]. The error tells how many of `ops` were made.
async fn change(conn: &zbus::Connection, path: &str, ops: &[Op]) -> Result<(), (usize, Failure)> {
    let nothing = |why| (0, why);
    let login = user_name(conn, path).await.map_err(nothing)?;
    let hash = match &ops[0] {
        Op::Password { password, .. } => Some(passwd::crypt(password)),
        _ => None,
    };
    let hash = hash.transpose().map_err(|why| nothing(why.into()))?;
    let command = helper_command(&change_of(&login, ops).args());
    let ran = pkexec_with(command, hash.as_deref(), APPLY_TIMEOUT).map_err(nothing)?;
    ran.map_err(|(code, why)| {
        let made = helper::change::made(code);
        (made, not_changed(&ops[made], &login, why))
    })
}

fn change_of(login: &str, ops: &[Op]) -> Change {
    Change {
        login: login.into(),
        password: ops.iter().any(Op::sets_password),
        expire: ops.iter().any(|op| matches!(op, Op::Expire { .. })),
        remote: ops.iter().find_map(|op| match op {
            Op::RemoteLogOn { on, .. } => Some(*on),
            _ => None,
        }),
    }
}

fn not_changed(op: &Op, login: &str, why: String) -> Failure {
    let why = and_why(Failure::Text(why));
    Failure::Text(match op {
        Op::Expire { .. } => tr!("account-expire-failed", login = login, why = why),
        Op::RemoteLogOn { .. } => tr!("account-remote-failed", login = login, why = why),
        _ => tr!("account-password-failed", login = login, why = why),
    })
}

fn switch(login: &str, to: Turn, hash: Option<&str>) -> Result<(), Failure> {
    let change = helper::switch::Switch { login: login.into(), to };
    pkexec_with(helper_command(&change.args()), hash, APPLY_TIMEOUT)?
        .map_err(|(code, why)| not_switched(login, to, code, why))
}

fn not_switched(login: &str, to: Turn, code: Option<i32>, why: String) -> Failure {
    if code == Some(i32::from(helper::switch::Failed::NoPassword.code())) {
        return Failure::Text(tr!("account-switch-no-password", login = login));
    }
    let on = if to == Turn::Off { "no" } else { "yes" };
    let why = and_why(Failure::Text(why));
    Failure::Text(tr!("account-switch-failed", login = login, on = on, why = why))
}

/// Waits until AccountsService has read the change, so the next list is not the old one.
async fn follow_switch(conn: &zbus::Connection, path: &str, on: bool) {
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        match reprisebus::property::<bool>(conn, DEST, path, USER_IFACE, "Locked").await {
            Ok(locked) if locked == on => std::thread::sleep(Duration::from_millis(100)),
            _ => return,
        }
    }
}

fn helper_command(args: &[OsString]) -> Command {
    let helper = reprisefs::pkexec::command(Path::new(helper::PATH));
    let mut c = helper.expect("the helper's path is absolute");
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    c
}

/// The outer error is pkexec's own (dismissed, not allowed, given up); the inner one the exit code
/// and stderr of the program it ran, which failed.
type Ran = Result<Result<(), (Option<i32>, String)>, Failure>;

/// Runs the pkexec command `c`, with `stdin` as a line of the program's standard input.
fn pkexec_with(mut c: Command, stdin: Option<&str>, limit: Duration) -> Ran {
    let what = std::iter::once(c.get_program())
        .chain(c.get_args())
        .map(|a| a.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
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
        .map_err(|e| format!("{}: {}", reprisefs::pkexec::PATH, ioerr::why(&e)))?;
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
            Err(Failure::Refused(reprisekit::kit_tr!("polkit-not-allowed")))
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
    Ok(Some(Output { status, stdout: joined(stdout), stderr: joined(stderr) }))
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
    let name: String = reprisebus::property(conn, DEST, path, USER_IFACE, "UserName")
        .await
        .map_err(|e| describe("UserName", e, dismissed))?;
    match name.is_empty() {
        false => Ok(name),
        true => Err(Failure::Text(format!("{path} has no user name"))),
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
    ask(conn, path, USER_IFACE, method, body, APPLY_TIMEOUT)
        .await
        .map_err(|e| describe(method, e, dismissed))
}

/// Sets the flag that lets the daemon's polkit check ask for a password; without it, a change that
/// needs one is refused outright.
async fn ask<B, R>(
    conn: &zbus::Connection,
    path: &str,
    iface: &'static str,
    method: &str,
    body: &B,
    limit: Duration,
) -> zbus::Result<R>
where
    B: serde::Serialize + zbus::DynamicType,
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    let proxy: zbus::Proxy<'_> = zbus::Proxy::new(conn, DEST, path.to_string(), iface).await?;
    reprisebus::polkit::call(&proxy, method, body, limit).await
}

/// A dismissed prompt and a refused password both come as `PermissionDenied`.
fn describe(method: &str, e: zbus::Error, dismissed: impl FnOnce() -> bool) -> Failure {
    log::error!("{method}: {e}");
    match polkit::told(&e, |n| n.ends_with("PermissionDenied"), dismissed) {
        None => Failure::Dismissed,
        Some(polkit::Told::TimedOut) => Failure::TimedOut,
        Some(told @ polkit::Told::NotAllowed) => Failure::Refused(reprisebus::told_text!(told)),
        Some(told) => Failure::Text(reprisebus::told_text!(told)),
    }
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
        // Over the link itself, as `~/.face` may lead to a photo.
        let done = reprisefs::ops::write_beside(&dest, None, |new| {
            std::io::copy(&mut std::fs::File::open(file)?, new).map(drop)
        });
        if let Err(e) = done {
            log::warn!("~/{name}: {e}");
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
        let added = |member| zbus::Message::signal(PATH, IFACE, member).build(&(&user,)).unwrap();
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
        assert_eq!(told_by(&changed("PasswordMode")), Some(Told::Mode(user.to_string())));
        assert_eq!(told_by(&changed("RealName")), None);
    }

    #[test]
    fn an_applied_picture_is_deleted_once_the_call_returns() {
        let file = std::env::temp_dir()
            .join(format!("reprise-accounts-applied-{}.png", std::process::id()));
        std::fs::write(&file, "png").expect("write");
        let ops = [Op::Picture {
            path: "/org/freedesktop/Accounts/User1000".into(),
            file: file.clone(),
            you: false,
        }];
        let done = removing_pictures(&ops, |_| {
            assert!(file.exists());
            Err(Failure::Dismissed)
        });
        assert_eq!(done, Err(Failure::Dismissed));
        assert!(!file.exists());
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
            User { online: true, ..u(1003, false, false) },
        ];
        let demote = |uid: u32| Op::Admin { path: format!("/u/{uid}"), admin: false };
        let delete = |uid| Op::Delete { uid, files: Files::Remove };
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
                true => Op::SwitchOn { path, login, password: None },
            }]
        };
        let rows =
            [row(1, true, false, true), row(2, true, true, false), row(3, false, false, false)];
        assert_eq!(refusal(&switch(3, false), &rows), None);
        assert_eq!(refusal(&switch(1, true), &rows), None);
        assert!(
            refusal(&switch(1, false), &rows).unwrap().contains("is logged on"),
            "its lock screen could not be opened"
        );
        let rows = [row(1, true, false, false), row(2, true, true, false)];
        assert_eq!(refusal(&switch(1, false), &rows), Some(only_admin()));
        let demote = Op::Admin { path: "/u1".into(), admin: false };
        assert_eq!(refusal(&[demote], &rows), Some(only_admin()), "the other one is switched off");
    }

    #[test]
    fn an_expired_administrator_is_none_who_can_log_on_when_another_is_deleted_or_demoted() {
        let row = |uid, admin| User { uid, path: format!("/u{uid}"), admin, ..Default::default() };
        let rows = [row(1, true), row(2, true), row(3, true), row(4, false)];
        let demote = |uid| Op::Admin { path: format!("/u{uid}"), admin: false };
        let delete = |uid| Op::Delete { uid, files: Files::Keep };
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
        assert_eq!(left(&[demote(1)], &[2]), (Ok(()), vec![2, 3]));
        assert_eq!(left(&[demote(2)], &[]), (Ok(()), vec![1]), "one is enough");
        assert_eq!(left(&[demote(4)], &[1, 2, 3]), (Ok(()), vec![]));
        assert_eq!(left(&[delete(1)], &[2, 3]), (Ok(()), vec![]), "no second password box");
        let refused = one_stays(&[demote(1)], &rows, |_| Err(Failure::Dismissed));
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
        assert_eq!(told(Turn::Off, 1), "The account mia could not be switched off.\n\ndenied");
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
        assert_eq!(open("4"), (false, true), "the user manager of a lingering user");
        assert_eq!(open("c7"), (false, true), "a cron job");
        assert_eq!(open(""), (false, false));
        assert_eq!(sessions_open("", sessions), (false, false), "no record");
    }

    #[test]
    fn a_password_an_expiry_and_a_remote_log_on_of_one_ok_take_one_password_box() {
        let path = || "/u/1001".to_string();
        let name = Op::RealName { path: path(), name: "Mia Bo".into() };
        let set = Op::Password { path: path(), password: "temp-pw1".to_string().into() };
        let expire = Op::Expire { path: path() };
        let remote = |on| Op::RemoteLogOn { path: path(), on };
        let off = Op::SwitchOff { path: path(), login: "mia".into() };
        let all = [&name, &set, &expire, &remote(true), &off].map(Op::clone);
        let sizes = |ops: &[Op]| runs(ops).map(<[Op]>::len).collect::<Vec<_>>();
        assert_eq!(sizes(&all), [1, 3, 1]);
        assert_eq!(sizes(&all[..2]), [1, 1]);
        for (ops, words) in [
            (&all[1..4], ["new-password", "expire", "remote-on"]),
            (&all[1..3], ["new-password", "expire", "keep"]),
            (&all[2..3], ["keep", "expire", "keep"]),
            (&[remote(false)], ["keep", "keep", "remote-off"]),
        ] {
            let c = helper_command(&change_of("mia", ops).args());
            assert_eq!(c.get_program(), reprisefs::pkexec::PATH);
            let args: Vec<_> = c.get_args().collect();
            assert_eq!(args, [&[helper::PATH, "--change", "mia"], &words[..]].concat());
        }
    }

    #[test]
    fn whether_an_account_may_log_on_remotely_is_unknown_when_a_read_fails() {
        let failed = || std::io::Error::from_raw_os_error(libc::EIO);
        let mia = |gid| move |name: &str| Ok(Some(Account { name: name.into(), uid: 1001, gid }));
        let group = |members: &[&str]| {
            Some(Group { gid: 970, members: members.iter().map(|m| m.to_string()).collect() })
        };
        type Read<'a> = Result<&'a Option<Group>, std::io::Error>;
        let (with, without) = (group(&["leo", "mia"]), group(&["leo"]));
        assert_eq!(in_group(Read::Ok(&with), "mia", mia(1001)), Some(true));
        assert_eq!(in_group(Read::Ok(&without), "mia", mia(1001)), Some(false));
        assert_eq!(in_group(Read::Ok(&without), "mia", mia(970)), Some(true));
        assert_eq!(in_group(Read::Ok(&None), "mia", mia(1001)), Some(false), "no group");
        assert_eq!(in_group(Read::Err(failed()), "mia", mia(1001)), None);
        assert_eq!(in_group(Read::Ok(&with), "mia", |_| Err(failed())), None);
        assert_eq!(in_group(Read::Ok(&with), "mia", |_| Ok(None)), None, "no entry");
    }

    #[test]
    fn what_pkexec_and_the_helper_end_with_is_told_in_words() {
        let not_allowed = || Err(Failure::Refused(reprisekit::kit_tr!("polkit-not-allowed")));
        for (script, ended) in [
            ("echo 'uid 5 is outside' >&2; exit 2", Ok(Err((Some(2), "uid 5 is outside".into())))),
            ("echo dismissed >&2; exit 126", Err(Failure::Dismissed)),
            ("exit 127", not_allowed()),
            ("echo 'Error: Not authorized' >&2; exit 127", not_allowed()),
            (
                "echo 'Cannot run program' >&2; exit 127",
                Ok(Err((Some(127), "Cannot run program".into()))),
            ),
        ] {
            let mut c = Command::new("/bin/sh");
            c.args(["-c", script]).stdout(Stdio::null()).stderr(Stdio::piped());
            let limit = Duration::from_secs(60);
            assert_eq!(pkexec_with(c, None, limit), ended, "{script}");
        }
    }

    #[test]
    fn only_keep_files_goes_on_with_a_home_that_cannot_be_touched() {
        let (odd, unsafe_) = (Refused::Odd("a link".into()), Refused::Unsafe("/srv/sam".into()));
        let shared = Refused::Shared("mia".into());
        for (files, goes_on) in
            [(Files::Keep, true), (Files::Remove, false), (Files::Give("mia".into()), false)]
        {
            let sam = Delete { login: "sam".into(), files };
            let text = |refused| refusal_text(&sam, Path::new("/home/sam"), refused);
            assert_eq!(text(&odd).is_none(), goes_on);
            assert_eq!(text(&unsafe_).is_none(), goes_on);
            assert!(text(&shared).unwrap().contains("the account mia uses the files in /home/sam"));
        }
    }

    #[test]
    fn a_delete_cut_short_says_whose_the_files_are() {
        let told = |files: Files, home, ended| {
            let sam = Delete { login: "sam".into(), files };
            let text = not_all_deleted(&sam, 1001, home, ended, "busy".into());
            let (first, why) = text.split_once("\n\n").unwrap();
            assert_eq!(why, "busy");
            first.to_string()
        };
        let home = Some(Path::new("/home/sam"));
        let left = told(Files::Keep, None, Ended::HomeOpen);
        assert_eq!(left, told(Files::Keep, home, Ended::OutsideLeft), "no folder of its own");
        let give = || Files::Give("mia".into());
        for (files, ended, says) in [
            (Files::Keep, Ended::NotDeleted, "sam was not deleted, and its files are as they were"),
            (
                Files::Keep,
                Ended::HomeOpen,
                "files in /home/sam still belong to its old user ID 1001,",
            ),
            (Files::Remove, Ended::HomeRoots, "is in /home/sam, which belongs to root now"),
            (give(), Ended::HomeRoots, "is in /home/sam, which belongs to root now"),
            (give(), Ended::PartlyGiven, "/home/sam is mia's now, but not all of the files in it"),
            (Files::Remove, Ended::OutsideLeft, "left in /tmp, /var/tmp, /dev/shm, "),
        ] {
            let first = told(files, home, ended);
            assert!(first.contains(says), "{first}");
            let gone = first.starts_with("The account sam was deleted");
            assert_eq!(gone, ended != Ended::NotDeleted, "{first}");
        }
    }

    #[test]
    fn a_failure_after_other_changes_says_what_came_of_them() {
        let path = || "/u/1001".to_string();
        let pw = || Zeroizing::new("temp-pw1".to_string());
        let on = |password| Op::SwitchOn { path: path(), login: "mia".into(), password };
        let set = Op::Password { path: path(), password: pw() };
        let own = Op::OwnPassword { current: pw(), new: pw() };
        let expire = Op::Expire { path: path() };
        let admin = Op::Admin { path: path(), admin: true };
        let picture = Op::Picture { path: path(), file: "/run/face.png".into(), you: false };
        let remote = Op::RemoteLogOn { path: path(), on: true };
        let off = Op::SwitchOff { path: path(), login: "mia".into() };
        let name = Op::RealName { path: path(), name: "Mia Bo".into() };
        const REST: &str = "The other changes to the account were made.";
        const SOME: &str = "Some of the changes to the account were made, but not all of them.";
        const NO_PASSWORD: &str =
            "Some of the changes to the account were made. The password was not changed.";
        const UNSURE: &str =
            "Some of the changes to the account were made. The password may not have been changed.";
        const NOT_ASKED: &str = "Some of the changes to the account were made. The account was not \
                                 set to ask for a new password at the next log on.";
        const KEPT: &str = "The new password was set, but the account will not be asked for a new \
                            one at the next log on.";
        const KEPT_SOME: &str = "The new password was set, but the account will not be asked for a \
                                 new one at the next log on. Some of the other changes to the \
                                 account were not made.";
        let with_pw = on(Some(pw()));
        // What is told of a dismissed prompt, and of a failure with a reason.
        for (ops, failed, dismissed, refused, (picture, expired)) in [
            (vec![&set, &expire], 1, KEPT, KEPT, (false, false)),
            (vec![&with_pw, &expire], 1, KEPT, KEPT, (false, false)),
            (vec![&set, &expire, &remote], 1, KEPT_SOME, KEPT_SOME, (false, false)),
            (vec![&with_pw, &picture, &expire], 1, KEPT_SOME, KEPT_SOME, (false, false)),
            (vec![&on(None), &expire], 1, NOT_ASKED, NOT_ASKED, (false, false)),
            (vec![&name, &admin, &expire], 1, NOT_ASKED, NOT_ASKED, (false, false)),
            (vec![&admin, &remote], 1, REST, REST, (false, false)),
            (vec![&expire, &remote], 1, REST, REST, (false, true)),
            (vec![&set, &remote, &off], 1, SOME, SOME, (false, false)),
            (vec![&picture, &set, &remote], 2, REST, REST, (true, false)),
            (vec![&admin, &picture, &own], 1, NO_PASSWORD, NO_PASSWORD, (false, false)),
            (vec![&name, &with_pw, &expire], 1, NO_PASSWORD, UNSURE, (false, false)),
            (vec![&name, &set, &expire], 1, NO_PASSWORD, UNSURE, (false, false)),
            (vec![&name, &own], 1, NO_PASSWORD, UNSURE, (false, false)),
        ] {
            let ops: Vec<Op> = ops.into_iter().cloned().collect();
            let partly = |text: String| Failure::Partly { text, picture, expired };
            let what = format!("step {failed} of {}", ops.len());
            let said = told(&ops, failed, Failure::Dismissed);
            assert_eq!(said, partly(dismissed.into()), "{what}");
            let said = told(&ops, failed, Failure::Text("denied".into()));
            assert_eq!(said, partly(format!("{refused}\n\ndenied")), "{what}");
            let said = told(&ops, failed, Failure::Refused("wrong".into()));
            assert_eq!(said, partly(format!("{dismissed}\n\nwrong")), "{what}");
            let late = told(&ops, failed, Failure::TimedOut);
            let unsure = reprisekit::kit_tr!("polkit-gave-up");
            assert_eq!(late, partly(format!("{refused}\n\n{unsure}")), "{what}");
            let first = told(&ops, 0, Failure::Dismissed);
            assert_eq!(first, Failure::Dismissed, "nothing changed");
        }
        for (op, unsure) in [(with_pw, true), (on(None), false), (name, false)] {
            let first = told(&[op, expire.clone()], 0, Failure::Text("denied".into()));
            let text = first.text().unwrap_or_default();
            assert!(text.starts_with("denied"), "{text}");
            assert_eq!(text.contains("may already have been changed"), unsure, "{text}");
        }
    }

    #[test]
    fn a_dismissed_prompt_is_silent_and_a_refusal_is_told() {
        let reply = |name, text| reprisebus::error::reply(name, text);
        let denied = || reply("org.freedesktop.Accounts.Error.PermissionDenied", "Not authorized");
        assert_eq!(describe("SetRealName", denied(), || true), Failure::Dismissed);
        let not_allowed = Failure::Refused(reprisekit::kit_tr!("polkit-not-allowed"));
        assert_eq!(describe("SetRealName", denied(), || false), not_allowed);
        CANCELLED.store(true, Ordering::Relaxed);
        assert_eq!(describe("SetRealName", denied(), dismissed), Failure::Dismissed, "withdrawn");
        let failed = reply("org.freedesktop.Accounts.Error.Failed", "running 'useradd' failed");
        let other = describe("CreateUser", failed, || {
            panic!("only a PermissionDenied asks whether the prompt was dismissed")
        });
        assert_eq!(other, Failure::Text("running 'useradd' failed".into()));
    }

    #[test]
    fn a_command_past_its_limit_is_killed() {
        let sleeping = Command::new("sleep").arg("300").spawn().unwrap();
        let start = Instant::now();
        assert!(finished(sleeping, Duration::from_millis(100)).unwrap().is_none());
        assert!(start.elapsed() < Duration::from_secs(60));
        let quick = Command::new("true").spawn().unwrap();
        let out = finished(quick, Duration::from_secs(60)).unwrap();
        assert!(out.is_some_and(|o| o.status.success()));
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
        put("IconFile", Variant::from("/var/lib/AccountsService/icons/x"));
        put("HomeDirectory", Variant::from("/home/x"));
        put("PasswordMode", Variant::from(2i32));
        m
    }

    #[test]
    fn your_account_to_change_at_login_without_a_password_has_none() {
        assert_eq!(yours(PasswordMode::AtLogin, || true), PasswordMode::Empty);
        assert_eq!(yours(PasswordMode::AtLogin, || false), PasswordMode::AtLogin);
        for mode in [PasswordMode::Regular, PasswordMode::Empty] {
            assert_eq!(yours(mode, || panic!("{mode:?} is not asked again")), mode);
        }
    }

    #[test]
    fn properties_become_a_user_and_system_accounts_drop_out() {
        let u = user_of("/u/1000", &props(1000, "jo", "Jo Doe", 1, false), 1000).unwrap();
        assert_eq!(
            (u.uid, u.login.as_str(), u.real_name.as_str(), u.admin, u.you),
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
        let mut v = vec![u("zed", "", false), u("me", "Zoe", true), u("al", "Bea", false)];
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
        assert!(!d.join(".face").exists());
        std::fs::write(d.join(".face"), b"old").unwrap();
        std::fs::remove_file(d.join(".face.icon")).unwrap();
        update_faces_in(&d, &pic);
        assert_eq!(std::fs::read(d.join(".face")).unwrap(), b"new");
        assert!(!d.join(".face.icon").exists());
        std::fs::remove_file(d.join(".face")).unwrap();
        std::fs::write(d.join("beach.jpg"), b"photo").unwrap();
        std::os::unix::fs::symlink("beach.jpg", d.join(".face")).unwrap();
        update_faces_in(&d, &pic);
        assert_eq!(std::fs::read(d.join(".face")).unwrap(), b"new");
        assert_eq!(std::fs::read(d.join("beach.jpg")).unwrap(), b"photo");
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
        assert!(std::fs::symlink_metadata(&icon).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read(&icon).unwrap(), b"new");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
