//! Whether a window's client still answers pings.
//!
//! One ping is out per xdg client (`ShellClient::send_ping`) or X11 window (`_NET_WM_PING`) at a
//! time, timed by `PING_TIMEOUT`. A ping no longer out that never timed out was answered.

use std::collections::HashMap;
use std::os::fd::{FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use smithay::reexports::calloop::{
    Interest, Mode, PostAction, RegistrationToken, generic::Generic, timer::TimeoutAction,
};
use smithay::reexports::wayland_server::Resource;
use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::shell::PingError;
use smithay::wayland::shell::xdg::ShellClient;
use smithay::xwayland::xwm::PingError as X11PingError;

use crate::compositor::State;
use crate::dialog::Dialog;
use crate::window::{Kind, WindowId};

/// Per window, for pings that input sends.
pub const PING_EVERY: Duration = Duration::from_secs(2);

/// Per window, while something asks for the window list ([`State::windows_by_app`]).
pub const WATCH_EVERY: Duration = Duration::from_secs(5);

/// A client that takes longer counts as hung: its window shows "(Not Responding)" under a veil, and
/// a close asked of it opens End Program.
pub const PING_TIMEOUT: Duration = Duration::from_secs(5);

/// So a hang of the focused window shows without input.
pub const FOCUSED_EVERY: Duration = Duration::from_secs(5);

/// This long after the last input the focused window's pings stop: a hang then shows once someone
/// is back.
const FOCUSED_FOR: Duration = Duration::from_secs(30);

/// For the last requests of a socket an exited program shares with a child to be read.
const KILL_SETTLE: Duration = Duration::from_millis(250);

#[derive(Debug, Default)]
pub struct Liveness {
    waiting: bool,
    last_ping: Option<Instant>,
    hung: bool,
}

impl Liveness {
    /// None is out, and the last went `every` ago or more.
    pub fn due(&mut self, now: Instant, outstanding: bool, every: Duration) -> bool {
        self.settle(outstanding);
        !outstanding && self.last_ping.is_none_or(|t| now.saturating_duration_since(t) >= every)
    }

    pub fn pinged(&mut self, now: Instant) {
        self.waiting = true;
        self.last_ping = Some(now);
    }

    pub fn timed_out(&mut self) {
        self.waiting = false;
        self.hung = true;
    }

    /// A ping timed out while nobody could see the window: no hang.
    pub fn excused(&mut self) {
        self.waiting = false;
    }

    pub fn is_hung(&self) -> bool {
        self.hung
    }

    /// Whether it was hung until now. A commit is no answer: a client drawing from another thread
    /// may still not read its requests.
    pub fn answered(&mut self) -> bool {
        self.waiting = false;
        std::mem::take(&mut self.hung)
    }

    /// For a close: whether the client is known not to answer, so End Program opens at once.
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

/// The process a window's client connected as. `ino` is the inode of its pidfd, one per process on
/// pidfs (Linux 6.9+), so a process that took `pid` since is another `Proc`; 0 without a pidfd.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Proc {
    pub pid: i32,
    ino: u64,
}

impl Proc {
    #[cfg(test)]
    pub fn bare(pid: i32) -> Proc {
        Proc { pid, ino: 0 }
    }
}

pub(crate) fn pidfd_ino(fd: &OwnedFd) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let file = fd.try_clone().map(std::fs::File::from);
    file.and_then(|f| f.metadata()).map_or(0, |m| m.ino())
}

/// `dialogs`: each one's `end_program_proc`.
fn end_programs(dialogs: &[Option<Proc>], ends: impl Fn(Proc) -> bool) -> Vec<(usize, Proc)> {
    dialogs.iter().enumerate().filter_map(|(i, p)| p.filter(|&p| ends(p)).map(|p| (i, p))).collect()
}

/// Whether `pid` never answers again: its main thread has SIGKILL pending (blocked on a dead mount
/// it keeps it), or has exited while the program is torn down or has no other thread. After a
/// `pthread_exit` of the main thread alone the program still answers.
fn dying(pid: i32) -> bool {
    dying_by(&std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default(), || {
        killed(pid) || threads(pid) <= 1
    })
}

/// From a `/proc/<pid>/stat` line; `torn_down` is read only for an exited main thread. The `signal`
/// field is the thread's own pending mask, where a fatal signal or `exit_group` puts SIGKILL.
fn dying_by(stat: &str, torn_down: impl FnOnce() -> bool) -> bool {
    let state = stat_fields(stat).next().and_then(|s| s.chars().next());
    stat_signal(stat).is_some_and(|m| m & sigkill_bit() != 0)
        || (matches!(state, Some('Z' | 'X')) && torn_down())
}

fn threads(pid: i32) -> usize {
    std::fs::read_dir(format!("/proc/{pid}/task")).map_or(0, |d| d.count())
}

/// Field 31 of a `/proc/<pid>/stat` line; `state` is field 3.
fn stat_signal(stat: &str) -> Option<u64> {
    stat_fields(stat).nth(28)?.parse().ok()
}

/// From `state` on; the command name before it may hold `)`.
fn stat_fields(stat: &str) -> impl Iterator<Item = &str> {
    stat.rsplit_once(')').map_or("", |(_, rest)| rest).split_ascii_whitespace()
}

fn sigkill_bit() -> u64 {
    1 << (libc::SIGKILL - 1)
}

/// A thread of it has SIGKILL pending, as a fatal signal and `exit_group` leave on every thread
/// they end; one stuck on a dead mount keeps it.
fn killed(pid: i32) -> bool {
    std::fs::read_dir(format!("/proc/{pid}/task")).into_iter().flatten().flatten().any(|t| {
        std::fs::read_to_string(t.path().join("status")).is_ok_and(|s| sigkill_pending(&s))
    })
}

/// In a `/proc/<pid>/task/<tid>/status`.
fn sigkill_pending(status: &str) -> bool {
    let bit = sigkill_bit();
    status
        .lines()
        .filter_map(|l| l.strip_prefix("SigPnd:").or_else(|| l.strip_prefix("ShdPnd:")))
        .filter_map(|v| u64::from_str_radix(v.trim(), 16).ok())
        .any(|mask| mask & bit != 0)
}

/// Turns readable once every thread of the process has exited.
pub(crate) fn process_pidfd(pid: i32) -> std::io::Result<OwnedFd> {
    // SAFETY: pidfd_open takes a pid and flags, no pointers.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: pidfd_open just returned `fd`; nothing else owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

/// Its desktop entry's, else the id.
fn app_name(index: &[reprisefs::apps::AppEntry], app_id: &str) -> Option<String> {
    let app = reprisefs::apps::AppId::new(app_id)?;
    let entry = reprisefs::apps::entry_for_app_id(index, &app, |_| true);
    Some(entry.map_or_else(|| app_id.to_string(), |e| e.name.clone()))
}

#[derive(Default)]
pub struct Hang {
    windows: HashMap<WindowId, WindowHang>,
    pings: HashMap<Target, RegistrationToken>,
    /// The exit watch of each program with a window; None without a pidfd and once it exited.
    exits: HashMap<Proc, Option<RegistrationToken>>,
    next_key: u64,
    /// When the window list was last asked for; Some while the ping round runs.
    listed: Option<Instant>,
    /// The focused window's ping timer.
    focused: Option<RegistrationToken>,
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
    /// The bus name whose End Task closed the window without End Program, which is due again once
    /// that name leaves.
    end_task_by: Option<String>,
    /// End Task closed it and its program has neither mapped a window nor come out of a hang since.
    close_ignored: bool,
}

#[derive(Clone, Copy)]
struct ClientKey(u64);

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
        self.ping_target(w).is_some_and(|t| self.hang.pings.contains_key(&t))
    }

    fn window_hang(&mut self, w: WindowId) -> &mut WindowHang {
        let windows = &self.windows;
        self.hang.windows.retain(|id, _| windows.iter().any(|x| x.id == *id));
        self.hang.windows.entry(w).or_default()
    }

    /// `w` was asked to close. With `end_program` a client that does not answer in time gets End
    /// Program; a ping still out stands in for this one, so its timeout comes sooner. A [`dying`]
    /// program's client is dropped instead.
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

    /// So a client that stops answering is known before the window is asked to close.
    pub fn input_reached(&mut self, w: WindowId) {
        self.ping_when_due(w, PING_EVERY);
        self.ping_focused();
    }

    /// The session is off the seat, `w`'s side is locked, or its output is powered off.
    pub fn unseen(&self, w: WindowId) -> bool {
        !crate::backend::session_active(self)
            || self.window_locked(w)
            || (self.window_output(w))
                .is_some_and(|o| crate::backend::output_power(self, o) == Some(false))
    }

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

    /// Every [`FOCUSED_EVERY`] until no window has the focus, nobody can see it ([`State::unseen`])
    /// or no input came for [`FOCUSED_FOR`].
    pub fn ping_focused(&mut self) {
        if self.hang.focused.is_some() || self.focused.is_none() {
            return;
        }
        self.hang.focused = Some(crate::timers::every(&self.handle, FOCUSED_EVERY, |state| {
            let watched = !state.idle.quiet_for(FOCUSED_FOR);
            let Some(w) = state.focused.filter(|&w| watched && !state.unseen(w)) else {
                state.hang.focused = None;
                return TimeoutAction::Drop;
            };
            state.ping_when_due(w, FOCUSED_EVERY);
            TimeoutAction::ToDuration(FOCUSED_EVERY)
        }));
    }

    pub fn is_hung(&self, w: WindowId) -> bool {
        (self.hang.windows.get(&w)).is_some_and(|h| h.liveness.is_hung())
    }

    fn show_hung(&mut self, w: WindowId) {
        let hung = self.is_hung(w);
        let Some(win) = self.win_mut(w) else {
            return;
        };
        if std::mem::replace(&mut win.not_responding, hung) == hung {
            return;
        }
        let title = crate::retitle::Changes { title: true, ..Default::default() };
        self.retitled(w, title);
        crate::dim::frame(self);
        let listed = crate::switcherview::Entry::Window(w);
        if (self.switcher.panel.as_ref()).is_some_and(|sw| sw.entries.contains(&listed)) {
            self.redraw_switcher();
        }
    }

    fn ping_round(&mut self) {
        let now = Instant::now();
        let ids: Vec<WindowId> = (self.windows.iter()).filter(|w| w.mapped).map(|w| w.id).collect();
        for w in ids {
            let outstanding = self.ping_outstanding(w);
            if (self.window_hang(w).liveness).due(now, outstanding, WATCH_EVERY) {
                self.ping(w);
            }
            self.show_hung(w);
        }
    }

    /// Closes End Program for each of `ws` that was hung, and forgets a close asked of it, so End
    /// Program needs one asked during a later hang.
    fn recovered(&mut self, ws: &[WindowId]) {
        let mut procs = Vec::new();
        for &w in ws {
            let was_hung = (self.hang.windows.get_mut(&w)).is_some_and(|h| {
                h.close_asked = false;
                let was_hung = h.liveness.answered();
                // It reads the close only now, and may ask to save inside its own window.
                h.close_ignored &= !was_hung;
                was_hung
            });
            if was_hung && let Some(p) = self.proc_of(w) {
                procs.push(p);
            }
            self.show_hung(w);
        }
        if !procs.is_empty() {
            self.close_end_programs(|p| procs.contains(&p), "is responding again");
        }
    }

    /// An X11 client without `_NET_WM_PING` gets none, so never End Program. One whose last ping
    /// timed out still has it out (Smithay sends one at a time); the wait starts again on that one.
    fn ping(&mut self, w: WindowId) {
        let Some(target) = self.ping_target(w) else {
            return;
        };
        let Some(win) = self.win(w) else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        let sent = match &win.kind {
            Kind::Xdg(t) => match t.client().send_ping(serial) {
                Ok(()) | Err(PingError::PingAlreadyPending(_)) => true,
                Err(PingError::DeadSurface) => false,
            },
            // 0 is CurrentTime.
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
        let timer = crate::timers::once(&self.handle, PING_TIMEOUT, move |state| {
            state.ping_timed_out(target)
        });
        if let Some(old) = self.hang.pings.insert(target, timer) {
            self.handle.remove(old);
        }
        self.window_hang(w).liveness.pinged(Instant::now());
    }

    pub fn pong(&mut self, client: ShellClient) {
        if let Some(key) = self.client_key(&client) {
            self.answered(Target::Client(key));
        }
    }

    /// To its `_NET_WM_PING`.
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
        ids.into_iter().filter(|&w| self.ping_target(w) == Some(target)).collect()
    }

    /// As a client that never answers makes it.
    #[cfg(test)]
    pub(crate) fn ping_runs_out(&mut self, w: WindowId) {
        let target = self.ping_target(w).expect("ping target");
        self.ping_timed_out(target);
    }

    /// A window nobody can see gets no frame callbacks, so a client waiting on one is excused.
    fn ping_timed_out(&mut self, target: Target) {
        self.hang.pings.remove(&target);
        let ws = self.windows_of(target);
        if ws.iter().all(|&w| self.unseen(w)) {
            for w in ws {
                self.window_hang(w).liveness.excused();
            }
            return;
        }
        if ws.first().is_some_and(|&w| self.drop_exited(w)) {
            return;
        }
        for w in ws {
            self.window_hang(w).liveness.timed_out();
            self.show_hung(w);
            self.offer_end(w);
        }
    }

    /// A thread stuck on a dead mount keeps a [`dying`] program's socket open: disconnects the
    /// client so its windows go.
    fn drop_exited(&mut self, w: WindowId) -> bool {
        let Some(pid) = self.client_pid(w).filter(|&p| self.may_end(p) && dying(p)) else {
            return false;
        };
        self.disconnect(w, pid)
    }

    /// For a program that exited and left its socket open in another process.
    pub fn watch_exit(&mut self, w: WindowId) {
        if !self.client_pid(w).is_some_and(|p| self.may_end(p)) {
            return;
        }
        let Some(proc) = self.proc_of(w).filter(|p| !self.hang.exits.contains_key(p)) else {
            return;
        };
        let exit = self.client_pidfd(w).and_then(|fd| {
            let source = Generic::new(fd, Interest::READ, Mode::Level);
            self.handle
                .insert_source(source, move |_, _, state| {
                    if let Some(exit) = state.hang.exits.get_mut(&proc) {
                        *exit = None;
                        crate::timers::once(&state.handle, KILL_SETTLE, move |state| {
                            state.drop_program(proc);
                        });
                    }
                    Ok(PostAction::Remove)
                })
                .inspect_err(|e| log::warn!("pidfd source: {}", e.error))
                .ok()
        });
        self.hang.exits.insert(proc, exit);
    }

    fn drop_program(&mut self, proc: Proc) {
        let ws: Vec<WindowId> = (self.windows.iter())
            .map(|w| w.id)
            .filter(|&w| self.proc_of(w) == Some(proc))
            .collect();
        let mut seen = Vec::new();
        for w in ws {
            if let Some(target) = self.ping_target(w).filter(|t| !seen.contains(t)) {
                seen.push(target);
                self.disconnect(w, proc.pid);
            }
        }
    }

    /// Program `pid` has exited or is being killed.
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

    /// Never the compositor itself or the Xwayland server under every X11 window.
    pub fn may_end(&self, pid: i32) -> bool {
        may_end(pid, std::process::id() as i32, self.xwayland.pid())
    }

    /// Only a window asked to close gets End Program, once per close.
    fn offer_end(&mut self, w: WindowId) {
        let Some((title, app_id)) =
            self.win(w).filter(|x| x.mapped).map(|x| (x.title(), x.app_id()))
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
        let Some(proc) = self.proc_of(w).filter(|p| self.may_end(p.pid)) else {
            log::info!("window {w:?} ({app_id:?}) is not responding; no pid to end");
            return;
        };
        log::info!("window {w:?} ({app_id:?}, pid {}) is not responding", proc.pid);
        crate::taskpreview::end_program_opened(self, w);
        self.snap_assist_answered(w);
        let name = app_name(&self.app_index, &app_id).unwrap_or(title);
        let d = Dialog::end_program(&name, proc);
        // Seconds after the close somebody may be typing elsewhere, and a letter answers the box.
        let elsewhere =
            self.reprise_types() || self.focused.is_some_and(|f| self.home(f) != self.home(w));
        if elsewhere {
            self.open_dialog_behind(d);
        } else {
            self.open_dialog(d);
        }
    }

    /// For programs with no window left. One that exited keeps its watch while a window it
    /// connected is up.
    pub fn close_ended_programs(&mut self) {
        let live: Vec<Proc> = (self.windows.iter()).filter_map(|w| self.proc_of(w.id)).collect();
        let gone: Vec<Proc> =
            self.hang.exits.keys().copied().filter(|p| !live.contains(p)).collect();
        let stale: Vec<RegistrationToken> =
            gone.iter().filter_map(|p| self.hang.exits.remove(p)?).collect();
        // An exited program's pidfd turns readable with its socket's hang-up, so its event may wait
        // in this dispatch: the source goes once it ends.
        if !stale.is_empty() {
            self.handle.insert_idle(move |state| {
                for t in stale {
                    state.handle.remove(t);
                }
            });
        }
        self.close_end_programs(|p| !live.contains(&p), "has no window left");
    }

    /// A box cleared away unanswered is offered again once no Welcome panel is up, or at the next
    /// timed-out ping.
    pub(crate) fn end_program_due(&mut self, proc: Proc) {
        let ws: Vec<WindowId> = (self.windows.iter())
            .map(|w| w.id)
            .filter(|&w| self.proc_of(w) == Some(proc))
            .collect();
        for w in ws {
            self.window_hang(w).close_asked = true;
        }
    }

    pub(crate) fn hangs(&self, proc: Proc) -> bool {
        (self.hang.windows.iter())
            .any(|(&w, h)| h.liveness.is_hung() && self.proc_of(w) == Some(proc))
    }

    /// None while a closing session end lists them.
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

    fn close_end_programs(&mut self, ends: impl Fn(Proc) -> bool, why: &str) {
        let procs: Vec<Option<Proc>> =
            (self.dialogs.views.iter()).map(|v| v.dialog.end_program_proc()).collect();
        for (i, p) in end_programs(&procs, ends).into_iter().rev() {
            log::info!("end program: pid {} {why}; closing", p.pid);
            self.close_dialog_at(i);
        }
    }

    /// Only while a window is of `proc`.
    pub fn end_program(&mut self, proc: Proc) {
        let owns = (self.windows.iter()).any(|w| self.proc_of(w.id) == Some(proc));
        if !owns || !self.may_end(proc.pid) {
            log::info!("end program: pid {} has no window left", proc.pid);
            return;
        }
        log::info!("end program: ending pid {}", proc.pid);
        crate::session::taken_over(self, |r| r.pid == Some(proc.pid));
        self.end_process(proc);
    }

    /// A client [`State::may_end`] refuses is listed with pid 0. Each ask keeps a round of pings
    /// going for a while, so a client that stops answering is known without input.
    pub fn windows_by_app(&mut self) -> Vec<reprisebus::tray::AppWindow> {
        if self.hang.listed.replace(Instant::now()).is_none() {
            crate::timers::every(&self.handle, Duration::ZERO, |state| {
                if state.hang.listed.is_some_and(|at| at.elapsed() < 3 * WATCH_EVERY) {
                    state.ping_round();
                    return TimeoutAction::ToDuration(WATCH_EVERY);
                }
                state.hang.listed = None;
                TimeoutAction::Drop
            });
        }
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
                    icon: w.icon_name.clone().unwrap_or_default(),
                    hung: self.is_hung(w.id),
                    close_ignored: (self.hang.windows.get(&w.id)).is_some_and(|h| h.close_ignored),
                }
            })
            .collect();
        out.sort_by_key(|w| w.id);
        out
    }

    /// For Task Manager. An X11 window names its owner itself (`WM_TRANSIENT_FOR`), so it counts
    /// only when X-Resource gives both one process.
    fn task_owner(&self, w: &crate::window::Window) -> Option<WindowId> {
        let o = self.owner(w.id)?;
        let x11_pid =
            |w: &crate::window::Window| matches!(w.kind, Kind::X11(_)).then_some(w.x11_pid);
        match x11_pid(w) {
            None => Some(o),
            Some(pid) => same_x11_process(pid, self.win(o).and_then(x11_pid)).then_some(o),
        }
    }

    /// Task Manager's End Task: closes the mapped windows of `pids` as their X buttons do, without
    /// End Program, since it offers End Now itself (as bus name `caller`). Returns how many there
    /// are. In [`State::owners_last`] order: a program drops a close on a window while a box it
    /// raised over it is up.
    pub fn end_task_windows(&mut self, pids: &[i32], caller: Option<&str>) -> usize {
        let mut shown: Vec<WindowId> = (self.windows.iter())
            .filter(|w| w.mapped && !w.override_redirect)
            .filter(|w| self.client_pid(w.id).is_some_and(|p| pids.contains(&p)))
            .map(|w| w.id)
            .collect();
        self.owners_last(&mut shown);
        if !shown.is_empty() {
            self.turns.acted_outside();
        }
        for &w in &shown {
            self.end_task_ask(w, caller);
        }
        shown.len()
    }

    fn end_task_ask(&mut self, w: WindowId, caller: Option<&str>) {
        self.note_close_asked(w);
        crate::sessionend::closed_by_hand(self, w);
        self.ask_close(w, false);
        let h = self.window_hang(w);
        h.end_task_by = caller.map(String::from);
        h.close_ignored = true;
    }

    /// Window `w` maps, which answers End Task on its program's windows and on its owners: a file
    /// chooser is the portal's own window.
    pub(crate) fn end_task_answered_by(&mut self, w: WindowId) {
        let pid = self.client_pid(w);
        let own = |x: &WindowId| pid.is_some() && self.client_pid(*x) == pid;
        let mut answered: Vec<WindowId> = self.windows.iter().map(|x| x.id).filter(own).collect();
        answered.extend(self.owner_chain(w));
        for x in answered {
            self.window_hang(x).close_ignored = false;
        }
    }

    /// In [`State::owners_last`] order.
    fn owned_by_own_process(&self, w: WindowId) -> Vec<WindowId> {
        let Some(pid) = self.client_pid(w) else {
            return Vec::new();
        };
        let mut owned: Vec<WindowId> = (self.windows.iter())
            .filter(|x| x.mapped && !x.override_redirect && x.id != w)
            .filter(|x| self.client_pid(x.id) == Some(pid) && self.is_owner_of(w, x.id))
            .map(|x| x.id)
            .collect();
        self.owners_last(&mut owned);
        owned
    }

    /// Newest first otherwise.
    fn owners_last(&self, ws: &mut [WindowId]) {
        let depth = |w| {
            std::iter::successors(Some(w), |&x| self.parent_window(x))
                .take(self.windows.len() + 1)
                .count()
        };
        ws.reverse();
        ws.sort_by_cached_key(|&w| std::cmp::Reverse(depth(w)));
    }

    /// Its last focused one, for Create New Task's box. Another program's window is no Task
    /// Manager, whatever it asks.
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

    /// Task Manager's `act` on the window [`State::windows_by_app`] lists as `id`; false when there
    /// is none. Maximize restores, raises and activates it too.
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
            WindowAct::Activate => self.activate_by_bus(w),
            WindowAct::Minimize => self.set_minimized(w, true),
            WindowAct::Maximize => {
                self.activate_by_bus(w);
                self.set_maximized(w, true);
            }
            WindowAct::Close => {
                self.turns.acted_outside();
                self.close_from_outside(&[w]);
            }
            // First what `w` owns, as [`State::end_task_windows`] orders them.
            WindowAct::EndTask => {
                self.turns.acted_outside();
                for x in self.owned_by_own_process(w).into_iter().chain([w]) {
                    self.end_task_ask(x, caller);
                }
            }
        }
        true
    }

    fn activate_by_bus(&mut self, w: WindowId) {
        // The menu whose row asked for this may still hold the keyboard.
        crate::popupgrab::dismiss(self);
        match self.focused != Some(w) && self.held_under_prompt(w) {
            true => self.wait_under_prompt(w),
            false => self.activate_listed(w),
        }
    }

    /// Each window it closed gets End Program again, since nothing else offers End Now for it.
    pub fn end_task_caller_left(&mut self, name: &str) {
        for h in self.hang.windows.values_mut() {
            if h.end_task_by.as_deref() == Some(name) {
                h.end_task_by = None;
                h.close_asked = true;
            }
        }
        self.offer_due_ends();
    }

    /// Disconnects the clients, whose sockets a thread stuck on a dead mount keeps open, and kills
    /// the process off the loop through the pidfd held since its client connected. Never the
    /// compositor or Xwayland.
    pub fn end_process(&mut self, proc: Proc) {
        self.end_process_after(proc, Duration::ZERO, |_| {});
    }

    /// Kills only after `grace`: a program that lost its windows may still write what it holds.
    /// `gone` runs once that is over. False when nothing is left to wait for.
    pub(crate) fn end_process_after(
        &mut self,
        proc: Proc,
        grace: Duration,
        gone: impl FnOnce(&mut State) + Send + 'static,
    ) -> bool {
        let pid = proc.pid;
        if !self.may_end(pid) {
            return false;
        }
        let claims = self.pid_claims(proc);
        let fd = (self.windows.iter())
            .filter(|w| self.proc_of(w.id) == Some(proc))
            .find_map(|w| self.client_pidfd(w.id));
        self.drop_clients_of(proc);
        let Some(fd) = fd else {
            log::warn!("pid {pid}: no pidfd; disconnected its windows, no signal");
            return false;
        };
        self.spawn_job(move || {
            let until = Instant::now() + grace;
            while !exited(&fd) && Instant::now() < until {
                std::thread::sleep(GRACE_POLL);
            }
            match end_now(pid, &fd, claims) {
                Ended::Killed => {}
                Ended::Forwards => {
                    log::info!("pid {pid} forwards X11 windows: disconnected them, no signal")
                }
                Ended::Gone => log::info!("pid {pid} ended before End Now signalled it"),
                Ended::Failed(e) => log::warn!("kill {pid}: {e}"),
            }
            Box::new(gone)
        })
    }

    /// Also once it exited while a child holds the connection.
    pub fn proc_of(&self, w: WindowId) -> Option<Proc> {
        let pid = self.connected_pid(w)?;
        let win = self.win(w)?;
        let ino = match &win.kind {
            Kind::Xdg(t) => t.wl_surface().client().and_then(|c| {
                let data = c.get_data::<crate::compositor::ClientState>()?;
                Some(pidfd_ino(data.sandbox.pidfd.as_ref()?))
            }),
            Kind::X11(_) => win.x11_pidfd.as_ref().map(pidfd_ino),
        };
        Some(Proc { pid, ino: ino.unwrap_or(0) })
    }

    /// Behind a window.
    pub fn running_proc(&self, pid: i32) -> Option<Proc> {
        (self.windows.iter())
            .filter(|w| self.client_pid(w.id) == Some(pid))
            .find_map(|w| self.proc_of(w.id))
    }

    /// A copy of the pidfd held since the client connected (an X11 window's since it was tied to
    /// its surface), while that process runs.
    pub(crate) fn client_pidfd(&self, w: WindowId) -> Option<OwnedFd> {
        let win = self.win(w)?;
        let fd = match &win.kind {
            Kind::Xdg(t) => {
                let client = t.wl_surface().client()?;
                let data = client.get_data::<crate::compositor::ClientState>()?;
                data.peer_pid()?;
                data.sandbox.pidfd.as_ref()?.try_clone()
            }
            Kind::X11(_) => {
                win.x11_live_pid()?;
                win.x11_pidfd.as_ref()?.try_clone()
            }
        };
        fd.inspect_err(|e| log::warn!("pidfd dup: {e}")).ok()
    }

    /// Its own for a Wayland window, the `_NET_WM_PID` an X11 window sets.
    fn pid_claims(&self, proc: Proc) -> Vec<Option<i32>> {
        (self.windows.iter())
            .filter(|w| self.proc_of(w.id) == Some(proc))
            .map(|w| match &w.kind {
                Kind::Xdg(_) => Some(proc.pid),
                Kind::X11(_) => w.claimed_pid(),
            })
            .collect()
    }

    /// An X11 window's X client only while X-Resource still names its pid.
    fn drop_clients_of(&mut self, proc: Proc) {
        let mut clients = Vec::new();
        let mut x11 = Vec::new();
        for w in self.windows.iter() {
            if self.proc_of(w.id) != Some(proc) {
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
            self.xwayland.kill_owner(window, proc.pid as u32);
        }
    }
}

#[derive(Debug)]
enum Ended {
    Killed,
    /// Forwards X11 windows ([`signalled`]), so it was left running.
    Forwards,
    /// Its pid may name another process now.
    Gone,
    Failed(std::io::Error),
}

/// SIGKILL through `fd`, unless `pid` forwards X11 windows or has exited. The `/proc` read is
/// trusted only while `fd` shows the process alive after it, so a process that took the pid since
/// is never signalled. Off the loop.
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

const GRACE_POLL: Duration = Duration::from_millis(20);

/// The pidfd reads ready then, or the poll fails.
pub(crate) fn exited(fd: impl std::os::fd::AsFd) -> bool {
    !matches!(reprisebus::ready(fd, libc::POLLIN, Some(Duration::ZERO)), Ok(0))
}

/// [`signalled`] with the innermost pid read from `/proc`: off the loop.
fn signals(pid: i32, claims: Vec<Option<i32>>) -> bool {
    signalled(pid, innermost_pid(pid), claims)
}

/// In the innermost pid namespace it runs in.
fn innermost_pid(pid: i32) -> Option<i32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let pids = status.lines().find_map(|l| l.strip_prefix("NSpid:"))?;
    pids.split_whitespace().next_back()?.parse().ok()
}

/// A window claiming another process than `pid` (`inner` in its innermost pid namespace) is
/// forwarded (`ssh -X`), and `pid` is the forwarder: End Now leaves it.
fn signalled(pid: i32, inner: Option<i32>, claims: impl IntoIterator<Item = Option<i32>>) -> bool {
    claims.into_iter().flatten().all(|c| c == pid || Some(c) == inner)
}

/// `owner` is `Some` when there is one, with its process when it is an X11 window too.
fn same_x11_process(w: Option<i32>, owner: Option<Option<i32>>) -> bool {
    w.is_some() && owner == Some(w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::mutex::lock;
    use reprisebus::tray::WindowAct;
    use smithay::wayland::shell::xdg::XdgToplevelSurfaceData;

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    #[test]
    fn the_first_input_pings_and_later_input_waits_two_seconds() {
        let t0 = Instant::now();
        let mut l = Liveness::default();
        assert!(l.due(t0, false, PING_EVERY), "first input pings");
        l.pinged(t0);
        assert!(!l.due(at(t0, 100), true, PING_EVERY), "no ping while one is out");
        assert!(!l.due(at(t0, 1500), false, PING_EVERY), "answered, but 1.5 s is too soon");
        assert!(l.due(at(t0, 2000), false, PING_EVERY), "pings again after 2 s");
    }

    #[test]
    fn an_unanswered_ping_marks_the_window_hung_until_the_next_is_answered() {
        let t0 = Instant::now();
        let mut l = Liveness::default();
        l.pinged(t0);
        assert!(!l.hung(true), "a ping still out is not hung yet");
        l.timed_out();
        assert!(l.hung(false), "hung after the timeout");
        assert!(l.due(at(t0, 5000), false, PING_EVERY), "input pings a hung window again");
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
        let mut running = std::process::Command::new("sleep").arg("30").spawn().unwrap();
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
        let stat = |state: char, signal: u64| {
            format!("42 (a) b) {state}{} {signal} 0 0 0 0", " 1".repeat(27))
        };
        let never = || -> bool { panic!("read only for an exited main thread") };
        assert!(dying_by(&stat('D', 256), never), "stuck on a dead mount, killed");
        assert!(!dying_by(&stat('D', 0), never), "stuck, not killed");
        assert!(!dying_by(&stat('S', 0x4002), never), "running, other signals pending");
        assert!(dying_by(&stat('Z', 0), || true), "exited, torn down");
        assert!(!dying_by(&stat('Z', 0), || false), "main thread exited by itself, others run");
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
        assert!(sigkill_pending(&status("0000000000000100", "0000000000000000")));
        assert!(sigkill_pending(&status("0000000000000000", "0000000000000100")));
        assert!(!sigkill_pending(&status("0000000000004002", "0000000000000000")));
        assert!(!sigkill_pending("Name:\tx\n"));
    }

    fn readable(fd: &OwnedFd, ms: u64) -> bool {
        reprisebus::ready(fd, libc::POLLIN, Some(Duration::from_millis(ms))).unwrap() != 0
    }

    #[test]
    fn a_process_pidfd_fires_once_the_program_exits() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let fd = process_pidfd(child.id() as i32).unwrap();
        assert!(!readable(&fd, 0), "a running program");
        child.kill().unwrap();
        assert!(readable(&fd, 5000), "an exited program");
        child.wait().unwrap();
    }

    #[test]
    fn a_listed_window_that_stops_answering_is_hung_until_it_answers() {
        const PID: i32 = i32::MAX - 812;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect_as(PID);
        let t = h.map_toplevel(&mut c, "app", 200, 100);
        let target = h.state.ping_target(t.id).expect("ping target");
        h.dispatch();
        assert!(
            !h.state.hang.pings.contains_key(&target),
            "nothing pings a window no input reached"
        );
        let hung = |h: &mut crate::harness::Harness| h.state.windows_by_app()[0].hung;
        assert!(!hung(&mut h));
        h.dispatch();
        assert!(h.state.hang.pings.contains_key(&target), "asked for, it is pinged at once");
        h.state.ping_timed_out(target);
        assert!(hung(&mut h));
        h.roundtrip(&mut c);
        assert!(!hung(&mut h));
        h.run_for(4 * WATCH_EVERY.as_millis() as u64);
        assert!(h.state.hang.listed.is_none(), "the round ends once nothing asks");
    }

    #[test]
    fn a_window_that_stops_answering_reads_not_responding_under_a_veil_until_it_answers() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        h.state.config.effects.window_animation = false;
        let mut c = h.connect();
        let t = h.map_titled(&mut c, "app", "Notes", (200, 100));
        h.state.focus_window(t.id);
        assert!(h.state.hang.focused.is_some(), "the focus starts the slow ping");
        let target = h.state.ping_target(t.id).expect("ping target");
        h.state.input_reached(t.id);
        assert!(h.state.hang.pings.contains_key(&target), "input pings it");
        assert!(!h.state.is_hung(t.id), "not hung while the ping is out");
        h.state.ping_timed_out(target);
        let win = h.state.win(t.id).unwrap();
        let marked = "Notes (Not Responding)";
        assert_eq!(win.shown_title(), marked, "the caption");
        assert_eq!(crate::taskbar::task_title(&[], win), marked, "the task button");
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

    fn hung_notes() -> (crate::harness::Harness, crate::harness::TestClient, WindowId) {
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
        assert!(marked(&h, w), "a focused window that stops answering is marked");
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
    fn the_focused_windows_pings_stop_with_no_input_and_go_on_at_the_next() {
        let (mut h, mut c, w) = hung_notes();
        h.state.focus_window(w);
        let round = FOCUSED_EVERY.as_millis() as u64 + 200;
        h.run_for(round);
        let target = h.state.ping_target(w).expect("ping target");
        assert!(h.state.hang.pings.contains_key(&target), "someone is there");
        h.roundtrip(&mut c);
        crate::idle::idle_for(&mut h.state, FOCUSED_FOR);
        h.run_for(round);
        assert!(h.state.hang.pings.is_empty(), "no ping with nobody there");
        assert!(h.state.hang.focused.is_none(), "and no timer");
        assert!(!marked(&h, w));
        h.state.windows_by_app();
        h.dispatch();
        assert!(
            h.state.hang.pings.contains_key(&target),
            "a Task Manager still learns which windows answer"
        );
        h.state.hang.listed = None;
        h.roundtrip(&mut c);

        crate::idle::notify_activity(&mut h.state);
        h.run_for(round + PING_TIMEOUT.as_millis() as u64);
        assert!(marked(&h, w), "hung as the user is back: marked");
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
        assert!(marked(&h, w), "a frame drawn by another thread is no answer");
        h.roundtrip(&mut c);
        assert!(!marked(&h, w), "the answer clears it");
    }

    #[test]
    fn an_answered_close_opens_no_end_program_in_a_later_hang() {
        let (mut h, mut c, w) = hung_notes();
        let target = h.state.ping_target(w).expect("ping target");
        h.state.ping_on_close(w, true);
        h.roundtrip(&mut c);
        assert!(!h.state.window_hang(w).close_asked, "the answer forgets the close");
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
        assert!(signalled(4321, Some(2), [Some(2), Some(4321)]), "its pid inside its sandbox");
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
        let pids: Vec<i32> =
            (h.state.windows_by_app().iter()).map(|w| i32::try_from(w.pid).unwrap()).collect();
        assert_eq!(pids, [PID, PID, OTHER], "each window is listed with its pid");
        assert_eq!(h.state.end_task_windows(&[PID, 1], None), 2);
        h.roundtrip(&mut c);
        h.roundtrip(&mut other);
        assert_eq!(c.side.closes, [1, 0], "each window is asked to close");
        assert!(
            other.side.closes.is_empty(),
            "another process with the same app id keeps its window"
        );
    }

    #[test]
    fn end_task_asks_a_box_to_close_before_the_window_it_covers() {
        const PID: i32 = i32::MAX - 817;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect_as(PID);
        let main = h.map_toplevel(&mut c, "app", 200, 100);
        h.map_modal(&mut c, "app", main, (100, 80));
        assert_eq!(h.state.end_task_windows(&[PID], None), 2);
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes, [1, 0], "the box is asked first, then the main window");
    }

    #[test]
    fn end_task_asks_a_box_before_an_owner_made_after_it() {
        const PID: i32 = i32::MAX - 819;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect_as(PID);
        let boxed = h.map_toplevel(&mut c, "app", 100, 80);
        let main = h.map_toplevel(&mut c, "app", 200, 100);
        let owner = c.side.shells[main.shell].toplevel.clone();
        c.side.shells[boxed.shell].toplevel.set_parent(Some(&owner));
        h.roundtrip(&mut c);
        assert_eq!(h.state.end_task_windows(&[PID], None), 2);
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes, [0, 1], "the box is asked first, then the window that owns it");
    }

    #[test]
    fn end_task_on_a_window_asks_the_windows_it_owns_first() {
        use reprisebus::tray::WindowAct;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect_as(i32::MAX - 818);
        let main = h.map_toplevel(&mut c, "app", 200, 100);
        let find = h.map_dialog(&mut c, "app", Some(main), "", (100, 80));
        h.map_modal(&mut c, "app", find, (80, 60));
        h.map_toplevel(&mut c, "app", 200, 100);
        assert!(h.state.task_window(main.id.raw(), WindowAct::EndTask, None));
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.closes,
            [2, 1, 0],
            "the windows main owns go newest first, then main; the program's other window stays"
        );
    }

    #[test]
    fn task_windows_names_the_window_that_owns_a_box() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect_as(i32::MAX - 816);
        let main = h.map_toplevel(&mut c, "app", 200, 100);
        let save = h.map_dialog(&mut c, "app", Some(main), "", (100, 80));
        let owners: Vec<(u64, u64)> =
            (h.state.windows_by_app().iter()).map(|w| (w.id, w.owner)).collect();
        assert_eq!(owners, [(main.id.raw(), 0), (save.id.raw(), main.id.raw())]);
    }

    #[test]
    fn an_x11_window_counts_its_owner_only_when_both_are_one_known_process() {
        assert!(same_x11_process(Some(7), Some(Some(7))));
        assert!(
            !same_x11_process(Some(7), Some(Some(8))),
            "another X11 program's window owns nothing it names"
        );
        assert!(!same_x11_process(None, Some(None)), "unknown processes are never one");
        assert!(!same_x11_process(Some(7), None), "a Wayland window owns no X11 window");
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
        let id = (listed.iter()).find(|w| w.pid == OTHER as u32).expect("the twin is listed").id;
        assert!(h.state.task_window(id, WindowAct::Close, None));
        h.roundtrip(&mut first);
        h.roundtrip(&mut twin);
        assert_eq!(twin.side.closes, [0], "the window named is asked to close");
        assert!(first.side.closes.is_empty(), "its twin keeps its window");
        assert!(!h.state.task_window(u64::MAX, WindowAct::Close, None), "no such window");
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
        assert_eq!(state(&h, b.id), (false, true), "a minimized b comes back maximized");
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
        assert_eq!(h.state.focused, Some(over.id), "the later window starts active");
        assert_eq!(window_at(&h), Some(over.id), "and on top");
        assert!(h.state.task_window(under.id.raw(), WindowAct::Maximize, None));
        assert!(h.state.win(under.id).expect("mapped").maximized);
        assert_eq!(h.state.focused, Some(under.id), "the maximized window is active");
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
        assert_eq!(pids, [0, 0], "End Now never reaches the compositor or pid 1");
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
        let listed: Vec<(u64, String, bool)> =
            (h.state.windows_by_app().into_iter()).map(|w| (w.id, w.title, w.button)).collect();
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
        let dialogs = [10, 0, 20, 10].map(|p| (p > 0).then(|| Proc::bare(p)));
        let orphaned = |live: &[i32]| {
            let ended = end_programs(&dialogs, |p| !live.contains(&p.pid));
            ended.into_iter().map(|(i, p)| (i, p.pid)).collect::<Vec<_>>()
        };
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

    #[test]
    fn end_program_over_a_window_without_an_app_id_takes_its_title() {
        const PID: i32 = i32::MAX - 811;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect_as(PID);
        let t = h.map_titled(&mut c, "", "Untitled", (200, 100));
        let target = h.state.ping_target(t.id).expect("ping target");
        h.state.ping_on_close(t.id, true);
        h.state.ping_timed_out(target);
        let titled = Dialog::end_program("Untitled", Proc::bare(PID)).title;
        assert!(h.state.dialogs.views.iter().any(|v| v.dialog.title == titled));
    }

    #[test]
    fn end_program_takes_the_keyboard_only_from_the_window_that_hangs() {
        const PID: i32 = i32::MAX - 810;
        for typing_elsewhere in [false, true] {
            let mut h = crate::harness::Harness::new();
            h.output("o", 800, 600);
            let mut c = h.connect_as(PID);
            let hung = h.map_toplevel(&mut c, "app", 200, 100);
            let mut other = h.connect();
            if typing_elsewhere {
                let terminal = h.map_toplevel(&mut other, "terminal", 200, 100);
                h.state.focus_window(terminal.id);
            }
            let target = h.state.ping_target(hung.id).expect("ping target");
            h.state.ping_on_close(hung.id, true);
            h.state.ping_timed_out(target);
            let up = h.state.dialogs.views.iter().any(|v| v.dialog.end_program_pid() == Some(PID));
            assert!(up, "elsewhere {typing_elsewhere}: the box is up");
            assert_eq!(h.state.dialogs.active, !typing_elsewhere, "elsewhere {typing_elsewhere}");
        }
    }

    #[test]
    fn end_now_kills_through_its_pidfd_and_never_signals_a_process_that_exited() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        let fd = process_pidfd(pid).unwrap();
        assert!(matches!(end_now(pid, &fd, vec![Some(pid)]), Ended::Killed));
        assert!(child.wait().is_ok(), "it ends");
        let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        let fd = process_pidfd(pid).unwrap();
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            matches!(end_now(pid, &fd, vec![Some(pid)]), Ended::Gone),
            "its pid is free for another process, which is left alone"
        );
    }

    fn reaped_pidfd() -> OwnedFd {
        let mut gone = std::process::Command::new("true").spawn().unwrap();
        let fd = process_pidfd(gone.id() as i32).unwrap();
        gone.wait().unwrap();
        fd
    }

    fn sleeper() -> std::process::Child {
        std::process::Command::new("sleep").arg("30").spawn().unwrap()
    }

    /// Window `left` is of a program that exited, whose pid a running `sleep` took; `own` is the
    /// sleep's window.
    struct Reused {
        sleep: std::process::Child,
        fd: OwnedFd,
        left: WindowId,
        own: WindowId,
        _clients: [crate::harness::TestClient; 2],
    }

    fn reused(h: &mut crate::harness::Harness) -> Reused {
        let sleep = sleeper();
        let pid = sleep.id() as i32;
        h.output("o", 800, 600);
        let mut a = h.connect_held(pid, reaped_pidfd());
        let left = h.map_toplevel(&mut a, "app", 200, 100).id;
        let mut b = h.connect_held(pid, process_pidfd(pid).unwrap());
        let own = h.map_toplevel(&mut b, "app", 200, 100).id;
        assert_eq!(h.state.client_pid(left), None, "no pid once its process left");
        assert_eq!(h.state.connected_pid(left), Some(pid));
        assert_eq!(h.state.client_pid(own), Some(pid));
        Reused { sleep, fd: process_pidfd(pid).unwrap(), left, own, _clients: [a, b] }
    }

    #[test]
    fn a_program_given_time_ends_by_itself_and_one_that_does_not_is_killed() {
        use std::os::unix::process::ExitStatusExt;
        for (ends, grace, signal) in [(true, 10_000, None), (false, 100, Some(libc::SIGKILL))] {
            let mut h = crate::harness::Harness::new();
            h.output("o", 800, 600);
            // The wait for the program goes on its own thread, not in the call.
            crate::fsjobs::setup(&mut h.state);
            // Ends once nothing holds its input.
            let mut child = std::process::Command::new("cat")
                .stdin(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let pid = child.id() as i32;
            let mut c = h.connect_held(pid, process_pidfd(pid).unwrap());
            h.map_toplevel(&mut c, "app", 200, 100);
            let proc = h.state.running_proc(pid).unwrap();
            let (grace, began) = (Duration::from_millis(grace), Instant::now());
            assert!(h.state.end_process_after(proc, grace, |_| {}));
            let _input = child.stdin.take().filter(|_| !ends);
            assert_eq!(child.wait().unwrap().signal(), signal, "ends: {ends}");
            assert!(ends || began.elapsed() >= grace, "killed before its time");
        }
    }

    /// Returns the process End Program opens over.
    fn hang_on_close(h: &mut crate::harness::Harness, w: WindowId) -> Proc {
        let target = h.state.ping_target(w).expect("ping target");
        h.state.ping_on_close(w, true);
        h.state.ping_timed_out(target);
        let proc = h.state.proc_of(w).expect("a process");
        assert!(
            (h.state.dialogs.views.iter()).any(|v| v.dialog.end_program_proc() == Some(proc)),
            "End Program over the hung window"
        );
        proc
    }

    #[test]
    fn end_now_over_an_exited_program_leaves_the_process_under_its_pid_and_its_window() {
        let mut h = crate::harness::Harness::new();
        let mut r = reused(&mut h);
        let proc = hang_on_close(&mut h, r.left);
        h.state.end_program(proc);
        h.until("its window goes", |s| s.win(r.left).is_none());
        assert!(!readable(&r.fd, 200), "the process under its pid runs on");
        assert!(h.state.win(r.own).is_some(), "that process keeps its window");
        let _ = r.sleep.kill();
        let _ = r.sleep.wait();
    }

    #[test]
    fn end_now_over_a_process_leaves_the_window_an_exited_program_left_under_its_pid() {
        let mut h = crate::harness::Harness::new();
        let mut r = reused(&mut h);
        let proc = hang_on_close(&mut h, r.own);
        h.state.end_program(proc);
        assert!(readable(&r.fd, 5000), "it is killed");
        let _ = r.sleep.wait();
        h.until("its window goes", |s| s.win(r.own).is_none());
        h.wait_out(200);
        assert!(h.state.win(r.left).is_some(), "the exited program's window stays");
    }

    #[test]
    fn an_exited_program_drops_its_clients_and_leaves_an_earlier_one_under_its_pid() {
        let mut h = crate::harness::Harness::new();
        let mut r = reused(&mut h);
        let pid = r.sleep.id() as i32;
        let mut c = h.connect_held(pid, process_pidfd(pid).unwrap());
        let kept = h.map_toplevel(&mut c, "app", 200, 100).id;
        let _ = r.sleep.kill();
        let _ = r.sleep.wait();
        h.until("its window goes", |s| s.win(r.own).is_none());
        h.until("the connection a child keeps goes", |s| s.win(kept).is_none());
        h.wait_out(200);
        assert!(h.state.win(r.left).is_some(), "the earlier program's window stays");
    }

    #[test]
    fn end_now_ends_a_running_client_through_the_pidfd_held_since_it_connected() {
        let mut child = sleeper();
        let pid = child.id() as i32;
        let fd = process_pidfd(pid).unwrap();
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect_held(pid, process_pidfd(pid).unwrap());
        let t = h.map_toplevel(&mut c, "app", 200, 100);
        let proc = h.state.running_proc(pid).expect("its process");
        h.state.end_program(proc);
        assert!(readable(&fd, 5000), "it is killed");
        let _ = child.wait();
        h.until("its window goes", |s| s.win(t.id).is_none());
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
        assert!(!up(&h, BY_ID) && !up(&h, BY_PID), "Task Manager offers End Now itself");
        assert!(h.state.windows_by_app().iter().all(|w| w.hung), "both are listed as hung");
        assert!(h.state.task_window(ta.id.raw(), WindowAct::Close, None));
        assert!(up(&h, BY_ID), "a plain close of a hung window opens End Program");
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
        assert!(h.state.task_window(ta.id.raw(), WindowAct::EndTask, Some(":1.7")));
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
    fn a_window_ignores_its_end_task_until_its_program_shows_another_or_wakes() {
        const EDITOR: i32 = i32::MAX - 824;
        const OTHER: i32 = i32::MAX - 825;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect_as(EDITOR);
        let mut other = h.connect_as(OTHER);
        let main = h.map_toplevel(&mut c, "app", 200, 100);
        h.map_toplevel(&mut c, "app", 200, 100);
        let ignored = |h: &mut crate::harness::Harness| -> Vec<bool> {
            h.state.windows_by_app().iter().map(|w| w.close_ignored).collect()
        };
        assert_eq!(h.state.end_task_windows(&[EDITOR], None), 2);
        h.map_toplevel(&mut other, "other", 200, 100);
        assert_eq!(ignored(&mut h), [true, true, false], "another program's window is no answer");
        h.roundtrip(&mut c);
        assert_eq!(ignored(&mut h), [true, true, false], "nor is a ping answered in time");
        let prompt = h.map_toplevel(&mut c, "app", 100, 80);
        c.destroy(prompt);
        h.roundtrip(&mut c);
        assert_eq!(ignored(&mut h), [false; 3], "a prompt with no owner, gone again, answered");
        assert!(h.state.task_window(main.id.raw(), WindowAct::EndTask, None));
        assert_eq!(ignored(&mut h), [true, false, false], "End Task again asks afresh");
        h.state.ping_runs_out(main.id);
        assert_eq!(ignored(&mut h), [true, false, false], "it hangs");
        h.roundtrip(&mut c);
        assert_eq!(ignored(&mut h), [false; 3], "awake, it may ask inside its own window");
        assert!(h.state.task_window(main.id.raw(), WindowAct::EndTask, None));
        h.map_toplevel_after(&mut other, "portal", 100, 80, |h, _, chooser| {
            let surface = |id| match &h.state.win(id).expect("a window").kind {
                Kind::Xdg(t) => t.wl_surface().clone(),
                Kind::X11(_) => unreachable!(),
            };
            smithay::wayland::compositor::with_states(&surface(chooser.id), |s| {
                let role = s.data_map.get::<XdgToplevelSurfaceData>().expect("a toplevel");
                lock(role).parent = Some(surface(main.id));
            });
        });
        assert_eq!(ignored(&mut h), [false; 4], "a portal's file chooser over it answered");
    }

    #[test]
    fn a_hung_window_answering_again_reports_its_recovery_once() {
        let mut l = Liveness::default();
        assert!(!l.answered(), "a window never hung did not recover");
        l.pinged(Instant::now());
        l.timed_out();
        assert!(l.answered(), "the first answer after a timeout is a recovery");
        assert!(!l.answered(), "a second answer is not");
        assert!(!l.hung(false), "not hung after recovering");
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
            origin: None,
            added_from: None,
        }];
        assert_eq!(app_name(&index, "reprise.notepad").as_deref(), Some("Notepad"));
        assert_eq!(app_name(&index, "foot").as_deref(), Some("foot"));
        assert_eq!(app_name(&index, ""), None);
    }
}
