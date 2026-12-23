//! The box for the actions of User Accounts' helper names the account the helper runs for. The
//! agent reads it from pkexec's command line, trusted as `taskmgr` says, with the helper's own
//! parser: a line the helper would refuse, or pkexec's options, leaves polkit's message.

use std::os::unix::ffi::OsStringExt;
use std::path::Path;

use reprise_accounts_helper::add::Add;
use reprise_accounts_helper::remote::LogOn;
use reprise_accounts_helper::{Order, PATH, Task};

use crate::taskmgr::{MESSAGE_MAX, root_cmdline, shown};

const HAND_OVER_ACTION: &str = "org.reprise.accounts.hand-over";
const LOG_ON_ACTION: &str = "org.reprise.accounts.remote-log-on";
const ADD_ACTION: &str = "org.reprise.accounts.add";
/// The most characters of a full name the box shows.
const NAME_MAX: usize = 60;
const ACTIONS: [&str; 3] = [HAND_OVER_ACTION, LOG_ON_ACTION, ADD_ACTION];

/// The text the box shows for `action_id`, one of [`ACTIONS`], in place of polkit's
/// `message`, whose command line the caller wrote; None for any other action. `caller` is the pid
/// polkitd names.
pub fn message(action_id: &str, message: &str, caller: Option<u32>) -> Option<String> {
    message_in(Path::new("/proc"), action_id, message, caller)
}

fn message_in(proc: &Path, action_id: &str, message: &str, caller: Option<u32>) -> Option<String> {
    if !ACTIONS.contains(&action_id) {
        return None;
    }
    let task = caller
        .and_then(|pid| root_cmdline(proc, pid))
        .and_then(|cmdline| parse(&cmdline));
    Some(match (action_id, task) {
        (LOG_ON_ACTION, Some(Task::RemoteLogOn(LogOn { login, on }))) => {
            let on = if on { "yes" } else { "no" };
            crate::tr!("polkit-remote-log-on", account = login, on = on)
        }
        (
            HAND_OVER_ACTION,
            Some(Task::HandOver(Order {
                uid,
                login: Some(login),
                ..
            })),
        ) => crate::tr!("polkit-hand-over", account = login, uid = uid),
        (
            ADD_ACTION,
            Some(Task::Add(Add {
                login,
                admin,
                full_name,
                ..
            })),
        ) => crate::tr!(
            "polkit-add",
            account = login,
            kind = if admin { "admin" } else { "standard" },
            named = if full_name.trim().is_empty() {
                "no"
            } else {
                "yes"
            },
            name = shown(full_name.trim(), NAME_MAX)
        ),
        _ => shown(message, MESSAGE_MAX),
    })
}

/// The task of a pkexec `/proc/<pid>/cmdline` that runs the helper with no option of pkexec's.
fn parse(cmdline: &[u8]) -> Option<Task> {
    let mut args = cmdline.strip_suffix(b"\0")?.split(|b| *b == 0).skip(1);
    if args.next()? != PATH.as_bytes() {
        return None;
    }
    let args: Vec<_> = args.map(|a| OsStringExt::from_vec(a.to_vec())).collect();
    Task::parse(&args).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The box's text for `action` when pkexec runs with `args` under `euid`.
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
        let shown = message_in(&proc, action, "Polkit's\nown.", Some(900));
        std::fs::remove_dir_all(proc).unwrap();
        shown.expect("one of the helper's actions")
    }

    #[test]
    fn the_box_names_the_account_and_whether_it_is_let_in() {
        let ask = |on| shown_for(LOG_ON_ACTION, &[PATH, "--remote-log-on", "mia", on], 0);
        assert_eq!(
            ask("on"),
            "Let mia log on to this computer from another one?"
        );
        assert_eq!(
            ask("off"),
            "Stop letting mia log on to this computer from another one?"
        );
    }

    #[test]
    fn the_box_names_the_deleted_account_whose_files_go_to_root() {
        let line = [PATH, "--hand-over", "1001", "1001", "/srv/mia", "mia"];
        assert_eq!(
            shown_for(HAND_OVER_ACTION, &line, 0),
            "Make root the owner of the files the deleted account mia (user ID 1001) left on this \
             computer, and remove its scheduled jobs?"
        );
    }

    #[test]
    fn the_box_names_the_account_that_is_made_its_kind_and_its_owner() {
        let ask =
            |kind, name| shown_for(ADD_ACTION, &[PATH, "--add", "mia", kind, "keep", name], 0);
        assert_eq!(
            ask("standard", "Mia Long"),
            "Add the Standard user account mia for Mia Long?"
        );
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
            (HAND_OVER_ACTION, &[PATH, hand[1], "1001", "-", "-", "-"], 0),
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
