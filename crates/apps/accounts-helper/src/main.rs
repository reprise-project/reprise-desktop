//! `pkexec reprise-accounts-helper --hand-over UID GID|- HOME|- LOGIN|-`, started by User
//! Accounts after it deleted an account.
//!
//! Takes: a uid and an optional gid from 1000 to 59999, an optional kept home as a plain
//! absolute path, and an optional login as a POSIX user name. Refuses, before it changes
//! anything: any other id or spelling, a uid passwd still gives an account, a gid group still
//! gives a group, a login passwd still gives, and a user database it cannot read. It removes the
//! crontabs named after the login, whoever owns them.
//! It then makes root the owner of the kept home and sets it to mode 0700, when each folder
//! above it is root's alone and the home is the uid's (one already root's with mode 0700 is left
//! as it is; any other is refused), and goes through the uid's entries (and the gid's, for a
//! given gid) in [`SHARED`], the only folders it walks, as each folder's
//! [`Rule`](reprise_accounts_helper::Rule) says. Before each change, at most a second apart, it
//! asks passwd and group again and stops once either gives the id out. Exit codes: 0 all done,
//! 1 something left as it was (told on stderr, three lines at most), 2 refused arguments, 3 an id
//! given out.
//!
//! `pkexec reprise-accounts-helper --remote-log-on LOGIN on|off` puts an account in the group
//! `reprise-remote`, whose members may log on from another computer, or takes it out, through
//! `gpasswd`. Refuses a login that is not a plain user name of an account with a uid from 1000 to
//! 59999, spelled as passwd spells it. Takes no group: the name is its own. Exit codes: 0 the
//! account stands as asked, 1 it does not (told on stderr), 2 refused arguments.
//!
//! `pkexec reprise-accounts-helper --add LOGIN standard|admin keep|expire NAME` makes an account
//! with a uid and gid no account or group had before, reads its password's hash as crypt(3) gives
//! it from stdin, and with `expire` has it ask for a new password at the first log on. Refuses a
//! login or name passwd cannot hold, a login in use, a home whose path holds anything already, a
//! hash that is not one, and to give out a number when the last one is not known. Exit codes: 0 the
//! account stands as asked, 1 none was made, 2 refused arguments, 7 none was made for its home's
//! path, 4 to 6 it was made and [`Reached`](reprise_accounts_helper::add::Reached) says how far it
//! got.
//!
//! Each task has a polkit action of its own, which its switch picks. Every run first notes the
//! highest account number the user databases show.

use std::ffi::OsString;
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

/// The most bytes of one line the helper writes to stderr.
const MAX_LINE: usize = 512;

use reprise_accounts_helper::add::{self, Add};
use reprise_accounts_helper::numbers::{self, Numbers};
use reprise_accounts_helper::remote::{LogOn, System};
use reprise_accounts_helper::{
    Db, FOLDER_LIMIT, Order, SHARED, Task, Walk, free, lock_home, name_free, remote,
    remove_crontabs, run, still_free,
};

/// Where the user databases are.
const ETC: &str = "/etc";

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let task = match Task::parse(&args) {
        Ok(task) => task,
        Err(e) => {
            eprintln!("{}", capped(&format!("reprise-accounts-helper: {e}")));
            return ExitCode::from(2);
        }
    };
    // SAFETY: geteuid cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("reprise-accounts-helper runs as root, through pkexec");
        return ExitCode::from(2);
    }
    // The caller's umask must not open what a run makes.
    // SAFETY: umask cannot fail.
    unsafe { libc::umask(0o022) };
    let numbers = Numbers::open(Path::new(numbers::FOLDER), 0);
    let noted = (numbers.as_ref().map_err(String::clone)).and_then(|n| n.raise(ETC.as_ref(), 0));
    match task {
        Task::HandOver(order) => {
            drop(numbers);
            hand_over(&order, noted.err())
        }
        Task::RemoteLogOn(change) => log_on(&change),
        Task::Add(account) => make(&account, numbers),
    }
}

fn make(account: &Add, numbers: Result<Numbers, String>) -> ExitCode {
    let nothing = |why| (add::Reached::Nothing, why);
    let debian = add::debian();
    let done = hash_given().map_err(nothing).and_then(|hash| {
        let system = add::System {
            account: &remote::account,
            number: &|| {
                (numbers.as_ref().map_err(String::clone))?.next(ETC.as_ref(), 0, |id| {
                    Ok(free(Db::Passwd, id)? && free(Db::Group, id)?)
                })
            },
            run: &run,
            debian,
            base: add::base(debian).map_err(nothing)?,
        };
        account.run(&hash, &system)
    });
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err((reached, why)) => {
            eprintln!("{}", capped(&why));
            ExitCode::from(reached.code())
        }
    }
}

/// The password's hash, a line of standard input.
fn hash_given() -> Result<String, String> {
    let mut hash = String::new();
    // A hash cut at the limit is over the longest one taken.
    (std::io::stdin().take(1024))
        .read_to_string(&mut hash)
        .map_err(|e| format!("the password's hash: {e}"))?;
    Ok(hash.strip_suffix('\n').unwrap_or(&hash).to_string())
}

fn log_on(change: &LogOn) -> ExitCode {
    match change.run(&System::real()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", capped(&e));
            ExitCode::from(1)
        }
    }
}

/// `unnoted` is why the deleted account's number could not be noted.
fn hand_over(order: &Order, unnoted: Option<String>) -> ExitCode {
    let (uid, gid) = (order.uid, order.gid);
    if let Err(t) = still_free(uid, gid) {
        eprintln!("{}", capped(&t.0));
        return ExitCode::from(3);
    }
    let mut left: Vec<String> = unnoted.into_iter().collect();
    if let Some(login) = &order.login {
        match name_free(login) {
            Ok(true) => left.extend(remove_crontabs(Path::new("/var/spool/cron"), login)),
            Ok(false) => {
                eprintln!("login {login} is in use");
                return ExitCode::from(3);
            }
            Err(e) => {
                eprintln!("{}", capped(&format!("login {login}: {e}")));
                return ExitCode::from(3);
            }
        }
    }
    if let Some(home) = &order.home
        && let Err(e) = lock_home(home, uid, (0, 0))
    {
        left.push(e);
    }
    let mut walk = Walk::new(uid, gid, (0, 0), Box::new(move || still_free(uid, gid)));
    for (folder, rule) in SHARED {
        if let Err(t) = walk.folder(Path::new(folder), *rule, FOLDER_LIMIT) {
            eprintln!("{}", capped(&t.0));
            return ExitCode::from(3);
        }
    }
    left.append(&mut walk.left);
    if left.is_empty() {
        return ExitCode::SUCCESS;
    }
    for line in left.iter().take(3) {
        eprintln!("{}", capped(line));
    }
    ExitCode::from(1)
}

/// `line` cut to at most [`MAX_LINE`] bytes, on a character boundary.
fn capped(line: &str) -> &str {
    let mut end = line.len().min(MAX_LINE);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    &line[..end]
}
