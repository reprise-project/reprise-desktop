//! Switching an account off for a while and on again.
//!
//! Off is a locked password and an expiry in the past. The expiry is what keeps every log on out:
//! PAM's account step refuses it whatever let the person in, a key, a fingerprint or an automatic
//! log on, and sshd checks it itself where it runs without PAM. The lock is what AccountsService
//! tells ordinary programs.
//!
//! An account made without a password looks switched off for the same reason: its lock has no
//! password behind it. Only a new password switches it on.

use std::ffi::OsString;
use std::io;

use crate::add::{Run, plain_hash, set_password};
use crate::plain_login;
use crate::remote::{Account, Group, takes};

/// The first argument of a [`Switch`] run.
pub const SWITCH: &str = "--switch";

const USERMOD: &str = "/usr/sbin/usermod";

/// The groups whose members administer the computer; which of them count is the distribution's
/// choice.
pub const ADMIN_GROUPS: [&str; 3] = ["wheel", "sudo", "admin"];

/// Switches the account `login` on or off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Switch {
    pub login: String,
    pub to: Turn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Off,
    On,
    /// On, with a new password, whose hash comes on stdin: every user can read a command line.
    NewPassword,
}

impl Turn {
    const ALL: [Turn; 3] = [Turn::Off, Turn::On, Turn::NewPassword];

    fn word(self) -> &'static str {
        match self {
            Turn::Off => "off",
            Turn::On => "on",
            Turn::NewPassword => "new-password",
        }
    }
}

/// Why a [`Switch`] did not do what it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failed {
    /// There is no password to switch the account on with. Nothing was changed.
    NoPassword,
    Other(String),
}

impl Failed {
    /// The exit code that tells it; 2 and pkexec's 126 and 127 mean something else.
    pub fn code(&self) -> u8 {
        match self {
            Failed::Other(_) => 1,
            Failed::NoPassword => 4,
        }
    }
}

impl From<String> for Failed {
    fn from(why: String) -> Failed {
        Failed::Other(why)
    }
}

/// An account's shadow entry, as far as it decides who can log on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shadow {
    pub locked: bool,
    /// There is a password, behind the lock of a locked account.
    pub password: bool,
    /// The day the account expires, since 1970.
    pub expires: Option<i64>,
}

impl Shadow {
    fn of(password: &str, expires: i64) -> Shadow {
        let behind = password.trim_start_matches('!');
        Shadow {
            locked: password.starts_with(['!', '*']),
            password: !behind.is_empty() && !behind.starts_with('*'),
            expires: (expires >= 0).then_some(expires),
        }
    }

    pub fn expired(self, today: i64) -> bool {
        expired(self.expires, today)
    }
}

/// Whether an account that expires on the day `expires`, if any, takes nobody any more on the day
/// `today`, both since 1970.
pub fn expired(expires: Option<i64>, today: i64) -> bool {
    expires.is_some_and(|day| day <= today)
}

/// Today, in days since 1970.
pub fn today() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |d| (d.as_secs() / 86400) as i64)
}

/// Where a run looks accounts up, who asked, and what carries its change out.
pub struct System<'a> {
    pub account: &'a dyn Fn(&str) -> io::Result<Option<Account>>,
    pub group: &'a dyn Fn(&str) -> io::Result<Option<Group>>,
    /// The people whose primary group has this gid.
    pub primary: &'a dyn Fn(u32) -> io::Result<Vec<String>>,
    pub shadow: &'a dyn Fn(&str) -> io::Result<Option<Shadow>>,
    pub run: &'a Run<'a>,
    /// The uid pkexec ran the helper for.
    pub caller: Option<u32>,
    /// Today, in days since 1970.
    pub today: i64,
}

impl System<'static> {
    pub fn real() -> System<'static> {
        System {
            account: &crate::remote::account,
            group: &crate::remote::group,
            primary: &primary,
            shadow: &shadow,
            run: &crate::run,
            caller: (std::env::var("PKEXEC_UID").ok()).and_then(|uid| uid.parse().ok()),
            today: today(),
        }
    }
}

impl Switch {
    pub fn args(&self) -> [OsString; 3] {
        [
            SWITCH.into(),
            self.login.as_str().into(),
            self.to.word().into(),
        ]
    }

    /// The change `args` (the command line after the switch) gives, else why it is refused.
    pub(crate) fn parse(args: &[OsString]) -> Result<Switch, String> {
        let [login, to] = args else {
            return Err(crate::usage());
        };
        let to = (Turn::ALL.into_iter())
            .find(|t| to.to_str() == Some(t.word()))
            .ok_or_else(|| format!("{to:?} is not on, off or new-password"))?;
        match login.to_str() {
            Some(l) if plain_login(l) => Ok(Switch {
                login: l.into(),
                to,
            }),
            _ => Err(format!("login {login:?} is not a plain user name")),
        }
    }

    /// Makes the change, a new password being the one `hash` hashes, and reads it back. Refuses to
    /// switch off the caller, or the last person of an administrators' group who can still log on,
    /// and to give a new password to an account that is not switched off.
    pub fn run(&self, hash: &str, sys: &System) -> Result<(), Failed> {
        let login = self.login.as_str();
        let found = (sys.account)(login).map_err(|e| format!("login {login}: {}", why(&e)))?;
        let Some(who) = found else {
            return Err(format!("there is no account {login}").into());
        };
        if who.name != login || !takes(who.uid, login) {
            return Err(format!("{login} is not a person's account").into());
        }
        let usermod = |args: &[&str]| (sys.run)(USERMOD, &[args, &["--", login]].concat(), None);
        match self.to {
            Turn::Off => {
                match sys.caller {
                    None => return Err("who asks is not known".to_string().into()),
                    Some(uid) if uid == who.uid => {
                        let why = "nobody can switch their own account off";
                        return Err(why.to_string().into());
                    }
                    Some(_) => {}
                }
                for group in ADMIN_GROUPS {
                    self.others_in(group, &who, sys)?;
                }
                usermod(&["-L", "-e", "1"])?;
            }
            Turn::On => {
                let was = self.entry(login, sys)?;
                // usermod refuses to take a lock off nothing.
                if was.locked && !was.password {
                    return Err(Failed::NoPassword);
                }
                usermod(&["-U", "-e", ""])?;
            }
            Turn::NewPassword => {
                if !plain_hash(hash) {
                    return Err("the password's hash is not one".to_string().into());
                }
                let was = self.entry(login, sys)?;
                if !was.locked && !was.expired(sys.today) {
                    return Err(format!("{login} is not switched off").into());
                }
                set_password(login, hash, sys.run)?;
                usermod(&["-e", ""]).map_err(|why| {
                    format!("the password is set, but the account expired: {why}")
                })?;
            }
        }
        let now = self.entry(login, sys)?;
        let off = now.locked && now.expired(sys.today);
        let on = !now.locked && !now.expired(sys.today);
        match self.to {
            Turn::Off if !off => Err(format!("{login} is still switched on").into()),
            Turn::On | Turn::NewPassword if !on => {
                Err(format!("{login} is still switched off").into())
            }
            _ => Ok(()),
        }
    }

    /// `Ok` unless `who` is in the group `name` and nobody else in it can log on.
    fn others_in(&self, name: &str, who: &Account, sys: &System) -> Result<(), String> {
        let told = |e: io::Error| format!("group {name}: {}", why(&e));
        let Some(group) = (sys.group)(name).map_err(told)? else {
            return Ok(());
        };
        if !group.holds(who) {
            return Ok(());
        }
        let mut members = (sys.primary)(group.gid).map_err(told)?;
        members.extend(group.members);
        for login in members.iter().filter(|l| **l != who.name) {
            let person = (sys.account)(login).map_err(told)?;
            if !person.is_some_and(|p| p.uid != who.uid && takes(p.uid, login)) {
                continue;
            }
            let entry = self.entry(login, sys)?;
            if !entry.locked && !entry.expired(sys.today) {
                return Ok(());
            }
        }
        Err(format!("{} is the only administrator", who.name))
    }

    fn entry(&self, login: &str, sys: &System) -> Result<Shadow, String> {
        (sys.shadow)(login)
            .map_err(|e| format!("shadow of {login}: {}", why(&e)))?
            .ok_or_else(|| format!("{login} has no entry in shadow"))
    }
}

fn why(e: &io::Error) -> String {
    crate::why(e)
}

/// The people of `/etc/passwd` whose primary group is `gid`.
fn primary(gid: u32) -> io::Result<Vec<String>> {
    let passwd = std::fs::read_to_string("/etc/passwd")?;
    let gid = gid.to_string();
    let of = |l: &str| {
        let mut f = l.split(':');
        let name = f.next()?;
        (f.nth(2)? == gid).then(|| name.to_string())
    };
    Ok(passwd.lines().filter_map(of).collect())
}

/// The shadow entry of `login`; None when there is none.
pub fn shadow(login: &str) -> io::Result<Option<Shadow>> {
    let name = crate::c_name(login.as_ref())?;
    crate::remote::look_up(
        // SAFETY: `libc::spwd` is a plain C struct; all zeroes is a valid value.
        unsafe { std::mem::zeroed::<libc::spwd>() },
        // SAFETY: getspnam_r writes only through the pointers passed, which point at live locals
        // and `buf`, `buf.len()` bytes long; `name` is NUL-terminated.
        |entry, buf, result| unsafe {
            libc::getspnam_r(
                name.as_ptr(),
                entry,
                buf.as_mut_ptr().cast(),
                buf.len(),
                result,
            )
        },
        |entry| {
            // SAFETY: a found entry's password is NUL-terminated in the live buffer.
            Shadow::of(
                &unsafe { crate::remote::text(entry.sp_pwdp) },
                entry.sp_expire,
            )
        },
    )
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use super::*;
    use crate::Task;

    const HASH: &str = "$y$j9T$aBc./1$dEf";
    const ON: Shadow = Shadow {
        locked: false,
        password: true,
        expires: None,
    };
    const OFF: Shadow = Shadow {
        locked: true,
        password: true,
        expires: Some(1),
    };
    /// Made without a password: locked, and open to keys.
    const BARE: Shadow = Shadow {
        locked: true,
        password: false,
        expires: None,
    };

    fn switch(login: &str, on: bool) -> Switch {
        Switch {
            login: login.into(),
            to: if on { Turn::On } else { Turn::Off },
        }
    }

    fn told(done: Result<(), Failed>) -> String {
        match done {
            Err(Failed::Other(why)) => why,
            done => panic!("{done:?}"),
        }
    }

    /// Runs `c` for the caller 1000 where mia (1001), leo (1002) and ida (1003) have the entries
    /// `shadow`, `wheel` lists the administrators and `works` has the programs make their changes.
    /// A new password's hash is [`HASH`].
    fn run(
        c: &Switch,
        shadow: &[(&str, Shadow)],
        wheel: &[&str],
        caller: Option<u32>,
        works: bool,
    ) -> (Result<(), Failed>, Vec<String>) {
        run_with(HASH, c, shadow, wheel, caller, works)
    }

    fn run_with(
        hash: &str,
        c: &Switch,
        shadow: &[(&str, Shadow)],
        wheel: &[&str],
        caller: Option<u32>,
        works: bool,
    ) -> (Result<(), Failed>, Vec<String>) {
        let entries: RefCell<BTreeMap<String, Shadow>> =
            RefCell::new(shadow.iter().map(|(n, s)| (n.to_string(), *s)).collect());
        let calls = RefCell::new(Vec::new());
        let uid = |name: &str| match name {
            "root" => Some(0),
            "mia" | "MIA" => Some(1001),
            "leo" => Some(1002),
            "ida" => Some(1003),
            _ => None,
        };
        let system = System {
            account: &|name| {
                Ok(uid(name).map(|uid| Account {
                    name: name.to_lowercase(),
                    uid,
                    gid: uid,
                }))
            },
            group: &|name| {
                Ok((name == "wheel").then(|| Group {
                    gid: 998,
                    members: wheel.iter().map(|m| m.to_string()).collect(),
                }))
            },
            primary: &|gid| {
                assert_eq!(gid, 998);
                Ok(Vec::new())
            },
            shadow: &|name| Ok(entries.borrow().get(name).copied()),
            run: &|program, args, stdin| {
                let program = program.rsplit('/').next().unwrap();
                let line = [&[program], args].concat().join(" ");
                calls.borrow_mut().push(line);
                if !works {
                    return Ok(());
                }
                let mut entries = entries.borrow_mut();
                let login = match stdin {
                    Some(line) => line.split_once(':').unwrap().0,
                    None => args.last().unwrap(),
                };
                let e = entries.get_mut(login).unwrap();
                match (program, args) {
                    ("chpasswd", ["-e"]) => {
                        assert_eq!(stdin.unwrap(), format!("{login}:{HASH}\n"));
                        (e.locked, e.password) = (false, true);
                    }
                    ("usermod", ["-L", "-e", "1", "--", _]) => {
                        (e.locked, e.expires) = (true, Some(1));
                    }
                    ("usermod", ["-U", "-e", "", "--", _]) if !e.password => {
                        return Err("a passwordless account".into());
                    }
                    ("usermod", ["-U", "-e", "", "--", _]) => {
                        (e.locked, e.expires) = (false, None);
                    }
                    ("usermod", ["-e", "", "--", _]) => e.expires = None,
                    _ => panic!("{args:?}"),
                }
                Ok(())
            },
            caller,
            today: 20000,
        };
        let done = c.run(hash, &system);
        (done, calls.into_inner())
    }

    #[test]
    fn a_switch_reads_back_from_its_command_line() {
        for to in Turn::ALL {
            let login = "mia".into();
            let c = Switch { login, to };
            assert_eq!(Task::parse(&c.args()), Ok(Task::Switch(c)));
        }
        for bad in [
            &["mia"][..],
            &["-L", "off"],
            &["mia", "OFF"],
            &["mia", "off", "leo"],
        ] {
            let args: Vec<OsString> = std::iter::once(SWITCH)
                .chain(bad.iter().copied())
                .map(Into::into)
                .collect();
            assert!(Task::parse(&args).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn off_locks_the_password_and_expires_the_account_and_on_undoes_both() {
        let (done, calls) = run(&switch("mia", false), &[("mia", ON)], &[], Some(1000), true);
        let line = "usermod -L -e 1 -- mia".to_string();
        assert_eq!((done, calls), (Ok(()), vec![line]));
        let (done, calls) = run(&switch("mia", true), &[("mia", OFF)], &[], Some(1000), true);
        let line = "usermod -U -e  -- mia".to_string();
        assert_eq!((done, calls), (Ok(()), vec![line]));
    }

    #[test]
    fn an_account_without_a_password_is_switched_on_only_with_a_new_one_in_the_same_run() {
        let expired = Shadow {
            expires: Some(1),
            ..BARE
        };
        for was in [BARE, expired] {
            let (done, calls) = run(&switch("mia", true), &[("mia", was)], &[], Some(1000), true);
            assert_eq!((done, calls), (Err(Failed::NoPassword), Vec::new()));
        }
        let c = Switch {
            login: "mia".into(),
            to: Turn::NewPassword,
        };
        for was in [BARE, expired, OFF] {
            let (done, calls) = run(&c, &[("mia", was)], &[], Some(1000), true);
            assert_eq!(done, Ok(()), "{was:?}");
            assert_eq!(calls, ["chpasswd -e", "usermod -e  -- mia"]);
        }
        let (done, calls) = run(&c, &[("mia", ON)], &[], Some(1000), true);
        assert_eq!(told(done), "mia is not switched off");
        assert!(calls.is_empty());
        for bad in ["", "secret", "$y$j9T$a\nroot:x", "$y$j9T$a:0:"] {
            let (done, calls) = run_with(bad, &c, &[("mia", OFF)], &[], Some(1000), true);
            assert_eq!(told(done), "the password's hash is not one", "{bad:?}");
            assert!(calls.is_empty(), "{bad:?}");
        }
    }

    #[test]
    fn a_lock_with_no_password_behind_it_is_told_from_a_locked_password() {
        let of = |field| {
            let s = Shadow::of(field, -1);
            (s.locked, s.password)
        };
        assert_eq!(of("$y$x"), (false, true));
        assert_eq!(of("!$y$x"), (true, true));
        for bare in ["!", "!!", "*", "!*"] {
            assert_eq!(of(bare), (true, false), "{bare}");
        }
        assert_eq!(of(""), (false, false));
        assert_eq!(Shadow::of("", -1).expires, None);
        assert_eq!(Shadow::of("", 0).expires, Some(0));
    }

    #[test]
    fn nobody_switches_off_their_own_account_or_without_pkexec_naming_them() {
        for caller in [Some(1001), None] {
            let (done, calls) = run(&switch("mia", false), &[("mia", ON)], &[], caller, true);
            assert!(done.is_err() && calls.is_empty(), "{caller:?}");
        }
    }

    #[test]
    fn the_last_administrator_who_can_log_on_stays_on() {
        let off = |others: &[(&str, Shadow)], wheel: &[&str]| {
            let entries = [&[("mia", ON), ("root", ON)], others].concat();
            let (done, calls) = run(&switch("mia", false), &entries, wheel, Some(1002), true);
            assert_eq!(done.is_ok(), !calls.is_empty());
            done.is_ok()
        };
        let expired = Shadow {
            expires: Some(19999),
            ..ON
        };
        let locked = Shadow { locked: true, ..ON };
        let later = Shadow {
            expires: Some(20001),
            ..ON
        };
        assert!(off(&[], &["root"]), "a standard account");
        assert!(off(&[("leo", ON)], &["mia", "leo"]));
        assert!(off(&[("leo", later)], &["mia", "leo"]));
        assert!(!off(&[("leo", ON)], &["mia"]), "leo is no administrator");
        assert!(!off(&[], &["mia", "root"]), "root is no person");
        assert!(!off(&[], &["mia", "gone"]));
        for entry in [OFF, expired, locked] {
            assert!(!off(&[("leo", entry)], &["mia", "leo"]), "{entry:?}");
        }
        assert!(off(&[("leo", OFF), ("ida", ON)], &["mia", "leo", "ida"]));
    }

    #[test]
    fn only_a_persons_account_under_its_own_spelling_is_switched() {
        for login in ["root", "MIA", "nobody-here"] {
            for on in [true, false] {
                let c = switch(login, on);
                let (done, calls) = run(&c, &[("mia", ON), ("root", ON)], &[], Some(1000), true);
                assert!(done.is_err() && calls.is_empty(), "{login}");
            }
        }
    }

    #[test]
    fn a_change_that_did_not_take_is_told() {
        for (on, was) in [(false, ON), (true, OFF)] {
            let (done, calls) = run(&switch("mia", on), &[("mia", was)], &[], Some(1000), false);
            assert!(done.is_err(), "on: {on}");
            assert_eq!(calls.len(), 1);
        }
    }
}
