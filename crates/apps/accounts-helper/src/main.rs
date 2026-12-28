//! User Accounts' root helper. pkexec starts it for one task, whose switch picks a polkit action of
//! its own; the module of each [`Task`] and docs/security.md say what it refuses.
//!
//! A task gets logins and fixed words, and for `--add` a full name: never a path, a number or a
//! group, which it reads itself. A password's hash comes on stdin, as every user can read a command
//! line. Every run first notes the highest account number that the user databases show.
//!
//! Exit codes: 0 all done, 2 refused arguments, 1 and from 4 on as the task's own type says, with
//! the reason on stderr.

use std::ffi::OsString;
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

const MAX_LINE: usize = 512;

use reprise_accounts_helper::add::{self, Add};
use reprise_accounts_helper::numbers::{self, Numbers};
use reprise_accounts_helper::{
    Db, LINGER, PRINTS, TOLD, Task, change, delete, free, remote, run, switch,
};

const ETC: &str = "/etc";

#[expect(clippy::disallowed_methods, reason = "a root helper links libc alone")]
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
        Task::Delete(account) => {
            drop(numbers);
            let (ended, left) = account.run(&delete::System::real(), noted.err());
            for line in left.iter().take(TOLD) {
                eprintln!("{}", capped(line));
            }
            ExitCode::from(ended.code())
        }
        Task::Change(change) => {
            let hash = if change.password { hash_given() } else { Ok(String::new()) };
            let done = (hash.map_err(|why| (0, why)))
                .and_then(|hash| change.run(&hash, &switch::System::real()));
            match done {
                Ok(()) => ExitCode::SUCCESS,
                Err((made, why)) => {
                    eprintln!("{}", capped(&why));
                    ExitCode::from(change::code(made))
                }
            }
        }
        Task::Switch(change) => {
            let hash = match change.to {
                switch::Turn::NewPassword => hash_given(),
                switch::Turn::On | switch::Turn::Off => Ok(String::new()),
            };
            let done = (hash.map_err(switch::Failed::Other))
                .and_then(|hash| change.run(&hash, &switch::System::real()));
            match done {
                Ok(()) => ExitCode::SUCCESS,
                Err(failed) => {
                    match &failed {
                        switch::Failed::NoPassword => eprintln!("the account has no password"),
                        switch::Failed::Other(why) => eprintln!("{}", capped(why)),
                    }
                    ExitCode::from(failed.code())
                }
            }
        }
        Task::Add(account) => make(&account, numbers),
    }
}

fn make(account: &Add, numbers: Result<Numbers, String>) -> ExitCode {
    let nothing = |why| (add::Reached::Nothing, why);
    let debian = add::debian();
    let done = hash_given().map_err(nothing).and_then(|hash| {
        let system = add::System {
            account: &remote::account,
            there: &add::there,
            prints: Path::new(PRINTS),
            linger: Path::new(LINGER),
            number: &|| {
                (numbers.as_ref().map_err(String::clone))?
                    .next(ETC.as_ref(), 0, |id| Ok(free(Db::Passwd, id)? && free(Db::Group, id)?))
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

fn hash_given() -> Result<String, String> {
    let mut hash = String::new();
    // A hash cut at the limit is over the longest one taken.
    (std::io::stdin().take(1024))
        .read_to_string(&mut hash)
        .map_err(|e| format!("the password's hash: {e}"))?;
    Ok(hash.strip_suffix('\n').unwrap_or(&hash).to_string())
}

fn capped(line: &str) -> &str {
    &line[..line.floor_char_boundary(MAX_LINE)]
}
