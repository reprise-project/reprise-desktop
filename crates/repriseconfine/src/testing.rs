//! For the tests that run a helper or its confinement for real.

use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// The built program `name`: cargo's run-time value, else beside the test binary's `deps`. The
/// compile-time path of a test unit reused from another checkout names that checkout.
pub fn bin_path(name: &str) -> PathBuf {
    std::env::var_os(format!("CARGO_BIN_EXE_{name}"))
        .map(Into::into)
        .or_else(|| {
            let exe = std::env::current_exe().ok()?;
            Some(exe.parent()?.parent()?.join(name))
        })
        .unwrap_or_else(|| panic!("the {name} program path"))
}

/// Runs `child` in a forked child, the one thread of its process, which exits with its code.
pub fn forked(child: impl FnOnce() -> i32) -> ExitStatus {
    // SAFETY: the child runs `child` and leaves through _exit without returning into the test
    // harness; glibc's malloc is usable after fork.
    let pid = unsafe { libc::fork() };
    if pid == 0 {
        // SAFETY: plain system calls on this process's own descriptors.
        unsafe { libc::dup2(libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY), 2) };
        let code = std::panic::catch_unwind(std::panic::AssertUnwindSafe(child)).unwrap_or(2);
        // SAFETY: ends the child without running the parent's exit handlers.
        unsafe { libc::_exit(code) };
    }
    assert!(pid > 0, "fork: {}", io::Error::last_os_error());
    let mut status = 0;
    // SAFETY: status is a live int; pid is the child forked above.
    assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
    ExitStatus::from_raw(status)
}

/// [`forked`] under `confine`; the child exits 0 when `attempt` returns true.
pub fn confined<T>(
    confine: impl FnOnce() -> io::Result<T>,
    attempt: impl FnOnce() -> bool,
) -> ExitStatus {
    forked(|| match confine() {
        Ok(_) => i32::from(!attempt()),
        Err(_) => 4,
    })
}

/// Panics unless opening a file to read and to write fails with EACCES under `confine`.
pub fn opens_no_file<T>(confine: impl FnOnce() -> io::Result<T>) {
    let status = confined(confine, || {
        let refused = |r: io::Result<std::fs::File>| {
            r.err().and_then(|e| e.raw_os_error()) == Some(libc::EACCES)
        };
        refused(std::fs::File::open("/etc/passwd"))
            && refused(std::fs::File::create(std::env::temp_dir().join("reprise-helper-probe")))
    });
    assert!(status.success(), "{status}");
}

/// Starts `helper` and waits until it blocks on its input. Panics unless it is confined by then, by
/// these limits, on one thread, and the OOM killer's first pick.
pub fn confined_before_reading(mut helper: Command, address_space: u64, cpu_seconds: u64) -> Child {
    helper.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    let child = crate::helper::spawn(helper).unwrap();
    let read = |f: &str| std::fs::read_to_string(format!("/proc/{}/{f}", child.id())).unwrap();
    // No new privileges comes first and the blocking read of the input last, with nothing that
    // sleeps in between.
    let reading = |status: &str| status.contains("NoNewPrivs:\t1") && status.contains("State:\tS");
    let start = Instant::now();
    while !reading(&read("status")) {
        assert!(start.elapsed() < Duration::from_secs(60), "{}", read("status"));
        std::thread::sleep(Duration::from_millis(20));
    }
    let status = read("status");
    assert!(status.contains("Seccomp:\t2"), "{status}");
    assert!(status.contains("Threads:\t1"), "{status}");
    assert_eq!(read("oom_score_adj"), "1000\n");
    let limits = read("limits");
    let row = |name: &str| {
        let line = limits.lines().find(|l| l.starts_with(name)).unwrap();
        line.split_whitespace().nth(3).unwrap().to_owned()
    };
    assert_eq!(row("Max address space"), address_space.to_string());
    assert_eq!(row("Max cpu time"), cpu_seconds.to_string());
    child
}
