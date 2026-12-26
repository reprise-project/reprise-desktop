//! `pkexec reprise-accounts-helper --hand-over UID GID|- HOME|- LOGIN|-`, started by User
//! Accounts after it deleted an account.
//!
//! Takes: a uid and an optional gid from 1000 to 59999, an optional kept home as a plain
//! absolute path, and an optional login as a POSIX user name. Refuses, before it changes
//! anything: any other id or spelling, a uid passwd still gives an account, a gid group still
//! gives a group, a login passwd still gives, and a user database it cannot read. It removes the
//! crontabs named after the login, whoever owns them, the fingerprints stored under it and its
//! lingering, and stops the uid's user manager.
//! It then makes root the owner of the kept home and sets it to mode 0700, when each folder
//! above it is root's alone and the home is the uid's (one already root's with mode 0700 is left
//! as it is; any other is refused), and goes through the uid's entries (and the gid's, for a
//! given gid) in [`SHARED`], the only folders it walks, as each folder's
//! [`Rule`](reprise_accounts_helper::Rule) says. Before each change, at most a second apart, it
//! asks passwd and group again and stops once either gives the id out. Exit codes: 0 all done,
//! 1 something left as it was (told on stderr, three lines at most), 2 refused arguments, 3 an id
//! given out.
//!
//! `pkexec reprise-accounts-helper --give-files UID GID|- HOME LOGIN|- RECEIVER` does the same but
//! for the kept home, which it gives to the account RECEIVER with what the uid (and gid) own in
//! it. Refuses besides: a receiver that is not another person's account spelled as passwd spells
//! it, and a home that is not the uid's. It stops when the receiver's entry changes too; a home it
//! stopped in goes to root as above. Exit code 4 stands for 1 and 3 once the home was handed over
//! whole.
//!
//! `pkexec reprise-accounts-helper --switch LOGIN on|off|new-password` switches a person's account
//! off, by locking its password and setting its expiry in the past, or on again, which clears both;
//! `new-password` reads a password's hash as `--add` does and sets it first, then clears the
//! expiry. Refuses to switch off the account pkexec ran it for and the only one of an
//! administrators' group that can log on, and a new password for an account that is not switched
//! off. Exit codes as for the next, and 4 when `on` found no password, which changes nothing.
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
//! hash that is not one, and to give out a number when the last one is not known. Removes the
//! fingerprints and the lingering an earlier account left under the login first, and refuses when
//! it cannot. Exit codes: 0 the account stands as asked, 1 none was made, 2 refused arguments, 7
//! none was made for its home's path, 4 to 6 it was made and
//! [`Reached`](reprise_accounts_helper::add::Reached) says how far it got, 8 it was made without a
//! home of its own and must be deleted.
//!
//! `pkexec reprise-accounts-helper --expire LOGIN` has a person's account ask for a new password at
//! its next log on. Exit codes as for `--remote-log-on`.
//!
//! Each task has a polkit action of its own, which its switch picks. Every run first notes the
//! highest account number the user databases show.

use std::ffi::OsString;
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

const MAX_LINE: usize = 512;

use reprise_accounts_helper::add::{self, Add};
use reprise_accounts_helper::numbers::{self, Numbers};
use reprise_accounts_helper::remote::System;
use reprise_accounts_helper::{
    Db, FOLDER_LIMIT, HOME_LIMIT, HOME_WHOLE, LINGER, Order, PRINTS, SHARED, Taken, Task, Walk,
    free, give_home, lock_home, name_free, receiver, remote, remove_crontabs, remove_linger,
    remove_prints, run, still_free, switch,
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
        Task::HandOver(order) => {
            drop(numbers);
            hand_over(&order, None, noted.err())
        }
        Task::Give(give) => {
            drop(numbers);
            hand_over(&give.order, Some(&give.to), noted.err())
        }
        Task::RemoteLogOn(change) => changed(change.run(&System::real())),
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
        Task::Expire(account) => changed(account.run(&remote::account, &run)),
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

fn changed(done: Result<(), String>) -> ExitCode {
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", capped(&e));
            ExitCode::from(1)
        }
    }
}

/// Also ends the login's lingering and the uid's user manager. `unnoted`: why the deleted
/// account's number could not be noted.
fn hand_over(order: &Order, to: Option<&str>, unnoted: Option<String>) -> ExitCode {
    let (uid, gid) = (order.uid, order.gid);
    if let Err(t) = still_free(uid, gid) {
        eprintln!("{}", capped(&t.0));
        return ExitCode::from(3);
    }
    let to = match to.map(|to| Ok((to, receiver(to, uid)?))).transpose() {
        Ok(to) => to,
        Err(why) => {
            let why: String = why;
            eprintln!("{}", capped(&why));
            return ExitCode::from(2);
        }
    };
    let mut left: Vec<String> = unnoted.into_iter().collect();
    let mut whole = false;
    if let Some(login) = &order.login {
        match name_free(login) {
            Ok(true) => {
                left.extend(remove_crontabs(Path::new("/var/spool/cron"), login));
                left.extend(remove_prints(Path::new(PRINTS), login).err());
                left.extend(remove_linger(Path::new(LINGER), login).err());
                let manager = format!("user@{uid}.service");
                left.extend(run("/usr/bin/systemctl", &["stop", &manager], None).err());
            }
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
    if let Some(home) = &order.home {
        let to_another = to.is_some();
        let told: Vec<String> = match to {
            None => lock_home(home, uid, (0, 0)).err().into_iter().collect(),
            Some((login, ids)) => {
                let login = login.to_string();
                let still = move || {
                    still_free(uid, gid)?;
                    match receiver(&login, uid) {
                        Ok(now) if now == ids => Ok(()),
                        Ok(_) => Err(Taken(format!("{login} has another number"))),
                        Err(why) => Err(Taken(why)),
                    }
                };
                let mut walk = Walk::new(uid, gid, ids, Box::new(still));
                give_home(home, &mut walk, (0, 0), HOME_LIMIT)
            }
        };
        whole = to_another && told.is_empty();
        // Only the first lines are told, and the home matters most.
        left.splice(0..0, told);
    }
    let mut walk = Walk::new(uid, gid, (0, 0), Box::new(move || still_free(uid, gid)));
    for (folder, rule) in SHARED {
        if let Err(t) = walk.folder(Path::new(folder), *rule, FOLDER_LIMIT) {
            if !left.contains(&t.0) {
                left.insert(0, t.0);
            }
            tell(&left);
            return ExitCode::from(if whole { HOME_WHOLE } else { 3 });
        }
    }
    left.append(&mut walk.left);
    if left.is_empty() {
        return ExitCode::SUCCESS;
    }
    tell(&left);
    ExitCode::from(if whole { HOME_WHOLE } else { 1 })
}

fn tell(left: &[String]) {
    for line in left.iter().take(3) {
        eprintln!("{}", capped(line));
    }
}

fn capped(line: &str) -> &str {
    &line[..line.floor_char_boundary(MAX_LINE)]
}
