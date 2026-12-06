//! The test thread's own monotonic clock. The test binary defines `clock_gettime`, so every
//! `Instant::now()` in it, calloop's timer wheel included, reads the machine's clock plus how far
//! the calling thread has moved its own ahead. [`Harness::run_for`](super::Harness::run_for)
//! moves it instead of sleeping.
//!
//! Only the thread that calls [`advance`] is ahead. A thread the state starts reads the
//! machine's clock, so an `Instant` taken on one side and compared on the other is off by the
//! time passed so far. smithay's `Clock` reads the machine's clock past libc, so `State::now` adds
//! [`ahead`] itself.

use std::cell::Cell;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::Duration;

thread_local! {
    static AHEAD: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    static HELD: Cell<usize> = const { Cell::new(0) };
}

/// How far this thread's clock is ahead of the machine's.
pub fn ahead() -> Duration {
    AHEAD.get()
}

/// Moves this thread's clock `by` ahead.
pub fn advance(by: Duration) {
    AHEAD.set(AHEAD.get() + by);
}

/// Held by each harness. The thread's clock goes back to the machine's when its last one drops,
/// so libtest times the test on the machine's clock.
pub struct Held(());

impl Held {
    pub fn new() -> Held {
        HELD.set(HELD.get() + 1);
        Held(())
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        HELD.set(HELD.get() - 1);
        if HELD.get() == 0 {
            AHEAD.set(Duration::ZERO);
        }
    }
}

type ClockGettime = unsafe extern "C" fn(libc::clockid_t, *mut libc::timespec) -> libc::c_int;

/// libc's own `clock_gettime`, behind this binary's.
fn machine() -> ClockGettime {
    static REAL: AtomicPtr<libc::c_void> = AtomicPtr::new(std::ptr::null_mut());
    let mut p = REAL.load(Ordering::Relaxed);
    if p.is_null() {
        // SAFETY: a lookup by a NUL-terminated name.
        p = unsafe { libc::dlsym(libc::RTLD_NEXT, c"clock_gettime".as_ptr()) };
        assert!(!p.is_null(), "libc has clock_gettime");
        REAL.store(p, Ordering::Relaxed);
    }
    // SAFETY: `p` is libc's clock_gettime, which has this signature.
    unsafe { std::mem::transmute::<*mut libc::c_void, ClockGettime>(p) }
}

/// # Safety
/// As libc's `clock_gettime`: `tp` is valid to write a timespec to.
#[unsafe(no_mangle)]
unsafe extern "C" fn clock_gettime(clock: libc::clockid_t, tp: *mut libc::timespec) -> libc::c_int {
    // SAFETY: the caller's contract, passed on.
    let r = unsafe { machine()(clock, tp) };
    let ahead = AHEAD.get();
    if r == 0 && clock == libc::CLOCK_MONOTONIC && !ahead.is_zero() {
        // SAFETY: libc wrote `tp`, so it is valid.
        let t = unsafe { &mut *tp };
        let nanos = t.tv_nsec + libc::c_long::from(ahead.subsec_nanos());
        t.tv_sec += ahead.as_secs() as libc::time_t + nanos / 1_000_000_000;
        t.tv_nsec = nanos % 1_000_000_000;
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Harness;
    use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn a_wait_fires_the_timers_due_in_it_in_order_on_a_clock_that_goes_back_with_the_harness() {
        let mut h = Harness::new();
        let fired = Rc::new(RefCell::new(Vec::new()));
        for s in [3, 1, 2] {
            let fired = fired.clone();
            let timer = Timer::from_duration(Duration::from_secs(s));
            let source = h.state.handle.insert_source(timer, move |_, _, _| {
                fired.borrow_mut().push(s);
                TimeoutAction::Drop
            });
            source.expect("a timer");
        }
        let before = std::time::Instant::now();
        h.run_for(2500);
        assert_eq!(*fired.borrow(), [1, 2]);
        assert!(before.elapsed() >= Duration::from_millis(2500));
        assert!(
            ahead() >= Duration::from_secs(1),
            "the wait passed on this thread's clock, {:?} of it",
            ahead()
        );
        drop(h);
        assert_eq!(ahead(), Duration::ZERO);
    }
}
