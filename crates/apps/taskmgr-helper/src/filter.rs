//! The helper's seccomp filter: read-only opens, reads, link reads and directory listings, writes
//! to stdout and stderr, memory without new code, for inspecting the watchdog's real-time timer
//! and the monotonic clock, and, for End Process only, a pidfd and SIGTERM or SIGKILL through it.
//! Any other system call kills the process.

use repriseconfine::seccomp::{self as s, nr};

use crate::privs::Mode;

/// The open flags that write or create; an open with any of them kills the process.
const WRITING: libc::c_int =
    libc::O_WRONLY | libc::O_RDWR | libc::O_CREAT | libc::O_TRUNC | libc::O_APPEND;

/// The filter of process `pid` in `mode`.
pub fn filter(mode: Mode, pid: u32) -> Vec<libc::sock_filter> {
    let mut f = s::native(s::kill());
    f.extend(s::allow_first_in(nr(libc::SYS_write), &[1, 2]));
    f.extend(s::allow_without(nr(libc::SYS_openat), 2, WRITING as u32));
    for call in [libc::SYS_mmap, libc::SYS_mprotect] {
        f.extend(s::allow_without(nr(call), 2, libc::PROT_EXEC as u32));
    }
    let faults = [libc::SIGSEGV as u32, libc::SIGBUS as u32];
    f.extend(s::allow_first_in(nr(libc::SYS_rt_sigaction), &faults));
    f.extend(s::allow_masked_in(
        nr(libc::SYS_futex),
        1,
        libc::FUTEX_CMD_MASK as u32,
        &[
            libc::FUTEX_WAIT,
            libc::FUTEX_WAKE,
            libc::FUTEX_WAIT_BITSET,
            libc::FUTEX_WAKE_BITSET,
        ]
        .map(|op| op as u32),
    ));
    // abort() raises SIGABRT on the process itself, and no other may be signalled this way.
    for call in [libc::SYS_kill, libc::SYS_tkill, libc::SYS_tgkill] {
        f.extend(s::allow_first_is(nr(call), pid));
    }
    // std's debug checks that a descriptor is open (an `OwnedFd` or directory stream closing) read
    // its flags; no other fcntl is let through.
    f.extend(s::allow_masked_in(
        nr(libc::SYS_fcntl),
        1,
        u32::MAX,
        &[libc::F_GETFD].map(|c| c as u32),
    ));
    if mode == Mode::Inspect {
        f.extend(s::allow_first_in(
            nr(libc::SYS_setitimer),
            &[libc::ITIMER_REAL as u32],
        ));
        // `Instant::now()` makes this call where the vDSO cannot read the clocksource.
        f.extend(s::allow_first_in(
            nr(libc::SYS_clock_gettime),
            &[libc::CLOCK_MONOTONIC as u32],
        ));
    }
    if mode == Mode::End {
        f.extend(s::allow_masked_in(
            nr(libc::SYS_pidfd_open),
            1,
            u32::MAX,
            &[0],
        ));
        let signals = [libc::SIGTERM as u32, libc::SIGKILL as u32];
        // No siginfo and no flags: the signal goes to the pidfd's process alone.
        f.extend(s::allow_words(
            nr(libc::SYS_pidfd_send_signal),
            &[
                (s::arg(1), &signals),
                (s::arg(2), &[0]),
                (s::arg_high(2), &[0]),
                (s::arg(3), &[0]),
            ],
        ));
    }
    #[cfg(target_arch = "x86_64")]
    for call in [libc::SYS_readlink, libc::SYS_fstat] {
        f.extend(s::allow(nr(call)));
    }
    for call in [
        libc::SYS_read,
        libc::SYS_close,
        libc::SYS_getdents64,
        libc::SYS_readlinkat,
        libc::SYS_newfstatat,
        libc::SYS_statx,
        libc::SYS_lseek,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_madvise,
        libc::SYS_brk,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_sigaltstack,
        libc::SYS_getpid,
        libc::SYS_gettid,
        libc::SYS_exit,
        libc::SYS_exit_group,
    ] {
        f.extend(s::allow(nr(call)));
    }
    f.push(s::kill());
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use repriseconfine::seccomp::decide;

    const PID: u32 = 4242;
    const ALLOW: u32 = libc::SECCOMP_RET_ALLOW;
    const KILL: u32 = libc::SECCOMP_RET_KILL_PROCESS;

    fn call(f: &[libc::sock_filter], n: libc::c_long, args: [u64; 6]) -> u32 {
        decide(f, nr(n), args)
    }

    #[test]
    fn files_open_only_for_reading_and_only_stdout_and_stderr_are_written() {
        let f = filter(Mode::Inspect, PID);
        let open = |flags: i32| call(&f, libc::SYS_openat, [0, 0, flags as u64, 0, 0, 0]);
        assert_eq!(open(libc::O_RDONLY | libc::O_CLOEXEC), ALLOW);
        assert_eq!(
            open(libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC),
            ALLOW
        );
        for flags in [
            libc::O_WRONLY,
            libc::O_RDWR,
            libc::O_RDONLY | libc::O_CREAT,
            libc::O_RDONLY | libc::O_TRUNC,
            libc::O_TMPFILE | libc::O_RDWR,
        ] {
            assert_eq!(open(flags), KILL, "flags {flags:#o}");
        }
        assert_eq!(call(&f, libc::SYS_read, [7, 0, 0, 0, 0, 0]), ALLOW);
        assert_eq!(call(&f, libc::SYS_write, [1, 0, 0, 0, 0, 0]), ALLOW);
        assert_eq!(call(&f, libc::SYS_write, [7, 0, 0, 0, 0, 0]), KILL);
    }

    #[test]
    fn no_process_runs_connects_or_changes_and_none_is_signalled_while_inspecting() {
        let f = filter(Mode::Inspect, PID);
        for n in [
            libc::SYS_execve,
            libc::SYS_execveat,
            libc::SYS_clone,
            libc::SYS_clone3,
            libc::SYS_socket,
            libc::SYS_ptrace,
            libc::SYS_process_vm_readv,
            libc::SYS_setuid,
            libc::SYS_capset,
            libc::SYS_prctl,
            libc::SYS_unlinkat,
            libc::SYS_mkdirat,
            libc::SYS_pidfd_open,
            libc::SYS_pidfd_send_signal,
            libc::SYS_pidfd_getfd,
            libc::SYS_ioctl,
            libc::SYS_open_by_handle_at,
            libc::SYS_name_to_handle_at,
            libc::SYS_linkat,
        ] {
            assert_eq!(call(&f, n, [0; 6]), KILL, "system call {n}");
        }
        let kill = |pid: u64| call(&f, libc::SYS_kill, [pid, libc::SIGKILL as u64, 0, 0, 0, 0]);
        assert_eq!(kill(u64::from(PID)), ALLOW, "itself, as abort() does");
        assert_eq!(kill(1), KILL);
        let exec = libc::PROT_EXEC as u64;
        assert_eq!(call(&f, libc::SYS_mmap, [0, 4096, exec, 0, 0, 0]), KILL);
        let timer =
            |which: libc::c_int| call(&f, libc::SYS_setitimer, [which as u64, 0, 0, 0, 0, 0]);
        assert_eq!(timer(libc::ITIMER_REAL), ALLOW, "the watchdog");
        assert_eq!(timer(libc::ITIMER_VIRTUAL), KILL);
        let clock =
            |id: libc::clockid_t| call(&f, libc::SYS_clock_gettime, [id as u64, 0, 0, 0, 0, 0]);
        assert_eq!(clock(libc::CLOCK_MONOTONIC), ALLOW, "the walks' time limit");
        assert_eq!(clock(libc::CLOCK_REALTIME), KILL);
        let fcntl = |cmd: i32| call(&f, libc::SYS_fcntl, [3, cmd as u64, 0, 0, 0, 0]);
        assert_eq!(fcntl(libc::F_GETFD), ALLOW);
        for cmd in [libc::F_DUPFD, libc::F_SETFD, libc::F_SETFL, libc::F_SETLK] {
            assert_eq!(fcntl(cmd), KILL, "fcntl {cmd}");
        }
    }

    #[test]
    fn end_process_signals_only_through_a_pidfd_and_only_term_or_kill() {
        let f = filter(Mode::End, PID);
        assert_eq!(call(&f, libc::SYS_pidfd_open, [300, 0, 0, 0, 0, 0]), ALLOW);
        let nonblock = libc::O_NONBLOCK as u64;
        assert_eq!(
            call(&f, libc::SYS_pidfd_open, [300, nonblock, 0, 0, 0, 0]),
            KILL
        );
        let send_with = |sig: i32, info: u64, flags: u64| {
            call(
                &f,
                libc::SYS_pidfd_send_signal,
                [3, sig as u64, info, flags, 0, 0],
            )
        };
        let send = |sig: i32| send_with(sig, 0, 0);
        assert_eq!(send(libc::SIGTERM), ALLOW);
        assert_eq!(send(libc::SIGKILL), ALLOW);
        assert_eq!(send(libc::SIGSTOP), KILL);
        assert_eq!(send(0), KILL);
        assert_eq!(send_with(libc::SIGKILL, 0x7ffd_0000, 0), KILL, "a siginfo");
        assert_eq!(send_with(libc::SIGKILL, 1 << 40, 0), KILL, "a siginfo");
        assert_eq!(send_with(libc::SIGKILL, 0, 1 << 1), KILL, "a flag");
        let kill = call(&f, libc::SYS_kill, [300, libc::SIGKILL as u64, 0, 0, 0, 0]);
        assert_eq!(kill, KILL, "a pid alone is never signalled");
        assert_eq!(call(&f, libc::SYS_setitimer, [0; 6]), KILL, "no watchdog");
        let monotonic = libc::CLOCK_MONOTONIC as u64;
        let clock = call(&f, libc::SYS_clock_gettime, [monotonic, 0, 0, 0, 0, 0]);
        assert_eq!(clock, KILL, "no clock");
    }
}
