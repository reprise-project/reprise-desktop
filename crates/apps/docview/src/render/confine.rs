//! What the renderer does to itself once its fonts are mapped and before it reads the file
//! ([`repriseconfine::child`]): one thread, address space and CPU time capped, no file or
//! network, and a seccomp filter that fails every open and kills the process on any other
//! system call but reading stdin, writing stdout and stderr, memory, futex waits and wakes, the
//! clock, random bytes, fault handlers, signals to itself and exit. hayro and its rasterizer
//! start no threads, so the filter lets none be made.

use std::io;

use repriseconfine::child::{self, Confined};

use super::Limits;

/// Room for the libraries and the heap's slack, past the executable's own size.
const PROGRAM: u64 = 256 << 20;
/// The main thread's stack when RLIMIT_STACK sets none.
const STACK: u64 = 8 << 20;
/// The most one page's drawing may hold: its picture, the rasterizer's strips, decoded
/// images and the render cache.
pub const HEAP: u64 = 1 << 30;

/// The address space holds the executable, the file, the mapped fonts, the heap and the stack.
pub fn limits(limits: Limits, exe: u64, fonts: u64, stack: u64) -> child::Limits {
    child::Limits {
        address_space: PROGRAM
            .saturating_add(exe)
            .saturating_add(stack)
            .saturating_add(limits.file)
            .saturating_add(fonts)
            .saturating_add(HEAP),
        cpu_seconds: limits.cpu_seconds.max(1),
        arenas: 1,
    }
}

/// Confines the calling process under `limits` with `fonts` bytes mapped, refused once it has
/// started a thread.
pub fn confine(limits: Limits, fonts: u64) -> io::Result<Confined> {
    let exe = std::fs::metadata("/proc/self/exe").map_or(0, |m| m.len());
    let set = self::limits(limits, exe, fonts, child::stack_size(STACK));
    child::confine(&set, filter_of(std::process::id()).as_deref())
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn filter_of(_pid: u32) -> Option<Vec<libc::sock_filter>> {
    None
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn filter_of(pid: u32) -> Option<Vec<libc::sock_filter>> {
    Some(filter(pid))
}

/// The filter of process `pid`; anything not let through here kills the process.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn filter(pid: u32) -> Vec<libc::sock_filter> {
    use repriseconfine::seccomp::{self as s, nr};
    let mut f = s::pipe_helper(pid, &[]);
    // Hash maps ask for random keys; the clock is read through the vDSO unless the clock
    // source has none.
    for call in [libc::SYS_clock_gettime, libc::SYS_getrandom] {
        f.extend(s::allow(nr(call)));
    }
    f.push(s::kill());
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_space_holds_the_program_the_file_the_fonts_and_the_heap() {
        let l = Limits {
            file: 64 << 20,
            cpu_seconds: 600,
        };
        let set = limits(l, 100 << 20, 20 << 20, 8 << 20);
        assert_eq!(
            set.address_space,
            (256 << 20) + (100 << 20) + (8 << 20) + (64 << 20) + (20 << 20) + (1 << 30)
        );
        assert_eq!((set.cpu_seconds, set.arenas), (600, 1));
    }

    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn the_filter_lets_no_thread_file_or_socket_through() {
        use repriseconfine::seccomp::{decide, nr};
        let f = filter(4242);
        let call = |n: libc::c_long, args: [u64; 6]| decide(&f, nr(n), args);
        let (allow, kill) = (libc::SECCOMP_RET_ALLOW, libc::SECCOMP_RET_KILL_PROCESS);
        assert_eq!(call(libc::SYS_read, [0; 6]), allow);
        assert_eq!(call(libc::SYS_read, [3, 0, 0, 0, 0, 0]), kill);
        assert_eq!(call(libc::SYS_write, [1, 0, 0, 0, 0, 0]), allow);
        assert_eq!(call(libc::SYS_getrandom, [0; 6]), allow);
        assert_eq!(
            call(libc::SYS_openat, [0; 6]),
            libc::SECCOMP_RET_ERRNO | libc::EACCES as u32
        );
        let thread = libc::CLONE_THREAD as u64;
        assert_eq!(call(libc::SYS_clone, [thread, 0, 0, 0, 0, 0]), kill);
        assert_eq!(call(libc::SYS_socket, [1, 2, 0, 0, 0, 0]), kill);
        assert_eq!(call(libc::SYS_execve, [0; 6]), kill);
    }
}
