//! What a program gives back while it stays up: free heap, and the pictures of hidden windows.

use crate::{Host, Slot, shmpool};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static RESIDENT: AtomicBool = AtomicBool::new(false);

/// Every thread allocates from one arena, and [`run`](crate::run) gives free heap back while no
/// window is up. Call it first in `main`: a thread that allocated already keeps its own arena.
pub fn resident() {
    #[cfg(target_env = "gnu")]
    // SAFETY: plain mallopt, with no pointers.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 1);
    }
    RESIDENT.store(true, Ordering::Relaxed);
}

/// Past what the last window's close, or the program's start, still has to finish.
const QUIET: Duration = Duration::from_secs(5);

/// Free heap goes back once after the start and once after each time the last window closed.
#[derive(Default)]
pub(crate) struct Trims {
    waiting: bool,
    trimmed: bool,
}

impl Trims {
    /// `windows`: a window is up.
    fn wait(&mut self, windows: bool) -> bool {
        if windows {
            self.trimmed = false;
            return false;
        }
        !self.trimmed && !std::mem::replace(&mut self.waiting, true)
    }

    /// With a window up the next wait starts at its close.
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
        crate::timers::once(&self.loop_handle, QUIET, |host| {
            if host.trims.over(!host.slots.is_empty()) {
                reprisefs::malloc::trim();
            }
        });
    }
}

/// A look at another desktop and back finds the window's pictures still there.
pub(crate) const HIDDEN: Duration = Duration::from_secs(10);

impl Slot {
    /// The compositor shows the window, its previews and its captures from a copy of its own. The
    /// canvas keeps its size and target: a new size or screen is compared with them.
    fn give_back_pictures(&mut self) {
        self.canvas.pixels = Vec::new();
        shmpool::give_back(&mut self.pool, &mut self.buffers);
        if let Some(layer) = &mut self.layer {
            layer.give_back();
        }
    }
}

impl Host {
    /// In each turn: a buffer may be released late, and a hidden window may draw.
    pub(crate) fn settle_pictures(&mut self) {
        let now = Instant::now();
        let hidden = |s: &&mut Slot| s.suspended.is_some_and(|since| now >= since + HIDDEN);
        self.slots.iter_mut().filter(hidden).for_each(Slot::give_back_pictures);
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
        if !reprisebus::testsession::alone(|c| _ = c.env(CHILD, "1")) {
            return;
        }
        let arenas = || {
            let (mut text, mut len) = (std::ptr::null_mut(), 0);
            // SAFETY: the stream is closed before its buffer is read, and the buffer is freed.
            unsafe {
                let out = libc::open_memstream(&mut text, &mut len);
                libc::malloc_info(0, out);
                libc::fclose(out);
                let info = std::ffi::CStr::from_ptr(text).to_string_lossy().into_owned();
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
