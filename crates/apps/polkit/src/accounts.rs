//! The password box for User Accounts' helper names the account the helper runs for, read from
//! pkexec's command line (trusted as `taskmgr` says) with the helper's own parser. A line the
//! helper would refuse, or pkexec's options, leaves polkit's message.

use std::path::{Path, PathBuf};

use reprise_accounts_helper::add::Add;
use reprise_accounts_helper::change::Change;
use reprise_accounts_helper::delete::{Delete, Files, Refused};
use reprise_accounts_helper::switch::{Switch, Turn};
use reprise_accounts_helper::{PATH, Task};

use reprisekit::person::{self, Named, printable};

use crate::taskmgr::{MESSAGE_MAX, helper_args, root_cmdline};

const DELETE_ACTION: &str = "org.reprise.accounts.delete";
const CHANGE_ACTION: &str = "org.reprise.accounts.change";
const ADD_ACTION: &str = "org.reprise.accounts.add";
const SWITCH_ACTION: &str = "org.reprise.accounts.switch";
/// The most characters of a full name and of a home the box shows.
const NAME_MAX: usize = 60;
const HOME_MAX: usize = 100;
const ACTIONS: [&str; 4] = [DELETE_ACTION, CHANGE_ACTION, ADD_ACTION, SWITCH_ACTION];

/// Replaces polkit's `message`, whose command line the caller wrote, for an `action_id` in
/// [`ACTIONS`]; None for any other. `caller` is the pid polkitd names.
pub fn message(action_id: &str, message: &str, caller: Option<u32>) -> Option<String> {
    let named = |login: &str| named(login).text;
    message_in(Path::new("/proc"), action_id, message, caller, &named, &Delete::home)
}

/// May ask a server.
pub fn named(login: &str) -> Named {
    let entry = repriselogin::users::lookup(login).ok().flatten();
    person::named(entry.as_ref().map_or("", |e| e.full_name()), login)
}

fn message_in(
    proc: &Path,
    action_id: &str,
    message: &str,
    caller: Option<u32>,
    named: &dyn Fn(&str) -> String,
    home: &dyn Fn(&Delete) -> Result<Option<PathBuf>, Refused>,
) -> Option<String> {
    if !ACTIONS.contains(&action_id) {
        return None;
    }
    let task = (caller.and_then(|pid| root_cmdline(proc, pid)))
        .and_then(|cmdline| helper_args(&cmdline, PATH))
        .and_then(|args| Task::parse(&args).ok());
    Some(match (action_id, task) {
        (CHANGE_ACTION, Some(Task::Change(Change { login, password, expire, remote }))) => {
            let account = named(&login);
            let remote = remote.map(|on| if on { "yes" } else { "no" });
            match (password, expire, remote) {
                (false, true, None) => crate::tr!("polkit-expire", account = account),
                (false, false, Some(on)) => {
                    crate::tr!("polkit-remote-log-on", account = account, on = on)
                }
                _ => crate::tr!(
                    "polkit-change",
                    account = account,
                    password = match (password, expire) {
                        (true, false) => "new",
                        (true, true) => "once",
                        (false, _) => "old",
                    },
                    remote = remote.unwrap_or("keep")
                ),
            }
        }
        (SWITCH_ACTION, Some(Task::Switch(Switch { login, to }))) => {
            let on = match to {
                Turn::Off => "no",
                Turn::On => "yes",
                Turn::NewPassword => "new-password",
            };
            crate::tr!("polkit-switch", account = named(&login), on = on)
        }
        (DELETE_ACTION, Some(Task::Delete(delete))) => {
            let (files, home) = match (&delete.files, home(&delete)) {
                (Files::Remove, Ok(Some(home))) => ("remove", home),
                (Files::Give(_), Ok(Some(home))) => ("give", home),
                (Files::Keep, Ok(Some(home))) => ("keep", home),
                (Files::Keep, Err(Refused::Unsafe(home))) => ("left", home),
                (Files::Remove, Ok(None)) => ("mail", PathBuf::new()),
                (Files::Give(_) | Files::Keep, Ok(None)) => ("none", PathBuf::new()),
                (_, Err(_)) => return Some(printable(message, MESSAGE_MAX)),
            };
            let to = match &delete.files {
                Files::Give(to) => named(to),
                Files::Remove | Files::Keep => String::new(),
            };
            crate::tr!(
                "polkit-delete",
                account = named(&delete.login),
                files = files,
                home = printable(&home.to_string_lossy(), HOME_MAX),
                to = to
            )
        }
        (ADD_ACTION, Some(Task::Add(Add { login, admin, full_name, .. }))) => crate::tr!(
            "polkit-add",
            account = login,
            kind = if admin { "admin" } else { "standard" },
            named = if full_name.trim().is_empty() { "no" } else { "yes" },
            name = printable(full_name.trim(), NAME_MAX)
        ),
        _ => printable(message, MESSAGE_MAX),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown_for(action: &str, args: &[&str], euid: u32) -> String {
        let proc = std::env::temp_dir().join(format!(
            "reprise-polkit-accounts-{:?}-{}",
            std::thread::current().id(),
            std::process::id()
        ));
        let caller = proc.join("900");
        std::fs::create_dir_all(&caller).unwrap();
        let mut cmdline = b"pkexec\0".to_vec();
        for a in args {
            cmdline.extend_from_slice(a.as_bytes());
            cmdline.push(0);
        }
        std::fs::write(caller.join("cmdline"), cmdline).unwrap();
        let status = format!("Tgid:\t900\nUid:\t1000\t{euid}\t{euid}\t{euid}\n");
        std::fs::write(caller.join("status"), status).unwrap();
        let named = |login: &str| match login {
            "mia" => person::named("Mia Long", login).text,
            _ => person::named("", login).text,
        };
        let home = |d: &Delete| match d.login.as_str() {
            "kid" => Ok(None),
            "web" => Err(Refused::Unsafe("/data/web".into())),
            login => Ok(Some(format!("/srv/{login}\u{202e}").into())),
        };
        let shown = message_in(&proc, action, "Polkit's\nown.", Some(900), &named, &home);
        std::fs::remove_dir_all(proc).unwrap();
        shown.expect("one of the helper's actions")
    }

    #[test]
    fn each_action_names_what_it_does_to_which_account() {
        for (action, args, text) in [
            (
                CHANGE_ACTION,
                &["--change", "mia", "keep", "keep", "remote-on"][..],
                "Let Mia Long (mia) log on to this computer from another one?",
            ),
            (
                CHANGE_ACTION,
                &["--change", "mia", "keep", "keep", "remote-off"],
                "Stop letting Mia Long (mia) log on to this computer from another one?",
            ),
            (
                SWITCH_ACTION,
                &["--switch", "mia", "off"],
                "Switch the account of Mia Long (mia) off, so that nobody can log on with it?",
            ),
            (SWITCH_ACTION, &["--switch", "leo", "on"], "Switch the account of leo on again?"),
            (
                SWITCH_ACTION,
                &["--switch", "mia", "new-password"],
                "Switch the account of Mia Long (mia) on again, with a new password?",
            ),
            (
                CHANGE_ACTION,
                &["--change", "mia", "keep", "expire", "keep"],
                "Ask Mia Long (mia) for a new password at the next log on?",
            ),
            (
                CHANGE_ACTION,
                &["--change", "mia", "new-password", "expire", "remote-on"],
                "Change the account of Mia Long (mia)? It gets a new password, which has to be \
                 changed at the next log on. It can log on to this computer from another one.",
            ),
            (
                CHANGE_ACTION,
                &["--change", "leo", "new-password", "keep", "keep"],
                "Change the account of leo? It gets a new password.",
            ),
            (
                CHANGE_ACTION,
                &["--change", "leo", "keep", "expire", "remote-off"],
                "Change the account of leo? Its password has to be changed at the next log on. It \
                 can no longer log on to this computer from another one.",
            ),
            (
                DELETE_ACTION,
                &["--delete", "mia", "remove"],
                "Delete the account Mia Long (mia), all files in /srv/mia? and its mail? Its \
                 scheduled jobs and fingerprints go too, and its background programs end. Files it \
                 left in shared folders like /tmp get root as their owner.",
            ),
            (
                DELETE_ACTION,
                &["--delete", "mia", "keep"],
                "Delete the account Mia Long (mia) and make root the owner of its files in \
                 /srv/mia?? Its scheduled jobs and fingerprints go too, and its background \
                 programs end. Files it left in shared folders like /tmp get root as their owner.",
            ),
            (
                DELETE_ACTION,
                &["--delete", "web", "keep"],
                "Delete the account web and leave its files in /data/web as they are? Its \
                 scheduled jobs and fingerprints go too, and its background programs end. Files it \
                 left in shared folders like /tmp get root as their owner.",
            ),
            (
                DELETE_ACTION,
                &["--delete", "kid", "keep"],
                "Delete the account kid, which has no folder of its own? Its scheduled jobs and \
                 fingerprints go too, and its background programs end. Files it left in shared \
                 folders like /tmp get root as their owner.",
            ),
            (
                DELETE_ACTION,
                &["--delete", "kid", "remove"],
                "Delete the account kid, which has no folder of its own, and its mail? Its \
                 scheduled jobs and fingerprints go too, and its background programs end. Files it \
                 left in shared folders like /tmp get root as their owner.",
            ),
            (
                DELETE_ACTION,
                &["--delete", "leo", "give", "mia"],
                "Delete the account leo and give its files in /srv/leo? to Mia Long (mia)? Its \
                 scheduled jobs and fingerprints go too, and its background programs end. Files it \
                 left in shared folders like /tmp get root as their owner.",
            ),
        ] {
            assert_eq!(shown_for(action, &[&[PATH], args].concat(), 0), text, "{args:?}");
        }
    }

    #[test]
    fn the_box_names_the_account_that_is_made_its_kind_and_its_owner() {
        let ask =
            |kind, name| shown_for(ADD_ACTION, &[PATH, "--add", "mia", kind, "keep", name], 0);
        assert_eq!(ask("standard", "Mia Long"), "Add the Standard user account mia for Mia Long?");
        assert_eq!(ask("admin", ""), "Add the Administrator account mia?");
        assert_eq!(ask("admin", "Mia\nLong"), "Polkit's?own.");
        let long = ask("admin", &"M".repeat(200));
        assert!(long.len() < 120, "{long}");
    }

    #[test]
    fn a_request_the_helper_would_refuse_or_of_the_other_task_shows_polkits_message() {
        let on = [PATH, "--change", "mia", "keep", "keep", "remote-on"];
        let delete = [PATH, "--delete", "mia", "keep"];
        for (action, args, euid) in [
            (CHANGE_ACTION, &delete[..], 0),
            (DELETE_ACTION, &on[..], 0),
            (DELETE_ACTION, &[PATH, "--delete", "mia", "give"], 0),
            (DELETE_ACTION, &[PATH, "--delete", "web", "remove"], 0),
            (CHANGE_ACTION, &on[..], 1000),
            (CHANGE_ACTION, &[&["--keep-cwd"], &on[..]].concat(), 0),
            (CHANGE_ACTION, &[&["/tmp/helper"], &on[1..]].concat(), 0),
            (CHANGE_ACTION, &[&on[..], &["wheel"]].concat(), 0),
            (CHANGE_ACTION, &[PATH, "--change", "mia\nleo", "keep", "keep", "remote-on"], 0),
            (CHANGE_ACTION, &[PATH, "--change", "mia", "keep", "keep", "keep"], 0),
        ] {
            let shown = shown_for(action, args, euid);
            assert_eq!(shown, "Polkit's?own.", "{action} {args:?} as {euid}");
        }
        let gone = message(CHANGE_ACTION, "Polkit's\nown.", None);
        assert_eq!(gone.as_deref(), Some("Polkit's?own."));
        assert_eq!(message("org.reprise.taskmgr.inspect", "m", None), None);
    }

    #[test]
    fn the_policy_has_every_action() {
        let policy = include_str!("../../../../data/polkit-1/actions/org.reprise.accounts.policy");
        for action in ACTIONS {
            assert!(policy.contains(&format!("<action id=\"{action}\">")));
        }
    }
}
