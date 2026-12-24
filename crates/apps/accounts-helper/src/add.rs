//! Making an account: under a number never given out before ([`numbers`](crate::numbers)), which
//! AccountsService's own call has no way to ask for.

use std::ffi::OsString;
use std::io;
use std::path::Path;

use crate::plain_login;
use crate::remote::Account;

/// The first argument of an [`Add`] run.
pub const SWITCH: &str = "--add";

const USERADD: &str = "/usr/sbin/useradd";
/// Debian's front of useradd, which knows the shell, home and groups Debian gives a person.
const ADDUSER: &str = "/usr/sbin/adduser";
/// Only Debian's adduser has it; another distribution's `adduser` is a link to useradd.
const ADDUSER_CONF: &str = "/etc/adduser.conf";
const USERADD_CONF: &str = "/etc/default/useradd";
const USERDEL: &str = "/usr/sbin/userdel";
const CHPASSWD: &str = "/usr/sbin/chpasswd";
const CHAGE: &str = "/usr/bin/chage";
const BUSCTL: &str = "/usr/bin/busctl";

const NAME_MAX: usize = 256;
/// The longest password hash taken, in bytes; crypt(3) gives at most 384.
const HASH_MAX: usize = 384;

/// Makes the account `login`. Its password's hash comes on stdin: every user can read a command
/// line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Add {
    pub login: String,
    pub admin: bool,
    /// Ask for a new password at the first log on.
    pub expire: bool,
    pub full_name: String,
}

/// How far an [`Add`] got before it failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reached {
    /// No account was made.
    Nothing,
    /// No account was made, because something is at the path of its home already.
    HomeThere,
    /// The account has no password.
    Made,
    /// The account has its password, and asks for no new one.
    Password,
    /// All but its type: it is a standard account.
    Standard,
    /// The account has no password and must have none: it has no home of its own, and could not be
    /// removed again.
    NoHome,
}

impl Reached {
    const ALL: [Reached; 6] = [
        Reached::Nothing,
        Reached::HomeThere,
        Reached::Made,
        Reached::Password,
        Reached::Standard,
        Reached::NoHome,
    ];

    /// The exit code that tells it; 2 and pkexec's 126 and 127 mean something else.
    pub fn code(self) -> u8 {
        match self {
            Reached::Nothing => 1,
            Reached::Made => 4,
            Reached::Password => 5,
            Reached::Standard => 6,
            Reached::HomeThere => 7,
            Reached::NoHome => 8,
        }
    }

    pub fn of_code(code: i32) -> Option<Reached> {
        (Reached::ALL.into_iter()).find(|r| i32::from(r.code()) == code)
    }
}

/// Runs a program with these arguments and this standard input.
pub type Run<'a> = dyn Fn(&str, &[&str], Option<&str>) -> Result<(), String> + 'a;

/// What is at a path, no link followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct There {
    pub folder: bool,
    pub uid: u32,
}

/// What is at `path`; None when nothing is.
pub fn there(path: &Path) -> io::Result<Option<There>> {
    use std::os::unix::fs::MetadataExt;
    match std::fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(There {
            folder: m.is_dir(),
            uid: m.uid(),
        })),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// What a run looks things up in and changes them through.
pub struct System<'a> {
    pub account: &'a dyn Fn(&str) -> io::Result<Option<Account>>,
    /// [`there`].
    pub there: &'a dyn Fn(&Path) -> io::Result<Option<There>>,
    /// [`PRINTS`](crate::PRINTS).
    pub prints: &'a Path,
    /// The new account's number.
    pub number: &'a dyn Fn() -> Result<u32, String>,
    pub run: &'a Run<'a>,
    pub debian: bool,
    /// The folder homes are made in, as [`base`] gives it.
    pub base: String,
}

/// Whether accounts are made by Debian's adduser here.
pub fn debian() -> bool {
    Path::new(ADDUSER_CONF).is_file()
}

/// The folder new homes go in, which the settings of the program that makes the account name.
pub fn base(debian: bool) -> Result<String, String> {
    let (conf, key) = match debian {
        true => (ADDUSER_CONF, "DHOME"),
        false => (USERADD_CONF, "HOME"),
    };
    match std::fs::read(conf) {
        Ok(text) => Ok(base_in(&String::from_utf8_lossy(&text), key)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(base_in("", key)),
        Err(e) => Err(format!("{conf}: {}", crate::why(&e))),
    }
}

/// The plain absolute path the last `key=` line of `text` sets, else `/home`, which both programs
/// use when none does.
fn base_in(text: &str, key: &str) -> String {
    text.lines()
        .filter_map(|l| {
            let set = l.trim().strip_prefix(key)?.trim_start().strip_prefix('=')?;
            let set = set.trim().trim_matches(['"', '\'']).trim_end_matches('/');
            crate::plain_path(Path::new(set)).map(|_| set.to_string())
        })
        .next_back()
        .unwrap_or_else(|| "/home".into())
}

impl Add {
    pub fn args(&self) -> [OsString; 5] {
        [
            SWITCH.into(),
            self.login.as_str().into(),
            if self.admin { "admin" } else { "standard" }.into(),
            if self.expire { "expire" } else { "keep" }.into(),
            self.full_name.as_str().into(),
        ]
    }

    /// The account `args` (the command line after the switch) gives, else why it is refused.
    pub(crate) fn parse(args: &[OsString]) -> Result<Add, String> {
        let [login, kind, password, full_name] = args else {
            return Err(crate::usage());
        };
        let login = (login.to_str().filter(|l| plain_login(l)))
            .ok_or_else(|| format!("login {login:?} is not a plain user name"))?;
        let admin = match kind.to_str() {
            Some("admin") => true,
            Some("standard") => false,
            _ => return Err(format!("{kind:?} is not standard or admin")),
        };
        let expire = match password.to_str() {
            Some("expire") => true,
            Some("keep") => false,
            _ => return Err(format!("{password:?} is not keep or expire")),
        };
        let full_name = (full_name.to_str().filter(|n| plain_name(n)))
            .ok_or_else(|| format!("{full_name:?} is not a full name passwd can hold"))?;
        Ok(Add {
            login: login.into(),
            admin,
            expire,
            full_name: full_name.into(),
        })
    }

    /// Makes the account, gives it the password `hash` hashes, and makes it an administrator
    /// last, so none has a password it was asked to change first. Both programs take a home that is
    /// there already as it is, and its owner could write what the account runs: the path is looked
    /// at before, and again after for one made in between by who may write the folder of homes. A
    /// program that ended well but left no home met one that was taken away again.
    pub fn run(&self, hash: &str, sys: &System) -> Result<(), (Reached, String)> {
        let nothing = |why| (Reached::Nothing, why);
        if !plain_hash(hash) {
            return Err(nothing("the password's hash is not one".into()));
        }
        let login = self.login.as_str();
        let found = |e: io::Error| nothing(format!("login {login}: {}", crate::why(&e)));
        if (sys.account)(login).map_err(found)?.is_some() {
            return Err(nothing(format!("there is an account {login} already")));
        }
        let home = format!("{}/{login}", sys.base);
        let look = || (sys.there)(Path::new(&home));
        let home_there = || (Reached::HomeThere, format!("{home:?} is there already"));
        match look() {
            Ok(None) => {}
            Ok(Some(_)) => return Err(home_there()),
            Err(e) => return Err(nothing(format!("{home:?}: {}", crate::why(&e)))),
        }
        crate::remove_prints(sys.prints, login).map_err(nothing)?;
        let uid = (sys.number)().map_err(nothing)?;
        let number = uid.to_string();
        // adduser takes a name in a word of its own that starts with a dash as an option.
        let comment = format!("--comment={}", self.full_name);
        let (program, args) = match sys.debian {
            true => (
                ADDUSER,
                vec![
                    "--quiet",
                    // --disabled-login would make the shell nologin.
                    "--disabled-password",
                    "--uid",
                    &number,
                    "--home",
                    &home,
                    &comment,
                ],
            ),
            false => (
                USERADD,
                vec!["-m", "-u", &number, "-d", &home, "-c", &self.full_name],
            ),
        };
        let args = [&args[..], &["--", login]].concat();
        let ran = (sys.run)(program, &args, None);
        // useradd writes the account first and may fail on its home after that.
        let is_there =
            (sys.account)(login).map(|a| a.is_some_and(|a| a.uid == uid && a.name == login));
        let its_own = There { folder: true, uid };
        if matches!(is_there, Ok(true)) {
            let not_safe = match look() {
                Ok(Some(found)) if found == its_own => None,
                Ok(None) if ran.is_err() => None,
                Ok(None) => Some(nothing(format!("{home:?} was not made"))),
                Ok(Some(_)) | Err(_) => Some(home_there()),
            };
            if let Some(refused) = not_safe {
                return Err(match (sys.run)(USERDEL, &["--", login], None) {
                    Ok(()) => refused,
                    Err(why) => (Reached::NoHome, format!("{home:?} is not its own. {why}")),
                });
            }
        }
        match (ran, is_there) {
            (Ok(()), Ok(true)) => {}
            (Ok(()), Ok(false)) => {
                return Err(nothing(format!("{login} was not made as account {uid}")));
            }
            (Err(why), Ok(true)) => return Err((Reached::Made, why)),
            (Err(why), _) => return Err(nothing(why)),
            (Ok(()), Err(e)) => {
                let why = format!("login {login}: {}", crate::why(&e));
                return Err((Reached::Made, why));
            }
        }
        set_password(login, hash, sys.run).map_err(|why| (Reached::Made, why))?;
        if self.expire {
            expire(login, sys.run).map_err(|why| (Reached::Password, why))?;
        }
        if self.admin {
            make_admin(login, uid, sys.run).map_err(|why| (Reached::Standard, why))?;
        }
        Ok(())
    }
}

/// Gives the account the password `hash` hashes, which [`plain_hash`] takes, and takes a lock off
/// it.
pub(crate) fn set_password(login: &str, hash: &str, run: &Run) -> Result<(), String> {
    run(CHPASSWD, &["-e"], Some(&format!("{login}:{hash}\n")))
}

/// The account keeps its password, and PAM asks for a new one once it is typed.
pub(crate) fn expire(login: &str, run: &Run) -> Result<(), String> {
    run(CHAGE, &["-d", "0", "--", login], None)
}

/// Has AccountsService make the account an administrator: which groups that takes is set when it
/// is built. It lets root ask.
fn make_admin(login: &str, uid: u32, run: &Run) -> Result<(), String> {
    const ACCOUNTS: &str = "org.freedesktop.Accounts";
    const PATH: &str = "/org/freedesktop/Accounts";
    // Its object for an account exists only once the account was asked for.
    let find = ["--system", "call", ACCOUNTS, PATH, ACCOUNTS];
    run(
        BUSCTL,
        &[&find[..], &["FindUserByName", "s", login]].concat(),
        None,
    )?;
    let user = format!("{PATH}/User{uid}");
    let set = [
        "--system",
        "call",
        ACCOUNTS,
        &user,
        "org.freedesktop.Accounts.User",
    ];
    run(
        BUSCTL,
        &[&set[..], &["SetAccountType", "i", "1"]].concat(),
        None,
    )
}

/// Whether passwd's comment field takes `name` as a full name.
fn plain_name(name: &str) -> bool {
    name.len() <= NAME_MAX && !name.chars().any(|c| c.is_control() || c == ':' || c == ',')
}

/// Whether `hash` is what crypt(3) gives, which neither ends its field in shadow nor its line.
pub(crate) fn plain_hash(hash: &str) -> bool {
    hash.len() > 4
        && hash.len() <= HASH_MAX
        && hash.starts_with('$')
        && (hash.bytes()).all(|b| b.is_ascii_alphanumeric() || b"$./=,-_+".contains(&b))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::Task;

    const HASH: &str = "$y$j9T$aBc./1$dEf";

    fn mia(admin: bool, expire: bool) -> Add {
        Add {
            login: "mia".into(),
            admin,
            expire,
            full_name: "Mia Long".into(),
        }
    }

    type Ran = Vec<(String, Vec<String>, Option<String>)>;

    const NO_BASE: &str = "/no-such-folder-of-homes";

    /// Runs `add` where the number is 1007 and passwd has "mia" when `there`, or once the account
    /// is made; `fails` is the program that fails. Gives the outcome and what ran.
    fn run(
        add: &Add,
        hash: &str,
        (there, debian): (bool, bool),
        fails: &str,
    ) -> (Result<(), (Reached, String)>, Ran) {
        run_in(NO_BASE, add, hash, (there, debian), (fails, false))
    }

    /// [`run`] with the homes in `base`, where the program that fails has made the account before
    /// when `made_it`.
    fn run_in(
        base: &str,
        add: &Add,
        hash: &str,
        (there, debian): (bool, bool),
        fails: (&str, bool),
    ) -> (Result<(), (Reached, String)>, Ran) {
        let own = There {
            folder: true,
            uid: 1007,
        };
        run_with(base, add, hash, (there, debian), fails, Some(own))
    }

    /// [`run_in`] that finds `home` at the new account's home once it is made.
    fn run_with(
        base: &str,
        add: &Add,
        hash: &str,
        (there, debian): (bool, bool),
        (fails, made_it): (&str, bool),
        home: Option<There>,
    ) -> (Result<(), (Reached, String)>, Ran) {
        let ran: RefCell<Ran> = RefCell::default();
        let made = std::cell::Cell::new(there);
        let done = add.run(
            hash,
            &System {
                account: &|name| {
                    Ok(made.get().then(|| Account {
                        name: name.into(),
                        uid: 1007,
                        gid: 1007,
                    }))
                },
                there: &|path| match made.get() {
                    true => Ok(home),
                    false => super::there(path),
                },
                prints: Path::new(NO_BASE),
                number: &|| Ok(1007),
                run: &|program, args, stdin| {
                    if program.ends_with(fails) && !fails.is_empty() {
                        made.set(made.get() || made_it);
                        return Err("failed".into());
                    }
                    made.set(true);
                    ran.borrow_mut().push((
                        program.into(),
                        args.iter().map(|a| a.to_string()).collect(),
                        stdin.map(Into::into),
                    ));
                    Ok(())
                },
                debian,
                base: base.into(),
            },
        );
        (done, ran.into_inner())
    }

    fn line(ran: &(String, Vec<String>, Option<String>)) -> String {
        format!("{} {}", ran.0, ran.1.join(" "))
    }

    #[test]
    fn an_account_reads_back_from_its_command_line() {
        for (admin, expire) in [(false, false), (true, false), (false, true), (true, true)] {
            let add = mia(admin, expire);
            assert_eq!(Task::parse(&add.args()), Ok(Task::Add(add)));
        }
        let unnamed = Add {
            full_name: String::new(),
            ..mia(false, false)
        };
        assert_eq!(Task::parse(&unnamed.args()), Ok(Task::Add(unnamed)));
    }

    #[test]
    fn odd_logins_names_and_words_are_refused() {
        for args in [
            &["mia", "standard", "keep"][..],
            &["mia", "standard", "keep", "Mia", "wheel"],
            &["", "standard", "keep", "Mia"],
            &["-R/tmp", "standard", "keep", "Mia"],
            &["mia:0", "standard", "keep", "Mia"],
            &["mia", "wheel", "keep", "Mia"],
            &["mia", "standard", "", "Mia"],
            &["mia", "standard", "keep", "Mia:0:0"],
            &["mia", "standard", "keep", "Mia\nroot2::0:0::/:/bin/sh"],
            &["mia", "standard", "keep", "Mia,room"],
        ] {
            let args: Vec<OsString> = std::iter::once(SWITCH)
                .chain(args.iter().copied())
                .map(Into::into)
                .collect();
            assert!(Task::parse(&args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn an_account_is_made_under_the_number_given_with_its_hash_on_stdin() {
        let (done, ran) = run(&mia(false, true), HASH, (false, false), "");
        assert_eq!(done, Ok(()));
        let lines: Vec<_> = ran.iter().map(line).collect();
        assert_eq!(
            lines,
            [
                "/usr/sbin/useradd -m -u 1007 -d /no-such-folder-of-homes/mia -c Mia Long -- mia",
                "/usr/sbin/chpasswd -e",
                "/usr/bin/chage -d 0 -- mia",
            ]
        );
        assert_eq!(ran[1].2.as_deref(), Some("mia:$y$j9T$aBc./1$dEf\n"));
        assert!(!lines.concat().contains(HASH), "no command line has it");
    }

    #[test]
    fn debian_s_own_program_makes_the_account_where_it_is() {
        let (done, ran) = run(&mia(false, false), HASH, (false, true), "");
        assert_eq!(done, Ok(()));
        assert_eq!(
            line(&ran[0]),
            "/usr/sbin/adduser --quiet --disabled-password --uid 1007 --home \
             /no-such-folder-of-homes/mia --comment=Mia Long -- mia"
        );
    }

    #[test]
    fn a_full_name_is_never_an_option_of_debian_s_program() {
        for name in ["--ingroup=sudo", "-x", "--", ""] {
            let add = Add {
                full_name: name.into(),
                ..mia(false, false)
            };
            let (done, ran) = run(&add, HASH, (false, true), "");
            assert_eq!(done, Ok(()));
            let words = &ran[0].1;
            let own = format!("--comment={name}");
            assert_eq!(words.iter().filter(|w| **w == own).count(), 1, "{words:?}");
            assert_eq!(words[words.len() - 2..], ["--", "mia"]);
            let alone = words[..words.len() - 2].iter().any(|w| w == name);
            assert!(!alone, "{words:?}");
        }
    }

    #[test]
    fn an_administrator_is_made_one_by_accountsservice_last() {
        let (done, ran) = run(&mia(true, true), HASH, (false, false), "");
        assert_eq!(done, Ok(()));
        let last = line(ran.last().unwrap());
        assert!(
            last.ends_with("/User1007 org.freedesktop.Accounts.User SetAccountType i 1"),
            "{last}"
        );
        let (_, ran) = run(&mia(false, true), HASH, (false, false), "");
        assert!(!ran.iter().any(|r| r.0 == BUSCTL), "{ran:?}");
    }

    #[test]
    fn a_name_in_use_or_a_hash_that_is_none_changes_nothing() {
        let (done, ran) = run(&mia(false, false), HASH, (true, false), "");
        assert_eq!(done.unwrap_err().0, Reached::Nothing);
        assert!(ran.is_empty());
        for bad in [
            "",
            "$y$",
            "secret",
            "!",
            "$y$j9T$a:0:",
            "$y$j9T$a\nroot:x",
            "$y$j9T$a b",
            &format!("$y${}", "a".repeat(HASH_MAX)),
        ] {
            let (done, ran) = run(&mia(false, false), bad, (false, false), "");
            assert_eq!(done.unwrap_err().0, Reached::Nothing, "{bad:?}");
            assert!(ran.is_empty(), "{bad:?}");
        }
    }

    #[test]
    fn a_home_that_is_there_already_refuses_the_account_before_it_is_made() {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().to_str().unwrap();
        let home = d.path().join("mia");
        let add = |debian| run_in(base, &mia(true, true), HASH, (false, debian), ("", false));
        let refused = || {
            for debian in [false, true] {
                let (done, ran) = add(debian);
                let (reached, why) = done.unwrap_err();
                assert_eq!(reached, Reached::HomeThere);
                assert_eq!(why, format!("{home:?} is there already"));
                assert!(ran.is_empty(), "{ran:?}");
            }
        };
        std::fs::create_dir(&home).unwrap();
        refused();
        std::fs::remove_dir(&home).unwrap();
        std::fs::write(&home, "").unwrap();
        refused();
        std::fs::remove_file(&home).unwrap();
        std::os::unix::fs::symlink("/no-such-target", &home).unwrap();
        refused();
        std::fs::remove_file(&home).unwrap();
        assert_eq!(add(false).0, Ok(()));
        // A folder of homes that cannot be looked in tells nothing of what is there.
        let file = d.path().join("file");
        std::fs::write(&file, "").unwrap();
        let base = file.to_str().unwrap();
        let (done, ran) = run_in(base, &mia(false, false), HASH, (false, false), ("", false));
        assert_eq!(done.unwrap_err().0, Reached::Nothing);
        assert!(ran.is_empty());
    }

    #[test]
    fn an_account_whose_home_somebody_made_meanwhile_is_removed_again() {
        let mallory = There {
            folder: true,
            uid: 1003,
        };
        let link = There {
            folder: false,
            uid: 1007,
        };
        for debian in [false, true] {
            for found in [mallory, link] {
                let at = (false, debian);
                let run = |fails| {
                    run_with(
                        NO_BASE,
                        &mia(true, true),
                        HASH,
                        at,
                        (fails, true),
                        Some(found),
                    )
                };
                let (done, ran) = run("");
                assert_eq!(done.unwrap_err().0, Reached::HomeThere, "{found:?}");
                let lines: Vec<_> = ran.iter().map(line).collect();
                assert_eq!(lines.len(), 2, "no password, no type: {lines:?}");
                assert_eq!(lines[1], "/usr/sbin/userdel -- mia", "its home stays");
                let (reached, why) = run("userdel").0.unwrap_err();
                assert_eq!(reached, Reached::NoHome);
                assert!(why.contains("is not its own"), "{why}");
                let (done, _) = run("useradd");
                assert_eq!(done.unwrap_err().0, Reached::HomeThere, "{found:?}");
            }
        }
    }

    #[test]
    fn an_account_made_without_a_home_is_removed_again() {
        for debian in [false, true] {
            let run = |fails| {
                let (add, at) = (mia(true, true), (false, debian));
                run_with(NO_BASE, &add, HASH, at, (fails, true), None)
            };
            let (done, ran) = run("");
            let (reached, why) = done.unwrap_err();
            assert_eq!(reached, Reached::Nothing);
            assert_eq!(why, "\"/no-such-folder-of-homes/mia\" was not made");
            let lines: Vec<_> = ran.iter().map(line).collect();
            assert_eq!(lines.len(), 2, "no password, no type: {lines:?}");
            assert_eq!(lines[1], "/usr/sbin/userdel -- mia");
            assert_eq!(run("userdel").0.unwrap_err().0, Reached::NoHome);
        }
        let at = (false, false);
        let failed = ("useradd", true);
        let (done, ran) = run_with(NO_BASE, &mia(true, true), HASH, at, failed, None);
        assert_eq!(done, Err((Reached::Made, "failed".into())));
        assert!(ran.is_empty(), "no password: {ran:?}");
    }

    #[test]
    fn fingerprints_left_under_the_name_go_before_the_account_is_made() {
        let d = tempfile::tempdir().unwrap();
        let (mia_s, leo_s) = (d.path().join("mia"), d.path().join("leo"));
        let add = |debian| {
            let made = std::cell::Cell::new(false);
            let system = System {
                account: &|name| {
                    Ok(made.get().then(|| Account {
                        name: name.into(),
                        uid: 1007,
                        gid: 1007,
                    }))
                },
                there: &|_| {
                    Ok(made.get().then_some(There {
                        folder: true,
                        uid: 1007,
                    }))
                },
                prints: d.path(),
                number: &|| Ok(1007),
                run: &|program, _, _| {
                    assert!(!mia_s.exists(), "gone before {program}");
                    made.set(true);
                    Ok(())
                },
                debian,
                base: NO_BASE.into(),
            };
            let done = mia(true, true).run(HASH, &system);
            (done, made.get())
        };
        for debian in [false, true] {
            for of in [&mia_s, &leo_s] {
                std::fs::create_dir_all(of.join("driver/0")).unwrap();
                std::fs::write(of.join("driver/0/7"), "print").unwrap();
            }
            assert_eq!(add(debian), (Ok(()), true));
            assert!(leo_s.join("driver/0/7").exists());
        }
        std::os::unix::fs::symlink(&leo_s, &mia_s).unwrap();
        let (done, made) = add(false);
        assert_eq!(done.unwrap_err().0, Reached::Nothing);
        assert!(!made, "no account while prints may be left");
        assert!(leo_s.join("driver/0/7").exists());
    }

    #[test]
    fn homes_go_where_the_program_s_settings_say() {
        let useradd = |text| base_in(text, "HOME");
        assert_eq!(
            useradd("GROUP=100\nHOME=/srv/people\nHOME_MODE=0700\n"),
            "/srv/people"
        );
        assert_eq!(useradd("HOME=/srv/people/\n"), "/srv/people");
        for none in [
            "",
            "# HOME=/srv\n",
            "HOME=\n",
            "HOME=people\n",
            "HOME=/a/../b\n",
            "HOME=/\n",
        ] {
            assert_eq!(useradd(none), "/home", "{none:?}");
        }
        let adduser = |text| base_in(text, "DHOME");
        assert_eq!(
            adduser("#DHOME=/x\nDHOME = \"/srv/people\"\n"),
            "/srv/people"
        );
        assert_eq!(adduser("DHOMES=/x\nHOME=/y\n"), "/home");
    }

    #[test]
    fn a_failure_after_the_account_was_written_says_it_was_made() {
        let made = |made_it| {
            let fails = ("useradd", made_it);
            run_in(NO_BASE, &mia(false, false), HASH, (false, false), fails).0
        };
        assert_eq!(made(true), Err((Reached::Made, "failed".into())));
        assert_eq!(made(false), Err((Reached::Nothing, "failed".into())));
    }

    #[test]
    fn a_step_that_fails_tells_how_far_the_account_got() {
        for (fails, reached, code) in [
            ("useradd", Reached::Nothing, 1),
            ("chpasswd", Reached::Made, 4),
            ("chage", Reached::Password, 5),
            ("busctl", Reached::Standard, 6),
        ] {
            let (done, _) = run(&mia(true, true), HASH, (false, false), fails);
            assert_eq!(done, Err((reached, "failed".into())), "{fails}");
            assert_eq!(reached.code(), code);
            assert_eq!(Reached::of_code(i32::from(code)), Some(reached));
        }
        assert_eq!(Reached::of_code(7), Some(Reached::HomeThere));
        assert_eq!(Reached::of_code(8), Some(Reached::NoHome));
        assert_eq!(Reached::of_code(2), None);
    }
}
