//! Who may log on from another computer: the members of [`REMOTE_GROUP`].

use std::ffi::{CStr, OsStr};
use std::io;

use crate::switch::System;
use crate::{IDS, c_name, plain_login, why};

/// The only group the helper changes.
pub const REMOTE_GROUP: &str = "reprise-remote";

const GPASSWD: &str = "/usr/bin/gpasswd";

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

/// Looks an account up by its login.
pub type Find<'a> = dyn Fn(&str) -> io::Result<Option<Account>> + 'a;

/// Whether the helper changes the account `login` with uid `uid`: a person's, so never root.
pub fn takes(uid: u32, login: &str) -> bool {
    IDS.contains(&uid) && plain_login(login)
}

/// The account `login`, refused unless it is a person's.
pub(crate) fn person(account: &Find, login: &str) -> Result<Account, String> {
    let who = account(login)
        .map_err(|e| format!("login {login}: {}", why(&e)))?
        .ok_or_else(|| format!("there is no account {login}"))?;
    match who.name == login && takes(who.uid, login) {
        true => Ok(who),
        false => Err(format!("{login} is not a person's account")),
    }
}

/// Reads the group again after the change: `gpasswd` cannot take out a member that another source
/// than `/etc/group` lists.
pub(crate) fn set(who: &Account, on: bool, sys: &System) -> Result<(), String> {
    let login = who.name.as_str();
    let read = || {
        (sys.group)(REMOTE_GROUP)
            .map_err(|e| format!("group {REMOTE_GROUP}: {}", why(&e)))?
            .ok_or_else(|| format!("there is no group {REMOTE_GROUP}"))
    };
    let group = read()?;
    if group.holds(who) == on {
        return Ok(());
    }
    if group.gid == who.gid {
        return Err(format!("{REMOTE_GROUP} is the primary group of {login}"));
    }
    (sys.run)(GPASSWD, &[if on { "-a" } else { "-d" }, login, REMOTE_GROUP], None)?;
    if read()?.holds(who) == on {
        return Ok(());
    }
    Err(match on {
        true => format!("{login} is still not in {REMOTE_GROUP}"),
        false => format!("{login} is still in {REMOTE_GROUP}"),
    })
}

/// `call` is a `get*_r` look-up. `copy` runs while the buffer the entry points into is live.
pub(crate) fn look_up<E, T>(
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
        // An nsswitch.conf that names sss while sssd does not run: ENOENT for whom nobody knows.
        if rc != 0 && rc != libc::ENOENT {
            return Err(io::Error::from_raw_os_error(rc));
        }
        return Ok((!result.is_null()).then(|| copy(&entry)));
    }
}

pub fn account(name: &str) -> io::Result<Option<Account>> {
    let name = c_name(OsStr::new(name))?;
    look_up(
        // SAFETY: `libc::passwd` is a plain C struct; all zeroes is a valid value.
        unsafe { std::mem::zeroed::<libc::passwd>() },
        // SAFETY: getpwnam_r writes only through the pointers passed, which point at live
        // locals and `buf`, `buf.len()` bytes long; `name` is NUL-terminated.
        |pwd, buf, result| unsafe {
            libc::getpwnam_r(name.as_ptr(), pwd, buf.as_mut_ptr().cast(), buf.len(), result)
        },
        |pwd| Account {
            // SAFETY: a found entry's name is NUL-terminated in the live buffer.
            name: unsafe { text(pwd.pw_name) },
            uid: pwd.pw_uid,
            gid: pwd.pw_gid,
        },
    )
}

pub fn group(name: &str) -> io::Result<Option<Group>> {
    let name = c_name(OsStr::new(name))?;
    look_up(
        // SAFETY: `libc::group` is a plain C struct; all zeroes is a valid value.
        unsafe { std::mem::zeroed::<libc::group>() },
        // SAFETY: as for getpwnam_r above.
        |grp, buf, result| unsafe {
            libc::getgrnam_r(name.as_ptr(), grp, buf.as_mut_ptr().cast(), buf.len(), result)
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
            Group { gid: grp.gr_gid, members }
        },
    )
}

/// # Safety
/// `p` is null or points at a NUL-terminated string.
pub(crate) unsafe fn text(p: *const libc::c_char) -> String {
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

    /// Lets mia, whose primary group is `gid`, log on or not. `members`: who the group lists, if
    /// there is one. `works`: gpasswd changes that list.
    fn run(
        on: bool,
        gid: u32,
        members: Option<&[&str]>,
        works: bool,
    ) -> (Result<(), String>, Vec<Vec<String>>) {
        let list: RefCell<Vec<String>> =
            RefCell::new(members.into_iter().flatten().map(|m| m.to_string()).collect());
        let calls = RefCell::new(Vec::new());
        let done = set(
            &Account { name: "mia".into(), uid: 1001, gid },
            on,
            &System {
                group: &|name| {
                    assert_eq!(name, "reprise-remote");
                    Ok(members.map(|_| Group { gid: 970, members: list.borrow().clone() }))
                },
                run: &|program, args, stdin| {
                    assert_eq!((program, stdin), ("/usr/bin/gpasswd", None));
                    calls.borrow_mut().push(args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
                    if works {
                        let mut list = list.borrow_mut();
                        list.retain(|m| m != args[1]);
                        if args[0] == "-a" {
                            list.push(args[1].into());
                        }
                    }
                    Ok(())
                },
                ..System::real()
            },
        );
        (done, calls.into_inner())
    }

    #[test]
    fn a_change_goes_to_gpasswd_for_the_one_group() {
        let (done, calls) = run(true, 1001, Some(&["leo"]), true);
        assert_eq!(done, Ok(()));
        assert_eq!(calls, [["-a", "mia", "reprise-remote"]]);
        let (done, calls) = run(false, 1001, Some(&["leo", "mia"]), true);
        assert_eq!(done, Ok(()));
        assert_eq!(calls, [["-d", "mia", "reprise-remote"]]);
    }

    #[test]
    fn what_holds_already_changes_nothing() {
        for (on, members) in [(true, &["mia"][..]), (false, &["leo"][..])] {
            let (done, calls) = run(on, 1001, Some(members), true);
            assert_eq!((done, calls.len()), (Ok(()), 0), "on: {on}");
        }
    }

    #[test]
    fn a_change_that_did_not_take_is_told() {
        for (on, members) in [(true, &[][..]), (false, &["mia"][..])] {
            let (done, calls) = run(on, 1001, Some(members), false);
            assert!(done.is_err(), "on: {on}");
            assert_eq!(calls.len(), 1);
        }
    }

    #[test]
    fn an_account_with_the_group_as_its_primary_one_cannot_be_taken_out() {
        let (done, calls) = run(false, 970, Some(&[]), true);
        assert!(done.is_err() && calls.is_empty());
        let (done, calls) = run(true, 970, Some(&[]), true);
        assert!(done.is_ok() && calls.is_empty());
    }

    #[test]
    fn a_missing_group_is_never_made() {
        let (done, calls) = run(true, 1001, None, true);
        assert_eq!(done, Err("there is no group reprise-remote".into()));
        assert!(calls.is_empty());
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

    #[test]
    fn an_absent_directory_service_finds_nobody_and_a_failed_read_stays_an_error() {
        let read = |rc| look_up((), |_, _, _| rc, |_| ()).map_err(|e| e.raw_os_error());
        assert_eq!(read(libc::ENOENT), Ok(None));
        assert_eq!(read(libc::EIO), Err(Some(libc::EIO)));
    }
}
