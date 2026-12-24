//! Ends an X server that keeps the desktop waiting. The window manager and Reprise ask the server
//! on the main loop and wait for its answers without a limit, and any X client can keep the server
//! from giving them: one that raises its priority (SYNC `SetPriority`) is served before all
//! others for as long as it sends, and a single large request runs to its end. Smithay names the
//! work that may wait (`observe_server_waits`), with what Reprise does for each X event. [`Guard`]
//! adds it up per turn of the main loop, and past the limit the `x11-guard` thread kills the
//! server: every pending answer becomes an error.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io;
use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use smithay::reexports::rustix::{
    event::{PollFd, PollFlags, poll},
    io::{Errno, read},
    time::{
        Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
        timerfd_settime,
    },
};
use smithay::xwayland::xwm::observe_server_waits;

/// How long the main loop waits for the X server before the server is ended: in one turn, or in
/// the long ones that ended within [`WINDOW`].
const LIMIT: Duration = Duration::from_secs(10);
/// Longer than the limit, so a client that lets an answer through now and then gains nothing.
const WINDOW: Duration = Duration::from_secs(15);
/// A turn that waits less than this does not count: the desktop still answers, however many events
/// an X client sends.
const SHORT: Duration = Duration::from_secs(1);
/// The timer seen this long after it fired means that the compositor itself stood still (a
/// debugger, SIGSTOP), not that the server kept it waiting.
const LATE: Duration = Duration::from_secs(1);

/// The main loop's waits for the X server.
#[derive(Default)]
struct Waits {
    /// When the wait going on began, and how long it may take.
    began: Option<(Instant, Duration)>,
    /// The waits of this turn so far.
    turn: Duration,
    /// When a turn that was not [`SHORT`] ended and how long it waited, the oldest first.
    past: VecDeque<(Instant, Duration)>,
}

impl Waits {
    /// A wait begins at `now`: how long it may take under `limit`.
    fn begin(&mut self, now: Instant, limit: Duration) -> Duration {
        while (self.past.front()).is_some_and(|(at, _)| now.duration_since(*at) >= WINDOW) {
            self.past.pop_front();
        }
        let past = self.past.iter().map(|(_, waited)| *waited).sum();
        let left = (limit.saturating_sub(past).max(SHORT)).saturating_sub(self.turn);
        self.began = Some((now, left));
        left
    }

    fn end(&mut self, now: Instant) {
        let Some((began, left)) = self.began.take() else {
            return;
        };
        let waited = now.duration_since(began);
        if waited <= left + LATE {
            self.turn += waited;
        }
    }

    fn turn_end(&mut self, now: Instant) {
        let waited = std::mem::take(&mut self.turn);
        if waited >= SHORT {
            self.past.push_back((now, waited));
        }
    }
}

/// The timer that ends the server. Armed only while the main loop is in X work, so an idle desktop
/// never wakes the thread.
struct Alarm {
    timer: OwnedFd,
    armed: Mutex<Armed>,
}

struct Armed {
    after: Duration,
    at: Instant,
}

impl Alarm {
    fn new() -> io::Result<Alarm> {
        Ok(Alarm {
            timer: timerfd_create(
                TimerfdClockId::Monotonic,
                TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
            )?,
            armed: Mutex::new(Armed {
                after: Duration::ZERO,
                at: Instant::now(),
            }),
        })
    }

    /// Fires once after `after`; zero disarms it.
    fn set(&self, after: Duration) {
        self.arm(&mut self.armed(), after);
    }

    fn armed(&self) -> std::sync::MutexGuard<'_, Armed> {
        self.armed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn arm(&self, armed: &mut Armed, after: Duration) {
        *armed = Armed {
            after,
            at: Instant::now() + after,
        };
        let spec = Itimerspec {
            it_interval: Timespec::default(),
            it_value: Timespec {
                tv_sec: after.as_secs() as i64,
                tv_nsec: after.subsec_nanos().into(),
            },
        };
        if let Err(e) = timerfd_settime(&self.timer, TimerfdTimerFlags::empty(), &spec) {
            log::warn!("X11 guard: {e}");
        }
    }

    /// Whether the timer fired. One seen [`LATE`] starts again instead.
    fn fired(&self) -> io::Result<bool> {
        let mut armed = self.armed();
        match read(&self.timer, &mut [0u8; 8]) {
            Ok(_) => {}
            // Disarmed since the poll.
            Err(Errno::AGAIN | Errno::INTR) => return Ok(false),
            Err(e) => return Err(e.into()),
        }
        if armed.at.elapsed() <= LATE {
            return Ok(true);
        }
        let after = armed.after;
        self.arm(&mut armed, after);
        Ok(false)
    }
}

pub struct Guard {
    alarm: Arc<Alarm>,
    waits: RefCell<Waits>,
    killed: Arc<AtomicBool>,
    pub limit: Cell<Duration>,
}

impl Guard {
    /// Watches over the server of `pidfd` until it exits, by the waits of this thread.
    pub fn start(pidfd: OwnedFd) -> io::Result<Rc<Guard>> {
        let guard = Rc::new(Guard::spawn(pidfd)?);
        let heard = guard.clone();
        observe_server_waits(Some(Rc::new(move |waiting| match waiting {
            true => heard.begin(),
            false => heard.end(),
        })));
        Ok(guard)
    }

    fn spawn(pidfd: OwnedFd) -> io::Result<Guard> {
        let alarm = Arc::new(Alarm::new()?);
        let killed = Arc::new(AtomicBool::new(false));
        let (fires, kills) = (alarm.clone(), killed.clone());
        std::thread::Builder::new()
            .name("x11-guard".into())
            .spawn(move || {
                if let Err(e) = watch(&fires, &pidfd, &kills) {
                    log::warn!("X11 guard: {e}");
                }
            })?;
        Ok(Guard {
            alarm,
            waits: RefCell::default(),
            killed,
            limit: Cell::new(LIMIT),
        })
    }

    /// The server went. Whether the guard ended it.
    pub fn stop(&self) -> bool {
        observe_server_waits(None);
        self.killed.load(Ordering::Acquire)
    }

    fn begin(&self) {
        let left = (self.waits.borrow_mut()).begin(Instant::now(), self.limit.get());
        // Zero would disarm the timer.
        self.alarm.set(left.max(Duration::from_nanos(1)));
    }

    fn end(&self) {
        self.alarm.set(Duration::ZERO);
        self.waits.borrow_mut().end(Instant::now());
    }

    /// The main loop's turn is over.
    pub fn turn_end(&self) {
        self.waits.borrow_mut().turn_end(Instant::now());
    }
}

/// Blocks until the server exits, or kills it once `alarm` fires.
fn watch(alarm: &Alarm, server: &OwnedFd, killed: &AtomicBool) -> io::Result<()> {
    loop {
        let mut fds = [
            PollFd::new(server, PollFlags::IN),
            PollFd::new(&alarm.timer, PollFlags::IN),
        ];
        match poll(&mut fds, None) {
            Ok(_) => {}
            Err(Errno::INTR) => continue,
            Err(e) => return Err(e.into()),
        }
        if !fds[0].revents().is_empty() {
            return Ok(());
        }
        if !alarm.fired()? {
            continue;
        }
        log::warn!("the X server kept the desktop waiting too long; ending it");
        killed.store(true, Ordering::Release);
        return crate::screenrecord::signal(server, libc::SIGKILL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::reexports::rustix::process::{Pid, PidfdFlags, pidfd_open};

    const MS: Duration = Duration::from_millis(1);

    /// Whether the server is ended in `turns` turns of `n` waits of `wait` each, with `gap` after
    /// each turn.
    fn fires(turns: u32, n: u32, wait: Duration, gap: Duration) -> bool {
        let mut waits = Waits::default();
        let mut now = Instant::now();
        for _ in 0..turns {
            for _ in 0..n {
                if waits.begin(now, LIMIT) < wait {
                    return true;
                }
                now += wait;
                waits.end(now);
            }
            waits.turn_end(now);
            now += gap;
        }
        false
    }

    #[test]
    fn short_turns_never_end_the_server() {
        assert!(!fires(1_000, 90, MS * 10, Duration::ZERO));
        assert!(!fires(1_000, 1, MS * 990, MS));
    }

    #[test]
    fn one_long_turn_ends_the_server_however_short_its_waits_are() {
        assert!(fires(1, 1, MS * 10_001, Duration::ZERO));
        assert!(fires(1, 1_024, MS * 10, Duration::ZERO));
        assert!(!fires(1, 1_000, MS * 10, Duration::ZERO), "the limit");
    }

    #[test]
    fn long_turns_add_up_over_the_window_and_old_ones_leave_it() {
        assert!(fires(4, 1, MS * 3_000, MS * 100));
        assert!(fires(4, 300, MS * 10, MS * 100));
        assert!(!fires(3, 1, MS * 3_000, MS * 100));
        assert!(!fires(100, 1, MS * 9_000, WINDOW));
    }

    #[test]
    fn a_wait_the_compositor_was_stopped_in_does_not_count() {
        let mut waits = Waits::default();
        let now = Instant::now();
        let left = waits.begin(now, LIMIT);
        let now = now + left + LATE + MS;
        waits.end(now);
        assert_eq!(waits.begin(now, LIMIT), LIMIT);
    }

    /// A stand-in for the X server and its guard, at the shortest limit there is.
    fn guarded() -> (std::process::Child, Guard) {
        let child = (std::process::Command::new("sleep").arg("60"))
            .spawn()
            .expect("sleep");
        let pidfd = pidfd_open(Pid::from_child(&child), PidfdFlags::empty()).expect("pidfd");
        let guard = Guard::spawn(pidfd).expect("the guard");
        guard.limit.set(SHORT);
        (child, guard)
    }

    fn until_ended(child: &mut std::process::Child) {
        let end = Instant::now() + Duration::from_secs(20);
        while child.try_wait().expect("wait").is_none() {
            assert!(Instant::now() < end, "the wait ends the server");
            std::thread::sleep(MS * 5);
        }
    }

    #[test]
    fn only_a_wait_past_the_limit_ends_the_server() {
        let (mut child, guard) = guarded();
        guard.begin();
        guard.end();
        std::thread::sleep(SHORT + MS * 200);
        assert!(child.try_wait().expect("wait").is_none(), "no wait goes on");

        guard.begin();
        until_ended(&mut child);
        assert!(guard.stop());
    }

    #[test]
    fn a_timer_seen_late_gives_the_wait_its_time_again() {
        let (mut child, guard) = guarded();
        guard.begin();
        let stopped = guard.alarm.armed();
        std::thread::sleep(SHORT + LATE + MS * 200);
        drop(stopped);
        std::thread::sleep(MS * 200);
        assert!(child.try_wait().expect("wait").is_none(), "seen too late");

        until_ended(&mut child);
        assert!(guard.stop());
    }

    #[test]
    fn the_waits_of_a_turn_end_with_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let Some(_x) = h.connect_x11() else {
            return;
        };
        let guard = h.state.xwayland.guard.clone().expect("the guard");
        guard.begin();
        guard.end();
        assert_ne!(guard.waits.borrow().turn, Duration::ZERO);
        h.state.turn_end();
        assert_eq!(guard.waits.borrow().turn, Duration::ZERO);
    }
}
