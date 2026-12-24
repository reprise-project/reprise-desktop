//! reprise-accounts-helper: hands what a deleted account left where the next account given its
//! uid could open it to root. User Accounts starts it through pkexec after a delete; `main.rs`
//! states what it takes and refuses, docs/security.md the rules.
//!
//! Each entry under a shared folder is opened by name relative to its folder's descriptor
//! without following a link, its owner read from that descriptor, and the owner and mode changed
//! through the same descriptor: a name swapped for another file between the look and the change
//! still changes only the file that was looked at. A mount point is never crossed.
//!
//! A handed file gets no group or other write, and a handed regular file no set-id bit; a mail
//! spool file gets mode 0600. A link, FIFO or socket of the account is removed instead: owned by
//! root in a sticky folder it would lose the kernel's protected_symlinks and protected_fifos
//! checks. A crontab or an at job of the account is removed too: cronie runs a crontab owned by
//! root as the next account given its login name. The fingerprints stored under that name go when
//! an account is deleted, and again before one is made: they would log its first owner on.
//!
//! [`Give`] hands the kept home to another person's account instead, the rest as above. In the
//! home a link, FIFO or socket is handed over like a file.
//!
//! Its other tasks: [`add`] makes an account, [`remote`] lets one log on from another computer or
//! not, [`switch`] switches one off and on, [`expire`] asks one for a new password. [`numbers`]
//! keeps the highest account number given out, which every run looks at.

use std::ffi::{CStr, OsStr, OsString};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

pub mod add;
mod command;
pub mod expire;
pub mod numbers;
pub mod remote;
pub mod switch;

pub use command::run;

/// Every polkit action names this path, and each its task's switch.
pub const PATH: &str = "/usr/lib/reprise/reprise-accounts-helper";

pub const HAND_OVER: &str = "--hand-over";

pub const GIVE: &str = "--give-files";

/// The exit code when the home was given over whole and only something outside it was left.
pub const HOME_WHOLE: u8 = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Task {
    HandOver(Order),
    RemoteLogOn(remote::LogOn),
    Add(add::Add),
    Give(Give),
    Switch(switch::Switch),
    Expire(expire::Expire),
}

impl Task {
    pub fn parse(args: &[OsString]) -> Result<Task, String> {
        let (switch, rest) = args.split_first().ok_or_else(usage)?;
        match switch.to_str() {
            Some(HAND_OVER) => Order::parse(rest).map(Task::HandOver),
            Some(remote::SWITCH) => remote::LogOn::parse(rest).map(Task::RemoteLogOn),
            Some(add::SWITCH) => add::Add::parse(rest).map(Task::Add),
            Some(GIVE) => Give::parse(rest).map(Task::Give),
            Some(switch::SWITCH) => switch::Switch::parse(rest).map(Task::Switch),
            Some(expire::SWITCH) => expire::Expire::parse(rest).map(Task::Expire),
            _ => Err(usage()),
        }
    }
}

fn usage() -> String {
    format!(
        "usage: reprise-accounts-helper {HAND_OVER} UID GID|- HOME|- LOGIN|-, {GIVE} UID GID|- HOME \
         LOGIN|- RECEIVER, {} LOGIN on|off, {} LOGIN on|off|new-password, {} LOGIN, or {} LOGIN \
         standard|admin keep|expire NAME",
        remote::SWITCH,
        switch::SWITCH,
        expire::SWITCH,
        add::SWITCH
    )
}

/// What a walk does with the account's entries in a shared folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// Hands them to root.
    Hand,
    /// Hands them to root, a regular file with mode 0600.
    Mail,
    /// Removes the account's regular files and hands its folders to root.
    Remove,
    /// Hands them to another person's account, links, FIFOs and sockets too.
    Give,
}

/// Folders a person leaves files in without owning the folder.
pub const SHARED: &[(&str, Rule)] = &[
    ("/tmp", Rule::Hand),
    ("/var/tmp", Rule::Hand),
    ("/dev/shm", Rule::Hand),
    ("/var/spool/mail", Rule::Mail),
    ("/var/mail", Rule::Mail),
    ("/var/spool/cron", Rule::Remove),
    ("/var/spool/atd", Rule::Remove),
    ("/var/spool/at", Rule::Remove),
];

/// The ids of people's accounts and their own groups; nothing of any other id is handed over.
pub const IDS: std::ops::RangeInclusive<u32> = 1000..=59999;

pub const FOLDER_LIMIT: Duration = Duration::from_secs(120);

pub const HOME_LIMIT: Duration = Duration::from_secs(3000);

const MAX_DEPTH: usize = 256;

/// How long a look at passwd and group stays good for before the next owner change.
const RECHECK: Duration = Duration::from_secs(1);

/// What a deleted account left: files of `uid` and `gid`, the kept `home`, crontabs named `login`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub uid: u32,
    pub gid: Option<u32>,
    pub home: Option<PathBuf>,
    /// A name [`plain_login`] takes.
    pub login: Option<String>,
}

impl Order {
    pub fn args(&self) -> [OsString; 5] {
        let id = |i: Option<u32>| i.map_or_else(|| "-".into(), |i| i.to_string().into());
        [
            HAND_OVER.into(),
            self.uid.to_string().into(),
            id(self.gid),
            self.home
                .as_ref()
                .map_or_else(|| "-".into(), |h| h.as_os_str().to_owned()),
            self.login.as_deref().unwrap_or("-").into(),
        ]
    }

    fn parse(args: &[OsString]) -> Result<Order, String> {
        let [uid, gid, home, login] = args else {
            return Err(usage());
        };
        let id = |a: &OsStr, what: &str| {
            let n = a
                .to_str()
                .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|s| s.parse::<u32>().ok())
                .ok_or_else(|| format!("{what} {a:?} is not a number"))?;
            if IDS.contains(&n) {
                Ok(n)
            } else {
                Err(format!(
                    "{what} {n} is outside {}-{}",
                    IDS.start(),
                    IDS.end()
                ))
            }
        };
        let uid = id(uid, "uid")?;
        let gid = match gid.as_bytes() {
            b"-" => None,
            _ => Some(id(gid, "gid")?),
        };
        let home = match home.as_bytes() {
            b"-" => None,
            _ => Some(
                plain_path(Path::new(home))
                    .ok_or_else(|| format!("home {home:?} is not a plain absolute path"))?,
            ),
        };
        let login = match login.to_str() {
            Some("-") => None,
            Some(l) if plain_login(l) => Some(l.to_string()),
            _ => return Err(format!("login {login:?} is not a plain user name")),
        };
        Ok(Order {
            uid,
            gid,
            home,
            login,
        })
    }
}

/// Only the home goes to the account `to`; the files in the shared folders still go to root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Give {
    /// Its home is there.
    pub order: Order,
    pub to: String,
}

impl Give {
    pub fn args(&self) -> Vec<OsString> {
        let mut args = self.order.args().to_vec();
        args[0] = GIVE.into();
        args.push(self.to.as_str().into());
        args
    }

    fn parse(args: &[OsString]) -> Result<Give, String> {
        let [order @ .., to] = args else {
            return Err(usage());
        };
        let order = Order::parse(order)?;
        if order.home.is_none() {
            return Err("there is no home to give".into());
        }
        match to.to_str() {
            Some(to) if plain_login(to) => Ok(Give {
                order,
                to: to.into(),
            }),
            _ => Err(format!("login {to:?} is not a plain user name")),
        }
    }
}

/// A POSIX user name, which a crontab may be named after.
pub fn plain_login(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && !name.starts_with('-')
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn name_free(name: &str) -> io::Result<bool> {
    Ok(remote::account(name)?.is_none())
}

/// Whoever owns them: cronie runs one root wrote with `crontab -u` as the next account given the
/// name. Returns a line for each that could not be removed.
pub fn remove_crontabs(spool: &Path, login: &str) -> Vec<String> {
    let mut left = Vec::new();
    let Ok(name) = c_name(OsStr::new(login)) else {
        return left;
    };
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let Ok(top) = c_name(spool.as_os_str()).and_then(|p| open_at(libc::AT_FDCWD, &p, flags)) else {
        return left;
    };
    let sub = open_at(top.as_raw_fd(), c"crontabs", flags).ok();
    for (dir, path) in [
        (Some(top), spool.to_path_buf()),
        (sub, spool.join("crontabs")),
    ] {
        let Some(dir) = dir else { continue };
        // SAFETY: `name` is NUL-terminated and `dir` open.
        match cvt(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) }) {
            Ok(_) => {}
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => {}
            Err(e) => left.push(format!("{:?}: {}", path.join(login), why(&e))),
        }
    }
    left
}

/// Where fprintd keeps the fingerprints, in a folder per user name.
pub const PRINTS: &str = "/var/lib/fprint";

/// Removes the fingerprints stored for `login` in `prints`: fprintd knows an account by its name
/// alone, so the next account given the name would open to them. Anything but a folder at that
/// name is an error, as fprintd would follow a link there.
pub fn remove_prints(prints: &Path, login: &str) -> Result<(), String> {
    let told = |e: io::Error| format!("{:?}: {}", prints.join(login), why(&e));
    let open = |dir, name: &CStr| match open_at(dir, name, FOLDER) {
        Ok(fd) => Ok(Some(fd)),
        Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Ok(None),
        Err(e) => Err(told(e)),
    };
    let name = c_name(OsStr::new(login)).map_err(told)?;
    let path = c_name(prints.as_os_str()).map_err(told)?;
    let Some(top) = open(libc::AT_FDCWD, &path)? else {
        return Ok(());
    };
    let Some(own) = open(top.as_raw_fd(), &name)? else {
        return Ok(());
    };
    let dev = statx(&top, 0, 0).map_err(told)?.dev;
    empty(&own, dev, 0)
        .and_then(|()| unlink_at(&top, &name, libc::AT_REMOVEDIR))
        .map_err(told)
}

const FOLDER: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;

/// Removes what the open folder `dir` holds, up to the first entry that stays.
fn empty(dir: &OwnedFd, dev: (u32, u32), depth: usize) -> io::Result<()> {
    if mounted(dir, dev)? {
        return Err(io::Error::other("another file system is mounted there"));
    }
    if depth >= MAX_DEPTH {
        return Err(io::Error::other(format!(
            "more than {MAX_DEPTH} folders deep"
        )));
    }
    let mut entries = Entries::new(dir)?;
    while let Some(name) = entries.next()? {
        match unlink_at(dir, &name, 0) {
            Err(e) if e.raw_os_error() == Some(libc::EISDIR) => {
                empty(&open_at(dir.as_raw_fd(), &name, FOLDER)?, dev, depth + 1)?;
                unlink_at(dir, &name, libc::AT_REMOVEDIR)?;
            }
            done => done?,
        }
    }
    Ok(())
}

fn unlink_at(dir: &OwnedFd, name: &CStr, flags: libc::c_int) -> io::Result<()> {
    // SAFETY: `name` is NUL-terminated and `dir` open.
    cvt(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), flags) }).map(drop)
}

/// `p` when it is absolute and spelled with no `.`, `..`, doubled or trailing `/`, and is not `/`.
fn plain_path(p: &Path) -> Option<PathBuf> {
    let mut rebuilt = Vec::new();
    for c in p.components() {
        match c {
            Component::RootDir if rebuilt.is_empty() => {}
            Component::Normal(n) => {
                rebuilt.push(b'/');
                rebuilt.extend_from_slice(n.as_bytes());
            }
            _ => return None,
        }
    }
    (p.is_absolute() && !rebuilt.is_empty() && rebuilt == p.as_os_str().as_bytes())
        .then(|| p.to_path_buf())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Db {
    Passwd,
    Group,
}

pub fn free(db: Db, id: u32) -> io::Result<bool> {
    let mut buf = vec![0u8; 1024];
    loop {
        let mut result: *mut libc::c_void = std::ptr::null_mut();
        let rc = match db {
            Db::Passwd => {
                // SAFETY: `libc::passwd` is a plain C struct; all zeroes is a valid value.
                let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
                // SAFETY: getpwuid_r writes only through the pointers passed, which point at
                // live locals and `buf`, `buf.len()` bytes long.
                unsafe {
                    libc::getpwuid_r(
                        id,
                        &mut pwd,
                        buf.as_mut_ptr().cast(),
                        buf.len(),
                        (&raw mut result).cast(),
                    )
                }
            }
            Db::Group => {
                // SAFETY: `libc::group` is a plain C struct; all zeroes is a valid value.
                let mut grp: libc::group = unsafe { std::mem::zeroed() };
                // SAFETY: as for getpwuid_r above.
                unsafe {
                    libc::getgrgid_r(
                        id,
                        &mut grp,
                        buf.as_mut_ptr().cast(),
                        buf.len(),
                        (&raw mut result).cast(),
                    )
                }
            }
        };
        if rc == libc::ERANGE && buf.len() < 1 << 20 {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc));
        }
        return Ok(result.is_null());
    }
}

/// Why a walk stopped before its end: passwd or group gave an id out, or could not be read.
#[derive(Debug, PartialEq, Eq)]
pub struct Taken(pub String);

pub fn still_free(uid: u32, gid: Option<u32>) -> Result<(), Taken> {
    let check = |db, id, what| match free(db, id) {
        Ok(true) => Ok(()),
        Ok(false) => Err(Taken(format!("{what} {id} is in use"))),
        Err(e) => Err(Taken(format!("{what} {id}: {}", why(&e)))),
    };
    check(Db::Passwd, uid, "uid")?;
    gid.map_or(Ok(()), |g| check(Db::Group, g, "gid"))
}

/// The uid and gid of the account `to`, which must be another person's.
pub fn receiver(to: &str, uid: u32) -> Result<(u32, u32), String> {
    match remote::account(to) {
        Ok(Some(a)) if a.name == to && a.uid != uid && remote::takes(a.uid, to) => {
            Ok((a.uid, a.gid))
        }
        Ok(_) => Err(format!("{to} is not another person's account")),
        Err(e) => Err(format!("login {to}: {}", why(&e))),
    }
}

/// `e` without its ` (os error N)` tail.
fn why(e: &io::Error) -> String {
    let s = e.to_string();
    match s.rfind(" (os error ") {
        Some(i) => s[..i].to_string(),
        None => s,
    }
}

fn cvt(rc: libc::c_int) -> io::Result<libc::c_int> {
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(rc)
    }
}

fn open_at(dir: RawFd, name: &CStr, flags: libc::c_int) -> io::Result<OwnedFd> {
    // SAFETY: `name` is NUL-terminated; a non-negative return is a new descriptor we own.
    let fd = cvt(unsafe { libc::openat(dir, name.as_ptr(), flags | libc::O_CLOEXEC) })?;
    // SAFETY: `fd` was just opened and nothing else holds it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn c_name(n: &OsStr) -> io::Result<std::ffi::CString> {
    std::ffi::CString::new(n.as_bytes()).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
}

struct Stat {
    uid: u32,
    gid: u32,
    mode: u32,
    dev: (u32, u32),
    mount_root: bool,
}

fn stat(fd: &OwnedFd, mask: u32) -> io::Result<Stat> {
    statx(fd, mask, 0)
}

/// Whether `fd` is a mount point or on another device than `dev`. Asks for the cached device alone,
/// so another user's FUSE mount answers without waiting on its server.
fn mounted(fd: &OwnedFd, dev: (u32, u32)) -> io::Result<bool> {
    let st = statx(fd, 0, libc::AT_STATX_DONT_SYNC)?;
    Ok(st.mount_root || st.dev != dev)
}

fn statx(fd: &OwnedFd, mask: u32, flags: libc::c_int) -> io::Result<Stat> {
    // SAFETY: `libc::statx` is a plain C struct; all zeroes is a valid value.
    let mut st: libc::statx = unsafe { std::mem::zeroed() };
    // SAFETY: the path is an empty NUL-terminated literal and `st` a live local.
    cvt(unsafe {
        libc::statx(
            fd.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH | libc::AT_SYMLINK_NOFOLLOW | flags,
            mask,
            &mut st,
        )
    })?;
    let attr = libc::STATX_ATTR_MOUNT_ROOT as u64;
    Ok(Stat {
        uid: st.stx_uid,
        gid: st.stx_gid,
        mode: u32::from(st.stx_mode),
        dev: (st.stx_dev_major, st.stx_dev_minor),
        mount_root: st.stx_attributes_mask & attr != 0 && st.stx_attributes & attr != 0,
    })
}

pub struct Walk {
    uid: u32,
    gid: Option<u32>,
    /// Owner and group a handed file gets.
    to: (u32, u32),
    still_free: Box<dyn FnMut() -> Result<(), Taken>>,
    checked: Option<Instant>,
    pub handed: usize,
    pub removed: usize,
    /// What could not be handed over or walked, a line each.
    pub left: Vec<String>,
}

enum Flow {
    On,
    OutOfTime,
}

enum Done {
    Handed,
    Removed,
}

impl Walk {
    /// `still_free` is asked again before a change, at most every [`RECHECK`].
    pub fn new(
        uid: u32,
        gid: Option<u32>,
        to: (u32, u32),
        still_free: Box<dyn FnMut() -> Result<(), Taken>>,
    ) -> Walk {
        Walk {
            uid,
            gid,
            to,
            still_free,
            checked: None,
            handed: 0,
            removed: 0,
            left: Vec::new(),
        }
    }

    /// A folder that is missing, a link or no folder is skipped.
    pub fn folder(&mut self, folder: &Path, rule: Rule, limit: Duration) -> Result<(), Taken> {
        let fd = match c_name(folder.as_os_str()).and_then(|p| {
            open_at(
                libc::AT_FDCWD,
                &p,
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW,
            )
        }) {
            Ok(fd) => fd,
            Err(e)
                if matches!(
                    e.raw_os_error(),
                    Some(libc::ENOENT | libc::ELOOP | libc::ENOTDIR)
                ) =>
            {
                return Ok(());
            }
            Err(e) => {
                self.left.push(format!("{folder:?}: {}", why(&e)));
                return Ok(());
            }
        };
        let dev = match statx(&fd, 0, libc::AT_STATX_DONT_SYNC) {
            Ok(s) => s.dev,
            Err(e) => {
                self.left.push(format!("{folder:?}: {}", why(&e)));
                return Ok(());
            }
        };
        let mut path = folder.to_path_buf();
        let deadline = Instant::now() + limit;
        if let Flow::OutOfTime = self.dir(fd, dev, rule, &mut path, 0, deadline)? {
            self.left
                .push(format!("{folder:?}: stopped after {} s", limit.as_secs()));
        }
        Ok(())
    }

    fn dir(
        &mut self,
        fd: OwnedFd,
        dev: (u32, u32),
        rule: Rule,
        path: &mut PathBuf,
        depth: usize,
        deadline: Instant,
    ) -> Result<Flow, Taken> {
        let mut entries = match Entries::new(&fd) {
            Ok(e) => e,
            Err(e) => {
                self.left.push(format!("{path:?}: {}", why(&e)));
                return Ok(Flow::On);
            }
        };
        loop {
            let name = match entries.next() {
                Ok(Some(n)) => n,
                Ok(None) => return Ok(Flow::On),
                Err(e) => {
                    self.left.push(format!("{path:?}: {}", why(&e)));
                    return Ok(Flow::On);
                }
            };
            if Instant::now() >= deadline {
                return Ok(Flow::OutOfTime);
            }
            path.push(OsStr::from_bytes(name.to_bytes()));
            let flow = self.entry(&fd, &name, dev, rule, path, depth, deadline);
            path.pop();
            if let Flow::OutOfTime = flow? {
                return Ok(Flow::OutOfTime);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn entry(
        &mut self,
        dir: &OwnedFd,
        name: &CStr,
        dev: (u32, u32),
        rule: Rule,
        path: &mut PathBuf,
        depth: usize,
        deadline: Instant,
    ) -> Result<Flow, Taken> {
        let fd = match open_at(dir.as_raw_fd(), name, libc::O_PATH | libc::O_NOFOLLOW) {
            Ok(fd) => fd,
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => return Ok(Flow::On),
            Err(e) => {
                self.left.push(format!("{path:?}: {}", why(&e)));
                return Ok(Flow::On);
            }
        };
        match mounted(&fd, dev) {
            Ok(false) => {}
            Ok(true) => {
                if rule == Rule::Give {
                    self.left
                        .push(format!("{path:?}: another file system is mounted there"));
                }
                return Ok(Flow::On);
            }
            Err(e) => {
                self.left.push(format!("{path:?}: {}", why(&e)));
                return Ok(Flow::On);
            }
        }
        let mask = libc::STATX_TYPE | libc::STATX_MODE | libc::STATX_UID | libc::STATX_GID;
        let st = match stat(&fd, mask) {
            Ok(st) => st,
            Err(e) => {
                self.left.push(format!("{path:?}: {}", why(&e)));
                return Ok(Flow::On);
            }
        };
        let owner = st.uid == self.uid;
        // Another person's file must not open to the account a home is given to.
        let group = self.gid == Some(st.gid) && (owner || rule != Rule::Give);
        if owner || group {
            self.recheck()?;
            match self.change(dir, name, &fd, &st, owner, group, rule) {
                Ok(Done::Handed) => self.handed += 1,
                Ok(Done::Removed) => {
                    self.removed += 1;
                    return Ok(Flow::On);
                }
                Err(e) => self.left.push(format!("{path:?}: {}", why(&e))),
            }
        }
        if st.mode & libc::S_IFMT != libc::S_IFDIR {
            return Ok(Flow::On);
        }
        if depth + 1 >= MAX_DEPTH {
            self.left
                .push(format!("{path:?}: more than {MAX_DEPTH} folders deep"));
            return Ok(Flow::On);
        }
        match open_at(fd.as_raw_fd(), c".", libc::O_RDONLY | libc::O_DIRECTORY) {
            Ok(sub) => self.dir(sub, dev, rule, path, depth + 1, deadline),
            Err(e) => {
                self.left.push(format!("{path:?}: {}", why(&e)));
                Ok(Flow::On)
            }
        }
    }

    /// `owner`: the uid owns the entry. `group`: the gid is its group.
    #[allow(clippy::too_many_arguments)]
    fn change(
        &self,
        dir: &OwnedFd,
        name: &CStr,
        fd: &OwnedFd,
        st: &Stat,
        owner: bool,
        group: bool,
        rule: Rule,
    ) -> io::Result<Done> {
        let kind = st.mode & libc::S_IFMT;
        let remove = owner
            && rule != Rule::Give
            && match kind {
                libc::S_IFLNK | libc::S_IFIFO | libc::S_IFSOCK => true,
                libc::S_IFREG => rule == Rule::Remove,
                _ => false,
            };
        if remove {
            // By name: whoever could have swapped another entry in since could remove that one
            // too.
            // SAFETY: `name` is NUL-terminated and `dir` open.
            cvt(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) })?;
            return Ok(Done::Removed);
        }
        let mode = st.mode & 0o7777;
        let locked = match kind {
            _ if !owner => mode,
            libc::S_IFREG if rule == Rule::Mail => 0o600,
            libc::S_IFREG => mode & 0o755,
            // A sticky folder others write to is as safe as /tmp once it is root's.
            libc::S_IFDIR if mode & 0o1000 != 0 && rule != Rule::Give => mode,
            libc::S_IFDIR => mode & !0o022,
            _ => mode,
        };
        // Before the owner changes, so nothing is ever root's and writable by others.
        if locked != mode {
            chmod(fd, locked)?;
        }
        let to_uid = if owner { self.to.0 } else { u32::MAX };
        let to_gid = if group { self.to.1 } else { u32::MAX };
        // SAFETY: the path is an empty NUL-terminated literal; `fd` is open.
        cvt(unsafe {
            libc::fchownat(
                fd.as_raw_fd(),
                c"".as_ptr(),
                to_uid,
                to_gid,
                libc::AT_EMPTY_PATH,
            )
        })?;
        Ok(Done::Handed)
    }

    fn recheck(&mut self) -> Result<(), Taken> {
        if self.checked.is_some_and(|t| t.elapsed() < RECHECK) {
            return Ok(());
        }
        (self.still_free)()?;
        self.checked = Some(Instant::now());
        Ok(())
    }
}

/// `fd` is an `O_PATH` descriptor, which plain fchmod refuses.
fn chmod(fd: &OwnedFd, mode: u32) -> io::Result<()> {
    // SAFETY: the path is an empty NUL-terminated literal; `fd` is open.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_fchmodat2,
            fd.as_raw_fd(),
            c"".as_ptr(),
            mode,
            libc::AT_EMPTY_PATH,
        )
    };
    if rc == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    // A kernel before 6.6 answers ENOSYS; a seccomp filter that predates fchmodat2, EPERM.
    match e.raw_os_error() {
        Some(libc::ENOSYS | libc::EPERM) => chmod_reopened(fd, mode),
        _ => Err(e),
    }
}

/// `O_NOFOLLOW` would refuse the `/proc/self/fd` link, which leads to the very file `fd` holds.
fn chmod_reopened(fd: &OwnedFd, mode: u32) -> io::Result<()> {
    let link = std::ffi::CString::new(format!("/proc/self/fd/{}", fd.as_raw_fd()))
        .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    let open = open_at(
        libc::AT_FDCWD,
        &link,
        libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY,
    )?;
    // SAFETY: `open` is open.
    cvt(unsafe { libc::fchmod(open.as_raw_fd(), mode) }).map(drop)
}

struct Entries(*mut libc::DIR);

impl Entries {
    fn new(dir: &OwnedFd) -> io::Result<Entries> {
        // SAFETY: `dir` is open; a non-negative return is a new descriptor we own.
        let dup = cvt(unsafe { libc::fcntl(dir.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) })?;
        // SAFETY: `dup` is ours; fdopendir takes it over, closedir in `drop` closes it.
        let d = unsafe { libc::fdopendir(dup) };
        if d.is_null() {
            let e = io::Error::last_os_error();
            // SAFETY: fdopendir failed, so `dup` is still ours to close.
            unsafe { libc::close(dup) };
            return Err(e);
        }
        Ok(Entries(d))
    }

    fn next(&mut self) -> io::Result<Option<std::ffi::CString>> {
        loop {
            // SAFETY: errno is this thread's.
            unsafe { *libc::__errno_location() = 0 };
            // SAFETY: `self.0` is an open DIR this value alone holds.
            let ent = unsafe { libc::readdir(self.0) };
            if ent.is_null() {
                // SAFETY: errno is this thread's.
                return match unsafe { *libc::__errno_location() } {
                    0 => Ok(None),
                    e => Err(io::Error::from_raw_os_error(e)),
                };
            }
            // SAFETY: readdir returned an entry whose d_name is NUL-terminated, valid until the
            // next readdir; it is copied out before that.
            let name = unsafe { CStr::from_ptr((*ent).d_name.as_ptr()) };
            if name != c"." && name != c".." {
                return Ok(Some(name.to_owned()));
            }
        }
    }
}

impl Drop for Entries {
    fn drop(&mut self) {
        // SAFETY: `self.0` is an open DIR this value alone holds.
        unsafe { libc::closedir(self.0) };
    }
}

/// `home` must be `uid`'s; one already `to`'s with mode 0700 is left as it is.
pub fn lock_home(home: &Path, uid: u32, to: (u32, u32)) -> Result<(), String> {
    let told = |e: io::Error| format!("{home:?}: {}", why(&e));
    let (fd, st) = home_at(home)?;
    if (st.uid, st.gid, st.mode & 0o7777) == (to.0, to.1, 0o700) {
        return Ok(());
    }
    owned_by(home, &st, uid)?;
    // SAFETY: `fd` is open for each call.
    cvt(unsafe { libc::fchown(fd.as_raw_fd(), to.0, to.1) }).map_err(told)?;
    // SAFETY: as above.
    cvt(unsafe { libc::fchmod(fd.as_raw_fd(), 0o700) }).map_err(told)?;
    Ok(())
}

fn owned_by(home: &Path, st: &Stat, uid: u32) -> Result<(), String> {
    if st.uid == uid {
        return Ok(());
    }
    Err(format!(
        "{home:?}: owned by uid {}, not the account's",
        st.uid
    ))
}

/// Gives `home`, which must be `walk`'s uid's, and what the uid and gid own in it to the account
/// `walk` hands to. The folder stays closed with mode 0700 and changes hands last, so nobody else
/// is in it before. A walk cut short gives it to `root` instead. Returns why it stopped, then a
/// line for each thing left.
pub fn give_home(home: &Path, walk: &mut Walk, root: (u32, u32), limit: Duration) -> Vec<String> {
    let mut told = home_at(home).map_or_else(
        |why| vec![why],
        |(fd, st)| give_open(home, fd, &st, walk, root, limit),
    );
    told.append(&mut walk.left);
    told
}

fn give_open(
    home: &Path,
    fd: OwnedFd,
    st: &Stat,
    walk: &mut Walk,
    root: (u32, u32),
    limit: Duration,
) -> Vec<String> {
    let told = |e: io::Error| format!("{home:?}: {}", why(&e));
    let closed = owned_by(home, st, walk.uid)
        .and_then(|()| (walk.still_free)().map_err(|t| t.0))
        // SAFETY: `fd` is open.
        .and_then(|()| cvt(unsafe { libc::fchmod(fd.as_raw_fd(), 0o700) }).map_err(told));
    if let Err(why) = closed {
        return vec![why];
    }
    let walked = fd.try_clone().map_err(told).and_then(|dir| {
        let deadline = Instant::now() + limit;
        match walk.dir(
            dir,
            st.dev,
            Rule::Give,
            &mut home.to_path_buf(),
            0,
            deadline,
        ) {
            Ok(Flow::On) => Ok(()),
            Ok(Flow::OutOfTime) => Err(format!("{home:?}: stopped after {} s", limit.as_secs())),
            Err(t) => Err(t.0),
        }
    });
    let to = match walked {
        Ok(()) => walk.to,
        Err(_) => root,
    };
    // SAFETY: `fd` is open for each call.
    let done = cvt(unsafe { libc::fchown(fd.as_raw_fd(), to.0, to.1) })
        // A process the uid still has could set another mode until the folder changed hands.
        .and_then(|_| cvt(unsafe { libc::fchmod(fd.as_raw_fd(), 0o700) }))
        .map_err(told);
    walked.err().into_iter().chain(done.err()).collect()
}

/// The folder `home` and what it is, reached from `/` one folder at a time without following a
/// link, each folder above it root's and writable by no one else.
fn home_at(home: &Path) -> Result<(OwnedFd, Stat), String> {
    let told = |e: io::Error| format!("{home:?}: {}", why(&e));
    let names: Vec<&OsStr> = home
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n),
            _ => None,
        })
        .collect();
    let Some((last, above)) = names.split_last() else {
        return Err(format!("{home:?}: not a folder to lock"));
    };
    let mut dir = open_at(libc::AT_FDCWD, c"/", libc::O_PATH | libc::O_DIRECTORY).map_err(told)?;
    for name in above {
        root_held(&dir).map_err(|e| format!("{home:?}: {e}"))?;
        let name = c_name(name).map_err(told)?;
        dir = open_at(
            dir.as_raw_fd(),
            &name,
            libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW,
        )
        .map_err(told)?;
    }
    root_held(&dir).map_err(|e| format!("{home:?}: {e}"))?;
    let name = c_name(last).map_err(told)?;
    let fd = open_at(
        dir.as_raw_fd(),
        &name,
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW,
    )
    .map_err(told)?;
    let st = stat(&fd, libc::STATX_UID | libc::STATX_GID | libc::STATX_MODE).map_err(told)?;
    Ok((fd, st))
}

fn root_held(dir: &OwnedFd) -> Result<(), String> {
    let st = stat(dir, libc::STATX_UID | libc::STATX_MODE).map_err(|e| why(&e))?;
    if st.uid == 0 && st.mode & 0o022 == 0 {
        Ok(())
    } else {
        Err("a folder above it is not root's alone".into())
    }
}

#[cfg(test)]
mod tests;
