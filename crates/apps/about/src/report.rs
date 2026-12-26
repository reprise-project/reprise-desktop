//! Save Report's file: the facts that About Reprise shows but for those that name the computer or
//! the person, and the places in Reprise's code that warned, failed or crashed. What a log line
//! said is never in it: a message may name a file, a network, a window or another computer.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use repriseapp::about::SystemFacts;
use reprisebus::journal::{BACKTRACE, place};
use reprisefs::props::Opening;
use reprisefs::sysinfo::Facts;
use reprisefs::{locale, multicall};
use reprisekit::tr;
use serde_json::Value;

const LINES: usize = 300;
const FRAMES: usize = 60;
/// systemd's id of the entry that a program ended by a signal leaves.
const CORE_DUMP: &str = "MESSAGE_ID=fc2e22bc6ee647b6b90729ab34a250b1";
/// A crash takes an entry for each line of its backtrace.
const JOURNAL_ARGS: [&str; 7] = [
    "--quiet",
    "--no-pager",
    "--priority=warning",
    "--lines=5000",
    "--all",
    "--output=json",
    "--output-fields=MESSAGE,PRIORITY,SYSLOG_IDENTIFIER,_PID,COREDUMP_COMM,COREDUMP_SIGNAL_NAME",
];

fn programs() -> impl Iterator<Item = &'static str> {
    multicall::PROGRAMS.into_iter().chain(["reprise", "reprise-portal", "reprise-rdp"])
}

/// The last warnings and errors of Reprise's programs as this user, a JSON object each. Blocks.
fn journal() -> Result<String, String> {
    let uid = rustix::process::getuid().as_raw();
    let mut cmd = Command::new("journalctl");
    cmd.args(JOURNAL_ARGS)
        .arg(format!("_UID={uid}"))
        .args(programs().map(|p| format!("SYSLOG_IDENTIFIER={p}")))
        .args(["+", CORE_DUMP, &format!("COREDUMP_UID={uid}")]);
    reprisefs::journal::read(cmd, 16 << 20, Duration::from_secs(30))
}

/// The last [`LINES`] of `json`'s warnings, errors and crashes, oldest first.
fn places(json: &str) -> Vec<String> {
    // A line, or a crash's with the functions of its backtrace.
    let mut blocks: Vec<Vec<String>> = Vec::new();
    // By program and process, as another's lines may come between a backtrace's.
    let mut crashed: HashMap<(&str, Option<String>), usize> = HashMap::new();
    for entry in json.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        let field = |name: &str| entry.get(name).and_then(Value::as_str);
        let when = || {
            let us = field("__REALTIME_TIMESTAMP")?.parse::<i64>().ok()?;
            Some(locale::strftime(&locale::localtime(us / 1_000_000), c"%Y-%m-%d %H:%M:%S"))
        };
        let head = |program: &str, what: &str| Some(format!("{} {program} {what}", when()?));
        if let Some(signal) = field("COREDUMP_SIGNAL_NAME") {
            // The kernel keeps 15 bytes of a program's name.
            let named = |p: &&str| field("COREDUMP_COMM") == Some(&p[..p.len().min(15)]);
            blocks.extend(programs().find(named).and_then(|p| head(p, signal)).map(|l| vec![l]));
            continue;
        }
        let Some(program) = programs().find(|p| field("SYSLOG_IDENTIFIER") == Some(p)) else {
            continue;
        };
        let from = (program, field("_PID").map(str::to_string));
        let message = field("MESSAGE").unwrap_or_default();
        let Some((place, said)) = place(message) else {
            if let Some(&crash) = crashed.get(&from)
                && let Some((n, function)) = message.trim_start().split_once(": ")
                && n.parse::<u32>().is_ok()
                && blocks[crash].len() < FRAMES
            {
                blocks[crash].push(format!("    {function}"));
            }
            continue;
        };
        crashed.remove(&from);
        let what = match place.starts_with("reprisebus::journal:") {
            // What it logs are panics: the message, then the backtrace.
            true => said.strip_prefix(BACKTRACE).map(|at| {
                crashed.insert(from, blocks.len());
                format!("crash {}", source(at.trim_end_matches(':')))
            }),
            false if field("PRIORITY") == Some("4") => Some(format!("warning {place}")),
            false => Some(format!("error {place}")),
        };
        blocks.extend(what.and_then(|what| head(program, &what)).map(|l| vec![l]));
    }
    let lines: Vec<String> = blocks.into_iter().flatten().collect();
    let past = lines.len().saturating_sub(LINES);
    lines.into_iter().skip(past).skip_while(|l| l.starts_with(' ')).collect()
}

/// A source file of Reprise's own by its path in the tree, another by its name alone: where a
/// library was built is a folder of whoever built it.
fn source(at: &str) -> &str {
    if at.starts_with('/') { at.rsplit('/').next().unwrap_or(at) } else { at }
}

/// `percent` is the text size.
fn text(facts: &SystemFacts, percent: i32, journal: Result<String, String>) -> String {
    let unnamed = SystemFacts {
        pc: Facts {
            hostname: String::new(),
            pretty: String::new(),
            user: String::new(),
            ..facts.pc.clone()
        },
        login: String::new(),
        ..facts.clone()
    };
    let log = match journal.map(|json| places(&json)) {
        Ok(lines) if lines.is_empty() => tr!("report-log-empty"),
        Ok(lines) => lines.join("\n"),
        // journalctl's words can name the log's files, whose folder is the id of this computer.
        Err(_) => tr!("report-log-unread"),
    };
    let (facts, size) = (unnamed.copy_text(), tr!("report-text-size", percent = percent));
    format!("{}\n\n{facts}{size}\n\n{}\n{log}\n", tr!("report-head"), tr!("report-log"))
}

/// Writes the report under a new name in Documents, or in home without one, and gives its path and
/// what opens it. An error is told as is. Blocks.
pub fn save(facts: &SystemFacts, percent: i32) -> Result<(PathBuf, Opening), String> {
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs() as i64);
    let date = locale::strftime(&locale::localtime(now), c"%Y-%m-%d %H.%M");
    let dir = reprisefs::places::dialog_start("DOCUMENTS", "Documents");
    let path = dir.join(tr!("report-file", date = date));
    let text = text(facts, percent, journal());
    reprisefs::ops::write_numbered(&path, |f| std::io::Write::write_all(f, text.as_bytes()))
        .map(|path| (path.clone(), repriseapp::opening(&path)))
        .map_err(|e| tr!("report-failed", why = reprisefs::ops::save_why(&path, &e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use log::Level::{Error, Warn};
    use reprisebus::journal::format;

    /// The journal's entries for a record that `program` logged as process `pid`.
    fn logged(program: &str, pid: &str, record: &str) -> String {
        let entry = |line: &str| {
            let (priority, message) = line[1..].split_once('>').unwrap();
            let e = serde_json::json!({
                "__REALTIME_TIMESTAMP": "1766750400000000",
                "SYSLOG_IDENTIFIER": program,
                "_PID": pid,
                "PRIORITY": priority,
                "MESSAGE": message,
                "_CMDLINE": "reprise-notepad /home/alice/secret-plan.txt",
            });
            format!("{e}\n")
        };
        record.lines().map(entry).collect()
    }

    fn after_the_time(lines: Vec<String>) -> Vec<String> {
        let cut = |l: String| if l.starts_with(' ') { l } else { l[20..].into() };
        lines.into_iter().map(cut).collect()
    }

    #[test]
    fn a_report_says_where_it_went_wrong_and_nothing_of_the_persons() {
        let note = |level, module, line, said: &str| {
            logged("reprise-notepad", "7", &format(level, module, line, said))
        };
        let json = [
            note(
                Warn,
                "reprisefs::ops",
                33,
                "copy /home/alice/secret-plan.txt\nsecret::plan:3: no",
            ),
            note(Error, "reprise_network::join", 9, "HomeNet: the key hunter2 was refused"),
            note(Warn, "smithay::backend::drm", 5, "window \"Letter to Eve - Notepad\""),
            logged("reprise-notepad", "7", "<3>secret-plan.txt: no such file\n<4>secret:12: no"),
            note(Error, "reprisebus::journal", 40, "panic: panicked at src/a.rs:1:2:\n 1: hunter2"),
            note(
                Error,
                "reprisebus::journal",
                42,
                "backtrace of crates/apps/notepad/src/saving.rs:88:\n   0: std::panicking::begin\n\
                 \x20            at /home/alice/12: secret/lib.rs:3:1\n",
            ),
            logged(
                "reprise",
                "8",
                &format(Error, "reprise::client", 4, "alice-laptop left\n 1: Eve"),
            ),
            logged("reprise-notepad", "7", "<3>    17: reprise_notepad::saving::save"),
            logged("firefox", "9", &format(Error, "secret::plan", 1, "hunter2")),
            r#"{"__REALTIME_TIMESTAMP":"1766750400000000","SYSLOG_IDENTIFIER":"systemd-coredump",
                "COREDUMP_COMM":"reprise-explore","COREDUMP_SIGNAL_NAME":"SIGSEGV",
                "MESSAGE":"Process 9 (reprise-explorer /home/alice/secret-plan.txt) dumped core."}"#
                .replace('\n', ""),
        ]
        .concat();
        assert_eq!(
            after_the_time(places(&json)),
            [
                "reprise-notepad warning reprisefs::ops:33",
                "reprise-notepad error reprise_network::join:9",
                "reprise-notepad warning smithay::backend::drm:5",
                "reprise-notepad crash crates/apps/notepad/src/saving.rs:88",
                "    std::panicking::begin",
                "    reprise_notepad::saving::save",
                "reprise error reprise::client:4",
                "reprise-explorer SIGSEGV",
            ]
        );
        let facts = SystemFacts {
            version: "0.1.0".into(),
            interface: "Classic".into(),
            model: Some("Laptop 5".into()),
            pc: Facts {
                hostname: "alice-laptop".into(),
                pretty: "Alice's laptop".into(),
                user: "Alice Eve".into(),
                ..Facts::default()
            },
            login: "alice".into(),
            ..SystemFacts::default()
        };
        let text = text(&facts, 125, Ok(json));
        for kept in ["Version 0.1.0", "Classic interface", "Laptop 5", "Text size: 125%", "SIGSEGV"]
        {
            assert!(text.contains(kept), "{kept}: {text}");
        }
        for not in ["alice", "Alice", "Eve", "secret", "hunter2", "HomeNet", "Letter", "firefox"] {
            assert!(!text.contains(not), "{not}: {text}");
        }
    }

    #[test]
    fn the_last_300_lines_stay_and_a_crash_cut_in_two_goes() {
        let crash = "backtrace of src/a.rs:1:\n  0: a::b\n  1: c::d\n  2: e::f";
        let warning = |n| logged("reprise", "8", &format(Warn, "reprise::x", n, "x"));
        let json: String = std::iter::once(logged(
            "reprise",
            "8",
            &format(Error, "reprisebus::journal", 2, crash),
        ))
        .chain((1..=298).map(warning))
        .collect();
        let lines = after_the_time(places(&json));
        assert_eq!(lines.len(), 298);
        assert_eq!(
            (&*lines[0], &*lines[297]),
            ("reprise warning reprise::x:1", "reprise warning reprise::x:298")
        );
        let deep: String = (0..90).map(|n| format!("\n  {n}: again")).collect();
        let deep =
            format(Error, "reprisebus::journal", 2, &format!("backtrace of src/a.rs:1:{deep}"));
        assert_eq!(places(&logged("reprise", "8", &deep)).len(), FRAMES);
    }

    #[test]
    fn a_log_that_was_not_read_is_no_empty_log() {
        let facts = SystemFacts::default();
        let why = "Journal file /var/log/journal/0f3a/user-1000.journal is corrupted";
        let unread = text(&facts, 100, Err(why.into()));
        assert!(unread.contains(&tr!("report-log-unread")) && !unread.contains("0f3a"), "{unread}");
        assert!(text(&facts, 100, Ok(String::new())).contains(&tr!("report-log-empty")));
    }
}
