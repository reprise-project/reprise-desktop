//! The box for Task Manager's two helper actions names what the action touches, read by the agent
//! itself from `/proc`: End Process the process the helper will signal, Show details for all
//! processes the program asking.
//!
//! What it trusts: polkitd, the only caller `check_caller` lets in, sends the action id and the
//! caller and subject pids. polkitd does not pass pkexec's `command_line` on, so the agent reads
//! the arguments from the caller's `/proc/<pid>/cmdline` while the caller runs with euid 0. That
//! is pkexec or another setuid-root program the user started; neither can be written or traced by
//! the desktop user. Only pkexec runs the helper, and only for its own request with exactly those
//! arguments, so a named box over another caller's request runs nothing. Name, owner and start
//! time come from the target's `/proc` entry, never from the caller. A box the agent cannot check
//! says so instead of naming anything: pkexec also takes forms [`parse_end`] refuses (its options,
//! a program found on PATH), and those still end the process.
//!
//! The asking program's name in the inspect box is a speed bump, not a check: any program of the
//! desktop user can exec a Reprise program after it asks and then reads as that program. Names
//! come only from desktop entries in the system data directories, which the user cannot write.

use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::{Path, PathBuf};

const END_ACTION: &str = "org.reprise.taskmgr.end-process";
const INSPECT_ACTION: &str = "org.reprise.taskmgr.inspect";
/// The helper's installed path, as the policy's `exec.path` names it.
const HELPER: &str = "/usr/lib/reprise/reprise-taskmgr-helper";
/// Characters of a name read off `/proc` or a desktop entry that the box shows.
const NAME_MAX: usize = 40;
/// Characters of polkit's message shown when the box cannot name the process; the message holds
/// a command line the caller wrote.
const MESSAGE_MAX: usize = 512;
/// Where the inspect box reads a Reprise program's desktop entry; root-owned, unlike the user's
/// and `XDG_DATA_DIRS`.
const SYSTEM_APPS: [&str; 2] = ["/usr/share/applications", "/usr/local/share/applications"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Signal {
    Term,
    Kill,
}

/// An End Process request: the helper signals `pid` while it started at `start`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Target {
    pid: u32,
    start: u64,
    signal: Signal,
}

/// A pkexec `/proc/<pid>/cmdline` running exactly `<helper> --end-process PID START TERM|KILL`,
/// numbers as the helper takes them (pid above 1 and within `pid_t`); None for any other, pkexec's
/// own options included.
fn parse_end(cmdline: &[u8]) -> Option<Target> {
    let args = std::str::from_utf8(cmdline.strip_suffix(b"\0")?).ok()?;
    let args: Vec<&str> = args.split('\0').collect();
    let [_pkexec, HELPER, "--end-process", pid, start, signal] = args[..] else {
        return None;
    };
    Some(Target {
        pid: u32::try_from(decimal(pid)?)
            .ok()
            .filter(|&p| p > 1 && i32::try_from(p).is_ok())?,
        start: decimal(start)?,
        signal: match signal {
            "TERM" => Signal::Term,
            "KILL" => Signal::Kill,
            _ => return None,
        },
    })
}

/// ASCII digits with no sign and no leading zero but "0" itself.
fn decimal(s: &str) -> Option<u64> {
    let canonical =
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0'));
    canonical.then(|| s.parse().ok()).flatten()
}

#[derive(Debug, PartialEq, Eq)]
struct Seen {
    name: String,
    euid: u32,
}

/// What `/proc` shows of the process an End request names.
#[derive(Debug, PartialEq, Eq)]
enum Found {
    Running(Seen),
    /// Its `stat` reads a later start time: the process asked for ended and the pid is another
    /// process now.
    StartDiffers,
}

/// Process `pid` under `proc` checked against `start`; None when its entry cannot be read, as
/// for a process that is gone or one `hidepid` hides, or when `start` is later than the one it
/// reads, since a process could still start there. Both files are read through one open of its
/// directory, so a pid reused meanwhile cannot mix two processes.
fn seen(proc: &Path, pid: u32, start: u64) -> Option<Found> {
    let dir = File::open(proc.join(pid.to_string())).ok()?;
    let stat = text(read_at(&dir, c"stat")?);
    let (name, started) = parse_stat(&stat)?;
    if started != start {
        return (start < started).then_some(Found::StartDiffers);
    }
    Some(Found::Running(Seen {
        name: printable(name),
        euid: effective_uid(&text(read_at(&dir, c"status")?))?,
    }))
}

/// The command line of process `pid` under `proc` while it runs with euid 0.
fn root_cmdline(proc: &Path, pid: u32) -> Option<Vec<u8>> {
    let dir = File::open(proc.join(pid.to_string())).ok()?;
    if effective_uid(&text(read_at(&dir, c"status")?))? != 0 {
        return None;
    }
    read_at(&dir, c"cmdline")
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).into_owned()
}

fn read_at(dir: &File, name: &std::ffi::CStr) -> Option<Vec<u8>> {
    // SAFETY: `name` is NUL-terminated and `dir` stays open across the call.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if fd < 0 {
        return None;
    }
    // SAFETY: openat just returned `fd`, owned by nothing else.
    let file = unsafe { File::from_raw_fd(fd) };
    let mut bytes = Vec::new();
    file.take(64 * 1024).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The name and start time of a `/proc/<pid>/stat` line. The name sits between the first `(` and
/// the last `)`, since it may hold either; the start time is the 22nd field.
fn parse_stat(s: &str) -> Option<(&str, u64)> {
    let open = s.find('(')?;
    let close = s.rfind(')')?;
    let name = s.get(open + 1..close)?;
    let start = s[close + 1..].split_whitespace().nth(19)?.parse().ok()?;
    Some((name, start))
}

/// The effective uid on `/proc/<pid>/status`'s `Uid:` line (real, effective, saved, fs).
fn effective_uid(status: &str) -> Option<u32> {
    let line = status.lines().find_map(|l| l.strip_prefix("Uid:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// Combining marks drawn on one character past this many are dropped.
const MARKS_MAX: usize = 2;

/// `s` with each control, format, separator or blank character as `?` and runs of combining
/// marks cut to [`MARKS_MAX`], at most `max` characters with "..." after.
fn shown(s: &str, max: usize) -> String {
    let mut out = String::new();
    let (mut count, mut marks) = (0, 0);
    for c in s.chars() {
        if combining(c) {
            marks += 1;
            if marks > MARKS_MAX {
                continue;
            }
        } else {
            marks = 0;
        }
        if count == max {
            out.push_str("...");
            break;
        }
        out.push(if c.is_control() || invisible(c) {
            '?'
        } else {
            c
        });
        count += 1;
    }
    out
}

fn printable(s: &str) -> String {
    shown(s, NAME_MAX)
}

/// Unicode's format characters (bidi controls, zero widths, tags, shorthand and hieroglyph
/// controls), the line and paragraph separators, variation selectors and the letters that draw
/// blank, which would reorder, hide or fake the text around them.
fn invisible(c: char) -> bool {
    matches!(c,
        '\u{AD}'
        | '\u{34F}'
        | '\u{600}'..='\u{605}'
        | '\u{61C}'
        | '\u{6DD}'
        | '\u{70F}'
        | '\u{115F}'..='\u{1160}'
        | '\u{180B}'..='\u{180F}'
        | '\u{200B}'..='\u{200F}'
        | '\u{2028}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}'
        | '\u{2800}'
        | '\u{3164}'
        | '\u{FE00}'..='\u{FE0F}'
        | '\u{FEFF}'
        | '\u{FFA0}'
        | '\u{FFF9}'..='\u{FFFB}'
        | '\u{13430}'..='\u{1343F}'
        | '\u{1BCA0}'..='\u{1BCA3}'
        | '\u{E0001}'
        | '\u{E0020}'..='\u{E007F}'
        | '\u{E0100}'..='\u{E01EF}')
}

/// The common blocks of combining marks.
fn combining(c: char) -> bool {
    matches!(c,
        '\u{300}'..='\u{36F}'
        | '\u{483}'..='\u{489}'
        | '\u{591}'..='\u{5BD}'
        | '\u{610}'..='\u{61A}'
        | '\u{64B}'..='\u{65F}'
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}'
        | '\u{FE20}'..='\u{FE2F}')
}

/// The text the box shows for `action_id` in place of polkit's `message`; None keeps `message`.
/// `caller` and `subject` are the pids polkitd names. Reads `/proc`, NSS and desktop entries.
pub fn message(
    action_id: &str,
    message: &str,
    caller: Option<u32>,
    subject: Option<u32>,
) -> Option<String> {
    match action_id {
        END_ACTION => Some(end_message(Path::new("/proc"), message, caller)),
        INSPECT_ACTION => {
            let program = program_name(subject?)?;
            Some(crate::tr!("polkit-inspect", program = program))
        }
        _ => None,
    }
}

/// The End Process box's text for the request pkexec `caller` under `proc` makes: the process
/// named, or polkit's `message` with a line saying it is not found (the pid started after the
/// asked start, so the helper ends nothing) or that the agent could not check which process it is.
fn end_message(proc: &Path, message: &str, caller: Option<u32>) -> String {
    let target = caller
        .and_then(|pid| root_cmdline(proc, pid))
        .and_then(|cmdline| parse_end(&cmdline));
    let found = target.and_then(|t| Some((t, seen(proc, t.pid, t.start)?)));
    let note = match found {
        Some((t, Found::Running(seen))) => return named(t, seen),
        Some((_, Found::StartDiffers)) => crate::tr!("polkit-process-not-found"),
        None => crate::tr!("polkit-process-unchecked"),
    };
    format!("{}\n{note}", shown(message, MESSAGE_MAX))
}

fn named(t: Target, seen: Seen) -> String {
    let user =
        crate::agent::user_name(seen.euid).map_or_else(|| seen.euid.to_string(), |u| printable(&u));
    let signal = match t.signal {
        Signal::Term => "end",
        Signal::Kill => "kill",
    };
    crate::tr!(
        "polkit-end-process",
        signal = signal,
        name = seen.name,
        pid = t.pid,
        user = user,
    )
}

/// The program `pid` runs: a Reprise program's desktop entry name, else its executable's file name.
fn program_name(pid: u32) -> Option<String> {
    let pid = i32::try_from(pid).ok()?;
    let name = match reprisefs::multicall::program_of(pid) {
        Some(program) => entry_name(program).unwrap_or_else(|| program.to_string()),
        None => {
            let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
            exe.file_name()?.to_string_lossy().into_owned()
        }
    };
    Some(printable(&name))
}

fn entry_name(program: &str) -> Option<String> {
    use reprisefs::apps::{DesktopId, find_file_in, parse_desktop_any, read_desktop_file};
    let id = DesktopId::named(program)?;
    let dirs: Vec<PathBuf> = SYSTEM_APPS.iter().map(PathBuf::from).collect();
    let text = read_desktop_file(&find_file_in(&dirs, &id)?).ok()?;
    Some(parse_desktop_any(&text, &id)?.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// pkexec's `/proc/<pid>/cmdline` for `args`: each ended by a NUL.
    fn cmdline(args: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for a in args {
            out.extend_from_slice(a.as_bytes());
            out.push(0);
        }
        out
    }

    /// pkexec running the helper's End with `rest` after `--end-process`.
    fn end(rest: &[&str]) -> Vec<u8> {
        let mut args = vec!["pkexec", HELPER, "--end-process"];
        args.extend_from_slice(rest);
        cmdline(&args)
    }

    #[test]
    fn helper_is_the_path_the_helper_and_its_policy_install() {
        let lib = include_str!("../../taskmgr-helper/src/lib.rs");
        assert!(lib.contains(&format!("pub const PATH: &str = \"{HELPER}\";")));
        let policy = include_str!("../../../../data/polkit-1/actions/org.reprise.taskmgr.policy");
        let exec_path = format!("\"org.freedesktop.policykit.exec.path\">{HELPER}</annotate>");
        assert_eq!(policy.matches(&exec_path).count(), 2, "both actions");
        assert!(policy.contains(&format!("<action id=\"{END_ACTION}\">")));
        assert!(policy.contains(&format!("<action id=\"{INSPECT_ACTION}\">")));
    }

    #[test]
    fn the_exact_end_command_line_parses() {
        assert_eq!(
            parse_end(&end(&["812", "4567", "TERM"])),
            Some(Target {
                pid: 812,
                start: 4567,
                signal: Signal::Term
            })
        );
        assert_eq!(
            parse_end(&end(&["2", "0", "KILL"])).map(|t| t.signal),
            Some(Signal::Kill)
        );
    }

    /// Forms pkexec still runs the helper for: its options, and a program found on PATH.
    fn pkexec_forms() -> Vec<(&'static str, Vec<u8>)> {
        let with = |before: &[&'static str], program: &'static str| {
            let mut args = vec!["pkexec"];
            args.extend_from_slice(before);
            args.extend_from_slice(&[program, "--end-process", "812", "4567", "KILL"]);
            cmdline(&args)
        };
        vec![
            ("--keep-cwd", with(&["--keep-cwd"], HELPER)),
            (
                "--disable-internal-agent",
                with(&["--disable-internal-agent"], HELPER),
            ),
            ("--user root", with(&["--user", "root"], HELPER)),
            ("on PATH", with(&[], "reprise-taskmgr-helper")),
            (
                "another spelling",
                with(&[], "/usr/lib/reprise//reprise-taskmgr-helper"),
            ),
        ]
    }

    #[test]
    fn any_other_end_command_line_is_refused() {
        let mut refused: Vec<(&str, Vec<u8>)> = vec![
            ("extra argument", end(&["812", "4567", "TERM", "x"])),
            ("missing signal", end(&["812", "4567"])),
            ("reordered", end(&["4567", "TERM", "812"])),
            ("two in one", end(&["812 4567", "TERM"])),
            ("lower case signal", end(&["812", "4567", "term"])),
            ("other signal", end(&["812", "4567", "HUP"])),
            ("sign", end(&["+812", "4567", "TERM"])),
            ("leading zero", end(&["0812", "4567", "TERM"])),
            ("negative", end(&["-1", "4567", "TERM"])),
            ("pid 0", end(&["0", "4567", "TERM"])),
            ("pid 1", end(&["1", "4567", "TERM"])),
            ("past pid_t", end(&["2147483648", "4567", "TERM"])),
            ("past u64", end(&["812", "18446744073709551616", "TERM"])),
            ("start leading zero", end(&["812", "04567", "TERM"])),
            ("start not a number", end(&["812", "45x67", "TERM"])),
            ("empty start", end(&["812", "", "TERM"])),
            ("inspect", cmdline(&["pkexec", HELPER, "--inspect"])),
            (
                "no final NUL",
                end(&["812", "4567", "TERM"])
                    .split_last()
                    .unwrap()
                    .1
                    .to_vec(),
            ),
            (
                "not UTF-8",
                [end(&["812", "4567", "TERM"]), b"\xff\0".to_vec()].concat(),
            ),
            ("empty", Vec::new()),
        ];
        refused.extend(pkexec_forms());
        for (why, line) in refused {
            assert_eq!(parse_end(&line), None, "{why}");
        }
    }

    #[test]
    fn stat_names_read_past_parentheses_and_spaces() {
        let tail = "S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 777 19";
        assert_eq!(
            parse_stat(&format!("42 (a) (b c)) {tail}")),
            Some(("a) (b c)", 777))
        );
    }

    #[test]
    fn names_lose_hiding_characters_and_stay_short() {
        assert_eq!(printable("ss\nhd\u{202E}x\u{200B}\u{2028}"), "ss?hd?x??");
        assert_eq!(
            printable("a\u{3164}b\u{2800}c\u{FE0F}d\u{1BCA0}e\u{13430}f\u{E0100}"),
            "a?b?c?d?e?f?"
        );
        assert_eq!(
            printable("e\u{301}\u{302}\u{303}\u{304}x"),
            "e\u{301}\u{302}x"
        );
        assert_eq!(
            printable("Gestionnaire des tâches"),
            "Gestionnaire des tâches"
        );
        let long = "a".repeat(NAME_MAX + 5);
        assert_eq!(printable(&long), format!("{}...", "a".repeat(NAME_MAX)));
        assert_eq!(printable(&"b".repeat(NAME_MAX)), "b".repeat(NAME_MAX));
    }

    const STAT: &str = "812 (ssh\u{202E}d) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 4567 19";
    const STATUS: &str = "Name:\tsshd\nUid:\t1000\t0\t0\t0\nGid:\t0\t0\t0\t0\n";
    const ROOT_STATUS: &str = "Uid:\t1000\t0\t0\t0\n";
    const USER_STATUS: &str = "Uid:\t1000\t1000\t1000\t1000\n";
    /// The pid of the fixture's caller, pkexec.
    const CALLER: u32 = 900;

    /// A `/proc` holding the target 812 and a caller [`CALLER`] with `status` and `cmdline`.
    fn fixture(tag: &str, status: &str, cmdline: &[u8]) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("reprise-polkit-{tag}-{}", std::process::id()));
        let target = root.join("812");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("stat"), STAT).unwrap();
        std::fs::write(target.join("status"), STATUS).unwrap();
        let caller = root.join(CALLER.to_string());
        std::fs::create_dir_all(&caller).unwrap();
        std::fs::write(caller.join("status"), status).unwrap();
        std::fs::write(caller.join("cmdline"), cmdline).unwrap();
        root
    }

    #[test]
    fn a_process_is_named_by_its_own_entry_only_while_its_start_matches() {
        let root = fixture("seen", ROOT_STATUS, b"");
        let running = Found::Running(Seen {
            name: "ssh?d".into(),
            euid: 0,
        });
        assert_eq!(seen(&root, 812, 4567), Some(running));
        assert_eq!(seen(&root, 812, 4566), Some(Found::StartDiffers));
        assert_eq!(seen(&root, 812, 4568), None, "a start still to come");
        assert_eq!(seen(&root, 813, 4567), None, "no such pid");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_agents_own_process_is_seen() {
        let pid = std::process::id();
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
        let (name, start) = parse_stat(&stat).unwrap();
        // SAFETY: geteuid has no preconditions.
        let euid = unsafe { libc::geteuid() };
        let running = Found::Running(Seen {
            name: printable(name),
            euid,
        });
        assert_eq!(seen(Path::new("/proc"), pid, start), Some(running));
    }

    fn end_box(tag: &str, status: &str, cmdline: &[u8], message: &str) -> String {
        let root = fixture(tag, status, cmdline);
        let shown = end_message(&root, message, Some(CALLER));
        std::fs::remove_dir_all(root).unwrap();
        shown
    }

    const NOT_FOUND: &str = "The process could not be found. It may have ended.";
    const UNCHECKED: &str = "Reprise could not check which process this ends.";

    #[test]
    fn the_end_box_names_the_process_pkexec_runs_the_helper_for() {
        let term = end_box("term", ROOT_STATUS, &end(&["812", "4567", "TERM"]), "m");
        assert_eq!(term, "End ssh?d (PID 812, running as root)?");
        let kill = end_box("kill", ROOT_STATUS, &end(&["812", "4567", "KILL"]), "m");
        assert_eq!(kill, "Kill ssh?d (PID 812, running as root)?");
    }

    #[test]
    fn the_end_box_says_not_found_only_when_the_pid_started_after_the_asked_start() {
        let line = end(&["812", "4566", "TERM"]);
        let shown = end_box("earlier", ROOT_STATUS, &line, "Generic.");
        assert_eq!(shown, format!("Generic.\n{NOT_FOUND}"));
        let line = end(&["812", "4568", "TERM"]);
        let shown = end_box("later", ROOT_STATUS, &line, "Generic.");
        assert_eq!(shown, format!("Generic.\n{UNCHECKED}"));
    }

    #[test]
    fn the_end_box_says_it_could_not_check_when_it_cannot_read_or_parse_the_request() {
        let mut cases = pkexec_forms();
        cases.push(("gone or hidden target", end(&["813", "4567", "TERM"])));
        cases.push(("extra argument", end(&["812", "4567", "TERM", "x"])));
        for (why, line) in cases {
            let shown = end_box("unparsed", ROOT_STATUS, &line, "Generic.");
            assert_eq!(shown, format!("Generic.\n{UNCHECKED}"), "{why}");
        }
        let line = end(&["812", "4567", "TERM"]);
        let user = end_box("user", USER_STATUS, &line, "Generic.");
        assert_eq!(
            user,
            format!("Generic.\n{UNCHECKED}"),
            "caller without euid 0"
        );
        let root = fixture("hidden", ROOT_STATUS, &line);
        for (why, caller) in [("hidden caller", Some(CALLER + 1)), ("no caller", None)] {
            let shown = end_message(&root, "Generic.", caller);
            assert_eq!(shown, format!("Generic.\n{UNCHECKED}"), "{why}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn polkits_message_under_an_unchecked_box_is_shown_cut_and_visible() {
        let line = cmdline(&["pkexec", "--keep-cwd"]);
        let spoof = end_box("spoof", ROOT_STATUS, &line, "Run `x\nEnd sshd?'.");
        assert_eq!(spoof, format!("Run `x?End sshd?'.\n{UNCHECKED}"));
        let long = end_box("long", ROOT_STATUS, &line, &"a".repeat(MESSAGE_MAX * 4));
        assert_eq!(long, format!("{}...\n{UNCHECKED}", "a".repeat(MESSAGE_MAX)));
    }

    #[test]
    fn other_actions_keep_polkits_message() {
        assert_eq!(
            message("org.freedesktop.policykit.exec", "m", Some(1), Some(1)),
            None
        );
        assert_eq!(message(INSPECT_ACTION, "m", None, None), None);
    }

    #[test]
    fn the_inspect_box_names_the_asking_programs_executable() {
        let exe = std::env::current_exe().unwrap();
        let file = exe.file_name().unwrap().to_string_lossy();
        let shown = message(INSPECT_ACTION, "m", None, Some(std::process::id())).unwrap();
        assert_eq!(
            shown,
            format!(
                "{} wants to show details for every user's processes.",
                printable(&file)
            )
        );
    }
}
