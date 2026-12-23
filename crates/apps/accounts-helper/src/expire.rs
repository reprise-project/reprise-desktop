//! Asking an account for a new password at its next log on; it keeps the one it has until then.
//! AccountsService has no call that does this without setting a password.

use std::ffi::OsString;
use std::io;

use crate::add::{Run, expire};
use crate::remote::{Account, takes};
use crate::{plain_login, why};

/// The first argument of an [`Expire`] run.
pub const SWITCH: &str = "--expire";

/// Has PAM ask the account `login` for a new password once the one it has was typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expire {
    pub login: String,
}

impl Expire {
    pub fn args(&self) -> [OsString; 2] {
        [SWITCH.into(), self.login.as_str().into()]
    }

    /// The account `args` (the command line after the switch) gives, else why it is refused.
    pub(crate) fn parse(args: &[OsString]) -> Result<Expire, String> {
        let [login] = args else {
            return Err(crate::usage());
        };
        match login.to_str() {
            Some(l) if plain_login(l) => Ok(Expire { login: l.into() }),
            _ => Err(format!("login {login:?} is not a plain user name")),
        }
    }

    pub fn run(
        &self,
        account: &dyn Fn(&str) -> io::Result<Option<Account>>,
        run: &Run,
    ) -> Result<(), String> {
        let login = self.login.as_str();
        match account(login).map_err(|e| format!("login {login}: {}", why(&e)))? {
            None => Err(format!("there is no account {login}")),
            Some(a) if a.name != login || !takes(a.uid, login) => {
                Err(format!("{login} is not a person's account"))
            }
            Some(_) => expire(login, run),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Task;

    #[test]
    fn only_a_person_s_account_is_asked_for_a_new_password() {
        let ran = std::cell::RefCell::new(Vec::new());
        let ask = |login: &str| {
            let args = Expire {
                login: login.into(),
            }
            .args();
            let Ok(Task::Expire(e)) = Task::parse(&args) else {
                return Err(format!("{login:?} is refused"));
            };
            e.run(
                &|name| {
                    let uid = match name {
                        "root" => 0,
                        "mia" | "MIA" => 1001,
                        _ => return Ok(None),
                    };
                    let name = name.to_lowercase();
                    Ok(Some(Account {
                        name,
                        uid,
                        gid: uid,
                    }))
                },
                &|program, args, stdin| {
                    assert_eq!(stdin, None);
                    ran.borrow_mut()
                        .push(format!("{program} {}", args.join(" ")));
                    Ok(())
                },
            )
        };
        for bad in ["root", "MIA", "nobody-here", "-mia", "mia:0", ""] {
            assert!(ask(bad).is_err(), "{bad:?}");
        }
        assert!(ran.borrow().is_empty());
        assert_eq!(ask("mia"), Ok(()));
        assert_eq!(ran.into_inner(), ["/usr/bin/chage -d 0 -- mia"]);
        for line in [&[SWITCH][..], &[SWITCH, "mia", "leo"]] {
            let line: Vec<OsString> = line.iter().map(Into::into).collect();
            assert!(Task::parse(&line).is_err(), "{line:?}");
        }
    }
}
