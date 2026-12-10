//! Whether a window's client still answers pings.
//!
//! One ping is out per xdg client (`ShellClient::send_ping`) or X11 window (`_NET_WM_PING`) at a
//! time, timed by `PING_TIMEOUT`. A ping no longer out that never timed out was answered.

use std::collections::HashMap;
use std::os::fd::{FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use smithay::reexports::calloop::{
    Interest, Mode, PostAction, RegistrationToken,
    generic::Generic,
    timer::{TimeoutAction, Timer},
};
use smithay::reexports::wayland_server::Resource;
use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::shell::PingError;
use smithay::wayland::shell::xdg::ShellClient;
use smithay::xwayland::xwm::PingError as X11PingError;

use crate::compositor::State;
use crate::dialog::Dialog;
use crate::window::{Kind, WindowId};

/// Least time between two pings input sends to one window.
pub const PING_EVERY: Duration = Duration::from_secs(2);

/// Least time between two pings to one window while a Task Manager watches which answer
/// (`State::watch_responding`).
pub const WATCH_EVERY: Duration = Duration::from_secs(5);

/// How long a client has to answer a ping (sent by input, a close or the focus) before it counts
/// as hung: its window shows "(Not Responding)" under a veil, and a close asked of it opens End
/// Program.
pub const PING_TIMEOUT: Duration = Duration::from_secs(5);

/// Least time between two pings to the focused window while it has the focus, so a hang shows
/// without input.
pub const FOCUSED_EVERY: Duration = Duration::from_secs(5);

/// How often programs with a window are checked for [`dying`] while a kill is suspected (a
/// thread left, a ping timed out, End Now), for one whose kill nothing else reports.
const DYING_EVERY: Duration = Duration::from_secs(2);

/// How long the [`dying`] check runs after the last suspicion that armed it.
const DYING_FOR: Duration = Duration::from_secs(30);

/// How long a program found [`killed`] when a thread left has to finish exiting before its
/// connections are dropped. `exit_group` also leaves SIGKILL pending on the threads it ends, and a
/// clean exit closes the socket well within this, so its last requests are still read.
const KILL_SETTLE: Duration = Duration::from_millis(250);

/// One window's ping record.
#[derive(Debug, Default)]
pub struct Liveness {
    waiting: bool,
    last_ping: Option<Instant>,
    hung: bool,
}

impl Liveness {
    /// Whether a ping is due at `now`: none is out and the last went `every` ago or more.
    pub fn due(&mut self, now: Instant, outstanding: bool, every: Duration) -> bool {
        self.settle(outstanding);
        !outstanding
            && self
                .last_ping
                .is_none_or(|t| now.saturating_duration_since(t) >= every)
    }

    /// A ping went out at `now`.
    pub fn pinged(&mut self, now: Instant) {
        self.waiting = true;
        self.last_ping = Some(now);
    }

    /// A ping went unanswered past its timeout.
    pub fn timed_out(&mut self) {
        self.waiting = false;
        self.hung = true;
    }

    /// A ping went out of time while nobody could see the window: no hang, the next ping waits
    /// again.
    pub fn excused(&mut self) {
        self.waiting = false;
    }

    /// Whether its last ping timed out and the client has not answered since.
    pub fn is_hung(&self) -> bool {
        self.hung
    }

    /// The client answered a ping: whether it was hung until now. A commit is no answer: a client
    /// drawing from another thread may still not read its requests.
    pub fn answered(&mut self) -> bool {
        self.waiting = false;
        std::mem::take(&mut self.hung)
    }

    /// The window is being asked to close: whether its client is already known not to answer, so
    /// End Program opens at once.
    pub fn hung(&mut self, outstanding: bool) -> bool {
        self.settle(outstanding);
        self.hung
    }

    fn settle(&mut self, outstanding: bool) {
        if self.waiting && !outstanding {
            self.waiting = false;
            self.hung = false;
        }
    }
}

fn may_end(pid: i32, own: i32, xwayland: i32) -> bool {
    pid > 1 && pid != own && pid != xwayland
}

/// The index and pid of each End Program among `dialogs` (their `end_program_pid`s) whose pid
/// `ends` picks.
fn end_programs(dialogs: &[Option<i32>], ends: impl Fn(i32) -> bool) -> Vec<(usize, i32)> {
    dialogs
        .iter()
        .enumerate()
        .filter_map(|(i, pid)| pid.filter(|&p| ends(p)).map(|p| (i, p)))
        .collect()
}

/// Whether `pid` never answers again: its main thread has SIGKILL pending, which a main thread
/// blocked on a dead mount keeps, or has exited (state Z or X) while the program is torn down
/// ([`killed`]) or has no other thread. A main thread that exited by itself while others run
/// (`pthread_exit`) leaves a program that still answers.
fn dying(pid: i32) -> bool {
    dying_by(
        &std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default(),
        || killed(pid) || threads(pid) <= 1,
    )
}

/// [`dying`] from a `/proc/<pid>/stat` line, with `torn_down` read only for an exited main
/// thread. Its `signal` field is the thread's own pending mask, where a fatal signal or
/// `exit_group` puts SIGKILL on every thread it ends.
fn dying_by(stat: &str, torn_down: impl FnOnce() -> bool) -> bool {
    let state = stat_fields(stat).next().and_then(|s| s.chars().next());
    stat_signal(stat).is_some_and(|m| m & sigkill_bit() != 0)
        || (matches!(state, Some('Z' | 'X')) && torn_down())
}

fn threads(pid: i32) -> usize {
    std::fs::read_dir(format!("/proc/{pid}/task")).map_or(0, |d| d.count())
}

/// The `signal` field (31) of a `/proc/<pid>/stat` line; `state` is field 3.
fn stat_signal(stat: &str) -> Option<u64> {
    stat_fields(stat).nth(28)?.parse().ok()
}

/// The fields of a `/proc/<pid>/stat` line from `state` on; the command name before them may
/// hold `)`.
fn stat_fields(stat: &str) -> impl Iterator<Item = &str> {
    stat.rsplit_once(')')
        .map_or("", |(_, rest)| rest)
        .split_ascii_whitespace()
}

fn sigkill_bit() -> u64 {
    1 << (libc::SIGKILL - 1)
}

/// Whether `pid` is being torn down: a thread of it has SIGKILL pending, as a fatal signal and
/// `exit_group` leave on every thread they end. A thread stuck on a dead mount keeps it pending.
fn killed(pid: i32) -> bool {
    std::fs::read_dir(format!("/proc/{pid}/task"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|t| {
            std::fs::read_to_string(t.path().join("status")).is_ok_and(|s| sigkill_pending(&s))
        })
}

/// Whether a `/proc/<pid>/task/<tid>/status` holds SIGKILL in its pending masks.
fn sigkill_pending(status: &str) -> bool {
    let bit = sigkill_bit();
    status
        .lines()
        .filter_map(|l| {
            l.strip_prefix("SigPnd:")
                .or_else(|| l.strip_prefix("ShdPnd:"))
        })
        .filter_map(|v| u64::from_str_radix(v.trim(), 16).ok())
        .any(|mask| mask & bit != 0)
}

/// Threads of a program watched for exit; one other than a stuck thread is enough.
const WATCHED_THREADS: usize = 4;

/// Pidfds that turn readable when a thread of `pid` other than its main one exits
/// (`PIDFD_THREAD`, Linux 6.9+), for its `n` oldest not in `known`. A main thread's pidfd stays
/// quiet while any other thread lives, so it is not taken.
fn thread_pidfds(pid: i32, known: &[i32], n: usize) -> Vec<(i32, OwnedFd)> {
    let mut tids: Vec<i32> = std::fs::read_dir(format!("/proc/{pid}/task"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|t| t.file_name().to_str()?.parse().ok())
        .filter(|&t| t != pid && !known.contains(&t))
        .collect();
    tids.sort_unstable();
    tids.into_iter()
        .take(n)
        .filter_map(|tid| match thread_pidfd(tid) {
            Ok(fd) => Some((tid, fd)),
            Err(e) => {
                log::debug!("pidfd_open {tid}: {e}");
                None
            }
        })
        .collect()
}

fn thread_pidfd(tid: i32) -> std::io::Result<OwnedFd> {
    pidfd(tid, libc::PIDFD_THREAD)
}

/// A pidfd that turns readable once every thread of process `pid` has exited.
pub(crate) fn process_pidfd(pid: i32) -> std::io::Result<OwnedFd> {
    pidfd(pid, 0)
}

fn pidfd(pid: i32, flags: libc::c_uint) -> std::io::Result<OwnedFd> {
    // SAFETY: pidfd_open takes a pid and flags, no pointers.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, flags) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` is a descriptor pidfd_open just returned; nothing else owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

/// The name End Program gives the program going by `app_id`: its desktop entry's, else the id.
fn app_name(index: &[reprisefs::apps::AppEntry], app_id: &str) -> Option<String> {
    let app = reprisefs::apps::AppId::new(app_id)?;
    let entry = reprisefs::apps::entry_for_app_id(index, &app, |_| true);
    Some(entry.map_or_else(|| app_id.to_string(), |e| e.name.clone()))
}

fn program_name(pid: i32) -> Option<String> {
    reprisefs::multicall::program_of(pid)
        .map(str::to_string)
        .or_else(|| {
            std::fs::read_link(format!("/proc/{pid}/exe"))
                .ok()
                .and_then(|exe| exe_name(&exe.to_string_lossy()))
        })
        .or_else(|| {
            let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
            Some(comm.trim_end().to_string()).filter(|c| !c.is_empty())
        })
}

fn exe_name(link: &str) -> Option<String> {
    let path = link.strip_suffix(" (deleted)").unwrap_or(link);
    let name = path.rsplit('/').next()?;
    (!name.is_empty()).then(|| name.to_string())
}

#[derive(Default)]
pub struct Hang {
    windows: HashMap<WindowId, WindowHang>,
    pings: HashMap<Target, RegistrationToken>,
    /// The threads watched per client pid with a window.
    threads: HashMap<i32, Threads>,
    /// The timer of the [`dying`] check and when it stops, while a kill is suspected and a pid in
    /// `threads` is not yet dropped.
    dying_check: Option<(RegistrationToken, Instant)>,
    next_key: u64,
    /// The ping round's timer, while a Task Manager watches.
    watch: Option<RegistrationToken>,
    /// The focused window's ping timer, while a window has the focus.
    focused: Option<RegistrationToken>,
    /// The windows last reported not responding (`TrayCommand::NotResponding`).
    not_responding: Vec<reprisebus::tray::Hung>,
}

/// The pids the periodic [`dying`] check reads: those with a window not yet dropped. None stops
/// the timer.
fn dying_scan(threads: &HashMap<i32, Threads>) -> Vec<i32> {
    threads
        .iter()
        .filter(|(_, t)| !t.dropped)
        .map(|(&p, _)| p)
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
/// An xdg client answers for all its windows; an X11 window answers for itself.
enum Target {
    Client(u64),
    X11(u32),
}

#[derive(Default)]
struct WindowHang {
    liveness: Liveness,
    close_asked: bool,
    /// The bus name whose End Task closed the window without End Program, which is due again
    /// once that name leaves ([`State::end_task_caller_left`]).
    end_task_by: Option<String>,
}

#[derive(Clone, Copy)]
struct ClientKey(u64);

#[derive(Default)]
struct Threads {
    /// The pidfd source per watched tid still running.
    watched: Vec<(i32, RegistrationToken)>,
    /// The process pidfd source, until the program exits.
    exit: Option<RegistrationToken>,
    /// Its connections were dropped when the first thread left on the kill.
    dropped: bool,
}

impl State {
    fn client_key(&mut self, client: &ShellClient) -> Option<u64> {
        let next = &mut self.hang.next_key;
        client
            .with_data(|d| {
                d.insert_if_missing(|| {
                    *next += 1;
                    ClientKey(*next)
                });
                d.get::<ClientKey>().map(|k| k.0)
            })
            .ok()
            .flatten()
    }

    fn ping_target(&mut self, w: WindowId) -> Option<Target> {
        let win = self.win(w)?;
        match &win.kind {
            Kind::Xdg(t) => {
                let client = t.client();
                self.client_key(&client).map(Target::Client)
            }
            Kind::X11(x) if !win.override_redirect => Some(Target::X11(x.window_id())),
            Kind::X11(_) => None,
        }
    }

    fn ping_outstanding(&mut self, w: WindowId) -> bool {
        self.ping_target(w)
            .is_some_and(|t| self.hang.pings.contains_key(&t))
    }

    fn window_hang(&mut self, w: WindowId) -> &mut WindowHang {
        let windows = &self.windows;
        self.hang
            .windows
            .retain(|id, _| windows.iter().any(|x| x.id == *id));
        self.hang.windows.entry(w).or_default()
    }

    /// Window `w` was asked to close: ping its client, and with `end_program` a client that does
    /// not answer within `PING_TIMEOUT` gets End Program. A ping input sent earlier and still out
    /// stands in for the close's own, so its timeout comes sooner. A [`dying`] program's client is
    /// dropped instead.
    pub fn ping_on_close(&mut self, w: WindowId, end_program: bool) {
        if self.drop_exited(w) {
            return;
        }
        let outstanding = self.ping_outstanding(w);
        let h = self.window_hang(w);
        h.close_asked |= end_program;
        let hung = h.liveness.hung(outstanding);
        if !outstanding {
            self.ping(w);
        }
        self.show_hung(w);
        if hung && end_program {
            self.offer_end(w);
        }
    }

    /// Input reached window `w`: ping its client when one is due (`PING_EVERY`), so a client
    /// that stops answering is known before the window is asked to close; a [`dying`] one is
    /// dropped instead.
    pub fn input_reached(&mut self, w: WindowId) {
        self.ping_when_due(w, PING_EVERY);
        self.ping_focused();
    }

    /// Whether nobody can see window `w`: the session is off the seat, its side is locked, or its
    /// output is powered off.
    pub fn unseen(&self, w: WindowId) -> bool {
        !crate::backend::session_active(self)
            || self.window_locked(w)
            || (self.window_output(w))
                .is_some_and(|o| crate::backend::output_power(self, o) == Some(false))
    }

    /// Ping mapped window `w` unless one went out under `every` ago or is still out.
    fn ping_when_due(&mut self, w: WindowId, every: Duration) {
        if !self.win(w).is_some_and(|x| x.mapped) {
            return;
        }
        let outstanding = self.ping_outstanding(w);
        if (self.window_hang(w).liveness).due(Instant::now(), outstanding, every)
            && !self.drop_exited(w)
        {
            self.ping(w);
        }
        self.show_hung(w);
    }

    /// A window took the focus, or input or an unlock showed it again: ping the focused window
    /// every `FOCUSED_EVERY` until none has it or nobody can see it ([`State::unseen`]).
    pub fn ping_focused(&mut self) {
        if self.hang.focused.is_some() {
            return;
        }
        let timer =
            self.handle
                .insert_source(Timer::from_duration(FOCUSED_EVERY), |_, _, state| {
                    let Some(w) = state.focused.filter(|&w| !state.unseen(w)) else {
                        state.hang.focused = None;
                        return TimeoutAction::Drop;
                    };
                    state.ping_when_due(w, FOCUSED_EVERY);
                    TimeoutAction::ToDuration(FOCUSED_EVERY)
                });
        match timer {
            Ok(t) => self.hang.focused = Some(t),
            Err(e) => log::warn!("focused ping timer: {}", e.error),
        }
    }

    /// Whether window `w`'s client is known not to answer ([`Liveness::is_hung`]).
    pub fn is_hung(&self, w: WindowId) -> bool {
        (self.hang.windows.get(&w)).is_some_and(|h| h.liveness.is_hung())
    }

    /// Show window `w` as hung or not as its liveness says: its title, task button and switcher
    /// entry read "(Not Responding)" and a veil covers its client area while it is.
    fn show_hung(&mut self, w: WindowId) {
        let hung = self.is_hung(w);
        let Some(win) = self.win_mut(w) else {
            return;
        };
        if std::mem::replace(&mut win.not_responding, hung) == hung {
            return;
        }
        let title = crate::retitle::Changes {
            title: true,
            ..Default::default()
        };
        self.retitled(w, title);
        crate::dim::frame(self);
        let listed = crate::switcherview::Entry::Window(w);
        if (self.switcher.panel.as_ref()).is_some_and(|sw| sw.entries.contains(&listed)) {
            self.redraw_switcher();
        }
    }

    /// Whether a Task Manager watches which windows answer. While one does, each window is
    /// pinged every `WATCH_EVERY`, so a client that stops answering is known without input.
    pub fn watch_responding(&mut self, on: bool) {
        if on == self.hang.watch.is_some() {
            return;
        }
        if let Some(t) = self.hang.watch.take() {
            self.handle.remove(t);
        }
        if !on {
            return;
        }
        let timer = self
            .handle
            .insert_source(Timer::immediate(), |_, _, state| {
                state.ping_round();
                TimeoutAction::ToDuration(WATCH_EVERY)
            });
        match timer {
            Ok(t) => self.hang.watch = Some(t),
            Err(e) => log::warn!("ping round timer: {}", e.error),
        }
    }

    /// Ping every mapped window whose client is due one.
    fn ping_round(&mut self) {
        let now = Instant::now();
        let ids: Vec<WindowId> = (self.windows.iter())
            .filter(|w| w.mapped)
            .map(|w| w.id)
            .collect();
        for w in ids {
            let outstanding = self.ping_outstanding(w);
            if (self.window_hang(w).liveness).due(now, outstanding, WATCH_EVERY) {
                self.ping(w);
            }
            self.show_hung(w);
        }
        self.publish_responding();
    }

    /// Each mapped window whose client does not answer: its app id and pid.
    pub fn not_responding(&self) -> Vec<reprisebus::tray::Hung> {
        let mut out: Vec<reprisebus::tray::Hung> = (self.windows.iter())
            .filter(|w| w.mapped)
            .filter(|w| self.is_hung(w.id))
            .map(|w| {
                let pid = self.client_pid(w.id).and_then(|p| u32::try_from(p).ok());
                (w.app_id(), pid.unwrap_or(0))
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// Tell the bus when [`Self::not_responding`] changed.
    fn publish_responding(&mut self) {
        let now = self.not_responding();
        if now != self.hang.not_responding {
            self.hang.not_responding = now.clone();
            crate::tray::send(self, crate::tray::TrayCommand::NotResponding(now));
        }
    }

    /// The client of windows `ws` answered: close End Program for each that was hung, and forget a
    /// close asked of it, so End Program needs one asked during a later hang.
    fn recovered(&mut self, ws: &[WindowId]) {
        let mut pids = Vec::new();
        let mut any = false;
        for &w in ws {
            let was_hung = (self.hang.windows.get_mut(&w)).is_some_and(|h| {
                h.close_asked = false;
                h.liveness.answered()
            });
            any |= was_hung;
            if was_hung && let Some(pid) = self.client_pid(w) {
                pids.push(pid);
            }
            self.show_hung(w);
        }
        if !pids.is_empty() {
            self.close_end_programs(|p| pids.contains(&p), "is responding again");
        }
        if any {
            self.publish_responding();
        }
    }

    /// Ping window `w`'s client and note it when one went out. An X11 client without
    /// `_NET_WM_PING` gets none, so never End Program. One whose last ping timed out still has it
    /// out (Smithay sends one at a time); the wait starts again on that one. Threads started since
    /// the last ping join the watch.
    fn ping(&mut self, w: WindowId) {
        let Some(target) = self.ping_target(w) else {
            return;
        };
        self.watch_threads(w);
        let Some(win) = self.win(w) else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        let sent = match &win.kind {
            Kind::Xdg(t) => match t.client().send_ping(serial) {
                Ok(()) | Err(PingError::PingAlreadyPending(_)) => true,
                Err(PingError::DeadSurface) => false,
            },
            // The timestamp must not be 0 (CurrentTime).
            Kind::X11(x) => match x.send_ping(u32::from(serial).max(1)) {
                Ok(()) | Err(X11PingError::PingAlreadyPending(_)) => true,
                Err(e) => {
                    log::debug!("x11 ping: {e}");
                    false
                }
            },
        };
        if !sent {
            return;
        }
        let timer =
            self.handle
                .insert_source(Timer::from_duration(PING_TIMEOUT), move |_, _, state| {
                    state.ping_timed_out(target);
                    TimeoutAction::Drop
                });
        match timer {
            Ok(t) => {
                if let Some(old) = self.hang.pings.insert(target, t) {
                    self.handle.remove(old);
                }
            }
            Err(e) => log::warn!("ping timer: {}", e.error),
        }
        self.window_hang(w).liveness.pinged(Instant::now());
    }

    /// `client` answered its ping.
    pub fn pong(&mut self, client: ShellClient) {
        if let Some(key) = self.client_key(&client) {
            self.answered(Target::Client(key));
        }
    }

    /// X11 window `window` answered its `_NET_WM_PING`.
    pub fn x11_pong(&mut self, window: u32) {
        self.answered(Target::X11(window));
    }

    fn answered(&mut self, target: Target) {
        if let Some(t) = self.hang.pings.remove(&target) {
            self.handle.remove(t);
        }
        let ws = self.windows_of(target);
        self.recovered(&ws);
    }

    fn windows_of(&mut self, target: Target) -> Vec<WindowId> {
        let ids: Vec<WindowId> = self.windows.iter().map(|w| w.id).collect();
        ids.into_iter()
            .filter(|&w| self.ping_target(w) == Some(target))
            .collect()
    }

    /// The ping of `w`'s client runs out, as a client that never answers makes it.
    #[cfg(test)]
    pub(crate) fn ping_runs_out(&mut self, w: WindowId) {
        let target = self.ping_target(w).expect("ping target");
        self.ping_timed_out(target);
    }

    /// Its windows are hung until it answers a ping. A window nobody can see ([`State::unseen`])
    /// gets no frame callbacks, so a client waiting on one is excused.
    fn ping_timed_out(&mut self, target: Target) {
        self.hang.pings.remove(&target);
        let ws = self.windows_of(target);
        if ws.iter().all(|&w| self.unseen(w)) {
            for w in ws {
                self.window_hang(w).liveness.excused();
            }
            return;
        }
        self.arm_dying_check();
        if ws.first().is_some_and(|&w| self.drop_exited(w)) {
            return;
        }
        for w in ws {
            self.window_hang(w).liveness.timed_out();
            self.show_hung(w);
            self.offer_end(w);
        }
        self.publish_responding();
    }

    /// A [`dying`] program never answers again, but a thread of it stuck on a dead mount keeps its
    /// socket open: disconnect the client behind `w` so its windows go.
    fn drop_exited(&mut self, w: WindowId) -> bool {
        let Some(pid) = self.client_pid(w).filter(|&p| self.may_end(p) && dying(p)) else {
            return false;
        };
        self.disconnect(w, pid)
    }

    /// Watch threads of window `w`'s program (`thread_pidfds`), up to `WATCHED_THREADS` running,
    /// so a kill that leaves a thread stuck is known when the others exit rather than when a ping
    /// times out, and the program's own exit (`process_pidfd`) for a socket another process
    /// still holds. Called at map and again at each ping for threads started since.
    pub fn watch_threads(&mut self, w: WindowId) {
        let Some(pid) = self.client_pid(w).filter(|&p| self.may_end(p)) else {
            return;
        };
        let mut threads = self.hang.threads.remove(&pid).unwrap_or_default();
        if threads.exit.is_none() && !threads.dropped {
            threads.exit = self.watch_exit(pid);
        }
        let known: Vec<i32> = threads.watched.iter().map(|&(t, _)| t).collect();
        let n = WATCHED_THREADS.saturating_sub(known.len());
        let fresh = if threads.dropped || n == 0 {
            Vec::new()
        } else {
            thread_pidfds(pid, &known, n)
        };
        for (tid, fd) in fresh {
            let source = Generic::new(fd, Interest::READ, Mode::Level);
            match self.handle.insert_source(source, move |_, _, state| {
                state.thread_left(pid, tid);
                Ok(PostAction::Remove)
            }) {
                Ok(t) => threads.watched.push((tid, t)),
                Err(e) => log::warn!("pidfd source: {}", e.error),
            }
        }
        self.hang.threads.insert(pid, threads);
    }

    /// A source that drops `pid`'s connections once it has exited, after `KILL_SETTLE` so the
    /// last requests of a socket it shared with a child are still read.
    fn watch_exit(&mut self, pid: i32) -> Option<RegistrationToken> {
        let fd = process_pidfd(pid)
            .inspect_err(|e| log::debug!("pidfd_open {pid}: {e}"))
            .ok()?;
        let source = Generic::new(fd, Interest::READ, Mode::Level);
        self.handle
            .insert_source(source, move |_, _, state| {
                if let Some(t) = state.hang.threads.get_mut(&pid) {
                    t.exit = None;
                    state.settle_then_drop(pid, "exited", |_| true);
                }
                Ok(PostAction::Remove)
            })
            .inspect_err(|e| log::warn!("pidfd source: {}", e.error))
            .ok()
    }

    /// Check for [`dying`] programs every `DYING_EVERY` for the next `DYING_FOR`.
    fn arm_dying_check(&mut self) {
        let until = Instant::now() + DYING_FOR;
        if let Some((_, u)) = self.hang.dying_check.as_mut() {
            *u = until;
            return;
        }
        if dying_scan(&self.hang.threads).is_empty() {
            return;
        }
        let timer = self
            .handle
            .insert_source(Timer::from_duration(DYING_EVERY), |_, _, state| {
                state.dying_check()
            });
        match timer {
            Ok(t) => self.hang.dying_check = Some((t, until)),
            Err(e) => log::warn!("dying check timer: {}", e.error),
        }
    }

    /// Drops each program with a window found [`dying`]; the timer ends once none is left to read
    /// or `DYING_FOR` passed.
    fn dying_check(&mut self) -> TimeoutAction {
        for pid in dying_scan(&self.hang.threads) {
            if dying(pid) {
                log::info!("pid {pid}: dying, found by the periodic check");
                self.drop_program(pid);
            }
        }
        let until = self.hang.dying_check.map(|(_, u)| u);
        if dying_scan(&self.hang.threads).is_empty() || until.is_none_or(|u| Instant::now() >= u) {
            self.hang.dying_check = None;
            TimeoutAction::Drop
        } else {
            TimeoutAction::ToDuration(DYING_EVERY)
        }
    }

    /// Thread `tid` of `pid` exited. A program still [`killed`] after `KILL_SETTLE` loses its
    /// connections; a thread that ended by itself changes nothing.
    fn thread_left(&mut self, pid: i32, tid: i32) {
        let Some(threads) = self.hang.threads.get_mut(&pid) else {
            return;
        };
        threads.watched.retain(|&(t, _)| t != tid);
        if threads.dropped || !killed(pid) {
            return;
        }
        self.arm_dying_check();
        self.settle_then_drop(pid, &format!("killed, thread {tid} exited"), killed);
    }

    /// After `KILL_SETTLE`, drop `pid`'s connections if it still has some and `still(pid)`.
    fn settle_then_drop(&mut self, pid: i32, why: &str, still: fn(i32) -> bool) {
        let why = why.to_string();
        let timer =
            self.handle
                .insert_source(Timer::from_duration(KILL_SETTLE), move |_, _, state| {
                    if state.hang.threads.get(&pid).is_some_and(|t| !t.dropped) && still(pid) {
                        log::info!("pid {pid}: {why}");
                        state.drop_program(pid);
                    }
                    TimeoutAction::Drop
                });
        if let Err(e) = timer {
            log::warn!("kill settle timer: {}", e.error);
        }
    }

    /// Disconnect every client behind `pid`'s windows, once.
    fn drop_program(&mut self, pid: i32) {
        let Some(threads) = self.hang.threads.get_mut(&pid).filter(|t| !t.dropped) else {
            return;
        };
        threads.dropped = true;
        let ws: Vec<WindowId> = self
            .windows
            .iter()
            .map(|w| w.id)
            .filter(|&w| self.client_pid(w) == Some(pid))
            .collect();
        let mut seen = Vec::new();
        for w in ws {
            if let Some(target) = self.ping_target(w).filter(|t| !seen.contains(t)) {
                seen.push(target);
                self.disconnect(w, pid);
            }
        }
    }

    /// Disconnect the client behind window `w`, program `pid`, which has exited or is being killed.
    fn disconnect(&mut self, w: WindowId, pid: i32) -> bool {
        let Some(win) = self.win(w) else {
            return false;
        };
        log::info!(
            "window {w:?}: pid {pid} has exited or is being killed; dropping its connection"
        );
        match &win.kind {
            Kind::Xdg(t) => {
                if let Some(c) = t.wl_surface().client() {
                    self.drop_client(c.id());
                }
            }
            Kind::X11(x) => self.xwayland.kill_owner(x.window_id(), pid as u32),
        }
        true
    }

    /// Whether End Program may kill `pid`: never the compositor itself or the Xwayland server under
    /// every X11 window.
    pub fn may_end(&self, pid: i32) -> bool {
        may_end(pid, std::process::id() as i32, self.xwayland.pid())
    }

    /// Only a window asked to close gets End Program, once per close.
    fn offer_end(&mut self, w: WindowId) {
        let Some((title, app_id)) = self
            .win(w)
            .filter(|x| x.mapped)
            .map(|x| (x.title(), x.app_id()))
        else {
            return;
        };
        let h = self.window_hang(w);
        if !h.close_asked {
            return;
        }
        h.close_asked = false;
        if crate::sessionend::closing(self) {
            log::info!("window {w:?} ({app_id:?}) is not responding; the session end lists it");
            return;
        }
        let Some(pid) = self.client_pid(w).filter(|&p| self.may_end(p)) else {
            log::info!("window {w:?} ({app_id:?}) is not responding; no pid to end");
            return;
        };
        log::info!("window {w:?} ({app_id:?}, pid {pid}) is not responding");
        crate::taskpreview::end_program_opened(self, w);
        if let Some(name) = app_name(&self.app_index, &app_id) {
            self.open_dialog(Dialog::end_program(&name, pid));
            return;
        }
        let d = Dialog::end_program(&title, pid);
        let titled = d.title.clone();
        let id = self.open_dialog_id(d);
        self.name_end_program_off_loop(pid, id, titled);
    }

    /// Name End Program's box `id` over `pid`, a window without an app id, by its process once
    /// `/proc` is read on a thread: a hung process can hold that read up. The box keeps the
    /// window's title for a process that forwards X11 windows ([`signalled`]) or has no name.
    /// A box held under a Welcome panel (`id` None) is named by its pid and `titled` caption.
    fn name_end_program_off_loop(&mut self, pid: i32, id: Option<u64>, titled: String) {
        let claims = self.pid_claims(pid);
        self.spawn_job(move || {
            let name = signals(pid, claims).then(|| program_name(pid)).flatten();
            Box::new(move |state: &mut State| {
                if let Some(name) = name {
                    state.rename_end_program(pid, id, &titled, &name);
                }
            })
        });
    }

    /// Name the program `name` in the caption of End Program's box `id` if it is still up, or in
    /// a held box over `pid` still `titled`.
    fn rename_end_program(&mut self, pid: i32, id: Option<u64>, titled: &str, name: &str) {
        for d in &mut self.dialogs.held {
            if d.end_program_pid() == Some(pid) && d.title == titled {
                d.name_end_program(name);
            }
        }
        let index = id.and_then(|id| self.dialog_index(id));
        // A box this call only raised keeps a name it was given before.
        let Some(i) = index.filter(|&i| self.dialogs.views[i].dialog.title == titled) else {
            return;
        };
        self.dialogs.views[i].dialog.name_end_program(name);
        self.refit_dialog(i);
        self.redraw_dialog(i);
        self.redraw_taskbars();
    }

    /// A window went away: close each End Program and thread watch whose program has no window
    /// left.
    pub fn close_ended_programs(&mut self) {
        let live: Vec<i32> = self
            .windows
            .iter()
            .filter_map(|w| self.client_pid(w.id))
            .collect();
        let gone: Vec<i32> = self
            .hang
            .threads
            .keys()
            .copied()
            .filter(|p| !live.contains(p))
            .collect();
        let mut stale = Vec::new();
        for pid in gone {
            let threads = self.hang.threads.remove(&pid).unwrap_or_default();
            stale.extend(threads.watched.into_iter().map(|(_, t)| t));
            stale.extend(threads.exit);
        }
        if dying_scan(&self.hang.threads).is_empty()
            && let Some((t, _)) = self.hang.dying_check.take()
        {
            self.handle.remove(t);
        }
        // An exited program's pidfds turn readable with its socket's hang-up, so their events may
        // wait in this dispatch; the sources go once it ends, and meanwhile find no watch.
        if !stale.is_empty() {
            self.handle.insert_idle(move |state| {
                for t in stale {
                    state.handle.remove(t);
                }
            });
        }
        self.close_end_programs(|p| !live.contains(&p), "has no window left");
    }

    /// An End Program for `pid` was cleared away unanswered: it is offered again once no Welcome
    /// panel is up ([`State::offer_due_ends`]), or at the next timed-out ping of its windows.
    pub(crate) fn end_program_due(&mut self, pid: i32) {
        let ws: Vec<WindowId> = (self.windows.iter())
            .map(|w| w.id)
            .filter(|&w| self.client_pid(w) == Some(pid))
            .collect();
        for w in ws {
            self.window_hang(w).close_asked = true;
        }
    }

    /// Whether a window of `pid` is hung.
    pub(crate) fn hangs(&self, pid: i32) -> bool {
        (self.hang.windows.iter())
            .any(|(&w, h)| h.liveness.is_hung() && self.client_pid(w) == Some(pid))
    }

    /// Offer End Program for each hung window it is due for; none while a closing session end lists them.
    pub(crate) fn offer_due_ends(&mut self) {
        if crate::sessionend::closing(self) {
            return;
        }
        let due: Vec<WindowId> = (self.hang.windows.iter())
            .filter(|(_, h)| h.close_asked && h.liveness.is_hung())
            .map(|(&w, _)| w)
            .collect();
        for w in due {
            self.offer_end(w);
        }
    }

    fn close_end_programs(&mut self, ends: impl Fn(i32) -> bool, why: &str) {
        let pids: Vec<Option<i32>> = self
            .dialogs
            .views
            .iter()
            .map(|v| v.dialog.end_program_pid())
            .collect();
        for (i, pid) in end_programs(&pids, ends).into_iter().rev() {
            log::info!("end program: pid {pid} {why}; closing");
            self.close_dialog_at(i);
        }
    }

    /// End Program's End Now: [`State::end_process`] `pid` while a window still holds it, so a pid
    /// reused since the dialog opened is spared.
    pub fn end_program(&mut self, pid: i32) {
        let owns = self
            .windows
            .iter()
            .any(|w| self.client_pid(w.id) == Some(pid));
        if !owns || !self.may_end(pid) {
            log::info!("end program: pid {pid} has no window left");
            return;
        }
        log::info!("end program: ending pid {pid}");
        self.arm_dying_check();
        self.end_process(pid);
    }

    /// The mapped windows: Task Manager lists a program only while it shows one, and a row for
    /// each window with a task button. A client [`State::may_end`] refuses is listed with pid 0.
    pub fn windows_by_app(&self) -> Vec<reprisebus::tray::AppWindow> {
        let mut out: Vec<reprisebus::tray::AppWindow> = (self.windows.iter())
            .filter(|w| w.mapped && !w.override_redirect)
            .map(|w| {
                let pid = (self.client_pid(w.id))
                    .filter(|&p| self.may_end(p))
                    .and_then(|p| u32::try_from(p).ok());
                reprisebus::tray::AppWindow {
                    id: w.id.raw(),
                    app_id: w.app_id(),
                    pid: pid.unwrap_or(0),
                    title: w.title(),
                    button: self.has_task_button(w),
                    owner: self.task_owner(w).map_or(0, |o| o.raw()),
                }
            })
            .collect();
        out.sort_by_key(|w| w.id);
        out
    }

    /// `w`'s owner as Task Manager reads it. An X11 window names its owner itself
    /// (`WM_TRANSIENT_FOR`), so it counts only when X-Resource gives both one process.
    fn task_owner(&self, w: &crate::window::Window) -> Option<WindowId> {
        let o = self.owner(w.id)?;
        let x11_pid =
            |w: &crate::window::Window| matches!(w.kind, Kind::X11(_)).then_some(w.x11_pid);
        match x11_pid(w) {
            None => Some(o),
            Some(pid) => same_x11_process(pid, self.win(o).and_then(x11_pid)).then_some(o),
        }
    }

    /// Task Manager's End Task: the mapped windows whose client is one of `pids`, each asked to
    /// close as its X button does, the box it answers with taking the keyboard
    /// ([`State::note_close_asked`]), with no End Program: Task Manager offers End Now for the
    /// program, the bus name `caller`. Returns how many there are.
    pub fn end_task_windows(&mut self, pids: &[i32], caller: Option<&str>) -> usize {
        let shown: Vec<WindowId> = (self.windows.iter())
            .filter(|w| w.mapped && !w.override_redirect)
            .filter(|w| self.client_pid(w.id).is_some_and(|p| pids.contains(&p)))
            .map(|w| w.id)
            .collect();
        for &w in &shown {
            self.note_close_asked(w);
            self.ask_close(w, false);
            self.window_hang(w).end_task_by = caller.map(String::from);
        }
        shown.len()
    }

    /// The frame of process `pid`'s last focused shown Task Manager window, for Create New Task's
    /// box opened over it. Another program's window is no Task Manager, whatever it asks.
    pub fn task_manager_frame_of(&self, pid: i32) -> Option<crate::raster::Rect> {
        let shown = |w: &&crate::window::Window| w.mapped && !w.override_redirect && !w.hidden();
        let ours = |w: &&crate::window::Window| {
            self.client_pid(w.id) == Some(pid) && w.app_id() == crate::mapfocus::TASKMGR_APP_ID
        };
        let focused = (self.focus_order.iter().rev()).filter_map(|&w| self.win(w));
        let found = focused.filter(shown).find(ours);
        found
            .or_else(|| self.windows.iter().filter(shown).find(ours))
            .map(crate::window::Window::frame_rect)
    }

    /// Task Manager's Switch To, Minimize, Maximize or End Task on one window: `act` on the mapped
    /// window [`State::windows_by_app`] lists as `id`. Maximize restores, raises and activates it too.
    /// End Task without End Program comes from the bus name `caller`. False when there is none.
    pub fn task_window(
        &mut self,
        id: u64,
        act: reprisebus::tray::WindowAct,
        caller: Option<&str>,
    ) -> bool {
        use reprisebus::tray::WindowAct;
        let shown = (self.windows.iter())
            .find(|w| w.id.raw() == id && w.mapped && !w.override_redirect)
            .map(|w| w.id);
        let Some(w) = shown else {
            return false;
        };
        match act {
            WindowAct::Activate => self.activate_listed(w),
            WindowAct::Minimize => self.set_minimized(w, true),
            WindowAct::Maximize => {
                self.activate_listed(w);
                self.set_maximized(w, true);
            }
            WindowAct::Close => {
                self.note_close_asked(w);
                self.close(w);
            }
            WindowAct::EndTask => {
                self.note_close_asked(w);
                self.ask_close(w, false);
                self.window_hang(w).end_task_by = caller.map(String::from);
            }
        }
        true
    }

    /// The bus name `name` that asked End Task's closes left: each window it closed gets End
    /// Program again, as from its X button, since nothing else offers End Now for it.
    pub fn end_task_caller_left(&mut self, name: &str) {
        for h in self.hang.windows.values_mut() {
            if h.end_task_by.as_deref() == Some(name) {
                h.end_task_by = None;
                h.close_asked = true;
            }
        }
        self.offer_due_ends();
    }

    /// Disconnect the clients of `pid`'s windows, which a thread stuck on a dead mount keeps
    /// open, and end the process from a thread ([`end_now`]): its check reads `/proc`, which the
    /// hung process can hold up. Never the compositor or Xwayland.
    pub fn end_process(&mut self, pid: i32) {
        if !self.may_end(pid) {
            return;
        }
        let claims = self.pid_claims(pid);
        // Before the disconnect, which may end the process and free its pid for another.
        let fd = process_pidfd(pid);
        self.drop_clients_of(pid);
        let fd = match fd {
            Ok(fd) => fd,
            Err(e) => {
                log::warn!("pidfd_open {pid}: {e}; disconnected its windows, no signal");
                return;
            }
        };
        self.spawn_job(move || {
            match end_now(pid, &fd, claims) {
                Ended::Killed => {}
                Ended::Forwards => {
                    log::info!("pid {pid} forwards X11 windows: disconnected them, no signal")
                }
                Ended::Gone => log::info!("pid {pid} ended before End Now signalled it"),
                Ended::Failed(e) => log::warn!("kill {pid}: {e}"),
            }
            Box::new(|_: &mut State| {})
        });
    }

    /// The pid each window of client `pid` claims: its own for a Wayland window, the
    /// `_NET_WM_PID` an X11 window sets.
    fn pid_claims(&self, pid: i32) -> Vec<Option<i32>> {
        (self.windows.iter())
            .filter(|w| self.client_pid(w.id) == Some(pid))
            .map(|w| match &w.kind {
                Kind::Xdg(_) => Some(pid),
                Kind::X11(_) => w.claimed_pid(),
            })
            .collect()
    }

    /// Disconnects the clients behind `pid`'s windows: each xdg window's Wayland client, and each
    /// X11 window's X client while X-Resource still names `pid` as it.
    fn drop_clients_of(&mut self, pid: i32) {
        let mut clients = Vec::new();
        let mut x11 = Vec::new();
        for w in self.windows.iter() {
            if self.client_pid(w.id) != Some(pid) {
                continue;
            }
            match &w.kind {
                Kind::Xdg(t) => {
                    if let Some(c) = t.wl_surface().client()
                        && !clients.contains(&c.id())
                    {
                        clients.push(c.id());
                    }
                }
                Kind::X11(x) => x11.push(x.window_id()),
            }
        }
        for id in clients {
            self.drop_client(id);
        }
        for window in x11 {
            self.xwayland.kill_owner(window, pid as u32);
        }
    }
}

/// What [`end_now`] did.
#[derive(Debug)]
enum Ended {
    Killed,
    /// It forwards X11 windows ([`signalled`]), so it was left running.
    Forwards,
    /// It had exited, so its pid may name another process now.
    Gone,
    Failed(std::io::Error),
}

/// SIGKILL the process `fd` holds, `pid`, unless it forwards X11 windows ([`signals`]) or has
/// exited. The `/proc` read is trusted only while `fd` shows the process alive after it, and the
/// signal goes through `fd`, so a pid freed and reused meanwhile is never signalled. Off the loop.
fn end_now(pid: i32, fd: &OwnedFd, claims: Vec<Option<i32>>) -> Ended {
    let forwards = !signals(pid, claims);
    if exited(fd) {
        return Ended::Gone;
    }
    if forwards {
        return Ended::Forwards;
    }
    match crate::screenrecord::signal(fd, libc::SIGKILL) {
        Ok(()) => Ended::Killed,
        Err(e) if e.raw_os_error() == Some(libc::ESRCH) => Ended::Gone,
        Err(e) => Ended::Failed(e),
    }
}

/// Whether the process a pidfd holds has exited: the pidfd reads ready then.
fn exited(fd: &OwnedFd) -> bool {
    use std::os::fd::AsRawFd;
    let mut p = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd, no wait.
    unsafe { libc::poll(&mut p, 1, 0) == 1 }
}

/// [`signalled`] for `pid`, whose windows claim `claims` ([`State::pid_claims`]), with its
/// innermost pid read from `/proc`: off the loop.
fn signals(pid: i32, claims: Vec<Option<i32>>) -> bool {
    let inner = crate::streamwindow::read_proc(pid).and_then(|p| p.nspid.last().copied());
    signalled(pid, inner, claims)
}

/// Whether End Now signals `pid` (`inner` in its innermost pid namespace) by its windows' claimed
/// pids: a window claiming another process is forwarded (`ssh -X`), and `pid` is the forwarder.
fn signalled(pid: i32, inner: Option<i32>, claims: impl IntoIterator<Item = Option<i32>>) -> bool {
    claims
        .into_iter()
        .flatten()
        .all(|c| c == pid || Some(c) == inner)
}

/// Whether an X11 window of process `w` and its owner, `Some` with the owner's process when it is
/// an X11 window too, are one known process.
fn same_x11_process(w: Option<i32>, owner: Option<Option<i32>>) -> bool {
    w.is_some() && owner == Some(w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::tray::WindowAct;

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    #[test]
    fn the_first_input_pings_and_later_input_waits_two_seconds() {
        let t0 = Instant::now();
        let mut l = Liveness::default();
        assert!(l.due(t0, false, PING_EVERY), "first input pings");
        l.pinged(t0);
        assert!(
            !l.due(at(t0, 100), true, PING_EVERY),
            "no ping while one is out"
        );
        assert!(
            !l.due(at(t0, 1500), false, PING_EVERY),
            "answered, but 1.5 s is too soon"
        );
        assert!(
            l.due(at(t0, 2000), false, PING_EVERY),
            "pings again after 2 s"
        );
    }

    #[test]
    fn an_unanswered_ping_marks_the_window_hung_until_the_next_is_answered() {
        let t0 = Instant::now();
        let mut l = Liveness::default();
        l.pinged(t0);
        assert!(!l.hung(true), "a ping still out is not hung yet");
        l.timed_out();
        assert!(l.hung(false), "hung after the timeout");
        assert!(
            l.due(at(t0, 5000), false, PING_EVERY),
            "input pings a hung window again"
        );
        l.pinged(at(t0, 5000));
        assert!(l.hung(true), "still hung while the new ping is out");
        assert!(!l.hung(false), "the new ping answered clears it");
    }

    #[test]
    fn the_stat_fields_follow_the_last_parenthesis() {
        assert_eq!(stat_fields("42 (a) b) Z 1 42").next(), Some("Z"));
        assert_eq!(stat_fields("42 (foot) S 1 42").next(), Some("S"));
        assert_eq!(stat_fields("garbage").next(), None);
    }

    #[test]
    fn a_child_left_unreaped_has_exited_and_a_running_one_has_not() {
        let mut running = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        assert!(!dying(running.id() as i32), "running sleep");
        running.kill().unwrap();
        running.wait().unwrap();

        let mut exited = std::process::Command::new("true").spawn().unwrap();
        let pid = exited.id() as i32;
        let deadline = Instant::now() + Duration::from_secs(5);
        while !dying(pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(dying(pid), "unreaped true is a zombie");
        exited.wait().unwrap();
    }

    #[test]
    fn a_main_thread_stuck_with_sigkill_pending_is_dying() {
        // Fields 4..=30 as 1, then `signal` (31) and four more.
        let stat = |state: char, signal: u64| {
            format!("42 (a) b) {state}{} {signal} 0 0 0 0", " 1".repeat(27))
        };
        let never = || -> bool { panic!("read only for an exited main thread") };
        assert!(
            dying_by(&stat('D', 256), never),
            "stuck on a dead mount, killed"
        );
        assert!(!dying_by(&stat('D', 0), never), "stuck, not killed");
        assert!(
            !dying_by(&stat('S', 0x4002), never),
            "running, other signals pending"
        );
        assert!(dying_by(&stat('Z', 0), || true), "exited, torn down");
        assert!(
            !dying_by(&stat('Z', 0), || false),
            "main thread exited by itself, others run"
        );
        assert!(!dying_by("", never), "gone");
    }

    #[test]
    fn a_program_whose_main_thread_exited_by_itself_is_not_dying_until_killed() {
        extern "C" fn worker(_: *mut libc::c_void) -> *mut libc::c_void {
            // SAFETY: plain libc call in the forked child.
            unsafe { libc::sleep(30) };
            std::ptr::null_mut()
        }
        // SAFETY: the child only makes libc calls and never returns into the test.
        let pid = unsafe { libc::fork() };
        if pid == 0 {
            crate::harness::close_inherited_fds(&[]);
            // SAFETY: as above; the exit syscall ends only the calling thread, as pthread_exit
            // does without its unwinding.
            unsafe {
                let mut t = 0;
                libc::pthread_create(&mut t, std::ptr::null(), worker, std::ptr::null_mut());
                libc::syscall(libc::SYS_exit, 0);
                libc::_exit(0);
            }
        }
        let state = || {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            stat_fields(&stat).next().and_then(|s| s.chars().next())
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while (state() != Some('Z') || threads(pid) < 2) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let exited = (state(), threads(pid));
        let alive = dying(pid);
        // SAFETY: plain syscall on our own child.
        unsafe { libc::kill(pid, libc::SIGKILL) };
        let deadline = Instant::now() + Duration::from_secs(5);
        while !dying(pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let killed = dying(pid);
        // SAFETY: reaps our own child.
        unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
        assert_eq!(exited, (Some('Z'), 2), "main thread exited, worker runs");
        assert!(!alive, "a worker still runs and answers");
        assert!(killed, "killed");
    }

    #[test]
    fn a_signal_pending_on_a_thread_shows_in_its_stat_signal_field() {
        let mut ready = [0; 2];
        // SAFETY: `ready` holds two fds.
        assert_eq!(unsafe { libc::pipe(ready.as_mut_ptr()) }, 0);
        // SAFETY: the child only makes libc calls and never returns into the test.
        let pid = unsafe { libc::fork() };
        if pid == 0 {
            crate::harness::close_inherited_fds(&[ready[1]]);
            // SAFETY: as above; a live sigset on the stack.
            unsafe {
                let mut set = std::mem::zeroed();
                libc::sigemptyset(&mut set);
                libc::sigaddset(&mut set, libc::SIGUSR1);
                libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
                libc::write(ready[1], [1u8].as_ptr().cast(), 1);
                libc::pause();
                libc::_exit(0);
            }
        }
        let mut b = 0u8;
        // SAFETY: reads one byte into a live buffer; then plain syscalls on our own child.
        unsafe {
            libc::read(ready[0], (&raw mut b).cast(), 1);
            libc::syscall(libc::SYS_tgkill, pid, pid, libc::SIGUSR1);
        }
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        // SAFETY: plain syscalls on our own child and pipe.
        unsafe {
            libc::kill(pid, libc::SIGKILL);
            libc::waitpid(pid, std::ptr::null_mut(), 0);
            libc::close(ready[0]);
            libc::close(ready[1]);
        }
        assert_eq!(stat_signal(&stat), Some(1 << (libc::SIGUSR1 - 1)));
        assert!(!dying_by(&stat, || false), "a pending SIGUSR1 is no kill");
    }

    #[test]
    fn sigkill_shows_in_either_pending_mask() {
        let status = |sig: &str, shd: &str| format!("Name:\tx\nSigPnd:\t{sig}\nShdPnd:\t{shd}\n");
        assert!(sigkill_pending(&status(
            "0000000000000100",
            "0000000000000000"
        )));
        assert!(sigkill_pending(&status(
            "0000000000000000",
            "0000000000000100"
        )));
        assert!(!sigkill_pending(&status(
            "0000000000004002",
            "0000000000000000"
        )));
        assert!(!sigkill_pending("Name:\tx\n"));
    }

    fn readable(fd: &OwnedFd, ms: i32) -> bool {
        use std::os::fd::AsRawFd;
        let mut p = libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        unsafe { libc::poll(&mut p, 1, ms) == 1 }
    }

    #[test]
    fn a_process_pidfd_fires_once_the_program_exits() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let fd = process_pidfd(child.id() as i32).unwrap();
        assert!(!readable(&fd, 0), "a running program");
        child.kill().unwrap();
        assert!(readable(&fd, 5000), "an exited program");
        child.wait().unwrap();
    }

    #[test]
    fn a_thread_pidfd_fires_when_its_thread_exits_and_a_lone_exit_is_no_kill() {
        extern "C" fn sleeper(_: *mut libc::c_void) -> *mut libc::c_void {
            // SAFETY: plain libc calls in the forked child.
            unsafe { libc::sleep(30) };
            std::ptr::null_mut()
        }
        extern "C" fn leaver(go: *mut libc::c_void) -> *mut libc::c_void {
            let mut b = 0u8;
            // SAFETY: reads one byte into a live buffer from the fd passed as the argument.
            unsafe { libc::read(go as i32, (&raw mut b).cast(), 1) };
            std::ptr::null_mut()
        }
        let mut go = [0; 2];
        // SAFETY: `go` holds two fds.
        assert_eq!(unsafe { libc::pipe(go.as_mut_ptr()) }, 0);
        let (ready_r, ready_w) = {
            let mut r = [0; 2];
            // SAFETY: `r` holds two fds.
            assert_eq!(unsafe { libc::pipe(r.as_mut_ptr()) }, 0);
            (r[0], r[1])
        };
        // SAFETY: the child only makes libc calls and never returns into the test.
        let pid = unsafe { libc::fork() };
        if pid == 0 {
            crate::harness::close_inherited_fds(&[go[0], ready_w]);
            // SAFETY: as above.
            unsafe {
                let mut t = 0;
                libc::pthread_create(&mut t, std::ptr::null(), sleeper, std::ptr::null_mut());
                libc::pthread_create(&mut t, std::ptr::null(), leaver, go[0] as *mut _);
                libc::write(ready_w, [1u8].as_ptr().cast(), 1);
                libc::pause();
                libc::_exit(0);
            }
        }
        let mut b = 0u8;
        // SAFETY: reads one byte into a live buffer.
        unsafe { libc::read(ready_r, (&raw mut b).cast(), 1) };
        let fds = thread_pidfds(pid, &[], WATCHED_THREADS);
        let reap = || {
            // SAFETY: plain syscalls on our own child and pipes.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
                libc::waitpid(pid, std::ptr::null_mut(), 0);
                for fd in [go[0], go[1], ready_r, ready_w] {
                    libc::close(fd);
                }
            }
        };
        if fds.is_empty() {
            reap();
            eprintln!("no PIDFD_THREAD on this kernel");
            return;
        }
        assert_eq!(
            fds.len(),
            2,
            "both threads besides the main one are watched"
        );
        let rest = thread_pidfds(pid, &[fds[0].0], WATCHED_THREADS);
        assert_eq!(
            rest.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
            [fds[1].0],
            "a re-scan takes only the threads not yet watched"
        );
        assert!(
            fds.iter().all(|(_, fd)| !readable(fd, 50)),
            "quiet while all run"
        );
        // SAFETY: writes one byte from a live buffer.
        unsafe { libc::write(go[1], [1u8].as_ptr().cast(), 1) };
        let fired = fds.iter().filter(|(_, fd)| readable(fd, 2000)).count();
        let ended = fds.iter().filter(|(_, fd)| readable(fd, 0)).count();
        assert_eq!(
            (fired, ended),
            (1, 1),
            "only the thread that returned fires"
        );
        assert!(!killed(pid), "a thread ending by itself is no kill");
        reap();
    }

    #[test]
    fn the_dying_check_reads_only_programs_not_yet_dropped_and_stops_without_one() {
        let threads = |dropped: &[(i32, bool)]| -> HashMap<i32, Threads> {
            dropped
                .iter()
                .map(|&(p, dropped)| {
                    (
                        p,
                        Threads {
                            dropped,
                            ..Threads::default()
                        },
                    )
                })
                .collect()
        };
        let mut scan = dying_scan(&threads(&[(10, false), (20, true), (30, false)]));
        scan.sort_unstable();
        assert_eq!(scan, [10, 30], "a dropped program is not read again");
        assert!(
            dying_scan(&threads(&[(20, true)])).is_empty(),
            "only dropped programs left: the timer stops"
        );
        assert!(
            dying_scan(&HashMap::new()).is_empty(),
            "no program with a window: no timer"
        );
    }

    #[test]
    fn the_dying_check_runs_only_once_a_ping_timed_out() {
        const PID: i32 = i32::MAX - 811;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect_as(PID);
        let t = h.map_toplevel(&mut c, "app", 200, 100);
        assert!(
            h.state.hang.threads.contains_key(&PID),
            "the map watches the program"
        );
        assert!(
            h.state.hang.dying_check.is_none(),
            "a mapped window polls nothing"
        );
        let target = h.state.ping_target(t.id).expect("ping target");
        h.state.ping_timed_out(target);
        assert!(
            h.state.hang.dying_check.is_some(),
            "a timed-out ping arms the check"
        );
    }

    #[test]
    fn a_watched_window_that_stops_answering_is_reported_until_it_answers() {
        const PID: i32 = i32::MAX - 812;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let (_tx, _wake, heard) = crate::tray::headless(&mut h.state);
        let reported = || {
            std::iter::from_fn(|| heard.try_recv().ok())
                .filter_map(|c| match c {
                    crate::tray::TrayCommand::NotResponding(l) => Some(l),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let mut c = h.connect_as(PID);
        let t = h.map_toplevel(&mut c, "app", 200, 100);
        let target = h.state.ping_target(t.id).expect("ping target");
        h.dispatch();
        assert!(
            !h.state.hang.pings.contains_key(&target),
            "nothing pings a window no input reached"
        );
        h.state.watch_responding(true);
        h.dispatch();
        assert!(
            h.state.hang.pings.contains_key(&target),
            "the watch pings it at once"
        );
        h.state.ping_timed_out(target);
        let hung = vec![("app".to_string(), PID as u32)];
        assert_eq!(h.state.not_responding(), hung);
        assert_eq!(reported(), [hung], "the change goes to the bus once");
        h.state.ping_round();
        assert_eq!(
            reported(),
            Vec::<Vec<_>>::new(),
            "and not again while it stands"
        );
        h.roundtrip(&mut c);
        assert!(h.state.not_responding().is_empty(), "the answer clears it");
        assert_eq!(reported(), [vec![]]);
        h.state.watch_responding(false);
        assert!(
            h.state.hang.watch.is_none(),
            "the last watcher gone stops the round"
        );
    }

    #[test]
    fn a_window_that_stops_answering_reads_not_responding_under_a_veil_until_it_answers() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        h.state.config.effects.window_animation = false;
        let mut c = h.connect();
        let t = h.map_titled(&mut c, "app", "Notes", (200, 100));
        h.state.focus_window(t.id);
        assert!(
            h.state.hang.focused.is_some(),
            "the focus starts the slow ping"
        );
        let target = h.state.ping_target(t.id).expect("ping target");
        h.state.input_reached(t.id);
        assert!(h.state.hang.pings.contains_key(&target), "input pings it");
        assert!(!h.state.is_hung(t.id), "not hung while the ping is out");
        h.state.ping_timed_out(target);
        let win = h.state.win(t.id).unwrap();
        let marked = "Notes (Not Responding)";
        assert_eq!(win.shown_title(), marked, "the caption");
        assert_eq!(
            crate::taskbar::task_title(&[], win),
            marked,
            "the task button"
        );
        let entry = crate::switcherview::Entry::Window(t.id);
        assert_eq!(h.state.entry_title(entry), marked, "the switcher");
        assert_eq!(win.title(), "Notes", "the client's own title is untouched");
        let veil = reprisekit::look::hung_veil(&h.state.config.theme).premultiplied();
        assert!(h.state.scene.enabled(win.dim));
        assert_eq!(h.state.scene.rect_color(win.dim), Some(veil), "the veil");
        h.roundtrip(&mut c);
        let win = h.state.win(t.id).unwrap();
        assert_eq!(win.shown_title(), "Notes", "the answer clears it");
        assert!(!h.state.scene.enabled(win.dim), "and lifts the veil");
    }

    fn hung_notes() -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        WindowId,
    ) {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect();
        let t = h.map_titled(&mut c, "app", "Notes", (200, 100));
        h.roundtrip(&mut c);
        (h, c, t.id)
    }

    fn marked(h: &crate::harness::Harness, w: WindowId) -> bool {
        h.state.win(w).is_some_and(|x| x.not_responding)
    }

    #[test]
    fn the_focused_window_is_pinged_without_input_until_nobody_sees_it() {
        let (mut h, _c, w) = hung_notes();
        h.state.focus_window(w);
        let out = FOCUSED_EVERY + PING_TIMEOUT + Duration::from_millis(200);
        h.run_for(out.as_millis() as u64);
        assert!(
            marked(&h, w),
            "a focused window that stops answering is marked"
        );
        let (mut h, _c, w) = hung_notes();
        h.state.focus_window(w);
        h.state.lock.seat_away = true;
        h.run_for(out.as_millis() as u64);
        assert!(!marked(&h, w), "no ping while the session is away");
        assert!(h.state.hang.focused.is_none(), "the timer stops");
        h.state.lock.seat_away = false;
        h.state.ping_focused();
        assert!(h.state.hang.focused.is_some(), "and starts again on return");
    }

    #[test]
    fn a_ping_that_runs_out_while_nobody_sees_the_window_marks_nothing() {
        let (mut h, _c, w) = hung_notes();
        let target = h.state.ping_target(w).expect("ping target");
        h.state.input_reached(w);
        h.state.lock.seat_away = true;
        h.state.ping_timed_out(target);
        h.state.lock.seat_away = false;
        assert!(!marked(&h, w));
        assert!(!h.state.is_hung(w));
    }

    #[test]
    fn a_commit_leaves_the_mark_until_the_client_answers() {
        let (mut h, mut c, w) = hung_notes();
        let target = h.state.ping_target(w).expect("ping target");
        h.state.input_reached(w);
        h.state.ping_timed_out(target);
        assert!(marked(&h, w));
        h.state.handle_commit(w);
        assert!(
            marked(&h, w),
            "a frame drawn by another thread is no answer"
        );
        h.roundtrip(&mut c);
        assert!(!marked(&h, w), "the answer clears it");
    }

    #[test]
    fn an_answered_close_opens_no_end_program_in_a_later_hang() {
        let (mut h, mut c, w) = hung_notes();
        let target = h.state.ping_target(w).expect("ping target");
        h.state.ping_on_close(w, true);
        h.roundtrip(&mut c);
        assert!(
            !h.state.window_hang(w).close_asked,
            "the answer forgets the close"
        );
        h.state.input_reached(w);
        h.state.ping_timed_out(target);
        assert!(marked(&h, w));
        assert!(h.state.dialogs.views.is_empty(), "no End Program");
    }

    #[test]
    fn a_ping_round_waits_five_seconds_per_window() {
        let t0 = Instant::now();
        let mut l = Liveness::default();
        assert!(l.due(t0, false, WATCH_EVERY), "never pinged");
        l.pinged(t0);
        assert!(!l.due(at(t0, 1000), true, WATCH_EVERY), "one is out");
        l.answered();
        assert!(!l.due(at(t0, 4999), false, WATCH_EVERY));
        assert!(l.due(at(t0, 5000), false, WATCH_EVERY));
    }

    #[test]
    fn a_window_that_never_pinged_is_not_hung() {
        let mut l = Liveness::default();
        assert!(!l.hung(false), "not hung without a ping");
        assert!(!l.hung(true), "another window's ping out is not a timeout");
    }

    /// End Program never kills init, the compositor or the Xwayland server; any other live pid is
    /// fair game.
    #[test]
    fn end_program_spares_the_session() {
        assert!(may_end(4321, 100, 200));
        assert!(!may_end(0, 100, 200));
        assert!(!may_end(1, 100, 200));
        assert!(!may_end(100, 100, 200), "never the compositor");
        assert!(!may_end(200, 100, 200), "never the Xwayland server");
        assert!(may_end(200, 100, 0), "no Xwayland spares no pid");
    }

    #[test]
    fn end_now_signals_an_x_client_only_when_its_windows_claim_it() {
        assert!(signalled(4321, None, [Some(4321)]), "its own pid");
        assert!(signalled(4321, None, [None]), "no claim");
        assert!(
            signalled(4321, Some(2), [Some(2), Some(4321)]),
            "its pid inside its sandbox"
        );
        assert!(
            !signalled(4321, None, [Some(4321), Some(2)]),
            "a forwarded window claims a pid on another host"
        );
    }

    #[test]
    fn end_task_closes_only_the_windows_of_the_programs_processes() {
        const PID: i32 = i32::MAX - 813;
        const OTHER: i32 = i32::MAX - 814;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect_as(PID);
        let mut other = h.connect_as(OTHER);
        h.map_toplevel(&mut c, "app", 200, 100);
        h.map_toplevel(&mut c, "app", 100, 80);
        h.map_toplevel(&mut other, "app", 200, 100);
        let pids: Vec<i32> = (h.state.windows_by_app().iter())
            .map(|w| i32::try_from(w.pid).unwrap())
            .collect();
        assert_eq!(
            pids,
            [PID, PID, OTHER],
            "each window is listed with its pid"
        );
        assert_eq!(h.state.end_task_windows(&[PID, 1], None), 2);
        h.roundtrip(&mut c);
        h.roundtrip(&mut other);
        assert_eq!(c.side.closes, [0, 1], "each window is asked to close");
        assert!(
            other.side.closes.is_empty(),
            "another process with the same app id keeps its window"
        );
    }

    #[test]
    fn task_windows_names_the_window_that_owns_a_box() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect_as(i32::MAX - 816);
        let main = h.map_toplevel(&mut c, "app", 200, 100);
        let save = h.map_dialog(&mut c, "app", Some(main), "", (100, 80));
        let owners: Vec<(u64, u64)> = (h.state.windows_by_app().iter())
            .map(|w| (w.id, w.owner))
            .collect();
        assert_eq!(owners, [(main.id.raw(), 0), (save.id.raw(), main.id.raw())]);
    }

    #[test]
    fn an_x11_window_counts_its_owner_only_when_both_are_one_known_process() {
        assert!(same_x11_process(Some(7), Some(Some(7))));
        assert!(
            !same_x11_process(Some(7), Some(Some(8))),
            "another X11 program's window owns nothing it names"
        );
        assert!(
            !same_x11_process(None, Some(None)),
            "unknown processes are never one"
        );
        assert!(
            !same_x11_process(Some(7), None),
            "a Wayland window owns no X11 window"
        );
    }

    #[test]
    fn end_task_on_one_window_closes_it_by_id_beside_a_twin_of_another_process() {
        const PID: i32 = i32::MAX - 815;
        const OTHER: i32 = i32::MAX - 816;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut first = h.connect_as(PID);
        let mut twin = h.connect_as(OTHER);
        h.map_toplevel(&mut first, "app", 200, 100);
        h.map_toplevel(&mut twin, "app", 200, 100);
        let listed = h.state.windows_by_app();
        let id = (listed.iter())
            .find(|w| w.pid == OTHER as u32)
            .expect("the twin is listed")
            .id;
        assert!(h.state.task_window(id, WindowAct::Close, None));
        h.roundtrip(&mut first);
        h.roundtrip(&mut twin);
        assert_eq!(twin.side.closes, [0], "the window named is asked to close");
        assert!(first.side.closes.is_empty(), "its twin keeps its window");
        assert!(
            !h.state.task_window(u64::MAX, WindowAct::Close, None),
            "no such window"
        );
    }

    #[test]
    fn the_box_a_program_answers_end_task_with_takes_the_keyboard_from_task_manager() {
        const EDITOR: i32 = i32::MAX - 817;
        const TASKMGR: i32 = i32::MAX - 818;
        const OTHER: i32 = i32::MAX - 819;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut editor = h.connect_as(EDITOR);
        let mut taskmgr = h.connect_as(TASKMGR);
        let mut other = h.connect_as(OTHER);
        let main = h.map_toplevel(&mut editor, "notepad", 300, 200);
        let tm = h.map_toplevel(&mut taskmgr, "taskmgr", 300, 200);
        let elsewhere = h.map_toplevel(&mut other, "other", 300, 200);
        let end_task =
            |h: &mut crate::harness::Harness, c: &mut crate::harness::TestClient, by_pid: bool| {
                h.state.focus_window(tm.id);
                match by_pid {
                    true => assert_eq!(h.state.end_task_windows(&[EDITOR], None), 1),
                    false => assert!(h.state.task_window(main.id.raw(), WindowAct::Close, None)),
                }
                h.roundtrip(c);
            };

        end_task(&mut h, &mut editor, false);
        let save = h.map_modal(&mut editor, "notepad", main, (200, 100));
        assert_eq!(h.state.focused, Some(save.id), "the save box comes forward");
        editor.destroy(save);
        h.roundtrip(&mut editor);

        end_task(&mut h, &mut editor, true);
        let save = h.map_modal(&mut editor, "notepad", main, (200, 100));
        assert_eq!(h.state.focused, Some(save.id), "End Task by process too");
        editor.destroy(save);
        h.roundtrip(&mut editor);

        end_task(&mut h, &mut editor, false);
        h.state.focus_window(elsewhere.id);
        let save = h.map_modal(&mut editor, "notepad", main, (200, 100));
        assert_eq!(
            h.state.focused,
            Some(elsewhere.id),
            "the window the user turned to since keeps the keyboard"
        );
        editor.destroy(save);
        h.roundtrip(&mut editor);

        end_task(&mut h, &mut editor, false);
        h.state.focus_window(elsewhere.id);
        h.roundtrip(&mut other);
        h.key(30, true);
        h.key(30, false);
        h.state.focus_window(tm.id);
        h.roundtrip(&mut taskmgr);
        let save = h.map_modal(&mut editor, "notepad", main, (200, 100));
        assert_eq!(
            h.state.focused,
            Some(tm.id),
            "a key into another program since End Task sends the box behind"
        );
        editor.destroy(save);
        h.roundtrip(&mut editor);

        end_task(&mut h, &mut editor, false);
        for a in &mut h.state.close_answers {
            a.at -= crate::mapfocus::CLOSE_ANSWER;
        }
        h.map_modal(&mut editor, "notepad", main, (200, 100));
        assert_eq!(h.state.focused, Some(tm.id), "a box long after maps behind");
    }

    #[test]
    fn switch_to_minimize_and_maximize_act_on_the_window_named_beside_a_same_titled_one() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect();
        let a = h.map_titled(&mut c, "app", "Documents", (200, 100));
        let b = h.map_titled(&mut c, "app", "Documents", (200, 100));
        let (ida, idb) = (a.id.raw(), b.id.raw());
        let state = |h: &crate::harness::Harness, w: WindowId| {
            let x = h.state.win(w).expect("mapped");
            (x.minimized, x.maximized)
        };
        assert!(h.state.task_window(idb, WindowAct::Minimize, None));
        assert_eq!(state(&h, b.id), (true, false), "b is minimized");
        assert_eq!(state(&h, a.id), (false, false), "a stays");
        assert!(h.state.task_window(ida, WindowAct::Maximize, None));
        assert_eq!(state(&h, a.id), (false, true), "a is maximized");
        assert_eq!(state(&h, b.id), (true, false), "b stays minimized");
        assert!(h.state.task_window(idb, WindowAct::Activate, None));
        assert_eq!(state(&h, b.id), (false, false), "b is restored");
        assert_eq!(h.state.focused, Some(b.id), "b has the focus");
        assert!(h.state.task_window(ida, WindowAct::Activate, None));
        assert_eq!(h.state.focused, Some(a.id), "a has the focus");
        assert!(h.state.task_window(idb, WindowAct::Minimize, None));
        assert!(h.state.task_window(idb, WindowAct::Maximize, None));
        assert_eq!(
            state(&h, b.id),
            (false, true),
            "a minimized b comes back maximized"
        );
    }

    #[test]
    fn maximize_on_a_window_under_another_raises_and_activates_it() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect();
        let under = h.map_titled(&mut c, "app", "Under", (200, 100));
        let over = h.map_titled(&mut c, "app", "Over", (200, 100));
        let frame =
            |h: &crate::harness::Harness, w: WindowId| h.state.win(w).expect("mapped").frame_rect();
        let shared = frame(&h, under.id).intersect(&frame(&h, over.id));
        let (x, y) = (shared.x + shared.width / 2, shared.y + shared.height / 2);
        let window_at = |h: &crate::harness::Harness| match h
            .state
            .scene_hit((f64::from(x), f64::from(y)).into())
        {
            crate::input::Hit::Surface { surface, .. } => h.state.window_for_surface(&surface),
            _ => None,
        };
        assert_eq!(
            h.state.focused,
            Some(over.id),
            "the later window starts active"
        );
        assert_eq!(window_at(&h), Some(over.id), "and on top");
        assert!(
            h.state
                .task_window(under.id.raw(), WindowAct::Maximize, None)
        );
        assert!(h.state.win(under.id).expect("mapped").maximized);
        assert_eq!(
            h.state.focused,
            Some(under.id),
            "the maximized window is active"
        );
        assert_eq!(window_at(&h), Some(under.id), "and on top");
    }

    #[test]
    fn the_task_window_list_gives_no_pid_for_a_client_that_is_reprise_itself() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut own = h.connect_as(std::process::id() as i32);
        let mut init = h.connect_as(1);
        h.map_toplevel(&mut own, "app", 200, 100);
        h.map_toplevel(&mut init, "app", 200, 100);
        let pids: Vec<u32> = h.state.windows_by_app().iter().map(|w| w.pid).collect();
        assert_eq!(
            pids,
            [0, 0],
            "End Now never reaches the compositor or pid 1"
        );
    }

    #[test]
    fn the_task_window_list_names_each_window_by_id_and_title_in_the_order_they_opened() {
        const PID: i32 = i32::MAX - 815;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect_as(PID);
        let a = h.map_titled(&mut c, "app", "a.txt - Notepad", (200, 100));
        let b = h.map_titled(&mut c, "app", "b.txt - Notepad", (200, 100));
        let save = h.map_dialog(&mut c, "app", Some(a), "save", (100, 80));
        h.state.focus_window(a.id);
        let listed: Vec<(u64, String, bool)> = (h.state.windows_by_app().into_iter())
            .map(|w| (w.id, w.title, w.button))
            .collect();
        assert_eq!(
            listed,
            [
                (a.id.raw(), "a.txt - Notepad".into(), true),
                (b.id.raw(), "b.txt - Notepad".into(), true),
                (save.id.raw(), String::new(), false),
            ],
            "focus leaves the order alone; an owned dialog has no task button"
        );
    }

    #[test]
    fn end_program_closes_once_its_program_has_no_window() {
        let dialogs = [Some(10), None, Some(20), Some(10)];
        let orphaned = |live: &[i32]| end_programs(&dialogs, |p| !live.contains(&p));
        assert_eq!(orphaned(&[20, 30]), vec![(0, 10), (3, 10)]);
        assert_eq!(orphaned(&[10, 20]), vec![]);
        assert_eq!(orphaned(&[]), vec![(0, 10), (2, 20), (3, 10)]);
    }

    #[test]
    fn end_program_a_welcome_panel_cleared_is_back_once_it_closes() {
        const PID: i32 = i32::MAX - 813;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect_as(PID);
        let t = h.map_toplevel(&mut c, "app", 200, 100);
        let target = h.state.ping_target(t.id).expect("ping target");
        h.state.ping_on_close(t.id, true);
        h.state.ping_timed_out(target);
        let up = |h: &crate::harness::Harness| {
            (h.state.dialogs.views.iter()).any(|v| v.dialog.end_program_pid() == Some(PID))
        };
        assert!(up(&h), "End Program for the hung window");
        let power = h.state.config.power.clone();
        h.state.open_dialog(Dialog::turn_off(&power, false));
        assert!(!up(&h), "the panel cleared it");
        h.state.close_dialog_at(0);
        assert!(up(&h), "back once the panel closes");
    }

    /// A `cat` past its exec, with its pid and name: right after `spawn`, `/proc/<pid>/exe` can
    /// still name this test binary.
    fn running_child() -> (std::process::Child, i32, String) {
        use std::io::{BufRead, Write};
        let mut child = std::process::Command::new("cat")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.as_mut().unwrap().write_all(b"up\n").unwrap();
        let mut line = String::new();
        let mut out = std::io::BufReader::new(child.stdout.as_mut().unwrap());
        out.read_line(&mut line).unwrap();
        assert_eq!(line, "up\n", "cat echoes once it runs");
        let pid = child.id() as i32;
        let program = program_name(pid).expect("the child has a name");
        assert_eq!(program, "cat", "the child's own name");
        (child, pid, program)
    }

    #[test]
    fn end_program_over_a_window_without_an_app_id_takes_its_title_then_its_process_name() {
        let (mut child, pid, program) = running_child();
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.output("o", 800, 600);
        let mut c = h.connect_as(pid);
        let t = h.map_titled(&mut c, "", "Untitled", (200, 100));
        let target = h.state.ping_target(t.id).expect("ping target");
        h.state.ping_on_close(t.id, true);
        h.state.ping_timed_out(target);
        let title = |h: &crate::harness::Harness| {
            (h.state.dialogs.views.iter())
                .find(|v| v.dialog.end_program_pid() == Some(pid))
                .map(|v| v.dialog.title.clone())
        };
        assert_eq!(
            title(&h),
            Some(Dialog::end_program("Untitled", pid).title),
            "the box opens at once, named by the window's title"
        );
        let named = Dialog::end_program(&program, pid).title;
        h.until("the box names the process", |s| {
            (s.dialogs.views.iter()).any(|v| v.dialog.title == named)
        });
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn end_program_held_under_a_welcome_panel_takes_its_process_name_and_keeps_it() {
        let (mut child, pid, program) = running_child();
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.output("o", 800, 600);
        let mut c = h.connect_as(pid);
        let t = h.map_titled(&mut c, "", "Untitled", (200, 100));
        let power = h.state.config.power.clone();
        h.state.open_dialog(Dialog::turn_off(&power, false));
        let target = h.state.ping_target(t.id).expect("ping target");
        h.state.ping_on_close(t.id, true);
        h.state.ping_timed_out(target);
        let named = Dialog::end_program(&program, pid).title;
        h.until("the held box names the process", |s| {
            (s.dialogs.held.iter()).any(|d| d.title == named)
        });
        h.state.close_dialog_at(0);
        let shown =
            (h.state.dialogs.views.iter()).find(|v| v.dialog.end_program_pid() == Some(pid));
        assert_eq!(
            shown.map(|v| &v.dialog.title),
            Some(&named),
            "it opens named"
        );
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn end_now_kills_through_its_pidfd_and_never_signals_a_process_that_exited() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        let fd = process_pidfd(pid).unwrap();
        assert!(matches!(end_now(pid, &fd, vec![Some(pid)]), Ended::Killed));
        assert!(child.wait().is_ok(), "it ends");
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        let fd = process_pidfd(pid).unwrap();
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            matches!(end_now(pid, &fd, vec![Some(pid)]), Ended::Gone),
            "its pid is free for another process, which is left alone"
        );
    }

    #[test]
    fn end_tasks_close_of_a_hung_window_opens_no_end_program_and_a_plain_close_still_does() {
        const BY_ID: i32 = i32::MAX - 820;
        const BY_PID: i32 = i32::MAX - 821;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut a = h.connect_as(BY_ID);
        let mut b = h.connect_as(BY_PID);
        let ta = h.map_toplevel(&mut a, "app", 200, 100);
        let tb = h.map_toplevel(&mut b, "app", 200, 100);
        let up = |h: &crate::harness::Harness, pid: i32| {
            (h.state.dialogs.views.iter()).any(|v| v.dialog.end_program_pid() == Some(pid))
        };
        assert!(h.state.task_window(ta.id.raw(), WindowAct::EndTask, None));
        assert_eq!(h.state.end_task_windows(&[BY_PID], None), 1);
        for w in [ta.id, tb.id] {
            let target = h.state.ping_target(w).expect("ping target");
            h.state.ping_timed_out(target);
        }
        assert!(
            !up(&h, BY_ID) && !up(&h, BY_PID),
            "Task Manager offers End Now itself"
        );
        assert_eq!(
            h.state.not_responding().len(),
            2,
            "both are reported not responding"
        );
        assert!(h.state.task_window(ta.id.raw(), WindowAct::Close, None));
        assert!(
            up(&h, BY_ID),
            "a plain close of a hung window opens End Program"
        );
    }

    #[test]
    fn a_hung_window_gets_end_program_once_the_end_task_that_closed_it_leaves_the_bus() {
        const LEFT: i32 = i32::MAX - 822;
        const STAYS: i32 = i32::MAX - 823;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut a = h.connect_as(LEFT);
        let mut b = h.connect_as(STAYS);
        let ta = h.map_toplevel(&mut a, "app", 200, 100);
        let tb = h.map_toplevel(&mut b, "app", 200, 100);
        let up = |h: &crate::harness::Harness, pid: i32| {
            (h.state.dialogs.views.iter()).any(|v| v.dialog.end_program_pid() == Some(pid))
        };
        assert!(
            h.state
                .task_window(ta.id.raw(), WindowAct::EndTask, Some(":1.7"))
        );
        assert_eq!(h.state.end_task_windows(&[STAYS], Some(":1.8")), 1);
        for w in [ta.id, tb.id] {
            let target = h.state.ping_target(w).expect("ping target");
            h.state.ping_timed_out(target);
        }
        assert!(!up(&h, LEFT) && !up(&h, STAYS));
        h.state.end_task_caller_left(":1.7");
        assert!(up(&h, LEFT), "its End Task is gone, so End Program opens");
        assert!(!up(&h, STAYS), "the other End Task still offers End Now");
    }

    #[test]
    fn a_hung_window_answering_again_reports_its_recovery_once() {
        let mut l = Liveness::default();
        assert!(!l.answered(), "a window never hung did not recover");
        l.pinged(Instant::now());
        l.timed_out();
        assert!(
            l.answered(),
            "the first answer after a timeout is a recovery"
        );
        assert!(!l.answered(), "a second answer is not");
        assert!(!l.hung(false), "not hung after recovering");
    }

    /// The caption names the executable, without the kernel's " (deleted)" mark on a binary
    /// replaced since it started.
    #[test]
    fn exe_name_is_the_file_name() {
        assert_eq!(
            exe_name("/app/Signal/signal-desktop").as_deref(),
            Some("signal-desktop")
        );
        assert_eq!(exe_name("/usr/bin/foot (deleted)").as_deref(), Some("foot"));
        assert_eq!(exe_name("/"), None);
    }

    #[test]
    fn end_program_names_the_desktop_entry_else_the_app_id() {
        let index = [reprisefs::apps::AppEntry {
            plain_name: None,
            name: "Notepad".into(),
            exec_line: "reprise-notepad".into(),
            terminal: false,
            id: "reprise-notepad.desktop".parse().unwrap(),
            icon: None,
            startup_wm_class: Some("reprise.notepad".into()),
            categories: Vec::new(),
            mime_types: Vec::new(),
            shown: true,
            path: None,
            actions: Vec::new(),
            dbus_activatable: false,
        }];
        assert_eq!(
            app_name(&index, "reprise.notepad").as_deref(),
            Some("Notepad")
        );
        assert_eq!(app_name(&index, "foot").as_deref(), Some("foot"));
        assert_eq!(app_name(&index, ""), None);
    }
}
