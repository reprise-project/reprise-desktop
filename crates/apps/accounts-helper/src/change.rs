//! What one OK changes about an account that stays switched on, in one run: a run takes one
//! password box, which names every part.

use std::ffi::OsString;

use crate::add::{expire, plain_hash, set_password};
use crate::remote::{self, person};
use crate::switch::{System, entry};
use crate::{login_arg, usage};

pub const SWITCH: &str = "--change";

/// At least one part, made in the order of the fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub login: String,
    /// A new password, whose hash comes on stdin: every user can read a command line.
    pub password: bool,
    /// Ask for a new password at the next log on.
    pub expire: bool,
    /// Whether it may log on from another computer.
    pub remote: Option<bool>,
}

/// The exit code of a run that failed after `made` parts; 2 and pkexec's 126 and 127 mean
/// something else.
pub fn code(made: u8) -> u8 {
    if made == 0 { 1 } else { 3 + made }
}

pub fn made(code: Option<i32>) -> usize {
    match code {
        Some(4) => 1,
        Some(5) => 2,
        _ => 0,
    }
}

impl Change {
    pub fn args(&self) -> [OsString; 5] {
        let remote = match self.remote {
            Some(true) => "remote-on",
            Some(false) => "remote-off",
            None => "keep",
        };
        [
            SWITCH.into(),
            self.login.as_str().into(),
            if self.password { "new-password" } else { "keep" }.into(),
            if self.expire { "expire" } else { "keep" }.into(),
            remote.into(),
        ]
    }

    pub(crate) fn parse(args: &[OsString]) -> Result<Change, String> {
        let [login, password, expire, remote] = args else {
            return Err(usage());
        };
        let set = |arg: &OsString, word| match arg.to_str() {
            Some("keep") => Ok(false),
            Some(a) if a == word => Ok(true),
            _ => Err(format!("{arg:?} is not keep or {word}")),
        };
        let (password, expire) = (set(password, "new-password")?, set(expire, "expire")?);
        let remote = match remote.to_str() {
            Some("keep") => None,
            Some("remote-on") => Some(true),
            Some("remote-off") => Some(false),
            _ => return Err(format!("{remote:?} is not keep, remote-on or remote-off")),
        };
        if !password && !expire && remote.is_none() {
            return Err("there is nothing to change".into());
        }
        Ok(Change { login: login_arg(login)?, password, expire, remote })
    }

    /// The error starts with how many parts were made. A new password would take the lock of a
    /// switched off account away, which the box does not say: only `--switch` may.
    pub fn run(&self, hash: &str, sys: &System) -> Result<(), (u8, String)> {
        let login = self.login.as_str();
        let nothing = |why| (0, why);
        let who = person(sys.account, login).map_err(nothing)?;
        if self.password {
            if !plain_hash(hash) {
                return Err(nothing("the password's hash is not one".into()));
            }
            let was = entry(login, sys).map_err(nothing)?;
            if was.locked && was.password {
                return Err(nothing(format!("the password of {login} is locked")));
            }
            set_password(login, hash, sys.run).map_err(nothing)?;
        }
        let made = u8::from(self.password);
        if self.expire {
            expire(login, sys.run).map_err(|why| (made, why))?;
        }
        let made = made + u8::from(self.expire);
        self.remote.map_or(Ok(()), |on| remote::set(&who, on, sys)).map_err(|why| (made, why))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::Task;
    use crate::remote::{Account, Group};
    use crate::switch::Shadow;

    const HASH: &str = "$y$j9T$aBc./1$dEf";
    const ALL: [&str; 3] = ["chpasswd -e", "chage -d 0 -- mia", "gpasswd -a mia reprise-remote"];

    /// Runs the helper's words after `--change` for mia (1001), whose password is `locked`, and
    /// root. The program `fails` does, the others change what they are asked to.
    fn run_with(
        words: &[&str],
        hash: &str,
        locked: bool,
        fails: &str,
    ) -> (Result<(), (u8, String)>, Vec<String>) {
        let args: Vec<OsString> =
            std::iter::once(&SWITCH).chain(words).map(OsString::from).collect();
        let change = match Task::parse(&args) {
            Ok(Task::Change(change)) => change,
            Ok(task) => panic!("{task:?}"),
            Err(why) => return (Err((0, why)), Vec::new()),
        };
        assert_eq!(change.args(), args[..]);
        let calls = RefCell::new(Vec::new());
        let members = RefCell::new(Vec::new());
        let done = change.run(
            hash,
            &System {
                account: &|name| {
                    let uid = match name {
                        "root" => 0,
                        "service" => 999,
                        "mia" | "MIA" => 1001,
                        "homed" => 60001,
                        _ => return Ok(None),
                    };
                    Ok(Some(Account { name: name.to_lowercase(), uid, gid: uid }))
                },
                group: &|_| Ok(Some(Group { gid: 970, members: members.borrow().clone() })),
                primary: &|_| panic!("no administrator is asked for"),
                shadow: &|_| Ok(Some(Shadow { locked, password: true, expires: None })),
                run: &|program, args, stdin| {
                    let program = program.rsplit('/').next().unwrap();
                    if program == fails {
                        return Err("denied".into());
                    }
                    let given = (program == "chpasswd").then(|| format!("mia:{HASH}\n"));
                    assert_eq!(stdin, given.as_deref(), "{program}");
                    if program == "gpasswd" {
                        members.borrow_mut().push("mia".into());
                    }
                    calls.borrow_mut().push([&[program], args].concat().join(" "));
                    Ok(())
                },
                caller: None,
                today: 20000,
            },
        );
        (done, calls.into_inner())
    }

    fn run(words: &[&str]) -> (Result<(), (u8, String)>, Vec<String>) {
        run_with(words, HASH, false, "")
    }

    #[test]
    fn a_run_makes_the_parts_it_is_given_and_no_other() {
        for (words, calls) in [
            (["mia", "new-password", "expire", "remote-on"], &ALL[..]),
            (["mia", "new-password", "expire", "keep"], &ALL[..2]),
            (["mia", "keep", "expire", "remote-on"], &ALL[1..]),
            (["mia", "keep", "keep", "remote-on"], &ALL[2..]),
            (["mia", "keep", "keep", "remote-off"], &[]),
        ] {
            assert_eq!(run(&words), (Ok(()), calls.iter().map(|c| c.to_string()).collect()));
        }
    }

    #[test]
    fn a_run_that_stops_tells_how_many_parts_it_made() {
        let words = ["mia", "new-password", "expire", "remote-on"];
        for (n, fails) in ["chpasswd", "chage", "gpasswd"].into_iter().enumerate() {
            let (done, calls) = run_with(&words, HASH, false, fails);
            assert_eq!(done, Err((n as u8, "denied".into())), "{fails}");
            assert_eq!(calls, ALL[..n]);
            assert_eq!(made(Some(code(n as u8).into())), n);
        }
        let (done, _) = run_with(&["mia", "keep", "expire", "remote-on"], HASH, false, "gpasswd");
        assert_eq!(done, Err((1, "denied".into())));
        for other in [Some(2), Some(126), Some(127), None] {
            assert_eq!(made(other), 0);
        }
    }

    #[test]
    fn what_the_helper_is_not_for_is_refused_before_any_part() {
        let on = ["new-password", "expire", "remote-on"];
        let nobody = ["nobody-here", "-M", "--root=/tmp", "mia,leo", "mi:a", "mia\n", ""];
        for login in [&["root", "service", "homed", "MIA"], &nobody[..]].concat() {
            let (done, calls) = run(&[&[login], &on[..]].concat());
            assert!(done.is_err() && calls.is_empty(), "{login:?}");
        }
        for words in [
            &["mia"][..],
            &["mia", "keep", "keep", "keep"],
            &["mia", "new-password", "expire"],
            &["mia", "new-password", "expire", "remote-on", "wheel"],
            &["mia", "keep", "keep", "wheel"],
            &["mia", "expire", "new-password", "keep"],
            &["mia", "New-password", "keep", "keep"],
        ] {
            let (done, calls) = run(words);
            assert!(done.is_err() && calls.is_empty(), "{words:?}");
        }
        let all = ["mia", "new-password", "expire", "remote-on"];
        for hash in ["", "secret", "$y$j9T$a\nroot:x", "$y$j9T$a:0:"] {
            let (done, calls) = run_with(&all, hash, false, "");
            assert!(done.is_err() && calls.is_empty(), "{hash:?}");
        }
        let (done, calls) = run_with(&all, HASH, true, "");
        assert_eq!((done, calls), (Err((0, "the password of mia is locked".into())), Vec::new()));
    }
}
