//! `pkexec reprise-taskmgr-helper --inspect | --end-process TERM|KILL PID START [PID START]...`,
//! started by Task Manager.
//!
//! Trust boundary: the helper runs as root and trusts nothing it reads. Whoever runs pkexec owns
//! its stdin and stdout and may send any bytes; no other descriptor, bus name or socket stays open.
//! `--inspect` answers only fixed-size requests naming a pid (`proto.rs`) and exits on the first
//! one out of place. `--end-process` reads nothing: it ends exactly the processes on its command
//! line, which pkexec showed to polkit, so each set is its own prompt. Before it reads a request it
//! drops to one capability per mode (`privs.rs`), fences End Process to `/proc` (`fence.rs`),
//! installs a seccomp filter (`filter.rs`) and reads all of that back. A reply holds only the
//! fields `procread.rs` allows. Taken over through what it parses (kernel text and link bytes), an
//! inspecting helper could still read anything uid 0 opens read-only, raw block and input devices
//! included.
//!
//! polkitd does not pass pkexec's `command_line` on, so Reprise's agent reads the listed processes
//! from the caller's `/proc/<pid>/cmdline` and names each. Another agent shows only the command
//! line: there any process of the desktop user can raise a prompt that looks the same for other
//! PIDs, and checking those against Task Manager's is up to the user.
//!
//! SIGALRM ends a request stalled past [`serve::REQUEST_LIMIT`], unless its wait is not killable.
//! The bounded walks of `procread.rs` keep other processes from running a request into it.
//!
//! All this holds only while stdin and stdout are one end of a socket pair, as Task Manager gives
//! them: anyone who can open `/proc/<pid>/fd` of the starting process can reopen a pipe there, but
//! not a socket (ENXIO). It also needs Yama's `ptrace_scope` at 1 or more: at 0, code running as
//! the desktop user can attach to Task Manager and take its end. Task Manager stays dumpable, since
//! a non-dumpable process loses its own `/proc/<pid>/io`.
//!
//! Exits: 0 once stdin ends or every end reply is written; 2 on a request out of place or a wrong
//! argument; 1 when it cannot confine itself or its pipes fail; killed by SIGALRM on a stalled
//! request.

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use reprise_taskmgr_helper::privs::{self, Mode, Run};
use reprise_taskmgr_helper::proto::GREETING;
use reprise_taskmgr_helper::serve::{self, Stop};

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn confine(mode: Mode) -> std::io::Result<()> {
    use reprise_taskmgr_helper::fence;
    privs::drop_all_but(mode.kept())?;
    privs::lock_down()?;
    if mode == Mode::Inspect {
        alarm_ends_the_process()?;
    }
    if mode == Mode::End {
        if fence::available() {
            fence::to(Path::new("/proc"))?;
        } else {
            eprintln!("reprise-taskmgr-helper: the kernel has no Landlock; reads are not fenced");
        }
    }
    let filter = reprise_taskmgr_helper::filter::filter(mode, std::process::id());
    repriseconfine::seccomp::install_on_every_thread(&filter)?;
    privs::confirm(mode)
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn confine(_mode: Mode) -> std::io::Result<()> {
    Err(std::io::Error::other(
        "no seccomp filter for this architecture",
    ))
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some(run) = Run::from_args(&args) else {
        eprintln!(
            "usage: pkexec reprise-taskmgr-helper --inspect | \
             --end-process TERM|KILL PID START [PID START]..."
        );
        return ExitCode::from(2);
    };
    let mode = run.mode();
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("reprise-taskmgr-helper runs as root, through pkexec");
        return ExitCode::FAILURE;
    }
    if let Err(e) = confine(mode) {
        eprintln!("reprise-taskmgr-helper: confinement: {e}");
        return ExitCode::FAILURE;
    }
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_all(&GREETING).and_then(|()| out.flush()) {
        eprintln!("reprise-taskmgr-helper: {e}");
        return ExitCode::FAILURE;
    }
    let ends = match run {
        Run::End(ends) => ends,
        Run::Inspect => return inspect(&mut out),
    };
    match serve::end_all(&ends, Path::new("/proc"), &mut out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("reprise-taskmgr-helper: {e}");
            ExitCode::FAILURE
        }
    }
}

fn inspect(out: &mut impl Write) -> ExitCode {
    match serve::serve(
        Path::new("/proc"),
        &mut std::io::stdin().lock(),
        out,
        watchdog,
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Stop::Malformed) => {
            eprintln!("reprise-taskmgr-helper: a request out of place; exiting");
            ExitCode::from(2)
        }
        Err(Stop::Io(e)) => {
            eprintln!("reprise-taskmgr-helper: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Arms the SIGALRM that ends the helper once a request outlasts [`serve::REQUEST_LIMIT`], or
/// disarms it.
fn watchdog(on: bool) -> std::io::Result<()> {
    let secs = if on {
        serve::REQUEST_LIMIT.as_secs()
    } else {
        0
    };
    let t = libc::itimerval {
        it_interval: libc::timeval {
            tv_sec: 0,
            tv_usec: 0,
        },
        it_value: libc::timeval {
            tv_sec: libc::time_t::try_from(secs).unwrap_or(libc::time_t::MAX),
            tv_usec: 0,
        },
    };
    // SAFETY: setitimer reads `t`; the old value's pointer is null, so it writes nothing.
    if unsafe { libc::setitimer(libc::ITIMER_REAL, &t, std::ptr::null_mut()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// An ignored or blocked signal carries over exec from whoever ran pkexec.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn alarm_ends_the_process() -> std::io::Result<()> {
    // SAFETY: sets one signal's disposition to its default; no handler is installed.
    if unsafe { libc::signal(libc::SIGALRM, libc::SIG_DFL) } == libc::SIG_ERR {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: a sigset_t is plain data, and sigemptyset initialises it before it is read.
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: sigemptyset and sigaddset write only into `set`; pthread_sigmask reads it and
    // writes nothing back, its old set's pointer being null.
    let rc = unsafe {
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGALRM);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut())
    };
    if rc != 0 {
        return Err(std::io::Error::from_raw_os_error(rc));
    }
    Ok(())
}
