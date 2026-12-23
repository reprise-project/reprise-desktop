//! The box for Task Manager's two helper actions names what the action touches, read by the agent
//! itself from `/proc`: End Process every process the helper will signal, Show details for all
//! processes the program asking.
//!
//! What it trusts: polkitd, the only caller `check_caller` lets in, sends the action id and the
//! caller and subject pids. polkitd does not pass pkexec's `command_line` on, so the agent reads
//! the arguments from the caller's `/proc/<pid>/cmdline` while the caller runs with euid 0. That
//! is pkexec or another setuid-root program the user started; neither can be written or traced by
//! the desktop user. Only pkexec runs the helper, and only for its own request with exactly those
//! arguments, so a named box over another caller's request runs nothing. Name, owner and start
//! time come from each target's own `/proc` entry, never from the caller. A request lists up to
//! [`MAX_TARGETS`] processes and the box shows every pid the helper may signal, a row each: a
//! process that has ended or that the helper refuses on a row saying so, and when any target
//! cannot be checked, a could-not-check line above the rows. A request the agent cannot parse
//! shows polkit's message under that line: pkexec also takes forms [`parse_end`] refuses (its
//! options, a program found on PATH), and those still end the processes.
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
/// Characters of polkit's message shown when the agent cannot parse the request; the message
/// holds a command line the caller wrote. pkexec still runs the helper for forms the agent
/// cannot parse (its own options before the helper), so the cap holds the longest message for a
/// command line the helper takes ([`longest_end_message`]).
pub(crate) const MESSAGE_MAX: usize = 768;
/// Where the inspect box reads a Reprise program's desktop entry; root-owned, unlike the user's
/// and `XDG_DATA_DIRS`.
const SYSTEM_APPS: [&str; 2] = ["/usr/share/applications", "/usr/local/share/applications"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Signal {
    Term,
    Kill,
}

/// The most processes one End request lists, the helper's `privs::MAX_TARGETS`.
pub(crate) const MAX_TARGETS: usize = 16;

/// An End Process request: the helper signals each `(pid, start)` in `targets` while that pid's
/// process started at `start`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct End {
    signal: Signal,
    targets: Vec<(u32, u64)>,
}

/// A pkexec `/proc/<pid>/cmdline` running exactly
/// `<helper> --end-process TERM|KILL PID START [PID START]...`, as the helper takes it: one to
/// [`MAX_TARGETS`] pairs, no pid twice, each pid above 1 and within `pid_t`. None for any other,
/// pkexec's own options included.
fn parse_end(cmdline: &[u8]) -> Option<End> {
    let args = std::str::from_utf8(cmdline.strip_suffix(b"\0")?).ok()?;
    let args: Vec<&str> = args.split('\0').collect();
    let [_pkexec, HELPER, "--end-process", signal, ref list @ ..] = args[..] else {
        return None;
    };
    let signal = match signal {
        "TERM" => Signal::Term,
        "KILL" => Signal::Kill,
        _ => return None,
    };
    let (pairs, odd) = list.as_chunks::<2>();
    if pairs.is_empty() || !odd.is_empty() || pairs.len() > MAX_TARGETS {
        return None;
    }
    let targets: Vec<(u32, u64)> = (pairs.iter())
        .map(|[pid, start]| {
            let pid = u32::try_from(decimal(pid)?)
                .ok()
                .filter(|&p| p > 1 && i32::try_from(p).is_ok())?;
            Some((pid, decimal(start)?))
        })
        .collect::<Option<_>>()?;
    let twice = (targets.iter().enumerate())
        .any(|(i, (pid, _))| targets[..i].iter().any(|(p, _)| p == pid));
    (!twice).then_some(End { signal, targets })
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

/// What `/proc` shows of a process an End request names, as the helper would treat it.
#[derive(Debug, PartialEq, Eq)]
enum Found {
    /// Running with the asked start: the helper signals it.
    Running(Seen),
    /// No process at its pid can have the asked start any more, so the helper signals none.
    Gone,
    /// A kernel thread, which the helper refuses, or a thread other than its process's first,
    /// which it cannot open; named by its `stat`.
    Refused(String),
}

/// `PF_KTHREAD` in `/proc/<pid>/stat`'s flags.
const KERNEL_THREAD: u64 = 0x0020_0000;

/// Process `pid` under `proc` checked against `start`, `clock` read before this call, and
/// `sees_all` whether `proc` hides no process from the agent ([`hides_nothing`]). None when its
/// entry cannot be read, as for a process `hidepid` hides, or when a process could still start
/// there at `start`. Both files are read through one open of its directory, so a pid reused
/// meanwhile cannot mix two processes.
fn seen(proc: &Path, pid: u32, start: u64, clock: Clock, sees_all: bool) -> Option<Found> {
    // A process that takes the pid after `now` was read starts at `now` or later.
    let past = start < clock.now;
    // A fork has its start time before its entry shows, so a missing entry counts only once its
    // start is a second past.
    let long_past = start.saturating_add(clock.hz) < clock.now;
    let dir = match File::open(proc.join(pid.to_string())) {
        Ok(dir) => dir,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && sees_all && long_past => {
            return Some(Found::Gone);
        }
        Err(_) => return None,
    };
    let stat = text(read_at(&dir, c"stat")?);
    let (name, flags, started) = parse_stat(&stat)?;
    if started != start {
        return (past || start < started).then_some(Found::Gone);
    }
    let status = text(read_at(&dir, c"status")?);
    let name = printable(name);
    if flags & KERNEL_THREAD != 0 || status_field(&status, "Tgid:", 0)? != pid {
        return Some(Found::Refused(name));
    }
    Some(Found::Running(Seen {
        name,
        euid: effective_uid(&status)?,
    }))
}

/// CLOCK_BOOTTIME as `now` in the clock ticks `/proc/<pid>/stat` counts start times in, `hz` of
/// them a second.
#[derive(Clone, Copy, Debug)]
struct Clock {
    now: u64,
    hz: u64,
}

/// The [`Clock`] now; `now` 0 when unread, so no start counts as past.
fn boot_clock() -> Clock {
    let unread = Clock { now: 0, hz: 0 };
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a timespec the call writes.
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) } != 0 {
        return unread;
    }
    // SAFETY: sysconf has no preconditions.
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    match (
        u64::try_from(ts.tv_sec),
        u64::try_from(ts.tv_nsec),
        u64::try_from(hz),
    ) {
        (Ok(secs), Ok(nanos), Ok(hz)) => Clock {
            now: secs * hz + nanos * hz / 1_000_000_000,
            hz,
        },
        _ => unread,
    }
}

/// Whether the last mount at `at` in `mountinfo` (`/proc/self/mountinfo`'s text) is a proc file
/// system without `hidepid`, so every process has an entry the agent can look up.
fn hides_nothing(mountinfo: &str, at: &str) -> bool {
    let Some(line) = mountinfo.lines().rfind(|l| l.split(' ').nth(4) == Some(at)) else {
        return false;
    };
    let Some((_, fs)) = line.split_once(" - ") else {
        return false;
    };
    let fs: Vec<&str> = fs.split(' ').collect();
    fs.first() == Some(&"proc")
        && fs
            .get(2)
            .is_some_and(|opts| !opts.split(',').any(|o| o.starts_with("hidepid=")))
}

/// The command line of process `pid` under `proc` while it runs with euid 0.
pub(crate) fn root_cmdline(proc: &Path, pid: u32) -> Option<Vec<u8>> {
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

/// The name, flags and start time of a `/proc/<pid>/stat` line. The name sits between the first
/// `(` and the last `)`, since it may hold either; flags are the 9th field, the start the 22nd.
fn parse_stat(s: &str) -> Option<(&str, u64, u64)> {
    let open = s.find('(')?;
    let close = s.rfind(')')?;
    let name = s.get(open + 1..close)?;
    let f: Vec<&str> = s[close + 1..].split_whitespace().collect();
    Some((name, f.get(6)?.parse().ok()?, f.get(19)?.parse().ok()?))
}

/// Number `n` on `/proc/<pid>/status`'s line starting `key`.
fn status_field(status: &str, key: &str, n: usize) -> Option<u32> {
    let line = status.lines().find_map(|l| l.strip_prefix(key))?;
    line.split_whitespace().nth(n)?.parse().ok()
}

/// The effective uid on `/proc/<pid>/status`'s `Uid:` line (real, effective, saved, fs).
fn effective_uid(status: &str) -> Option<u32> {
    status_field(status, "Uid:", 1)
}

/// Combining marks drawn on one character past this many are dropped.
const MARKS_MAX: usize = 2;

/// `s` with each control, format, separator or blank character as `?` and runs of combining
/// marks cut to [`MARKS_MAX`], at most `max` characters with "..." after.
pub(crate) fn shown(s: &str, max: usize) -> String {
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
        END_ACTION => {
            let clock = boot_clock();
            let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
            let sees_all = hides_nothing(&mountinfo, "/proc");
            Some(end_message(
                Path::new("/proc"),
                message,
                caller,
                clock,
                sees_all,
            ))
        }
        INSPECT_ACTION => {
            let program = program_name(subject?)?;
            Some(crate::tr!("polkit-inspect", program = program))
        }
        _ => None,
    }
}

/// The End Process box's text for the request pkexec `caller` under `proc` makes, `clock` and
/// `sees_all` as in [`seen`]: a row for every process it lists, under a could-not-check line when
/// any cannot be checked, one sentence for one process running, or polkit's `message` under that
/// line when the request cannot be read.
fn end_message(
    proc: &Path,
    message: &str,
    caller: Option<u32>,
    clock: Clock,
    sees_all: bool,
) -> String {
    let end = caller
        .and_then(|pid| root_cmdline(proc, pid))
        .and_then(|cmdline| parse_end(&cmdline));
    let Some(end) = end else {
        let note = crate::tr!("polkit-process-unchecked", count = 0);
        return format!("{}\n{note}", shown(message, MESSAGE_MAX));
    };
    let found: Vec<Option<Found>> = (end.targets.iter())
        .map(|&(pid, start)| seen(proc, pid, start, clock, sees_all))
        .collect();
    named(&end, &found)
}

/// The box's text for `end`'s targets as `found` reads them, in the same order: one sentence for
/// one process running, else a sentence over a row each, under a could-not-check line when any
/// is None.
fn named(end: &End, found: &[Option<Found>]) -> String {
    let signal = match end.signal {
        Signal::Term => "end",
        Signal::Kill => "kill",
    };
    let user = |euid: u32| {
        crate::agent::user_name(euid).map_or_else(|| euid.to_string(), |u| printable(&u))
    };
    if let ([(pid, _)], [Some(Found::Running(seen))]) = (&end.targets[..], found) {
        return crate::tr!(
            "polkit-end-process",
            signal = signal,
            name = seen.name.clone(),
            pid = *pid,
            user = user(seen.euid),
        );
    }
    let count = end.targets.len();
    let mut lines = Vec::new();
    if found.iter().any(Option::is_none) {
        lines.push(crate::tr!("polkit-process-unchecked", count = count));
    }
    lines.push(crate::tr!(
        "polkit-end-processes",
        signal = signal,
        count = count
    ));
    for (&(pid, _), found) in end.targets.iter().zip(found) {
        lines.push(match found {
            Some(Found::Running(seen)) => crate::tr!(
                "polkit-end-process-row",
                name = seen.name.clone(),
                pid = pid,
                user = user(seen.euid),
            ),
            Some(Found::Gone) => crate::tr!("polkit-end-process-gone", pid = pid),
            Some(Found::Refused(name)) => {
                crate::tr!("polkit-end-process-refused", name = name.clone(), pid = pid)
            }
            None => crate::tr!("polkit-end-process-unchecked", pid = pid),
        });
    }
    lines.join("\n")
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

/// Polkit's End message for the helper's command line `args` after `--end-process`, from the
/// policy file.
#[cfg(test)]
fn policy_end_message(args: &[&str]) -> String {
    let policy = include_str!("../../../../data/polkit-1/actions/org.reprise.taskmgr.policy");
    let action = &policy[policy
        .find(&format!("<action id=\"{END_ACTION}\">"))
        .unwrap()..];
    let template = action.split_once("<message>").unwrap().1;
    let template = template.split_once("</message>").unwrap().0;
    let command_line = format!("{HELPER} --end-process {}", args.join(" "));
    template.replace("$(command_line)", &command_line)
}

/// The longest command line the helper takes after `--end-process`: [`MAX_TARGETS`] pairs at the
/// largest numbers.
#[cfg(test)]
fn longest_end_args() -> Vec<String> {
    let pairs = (0..MAX_TARGETS as u32)
        .flat_map(|i| [(i32::MAX as u32 - i).to_string(), u64::MAX.to_string()]);
    std::iter::once("KILL".to_string()).chain(pairs).collect()
}

/// Polkit's End message for [`longest_end_args`].
#[cfg(test)]
pub(crate) fn longest_end_message() -> String {
    let args = longest_end_args();
    policy_end_message(&args.iter().map(String::as_str).collect::<Vec<_>>())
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
    fn the_cap_is_the_helpers() {
        let privs = include_str!("../../taskmgr-helper/src/privs.rs");
        assert!(privs.contains(&format!("pub const MAX_TARGETS: usize = {MAX_TARGETS};")));
    }

    #[test]
    fn end_command_lines_parse_as_the_helper_parses_them() {
        let text = include_str!("../../taskmgr-helper/tests/end-args.txt");
        let lines: Vec<&str> = text.lines().filter(|l| !l.starts_with('#')).collect();
        assert!(lines.len() > 20);
        for line in lines {
            let (verdict, rest) = line.split_once(' ').unwrap_or((line, ""));
            let rest: Vec<&str> = match rest {
                "" => Vec::new(),
                r => r.split(',').collect(),
            };
            let parsed = parse_end(&end(&rest));
            assert_eq!(parsed.is_some(), verdict == "take", "{line}");
            let Some(parsed) = parsed else { continue };
            let signal = match parsed.signal {
                Signal::Term => "TERM",
                Signal::Kill => "KILL",
            };
            let pairs = (parsed.targets.iter()).flat_map(|(p, s)| [p.to_string(), s.to_string()]);
            let back: Vec<String> = std::iter::once(signal.to_string()).chain(pairs).collect();
            assert_eq!(back, rest, "{line} reads back as written");
        }
    }

    /// Forms pkexec still runs the helper for: its options, and a program found on PATH.
    fn pkexec_forms() -> Vec<(&'static str, Vec<u8>)> {
        let with = |before: &[&'static str], program: &'static str| {
            let mut args = vec!["pkexec"];
            args.extend_from_slice(before);
            args.extend_from_slice(&[program, "--end-process", "KILL", "812", "4567"]);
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
            ("inspect", cmdline(&["pkexec", HELPER, "--inspect"])),
            (
                "no final NUL",
                end(&["TERM", "812", "4567"])
                    .split_last()
                    .unwrap()
                    .1
                    .to_vec(),
            ),
            (
                "not UTF-8",
                [end(&["TERM", "812", "4567"]), b"\xff\0".to_vec()].concat(),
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
            Some(("a) (b c)", 6, 777))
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
    const STATUS: &str = "Name:\tsshd\nTgid:\t812\nUid:\t1000\t0\t0\t0\nGid:\t0\t0\t0\t0\n";
    const ROOT_STATUS: &str = "Uid:\t1000\t0\t0\t0\n";
    const USER_STATUS: &str = "Uid:\t1000\t1000\t1000\t1000\n";
    /// The pid of the fixture's caller, pkexec.
    const CALLER: u32 = 900;
    /// The clock when the fixture's requests are read, a second and more past every start it lists.
    const CLOCK: Clock = Clock {
        now: 10_000,
        hz: 100,
    };

    /// The second target, 813, a process of a uid with no name.
    const STAT_813: &str = "813 (worker) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 5000 19";
    const STATUS_813: &str = "Tgid:\t813\nUid:\t1000\t4000000\t4000000\t4000000\n";
    /// A kernel thread, 2.
    const STAT_2: &str = "2 (kthreadd) S 0 0 0 0 -1 2129984 0 0 0 0 0 0 0 0 20 0 1 0 3 0";
    const STATUS_2: &str = "Tgid:\t2\nUid:\t0\t0\t0\t0\n";
    /// A thread of 812 other than its first, 815.
    const STAT_815: &str = "815 (ssh-worker) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 4600 9";
    const STATUS_815: &str = "Tgid:\t812\nUid:\t0\t0\t0\t0\n";

    /// A `/proc` holding the targets 812 and 813, the kernel thread 2, the thread 815 and a caller
    /// [`CALLER`] with `status` and `cmdline`.
    fn fixture(tag: &str, status: &str, cmdline: &[u8]) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("reprise-polkit-{tag}-{}", std::process::id()));
        for (pid, stat, status) in [
            ("812", STAT, STATUS),
            ("813", STAT_813, STATUS_813),
            ("2", STAT_2, STATUS_2),
            ("815", STAT_815, STATUS_815),
        ] {
            let target = root.join(pid);
            std::fs::create_dir_all(&target).unwrap();
            std::fs::write(target.join("stat"), stat).unwrap();
            std::fs::write(target.join("status"), status).unwrap();
        }
        let caller = root.join(CALLER.to_string());
        std::fs::create_dir_all(&caller).unwrap();
        std::fs::write(caller.join("status"), status).unwrap();
        std::fs::write(caller.join("cmdline"), cmdline).unwrap();
        root
    }

    #[test]
    fn a_process_is_named_by_its_own_entry_only_while_its_start_matches() {
        let root = fixture("seen", ROOT_STATUS, b"");
        const NOW: u64 = CLOCK.now;
        let seen = |pid, start, now, sees_all| {
            let clock = Clock { now, ..CLOCK };
            seen(&root, pid, start, clock, sees_all)
        };
        let running = Found::Running(Seen {
            name: "ssh?d".into(),
            euid: 0,
        });
        assert_eq!(seen(812, 4567, NOW, true), Some(running));
        assert_eq!(
            seen(812, 4566, NOW, true),
            Some(Found::Gone),
            "started later"
        );
        assert_eq!(
            seen(812, 4568, NOW, true),
            Some(Found::Gone),
            "a past start"
        );
        assert_eq!(seen(812, 4568, 4568, true), None, "a start still to come");
        assert_eq!(seen(814, 4567, NOW, true), Some(Found::Gone), "no such pid");
        assert_eq!(seen(814, 4567, 4567, true), None, "no pid, a start to come");
        assert_eq!(
            seen(814, 4567, 4667, true),
            None,
            "no pid, a start within a second"
        );
        assert_eq!(seen(814, 4567, 4668, true), Some(Found::Gone));
        assert_eq!(
            seen(814, 4567, NOW, false),
            None,
            "no pid where some are hidden"
        );
        assert_eq!(
            seen(2, 3, NOW, true),
            Some(Found::Refused("kthreadd".into()))
        );
        assert_eq!(
            seen(815, 4600, NOW, true),
            Some(Found::Refused("ssh-worker".into())),
            "a thread other than its process's first"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_agents_own_process_is_seen_and_its_second_thread_refused() {
        let proc = Path::new("/proc");
        let read = |pid: u32| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
            let (name, _, start) = parse_stat(&stat).unwrap();
            (printable(name), start)
        };
        let pid = std::process::id();
        let (name, start) = read(pid);
        // SAFETY: geteuid has no preconditions.
        let euid = unsafe { libc::geteuid() };
        let running = Found::Running(Seen { name, euid });
        assert_eq!(seen(proc, pid, start, boot_clock(), true), Some(running));
        assert!(start <= boot_clock().now);

        let (tid_tx, tid_rx) = std::sync::mpsc::channel();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            // SAFETY: gettid has no preconditions.
            tid_tx.send(unsafe { libc::gettid() } as u32).unwrap();
            let _ = stop_rx.recv();
        });
        let tid = tid_rx.recv().unwrap();
        let (name, start) = read(tid);
        let refused = seen(proc, tid, start, boot_clock(), true);
        stop_tx.send(()).unwrap();
        thread.join().unwrap();
        assert_eq!(refused, Some(Found::Refused(name)));
    }

    fn end_box(tag: &str, status: &str, cmdline: &[u8], message: &str) -> String {
        let root = fixture(tag, status, cmdline);
        let shown = end_message(&root, message, Some(CALLER), CLOCK, true);
        std::fs::remove_dir_all(root).unwrap();
        shown
    }

    const UNCHECKED_ONE: &str = "Reprise could not check which process this ends.";
    const UNCHECKED: &str = "Reprise could not check which processes this ends.";

    #[test]
    fn the_end_box_names_the_process_pkexec_runs_the_helper_for() {
        let term = end_box("term", ROOT_STATUS, &end(&["TERM", "812", "4567"]), "m");
        assert_eq!(term, "End ssh?d (PID 812, running as root)?");
        let kill = end_box("kill", ROOT_STATUS, &end(&["KILL", "812", "4567"]), "m");
        assert_eq!(kill, "Kill ssh?d (PID 812, running as root)?");
    }

    #[test]
    fn the_end_box_names_every_process_of_a_list_on_a_row_of_its_own() {
        let line = end(&["TERM", "813", "5000", "812", "4567"]);
        let term = end_box("list", ROOT_STATUS, &line, "m");
        assert_eq!(
            term,
            "End these 2 processes?\n\
             worker (PID 813, running as 4000000)\n\
             ssh?d (PID 812, running as root)"
        );
        let line = end(&["KILL", "812", "4567", "813", "5000"]);
        let kill = end_box("killlist", ROOT_STATUS, &line, "m");
        assert!(
            kill.starts_with("Kill these 2 processes?\nssh?d (PID 812"),
            "{kill}"
        );
    }

    #[test]
    fn the_end_box_says_which_processes_ended_or_cannot_be_ended() {
        let line = end(&["TERM", "812", "4566"]);
        let gone = end_box("earlier", ROOT_STATUS, &line, "Generic.");
        assert_eq!(gone, "End this process?\nPID 812 (no longer running)");
        let line = end(&[
            "KILL", "812", "4567", "814", "5000", "2", "3", "815", "4600",
        ]);
        let mixed = end_box("mixed", ROOT_STATUS, &line, "Generic.");
        assert_eq!(
            mixed,
            "Kill these 4 processes?\n\
             ssh?d (PID 812, running as root)\n\
             PID 814 (no longer running)\n\
             kthreadd (PID 2, cannot be ended)\n\
             ssh-worker (PID 815, cannot be ended)"
        );
    }

    #[test]
    fn a_process_the_box_cannot_check_is_a_row_under_the_could_not_check_line() {
        let line = end(&["TERM", "812", "20000"]);
        let one = end_box("later", ROOT_STATUS, &line, "Generic.");
        assert_eq!(
            one,
            format!("{UNCHECKED_ONE}\nEnd this process?\nPID 812 (could not be checked)")
        );
        let line = end(&["KILL", "812", "4567", "813", "20000", "814", "5000"]);
        let list = end_box("laterlist", ROOT_STATUS, &line, "Generic.");
        assert_eq!(
            list,
            format!(
                "{UNCHECKED}\nKill these 3 processes?\n\
                 ssh?d (PID 812, running as root)\n\
                 PID 813 (could not be checked)\n\
                 PID 814 (no longer running)"
            )
        );
        let line = end(&["TERM", "812", "4567", "814", "5000"]);
        let root = fixture("hidepid", ROOT_STATUS, &line);
        let hidden = end_message(&root, "Generic.", Some(CALLER), CLOCK, false);
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(
            hidden,
            format!(
                "{UNCHECKED}\nEnd these 2 processes?\n\
                 ssh?d (PID 812, running as root)\n\
                 PID 814 (could not be checked)"
            ),
            "no entry where /proc may hide processes"
        );
    }

    #[test]
    fn only_a_proc_mount_without_hidepid_hides_nothing() {
        let line = |at: &str, fs: &str, opts: &str| {
            format!(
                "22 28 0:21 / {at} rw,nosuid,nodev,noexec,relatime shared:12 - {fs} proc {opts}"
            )
        };
        let plain = line("/proc", "proc", "rw");
        let hidden = line("/proc", "proc", "rw,hidepid=invisible,gid=10");
        let other = line("/sys", "sysfs", "rw");
        assert!(hides_nothing(
            &[other.clone(), plain.clone()].join("\n"),
            "/proc"
        ));
        assert!(!hides_nothing(&hidden, "/proc"));
        assert!(
            !hides_nothing(&[plain.clone(), hidden.clone()].join("\n"), "/proc"),
            "the last mount at /proc is the one seen"
        );
        assert!(hides_nothing(&[hidden, plain].join("\n"), "/proc"));
        assert!(!hides_nothing(&other, "/proc"), "no /proc mount");
        assert!(!hides_nothing(&line("/proc", "tmpfs", "rw"), "/proc"));
    }

    #[test]
    fn every_pid_of_a_capped_list_shows_whole_however_long_its_command_line() {
        let fakes = (0..MAX_TARGETS as u32 - 2).map(|i| (2147483647 - i, u64::MAX));
        let pairs: Vec<(u32, u64)> = fakes.chain([(813, 5000), (812, 4567)]).collect();
        let numbers: Vec<String> = (pairs.iter())
            .flat_map(|(pid, start)| [pid.to_string(), start.to_string()])
            .collect();
        let mut args = vec!["KILL"];
        args.extend(numbers.iter().map(String::as_str));
        let message = policy_end_message(&args);

        let shown = end_box("capped", ROOT_STATUS, &end(&args), &message);
        let lines: Vec<&str> = shown.lines().collect();
        assert_eq!(lines[..2], [UNCHECKED, "Kill these 16 processes?"]);
        let mut rows: Vec<String> = (pairs[..MAX_TARGETS - 2].iter())
            .map(|(pid, _)| format!("PID {pid} (could not be checked)"))
            .collect();
        rows.push("worker (PID 813, running as 4000000)".into());
        rows.push("ssh?d (PID 812, running as root)".into());
        assert_eq!(lines[2..], rows);
    }

    #[test]
    fn the_end_box_says_it_could_not_check_when_it_cannot_read_or_parse_the_request() {
        let mut cases = pkexec_forms();
        cases.push(("extra argument", end(&["TERM", "812", "4567", "x"])));
        for (why, line) in cases {
            let shown = end_box("unparsed", ROOT_STATUS, &line, "Generic.");
            assert_eq!(shown, format!("Generic.\n{UNCHECKED}"), "{why}");
        }
        let line = end(&["TERM", "812", "4567"]);
        let user = end_box("user", USER_STATUS, &line, "Generic.");
        assert_eq!(
            user,
            format!("Generic.\n{UNCHECKED}"),
            "caller without euid 0"
        );
        let root = fixture("hidden", ROOT_STATUS, &line);
        for (why, caller) in [("hidden caller", Some(CALLER + 1)), ("no caller", None)] {
            let shown = end_message(&root, "Generic.", caller, CLOCK, true);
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
    fn the_longest_message_for_a_list_the_helper_takes_shows_whole_under_pkexecs_options() {
        let message = longest_end_message();
        assert!(message.chars().count() <= MESSAGE_MAX, "{}", message.len());
        let args = longest_end_args();
        let mut line = vec!["pkexec", "--keep-cwd", HELPER, "--end-process"];
        line.extend(args.iter().map(String::as_str));
        let line = cmdline(&line);
        assert_eq!(parse_end(&line), None);
        let shown = end_box("longest", ROOT_STATUS, &line, &message);
        assert_eq!(shown, format!("{message}\n{UNCHECKED}"));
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
