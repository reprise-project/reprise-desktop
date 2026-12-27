//! Deletes a person's account and sees to its files in the same run.
//!
//! AccountsService deletes the account, as it forgets the picture and the automatic log on too, but
//! never the files: its `userdel -f -r` takes a home whoever owns it, and what is mounted in it.
//! Everything that can refuse is looked at before that. From then on the account is gone, and the
//! run goes on past what fails, so that [`Ended`] can say whose the files are.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::add::{ACCOUNTS, ACCOUNTS_PATH, ACCOUNTS_USER, BUSCTL, user_object};
use crate::remote::{self, Account, person};
use crate::switch::{self, not_needed};
use crate::{
    Db, FOLDER_LIMIT, HOME_LIMIT, IDS, LINGER, NOT_ROOTS, PRINTS, Rule, SHARED, Taken, Walk, free,
    give_home, lock_home, login_arg, receiver, remove_crontabs, remove_home, remove_linger,
    remove_prints, roots_alone, still_free, why,
};

pub const SWITCH: &str = "--delete";

const CRON: &str = "/var/spool/cron";
const SYSTEMCTL: &str = "/usr/bin/systemctl";
const ROOT: (u32, u32) = (0, 0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delete {
    pub login: String,
    pub files: Files,
}

/// What becomes of the home folder and what is in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Files {
    Remove,
    /// It stays, for an administrator to open as root.
    Keep,
    /// It stays, and the account of this user name owns it.
    Give(String),
}

/// How far a [`Delete`] got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Done,
    /// The account is still there, and its files are as they were.
    NotDeleted,
    /// The account is gone, and its home still belongs to its user ID.
    HomeOpen,
    /// root owns the home, with files in it that were to be deleted or given away.
    HomeRoots,
    /// The home was given away, but not all of the files in it.
    PartlyGiven,
    /// Only something outside the home was left.
    OutsideLeft,
}

impl Ended {
    const ALL: [Ended; 6] = [
        Ended::Done,
        Ended::NotDeleted,
        Ended::HomeOpen,
        Ended::HomeRoots,
        Ended::PartlyGiven,
        Ended::OutsideLeft,
    ];

    /// The exit code that tells it; 2 and pkexec's 126 and 127 mean something else.
    pub fn code(self) -> u8 {
        match self {
            Ended::Done => 0,
            Ended::NotDeleted => 1,
            Ended::HomeOpen => 4,
            Ended::HomeRoots => 5,
            Ended::PartlyGiven => 6,
            Ended::OutsideLeft => 7,
        }
    }

    pub fn of_code(code: i32) -> Option<Ended> {
        (Ended::ALL.into_iter()).find(|e| i32::from(e.code()) == code)
    }
}

/// Why nothing may be done to a home. The account is not deleted then, but for [`Refused::Unsafe`]
/// with [`Files::Keep`], which leaves the folder as it is and tells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A link or somebody else's, or it cannot be looked at.
    Odd(String),
    /// The account's own folder, by its real path, where not only root can change those above it.
    Unsafe(PathBuf),
    /// This account has its home there too, or in it.
    Shared(String),
}

/// An account that is gone, and what is to be done with its files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gone {
    pub who: Account,
    /// None when no folder of the account's own is there.
    pub home: Option<PathBuf>,
    pub files: Files,
    /// Owner and group the home gets.
    pub to: (u32, u32),
}

pub struct System<'a> {
    pub accounts: switch::System<'a>,
    /// Whether AccountsService counts the account among people's, which User Accounts lists.
    pub listed: &'a dyn Fn(&Account) -> Result<bool, String>,
    /// Whether logind lists an open session of the uid.
    pub online: &'a dyn Fn(u32) -> io::Result<bool>,
    pub home: &'a dyn Fn(&Delete) -> Result<Option<PathBuf>, Refused>,
    /// Returns a line for each thing left, with [`Ended::Done`] when all of it is outside the home.
    pub settle: &'a dyn Fn(&Gone) -> (Ended, Vec<String>),
}

impl System<'static> {
    pub fn real() -> System<'static> {
        System {
            accounts: switch::System::real(),
            listed: &listed,
            online: &online,
            home: &Delete::home,
            settle: &settle,
        }
    }
}

impl Delete {
    pub fn args(&self) -> Vec<OsString> {
        let (word, to) = match &self.files {
            Files::Remove => ("remove", None),
            Files::Keep => ("keep", None),
            Files::Give(to) => ("give", Some(to)),
        };
        [SWITCH, &self.login, word]
            .into_iter()
            .chain(to.map(String::as_str))
            .map(Into::into)
            .collect()
    }

    pub(crate) fn parse(args: &[OsString]) -> Result<Delete, String> {
        let [login, files, to @ ..] = args else {
            return Err(crate::usage());
        };
        let files = match (files.to_str(), to) {
            (Some("remove"), []) => Files::Remove,
            (Some("keep"), []) => Files::Keep,
            (Some("give"), [to]) => Files::Give(login_arg(to)?),
            _ => return Err(crate::usage()),
        };
        Ok(Delete { login: login_arg(login)?, files })
    }

    /// The home by its real path, None when no folder of the account's own is there. User Accounts
    /// and the password box ask this too; the run asks again as root.
    pub fn home(&self) -> Result<Option<PathBuf>, Refused> {
        const PASSWD: &str = "/etc/passwd";
        let passwd = std::fs::read(PASSWD);
        let passwd = passwd.map_err(|e| Refused::Odd(format!("{PASSWD}: {}", why(&e))))?;
        self.home_in(&passwd, &root_held)
    }

    /// `held`: whether a folder is one that only root can change, any link followed.
    fn home_in(
        &self,
        passwd: &[u8],
        held: &dyn Fn(&Path) -> bool,
    ) -> Result<Option<PathBuf>, Refused> {
        let entries: Vec<_> = passwd.split(|b| *b == b'\n').filter_map(entry).collect();
        let (own, others): (Vec<_>, Vec<_>) =
            entries.into_iter().partition(|e| e.login == self.login.as_bytes());
        let [own] = &own[..] else {
            return Err(Refused::Odd(format!(
                "{} has no line of its own in /etc/passwd",
                self.login
            )));
        };
        let home = own_home(&own.home, own.uid, self.files == Files::Keep, held);
        let gets = |login: &[u8]| matches!(&self.files, Files::Give(to) if to.as_bytes() == login);
        let inside = |other: &Path| match &home {
            Ok(Some(real)) | Err(Refused::Unsafe(real)) => {
                other.starts_with(&own.home) || other.starts_with(real)
            }
            _ => false,
        };
        let shares = |e: &&Entry| e.uid == own.uid || inside(&e.home) && !gets(e.login);
        if let Some(e) = others.iter().find(shares) {
            return Err(Refused::Shared(String::from_utf8_lossy(e.login).into_owned()));
        }
        home
    }

    /// Also returns what to tell, a line for each thing left. `unnoted`: why the account's number
    /// could not be noted, which the next account may be given then.
    pub fn run(&self, sys: &System, unnoted: Option<String>) -> (Ended, Vec<String>) {
        let gone = match self.checked(sys) {
            Ok(gone) => gone,
            Err(why) => return (Ended::NotDeleted, vec![why]),
        };
        let uid = gone.who.uid.to_string();
        // userdel waits for whoever else changes passwd, and the files hang on its answer.
        let delete = ["--system", "--timeout=300", "call", ACCOUNTS, ACCOUNTS_PATH, ACCOUNTS];
        let args = [&delete[..], &["DeleteUser", "xb", &uid, "false"]].concat();
        let ran = (sys.accounts.run)(BUSCTL, &args, None);
        match (sys.accounts.account)(&self.login) {
            Ok(None) => {}
            Ok(Some(_)) => {
                let why = ran.err().unwrap_or_else(|| format!("{} is still there", self.login));
                return (Ended::NotDeleted, vec![why]);
            }
            Err(e) => {
                let told = format!("login {}: {}", self.login, why(&e));
                let ended = if ran.is_ok() { gone.open() } else { Ended::NotDeleted };
                return (ended, ran.err().into_iter().chain([told]).collect());
            }
        }
        let (mut ended, mut left) = (sys.settle)(&gone);
        left.extend(ran.err().into_iter().chain(unnoted));
        if ended == Ended::Done && !left.is_empty() {
            ended = Ended::OutsideLeft;
        }
        (ended, left)
    }

    fn checked(&self, sys: &System) -> Result<Gone, String> {
        let login = &self.login;
        let who = person(sys.accounts.account, login)?;
        not_needed(&who, &sys.accounts)?;
        if !(sys.listed)(&who)? {
            return Err(format!("{login} is a system account"));
        }
        if (sys.online)(who.uid).map_err(|e| format!("sessions of {login}: {}", why(&e)))? {
            return Err(format!("{login} is logged on or still has programs running"));
        }
        let to = match &self.files {
            Files::Give(to) => receiver(sys.accounts.account, to, who.uid)?,
            Files::Remove | Files::Keep => ROOT,
        };
        let home = match (sys.home)(self) {
            Ok(home) => home,
            Err(Refused::Unsafe(real)) if self.files == Files::Keep => Some(real),
            Err(Refused::Unsafe(real)) => return Err(format!("{real:?}: {NOT_ROOTS}")),
            Err(Refused::Odd(why)) => return Err(why),
            Err(Refused::Shared(other)) => return Err(format!("{other} has its home there too")),
        };
        Ok(Gone { who, home, files: self.files.clone(), to })
    }
}

impl Gone {
    /// How it stands before anything was done with its files.
    fn open(&self) -> Ended {
        self.home.as_ref().map_or(Ended::OutsideLeft, |_| Ended::HomeOpen)
    }
}

struct Entry<'a> {
    login: &'a [u8],
    uid: u32,
    home: PathBuf,
}

/// A line of passwd, its home without a trailing slash, which would follow a link.
fn entry(line: &[u8]) -> Option<Entry<'_>> {
    let f: Vec<&[u8]> = line.split(|b| *b == b':').collect();
    let [login, _, uid, _, _, home, _] = f[..] else {
        return None;
    };
    let uid = std::str::from_utf8(uid).ok()?.parse().ok()?;
    Some(Entry { login, uid, home: Path::new(OsStr::from_bytes(home)).components().collect() })
}

/// The real path of `home`, None when nothing is there. `keep` looks where a link leads, and has
/// None for somebody else's folder too: what becomes of that is not the account's.
fn own_home(
    home: &Path,
    uid: u32,
    keep: bool,
    held: &dyn Fn(&Path) -> bool,
) -> Result<Option<PathBuf>, Refused> {
    let odd = |why: String| Refused::Odd(format!("{home:?}: {why}"));
    let real = std::fs::symlink_metadata(home).and_then(|m| match m.is_symlink() && !keep {
        true => Err(io::Error::other("a link")),
        false => std::fs::canonicalize(home),
    });
    let real = match real {
        Ok(real) => real,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(odd(why(&e))),
    };
    let m = std::fs::metadata(&real).map_err(|e| odd(why(&e)))?;
    if !m.is_dir() || m.uid() != uid {
        return if keep { Ok(None) } else { Err(odd("not a folder of the account's".into())) };
    }
    let above = |path: &Path| path.ancestors().skip(1).all(held);
    match above(&real) && (keep || above(home)) {
        true => Ok(Some(real)),
        false => Err(Refused::Unsafe(real)),
    }
}

fn root_held(folder: &Path) -> bool {
    std::fs::metadata(folder).is_ok_and(|m| roots_alone(m.uid(), m.mode()))
}

fn listed(who: &Account) -> Result<bool, String> {
    let user = user_object(&who.name, who.uid, &crate::run)?;
    let get = ["--system", "get-property", ACCOUNTS, &user, ACCOUNTS_USER, "SystemAccount"];
    Ok(crate::command::output(BUSCTL, &get, None)?.trim() == "b false")
}

fn online(uid: u32) -> io::Result<bool> {
    match std::fs::read_to_string(format!("/run/systemd/users/{uid}")) {
        Ok(record) => Ok(sessions_in(&record)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether logind's record of a user lists a session that is not closing.
fn sessions_in(record: &str) -> bool {
    (record.lines().filter_map(|l| l.strip_prefix("ONLINE_SESSIONS=")))
        .any(|s| !s.trim().is_empty())
}

/// What an account leaves behind goes where its login or uid would open it to the next one.
fn settle(gone: &Gone) -> (Ended, Vec<String>) {
    let (login, uid) = (gone.who.name.as_str(), gone.who.uid);
    let gid = Some(gone.who.gid)
        .filter(|gid| IDS.contains(gid) && matches!(free(Db::Group, *gid), Ok(true)));
    if let Err(Taken(why)) = still_free(uid, gid) {
        return (gone.open(), vec![why]);
    }
    let mut left = remove_crontabs(Path::new(CRON), login);
    left.extend(remove_prints(Path::new(PRINTS), login).err());
    left.extend(remove_linger(Path::new(LINGER), login).err());
    // Its user manager, and what a session that was logged off left running.
    left.extend(crate::run(SYSTEMCTL, &["stop", &format!("user-{uid}.slice")], None).err());
    let mut ended = Ended::Done;
    if let Some(home) = &gone.home {
        // Asked again, as programs can take a minute and a half to stop.
        let told = match (&gone.files, still_free(uid, gid)) {
            (_, Err(Taken(why))) => vec![why],
            (Files::Keep, _) => lock_home(home, uid, gone.to).err().into_iter().collect(),
            (Files::Remove, _) => remove_home(home, uid, gone.to),
            (Files::Give(to), _) => {
                let (to, ids) = (to.clone(), gone.to);
                let still = move || {
                    still_free(uid, gid)?;
                    match receiver(&remote::account, &to, uid) {
                        Ok(now) if now == ids => Ok(()),
                        Ok(_) => Err(Taken(format!("{to} has another number"))),
                        Err(why) => Err(Taken(why)),
                    }
                };
                give_home(home, &mut Walk::new(uid, gid, ids, Box::new(still)), ROOT, HOME_LIMIT)
            }
        };
        if !told.is_empty() {
            let owner = std::fs::symlink_metadata(home).map(|m| m.uid());
            ended = home_ended(&gone.files, owner.ok(), uid);
        }
        // Only the first lines are told, and the home matters most.
        left.splice(0..0, told);
    }
    let mut walk = Walk::new(uid, gid, ROOT, Box::new(move || still_free(uid, gid)));
    for (folder, rule) in SHARED {
        // Its mail is one of the files that Delete Files deletes.
        let rule = match (rule, &gone.files) {
            (Rule::Mail, Files::Remove) => Rule::Remove,
            _ => *rule,
        };
        if let Err(Taken(why)) = walk.folder(Path::new(folder), rule, FOLDER_LIMIT) {
            if !left.contains(&why) {
                left.insert(0, why);
            }
            break;
        }
    }
    left.append(&mut walk.left);
    (ended, left)
}

/// How a home stands that not all was done with. `owner`: whose it is, None when that is not known.
fn home_ended(files: &Files, owner: Option<u32>, uid: u32) -> Ended {
    match (files, owner) {
        (Files::Remove | Files::Give(_), Some(0)) => Ended::HomeRoots,
        (Files::Give(_), Some(owner)) if owner != uid => Ended::PartlyGiven,
        _ => Ended::HomeOpen,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use reprisebus::testsession::TestDir as _;

    use super::*;
    use crate::Task;
    use crate::remote::Group;
    use crate::switch::Shadow;

    fn delete(login: &str, files: Files) -> Delete {
        Delete { login: login.into(), files }
    }

    fn give(to: &str) -> Files {
        Files::Give(to.into())
    }

    #[test]
    fn a_delete_reads_back_from_its_command_line_and_an_odd_one_is_refused() {
        for files in [Files::Remove, Files::Keep, give("mia")] {
            let d = delete("sam", files);
            assert_eq!(Task::parse(&d.args()), Ok(Task::Delete(d)));
        }
        for bad in [
            &["sam"][..],
            &["sam", "Keep"],
            &["sam", "keep", "mia"],
            &["sam", "remove", "/srv/mia"],
            &["sam", "give"],
            &["sam", "give", "-mia"],
            &["sam", "give", "mia", "leo"],
            &["-sam", "keep"],
            &["sam:0", "keep"],
            &["", "keep"],
            &["../sam", "keep"],
        ] {
            let args: Vec<OsString> =
                std::iter::once(SWITCH).chain(bad.iter().copied()).map(Into::into).collect();
            assert!(Task::parse(&args).is_err(), "{bad:?}");
        }
    }

    /// What a run finds: jo (1000), sam (1001) and mia (1002), of whom `admins` are in wheel.
    struct Found<'a> {
        caller: Option<u32>,
        admins: &'a [&'a str],
        system: bool,
        online: bool,
        home: Result<Option<PathBuf>, Refused>,
        /// DeleteUser's answer, and whether the account is gone after it.
        deletes: (Result<(), String>, bool),
        settles: (Ended, Vec<String>),
    }

    fn found() -> Found<'static> {
        Found {
            caller: Some(1000),
            admins: &["jo"],
            system: false,
            online: false,
            home: Ok(Some("/home/sam".into())),
            deletes: (Ok(()), true),
            settles: (Ended::Done, Vec::new()),
        }
    }

    /// Also returns the programs run and what was to be done with the files.
    fn run(d: &Delete, found: &Found) -> ((Ended, Vec<String>), Vec<String>, Option<Gone>) {
        let calls = RefCell::new(Vec::new());
        let settled = RefCell::new(None);
        let account = |name: &str| {
            let uid = match name {
                "root" => 0,
                "jo" => 1000,
                "sam" | "SAM" if calls.borrow().is_empty() || !found.deletes.1 => 1001,
                "mia" => 1002,
                _ => return Ok(None),
            };
            Ok(Some(Account { name: name.to_lowercase(), uid, gid: uid }))
        };
        let system = System {
            accounts: switch::System {
                account: &account,
                group: &|name| {
                    let members = found.admins.iter().map(|a| a.to_string()).collect();
                    Ok((name == "wheel").then_some(Group { gid: 998, members }))
                },
                primary: &|_| Ok(Vec::new()),
                shadow: &|_| Ok(Some(Shadow { locked: false, password: true, expires: None })),
                run: &|program, args, _| {
                    calls.borrow_mut().push(format!("{program} {}", args.join(" ")));
                    found.deletes.0.clone()
                },
                caller: found.caller,
                today: 20000,
            },
            listed: &|_| Ok(!found.system),
            online: &|_| Ok(found.online),
            home: &|_| found.home.clone(),
            settle: &|gone| {
                *settled.borrow_mut() = Some(gone.clone());
                found.settles.clone()
            },
        };
        let done = d.run(&system, None);
        (done, calls.into_inner(), settled.into_inner())
    }

    #[test]
    fn what_can_refuse_a_delete_refuses_it_before_any_change() {
        let sam = |files| delete("sam", files);
        let odd = || Refused::Odd("a link".into());
        for (d, found, why) in [
            (delete("root", Files::Keep), found(), "root is not a person's account"),
            (delete("SAM", Files::Keep), found(), "SAM is not a person's account"),
            (delete("al", Files::Keep), found(), "there is no account al"),
            (
                sam(Files::Keep),
                Found { caller: Some(1001), ..found() },
                "nobody can do this to their own account",
            ),
            (sam(Files::Keep), Found { caller: None, ..found() }, "who asks is not known"),
            (
                sam(Files::Keep),
                Found { admins: &["sam", "root"], ..found() },
                "sam is the only administrator",
            ),
            (sam(Files::Keep), Found { system: true, ..found() }, "sam is a system account"),
            (
                sam(Files::Keep),
                Found { online: true, ..found() },
                "sam is logged on or still has programs running",
            ),
            (sam(give("root")), found(), "root is not another person's account"),
            (sam(give("sam")), found(), "sam is not another person's account"),
            (sam(give("al")), found(), "al is not another person's account"),
            (sam(Files::Remove), Found { home: Err(odd()), ..found() }, "a link"),
            (
                sam(Files::Remove),
                Found { home: Err(Refused::Shared("mia".into())), ..found() },
                "mia has its home there too",
            ),
        ] {
            let (done, calls, settled) = run(&d, &found);
            assert_eq!(done, (Ended::NotDeleted, vec![why.to_string()]), "{d:?}");
            assert!(calls.is_empty() && settled.is_none(), "{d:?}: {calls:?}");
        }
    }

    #[test]
    fn the_account_goes_without_its_files_which_are_seen_to_after_it() {
        for (files, to) in
            [(Files::Keep, (0, 0)), (Files::Remove, (0, 0)), (give("mia"), (1002, 1002))]
        {
            let (done, calls, settled) = run(&delete("sam", files.clone()), &found());
            assert_eq!(done, (Ended::Done, Vec::new()));
            assert_eq!(
                calls,
                ["/usr/bin/busctl --system --timeout=300 call org.freedesktop.Accounts \
                  /org/freedesktop/Accounts org.freedesktop.Accounts DeleteUser xb 1001 false"]
            );
            let who = Account { name: "sam".into(), uid: 1001, gid: 1001 };
            assert_eq!(settled, Some(Gone { who, home: Some("/home/sam".into()), files, to }));
        }
        let open = || Found { home: Err(Refused::Unsafe("/srv/sam".into())), ..found() };
        let (done, _, settled) = run(&delete("sam", Files::Keep), &open());
        assert_eq!((done.0, settled.unwrap().home), (Ended::Done, Some("/srv/sam".into())));
        let (done, calls, _) = run(&delete("sam", Files::Remove), &open());
        assert_eq!((done.0, calls.len()), (Ended::NotDeleted, 0));
    }

    #[test]
    fn a_failure_in_the_middle_says_whether_the_account_is_gone_and_its_files_seen_to() {
        let no = || Err("no".to_string());
        let left = |ended| (ended, vec!["/tmp/x".to_string()]);
        for (deletes, settles, ended, told) in [
            ((no(), false), left(Ended::Done), Ended::NotDeleted, &["no"][..]),
            ((Ok(()), false), left(Ended::Done), Ended::NotDeleted, &["sam is still there"]),
            ((no(), true), (Ended::Done, vec![]), Ended::OutsideLeft, &["no"]),
            ((Ok(()), true), left(Ended::Done), Ended::OutsideLeft, &["/tmp/x"]),
            ((Ok(()), true), left(Ended::HomeOpen), Ended::HomeOpen, &["/tmp/x"]),
            ((no(), true), left(Ended::HomeRoots), Ended::HomeRoots, &["/tmp/x", "no"]),
        ] {
            let gone = deletes.1;
            let found = Found { deletes, settles, ..found() };
            let (done, _, settled) = run(&delete("sam", Files::Remove), &found);
            assert_eq!(done, (ended, told.iter().map(|t| t.to_string()).collect()));
            assert_eq!(settled.is_some(), gone, "{ended:?}");
        }
    }

    #[test]
    fn a_home_not_all_was_done_with_is_told_by_whose_it_is() {
        for (files, owner, ended) in [
            (Files::Remove, Some(0), Ended::HomeRoots),
            (Files::Remove, Some(1001), Ended::HomeOpen),
            (Files::Remove, None, Ended::HomeOpen),
            (Files::Keep, Some(0), Ended::HomeOpen),
            (give("mia"), Some(1002), Ended::PartlyGiven),
            (give("mia"), Some(0), Ended::HomeRoots),
            (give("mia"), Some(1001), Ended::HomeOpen),
        ] {
            assert_eq!(home_ended(&files, owner, 1001), ended, "{files:?} {owner:?}");
        }
    }

    #[test]
    fn a_home_that_is_not_the_account_s_alone_is_not_deleted_given_or_told_as_its_own() {
        let d = tempfile::tempdir().unwrap();
        let top = d.path().canonicalize().unwrap();
        for folder in ["real/sam", "real/mia", "real/open/sam", "real/open/in/sam"] {
            top.folder(folder);
        }
        let link = |to: &str, at: &str| std::os::unix::fs::symlink(top.join(to), top.join(at));
        link("real", "home").unwrap();
        link("real/sam", "real/link").unwrap();
        link("real/gone", "real/dangling").unwrap();
        link("real", "real/open/back").unwrap();
        link("real/open/in", "deep").unwrap();
        let uid = std::fs::metadata(&top).unwrap().uid();
        let held = |folder: &Path| folder != top.join("real/open");
        let ask = |files: Files, uid: u32, home: &str, others: &str| {
            let passwd = format!(
                "root:x:0:0::/root:/bin/sh\nsam:x:{uid}:{uid}:Sam:{}:/bin/sh\n{}",
                top.join(home).display(),
                others.replace("TOP", top.to_str().unwrap()),
            );
            delete("sam", files).home_in(passwd.as_bytes(), &held)
        };
        let real = Ok(Some(top.join("real/sam")));
        let open = |at: &str| Err(Refused::Unsafe(top.join(at)));
        for files in [Files::Remove, give("mia"), Files::Keep] {
            assert_eq!(ask(files.clone(), uid, "real/sam", ""), real);
            assert_eq!(ask(files.clone(), uid, "home/sam", ""), real, "a linked folder above it");
            assert_eq!(ask(files.clone(), uid, "real/gone", ""), Ok(None));
            for (uid, home, kept) in [
                (uid, "real/link", real.clone()),
                (uid, "real/link/", real.clone()),
                (uid, "real/dangling", Ok(None)),
                (uid + 1, "real/sam", Ok(None)),
                (uid + 1, "real/link", Ok(None)),
                (uid, "real/open/sam", open("real/open/sam")),
                (uid, "real/open/back/sam", real.clone()),
                (uid, "deep/sam", open("real/open/in/sam")),
            ] {
                let found = ask(files.clone(), uid, home, "");
                match files {
                    Files::Keep => assert_eq!(found, kept, "{home}"),
                    _ => {
                        let refused = matches!(found, Err(Refused::Odd(_) | Refused::Unsafe(_)));
                        assert!(refused, "{home}: {found:?}");
                    }
                }
            }
        }
        let shared = Err(Refused::Shared("mia".into()));
        let mia = "mia:x:4000000001:100::TOP/real/sam:/bin/sh\n";
        for other in [mia, "mia:x:4000000001:100::TOP/home/sam/mia/:/bin/sh\n"] {
            assert_eq!(ask(Files::Remove, uid, "home/sam", other), shared, "{other}");
            assert_eq!(ask(Files::Keep, uid, "home/sam", other), shared, "{other}");
            assert_eq!(ask(give("leo"), uid, "home/sam", other), shared, "{other}");
            assert_eq!(ask(give("mia"), uid, "home/sam", other), real, "she keeps her home");
        }
        assert_eq!(ask(Files::Keep, uid + 1, "real/sam", mia), Ok(None), "mia's folder alone");
        let open = "mia:x:4000000001:100::TOP/real/open/sam/mia:/bin/sh\n";
        assert_eq!(ask(Files::Keep, uid, "real/open/sam", open), shared);
        let beside = "mia:x:4000000001:100::TOP/real/sam-old:/bin/sh\n";
        assert_eq!(ask(Files::Remove, uid, "real/sam", beside), real);
        let twin = format!("mia:x:{uid}:100::TOP/real/mia:/bin/sh\n");
        assert_eq!(ask(Files::Keep, uid, "real/sam", &twin), shared, "one uid of two accounts");
        assert_eq!(ask(give("mia"), uid, "real/sam", &twin), shared);
        let other = delete("leo", Files::Keep).home_in(mia.as_bytes(), &held);
        assert!(matches!(other, Err(Refused::Odd(_))), "passwd has no leo");
    }

    #[test]
    fn a_closing_session_of_logind_s_record_is_none() {
        let record = |online: &str| {
            format!("NAME=sam\nSTATE=closing\nSESSIONS=4\nSEATS=\nONLINE_SESSIONS={online}\n")
        };
        assert!(sessions_in(&record("4 c1")));
        assert!(!sessions_in(&record("")));
    }
}
