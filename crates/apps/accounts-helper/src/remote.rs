//! Whether an account may log on to this computer from another one: its membership of
//! [`REMOTE_GROUP`], which `gpasswd` changes in `/etc/group` and `/etc/gshadow`.

use std::ffi::{CStr, OsStr, OsString};
use std::io;
use std::process::{Command, Stdio};

use crate::{IDS, c_name, plain_login, why};

/// The first argument of a [`LogOn`] run.
pub const SWITCH: &str = "--remote-log-on";

/// The group whose members may log on remotely, the only one the helper changes.
pub const REMOTE_GROUP: &str = "reprise-remote";

const GPASSWD: &str = "/usr/bin/gpasswd";

/// An account of passwd.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
}

/// A group's gid and the members it lists, which leave out accounts it is the primary group of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub gid: u32,
    pub members: Vec<String>,
}

impl Group {
    pub fn holds(&self, a: &Account) -> bool {
        self.gid == a.gid || self.members.contains(&a.name)
    }
}

/// Lets account `login` log on remotely, or not. The group is the helper's own: no caller names
/// one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogOn {
    pub login: String,
    pub on: bool,
}

/// Where a run looks accounts and the group up, and what carries its change out.
pub struct System<'a> {
    pub account: &'a dyn Fn(&str) -> io::Result<Option<Account>>,
    pub group: &'a dyn Fn(&str) -> io::Result<Option<Group>>,
    pub gpasswd: &'a dyn Fn(&[&str]) -> Result<(), String>,
}

impl System<'static> {
    pub fn real() -> System<'static> {
        System {
            account: &account,
            group: &group,
            gpasswd: &gpasswd,
        }
    }
}

/// Whether the helper changes the account `login` with uid `uid`: a person's, so never root.
pub fn takes(uid: u32, login: &str) -> bool {
    IDS.contains(&uid) && plain_login(login)
}

impl LogOn {
    pub fn args(&self) -> [OsString; 3] {
        let on = if self.on { "on" } else { "off" };
        [SWITCH.into(), self.login.as_str().into(), on.into()]
    }

    /// The change `args` (the command line after the switch) gives, else why it is refused.
    pub(crate) fn parse(args: &[OsString]) -> Result<LogOn, String> {
        let [login, on] = args else {
            return Err(crate::usage());
        };
        let on = match on.to_str() {
            Some("on") => true,
            Some("off") => false,
            _ => return Err(format!("{on:?} is not on or off")),
        };
        match login.to_str() {
            Some(l) if plain_login(l) => Ok(LogOn {
                login: l.into(),
                on,
            }),
            _ => Err(format!("login {login:?} is not a plain user name")),
        }
    }

    /// Makes the change unless it holds already, then reads the group again: a member another
    /// source than `/etc/group` lists is one `gpasswd` cannot take out.
    pub fn run(&self, sys: &System) -> Result<(), String> {
        let login = self.login.as_str();
        let found = (sys.account)(login).map_err(|e| format!("login {login}: {}", why(&e)))?;
        let Some(who) = found else {
            return Err(format!("there is no account {login}"));
        };
        if who.name != login || !takes(who.uid, login) {
            return Err(format!("{login} is not a person's account"));
        }
        let read = || {
            (sys.group)(REMOTE_GROUP)
                .map_err(|e| format!("group {REMOTE_GROUP}: {}", why(&e)))?
                .ok_or_else(|| format!("there is no group {REMOTE_GROUP}"))
        };
        let group = read()?;
        if group.holds(&who) == self.on {
            return Ok(());
        }
        if group.gid == who.gid {
            return Err(format!("{REMOTE_GROUP} is the primary group of {login}"));
        }
        (sys.gpasswd)(&[if self.on { "-a" } else { "-d" }, login, REMOTE_GROUP])?;
        if read()?.holds(&who) == self.on {
            return Ok(());
        }
        Err(match self.on {
            true => format!("{login} is still not in {REMOTE_GROUP}"),
            false => format!("{login} is still in {REMOTE_GROUP}"),
        })
    }
}

fn gpasswd(args: &[&str]) -> Result<(), String> {
    let out = Command::new(GPASSWD)
        .args(args)
        .env_clear()
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()
        .map_err(|e| format!("{GPASSWD}: {}", why(&e)))?;
    if out.status.success() {
        return Ok(());
    }
    let told = String::from_utf8_lossy(&out.stderr);
    match told.trim() {
        "" => Err(format!("{GPASSWD}: {}", out.status)),
        told => Err(told.to_string()),
    }
}

/// Runs a `get*_r` look-up on `entry`, growing its buffer while it reports `ERANGE`; `copy` takes
/// a found entry out while the buffer it points into is live.
fn look_up<E, T>(
    mut entry: E,
    call: impl Fn(&mut E, &mut [u8], &mut *mut E) -> libc::c_int,
    copy: impl Fn(&E) -> T,
) -> io::Result<Option<T>> {
    let mut buf = vec![0u8; 1024];
    loop {
        let mut result: *mut E = std::ptr::null_mut();
        let rc = call(&mut entry, &mut buf, &mut result);
        if rc == libc::ERANGE && buf.len() < 1 << 20 {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc));
        }
        return Ok((!result.is_null()).then(|| copy(&entry)));
    }
}

/// The passwd entry of `name`; None when there is none.
pub fn account(name: &str) -> io::Result<Option<Account>> {
    let name = c_name(OsStr::new(name))?;
    look_up(
        // SAFETY: `libc::passwd` is a plain C struct; all zeroes is a valid value.
        unsafe { std::mem::zeroed::<libc::passwd>() },
        // SAFETY: getpwnam_r writes only through the pointers passed, which point at live
        // locals and `buf`, `buf.len()` bytes long; `name` is NUL-terminated.
        |pwd, buf, result| unsafe {
            libc::getpwnam_r(
                name.as_ptr(),
                pwd,
                buf.as_mut_ptr().cast(),
                buf.len(),
                result,
            )
        },
        |pwd| Account {
            // SAFETY: a found entry's name is NUL-terminated in the live buffer.
            name: unsafe { text(pwd.pw_name) },
            uid: pwd.pw_uid,
            gid: pwd.pw_gid,
        },
    )
}

/// The group `name`; None when there is none.
pub fn group(name: &str) -> io::Result<Option<Group>> {
    let name = c_name(OsStr::new(name))?;
    look_up(
        // SAFETY: `libc::group` is a plain C struct; all zeroes is a valid value.
        unsafe { std::mem::zeroed::<libc::group>() },
        // SAFETY: as for getpwnam_r above.
        |grp, buf, result| unsafe {
            libc::getgrnam_r(
                name.as_ptr(),
                grp,
                buf.as_mut_ptr().cast(),
                buf.len(),
                result,
            )
        },
        |grp| {
            let mut members = Vec::new();
            let mut at = grp.gr_mem;
            // SAFETY: a found entry's `gr_mem` is a null-ended array of NUL-terminated names in
            // the live buffer, and `at` stops at its null.
            unsafe {
                while !at.is_null() && !(*at).is_null() {
                    members.push(text(*at));
                    at = at.add(1);
                }
            }
            Group {
                gid: grp.gr_gid,
                members,
            }
        },
    )
}

/// # Safety
/// `p` is null or points at a NUL-terminated string.
unsafe fn text(p: *const libc::c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: the caller's promise.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::Task;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(Into::into).collect()
    }

    fn change(login: &str, on: bool) -> LogOn {
        LogOn {
            login: login.into(),
            on,
        }
    }

    /// Runs `c` where passwd has `uid` and `gid` for "mia" and the group, gid 970, lists
    /// `members`; `works` has gpasswd change that list. Gives the outcome and gpasswd's calls.
    fn run(
        c: &LogOn,
        (uid, gid): (u32, u32),
        members: &[&str],
        works: bool,
    ) -> (Result<(), String>, Vec<Vec<String>>) {
        let list: RefCell<Vec<String>> =
            RefCell::new(members.iter().map(|m| m.to_string()).collect());
        let calls = RefCell::new(Vec::new());
        let done = c.run(&System {
            account: &|name| {
                Ok((name.eq_ignore_ascii_case("mia")).then(|| Account {
                    name: "mia".into(),
                    uid,
                    gid,
                }))
            },
            group: &|name| {
                assert_eq!(name, "reprise-remote");
                Ok(Some(Group {
                    gid: 970,
                    members: list.borrow().clone(),
                }))
            },
            gpasswd: &|args| {
                calls
                    .borrow_mut()
                    .push(args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
                if works {
                    let mut list = list.borrow_mut();
                    list.retain(|m| m != args[1]);
                    if args[0] == "-a" {
                        list.push(args[1].into());
                    }
                }
                Ok(())
            },
        });
        (done, calls.into_inner())
    }

    #[test]
    fn a_change_reads_back_from_its_command_line() {
        for on in [true, false] {
            let c = change("mia", on);
            assert_eq!(Task::parse(&c.args()), Ok(Task::RemoteLogOn(c)));
        }
    }

    #[test]
    fn anything_but_one_plain_login_and_on_or_off_is_refused() {
        for args in [
            &[SWITCH][..],
            &[SWITCH, "mia"],
            &[SWITCH, "mia", "on", "wheel"],
            &[SWITCH, "mia", "wheel"],
            &[SWITCH, "mia", "ON"],
            &[SWITCH, "mia", ""],
            &[SWITCH, "", "on"],
            &[SWITCH, "-M", "on"],
            &[SWITCH, "--root=/tmp", "on"],
            &[SWITCH, "mia,leo", "on"],
            &[SWITCH, "mia leo", "on"],
            &[SWITCH, "mia\n", "on"],
            &[SWITCH, "mi:a", "on"],
        ] {
            assert!(Task::parse(&os(args)).is_err(), "{args:?}");
        }
    }

    #[test]
    fn a_change_goes_to_gpasswd_for_the_one_group() {
        let (done, calls) = run(&change("mia", true), (1001, 1001), &["leo"], true);
        assert_eq!(done, Ok(()));
        assert_eq!(calls, [["-a", "mia", "reprise-remote"]]);
        let (done, calls) = run(&change("mia", false), (1001, 1001), &["leo", "mia"], true);
        assert_eq!(done, Ok(()));
        assert_eq!(calls, [["-d", "mia", "reprise-remote"]]);
    }

    #[test]
    fn what_holds_already_changes_nothing() {
        for (on, members) in [(true, &["mia"][..]), (false, &["leo"][..])] {
            let (done, calls) = run(&change("mia", on), (1001, 1001), members, true);
            assert_eq!((done, calls.len()), (Ok(()), 0), "on: {on}");
        }
    }

    #[test]
    fn only_a_persons_account_under_its_own_spelling_is_changed() {
        for uid in [0, 999, 60000, 65534] {
            for on in [true, false] {
                let (done, calls) = run(&change("mia", on), (uid, 1001), &["mia"], true);
                assert!(done.is_err() && calls.is_empty(), "uid {uid}, on: {on}");
            }
        }
        for login in ["MIA", "nobody-here"] {
            let (done, calls) = run(&change(login, true), (1001, 1001), &[], true);
            assert!(done.is_err() && calls.is_empty(), "{login}");
        }
    }

    #[test]
    fn a_change_that_did_not_take_is_told() {
        for (on, members) in [(true, &[][..]), (false, &["mia"][..])] {
            let (done, calls) = run(&change("mia", on), (1001, 1001), members, false);
            assert!(done.is_err(), "on: {on}");
            assert_eq!(calls.len(), 1);
        }
    }

    #[test]
    fn an_account_with_the_group_as_its_primary_one_cannot_be_taken_out() {
        let (done, calls) = run(&change("mia", false), (1001, 970), &[], true);
        assert!(done.is_err() && calls.is_empty());
        let (done, calls) = run(&change("mia", true), (1001, 970), &[], true);
        assert!(done.is_ok() && calls.is_empty());
    }

    #[test]
    fn a_missing_group_is_never_made() {
        let c = change("mia", true);
        let done = c.run(&System {
            account: &|_| {
                Ok(Some(Account {
                    name: "mia".into(),
                    uid: 1001,
                    gid: 1001,
                }))
            },
            group: &|_| Ok(None),
            gpasswd: &|_| panic!("nothing to change"),
        });
        assert_eq!(done, Err("there is no group reprise-remote".into()));
    }

    #[test]
    fn root_and_its_group_are_read_from_this_computers_database() {
        let root = account("root").unwrap().expect("root has an entry");
        assert_eq!((root.name.as_str(), root.uid), ("root", 0));
        let group = group("root").unwrap().expect("root has a group");
        assert!(group.holds(&root));
        assert!(account("no-such-user-for-reprise").unwrap().is_none());
        assert!(super::group("no-such-group-for-reprise").unwrap().is_none());
    }
}
