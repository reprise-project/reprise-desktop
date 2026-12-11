//! The helper binary run as root of a new user namespace, where it confines itself as it does
//! under pkexec. Skipped where unprivileged user namespaces are off.

use std::io::{Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use reprise_taskmgr_helper::proto::{self, Ended, FactsReply, Fields, GREETING, Request};

struct Helper {
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
}

impl Helper {
    fn ask(&mut self, r: Request) -> Vec<u8> {
        self.input.write_all(&r.encode()).unwrap();
        proto::read_reply(&mut self.output).unwrap()
    }

    /// `/proc/<pid>/status`'s value for `key`.
    fn status(&self, key: &str) -> String {
        let s = std::fs::read_to_string(format!("/proc/{}/status", self.child.id())).unwrap();
        (s.lines())
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
            .unwrap()
            .trim()
            .to_string()
    }
}

/// The helper with `args`, greeted; None where no user namespace can be made.
fn helper(args: &[&str]) -> Option<Helper> {
    helper_after("", args)
}

/// The helper with `args`, run once the shell commands `first` ran in its user namespace.
fn helper_after(first: &str, args: &[&str]) -> Option<Helper> {
    let mut child = in_namespace(first, args, Stdio::piped()).ok()?;
    let input = child.stdin.take()?;
    let output = greeted(&mut child)?;
    Some(Helper {
        child,
        input,
        output,
    })
}

/// The built `reprise-taskmgr-helper` program: cargo's run-time value, else beside the test binary's `deps`. The compile-time
/// path of a test unit reused from another checkout names that checkout.
fn bin_path() -> std::path::PathBuf {
    std::env::var_os("CARGO_BIN_EXE_reprise-taskmgr-helper")
        .map(Into::into)
        .or_else(|| {
            let exe = std::env::current_exe().ok()?;
            Some(exe.parent()?.parent()?.join("reprise-taskmgr-helper"))
        })
        .expect("the reprise-taskmgr-helper program path")
}

/// The helper binary with `args` as root of a new user namespace, after the shell commands
/// `first`, its stdin `input`.
fn in_namespace(first: &str, args: &[&str], input: Stdio) -> std::io::Result<Child> {
    Command::new("unshare")
        .args(["--user", "--map-root-user", "sh", "-c"])
        .arg(format!("{first} exec \"$0\" \"$@\""))
        .arg(bin_path())
        .args(args)
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

/// `child`'s stdout once it greeted; None where it could not make the user namespace.
fn greeted(child: &mut Child) -> Option<ChildStdout> {
    let mut output = child.stdout.take()?;
    let mut hello = [0u8; GREETING.len()];
    if output.read_exact(&mut hello).is_err() {
        let mut why = String::new();
        let _ = child.stderr.take()?.read_to_string(&mut why);
        let _ = child.wait();
        assert!(why.starts_with("unshare:"), "the helper failed: {why}");
        eprintln!("skipped: {why}");
        return None;
    }
    assert_eq!(hello, GREETING);
    Some(output)
}

fn caps(mask: u64) -> String {
    format!("{mask:016x}")
}

#[test]
fn inspecting_keeps_only_cap_sys_ptrace_and_reads_facts_under_its_filter() {
    let Some(mut h) = helper(&["--inspect"]) else {
        return;
    };
    let ptrace = caps(1 << 19);
    assert_eq!(h.status("CapEff"), ptrace);
    assert_eq!(h.status("CapPrm"), ptrace);
    assert_eq!(h.status("CapBnd"), ptrace);
    assert_eq!(h.status("CapInh"), caps(0));
    assert_eq!(h.status("CapAmb"), caps(0));
    assert_eq!(h.status("NoNewPrivs"), "1");
    assert_eq!(h.status("Seccomp"), "2", "a filter is installed");
    let pid = h.child.id();
    let reply = h.ask(Request::Facts {
        pid,
        fields: Fields::ALL,
    });
    let FactsReply::Found(f) = FactsReply::decode(&reply).unwrap() else {
        panic!("the helper is running");
    };
    assert!(f.io.is_some() && f.memory.is_some());
    let exe = f.exe.unwrap();
    assert!(exe.path.ends_with(b"/reprise-taskmgr-helper"), "{exe:?}");
    let file = std::fs::metadata(bin_path()).unwrap();
    use std::os::unix::fs::MetadataExt;
    assert_eq!(
        (exe.dev, exe.ino),
        (file.dev(), file.ino()),
        "the program file's own"
    );
    let held = [format!("/proc/{pid}"), format!("/proc/{pid}/fd")].map(String::into_bytes);
    let fds: Vec<u32> = (f.files.unwrap().iter())
        .filter(|o| !held.contains(&o.target))
        .map(|o| o.fd)
        .collect();
    assert_eq!(
        fds,
        [0, 1, 2],
        "no descriptor but stdin, stdout, stderr and the directories this read holds"
    );
    let sockets = h.ask(Request::Sockets);
    assert!(proto::decode_sockets(&sockets).is_ok());
    h.input.write_all(b"\x01garbage on stdin").unwrap();
    let status = h.child.wait().unwrap();
    assert_eq!(
        status.code(),
        Some(2),
        "exits on garbage rather than dying of seccomp: {status}"
    );
}

#[test]
fn inspecting_reads_another_processs_facts() {
    // Capabilities reach no process outside the helper's user namespace, so the sleeper starts
    // inside it, before the helper.
    let Some(mut h) = helper_after("sleep 60 >/dev/null 2>&1 &", &["--inspect"]) else {
        return;
    };
    let id = h.child.id();
    let children = std::fs::read_to_string(format!("/proc/{id}/task/{id}/children")).unwrap();
    let sleeper: u32 = children.trim().parse().unwrap();
    // The forked shell may not have exec'd sleep yet.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !std::fs::read_link(format!("/proc/{sleeper}/exe"))
        .is_ok_and(|exe| exe.as_os_str().as_encoded_bytes().ends_with(b"/sleep"))
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the sleeper runs sleep"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let reply = h.ask(Request::Facts {
        pid: sleeper,
        fields: Fields::IO.with(Fields::EXE),
    });
    // SAFETY: kill takes a pid and a signal, no pointers.
    unsafe { libc::kill(sleeper as libc::pid_t, libc::SIGKILL) };
    let FactsReply::Found(f) = FactsReply::decode(&reply).unwrap() else {
        panic!("the sleeper is running");
    };
    assert!(f.io.is_some(), "its io");
    assert!(f.exe.unwrap().path.ends_with(b"/sleep"), "its exe");
}

#[test]
fn the_helper_exits_once_its_stdin_ends() {
    let Some(h) = helper(&["--inspect"]) else {
        return;
    };
    let Helper {
        mut child, input, ..
    } = h;
    drop(input);
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

#[test]
fn the_watchdogs_alarm_ends_the_helper_though_its_starter_ignored_it() {
    let Some(mut h) = helper_after("trap '' ALRM;", &["--inspect"]) else {
        return;
    };
    let alarm = 1u64 << (libc::SIGALRM - 1);
    for set in ["SigIgn", "SigBlk"] {
        let mask = u64::from_str_radix(&h.status(set), 16).unwrap();
        assert_eq!(mask & alarm, 0, "{set}");
    }
    // SAFETY: kill takes a pid and a signal, no pointers.
    unsafe { libc::kill(h.child.id() as libc::pid_t, libc::SIGALRM) };
    let status = h.child.wait().unwrap();
    assert_eq!(status.signal(), Some(libc::SIGALRM), "{status}");
}

/// `--end-process` with `signal` for `targets`, each a pid and start time, with `input` as its
/// stdin: its replies and exit code; None where no user namespace can be made.
fn end_process(
    signal: &str,
    targets: &[(u32, u64)],
    input: Stdio,
) -> Option<(Vec<Ended>, Option<i32>)> {
    let list = targets
        .iter()
        .flat_map(|(p, s)| [p.to_string(), s.to_string()]);
    let args: Vec<String> = ["--end-process".into(), signal.into()]
        .into_iter()
        .chain(list)
        .collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut child = in_namespace("", &args, input).unwrap();
    let mut output = greeted(&mut child)?;
    let ended = (targets.iter())
        .map(|_| Ended::decode(&proto::read_reply(&mut output).unwrap()).unwrap())
        .collect();
    let mut rest = Vec::new();
    output.read_to_end(&mut rest).unwrap();
    assert!(rest.is_empty(), "one reply per target");
    Some((ended, child.wait().unwrap().code()))
}

/// A `sleep 60` and its pid and start time.
fn sleeper() -> (std::process::Child, (u32, u64)) {
    let child = Command::new("sleep").arg("60").spawn().unwrap();
    let pid = child.id();
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let start = reprise_taskmgr_helper::end::parse_stat(&stat).unwrap().1;
    (child, (pid, start))
}

#[test]
fn end_process_signals_the_processes_its_command_line_lists_and_reads_nothing() {
    let (mut first, a) = sleeper();
    let (mut second, b) = sleeper();
    let later = (b.0, b.1 + 1);
    let Some(replies) = end_process("TERM", &[later], Stdio::null()) else {
        for c in [&mut first, &mut second] {
            let _ = c.kill();
            let _ = c.wait();
        }
        return;
    };
    // The exit code says the helper read back CAP_KILL alone, no new privileges and its filter.
    assert_eq!(
        replies,
        (vec![Ended::Gone], Some(0)),
        "a later start is left alone"
    );
    assert!(second.try_wait().unwrap().is_none());

    let (unread, mut writer) = std::io::pipe().unwrap();
    let facts = Request::Facts {
        pid: a.0,
        fields: Fields::IO,
    };
    writer.write_all(&facts.encode()).unwrap();
    let gone = (2_000_000_000, 5);
    let input = Stdio::from(unread.try_clone().unwrap());
    let ended = end_process("TERM", &[a, gone, b], input);
    assert_eq!(
        ended,
        Some((vec![Ended::Sent, Ended::Gone, Ended::Sent], Some(0))),
        "a pid gone in the middle of the list ends nothing and stops nothing"
    );
    for c in [&mut first, &mut second] {
        assert_eq!(c.wait().unwrap().signal(), Some(libc::SIGTERM));
    }
    drop(writer);
    let mut left = Vec::new();
    (&unread).read_to_end(&mut left).unwrap();
    assert_eq!(
        left,
        facts.encode(),
        "the request on its stdin is still there"
    );
}

#[test]
fn end_process_with_a_command_line_out_of_place_ends_nothing() {
    let (mut child, (pid, start)) = sleeper();
    let (pid, start) = (pid.to_string(), start.to_string());
    let seventeen: Vec<String> = (0..17)
        .flat_map(|i| [(3_000_000 + i).to_string(), "5".into()])
        .collect();
    let seventeen: Vec<&str> = seventeen.iter().map(String::as_str).collect();
    let over_cap = [
        &["--end-process", "TERM", &pid, &start][..],
        &seventeen[2..],
    ]
    .concat();
    for args in [
        &["--end-process"][..],
        &["--end-process", "TERM"],
        &["--end-process", "KILL", "1", "0"],
        &["--end-process", "STOP", &pid, &start],
        &["--end-process", &pid, &start, "TERM"],
        &["--end-process", "TERM", &pid, &start, "42"],
        &["--end-process", "TERM", &pid, &start, &pid, &start],
        &["--end-process", "TERM", &pid, &start, "1", "5"],
        &["--end-process", "TERM", &pid, &start, "x", "5"],
        &over_cap,
    ] {
        let out = Command::new(bin_path())
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}: no greeting");
    }
    assert!(
        child.try_wait().unwrap().is_none(),
        "a list refused whole ends none of it"
    );
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn the_fence_reads_beneath_proc_and_opens_nothing_outside_it() {
    use reprise_taskmgr_helper::fence;
    if !fence::available() {
        eprintln!("skipped: the kernel has no Landlock");
        return;
    }
    // Landlock and no_new_privs bind the calling thread only, so the test fences a thread of
    // its own.
    std::thread::spawn(|| {
        let outside = format!(
            "{}/Cargo.toml",
            std::env::var("CARGO_MANIFEST_DIR").unwrap()
        );
        assert!(std::fs::File::open(&outside).is_ok());
        repriseconfine::no_new_privs().unwrap();
        fence::to(std::path::Path::new("/proc")).unwrap();
        assert!(std::fs::read_to_string("/proc/self/status").is_ok());
        assert!(std::fs::read_dir("/proc/self/fd").is_ok());
        for path in [outside.clone(), format!("/proc/self/root{outside}")] {
            let e = std::fs::File::open(&path).unwrap_err();
            assert_eq!(e.raw_os_error(), Some(libc::EACCES), "{path}");
        }
        let write = std::fs::OpenOptions::new()
            .write(true)
            .open("/proc/self/comm");
        assert_eq!(write.unwrap_err().raw_os_error(), Some(libc::EACCES));
    })
    .join()
    .unwrap();
}

/// How a forked child that installs the inspecting filter and calls `clock_gettime` for `clock`
/// as a system call ends: the vDSO answers it without one, except on a clocksource it cannot
/// read, where `Instant::now()` makes the call.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn clock_call_under_the_filter(clock: libc::clockid_t) -> std::process::ExitStatus {
    use reprise_taskmgr_helper::{filter, privs::Mode};
    let f = filter::filter(Mode::Inspect, 0);
    // SAFETY: the child makes only async-signal-safe calls, on memory allocated before the fork,
    // and leaves through _exit.
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0, "fork: {}", std::io::Error::last_os_error());
    if pid == 0 {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // A 1-byte core limit skips the core dump handler on SIGSYS; a limit of 0 still runs it.
        let core = libc::rlimit {
            rlim_cur: 1,
            rlim_max: 1,
        };
        // SAFETY: setrlimit reads one rlimit from `core`.
        unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const core) };
        let confined =
            repriseconfine::no_new_privs().is_ok() && repriseconfine::seccomp::install(&f).is_ok();
        // SAFETY: clock_gettime writes one timespec to `ts`.
        let read = unsafe { libc::syscall(libc::SYS_clock_gettime, clock, &raw mut ts) } == 0;
        // SAFETY: _exit ends the child without running the parent's atexit handlers.
        unsafe { libc::_exit(if confined && read { 0 } else { 1 }) };
    }
    let mut status = 0;
    // SAFETY: waitpid writes the status of the child forked above to `status`.
    assert_eq!(unsafe { libc::waitpid(pid, &raw mut status, 0) }, pid);
    std::process::ExitStatus::from_raw(status)
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn the_inspecting_filter_lets_the_monotonic_clock_through_as_a_system_call() {
    let monotonic = clock_call_under_the_filter(libc::CLOCK_MONOTONIC);
    assert_eq!(monotonic.code(), Some(0), "{monotonic}");
    let realtime = clock_call_under_the_filter(libc::CLOCK_REALTIME);
    assert_eq!(realtime.signal(), Some(libc::SIGSYS), "{realtime}");
}
