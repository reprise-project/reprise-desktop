//! The taskbar's privacy indicators: a record dot while the screen is captured or an app holds
//! input, a microphone while an app records, a camera while one films, each naming its apps.

use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use reprisekit::tr;
use smithay::reexports::calloop::{
    LoopHandle, RegistrationToken,
    channel::{Event, Sender, channel},
    timer::{TimeoutAction, Timer},
};

use smithay::reexports::wayland_server::Client;

use crate::capture::{Share, Sharer};
use crate::{captureborder::Captured, compositor::State};

#[cfg(not(test))]
const HOLD: Duration = Duration::from_secs(5);
/// Short, so tests wait out the dot's linger.
#[cfg(test)]
const HOLD: Duration = Duration::from_millis(500);

/// How long the dot shows after a program's second still within this time of its first, so
/// captures repeated slower than a recording (a screenshot loop) show and a single one does not.
#[cfg(not(test))]
const STILL_HOLD: Duration = Duration::from_secs(3);
#[cfg(test)]
pub(crate) const STILL_HOLD: Duration = Duration::from_millis(300);

#[derive(Default)]
pub struct Privacy {
    /// What the last ongoing captures showed ([`crate::capture::shown_by`]).
    shown: [(bool, bool); 2],
    /// Whether the ongoing captures show a screen or area and a window now: neither once they end.
    ongoing: (bool, bool),
    /// Whether an ext session was ongoing at the last `note_live`.
    ext: bool,
    /// When a capture was last seen live; the linger runs `HOLD` from here.
    live_at: Option<Instant>,
    sharing: bool,
    hold: Option<RegistrationToken>,
    /// The shares and the control the last `note_ended` found live.
    live: Vec<Share>,
    /// What stopped being shared, and who stopped controlling this computer, within `HOLD`, and
    /// when: the dot's menu still offers its Stop.
    ended: Vec<(Share, Instant)>,
    /// A timer runs for the oldest of `ended`.
    ended_timer: bool,
    /// The app ids of the apps whose RemoteDesktop sessions hold input, sorted, "" for an unnamed
    /// one (`control_changed`).
    controlling: Vec<String>,
    /// The programs that took a still within `STILL_HOLD`, and when.
    takers: Vec<(Taker, Instant)>,
    /// While `STILL_HOLD` after a repeated still: whether one showed a screen and one a window.
    still: Option<(bool, bool)>,
    still_until: Option<Instant>,
    still_timer: Option<RegistrationToken>,
    mic_apps: Vec<String>,
    share_apps: Vec<String>,
    /// The apps the portal casts to, by the names it put on the casts, "An application" for one it
    /// had no name for.
    cast_apps: Vec<String>,
    camera_apps: Vec<String>,
    camera_holders: Vec<crate::camdev::Holder>,
    _mic: Option<MicMonitor>,
}

/// The PipeWire watch thread. `stop` ends its wait between connections, `quit` a connection's
/// loop; the stop goes first, so a connection the quit ends is not followed by another.
struct MicMonitor {
    stop: std::sync::mpsc::Sender<()>,
    quit: pipewire::channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for MicMonitor {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        let _ = self.quit.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Privacy {
    pub fn start(handle: &LoopHandle<'static, State>) -> Privacy {
        start_camera_devices(handle);
        Privacy {
            _mic: start_mic_monitor(handle),
            ..Privacy::default()
        }
    }

    /// Whether a capture is shared: the dot shows, and balloons wait.
    pub fn sharing_shown(&self) -> bool {
        self.sharing
    }

    #[cfg(test)]
    pub fn set_sharing(&mut self, on: bool) {
        self.sharing = on;
    }

    #[cfg(test)]
    pub fn set_cast_apps(&mut self, names: &[&str]) {
        self.cast_apps = names.iter().map(|n| n.to_string()).collect();
    }

    /// Whether the tray's dot shows: a capture is shared, a process repeats stills, or an app
    /// controls this computer or did within `HOLD`.
    pub fn dot_shown(&self) -> bool {
        self.sharing || self.still.is_some() || self.controllers().next().is_some()
    }

    /// Whether app `id` controls this computer now.
    pub fn controls(&self, id: &str) -> bool {
        self.controlling.iter().any(|c| c == id)
    }

    /// The app ids of the apps that control this computer or did within `HOLD`, some twice.
    fn controllers(&self) -> impl Iterator<Item = &str> {
        let ended = (self.ended.iter()).filter_map(|(s, _)| match &s.sharer {
            Sharer::App(id) if s.control => Some(id.as_str()),
            _ => None,
        });
        self.controlling.iter().map(String::as_str).chain(ended)
    }

    pub fn mic_shown(&self) -> bool {
        !self.mic_apps.is_empty()
    }

    pub fn camera_shown(&self) -> bool {
        !self.camera_apps.is_empty() || !self.camera_holders.is_empty()
    }

    pub fn mic_tip(&self) -> String {
        using_label(&self.mic_apps, false)
    }
}

/// The camera's tooltip: the PipeWire consumers by name, and each
/// process holding a device by the window of the process or the nearest
/// parent that has one, else by its program's file name.
pub fn camera_tip(state: &State) -> String {
    let p = &state.privacy;
    let mut names = p.camera_apps.clone();
    for h in &p.camera_holders {
        let window = h.chain.iter().find_map(|pid| {
            state
                .windows
                .iter()
                .find(|w| w.mapped && state.client_pid(w.id) == Some(*pid))
        });
        let name = window
            .map(|w| {
                let app = w.app();
                reprisefs::apps::AppId::new(&app)
                    .and_then(|a| reprisefs::apps::entry_for_app_id(&state.app_index, &a, |_| true))
                    .map(|e| e.name.clone())
                    .unwrap_or(app)
            })
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| h.exe.clone());
        names.push(name);
    }
    names.sort();
    names.dedup();
    using_label(&names, true)
}

/// The dot's tooltip: what is shared, and which apps control this computer, a line each.
pub fn sharing_tip(state: &State) -> String {
    let p = &state.privacy;
    let mut lines = Vec::new();
    if p.sharing {
        lines.extend(share_lines(&p.share_apps, p.shown));
    } else if let Some((screen, window)) = p.still {
        lines.push(still_label(screen, window));
    }
    let mut names: Vec<String> = p.controllers().map(|id| app_name(state, id)).collect();
    names.sort();
    names.dedup();
    if !names.is_empty() {
        lines.push(control_label(&names));
    }
    lines.join("\n")
}

/// The tooltip's line for repeated screenshots while they light the dot.
pub fn stills_line(state: &State) -> Option<String> {
    (state.privacy.still).map(|(screen, window)| still_label(screen, window))
}

fn still_label(screen: bool, window: bool) -> String {
    match (screen, window) {
        (true, true) => tr!("privacy-captured-screen-and-window"),
        (false, true) => tr!("privacy-captured-window"),
        _ => tr!("privacy-captured-screen"),
    }
}

/// Who took a still: its executable, so a shell loop of one-shot screenshot tools counts as one
/// taker, else its pid.
#[derive(Debug, PartialEq, Eq)]
enum Taker {
    Exe(std::path::PathBuf),
    Pid(i32),
}

#[cfg(test)]
thread_local! {
    /// The takers looked up on this thread.
    static TAKERS_READ: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

impl Taker {
    /// The taker of a client's still: its pid as it connected once that process exited.
    fn of(sandbox: &crate::sandbox::ClientSandbox) -> Option<Taker> {
        let pid = sandbox.pid?;
        #[cfg(test)]
        TAKERS_READ.set(TAKERS_READ.get() + 1);
        let exe = sandbox.read_live(|live| std::fs::read_link(format!("/proc/{live}/exe")).ok());
        Some(exe.map_or(Taker::Pid(pid), Taker::Exe))
    }
}

/// `client` was handed a frame of a `window` or a screen; its program's second within `STILL_HOLD`
/// lights the dot. Called after the fill, so the frame that lights the dot never shows it.
pub fn frame_taken(state: &mut State, client: Option<&Client>, window: bool) {
    let Some(taker) = client
        .and_then(|c| c.get_data::<crate::compositor::ClientState>())
        .and_then(|d| Taker::of(&d.sandbox))
    else {
        return;
    };
    let now = Instant::now();
    let p = &mut state.privacy;
    p.takers
        .retain(|(_, at)| now.duration_since(*at) < STILL_HOLD);
    let again = p.takers.iter().any(|(t, _)| *t == taker);
    p.takers.retain(|(t, _)| *t != taker);
    p.takers.push((taker, now));
    if !again {
        return;
    }
    let was = p.still;
    let (screen, win) = was.unwrap_or_default();
    p.still = Some((screen || !window, win || window));
    p.still_until = Some(Instant::now() + STILL_HOLD);
    if p.still_timer.is_none() {
        let timer = Timer::from_duration(STILL_HOLD);
        match state
            .handle
            .insert_source(timer, |_, _, state| still_fired(state))
        {
            Ok(t) => state.privacy.still_timer = Some(t),
            Err(e) => log::warn!("privacy: still timer: {e}"),
        }
    }
    if state.privacy.still != was {
        state.redraw_taskbars();
    }
}

fn still_fired(state: &mut State) -> TimeoutAction {
    let p = &mut state.privacy;
    if let Some(until) = p.still_until
        && until > Instant::now()
    {
        return TimeoutAction::ToInstant(until);
    }
    p.still = None;
    p.still_until = None;
    p.still_timer = None;
    crate::sharingmenu::stills_ended(state);
    state.redraw_taskbars();
    TimeoutAction::Drop
}

/// An app id's name in its desktop entry, else the id; an empty id is "An application".
pub(crate) fn app_name(state: &State, id: &str) -> String {
    if id.is_empty() {
        return tr!("privacy-app-unnamed");
    }
    reprisefs::apps::AppId::new(id)
        .and_then(|a| reprisefs::apps::entry_for_app_id(&state.app_index, &a, |_| true))
        .map(|e| e.name.clone())
        .unwrap_or_else(|| id.to_string())
}

/// Whom the shares of programs without an app id go to: the names the portal put on its casts that
/// no other of `shares` has. None when one of them has no name or captures without the portal: its
/// share ends with theirs.
pub(crate) fn unnamed_app(state: &State, shares: &[Share]) -> Option<String> {
    if shares.iter().any(|s| s.direct) {
        return None;
    }
    let named: Vec<String> = (shares.iter())
        .filter_map(|s| match &s.sharer {
            Sharer::App(id) if !id.is_empty() => Some(app_name(state, id)),
            _ => None,
        })
        .collect();
    let unnamed = tr!("privacy-app-unnamed");
    let left: Vec<&str> = (state.privacy.cast_apps.iter())
        .filter(|a| !named.contains(a))
        .map(String::as_str)
        .collect();
    (!left.is_empty() && !left.contains(&unnamed.as_str())).then(|| left.join(", "))
}

fn control_label(apps: &[String]) -> String {
    let who = Who::of(apps);
    tr!(
        "privacy-controlling",
        count = who.count,
        one = who.one,
        rest = who.rest,
        last = who.last
    )
}

/// The ends of a list of app names for a message that picks its wording by `count`: `one` is
/// the only name, `rest` the names before `last`, comma separated.
pub(crate) struct Who {
    pub count: usize,
    pub one: String,
    pub rest: String,
    pub last: String,
}

impl Who {
    pub(crate) fn of(apps: &[String]) -> Who {
        let (rest, last) = match apps {
            [rest @ .., last] => (rest.join(", "), last.clone()),
            [] => Default::default(),
        };
        Who {
            count: apps.len(),
            one: apps.first().cloned().unwrap_or_default(),
            rest,
            last,
        }
    }
}

/// An app's RemoteDesktop sender bound or lost a device, or its keys object came or went:
/// the dot shows while any app holds input, and for `HOLD` after.
pub fn control_changed(state: &mut State) {
    let mut apps: Vec<String> = (state.inputproto.eis.app_senders())
        .chain(state.inputproto.keys.apps())
        .map(String::from)
        .collect();
    apps.sort();
    apps.dedup();
    if apps == state.privacy.controlling {
        return;
    }
    log::info!("apps controlling input: {apps:?}");
    state.privacy.controlling = apps;
    note_ended(state, Instant::now());
    crate::sharingmenu::captures_changed(state);
    state.redraw_taskbars();
}

fn using_label(apps: &[String], camera: bool) -> String {
    let who = Who::of(apps);
    if camera {
        tr!(
            "privacy-using-camera",
            count = who.count,
            one = who.one,
            rest = who.rest,
            last = who.last
        )
    } else {
        tr!(
            "privacy-using-microphone",
            count = who.count,
            one = who.one,
            rest = who.rest,
            last = who.last
        )
    }
}

fn start_camera_devices(handle: &LoopHandle<'static, State>) {
    let (tx, rx) = channel::<Vec<crate::camdev::Holder>>();
    let inserted = handle.insert_source(rx, |event, _, state| {
        let Event::Msg(holders) = event else {
            return;
        };
        if holders != state.privacy.camera_holders {
            log::info!("camera devices held by {holders:?}");
            state.privacy.camera_holders = holders;
            state.redraw_taskbars();
        }
    });
    match inserted {
        Ok(_) => crate::camdev::start(tx),
        Err(e) => log::warn!("privacy: camera device channel: {e}"),
    }
}

/// A capture started, asked for a frame or ended: the dot shows while one
/// is ongoing (`captureborder::ongoing`), so a screenshot shows none.
/// Only a change in what is ongoing re-arms the hold, so the dot goes
/// `HOLD` after the last ongoing capture ends: an ext session when it goes,
/// a wlr recorder at its last frame rather than when the border lets it go.
pub fn captures_changed(state: &mut State) {
    let at = Instant::now();
    note_ended(state, at);
    crate::sharingmenu::captures_changed(state);
    note_live(state, at);
    let ongoing = kinds(&crate::captureborder::ongoing(state));
    let shown = crate::capture::shown_by(state);
    let live = ongoing.0 || ongoing.1;
    let p = &mut state.privacy;
    if live {
        p.shown = shown;
    }
    if ongoing == p.ongoing {
        return;
    }
    p.ongoing = ongoing;
    log::info!(
        "ongoing captures: screen {}, window {}",
        ongoing.0,
        ongoing.1
    );
    let from = if live {
        at
    } else if p.sharing {
        p.live_at.unwrap_or(at)
    } else {
        return;
    };
    arm_hold(state, from);
    let p = &mut state.privacy;
    if live && !p.sharing {
        p.sharing = true;
        log::info!("screen sharing indicator on");
        state.redraw_taskbars();
        crate::notifyview::suppress_changed(state);
    }
}

/// A share was stopped from the dot's menu: once nothing else is live or has just ended the dot
/// goes at once, not `HOLD` later.
pub fn share_stopped(state: &mut State) {
    captures_changed(state);
    if !crate::captureborder::ongoing(state).is_empty()
        || !state.captures.wlr_waiting().is_empty()
        || !state.privacy.ended.is_empty()
    {
        return;
    }
    if let Some(t) = state.privacy.hold.take() {
        state.handle.remove(t);
    }
    let p = &mut state.privacy;
    p.live_at = None;
    if p.sharing {
        p.sharing = false;
        log::info!("screen sharing indicator off");
        state.redraw_taskbars();
        crate::notifyview::suppress_changed(state);
    }
}

/// Whom the screen is shared with and who controls this computer now, each once.
fn live(state: &State) -> Vec<Share> {
    let mut live = crate::capture::sharers(state);
    for id in &state.privacy.controlling {
        let control = Share {
            sharer: Sharer::App(id.clone()),
            screen: false,
            window: false,
            control: true,
            direct: false,
        };
        add(&mut live, control);
    }
    live
}

/// Adds what `share` shows to its sharer's row in `shares`.
fn add(shares: &mut Vec<Share>, share: Share) {
    match shares.iter_mut().find(|x| x.sharer == share.sharer) {
        Some(x) => {
            x.screen |= share.screen;
            x.window |= share.window;
            x.control |= share.control;
            x.direct |= share.direct;
        }
        None => shares.push(share),
    }
}

/// Keeps what sharers stopped showing and who stopped controlling since the last call in the dot's
/// menu for `HOLD`: a program that ends and starts either over and over must not take its Stop away
/// from under the pointer, and the portal may let an app go on with an ended cast for a moment.
fn note_ended(state: &mut State, at: Instant) {
    let live = live(state);
    let was = std::mem::replace(&mut state.privacy.live, live);
    for mut share in was {
        if let Some(now) = (state.privacy.live.iter()).find(|s| s.sharer == share.sharer) {
            share.screen &= !now.screen;
            share.window &= !now.window;
            share.control &= !now.control;
        }
        if share.screen || share.window || share.control {
            let ended = &mut state.privacy.ended;
            ended.retain(|(s, _)| *s != share);
            ended.push((share, at));
        }
    }
    if state.privacy.ended.is_empty() || state.privacy.ended_timer {
        return;
    }
    let timer = Timer::from_duration(HOLD);
    let armed = state.handle.insert_source(timer, |_, _, state| {
        let now = Instant::now();
        let controllers = state.privacy.controllers().count();
        let ended = &mut state.privacy.ended;
        ended.retain(|(_, at)| now.duration_since(*at) < HOLD);
        let next = ended.iter().map(|(_, at)| *at + HOLD).min();
        state.privacy.ended_timer = next.is_some();
        crate::sharingmenu::captures_changed(state);
        if state.privacy.controllers().count() != controllers {
            state.redraw_taskbars();
        }
        next.map_or(TimeoutAction::Drop, TimeoutAction::ToInstant)
    });
    match armed {
        Ok(_) => state.privacy.ended_timer = true,
        Err(e) => {
            log::warn!("privacy: ended shares' timer: {e}");
            state.privacy.ended.clear();
        }
    }
}

/// Whom the screen is shared with and who controls this computer, or did until less than `HOLD`
/// ago, each once with all it shows or showed, sorted.
pub fn shares(state: &State) -> Vec<Share> {
    let mut shares = live(state);
    for (s, _) in &state.privacy.ended {
        add(&mut shares, s.clone());
    }
    shares.sort_by(|a, b| a.sharer.cmp(&b.sharer));
    shares
}

/// Whether a share or the control of `sharer`'s had just ended; its Stop goes, and what of it a
/// stop just ended brings none.
pub fn forget_ended(state: &mut State, sharer: &Sharer) -> bool {
    (state.privacy.live).retain(|s| s.sharer != *sharer);
    let ended = &mut state.privacy.ended;
    let before = ended.len();
    ended.retain(|(s, _)| s.sharer != *sharer);
    ended.len() < before
}

/// Moves `live_at` to `at` while an ext session is live or has just gone
/// or a wlr frame waits, and to a wlr recording's newest frame.
fn note_live(state: &mut State, at: Instant) {
    let ext = !state.captures.targets(true, None).is_empty();
    let waiting = !state.captures.wlr_waiting().is_empty();
    let recorded = crate::captureborder::last_recorded(state);
    let p = &mut state.privacy;
    if ext || p.ext || waiting {
        p.live_at = Some(at);
    }
    p.live_at = p.live_at.max(recorded);
    p.ext = ext;
}

/// Runs the hold `HOLD` from `from`, at once if that has passed.
fn arm_hold(state: &mut State, from: Instant) {
    if let Some(t) = state.privacy.hold.take() {
        state.handle.remove(t);
    }
    match state
        .handle
        .insert_source(Timer::from_deadline(from + HOLD), |_, _, state| {
            hold_fired(state)
        }) {
        Ok(t) => state.privacy.hold = Some(t),
        Err(e) => log::warn!("privacy: hold timer: {e}"),
    }
}

/// The hold ran out: the dot goes unless a session is still live, which
/// keeps it for another hold, or one was live less than `HOLD` ago.
fn hold_fired(state: &mut State) -> TimeoutAction {
    if !crate::captureborder::ongoing(state).is_empty() {
        return TimeoutAction::ToDuration(HOLD);
    }
    let at = Instant::now();
    note_live(state, at);
    if let Some(end) = state.privacy.live_at.map(|t| t + HOLD)
        && end > at
    {
        return TimeoutAction::ToInstant(end);
    }
    let p = &mut state.privacy;
    p.hold = None;
    if p.sharing {
        p.sharing = false;
        log::info!("screen sharing indicator off");
        state.redraw_taskbars();
        crate::notifyview::suppress_changed(state);
    }
    TimeoutAction::Drop
}

/// Whether `targets` show a screen or an area of one, and a window.
fn kinds<O, W>(targets: &[Captured<O, W>]) -> (bool, bool) {
    let window = |t: &Captured<O, W>| matches!(t, Captured::Window(_));
    (
        targets.iter().any(|t| !window(t)),
        targets.iter().any(window),
    )
}

/// The dot's tooltip while something is shared: `apps`, the consumers of the portal's casts, with
/// what the captures `through` it show, and an application with what those `beside` it do. While
/// no name is known, one line for all.
fn share_lines(apps: &[String], [through, beside]: [(bool, bool); 2]) -> Vec<String> {
    let shows = |(screen, window)| screen || window;
    if apps.is_empty() || !shows(through) {
        let (screen, window) = (through.0 || beside.0, through.1 || beside.1);
        return vec![share_label(&[], screen, window)];
    }
    let mut lines = vec![share_label(apps, through.0, through.1)];
    if shows(beside) {
        let unnamed = [tr!("privacy-app-unnamed")];
        lines.push(share_label(&unnamed, beside.0, beside.1));
    }
    lines
}

/// Who is sharing what. `screen` and `window` say
/// what kind of capture is live; `apps` names the consumers, if known.
fn share_label(apps: &[String], screen: bool, window: bool) -> String {
    if apps.is_empty() {
        return match (screen, window) {
            (true, true) => tr!("privacy-shared-screen-and-window"),
            (false, true) => tr!("privacy-shared-window"),
            _ => tr!("privacy-shared-screen"),
        };
    }
    let who = Who::of(apps);
    tr!(
        "privacy-sharing",
        count = who.count,
        one = who.one,
        rest = who.rest,
        last = who.last,
        what = what_label(screen, window)
    )
}

/// What is shared, for a sentence: your screen, a window, or both.
pub(crate) fn what_label(screen: bool, window: bool) -> String {
    match (screen, window) {
        (true, true) => tr!("privacy-what-screen-and-window"),
        (false, true) => tr!("privacy-what-window"),
        _ => tr!("privacy-what-screen"),
    }
}

fn start_mic_monitor(handle: &LoopHandle<'static, State>) -> Option<MicMonitor> {
    let (tx, rx) = channel::<Apps>();
    let (stop, stop_rx) = std::sync::mpsc::channel::<()>();
    let (quit, quit_rx) = pipewire::channel::channel::<()>();
    let sound = crate::sounddevices::on_loop(handle);
    let thread = std::thread::Builder::new()
        .name("mic-monitor".into())
        .spawn(move || {
            pipewire::init();
            let mut quit_rx = Some(quit_rx);
            let run = std::cell::Cell::new(0);
            let session = || {
                run.set(run.get() + 1);
                let quit = quit_rx
                    .take()
                    .expect("each session hands the receiver back");
                let reports = Reports {
                    apps: &tx,
                    sound: sound.as_ref(),
                    run: run.get(),
                };
                let (quit, ended) = mic_session(&reports, quit);
                quit_rx = Some(quit);
                ended
            };
            supervise(&stop_rx, session, || {
                let _ = tx.send(Apps::default());
                if let Some(s) = &sound {
                    let _ = s.send((run.get(), repriseaudio::Snapshot::default()));
                }
            });
        })
        .ok()?;
    let inserted = handle.insert_source(rx, |event, _, state| {
        if let Event::Msg(latest) = event {
            apps_changed(state, latest);
        }
    });
    if let Err(e) = inserted {
        log::warn!("privacy: microphone channel: {e}");
    }
    Some(MicMonitor {
        stop,
        quit,
        thread: Some(thread),
    })
}

fn apps_changed(state: &mut State, latest: Apps) {
    let shown = |consumers: &[Consumer]| {
        let mut names: Vec<String> = (consumers.iter())
            .map(|c| c.shown(&state.app_index))
            .collect();
        names.sort();
        names.dedup();
        names
    };
    let (share, cast) = (shown(&latest.share), shown(&latest.cast));
    let p = &mut state.privacy;
    p.cast_apps = cast;
    if latest.mic != p.mic_apps || share != p.share_apps || latest.camera != p.camera_apps {
        log::info!(
            "microphone in use by {:?}; sharing to {:?}; camera in use by {:?}",
            latest.mic,
            latest.share,
            latest.camera
        );
        p.mic_apps = latest.mic;
        p.share_apps = share;
        p.camera_apps = latest.camera;
        state.redraw_taskbars();
    }
}

/// The `node.name` of the portal's cast for an app.
const SCREENCAST_NODE: &str = "reprise-screencast";
/// The `node.name` of its cast for the screen recorder or the remote desktop server.
const OWN_SCREENCAST_NODE: &str = "reprise-own-screencast";

#[derive(Default, Clone)]
struct NodeInfo {
    class: String,
    name: String,
    /// `application.name`, from the node, else from its client: a
    /// screencast consumer (OBS, Chromium) names only the client.
    app: String,
    client: u32,
    running: bool,
}

/// The registry view the thread keeps: nodes by id, links as
/// (output node, input node) by id, and the bound proxies that keep the
/// node state events flowing.
#[derive(Default)]
struct Graph {
    nodes: std::collections::HashMap<u32, NodeInfo>,
    /// Clients by id, without a node's `application.name`. A screencast consumer
    /// connects over the fd xdg-desktop-portal handed it, so the global
    /// carries the portal's props and the app's own arrive in its info.
    clients: std::collections::HashMap<u32, Consumer>,
    client_proxies: std::collections::HashMap<
        u32,
        (pipewire::client::Client, pipewire::client::ClientListener),
    >,
    links: std::collections::HashMap<u32, (u32, u32)>,
    proxies: std::collections::HashMap<u32, (pipewire::node::Node, pipewire::node::NodeListener)>,
    last: Apps,
    sound: crate::sounddevices::Nodes,
    /// The sound nodes waiting for the sync after their `Props` subscription, by its seq.
    syncs: std::collections::HashMap<i32, u32>,
    /// The bound `default` metadata, by id.
    defaults: Option<(
        u32,
        pipewire::metadata::Metadata,
        pipewire::metadata::MetadataListener,
    )>,
}

/// Where one connection's thread reports: the apps to the indicators, the sound devices (as
/// connection `run`) to [`crate::sounddevices`].
struct Reports<'a> {
    apps: &'a Sender<Apps>,
    sound: Option<&'a Sender<crate::sounddevices::Sent>>,
    run: u32,
}

/// What the thread reports: who records from a microphone and who films, by `application.name`,
/// and who consumes a screencast.
#[derive(Default, Clone, PartialEq, Debug)]
struct Apps {
    mic: Vec<String>,
    share: Vec<Consumer>,
    /// The apps the portal casts to, by its word alone.
    cast: Vec<Consumer>,
    camera: Vec<String>,
}

/// A program on the PipeWire graph as it names itself.
#[derive(Default, Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Consumer {
    /// `application.name`; empty when it has none.
    name: String,
    /// `application.process.binary`.
    binary: String,
    /// `pipewire.access.portal.app_id`, which xdg-desktop-portal sets on a sandboxed app's client.
    app_id: String,
}

impl Consumer {
    fn of_props<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Consumer {
        let get = |k: &str| get(k).unwrap_or("").to_string();
        Consumer {
            name: get("application.name"),
            binary: get("application.process.binary"),
            app_id: get("pipewire.access.portal.app_id"),
        }
    }

    /// The `Name=` of the desktop entry its app id, `application.name` or binary names, first
    /// match wins (for the binary, only a shown entry: a loader's hidden one names no program);
    /// else its `application.name`, or "An application".
    fn shown(&self, entries: &[reprisefs::apps::AppEntry]) -> String {
        [
            (&self.app_id, false),
            (&self.name, false),
            (&self.binary, true),
        ]
        .into_iter()
        .filter_map(|(id, shown)| Some((reprisefs::apps::AppId::new(id)?, shown)))
        .find_map(|(id, shown)| {
            reprisefs::apps::entry_for_app_id(entries, &id, |e| e.shown || !shown)
        })
        .map(|e| e.name.clone())
        .or_else(|| (!self.name.is_empty()).then(|| self.name.clone()))
        .unwrap_or_else(|| tr!("privacy-app-unnamed"))
    }
}

impl NodeInfo {
    /// Whether it is a cast of the portal's.
    fn is_cast(&self) -> bool {
        self.name == SCREENCAST_NODE || self.name == OWN_SCREENCAST_NODE
    }

    /// A node from its registry global, whose props hold only PipeWire's node global keys.
    fn from_global<'a>(get: impl Fn(&str) -> Option<&'a str>) -> NodeInfo {
        let get = |k: &str| get(k).unwrap_or("").to_string();
        NodeInfo {
            class: get("media.class"),
            name: get("node.name"),
            app: get("application.name"),
            client: get("client.id").parse().unwrap_or(0),
            running: false,
        }
    }
}

impl Graph {
    /// Whether `class` is a node that produces microphone (not monitor)
    /// audio.
    fn is_mic_source(class: &str) -> bool {
        class == "Audio/Source" || class.starts_with("Audio/Source/") || class == "Audio/Duplex"
    }

    fn recording(&self) -> Vec<String> {
        self.consumers("Stream/Input/Audio", true, |o| {
            Self::is_mic_source(&o.class)
        })
    }

    /// The apps a Reprise screencast is shared with, by the cast node's `application.name` (only
    /// its owner, the portal, sets it), else the consumer itself. A paused consumer still counts.
    fn sharing(&self) -> Vec<Consumer> {
        let mut apps: Vec<Consumer> = (self.links.values())
            .filter_map(|(out, inp)| Some((self.nodes.get(out)?, self.nodes.get(inp)?)))
            .filter(|(o, i)| o.is_cast() && i.class.starts_with("Stream/Input/Video"))
            .map(|(o, i)| match o.app.is_empty() {
                false => Consumer {
                    name: o.app.clone(),
                    ..Consumer::default()
                },
                true => self.consumer(i),
            })
            .collect();
        apps.sort();
        apps.dedup();
        apps
    }

    /// The apps the portal casts to, by the name it put on each cast's node, empty for one it had
    /// no name for.
    fn casting(&self) -> Vec<Consumer> {
        let mut apps: Vec<Consumer> = (self.nodes.values())
            .filter(|n| n.name == SCREENCAST_NODE)
            .map(|n| Consumer {
                name: n.app.clone(),
                ..Consumer::default()
            })
            .collect();
        apps.sort();
        apps.dedup();
        apps
    }

    /// The apps filming right now: Running video capture streams fed by a
    /// video source that is not a Reprise screencast.
    fn filming(&self) -> Vec<String> {
        self.consumers("Stream/Input/Video", true, |o| {
            o.class == "Video/Source" && !o.is_cast()
        })
    }

    /// Names of the `class` stream nodes (Running if `running`) fed by a
    /// link from a node `from` accepts. One pass over the links.
    fn consumers(
        &self,
        class: &str,
        running: bool,
        from: impl Fn(&NodeInfo) -> bool,
    ) -> Vec<String> {
        let mut apps: Vec<String> = self
            .links
            .values()
            .filter(|(out, _)| self.nodes.get(out).is_some_and(&from))
            .filter_map(|(_, inp)| self.nodes.get(inp))
            .filter(|n| n.class.starts_with(class) && (n.running || !running))
            .map(|n| self.consumer_name(n))
            .collect();
        apps.sort();
        apps.dedup();
        apps
    }

    /// A consumer by its own `application.name`, from its node, else its client.
    fn consumer_name(&self, n: &NodeInfo) -> String {
        match self.consumer(n).name {
            name if name.is_empty() => tr!("privacy-app-unnamed"),
            name => name,
        }
    }

    /// The program behind stream `n`: its client, named by the node's `application.name` if set.
    fn consumer(&self, n: &NodeInfo) -> Consumer {
        let mut c = self.clients.get(&n.client).cloned().unwrap_or_default();
        if !n.app.is_empty() {
            c.name = n.app.clone();
        }
        c
    }

    fn report(&self) -> Apps {
        Apps {
            mic: self.recording(),
            share: self.sharing(),
            cast: self.casting(),
            camera: self.filming(),
        }
    }
}

/// The first wait before a reconnect. Short in tests, so they don't sleep.
#[cfg(not(test))]
const RETRY: Duration = Duration::from_secs(1);
#[cfg(test)]
const RETRY: Duration = Duration::from_millis(10);
/// The longest wait; a connection that lasted this long resets the wait to `RETRY`.
const RETRY_MAX: Duration = Duration::from_secs(30);

/// The waits between runs of a watch that ends: `RETRY` doubling up to `RETRY_MAX`, back to
/// `RETRY` after a run that lasted `RETRY_MAX`.
pub(crate) struct Backoff(Duration);

impl Backoff {
    pub(crate) fn new() -> Backoff {
        Backoff(RETRY)
    }

    /// The wait before the next run, after one that lasted `ran`.
    pub(crate) fn after(&mut self, ran: Duration) -> Duration {
        if ran >= RETRY_MAX {
            self.0 = RETRY;
        }
        let wait = self.0;
        self.0 = (wait * 2).min(RETRY_MAX);
        wait
    }
}

/// Runs `session` (one PipeWire connection, until it ends) over and over until `stop` gets a
/// message or hangs up, calling `ended` after each so the indicators clear.
fn supervise<E: std::fmt::Display>(
    stop: &std::sync::mpsc::Receiver<()>,
    mut session: impl FnMut() -> Result<(), E>,
    mut ended: impl FnMut(),
) {
    let mut backoff = Backoff::new();
    let mut said = false;
    loop {
        let began = Instant::now();
        match session() {
            Ok(()) => {
                log::info!("privacy: PipeWire connection ended");
                said = false;
            }
            Err(e) if !said => {
                log::info!("privacy: PipeWire unavailable ({e}); retrying");
                said = true;
            }
            Err(e) => log::debug!("privacy: PipeWire unavailable ({e})"),
        }
        ended();
        let wait = backoff.after(began.elapsed());
        if !matches!(
            stop.recv_timeout(wait),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ) {
            return;
        }
    }
}

/// One PipeWire connection reporting to `to` until a message on `quit` or a core error (the
/// daemon went away). Hands `quit` back for the next one.
fn mic_session(
    to: &Reports,
    quit: pipewire::channel::Receiver<()>,
) -> (pipewire::channel::Receiver<()>, Result<(), pipewire::Error>) {
    let main_loop = match pipewire::main_loop::MainLoopRc::new(None) {
        Ok(l) => l,
        Err(e) => return (quit, Err(e)),
    };
    let weak = main_loop.downgrade();
    let attached = quit.attach(main_loop.loop_(), move |_| {
        if let Some(l) = weak.upgrade() {
            l.quit();
        }
    });
    let ended = watch_graph(&main_loop, to);
    (attached.deattach(), ended)
}

fn watch_graph(
    main_loop: &pipewire::main_loop::MainLoopRc,
    to: &Reports,
) -> Result<(), pipewire::Error> {
    use pipewire::{context::ContextRc, types::ObjectType};
    use std::cell::RefCell;
    use std::rc::Rc;

    let context = ContextRc::new(main_loop, None)?;
    let core = context.connect_rc(None)?;
    let weak = main_loop.downgrade();
    let _errors = core
        .add_listener_local()
        .error(move |id, _, res, message| {
            log::info!("privacy: PipeWire object {id}: {message} ({res})");
            if id == pipewire::core::PW_ID_CORE
                && let Some(l) = weak.upgrade()
            {
                l.quit();
            }
        })
        .register();
    let registry = core.get_registry_rc()?;
    let graph = Rc::new(RefCell::new(Graph::default()));

    let report = {
        let graph = graph.clone();
        let tx = to.apps.clone();
        Rc::new(move || {
            let mut g = graph.borrow_mut();
            let now = g.report();
            if now != g.last {
                g.last = now.clone();
                let _ = tx.send(now);
            }
        })
    };
    let report_sound: Rc<dyn Fn()> = {
        let graph = graph.clone();
        let (tx, run) = (to.sound.cloned(), to.run);
        Rc::new(move || {
            let snap = graph.borrow_mut().sound.changed();
            if let (Some(tx), Some(snap)) = (&tx, snap) {
                let _ = tx.send((run, snap));
            }
        })
    };
    let _done = {
        let (graph, report) = (graph.clone(), report_sound.clone());
        core.add_listener_local()
            .done(move |_, seq| {
                let id = graph.borrow_mut().syncs.remove(&seq.seq());
                if let Some(id) = id {
                    graph.borrow_mut().sound.settled(id);
                    report();
                }
            })
            .register()
    };

    let registry_weak = registry.downgrade();
    let _listener = {
        let graph = graph.clone();
        let report_add = report.clone();
        let graph_rm = graph.clone();
        let report_rm = report.clone();
        let report_sound_rm = report_sound.clone();
        let core = core.clone();
        registry
            .add_listener_local()
            .global(move |obj| {
                let Some(props) = obj.props.as_ref() else {
                    return;
                };
                let get = |k: &str| props.get(k).unwrap_or("").to_string();
                match &obj.type_ {
                    ObjectType::Node => {
                        let node = NodeInfo::from_global(|k| props.get(k));
                        let (class, cast) = (node.class.clone(), node.is_cast());
                        graph.borrow_mut().nodes.insert(obj.id, node);
                        if cast {
                            report_add();
                        }
                        let directions = repriseaudio::Direction::of_class(&class);
                        if !directions.is_empty()
                            && let Some(registry) = registry_weak.upgrade()
                        {
                            graph
                                .borrow_mut()
                                .sound
                                .node(obj.id, directions, |k| props.get(k));
                            bind_sound_node(
                                &graph,
                                &registry,
                                &core,
                                obj,
                                directions,
                                &report_sound,
                            );
                        }
                        if (class.starts_with("Stream/Input/Audio")
                            || class.starts_with("Stream/Input/Video"))
                            && let Some(registry) = registry_weak.upgrade()
                            && let Ok(node) = registry.bind::<pipewire::node::Node, _>(obj)
                        {
                            let id = obj.id;
                            let graph2 = graph.clone();
                            let report2 = report_add.clone();
                            let l = node
                                .add_listener_local()
                                .info(move |info| {
                                    let running =
                                        matches!(info.state(), pipewire::node::NodeState::Running);
                                    if let Some(n) = graph2.borrow_mut().nodes.get_mut(&id) {
                                        n.running = running;
                                    }
                                    report2();
                                })
                                .register();
                            graph.borrow_mut().proxies.insert(id, (node, l));
                        }
                    }
                    ObjectType::Client => {
                        graph
                            .borrow_mut()
                            .clients
                            .insert(obj.id, Consumer::of_props(|k| props.get(k)));
                        if let Some(registry) = registry_weak.upgrade()
                            && let Ok(client) = registry.bind::<pipewire::client::Client, _>(obj)
                        {
                            let id = obj.id;
                            let graph2 = graph.clone();
                            let report2 = report_add.clone();
                            let l = client
                                .add_listener_local()
                                .info(move |info| {
                                    let client =
                                        Consumer::of_props(|k| info.props().and_then(|p| p.get(k)));
                                    graph2.borrow_mut().clients.insert(id, client);
                                    report2();
                                })
                                .register();
                            graph.borrow_mut().client_proxies.insert(id, (client, l));
                        }
                        report_add();
                    }
                    ObjectType::Link => {
                        let out = get("link.output.node").parse().unwrap_or(0);
                        let inp = get("link.input.node").parse().unwrap_or(0);
                        graph.borrow_mut().links.insert(obj.id, (out, inp));
                        report_add();
                    }
                    ObjectType::Metadata if props.get("metadata.name") == Some("default") => {
                        if let Some(registry) = registry_weak.upgrade() {
                            bind_defaults(&graph, &registry, obj, &report_sound);
                        }
                    }
                    _ => {}
                }
            })
            .global_remove(move |id| {
                let mut g = graph_rm.borrow_mut();
                g.nodes.remove(&id);
                g.clients.remove(&id);
                g.client_proxies.remove(&id);
                g.links.remove(&id);
                g.proxies.remove(&id);
                g.sound.remove(id);
                if g.defaults.as_ref().is_some_and(|d| d.0 == id) {
                    g.defaults = None;
                    g.sound.metadata(None, None);
                }
                drop(g);
                report_rm();
                report_sound_rm();
            })
            .register()
    };

    main_loop.run();
    // The proxies' listeners hold the graph: dropping them here frees it with this connection.
    let mut g = graph.borrow_mut();
    g.proxies.clear();
    g.client_proxies.clear();
    g.defaults = None;
    Ok(())
}

type Shared = std::rc::Rc<std::cell::RefCell<Graph>>;
type GlobalObject<'a> = pipewire::registry::GlobalObject<&'a pipewire::spa::utils::dict::DictRef>;

/// Bind sink or source `obj` for its info and `Props`, which name it and give its volume. A sync
/// after the subscription marks when a node without `Props` (a `pw_filter`'s) has sent all it has.
fn bind_sound_node(
    graph: &Shared,
    registry: &pipewire::registry::Registry,
    core: &pipewire::core::Core,
    obj: &GlobalObject<'_>,
    directions: &'static [repriseaudio::Direction],
    report: &std::rc::Rc<dyn Fn()>,
) {
    use pipewire::spa::param::ParamType;
    use pipewire::spa::pod::deserialize::PodDeserializer;

    let Ok(node) = registry.bind::<pipewire::node::Node, _>(obj) else {
        return;
    };
    let id = obj.id;
    let (graph_info, report_info) = (graph.clone(), report.clone());
    let (graph_param, report_param) = (graph.clone(), report.clone());
    let l = node
        .add_listener_local()
        .info(move |info| {
            // An info event carries the props only when they changed.
            if info
                .change_mask()
                .contains(pipewire::node::NodeChangeMask::PROPS)
                && let Some(p) = info.props()
            {
                graph_info
                    .borrow_mut()
                    .sound
                    .node(id, directions, |k| p.get(k));
                report_info();
            }
        })
        // An adapter lists its converter's `Props` first, then its follower's; the sound
        // programs read the first.
        .param(move |_, kind, index, _, pod| {
            if kind == ParamType::Props
                && index == 0
                && let Some(pod) = pod
                && let Ok((_, v)) = PodDeserializer::deserialize_any_from(pod.as_bytes())
            {
                graph_param.borrow_mut().sound.props(id, &v);
                report_param();
            }
        })
        .register();
    node.subscribe_params(&[ParamType::Props]);
    let mut g = graph.borrow_mut();
    if let Ok(seq) = core.sync(0) {
        g.syncs.insert(seq.seq(), id);
    }
    g.proxies.insert(id, (node, l));
}

/// Bind the `default` metadata `obj`, whose subject 0 names the default sink and source.
fn bind_defaults(
    graph: &Shared,
    registry: &pipewire::registry::Registry,
    obj: &GlobalObject<'_>,
    report: &std::rc::Rc<dyn Fn()>,
) {
    let Ok(metadata) = registry.bind::<pipewire::metadata::Metadata, _>(obj) else {
        return;
    };
    let (graph2, report) = (graph.clone(), report.clone());
    let l = metadata
        .add_listener_local()
        .property(move |subject, key, _, value| {
            if subject == 0 || (subject == pipewire::constants::ID_ANY && key.is_none()) {
                graph2.borrow_mut().sound.metadata(key, value);
                report();
            }
            0
        })
        .register();
    graph.borrow_mut().defaults = Some((obj.id, metadata, l));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(class: &str, app: &str, running: bool) -> NodeInfo {
        NodeInfo {
            class: class.into(),
            name: String::new(),
            app: app.into(),
            client: 0,
            running,
        }
    }

    type Keys = &'static [(&'static str, &'static str)];

    /// pavucontrol's Input Devices meter on a microphone (PipeWire 1.6, pipewire-pulse); its info
    /// adds `stream.monitor` and `resample.peaks`.
    const METER_GLOBAL: Keys = &[
        ("object.serial", "66"),
        ("factory.id", "7"),
        ("client.id", "59"),
        ("client.api", "pipewire-pulse"),
        ("application.name", "PulseAudio Volume Control"),
        ("node.name", "PulseAudio Volume Control"),
        ("media.class", "Stream/Input/Audio"),
    ];

    /// `pw-record --target testmic`.
    const RECORD_GLOBAL: Keys = &[
        ("object.serial", "83"),
        ("factory.id", "9"),
        ("client.id", "59"),
        ("application.name", "pw-record"),
        ("node.name", "pw-record"),
        ("media.class", "Stream/Input/Audio"),
    ];

    /// A running stream as its registry global describes it.
    fn stream(global: Keys) -> NodeInfo {
        let mut n =
            NodeInfo::from_global(|k| global.iter().find(|(key, _)| *key == k).map(|p| p.1));
        n.running = true;
        n
    }

    #[test]
    fn the_retry_wait_doubles_to_its_cap_and_resets_after_a_lasting_run() {
        let mut b = Backoff::new();
        let quick = Duration::ZERO;
        let waits: Vec<Duration> = (0..4).map(|_| b.after(quick)).collect();
        assert_eq!(waits, [RETRY, RETRY * 2, RETRY * 4, RETRY * 8]);
        while b.after(quick) < RETRY_MAX {}
        assert_eq!(b.after(quick), RETRY_MAX, "the wait stays at its cap");
        assert_eq!(b.after(RETRY_MAX), RETRY, "a lasting run starts over");
    }

    #[test]
    fn an_ended_connection_clears_the_indicators_and_connects_again_until_stopped() {
        let (stop_tx, stop) = std::sync::mpsc::channel();
        let (tx, rx) = std::sync::mpsc::channel();
        let recording = Apps {
            mic: vec!["pw-record".into()],
            ..Apps::default()
        };
        let mut sessions = 0;
        supervise(
            &stop,
            || {
                sessions += 1;
                match sessions {
                    1 => {
                        tx.send(recording.clone()).unwrap();
                        Ok(())
                    }
                    2 => Err("no PipeWire"),
                    _ => {
                        stop_tx.send(()).unwrap();
                        Ok(())
                    }
                }
            },
            || tx.send(Apps::default()).unwrap(),
        );
        assert_eq!(sessions, 3, "a lost and a failed connection are retried");
        let sent: Vec<Apps> = rx.try_iter().collect();
        let clear = Apps::default();
        assert_eq!(sent, [recording, clear.clone(), clear.clone(), clear]);
    }

    /// `pw-record -P '{ stream.monitor = true }'`: a recorder marking its own stream as a meter;
    /// its info adds `stream.monitor` and `resample.peaks` as the meter's does.
    const MARKED_GLOBAL: Keys = &[
        ("object.serial", "84"),
        ("factory.id", "9"),
        ("client.id", "60"),
        ("application.name", "pw-record"),
        ("node.name", "pw-record"),
        ("media.class", "Stream/Input/Audio"),
    ];

    #[test]
    fn every_capture_lights_the_microphone_even_one_marked_as_a_level_meter() {
        let mut g = Graph::default();
        g.nodes.insert(55, node("Audio/Source", "", false));
        g.nodes.insert(62, stream(MARKED_GLOBAL));
        g.links.insert(102, (55, 62));
        assert_eq!(g.recording(), ["pw-record"], "a marked recorder");
        g.nodes.remove(&62);
        g.nodes.insert(60, stream(METER_GLOBAL));
        g.links.insert(100, (55, 60));
        assert_eq!(g.recording(), ["PulseAudio Volume Control"], "a meter");
        g.nodes.insert(61, stream(RECORD_GLOBAL));
        g.links.insert(101, (55, 61));
        assert_eq!(g.recording(), ["PulseAudio Volume Control", "pw-record"]);
    }

    #[test]
    fn mic_capture_counts_and_monitor_capture_does_not() {
        let mut g = Graph::default();
        g.nodes.insert(1, node("Audio/Source", "", false));
        g.nodes.insert(2, node("Audio/Sink", "", false));
        g.nodes
            .insert(10, node("Stream/Input/Audio", "Chromium", true));
        g.nodes.insert(11, node("Stream/Input/Audio", "OBS", true));
        g.links.insert(100, (1, 10));
        g.links.insert(101, (2, 11));
        assert_eq!(g.recording(), vec!["Chromium".to_string()]);
    }

    #[test]
    fn a_stream_fed_by_one_link_per_channel_is_named_once() {
        let mut g = Graph::default();
        g.nodes.insert(1, node("Audio/Source", "", false));
        g.nodes
            .insert(10, node("Stream/Input/Audio", "Chromium", true));
        g.links.insert(100, (1, 10));
        g.links.insert(101, (1, 10));
        assert_eq!(g.recording(), vec!["Chromium".to_string()]);
    }

    #[test]
    fn an_idle_stream_is_skipped() {
        let mut g = Graph::default();
        g.nodes.insert(1, node("Audio/Source/Virtual", "", false));
        g.nodes
            .insert(10, node("Stream/Input/Audio", "Zoom", false));
        g.links.insert(100, (1, 10));
        assert!(g.recording().is_empty());
        g.nodes.get_mut(&10).unwrap().running = true;
        assert_eq!(g.recording(), vec!["Zoom".to_string()]);
    }

    #[test]
    fn a_screencast_consumer_is_named_and_a_camera_consumer_is_not() {
        let mut g = Graph::default();
        let mut cast = node("Video/Source", "", true);
        cast.name = SCREENCAST_NODE.into();
        g.nodes.insert(1, cast);
        g.nodes.insert(2, node("Video/Source", "", true));
        let mut obs = node("Stream/Input/Video", "", false);
        obs.client = 57;
        g.clients.insert(
            57,
            Consumer {
                name: "obs".into(),
                ..Consumer::default()
            },
        );
        g.nodes.insert(10, obs);
        g.nodes
            .insert(11, node("Stream/Input/Video", "Cheese", true));
        g.links.insert(100, (1, 10));
        g.links.insert(101, (2, 11));
        assert_eq!(names(g.sharing()), ["obs"]);
        assert!(g.recording().is_empty());
    }

    #[test]
    fn a_screencast_is_named_by_the_portals_word_on_its_node() {
        let mut g = Graph::default();
        let mut cast = node("Video/Source", "Chromium", true);
        cast.name = SCREENCAST_NODE.into();
        g.nodes.insert(1, cast);
        g.nodes
            .insert(10, node("Stream/Input/Video", "Volume Control", false));
        g.links.insert(100, (1, 10));
        assert_eq!(names(g.sharing()), ["Chromium"]);
    }

    #[test]
    fn a_stop_row_names_no_cast_of_the_recorder_or_the_remote_desktop_server() {
        let mut g = Graph::default();
        for (id, name, app, consumer) in [
            (1, SCREENCAST_NODE, "Brave", "Chromium input"),
            (2, OWN_SCREENCAST_NODE, "", "Screen Recorder"),
            (3, OWN_SCREENCAST_NODE, "Remote Desktop", "Remote Desktop"),
        ] {
            let mut cast = node("Video/Source", app, true);
            cast.name = name.into();
            g.nodes.insert(id, cast);
            g.nodes
                .insert(10 + id, node("Stream/Input/Video", consumer, true));
            g.links.insert(100 + id, (id, 10 + id));
        }
        assert!(g.filming().is_empty(), "no cast is a camera");
        let mut h = crate::harness::Harness::new();
        apps_changed(&mut h.state, g.report());
        assert_eq!(
            h.state.privacy.share_apps,
            ["Brave", "Remote Desktop", "Screen Recorder"],
            "the tooltip names all three"
        );
        let share = Share {
            sharer: Sharer::App(String::new()),
            screen: true,
            window: false,
            control: false,
            direct: false,
        };
        assert_eq!(unnamed_app(&h.state, &[share]).as_deref(), Some("Brave"));
    }

    fn names(consumers: Vec<Consumer>) -> Vec<String> {
        consumers.into_iter().map(|c| c.name).collect()
    }

    #[test]
    fn a_screencast_consumer_brings_its_clients_binary_and_app_id() {
        let mut g = Graph::default();
        let mut cast = node("Video/Source", "", true);
        cast.name = SCREENCAST_NODE.into();
        g.nodes.insert(1, cast);
        let mut firefox = node("Stream/Input/Video", "", false);
        firefox.client = 57;
        g.nodes.insert(10, firefox);
        let info: Keys = &[
            ("application.name", "firefox"),
            ("application.process.binary", "firefox-bin"),
            ("pipewire.access.portal.app_id", "org.mozilla.firefox"),
        ];
        g.clients.insert(
            57,
            Consumer::of_props(|k| info.iter().find(|(key, _)| *key == k).map(|p| p.1)),
        );
        g.links.insert(100, (1, 10));
        assert_eq!(
            g.sharing(),
            [Consumer {
                name: "firefox".into(),
                binary: "firefox-bin".into(),
                app_id: "org.mozilla.firefox".into(),
            }]
        );
    }

    #[test]
    fn a_consumer_is_shown_by_its_desktop_entrys_name() {
        let entry = |file: &str, name: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={file}\n");
            reprisefs::apps::parse_desktop(&text, &format!("{file}.desktop").parse().unwrap())
                .unwrap()
        };
        let entries = [
            entry("firefox", "Firefox"),
            entry("chromium", "Chromium"),
            entry("org.example.Paint", "Paint"),
        ];
        let shown = |name: &str, binary: &str, app_id: &str| {
            Consumer {
                name: name.into(),
                binary: binary.into(),
                app_id: app_id.into(),
            }
            .shown(&entries)
        };
        assert_eq!(shown("firefox", "firefox", ""), "Firefox");
        assert_eq!(shown("Chromium input", "chromium", ""), "Chromium");
        assert_eq!(shown("paint", "paint", "org.example.Paint"), "Paint");
        assert_eq!(shown("pw-cat", "pw-cat", ""), "pw-cat");
        let mut hidden = entry("wine-preloader", "Wine loader");
        hidden.shown = false;
        let entries = [hidden];
        let shown_by = |name: &str, binary: &str| {
            Consumer {
                name: name.into(),
                binary: binary.into(),
                ..Consumer::default()
            }
            .shown(&entries)
        };
        assert_eq!(
            shown_by("Game", "wine-preloader"),
            "Game",
            "a hidden entry does not name a binary"
        );
        assert_eq!(shown_by("wine-preloader", ""), "Wine loader");
        assert_eq!(shown("", "", ""), "An application");
    }

    #[test]
    fn a_running_camera_consumer_is_named_and_a_screencast_one_is_not() {
        let mut g = Graph::default();
        let mut cast = node("Video/Source", "", true);
        cast.name = SCREENCAST_NODE.into();
        g.nodes.insert(1, cast);
        g.nodes.insert(2, node("Video/Source", "", true));
        g.nodes.insert(10, node("Stream/Input/Video", "OBS", true));
        g.nodes
            .insert(11, node("Stream/Input/Video", "Cheese", false));
        g.links.insert(100, (1, 10));
        g.links.insert(101, (2, 11));
        assert!(
            g.filming().is_empty(),
            "a paused camera stream does not film"
        );
        g.nodes.get_mut(&11).unwrap().running = true;
        assert_eq!(g.filming(), vec!["Cheese".to_string()]);
    }

    #[test]
    fn using_labels() {
        let none: [String; 0] = [];
        assert_eq!(
            using_label(&none, true),
            "An application is using your camera"
        );
        assert_eq!(
            using_label(&["Cheese".into()], true),
            "Cheese is using your camera"
        );
        assert_eq!(
            using_label(&["Cheese".into(), "Firefox".into(), "obs".into()], false),
            "Cheese, Firefox and obs are using your microphone"
        );
    }

    #[test]
    fn share_labels() {
        let none: [String; 0] = [];
        assert_eq!(
            share_label(&none, true, false),
            "Your screen is being shared"
        );
        assert_eq!(
            share_label(&none, true, true),
            "Your screen and a window are being shared"
        );
        assert_eq!(
            share_label(&["Chromium".into()], false, true),
            "Chromium is sharing a window"
        );
        assert_eq!(
            share_label(&["Chromium".into(), "obs".into()], true, true),
            "Chromium and obs are sharing your screen and a window"
        );
    }

    #[test]
    fn the_tooltip_names_an_app_only_with_what_it_shares_beside_a_capture_without_the_portal() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 20, 20);
        let mut brave = h.connect_app_capture(SIZE, "");
        let cast = brave.window_session(&mut h);
        let brave_only = Apps {
            share: vec![Consumer {
                name: "Brave".into(),
                ..Consumer::default()
            }],
            ..Apps::default()
        };
        apps_changed(&mut h.state, brave_only);
        assert_eq!(sharing_tip(&h.state), "Brave is sharing a window");
        let mut recorder = h.connect_capture(SIZE);
        for _ in 0..2 {
            recorder.wlr_shot(&mut h);
            h.run_for(40);
        }
        assert_eq!(
            sharing_tip(&h.state),
            "Brave is sharing a window\nAn application is sharing your screen"
        );
        brave.ext_end(&mut h, cast);
        assert_eq!(
            sharing_tip(&h.state),
            "Your screen is being shared",
            "Brave's stream has not gone yet"
        );
    }

    const SIZE: (i32, i32) = (64, 48);

    fn capturing() -> crate::harness::Harness {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        h
    }

    fn note(id: u32) -> crate::tray::Notification {
        let mut n = crate::tray::Notification::new(id, format!("n{id}"), "x".into());
        n.app = "Mail".into();
        n.key = "Mail".into();
        n
    }

    #[test]
    fn screenshots_back_to_back_are_not_sharing_and_balloons_still_show() {
        let mut h = capturing();
        for _ in 0..3 {
            h.connect_capture(SIZE).wlr_shot(&mut h);
            let mut c = h.connect_capture(SIZE);
            let mut s = c.ext_session(&mut h);
            c.ext_frame(&mut h, &mut s);
            c.ext_end(&mut h, s);
        }
        assert!(!h.state.privacy.sharing_shown(), "no sharing");
        assert!(
            h.state.privacy.dot_shown(),
            "each one shows the dot for a moment"
        );
        assert!(crate::captureborder::ongoing(&h.state).is_empty());
        crate::notifyview::show(&mut h.state, note(1));
        assert!(crate::notifyview::balloon_up(&h.state), "the balloon shows");
    }

    #[test]
    fn a_session_asking_for_frames_is_sharing_and_its_held_balloons_show_once_it_ends() {
        let mut h = capturing();
        let mut c = h.connect_capture(SIZE);
        let mut s = c.ext_session(&mut h);
        c.ext_frame(&mut h, &mut s);
        assert!(
            !h.state.privacy.sharing_shown(),
            "one frame is a screenshot"
        );
        c.ext_frame(&mut h, &mut s);
        assert!(h.state.privacy.sharing_shown(), "the second frame shares");
        assert_eq!(sharing_tip(&h.state), "Your screen is being shared");
        crate::notifyview::show(&mut h.state, note(1));
        assert!(
            !crate::notifyview::balloon_up(&h.state),
            "held while shared"
        );
        let before = std::time::Instant::now();
        c.ext_end(&mut h, s);
        let after = std::time::Instant::now();
        dot_goes_hold_after(&mut h, (before, after));
        assert!(
            crate::notifyview::balloon_up(&h.state),
            "the held balloon shows once sharing ends"
        );
    }

    #[test]
    fn one_client_copying_frames_in_a_row_is_sharing() {
        let mut h = capturing();
        let mut c = h.connect_capture(SIZE);
        c.wlr_shot(&mut h);
        assert!(!h.state.privacy.sharing_shown());
        c.wlr_shot(&mut h);
        assert!(h.state.privacy.sharing_shown(), "a recording");
        assert_eq!(crate::captureborder::ongoing(&h.state).len(), 1);
        crate::notifyview::show(&mut h.state, note(1));
        assert!(
            !crate::notifyview::balloon_up(&h.state),
            "held while recorded"
        );
        assert_eq!(h.state.notify.log.held.len(), 1);
    }

    /// A screen cast with a balloon held under its dot, ended: the instants just before and
    /// after it ended.
    fn cast_with_held_balloon(
        h: &mut crate::harness::Harness,
    ) -> (std::time::Instant, std::time::Instant) {
        let mut c = h.connect_capture(SIZE);
        let mut s = c.ext_session(h);
        c.ext_frame(h, &mut s);
        c.ext_frame(h, &mut s);
        crate::notifyview::show(&mut h.state, note(1));
        assert!(
            !crate::notifyview::balloon_up(&h.state),
            "held while shared"
        );
        let before = std::time::Instant::now();
        c.ext_end(h, s);
        (before, std::time::Instant::now())
    }

    /// A screenshot through a one-frame ext session, as grim and the portal take it, and one
    /// through wlr-screencopy.
    fn screenshot(h: &mut crate::harness::Harness) {
        let mut c = h.connect_capture(SIZE);
        let mut s = c.ext_session(h);
        c.ext_frame(h, &mut s);
        c.ext_end(h, s);
        c.wlr_shot(h);
    }

    /// Turns of the loop until `HOLD` times `holds` after `from`.
    fn run_until(h: &mut crate::harness::Harness, from: std::time::Instant, holds: f32) {
        let left =
            (from + HOLD.mul_f32(holds)).saturating_duration_since(std::time::Instant::now());
        h.run_for(left.as_millis() as u64);
    }

    /// Turns of the loop until the sharing dot goes, its last capture having ended between
    /// `before` and `after`. A stalled turn can overshoot any sample time, so every turn checks
    /// that the dot is never gone before `HOLD` past `before` and goes within 3 s past `HOLD`,
    /// which no stall reaches; the hold must have run from that end.
    fn dot_goes_hold_after(
        h: &mut crate::harness::Harness,
        (before, after): (std::time::Instant, std::time::Instant),
    ) {
        let late = after + HOLD + std::time::Duration::from_secs(3);
        h.until("the dot goes", |s| {
            let now = std::time::Instant::now();
            let gone = !s.privacy.sharing_shown();
            assert!(!gone || now >= before + HOLD, "the dot lingers HOLD");
            assert!(gone || now < late, "the dot goes within 3 s past HOLD");
            gone
        });
        let from = h.state.privacy.live_at.expect("a live capture was seen");
        assert!(
            (before..=after).contains(&from),
            "the dot goes HOLD after the capture ends"
        );
    }

    #[test]
    fn only_a_casts_first_frame_is_counted_as_a_still() {
        let mut h = capturing();
        let mut c = h.connect_capture(SIZE);
        let mut s = c.ext_session(&mut h);
        for _ in 0..4 {
            c.ext_frame(&mut h, &mut s);
        }
        assert!(h.state.privacy.sharing_shown());
        assert_eq!(
            h.state.privacy.still, None,
            "the cast lights only the sharing dot"
        );
        assert_eq!(h.state.privacy.takers.len(), 1);
        c.ext_end(&mut h, s);
    }

    #[test]
    fn a_screenshot_during_the_linger_does_not_extend_it() {
        let mut h = capturing();
        let ended = cast_with_held_balloon(&mut h);
        run_until(&mut h, ended.1, 0.4);
        screenshot(&mut h);
        dot_goes_hold_after(&mut h, ended);
        assert!(
            crate::notifyview::balloon_up(&h.state),
            "the held balloon shows once the dot goes"
        );
    }

    #[test]
    fn a_wlr_recordings_frames_past_its_second_look_up_no_taker() {
        let mut h = capturing();
        let mut c = h.connect_capture(SIZE);
        TAKERS_READ.set(0);
        for _ in 0..6 {
            c.wlr_shot(&mut h);
            h.run_for(40);
        }
        assert!(h.state.privacy.sharing_shown(), "a recording");
        assert_eq!(TAKERS_READ.get(), 2, "the first two frames make it one");
    }

    #[test]
    fn a_wlr_recording_that_stops_loses_the_dot_5_s_after_its_last_frame() {
        let mut h = capturing();
        let mut c = h.connect_capture(SIZE);
        for _ in 0..3 {
            c.wlr_shot(&mut h);
            h.run_for(40);
        }
        let before = std::time::Instant::now();
        c.wlr_shot(&mut h);
        let after = std::time::Instant::now();
        assert!(h.state.privacy.sharing_shown(), "a recording");
        dot_goes_hold_after(&mut h, (before, after));
    }

    fn dot(h: &crate::harness::Harness) -> Option<String> {
        use crate::tray::builtin::{Builtin, label, shown};
        (shown(&h.state).contains(&Builtin::Sharing))
            .then(|| label(&h.state, Builtin::Sharing).unwrap())
    }

    #[test]
    fn a_single_screenshot_shows_no_dot() {
        let mut h = capturing();
        let mut c = h.connect_capture(SIZE);
        c.wlr_shot(&mut h);
        assert_eq!(dot(&h), None, "one wlr still");
        h.run_for(STILL_HOLD.mul_f32(1.2).as_millis() as u64);
        let mut s = c.ext_session(&mut h);
        c.ext_frame(&mut h, &mut s);
        c.ext_end(&mut h, s);
        assert_eq!(dot(&h), None, "one ext still, after the last one's hold");
    }

    /// A running `cat`, past the exec that names its executable.
    fn running_cat() -> std::process::Child {
        use std::io::{BufRead, Write};
        use std::process::Stdio;
        let mut c = std::process::Command::new("cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // spawn can return before /proc/<pid>/exe names the new image; the echo means it does.
        c.stdin.as_mut().unwrap().write_all(b"up\n").unwrap();
        let mut echo = String::new();
        std::io::BufReader::new(c.stdout.as_mut().unwrap())
            .read_line(&mut echo)
            .unwrap();
        assert_eq!(echo, "up\n");
        c
    }

    /// A client that connected as the running process `pid`.
    fn sandbox_of(pid: u32) -> crate::sandbox::ClientSandbox {
        crate::sandbox::ClientSandbox {
            pid: Some(pid as i32),
            pidfd: Some(reprisebus::pidfd::open(pid).unwrap()),
            ..Default::default()
        }
    }

    #[test]
    fn two_runs_of_one_program_are_one_taker() {
        let (mut a, mut b) = (running_cat(), running_cat());
        let (sa, sb) = (sandbox_of(a.id()), sandbox_of(b.id()));
        let me = std::process::id();
        assert_eq!(
            Taker::of(&sa),
            Taker::of(&sb),
            "a shell loop of one-shot tools"
        );
        assert_ne!(Taker::of(&sa), Taker::of(&sandbox_of(me)));
        for c in [&mut a, &mut b] {
            let _ = c.kill();
            let _ = c.wait();
        }
        assert_eq!(
            Taker::of(&sa),
            Some(Taker::Pid(a.id() as i32)),
            "a process gone"
        );
    }

    #[test]
    fn a_taker_whose_process_exited_is_its_pid_whatever_now_runs_under_it() {
        let mut gone = running_cat();
        let held = reprisebus::pidfd::open(gone.id()).unwrap();
        let _ = gone.kill();
        let _ = gone.wait();
        let mut other = running_cat();
        let sandbox = crate::sandbox::ClientSandbox {
            pid: Some(other.id() as i32),
            pidfd: Some(held),
            ..Default::default()
        };
        let taker = Taker::of(&sandbox);
        let _ = other.kill();
        let _ = other.wait();
        assert_eq!(taker, Some(Taker::Pid(other.id() as i32)));
    }

    #[test]
    fn screenshots_in_a_loop_show_the_dot_from_the_second() {
        let mut h = capturing();
        h.connect_capture(SIZE).wlr_shot(&mut h);
        assert_eq!(dot(&h), None, "the first still");
        for _ in 0..3 {
            h.run_for(STILL_HOLD.mul_f32(0.6).as_millis() as u64);
            h.connect_capture(SIZE).wlr_shot(&mut h);
            assert_eq!(
                dot(&h).as_deref(),
                Some("Your screen was captured"),
                "each still after the first, from one process"
            );
        }
        assert!(
            !h.state.privacy.sharing_shown(),
            "balloons don't wait for it"
        );
        let last = std::time::Instant::now();
        let left =
            (last + STILL_HOLD.mul_f32(1.3)).saturating_duration_since(std::time::Instant::now());
        h.run_for(left.as_millis() as u64);
        assert_eq!(dot(&h), None, "the dot goes once they stop");
    }

    #[test]
    fn an_apps_sender_shows_the_dot_naming_the_app_while_it_has_a_device() {
        use crate::inputproto::DEVICE_KEYBOARD;
        let mut h = capturing();
        let peer = h.ei_keyboard_as(
            crate::eis::Kind::Sender,
            false,
            DEVICE_KEYBOARD,
            "org.example.Remote",
        );
        assert_eq!(
            dot(&h).as_deref(),
            Some("org.example.Remote is controlling this computer")
        );
        assert!(
            !h.state.privacy.sharing_shown(),
            "balloons don't wait for it"
        );
        h.ei_close(peer);
        assert!(dot(&h).is_some(), "it lingers as a share's does");
        h.run_for(HOLD.mul_f32(1.5).as_millis() as u64);
        assert_eq!(dot(&h), None);
    }

    #[test]
    fn an_apps_keys_object_shows_the_dot_while_it_lives() {
        let mut h = capturing();
        let keys = h.state.keys_create(Some(String::new()));
        assert_eq!(
            dot(&h).as_deref(),
            Some("An application is controlling this computer")
        );
        h.state.keys_destroy(keys);
        h.run_for(HOLD.mul_f32(1.5).as_millis() as u64);
        assert_eq!(dot(&h), None);
    }

    #[test]
    fn the_remote_desktop_servers_input_shows_no_dot() {
        let mut h = capturing();
        let _peer = h.ei_remote_session();
        let _keys = h.state.keys_create(None);
        assert_eq!(dot(&h), None);
    }

    #[test]
    fn only_an_older_portals_create_keys_counts_as_an_apps() {
        let mut h = capturing();
        let mut portal = h.connect_portal();
        let server = portal.create_keys(10);
        h.roundtrip(&mut portal);
        assert_eq!(dot(&h), None, "a v10 create_keys is the server's");
        let old = portal.create_keys(9);
        h.roundtrip(&mut portal);
        assert_eq!(
            dot(&h).as_deref(),
            Some("An application is controlling this computer")
        );
        let app = portal.create_app_keys("org.example.Remote");
        h.roundtrip(&mut portal);
        assert_eq!(
            dot(&h).as_deref(),
            Some("An application and org.example.Remote are controlling this computer")
        );
        for k in [server, old, app] {
            k.destroy();
        }
        h.roundtrip(&mut portal);
        h.run_for(HOLD.mul_f32(1.5).as_millis() as u64);
        assert_eq!(dot(&h), None);
    }

    #[test]
    fn a_shared_screen_and_a_controlling_app_share_the_tooltip() {
        let mut h = capturing();
        let mut c = h.connect_capture(SIZE);
        let mut s = c.ext_session(&mut h);
        c.ext_frame(&mut h, &mut s);
        c.ext_frame(&mut h, &mut s);
        let _keys = h.state.keys_create(Some("org.example.Remote".into()));
        assert_eq!(
            dot(&h).as_deref(),
            Some("Your screen is being shared\norg.example.Remote is controlling this computer")
        );
    }

    #[test]
    fn screenshots_every_few_seconds_after_a_cast_do_not_hold_balloons() {
        let mut h = capturing();
        let (_, ended) = cast_with_held_balloon(&mut h);
        for k in 1..=5 {
            run_until(&mut h, ended, 0.4 * k as f32);
            screenshot(&mut h);
        }
        assert!(!h.state.privacy.sharing_shown(), "no sharing");
        assert!(crate::notifyview::balloon_up(&h.state), "the balloon shows");
    }
}
