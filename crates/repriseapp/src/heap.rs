//! The heap of a program that stays up for the whole session: one arena, and free pages handed
//! back while no window is up.

use crate::Host;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static RESIDENT: AtomicBool = AtomicBool::new(false);

/// Keeps this process's heap small: every thread allocates from one arena, and [`run`](crate::run)
/// gives free heap back once no window is up. Call it first in `main`: a thread that allocated
/// already keeps its own arena.
pub fn resident() {
    #[cfg(target_env = "gnu")]
    // SAFETY: plain mallopt, with no pointers.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 1);
    }
    RESIDENT.store(true, Ordering::Relaxed);
}

/// How long no window is up before the free heap goes back: past what the last one's close, or
/// the program's start, still has to finish.
const QUIET: Duration = Duration::from_secs(5);

/// When to give free heap back: once after the start and once after each time the last window
/// closed.
#[derive(Default)]
pub(crate) struct Trims {
    waiting: bool,
    trimmed: bool,
}

impl Trims {
    /// Whether to start the wait now, given whether a window is up.
    fn wait(&mut self, windows: bool) -> bool {
        if windows {
            self.trimmed = false;
            return false;
        }
        !self.trimmed && !std::mem::replace(&mut self.waiting, true)
    }

    /// Whether to trim, the wait being over; with a window up the next wait starts at its close.
    fn over(&mut self, windows: bool) -> bool {
        self.waiting = false;
        self.trimmed = !windows;
        !windows
    }
}

impl Host {
    pub(crate) fn settle_heap(&mut self) {
        if !RESIDENT.load(Ordering::Relaxed) || !self.trims.wait(!self.slots.is_empty()) {
            return;
        }
        let timer = Timer::from_duration(QUIET);
        let armed = self.loop_handle.insert_source(timer, |_, _, host| {
            if host.trims.over(!host.slots.is_empty()) {
                #[cfg(target_env = "gnu")]
                // SAFETY: malloc_trim takes no pointers and locks the arenas it walks.
                unsafe {
                    libc::malloc_trim(0);
                }
            }
            TimeoutAction::Drop
        });
        if let Err(e) = armed {
            log::warn!("heap trim timer: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_heap_goes_back_once_after_the_start_and_after_each_last_close() {
        let mut t = Trims::default();
        assert!(t.wait(false), "a start without a window waits");
        assert!(!t.wait(false), "one wait at a time");
        assert!(t.over(false), "and trims");
        assert!(!t.wait(false), "a program left alone is not trimmed again");
        assert!(!t.wait(true));
        assert!(t.wait(false), "the last window closed");
        assert!(t.over(false));
    }

    #[test]
    fn a_window_opened_during_the_wait_puts_the_trim_off_to_its_close() {
        let mut t = Trims::default();
        assert!(t.wait(false));
        assert!(!t.wait(true));
        assert!(!t.over(true), "a window is up");
        assert!(!t.wait(true));
        assert!(t.wait(false));
        assert!(t.over(false));
    }

    #[cfg(target_env = "gnu")]
    const CHILD: &str = "REPRISE_TEST_ONE_HEAP";

    // The harness allocates on threads before a test runs, and `resident` comes before the first.
    #[cfg(target_env = "gnu")]
    #[used]
    #[unsafe(link_section = ".init_array")]
    static FIRST: extern "C" fn() = {
        extern "C" fn first() {
            if std::env::var_os(CHILD).is_some() {
                resident();
            }
        }
        first
    };

    #[cfg(target_env = "gnu")]
    #[test]
    fn a_resident_program_s_threads_share_one_heap() {
        if std::env::var_os(CHILD).is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "heap::tests::a_resident_program_s_threads_share_one_heap",
                ])
                .args(["--nocapture", "--test-threads=1"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            let why = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{said}{why}");
            return;
        }
        let arenas = || {
            let (mut text, mut len) = (std::ptr::null_mut(), 0);
            // SAFETY: the stream is closed before its buffer is read, and the buffer is freed.
            unsafe {
                let out = libc::open_memstream(&mut text, &mut len);
                libc::malloc_info(0, out);
                libc::fclose(out);
                let info = std::ffi::CStr::from_ptr(text)
                    .to_string_lossy()
                    .into_owned();
                libc::free(text.cast());
                info.matches("<heap nr=").count()
            }
        };
        let gate = std::sync::Barrier::new(6);
        std::thread::scope(|s| {
            for _ in 0..6 {
                s.spawn(|| {
                    std::hint::black_box(vec![1u8; 4096]);
                    gate.wait();
                });
            }
        });
        assert_eq!(arenas(), 1);
    }
}
