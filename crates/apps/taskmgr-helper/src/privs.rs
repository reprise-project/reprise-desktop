//! The root the helper keeps: one capability per mode, in the effective and permitted sets and
//! the bounding set, none inheritable or ambient; securebits that give uid 0 nothing back on exec
//! or setuid; no new privileges; not dumpable; no descriptor but stdin, stdout and stderr.

use std::ffi::OsString;
use std::io;

use crate::proto::Signal;

pub const CAP_KILL: u32 = 5;
pub const CAP_SYS_PTRACE: u32 = 19;

/// What the helper was started for; each is its own polkit action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `--inspect`: facts and sockets of any process.
    Inspect,
    /// `--end-process`: End Process on the processes its command line lists.
    End,
}

/// The most processes one `--end-process` ends. The password box names every one on a row of
/// its own, so a request can hide none of them below the fold.
pub const MAX_TARGETS: usize = 16;

/// A process `--end-process` ends: `pid` while it is the one that started `start` ticks after
/// boot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub pid: u32,
    pub start: u64,
}

/// What `--end-process` ends: one to [`MAX_TARGETS`] processes, no pid twice, each with `signal`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ends {
    pub signal: Signal,
    pub targets: Vec<Target>,
}

/// The helper's command line: `--inspect`, or `--end-process TERM|KILL PID START [PID START]...`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Run {
    Inspect,
    End(Ends),
}

impl Run {
    /// The command line `args` (without the program); None for anything out of place. One pair
    /// out of place refuses the whole list.
    pub fn from_args(args: &[OsString]) -> Option<Run> {
        let args: Vec<&str> = args.iter().map(|a| a.to_str()).collect::<Option<_>>()?;
        match args[..] {
            ["--inspect"] => Some(Run::Inspect),
            ["--end-process", signal, ref list @ ..] => {
                let signal = Signal::from_arg(signal)?;
                let (pairs, odd) = list.as_chunks::<2>();
                if pairs.is_empty() || !odd.is_empty() || pairs.len() > MAX_TARGETS {
                    return None;
                }
                let targets: Vec<Target> = (pairs.iter())
                    .map(|[pid, start]| {
                        Some(Target {
                            pid: (u32::try_from(decimal(pid)?).ok())
                                .filter(|&p| p > 1 && i32::try_from(p).is_ok())?,
                            start: decimal(start)?,
                        })
                    })
                    .collect::<Option<_>>()?;
                let twice = (targets.iter().enumerate())
                    .any(|(i, t)| targets[..i].iter().any(|u| u.pid == t.pid));
                (!twice).then_some(Run::End(Ends { signal, targets }))
            }
            _ => None,
        }
    }

    pub fn args(&self) -> Vec<String> {
        match self {
            Run::Inspect => vec!["--inspect".into()],
            Run::End(e) => ["--end-process".into(), e.signal.arg().into()]
                .into_iter()
                .chain((e.targets.iter()).flat_map(|t| [t.pid.to_string(), t.start.to_string()]))
                .collect(),
        }
    }

    pub fn mode(&self) -> Mode {
        match self {
            Run::Inspect => Mode::Inspect,
            Run::End(_) => Mode::End,
        }
    }
}

/// A number written as the kernel and `to_string` write it: ASCII digits, no sign, no leading
/// zero but "0" itself.
fn decimal(s: &str) -> Option<u64> {
    let canonical =
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0'));
    canonical.then(|| s.parse().ok()).flatten()
}

impl Mode {
    /// The capability the mode keeps, as a mask.
    pub fn kept(self) -> u64 {
        match self {
            Mode::Inspect => 1 << CAP_SYS_PTRACE,
            Mode::End => 1 << CAP_KILL,
        }
    }
}

#[repr(C)]
struct Header {
    version: u32,
    pid: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Data {
    effective: u32,
    permitted: u32,
    inheritable: u32,
}

const CAPABILITY_VERSION_3: u32 = 0x2008_0522;

/// `SECBIT_NOROOT`, `SECBIT_NO_SETUID_FIXUP` and `SECBIT_NO_CAP_AMBIENT_RAISE`, each with its
/// lock, and `SECBIT_KEEP_CAPS` off and locked.
const SECUREBITS: libc::c_ulong = 0b1110_1111;

/// The two 32-bit words `capset` takes for effective and permitted `kept`, nothing inheritable.
fn sets(kept: u64) -> [Data; 2] {
    let word = |w: u64| Data {
        effective: w as u32,
        permitted: w as u32,
        inheritable: 0,
    };
    [word(kept), word(kept >> 32)]
}

fn check(r: libc::c_long) -> io::Result<()> {
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn prctl(op: libc::c_int, a: libc::c_ulong, b: libc::c_ulong) -> io::Result<libc::c_long> {
    // SAFETY: the prctl options used here take integers only; the unused arguments are zero.
    let r = libc::c_long::from(unsafe { libc::prctl(op, a, b, 0, 0) });
    check(r).map(|()| r)
}

/// The calling process's effective, permitted and inheritable sets, as masks.
pub fn current() -> io::Result<[u64; 3]> {
    let mut h = Header {
        version: CAPABILITY_VERSION_3,
        pid: 0,
    };
    let mut d = [Data::default(); 2];
    // SAFETY: capget writes two Data words for version 3, which `d` holds.
    check(unsafe { libc::syscall(libc::SYS_capget, &raw mut h, d.as_mut_ptr()) })?;
    let mask = |f: fn(&Data) -> u32| u64::from(f(&d[0])) | (u64::from(f(&d[1])) << 32);
    Ok([
        mask(|d| d.effective),
        mask(|d| d.permitted),
        mask(|d| d.inheritable),
    ])
}

/// Drops every capability but `kept` from the bounding, ambient, inheritable, permitted and
/// effective sets, sets [`SECUREBITS`], and checks the sets and bits read back so.
pub fn drop_all_but(kept: u64) -> io::Result<()> {
    // Bounding and securebits first: both need CAP_SETPCAP, which capset takes away.
    for cap in 0..64 {
        if kept & (1 << cap) != 0 {
            continue;
        }
        match prctl(libc::PR_CAPBSET_DROP, cap, 0) {
            Ok(_) => {}
            // Past the kernel's last capability.
            Err(e) if e.raw_os_error() == Some(libc::EINVAL) => break,
            Err(e) => return Err(e),
        }
    }
    prctl(libc::PR_SET_SECUREBITS, SECUREBITS, 0)?;
    prctl(
        libc::PR_CAP_AMBIENT,
        libc::PR_CAP_AMBIENT_CLEAR_ALL as libc::c_ulong,
        0,
    )?;
    let mut h = Header {
        version: CAPABILITY_VERSION_3,
        pid: 0,
    };
    let d = sets(kept);
    // SAFETY: capset reads two Data words for version 3, which `d` holds.
    check(unsafe { libc::syscall(libc::SYS_capset, &raw mut h, d.as_ptr()) })?;
    if current()? != [kept, kept, 0] {
        return Err(io::Error::other("the capability sets did not take"));
    }
    if prctl(libc::PR_GET_SECUREBITS, 0, 0)? != SECUREBITS as libc::c_long {
        return Err(io::Error::other("the securebits did not take"));
    }
    Ok(())
}

/// No new privileges, not dumpable, and every descriptor above stderr closed, so nothing but the
/// stdin and stdout pkexec was given reaches the helper.
pub fn lock_down() -> io::Result<()> {
    // SAFETY: closes descriptors this process owns; nothing holds one above 2 past this point.
    check(unsafe { libc::close_range(3, libc::c_uint::MAX, 0) }.into())?;
    prctl(libc::PR_SET_DUMPABLE, 0, 0)?;
    repriseconfine::no_new_privs()
}

/// Whether `/proc/self/status` text shows exactly `mode`'s capability in the effective, permitted
/// and bounding sets, none inheritable or ambient, no new privileges and a seccomp filter, and
/// for inspecting, SIGALRM neither ignored nor blocked, so the watchdog ends the process.
pub fn confined(status: &str, mode: Mode) -> bool {
    let kept = mode.kept();
    let field = |key: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
            .map(str::trim)
    };
    let caps = |key: &str| field(key).and_then(|v| u64::from_str_radix(v, 16).ok());
    [("CapEff", kept), ("CapPrm", kept), ("CapBnd", kept)]
        .into_iter()
        .chain([("CapInh", 0), ("CapAmb", 0)])
        .all(|(key, want)| caps(key) == Some(want))
        && field("NoNewPrivs") == Some("1")
        && field("Seccomp") == Some("2")
        && (mode != Mode::Inspect
            || ["SigIgn", "SigBlk"]
                .iter()
                .all(|key| caps(key).is_some_and(|m| m & SIGALRM_BIT == 0)))
}

/// SIGALRM's bit in `/proc/<pid>/status` signal masks.
const SIGALRM_BIT: u64 = 1 << (libc::SIGALRM - 1);

/// Reads the confinement back from `/proc/self/status` once every step ran; see [`confined`].
pub fn confirm(mode: Mode) -> io::Result<()> {
    let status = std::fs::read_to_string("/proc/self/status")?;
    if !confined(&status, mode) {
        return Err(io::Error::other("the confinement does not read back"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_mode_keeps_its_one_capability() {
        assert_eq!(Mode::Inspect.kept(), 1 << 19, "CAP_SYS_PTRACE");
        assert_eq!(Mode::End.kept(), 1 << 5, "CAP_KILL");
    }

    fn run(a: &[&str]) -> Option<Run> {
        Run::from_args(&a.iter().map(OsString::from).collect::<Vec<_>>())
    }

    /// Each line of `tests/end-args.txt`, which the polkit agent's tests read too: whether both
    /// take it, and the arguments after `--end-process`.
    fn end_args() -> Vec<(bool, Vec<&'static str>)> {
        let text = include_str!("../tests/end-args.txt");
        (text.lines())
            .filter(|l| !l.starts_with('#'))
            .map(|l| {
                let (verdict, args) = l.split_once(' ').unwrap_or((l, ""));
                let args = match args {
                    "" => Vec::new(),
                    a => a.split(',').collect(),
                };
                (verdict == "take", args)
            })
            .collect()
    }

    #[test]
    fn the_end_command_line_takes_a_signal_and_up_to_sixteen_distinct_pids_whole_or_not_at_all() {
        let lines = end_args();
        assert!(lines.iter().any(|(take, _)| *take) && lines.iter().any(|(take, _)| !*take));
        for (take, rest) in lines {
            let args: Vec<&str> = ["--end-process"].into_iter().chain(rest).collect();
            let parsed = run(&args);
            assert_eq!(parsed.is_some(), take, "{args:?}");
            let Some(parsed) = parsed else { continue };
            assert_eq!(parsed.mode(), Mode::End);
            assert_eq!(parsed.args(), args, "{args:?} reads back as written");
        }
        let three = run(&[
            "--end-process",
            "KILL",
            "812",
            "4567",
            "813",
            "4568",
            "900",
            "0",
        ]);
        let Some(Run::End(ends)) = three else {
            panic!("three targets");
        };
        assert_eq!(ends.signal, Signal::Kill);
        let targets: Vec<(u32, u64)> = ends.targets.iter().map(|t| (t.pid, t.start)).collect();
        assert_eq!(targets, [(812, 4567), (813, 4568), (900, 0)], "in order");
    }

    #[test]
    fn a_command_line_out_of_place_is_refused() {
        assert_eq!(run(&["--inspect"]), Some(Run::Inspect));
        assert_eq!(Run::Inspect.args(), ["--inspect"]);
        for bad in [
            &[][..],
            &["--end-process"],
            &["--inspect", "--end-process"],
            &["--inspect", "1"],
            &["-i"],
            &["--inspect="],
            &["--end-process", "4242", "98765", "TERM"],
        ] {
            assert_eq!(run(bad), None, "{bad:?}");
        }
        use std::os::unix::ffi::OsStringExt;
        let not_utf8 = OsString::from_vec(b"--inspect\xff".to_vec());
        assert_eq!(Run::from_args(&[not_utf8]), None);
        let pid = OsString::from_vec(b"42\xff".to_vec());
        let args = ["--end-process".into(), "TERM".into(), pid, "5".into()];
        assert_eq!(Run::from_args(&args), None);
    }

    #[test]
    fn the_status_read_back_wants_every_set_no_new_privs_and_a_filter() {
        let with_signals =
            |eff: &str, amb: &str, nnp: &str, seccomp: &str, ign: &str, blk: &str| {
                format!(
                    "Name:\thelper\nSigBlk:\t{blk}\nSigIgn:\t{ign}\n\
                 CapInh:\t0000000000000000\nCapPrm:\t0000000000080000\n\
                 CapEff:\t{eff}\nCapBnd:\t0000000000080000\nCapAmb:\t{amb}\n\
                 NoNewPrivs:\t{nnp}\nSeccomp:\t{seccomp}\n"
                )
            };
        let (ptrace, none) = ("0000000000080000", "0000000000000000");
        let (pipe, alarm) = ("0000000000001000", "0000000000002000");
        let status = |eff, amb, nnp, seccomp| with_signals(eff, amb, nnp, seccomp, pipe, none);
        let inspect = Mode::Inspect;
        assert!(confined(&status(ptrace, none, "1", "2"), inspect));
        assert!(!confined(&status(ptrace, none, "1", "2"), Mode::End));
        assert!(!confined(
            &status("000001ffffffffff", none, "1", "2"),
            inspect
        ));
        assert!(!confined(&status(ptrace, ptrace, "1", "2"), inspect));
        assert!(!confined(&status(ptrace, none, "0", "2"), inspect));
        assert!(!confined(&status(ptrace, none, "1", "0"), inspect));
        assert!(!confined("", inspect));
        let ignored = with_signals(ptrace, none, "1", "2", "0000000000003000", none);
        assert!(!confined(&ignored, inspect), "SIGALRM ignored");
        let blocked = with_signals(ptrace, none, "1", "2", pipe, alarm);
        assert!(!confined(&blocked, inspect), "SIGALRM blocked");
    }

    #[test]
    fn the_sets_split_a_mask_into_capsets_two_words_with_nothing_inheritable() {
        let [low, high] = sets((1 << 19) | (1 << 40));
        assert_eq!(
            (low.effective, low.permitted, low.inheritable),
            (1 << 19, 1 << 19, 0)
        );
        assert_eq!(
            (high.effective, high.permitted, high.inheritable),
            (1 << 8, 1 << 8, 0)
        );
    }

    #[test]
    fn a_drop_without_cap_setpcap_fails_rather_than_go_on() {
        let [effective, permitted, _] = current().unwrap();
        if effective != 0 || permitted != 0 {
            eprintln!("skipped: the test runs with capabilities, which it would drop");
            return;
        }
        let e = drop_all_but(0).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::EPERM));
    }
}
