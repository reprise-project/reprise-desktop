//! The password box for User Accounts' helper names the account the helper runs for, read from
//! pkexec's command line (trusted as `taskmgr` says) with the helper's own parser. A line the
//! helper would refuse, or pkexec's options, leaves polkit's message.

use std::path::Path;

use reprise_accounts_helper::add::Add;
use reprise_accounts_helper::expire::Expire;
use reprise_accounts_helper::remote::LogOn;
use reprise_accounts_helper::switch::{Switch, Turn};
use reprise_accounts_helper::{Give, Order, PATH, Task};

use reprisekit::person::{self, Named, printable};

use crate::taskmgr::{MESSAGE_MAX, helper_args, root_cmdline};

const HAND_OVER_ACTION: &str = "org.reprise.accounts.hand-over";
const LOG_ON_ACTION: &str = "org.reprise.accounts.remote-log-on";
const ADD_ACTION: &str = "org.reprise.accounts.add";
const GIVE_ACTION: &str = "org.reprise.accounts.give-files";
const SWITCH_ACTION: &str = "org.reprise.accounts.switch";
const EXPIRE_ACTION: &str = "org.reprise.accounts.expire";
/// The most characters of a full name and of a home the box shows.
const NAME_MAX: usize = 60;
const HOME_MAX: usize = 100;
const ACTIONS: [&str; 6] =
    [HAND_OVER_ACTION, LOG_ON_ACTION, ADD_ACTION, GIVE_ACTION, SWITCH_ACTION, EXPIRE_ACTION];

/// Replaces polkit's `message`, whose command line the caller wrote, for an `action_id` in
/// [`ACTIONS`]; None for any other. `caller` is the pid polkitd names.
pub fn message(action_id: &str, message: &str, caller: Option<u32>) -> Option<String> {
    message_in(Path::new("/proc"), action_id, message, caller, &|login| named(login).text)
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
) -> Option<String> {
    if !ACTIONS.contains(&action_id) {
        return None;
    }
    let task = (caller.and_then(|pid| root_cmdline(proc, pid)))
        .and_then(|cmdline| helper_args(&cmdline, PATH))
        .and_then(|args| Task::parse(&args).ok());
    Some(match (action_id, task) {
        (LOG_ON_ACTION, Some(Task::RemoteLogOn(LogOn { login, on }))) => {
            let on = if on { "yes" } else { "no" };
            crate::tr!("polkit-remote-log-on", account = named(&login), on = on)
        }
        (SWITCH_ACTION, Some(Task::Switch(Switch { login, to }))) => {
            let on = match to {
                Turn::Off => "no",
                Turn::On => "yes",
                Turn::NewPassword => "new-password",
            };
            crate::tr!("polkit-switch", account = named(&login), on = on)
        }
        (EXPIRE_ACTION, Some(Task::Expire(Expire { login }))) => {
            crate::tr!("polkit-expire", account = named(&login))
        }
        (
            GIVE_ACTION,
            Some(Task::Give(Give {
                order: Order { uid, home: Some(home), login: Some(login), .. },
                to,
            })),
        ) => crate::tr!(
            "polkit-give-files",
            account = login,
            uid = uid,
            home = printable(&home.to_string_lossy(), HOME_MAX),
            to = named(&to)
        ),
        (HAND_OVER_ACTION, Some(Task::HandOver(Order { uid, login, home, .. }))) => crate::tr!(
            "polkit-hand-over",
            known = match (&login, &home) {
                (Some(_), Some(_)) => "account-home",
                (Some(_), None) => "account",
                (None, Some(_)) => "home",
                (None, None) => "none",
            },
            account = login.unwrap_or_default(),
            uid = uid,
            home = home.map_or_else(String::new, |h| printable(&h.to_string_lossy(), HOME_MAX))
        ),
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
        let shown = message_in(&proc, action, "Polkit's\nown.", Some(900), &named);
        std::fs::remove_dir_all(proc).unwrap();
        shown.expect("one of the helper's actions")
    }

    #[test]
    fn each_action_names_what_it_does_to_which_account() {
        for (action, args, text) in [
            (
                LOG_ON_ACTION,
                &["--remote-log-on", "mia", "on"][..],
                "Let Mia Long (mia) log on to this computer from another one?",
            ),
            (
                LOG_ON_ACTION,
                &["--remote-log-on", "mia", "off"],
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
                EXPIRE_ACTION,
                &["--expire", "mia"],
                "Ask Mia Long (mia) for a new password at the next log on?",
            ),
            (
                GIVE_ACTION,
                &["--give-files", "1001", "1001", "/home/sam", "sam", "mia"],
                "Give the files the deleted account sam (user ID 1001) left in /home/sam to Mia \
                 Long (mia), remove its scheduled jobs and fingerprints, and end its background programs?",
            ),
            (
                HAND_OVER_ACTION,
                &["--hand-over", "1001", "1001", "/srv/mia", "mia"],
                "Make root the owner of /srv/mia and the other files the deleted account mia (user \
                 ID 1001) left on this computer, remove its scheduled jobs and fingerprints, and \
                 end its background programs?",
            ),
            (
                HAND_OVER_ACTION,
                &["--hand-over", "1001", "-", "-", "mia"],
                "Make root the owner of the files the deleted account mia (user ID 1001) left on \
                 this computer, remove its scheduled jobs and fingerprints, and end its \
                 background programs?",
            ),
            (
                HAND_OVER_ACTION,
                &["--hand-over", "1001", "-", "/srv/a\u{202e}b", "-"],
                "Make root the owner of /srv/a?b and the other files the deleted account with \
                 user ID 1001 left on this computer, and remove its scheduled jobs?",
            ),
            (
                HAND_OVER_ACTION,
                &["--hand-over", "1001", "-", "-", "-"],
                "Make root the owner of the files the deleted account with user ID 1001 left on \
                 this computer, and remove its scheduled jobs?",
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
        let on = [PATH, "--remote-log-on", "mia", "on"];
        let hand = [PATH, "--hand-over", "1001", "-", "-", "mia"];
        for (action, args, euid) in [
            (LOG_ON_ACTION, &hand[..], 0),
            (HAND_OVER_ACTION, &on[..], 0),
            (LOG_ON_ACTION, &on[..], 1000),
            (LOG_ON_ACTION, &["--keep-cwd", PATH, on[1], "mia", "on"], 0),
            (LOG_ON_ACTION, &["/tmp/helper", on[1], "mia", "on"], 0),
            (LOG_ON_ACTION, &[PATH, on[1], "mia\nleo", "on"], 0),
            (LOG_ON_ACTION, &[PATH, on[1], "mia", "on", "wheel"], 0),
        ] {
            let shown = shown_for(action, args, euid);
            assert_eq!(shown, "Polkit's?own.", "{action} {args:?} as {euid}");
        }
        let gone = message(LOG_ON_ACTION, "Polkit's\nown.", None);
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
