//! Whether a toplevel takes the keyboard when it first maps ([`takes_focus`]); docs/security.md,
//! "Focus", lists the cases. Any other window maps behind the focused one, so a background program
//! cannot pop up mid-typing and read the keys.
//!
//! A window shown again within 0.5 s of hiding keeps the keyboard and its stacking place while the
//! keyboard is still on the window it fell to and the user only typed into that window since
//! (`LastFrame::keeps_focus`), and a prompt keeps its input guard. So does a main window that is
//! made again in its place ([`Departure::made_again_by`]), but it is placed as a new one: frame,
//! maximized and fullscreen state stay behind. A box leaves no departure, since it closes once
//! answered: the program's next box follows the handover ([`Handover`]).

use crate::window::WindowId;
use reprisebus::mutex::lock;
use reprisebus::procfile;
use reprisefs::apps::DesktopId;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a launch lets its program's first window take focus. Matches
/// an activation token's lifetime (`activation::TOKEN_LIFETIME`).
pub const LAUNCH_GRACE: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    /// None until a process of the start runs, and for one the program's running copy took over
    /// D-Bus.
    pub pid: Option<i32>,
    pub at: Instant,
    /// The user's turn count (`activation::Turns`) when Reprise started or asked `pid`, or as they
    /// last used its password box ([`renew`]); its windows take the launch only while it stands.
    pub turns: u64,
    /// The connector of the screen the start was made on; its windows open there.
    pub output: Option<String>,
    /// The activation token the start was handed. An X11 window that presents it as its startup
    /// id is the start's, whatever its process descends from.
    pub token: Option<String>,
    /// The unit of the app scope Reprise put it in. A program whose launcher detached it and ended
    /// has neither its parent nor its session, but connects from there.
    pub scope: Option<String>,
    /// The desktop entry the user started, and [`crate::activation::Turns::acts`] then: a window
    /// of the program's running copy may take the launch ([`take_app_start`]).
    pub app: Option<(DesktopId, u64)>,
    /// What a command typed in the terminal in front runs, once it connected, and
    /// [`crate::activation::Turns::inputs`] then ([`command_waits`]).
    pub typed: Option<(ProgramFile, u64)>,
    /// Its window closed or hid with the keyboard ([`give_back`]).
    pub closed: bool,
}

/// Every launch still within `LAUNCH_GRACE` that has not mapped a window.
/// A static rather than a `Server` field so `spawn` can record into it.
static LAUNCHES: Mutex<Vec<Launch>> = Mutex::new(Vec::new());

#[cfg(test)]
thread_local! {
    /// The processes this test thread recorded, as the tests share [`LAUNCHES`].
    static TEST_STARTS: std::cell::RefCell<Vec<i32>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Records `pid`, a process Reprise just started, or a running one it asked to act (a tray click,
/// a notification action, a search result), at the user's turn count `turns` ([`Launch::turns`]).
pub fn grant(pid: i32, turns: u64) {
    grant_on(pid, turns, None, None, None);
}

/// [`grant`] for a start made on the screen with connector `output`, handed `token`, in the app
/// scope `scope`.
pub fn grant_on(
    pid: i32,
    turns: u64,
    output: Option<String>,
    token: Option<String>,
    scope: Option<String>,
) {
    if pid <= 0 {
        return;
    }
    #[cfg(test)]
    TEST_STARTS.with_borrow_mut(|v| v.push(pid));
    let mut v = lock(&LAUNCHES);
    let (pid, now) = (Some(pid), Instant::now());
    v.retain(|l| now.duration_since(l.at) < LAUNCH_GRACE && !(l.closed && l.pid == pid));
    let noted = v.iter().position(|l| l.pid.is_none() && l.token.is_some() && l.token == token);
    let app = noted.and_then(|i| v.remove(i).app);
    v.push(Launch { pid, at: now, turns, output, token, scope, app, typed: None, closed: false });
}

/// Records `launch`, the user's start of desktop entry `app`, before a process runs for it: the
/// program may hand it to its running copy, over D-Bus or by its own means.
pub fn app_started(app: DesktopId, launch: &crate::spawn::Launch, acts: u64) {
    let mut v = lock(&LAUNCHES);
    v.retain(|l| l.at.elapsed() < LAUNCH_GRACE);
    v.push(Launch {
        pid: None,
        at: Instant::now(),
        turns: launch.turns,
        output: launch.output.clone(),
        token: launch.token.clone(),
        scope: None,
        app: Some((app, acts)),
        typed: None,
        closed: false,
    });
}

/// How long a window comes up for a command typed in a terminal, from its start or connection, and
/// for a background `ssh`, from the Enter.
pub const COMMAND_GRACE: Duration = Duration::from_secs(10);

/// Records that a command typed in the terminal in front connected, at the user's input count
/// `inputs`: it may hand what it was asked to a running copy.
pub fn command_connected(file: ProgramFile, turns: u64, inputs: u64) {
    let typed = Some((file, inputs));
    let mut v = lock(&LAUNCHES);
    v.retain(|l| l.at.elapsed() < LAUNCH_GRACE && l.typed != typed);
    v.push(Launch {
        pid: None,
        at: Instant::now(),
        turns,
        output: None,
        token: None,
        scope: None,
        app: None,
        typed,
        closed: false,
    });
}

/// Whether such a command that runs `file` connected within [`COMMAND_GRACE`], with no input since.
pub fn command_waits(file: &ProgramFile, inputs: u64) -> bool {
    (lock(&LAUNCHES).iter()).any(|l| {
        let same = l.typed.as_ref().is_some_and(|(f, n)| f == file && *n == inputs);
        same && l.at.elapsed() < COMMAND_GRACE
    })
}

/// Whose window comes up for a command typed in a terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typed {
    Itself,
    RunningCopy(ProgramFile),
}

impl Typed {
    /// A running copy brings up one window for one command.
    pub fn came_up(self) {
        if let Typed::RunningCopy(file) = self {
            lock(&LAUNCHES).retain(|l| l.typed.as_ref().is_none_or(|(f, _)| *f != file));
        }
    }
}

impl Launch {
    /// Whether it started the process of `lineage` in `session`, or `mark` is its token or its
    /// scope (`State::start_mark`).
    fn names(&self, lineage: &[i32], session: Option<i32>, mark: Option<&str>) -> bool {
        // Every start leads a session, which outlives a process between.
        self.pid.is_some_and(|pid| lineage.contains(&pid) || session == Some(pid))
            || mark.is_some_and(|m| self.names_token(m) || self.scope.as_deref() == Some(m))
    }

    fn starts(&self, app: &DesktopId) -> bool {
        self.app.as_ref().is_some_and(|(a, _)| a == app)
    }

    /// Whether the session made it on its own, not the user.
    pub fn at_login(&self) -> bool {
        self.turns == crate::activation::LOGIN_TURNS
    }

    /// This launch, left for the next window of the process of `lineage`: one that took it by its
    /// startup id alone is the only one to present that id.
    pub fn left_by(self, lineage: &[i32], session: Option<i32>) -> Launch {
        let pid = (lineage.first()).filter(|_| !self.names(lineage, session, None));
        Launch { pid: pid.copied().or(self.pid), ..self }
    }

    pub fn names_token(&self, token: &str) -> bool {
        self.token.as_deref() == Some(token)
    }

    /// Whether it names `token` within `LAUNCH_GRACE`.
    pub fn token_live(&self, token: &str) -> bool {
        self.names_token(token) && self.at.elapsed() < LAUNCH_GRACE
    }
}

/// Whether a launch still within `LAUNCH_GRACE` waits for the window that presents `token`.
pub fn recorded_token(token: &str) -> bool {
    lock(&LAUNCHES).iter().any(|l| l.token_live(token))
}

/// Whether a start in an app scope still waits for its window.
pub fn scoped_start_waits() -> bool {
    lock(&LAUNCHES).iter().any(|l| l.scope.is_some() && l.at.elapsed() < LAUNCH_GRACE)
}

/// Takes the launch that [`Launch::names`] the window. One the user turned away from since is
/// dropped instead, so no later window of its program takes it.
pub fn take_launch(
    launches: &mut Vec<Launch>,
    lineage: &[i32],
    session: Option<i32>,
    mark: Option<&str>,
    turns: u64,
    now: Instant,
) -> Option<Launch> {
    let named = |l: &Launch| l.names(lineage, session, mark);
    let refused = |l: &Launch| named(l) && l.turns != turns;
    launches.retain(|l| now.duration_since(l.at) < LAUNCH_GRACE && !refused(l));
    let i = launches.iter().position(named)?;
    Some(launches.remove(i))
}

/// The screen connector of the launch still within `LAUNCH_GRACE` that `lineage`, `session` or
/// `mark` names, whatever the user turned to since: a window opens where it was started.
pub fn launch_output(lineage: &[i32], session: Option<i32>, mark: Option<&str>) -> Option<String> {
    let now = Instant::now();
    (lock(&LAUNCHES).iter().rev())
        .filter(|l| now.duration_since(l.at) < LAUNCH_GRACE)
        .find(|l| l.names(lineage, session, mark))
        .and_then(|l| l.output.clone())
}

/// The screen connector of the newest start of `app` still within `LAUNCH_GRACE`, whatever the
/// user turned to since.
pub fn app_start_output(app: &DesktopId) -> Option<String> {
    (lock(&LAUNCHES).iter().rev())
        .find(|l| l.starts(app) && l.at.elapsed() < LAUNCH_GRACE)
        .and_then(|l| l.output.clone())
}

/// Uses up a start of `app` that the user made no input since, for a window that no start names by
/// its process. An older one no longer opens the program's windows on its screen.
pub fn take_app_start(app: &DesktopId, turns: u64, inputs: u64) -> bool {
    let mut v = lock(&LAUNCHES);
    let counts = |l: &Launch| {
        let still = l.app.as_ref().is_some_and(|(a, acts)| a == app && *acts == inputs);
        still && l.turns == turns && l.at.elapsed() < LAUNCH_GRACE
    };
    let taken = v.iter().position(counts).map(|i| v.remove(i)).is_some();
    v.iter_mut().filter(|l| !counts(l) && l.starts(app)).for_each(|l| l.app = None);
    taken
}

/// Moves the starts of `app` past their grace.
#[cfg(test)]
pub fn age_app_start(app: &DesktopId) {
    age_starts(|l| l.starts(app), LAUNCH_GRACE);
}

#[cfg(test)]
pub fn age_starts(which: impl Fn(&Launch) -> bool, by: Duration) {
    (lock(&LAUNCHES).iter_mut()).filter(|l| which(l)).for_each(|l| l.at -= by);
}

pub fn take_recorded_launch(
    lineage: &[i32],
    session: Option<i32>,
    mark: Option<&str>,
    turns: u64,
) -> Option<Launch> {
    let mut v = lock(&LAUNCHES);
    take_launch(&mut v, lineage, session, mark, turns, Instant::now())
}

/// The launch [`take_recorded_launch`] would take for a window without a mark, left in place.
pub fn peek_launch(lineage: &[i32], session: Option<i32>, turns: u64) -> Option<Launch> {
    let now = Instant::now();
    (lock(&LAUNCHES).iter())
        .filter(|l| l.turns == turns && now.duration_since(l.at) < LAUNCH_GRACE)
        .find(|l| l.names(lineage, session, None))
        .cloned()
}

/// The launch of process `pid`, left in place for its own window, while it still counts at turn
/// count `turns`.
pub fn waiting_launch(pid: i32, turns: u64) -> Option<Launch> {
    let now = Instant::now();
    (lock(&LAUNCHES).iter())
        .find(|l| l.pid == Some(pid) && l.turns == turns && now.duration_since(l.at) < LAUNCH_GRACE)
        .cloned()
}

/// The launches of process `asker`, which asks for a password, or all for None, last anew at turn
/// count `turns`, unless the user had turned from them by count `was`.
pub fn renew(asker: Option<i32>, was: u64, turns: u64) {
    let now = Instant::now();
    let asker = asker.map(lineage);
    let asks = |l: &Launch| match &asker {
        Some((chain, sid)) => l.names(chain, *sid, None),
        #[cfg(not(test))]
        None => true,
        #[cfg(test)]
        None => TEST_STARTS.with_borrow(|v| l.pid.is_some_and(|p| v.contains(&p))),
    };
    (lock(&LAUNCHES).iter_mut())
        .filter(|l| l.turns == was && now.duration_since(l.at) < LAUNCH_GRACE)
        .filter(|l| !l.at_login() && asks(l))
        .for_each(|l| (l.turns, l.at) = (turns, now));
}

/// Hand a taken launch back at turn count `turns`, keeping its time: its window withdrew while it
/// still had the focus, so every turn since went to its program or to Reprise. The program's next
/// window (after a toolkit's first map, a splash, a chooser) takes the focus in its place.
pub fn give_back(launch: Launch, turns: u64) {
    let mut v = lock(&LAUNCHES);
    if Instant::now().duration_since(launch.at) < LAUNCH_GRACE {
        v.push(Launch { turns, app: None, ..launch });
    }
}

/// How long after a window leaves with the keyboard a window of its program maps with it in its
/// place: the next box, or the main window that its start box opens (Inkscape needs over 2 s).
pub const HANDOVER: Duration = Duration::from_secs(5);

/// How long after the user's last press or key a prompt for a program elsewhere opens without the
/// keyboard.
pub const JUST_TYPED: Duration = Duration::from_secs(10);

/// How long after a close asked from outside a window (`State::note_close_asked`) a window of
/// its program maps with the keyboard: the save prompt it answers with.
pub const CLOSE_ANSWER: Duration = Duration::from_secs(5);

/// Whose next window may take the keyboard from `heir`, which has it meanwhile: the program
/// `client`, or any in Wine after a click on a tray icon that Wine draws.
#[derive(Clone, Debug)]
pub struct Handover {
    pub client: usize,
    /// The app scope of the start through Wine that X11 process `client` runs in. Every X11
    /// process there counts as `client`: an installer starts the program it installed as another.
    pub wine: Option<std::path::PathBuf>,
    pub heir: Option<crate::window::WindowId>,
    pub turns: u64,
    /// The user's input count then, where any input since ends it, a turn or not.
    pub inputs: Option<u64>,
    pub at: Instant,
    pub within: Duration,
}

impl Handover {
    /// Whether a window of `client` mapping at `now` takes the keyboard: within `within`, with the
    /// keyboard still on the heir (`focused`) and `turns` where they stood, so a window the user
    /// turned to since keeps it.
    pub fn hands_to(
        &self,
        client: Option<usize>,
        focused: Option<crate::window::WindowId>,
        turns: &crate::activation::Turns,
        now: Instant,
    ) -> bool {
        client == Some(self.client)
            && focused == self.heir
            && turns.count() == self.turns
            && self.inputs.is_none_or(|n| n == turns.inputs())
            && !self.lapsed(now)
    }

    pub fn lapsed(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.at) >= self.within
    }
}

/// Who draws a window, to know it when its program makes it again ([`Departure::made_again_by`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawer {
    /// Its Wayland connection (`focus::client_key`).
    Wayland(usize),
    /// Its X window and the process X-Resource names, since every X11 window shares Xwayland's
    /// connection.
    X11 { xid: u32, pid: Option<i32> },
}

/// A managed window that hid or went while shown, for the window its program makes in its place
/// within the flicker time ([`take_heir`]).
#[derive(Clone, Debug)]
pub struct Departure {
    pub window: WindowId,
    pub drawer: Drawer,
    pub app_id: String,
    pub title: String,
    pub frame: crate::window::LastFrame,
}

impl Departure {
    /// Whether a window `drawer` draws, with `app_id` and `title`, is this one made again: from
    /// the same Wayland connection with the same app id and title, or from the same X11 process
    /// under the same class, in the same X window or with the same title. Where X-Resource names
    /// neither process, the same X window of the same class.
    pub fn made_again_by(&self, drawer: Drawer, app_id: &str, title: &str) -> bool {
        let class = self.app_id == app_id;
        let titled = self.title == title;
        match (self.drawer, drawer) {
            (Drawer::Wayland(a), Drawer::Wayland(b)) => a == b && class && titled,
            (Drawer::X11 { xid: a, pid: pa }, Drawer::X11 { xid: b, pid: pb }) => match (pa, pb) {
                (Some(pa), Some(pb)) => pa == pb && class && (a == b || titled),
                (None, None) => a == b && class,
                _ => false,
            },
            _ => false,
        }
    }
}

/// The most departures kept; the oldest goes first.
const DEPARTURES: usize = 16;

/// Adds `d` to `departures`, dropping those past the flicker time, an older one of its window,
/// and the oldest past [`DEPARTURES`].
pub fn depart(departures: &mut Vec<Departure>, d: Departure) {
    departures.retain(|x| x.frame.flicker() && x.window != d.window);
    departures.push(d);
    let over = departures.len().saturating_sub(DEPARTURES);
    departures.drain(..over);
}

/// Drops the departures past the flicker time and takes the newest one window `drawer` draws
/// with `app_id` and `title` makes again, so each departure has one heir.
pub fn take_heir(
    departures: &mut Vec<Departure>,
    drawer: Drawer,
    app_id: &str,
    title: &str,
) -> Option<Departure> {
    departures.retain(|d| d.frame.flicker());
    let i = (departures.iter()).rposition(|d| d.made_again_by(drawer, app_id, title))?;
    Some(departures.remove(i))
}

#[derive(Clone, Debug, Default)]
pub struct Arrival<'a> {
    pub activated: bool,
    /// Its Wayland connection by address; `None` for an X11 window, whose
    /// connection is Xwayland's and shared by every X11 program.
    pub client: Option<usize>,
    pub lineage: &'a [i32],
    /// The session its process is in. A program that double-forks its children (a file manager
    /// opening a file) leaves them under init but in its own session.
    pub session: Option<i32>,
    pub launched: bool,
    /// A prompt another program or device asked for ([`is_prompt_window`], [`runs_prompter`]).
    pub prompt: bool,
    /// Its program's window left with the keyboard, or a drag was dropped on its program, a
    /// moment ago ([`Handover::hands_to`]).
    pub handed: bool,
    /// A sticky note ([`NOTE_APP_ID`]): a launch alone does not focus it.
    pub note: bool,
    /// It has a parent toplevel: a box of its program's.
    pub parented: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Holder {
    pub client: Option<usize>,
    pub pid: Option<i32>,
    /// The focused window owns the new one, up its owner chain: a dialog another program draws for
    /// it, as a portal's print dialog is made the child of its caller through xdg-foreign.
    pub owns: bool,
}

/// Whether a toplevel mapping while `focused` holds the keyboard takes it. `None` means no window
/// has focus. A program owns the focused window when it shares its Wayland connection, or its
/// process is the focused one's, descends from it or sits in the session it leads (a dialog, a
/// second window, a program it started). A window the focused one owns takes it too, whichever
/// program draws it. A sticky note takes it only by the user's act: a token (its own note's + asks
/// one on the click); a note its program shows unasked (an autostart restoring it, kept notes read
/// late) maps behind. A box of a note takes it from the focused program.
pub fn takes_focus(new: &Arrival, focused: Option<Holder>) -> bool {
    let by_hand = new.activated || new.handed;
    let Some(f) = focused else {
        return by_hand || !new.note;
    };
    let same_client = new.client.is_some() && new.client == f.client;
    let descends = holds_focus(new.lineage, new.session, Some(f));
    let from_program = (same_client || descends) && (!new.note || new.parented);
    by_hand || from_program || f.owns || !new.note && (new.launched || new.prompt)
}

/// Whether the process `lineage` and `session` describe is the program `focused` holds the
/// keyboard for: its process, one descending from it or one in the session it leads.
pub fn holds_focus(lineage: &[i32], session: Option<i32>, focused: Option<Holder>) -> bool {
    (focused.and_then(|f| f.pid)).is_some_and(|p| lineage.contains(&p) || session == Some(p))
}

/// The keyboard's holder: Reprise itself (`reprise`: a dialog or the
/// taskbar has it), owning no program's window, else `window`.
pub fn holder(reprise: bool, window: Option<Holder>) -> Option<Holder> {
    if reprise { Some(Holder::default()) } else { window }
}

/// Whether a minimized window its client restores takes the keyboard: outside the lock, on the
/// shown desktop (`here`), from no holder or a window of its own process `pid`.
pub fn takes_focus_on_restore(
    locked: bool,
    here: bool,
    pid: Option<i32>,
    focused: Option<Holder>,
) -> bool {
    if locked || !here {
        return false;
    }
    focused.is_none_or(|f| pid.is_some() && f.pid == pid)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnMap {
    /// Placed but not focused: the unlock gives the keyboard back to another
    /// ([`State::lock_keeps_focus`](crate::compositor::State::lock_keeps_focus)).
    Locked,
    Elsewhere,
    Focus,
    Behind,
    /// Behind the taskbar's keys: on top, its task button asking for
    /// attention, the keyboard left on the bar.
    Attention,
}

/// How a toplevel mapping shown (on the current desktop, no owner hidden) or not treats the
/// keyboard. `activated` is a trusted activation it presented before the map. A map that may focus
/// at all hands it to `weigh` (`takes_focus`) and uses it up, so the window's next map has to earn
/// the focus again. One that may not while the taskbar has the keyboard (`bar_keys`) asks for
/// attention.
pub fn on_map(
    locked: bool,
    shown: bool,
    bar_keys: bool,
    activated: &mut bool,
    weigh: impl FnOnce(bool) -> bool,
) -> OnMap {
    if locked {
        OnMap::Locked
    } else if !shown {
        OnMap::Elsewhere
    } else if weigh(std::mem::take(activated)) {
        OnMap::Focus
    } else if bar_keys {
        OnMap::Attention
    } else {
        OnMap::Behind
    }
}

/// The parent, the session and the start in clock ticks since boot, from `/proc/<pid>/stat`. `comm`
/// sits in parentheses and may hold spaces or `)`, so the fields are read after the last `)`.
fn parse_stat(stat: &str) -> Option<(i32, i32, u64)> {
    let rest = &stat[stat.rfind(')')? + 1..];
    let mut f = rest.split_whitespace();
    let ppid = f.nth(1)?.parse().ok()?;
    let session = f.nth(1)?.parse().ok()?;
    let start = f.nth(15)?.parse().ok()?;
    Some((ppid, session, start))
}

fn stat(pid: i32) -> Option<(i32, i32, u64)> {
    parse_stat(&procfile::text(format!("/proc/{pid}/stat")).ok()?)
}

/// When `pid` began, since boot and with the time asleep, to the end of its clock tick: no earlier
/// than what made it start.
pub fn began(pid: i32) -> Option<Duration> {
    let (.., start) = stat(pid)?;
    // SAFETY: sysconf only reads a limit.
    let hz = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?;
    Some(Duration::from_millis((start + 1) * 1000 / hz))
}

pub fn since_boot() -> Duration {
    use smithay::reexports::rustix::time::{ClockId, clock_gettime};
    let now = clock_gettime(ClockId::Boottime);
    Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}

/// A program's file and which of Reprise's programs it is there.
pub type ProgramFile = (std::path::PathBuf, Option<&'static str>);

/// What `pid` runs. An update replaces the file, and the kernel then appends ` (deleted)`.
pub fn program_file(pid: i32) -> Option<ProgramFile> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let mut exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?.into_os_string().into_vec();
    if exe.ends_with(b" (deleted)") {
        exe.truncate(exe.len() - b" (deleted)".len());
    }
    let exe = std::ffi::OsStr::from_bytes(&exe).into();
    Some((exe, reprisefs::multicall::program_of(pid)))
}

/// Deepest ancestry `lineage` follows; a real chain is a handful deep.
const MAX_LINEAGE: usize = 32;

pub fn lineage(pid: i32) -> (Vec<i32>, Option<i32>) {
    let mut chain = vec![pid];
    let first = stat(pid);
    let mut next = first.map(|(ppid, ..)| ppid);
    while let Some(p) = next
        && p > 1
        && chain.len() < MAX_LINEAGE
    {
        chain.push(p);
        next = stat(p).map(|(ppid, ..)| ppid);
    }
    (chain, first.map(|(_, sid, _)| sid))
}

/// Terminal multiplexer servers by executable name; a versioned name (`screen-5.0.1`) counts.
const MULTIPLEXERS: &[&str] = &["tmux", "screen", "zellij", "abduco", "dtach"];

/// Whether `lineage` comes from a pane of a terminal multiplexer whose client runs below `focused`.
/// Scans `/proc`, so a host asks it only once every cheaper check has failed.
pub fn serves_multiplexer(lineage: &[i32], focused: i32) -> bool {
    let multiplexer =
        |f: &ProgramFile| f.0.file_name().and_then(|n| n.to_str()).is_some_and(is_multiplexer);
    let server =
        (lineage.iter()).find_map(|&p| program_file(p).filter(multiplexer).map(|file| (p, file)));
    server.is_some_and(|(server, file)| {
        let client = |p| p != server && program_file(p).as_ref() == Some(&file);
        descendants(focused).into_iter().any(client)
    })
}

/// The processes in the scope that systemd made for the program or tab `pid` runs in, which a
/// command that detaches stays in. None for any other place, such as the login session's scope.
pub fn scope_mates(pid: i32) -> Vec<i32> {
    #[cfg(test)]
    let mates = TEST_SCOPE.with_borrow(|s| s.contains(&pid).then(|| s.clone()));
    #[cfg(not(test))]
    let mates = {
        let cgroup = procfile::text(format!("/proc/{pid}/cgroup")).unwrap_or_default();
        own_scope(&cgroup)
            .and_then(|scope| reprisebus::appslice::pids("/sys/fs/cgroup".as_ref(), scope))
    };
    mates.unwrap_or_default()
}

fn own_scope(cgroup: &str) -> Option<&str> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::/"))?;
    (path.contains("/app.slice/") && path.ends_with(".scope")).then_some(path)
}

#[cfg(test)]
thread_local! {
    /// The processes that this test thread takes for those of one scope.
    pub static TEST_SCOPE: std::cell::RefCell<Vec<i32>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn is_multiplexer(name: &str) -> bool {
    MULTIPLEXERS
        .iter()
        .any(|m| name.strip_prefix(m).is_some_and(|rest| rest.is_empty() || rest.starts_with('-')))
}

#[cfg(not(test))]
const SSH: &str = "/usr/bin/ssh";
/// In tests, the program taken for the installed `ssh`.
#[cfg(test)]
const SSH: &str = "/usr/bin/sleep";

/// The `ssh` processes that share a terminal line with the `ssh` `pid`. One in the background
/// (`ControlPersist`) holds the line of each session that goes through it.
pub fn ssh_sessions(pid: i32) -> Vec<i32> {
    let ssh = |p: i32| runs_one_of(p, &[SSH]);
    if !ssh(pid) {
        return Vec::new();
    }
    let held = terminal_lines(pid);
    let hands = |p: i32| terminal_lines(p).iter().any(|line| held.contains(line));
    processes().filter(|&p| ssh(p) && hands(p)).collect()
}

/// The pseudo-terminals that `pid` has open. Each container numbers its own from 0, so the file
/// system (`dev`) tells them apart.
fn terminal_lines(pid: i32) -> Vec<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    // Only these are looked at, as a file on a mount that hangs never answers.
    let line =
        |fd: &std::path::PathBuf| std::fs::read_link(fd).is_ok_and(|to| to.starts_with("/dev/pts"));
    let fds = std::fs::read_dir(format!("/proc/{pid}/fd")).into_iter().flatten().flatten();
    fds.map(|fd| fd.path())
        .filter(line)
        .filter_map(|fd| std::fs::metadata(fd).ok())
        .map(|m| (m.dev(), m.rdev()))
        .collect()
}

fn processes() -> impl Iterator<Item = i32> {
    let dir = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    dir.filter_map(|e| e.file_name().to_str()?.parse().ok())
}

/// Every process below `pid`, read from `/proc`.
fn descendants(pid: i32) -> Vec<i32> {
    let parents: Vec<(i32, i32)> = processes().filter_map(|p| Some((p, stat(p)?.0))).collect();
    let mut found = vec![pid];
    let mut i = 0;
    while let Some(&p) = found.get(i) {
        found.extend(parents.iter().filter(|(_, pp)| *pp == p).map(|(c, _)| *c));
        i += 1;
    }
    found.remove(0);
    found
}

/// The installed programs whose windows are prompts other programs, or a
/// drive the user just plugged in, asked for: the portal's pickers, the
/// polkit agent's password box and the drives applet's passphrase box.
const PROMPTS: &[&str] = &["reprise-portal", "reprise-polkit", "reprise-drives"];

pub fn is_prompt(pid: i32) -> bool {
    #[cfg(test)]
    if pid == TEST_PROMPT_PID {
        return true;
    }
    PROMPTS.iter().any(|p| runs_installed(pid, p))
}

/// Whether process `pid` is the password agent, whose box may name the process whose unlock waits
/// for it ([`crate::window::Window::asked_by`]).
pub fn names_unlocker(pid: i32) -> bool {
    #[cfg(test)]
    if pid == TEST_PROMPT_PID {
        return true;
    }
    runs_installed(pid, "reprise-polkit")
}

/// Whether process `pid` is the installed drives applet, which asks for passphrases and for
/// Thunderbolt devices.
pub fn is_drives(pid: i32) -> bool {
    runs_installed(pid, "reprise-drives")
}

/// In tests, the pid [`is_prompt`] and [`names_unlocker`] take for an installed prompt program.
#[cfg(test)]
pub const TEST_PROMPT_PID: i32 = i32::MAX - 1;

/// The installed programs whose windows tagged `device-prompt` are prompts another device or the
/// user asked for: reprise-bluetooth's Pairing Request box and file offer prompt, and
/// reprise-netagent's box for the key of a network the user is joining. Their other windows stack
/// like any other program's, and the tag from any other program is ignored.
const DEVICE_PROMPTS: &[&str] = &["reprise-bluetooth", "reprise-netagent"];

/// Whether a window of process `pid` takes focus as a prompt: any window of a [`PROMPTS`]
/// program, or one tagged `device-prompt` (`device_prompt`) by a [`DEVICE_PROMPTS`] program.
pub fn is_prompt_window(pid: i32, device_prompt: bool) -> bool {
    is_prompt(pid) || device_prompt && DEVICE_PROMPTS.iter().any(|p| runs_installed(pid, p))
}

/// The installed programs whose dialogs may be prompts and whose main windows are not:
/// Bluetooth's pairing box, the network list's key prompt, Explorer's Confirm.
const PROMPT_DIALOGS: &[&str] = &["reprise-bluetooth", "reprise-network", "reprise-explorer"];

/// Whether process `pid`'s boxes marked by [`reprisebus::tagmark::PASSWORD`] queue with the
/// prompts: those of any installed program, as its file dialog may ask for a share's password.
pub fn asks_passwords(pid: i32) -> bool {
    reprisefs::multicall::PROGRAMS.iter().any(|p| runs_installed(pid, p))
}

/// The installed program each of whose windows is a box for a key: reprise-netagent, whose box
/// that maps behind the focused window carries no tag.
const KEY_BOXES: &str = "reprise-netagent";

/// Whether a window of process `pid` may hold a prompt that arms as the keyboard enters it.
/// `dialog`: it has a parent or a dialog's tag.
pub fn arms_on_enter(pid: i32, device_prompt: bool, dialog: bool) -> bool {
    is_prompt_window(pid, device_prompt)
        || runs_installed(pid, KEY_BOXES)
        || dialog && PROMPT_DIALOGS.iter().any(|p| runs_installed(pid, p))
}

/// Whether process `pid` is Settings, whose box for a new shortcut takes them all to hear one.
pub fn records_shortcuts(pid: i32) -> bool {
    runs_installed(pid, "reprise-settings")
}

/// The Secret Service's system prompter, which draws the keyring's unlock prompt, at its
/// install path on Arch and on Debian.
const KEYRING_PROMPTERS: &[&str] = &["/usr/lib/gcr-prompter", "/usr/libexec/gcr-prompter"];

/// The installed programs any window of which may hand the keyboard to the box for a network's key.
const NETWORK_PROGRAMS: &[&str] = &["reprise-network", "reprise-netagent"];

/// Whether process `pid` runs one of [`NETWORK_PROGRAMS`].
pub fn joins_networks(pid: i32) -> bool {
    NETWORK_PROGRAMS.iter().any(|p| runs_installed(pid, p))
}

pub use reprisebus::view::KEYRING_GRANT;

/// Where reprise-netagent's keyring prompt is ([`KeyringGrant`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Waiting for the prompter's next window.
    Armed,
    Mapped(WindowId),
}

/// reprise-netagent's prompt `serial`, armed `at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    pub serial: u64,
    pub at: Instant,
    pub stage: Stage,
}

/// The one keyring prompt reprise-netagent has in flight. No window says which prompt it shows, so
/// the prompter's first one after the arm, within [`KEYRING_GRANT`], counts as the slot's.
#[derive(Debug)]
pub struct KeyringGrant {
    /// Starts at random, so a serial from before a compositor restart names no slot after it.
    last: u64,
    pub slot: Option<Slot>,
    /// A prompt window closed on its withdrawal: leaving with the keyboard, it hands it to nobody.
    pub closed: Option<WindowId>,
    /// The mapped windows that hear keys and presses only `CONSENT_ARM` after each time they get
    /// the keyboard, so typing meant for the window under one stays out of it.
    arms: Vec<(WindowId, reprisekit::controls::form::Arm)>,
}

impl Default for KeyringGrant {
    fn default() -> Self {
        use std::hash::BuildHasher;
        KeyringGrant {
            last: std::collections::hash_map::RandomState::new().hash_one(0u8),
            slot: None,
            closed: None,
            arms: Vec::new(),
        }
    }
}

impl KeyringGrant {
    /// Arms a new prompt at `now` in place of the slot's; its serial.
    pub fn arm(&mut self, now: Instant) -> u64 {
        self.last = self.last.wrapping_add(1);
        self.slot = Some(Slot { serial: self.last, at: now, stage: Stage::Armed });
        self.last
    }

    /// Ends prompt `serial`, answered or failed; true when it was still waiting for its window.
    pub fn disarm(&mut self, serial: u64) -> bool {
        self.slot.take_if(|s| s.serial == serial).is_some_and(|s| s.stage == Stage::Armed)
    }

    /// Ends withdrawn prompt `serial`; its window when one mapped, for the caller to close.
    pub fn close(&mut self, serial: u64) -> Option<WindowId> {
        match self.slot.take_if(|s| s.serial == serial)?.stage {
            Stage::Armed => None,
            Stage::Mapped(window) => {
                self.closed = Some(window);
                Some(window)
            }
        }
    }

    /// The keyring's prompt maps in `w`: the serial of the armed prompt it shows, if one waits.
    pub fn map(&mut self, w: WindowId, now: Instant) -> Option<u64> {
        self.arm_window(w);
        let s = self.slot.as_mut().filter(|s| {
            s.stage == Stage::Armed && now.saturating_duration_since(s.at) < KEYRING_GRANT
        })?;
        s.stage = Stage::Mapped(w);
        Some(s.serial)
    }

    pub fn forget(&mut self, w: WindowId) {
        self.slot.take_if(|s| s.stage == Stage::Mapped(w));
        if self.closed == Some(w) {
            self.closed = None;
        }
        self.arms.retain(|(a, _)| *a != w);
    }

    /// Gives window `w` an arm, before it gets the keyboard.
    pub fn arm_window(&mut self, w: WindowId) {
        if self.arm_ref(w).is_none() {
            self.arms.push((w, Default::default()));
        }
    }

    /// The arm of window `w`, if [`KeyringGrant::arm_window`] gave it one.
    pub fn arm_of(&mut self, w: WindowId) -> Option<&mut reprisekit::controls::form::Arm> {
        (self.arms.iter_mut()).find(|(a, _)| *a == w).map(|(_, arm)| arm)
    }

    /// [`KeyringGrant::arm_of`], read only.
    pub fn arm_ref(&self, w: WindowId) -> Option<&reprisekit::controls::form::Arm> {
        (self.arms.iter()).find(|(a, _)| *a == w).map(|(_, arm)| arm)
    }
}

/// Whether process `pid` runs one of [`KEYRING_PROMPTERS`].
pub fn runs_prompter(pid: i32) -> bool {
    #[cfg(test)]
    if pid == TEST_PROMPTER_PID {
        return true;
    }
    runs_one_of(pid, KEYRING_PROMPTERS)
}

/// gvfs's volume monitor on Arch and on Debian. It mounts a drive for the file manager or `gio`
/// that was just used, and polkit names it in their place.
const VOLUME_MONITORS: &[&str] =
    &["/usr/lib/gvfs-udisks2-volume-monitor", "/usr/libexec/gvfs-udisks2-volume-monitor"];

/// Whether process `pid` runs one of [`VOLUME_MONITORS`].
pub fn mounts_for_others(pid: i32) -> bool {
    #[cfg(test)]
    if pid == TEST_MONITOR_PID {
        return true;
    }
    runs_one_of(pid, VOLUME_MONITORS)
}

fn runs_one_of(pid: i32, paths: &[&str]) -> bool {
    program_file(pid).is_some_and(|(exe, _)| paths.iter().any(|p| exe.as_os_str() == *p))
}

fn runs_installed(pid: i32, program: &str) -> bool {
    #[cfg(test)]
    match pid {
        TEST_BLUETOOTH_PID => return program == "reprise-bluetooth",
        TEST_NETWORK_PID | TEST_ASKED_NETWORK_PID => return program == "reprise-network",
        TEST_DRIVES_PID => return program == "reprise-drives",
        TEST_NETAGENT_PID => return program == "reprise-netagent",
        TEST_SETTINGS_PID => return program == "reprise-settings",
        _ => {}
    }
    crate::inputproto::runs_installed(pid, program)
}

/// In tests, the pid [`is_prompt_window`] takes for the installed reprise-bluetooth.
#[cfg(test)]
pub const TEST_BLUETOOTH_PID: i32 = i32::MAX - 2;

/// In tests, the pid taken for the installed reprise-network.
#[cfg(test)]
pub const TEST_NETWORK_PID: i32 = i32::MAX - 4;
/// [`TEST_NETWORK_PID`] for a test that records its launch, which every test sees.
#[cfg(test)]
pub const TEST_ASKED_NETWORK_PID: i32 = i32::MAX - 43;
/// In tests, the pid taken for the installed reprise-drives.
#[cfg(test)]
pub const TEST_DRIVES_PID: i32 = i32::MAX - 9;
#[cfg(test)]
pub const TEST_NETAGENT_PID: i32 = i32::MAX - 6;
#[cfg(test)]
pub const TEST_SETTINGS_PID: i32 = i32::MAX - 45;
#[cfg(test)]
pub const TEST_PROMPTER_PID: i32 = i32::MAX - 5;
/// In tests, the pid taken for gvfs's volume monitor.
#[cfg(test)]
pub const TEST_MONITOR_PID: i32 = i32::MAX - 44;

/// How soon after the user's press or key into a program a `[focus] prompts` program's modal box
/// may take the keyboard ([`runs_listed_prompt`]).
pub const PROMPT_INPUT: Duration = Duration::from_secs(10);

/// Whether process `pid` runs a program `prompts` names as `[focus] prompts` entries do
/// ([`crate::config::prompt_matches`]).
pub fn runs_listed_prompt<S: AsRef<str>>(pid: i32, prompts: impl IntoIterator<Item = S>) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let exe = match pid {
        #[cfg(test)]
        TEST_LISTED_PROMPT_PID => std::path::PathBuf::from("/usr/lib/kf6/kiod6"),
        #[cfg(test)]
        TEST_PROMPTER_PID => std::path::PathBuf::from(KEYRING_PROMPTERS[0]),
        _ => match std::fs::read_link(format!("/proc/{pid}/exe")) {
            Ok(exe) => exe,
            Err(_) => return false,
        },
    };
    let exe = exe.as_os_str().as_bytes();
    (prompts.into_iter()).any(|p| crate::config::prompt_matches(p.as_ref(), exe))
}

/// In tests, the pid [`runs_listed_prompt`] reads as running `/usr/lib/kf6/kiod6`.
#[cfg(test)]
pub const TEST_LISTED_PROMPT_PID: i32 = i32::MAX - 7;

/// The app id of Sticky Notes' windows.
pub const NOTE_APP_ID: &str = "reprise.notes";

/// The app id of Task Manager's windows.
pub const TASKMGR_APP_ID: &str = "reprise.taskmgr";

/// The app id the portal's permission prompts and share picker draw under.
pub const CONSENT_APP_ID: &str = "reprise.portal";

/// Whether a window of process `pid` ([`State::prompt_pid`](crate::compositor::State::prompt_pid))
/// with `app_id` is a consent prompt: the portal's permission prompt, share picker or Access
/// prompt. The polkit and drives boxes are not; their windows stack like any other.
pub fn is_consent(pid: i32, app_id: &str) -> bool {
    app_id == CONSENT_APP_ID && is_prompt(pid)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::harness::{Harness, TestClient, Toplevel};
    use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;

    const EDITOR: usize = 0x10;
    const OTHER: usize = 0x20;

    fn editor_focused() -> Option<Holder> {
        Some(Holder { client: Some(EDITOR), pid: Some(500), owns: false })
    }

    const STRANGER: &[i32] = &[900, 800];

    #[test]
    fn a_background_window_maps_without_focus() {
        let new = || Arrival { client: Some(OTHER), lineage: STRANGER, ..Arrival::default() };
        let editor = editor_focused();
        for (what, new, focused, takes) in [
            ("a stranger", new(), editor, false),
            ("nothing has the keyboard", new(), None, true),
            ("activated", Arrival { activated: true, ..new() }, editor, true),
            ("launched", Arrival { launched: true, ..new() }, editor, true),
            ("a prompt", Arrival { prompt: true, ..new() }, editor, true),
            ("the same client", Arrival { client: Some(EDITOR), ..new() }, editor, true),
            ("its child", Arrival { lineage: &[600, 500, 1], ..new() }, editor, true),
            ("in its session", Arrival { session: Some(500), ..new() }, editor, true),
            ("in another session", Arrival { session: Some(501), ..new() }, editor, false),
        ] {
            assert_eq!(takes_focus(&new, focused), takes, "{what}");
        }
    }

    #[test]
    fn an_x11_window_of_the_focused_process_takes_focus() {
        let focused = Some(Holder { client: None, pid: Some(700), owns: false });
        let dialog = Arrival { lineage: &[700], ..Arrival::default() };
        assert!(takes_focus(&dialog, focused));
        let stranger = Arrival { lineage: &[701], ..Arrival::default() };
        assert!(!takes_focus(&stranger, focused));
    }

    #[test]
    fn a_window_restoring_itself_takes_the_keyboard_only_from_nobody_or_its_own_process() {
        let held = |pid| Some(Holder { pid, ..Holder::default() });
        let restores = |pid, focused| takes_focus_on_restore(false, true, pid, focused);
        assert!(restores(Some(700), None));
        assert!(restores(Some(700), held(Some(700))));
        assert!(!restores(Some(700), held(Some(500))), "another program has it");
        assert!(!restores(None, held(None)), "a Reprise dialog or the taskbar has it");
        assert!(!restores(None, held(Some(500))), "no pid matches none");
        assert!(
            !takes_focus_on_restore(false, false, Some(700), None),
            "on another desktop, which is not shown"
        );
        assert!(!takes_focus_on_restore(true, true, Some(700), None), "under the lock");
    }

    fn departed(drawer: Drawer, app_id: &str, title: &str, ago: Duration) -> Departure {
        Departure {
            window: WindowId::next(),
            drawer,
            app_id: app_id.into(),
            title: title.into(),
            frame: crate::window::LastFrame {
                normal: crate::raster::Rect::new(0, 0, 300, 200),
                maximized: false,
                fullscreen: false,
                focused: true,
                turns: Default::default(),
                heir: None,
                at: Instant::now() - ago,
            },
        }
    }

    #[test]
    fn a_wayland_window_is_made_again_by_its_connection_under_its_app_id_and_title() {
        let gone = departed(Drawer::Wayland(EDITOR), "editor", "Notes", Duration::ZERO);
        assert!(gone.made_again_by(Drawer::Wayland(EDITOR), "editor", "Notes"));
        assert!(
            !gone.made_again_by(Drawer::Wayland(OTHER), "editor", "Notes"),
            "another connection"
        );
        assert!(
            !gone.made_again_by(Drawer::Wayland(EDITOR), "editor", "Save As"),
            "a box of the same program"
        );
        assert!(!gone.made_again_by(Drawer::Wayland(EDITOR), "viewer", "Notes"), "another app id");
    }

    #[test]
    fn an_x11_window_is_made_again_by_its_process_under_its_class_in_its_x_window_or_title() {
        let x11 = |xid, pid| Drawer::X11 { xid, pid };
        let gone = departed(x11(7, Some(700)), "game", "Game", Duration::ZERO);
        assert!(gone.made_again_by(x11(7, Some(700)), "game", "Game"));
        assert!(
            gone.made_again_by(x11(7, Some(700)), "game", "Game - Fullscreen"),
            "its X window, retitled"
        );
        assert!(gone.made_again_by(x11(9, Some(700)), "game", "Game"), "a new X window");
        assert!(
            !gone.made_again_by(x11(9, Some(700)), "game", "Options"),
            "a box of the same process"
        );
        assert!(
            !gone.made_again_by(x11(7, Some(701)), "game", "Game"),
            "another process given the freed X window"
        );
        assert!(!gone.made_again_by(Drawer::Wayland(EDITOR), "game", "Game"), "a Wayland window");
        let unnamed = departed(x11(7, None), "game", "Game", Duration::ZERO);
        assert!(
            unnamed.made_again_by(x11(7, None), "game", "Other"),
            "no process known: its X window of its class"
        );
        assert!(
            !unnamed.made_again_by(x11(9, None), "game", "Game"),
            "no process known: another X window"
        );
        assert!(
            !unnamed.made_again_by(x11(7, None), "other", "Game"),
            "no process known: another class"
        );
        assert!(
            !unnamed.made_again_by(x11(7, Some(700)), "game", "Game"),
            "one process known, the other not: another client"
        );
        assert!(
            !gone.made_again_by(x11(7, None), "game", "Game"),
            "the known process gone unnamed: another client"
        );
        assert!(
            !gone.made_again_by(x11(7, Some(700)), "other", "Game"),
            "one process's other program in the same X window"
        );
    }

    #[test]
    fn departures_keep_the_newest_sixteen_and_drop_the_lapsed() {
        let wl = Drawer::Wayland(EDITOR);
        let mut gone = vec![departed(wl, "editor", "Old", Duration::from_millis(500))];
        for i in 0..20 {
            depart(&mut gone, departed(wl, "editor", &i.to_string(), Duration::ZERO));
        }
        let titles: Vec<&str> = gone.iter().map(|d| d.title.as_str()).collect();
        let newest: Vec<String> = (4..20).map(|i| i.to_string()).collect();
        assert_eq!(titles, newest, "the lapsed one and the four oldest are dropped");
        let again = departed(wl, "editor", "Again", Duration::ZERO);
        let window = gone[0].window;
        depart(&mut gone, Departure { window, ..again });
        assert_eq!(
            gone.iter().filter(|d| d.window == window).count(),
            1,
            "one departure per window"
        );
    }

    #[test]
    fn a_departure_has_one_heir_within_the_flicker_time() {
        let wl = Drawer::Wayland(EDITOR);
        let mut gone = vec![
            departed(wl, "editor", "Notes", Duration::from_millis(500)),
            departed(wl, "editor", "Notes", Duration::from_millis(100)),
        ];
        let newest = gone[1].window;
        let heir = take_heir(&mut gone, wl, "editor", "Notes");
        assert_eq!(heir.map(|d| d.window), Some(newest));
        assert!(
            take_heir(&mut gone, wl, "editor", "Notes").is_none(),
            "the older one lapsed and the newer one is taken"
        );
        assert!(gone.is_empty(), "the lapsed one is dropped");
    }

    /// Spawns `sleep 30` from a private copy named `name` in `dir`, so no other test's child
    /// runs the same program. Returns once the child's `/proc/<pid>/exe` names the copy.
    pub(crate) fn sleep_as(
        dir: &std::path::Path,
        name: &str,
    ) -> impl Fn() -> std::process::Child + use<> {
        let exe = dir.join(name);
        std::fs::copy("/bin/sleep", &exe).unwrap();
        let exe = exe.canonicalize().unwrap();
        move || {
            // Another test's fork may still hold the copy's write fd for a moment.
            let child = loop {
                match std::process::Command::new(&exe).arg("30").spawn() {
                    Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) => {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    r => break r.unwrap(),
                }
            };
            // The kernel wakes a vfork parent before the child's exec swaps in its new mm, so
            // for a moment `/proc/<pid>/exe` still names this test binary.
            let link = format!("/proc/{}/exe", child.id());
            reprisebus::testbus::until(&format!("{link} names {exe:?}"), || {
                std::fs::read_link(&link).ok().as_ref() == Some(&exe)
            });
            child
        }
    }

    pub(crate) fn reap(mut c: std::process::Child) {
        c.kill().unwrap();
        c.wait().unwrap();
    }

    #[test]
    fn only_a_multiplexer_whose_client_runs_below_the_focused_process_serves_it() {
        let dir = crate::harness::scratch_dir("mux");
        let me = std::process::id() as i32;
        for (name, serves) in [("bash", false), ("tmux", true)] {
            let server = sleep_as(&dir, name)();
            // As an update does.
            std::fs::remove_file(dir.join(name)).unwrap();
            let client = sleep_as(&dir, name)();
            let lineage = [12345, server.id() as i32, 1];
            assert_eq!(serves_multiplexer(&lineage, me), serves, "{name}");
            reap(client);
            assert!(!serves_multiplexer(&lineage, me), "{name} without a client");
            reap(server);
        }
    }

    #[test]
    fn a_command_that_detaches_is_known_by_the_scope_of_its_program_or_tab() {
        let slice = "user.slice/user-1000.slice/user@1000.service/app.slice";
        for (unit, own) in [
            ("app-reprise-foot-7.scope", true),
            ("app-org.kde.konsole-7.scope/tab(9).scope", true),
            ("app-gnome.slice/vte-spawn-7.scope", true),
            ("dbus.service", false),
        ] {
            let path = format!("{slice}/{unit}");
            assert_eq!(own_scope(&format!("0::/{path}\n")), own.then_some(&*path), "{unit}");
        }
        assert_eq!(own_scope("0::/user.slice/user-1000.slice/session-2.scope\n"), None);
    }

    /// The process of a terminal's window, which starts what it is told to.
    struct Terminal {
        shell: std::process::Child,
        said: std::io::BufReader<std::process::ChildStdout>,
        started: Vec<i32>,
        /// The terminal's end of its line, which is the standard error of all it starts.
        _line: std::os::fd::OwnedFd,
    }

    impl Terminal {
        fn open(shell: &std::path::Path, dir: &std::path::Path) -> Terminal {
            use std::process::{Command, Stdio};
            let runs = "while read -r how exe; do case $how in \
                below) $exe 30 & echo $!;; left) ( $exe 30 & echo $! );; esac; done";
            let mut c = Command::new(shell);
            c.args(["-c", runs]).current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped());
            let (_line, theirs) = reprisefs::pty::open_pty(None).unwrap();
            c.stderr(theirs);
            let mut shell = c.spawn().unwrap();
            let said = std::io::BufReader::new(shell.stdout.take().unwrap());
            Terminal { shell, said, started: Vec::new(), _line }
        }

        fn pid(&self) -> i32 {
            self.shell.id() as i32
        }

        /// Starts `exe` as `how` says: `below` the terminal, or `left` by a parent that ended.
        fn start(&mut self, how: &str, exe: &std::path::Path) -> i32 {
            use std::io::{BufRead, Write};
            writeln!(self.shell.stdin.as_mut().unwrap(), "{how} {}", exe.display()).unwrap();
            let mut line = String::new();
            self.said.read_line(&mut line).unwrap();
            let pid = line.trim().parse().unwrap();
            self.started.push(pid);
            reprisebus::testbus::until("the command runs", || {
                let runs = program_file(pid).is_some_and(|(file, _)| file == exe);
                runs && lineage(pid).0.contains(&self.pid()) == (how == "below")
            });
            pid
        }
    }

    impl Drop for Terminal {
        fn drop(&mut self) {
            for pid in self.started.drain(..).chain([self.shell.id() as i32]) {
                // SAFETY: a signal to a process that this test started and nobody reaped.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
            self.shell.wait().unwrap();
        }
    }

    /// A `tmux` that, told to run "30", runs that script.
    fn tmux_in(dir: &std::path::Path) -> std::path::PathBuf {
        std::fs::copy("/bin/bash", dir.join("tmux")).unwrap();
        std::fs::write(dir.join("30"), "while sleep 1; do :; done").unwrap();
        dir.join("tmux")
    }

    #[test]
    fn a_background_ssh_brings_up_windows_for_a_session_of_the_terminal_in_front() {
        use crate::harness::Harness;
        use crate::harness::keys::*;
        type Do<'a> = &'a dyn Fn(&mut Harness, &mut Vec<Terminal>) -> i32;
        let dir = crate::harness::scratch_dir("ssh").canonicalize().unwrap();
        drop(sleep_as(&dir, "ssh"));
        let (ssh, named_so, tmux) = (std::path::Path::new(SSH), dir.join("ssh"), tmux_in(&dir));
        let in_front: Do = &|_, t| {
            t[0].start("below", ssh);
            t[0].start("left", ssh)
        };
        let cases: [(&str, bool, Do); 8] = [
            ("a session in front", true, in_front),
            ("one that ssh -f sent to the background", true, &|_, t| {
                let session = t[0].start("left", ssh);
                TEST_SCOPE.set(vec![session, t[0].pid()]);
                t[0].start("left", ssh)
            }),
            ("one in a pane of its tmux", true, &|_, t| {
                t[0].start("below", &tmux);
                let mut server = Terminal::open(&tmux, &dir);
                server.start("below", ssh);
                let carrier = server.start("left", ssh);
                t.push(server);
                carrier
            }),
            ("only one in another terminal", false, &|_, t| {
                t[0].start("below", ssh);
                t[1].start("below", ssh);
                t[1].start("left", ssh)
            }),
            ("none any more", false, &|_, t| t[0].start("left", ssh)),
            ("another program of that name", false, &|_, t| {
                t[0].start("below", &named_so);
                t[0].start("left", &named_so)
            }),
            ("a key since", false, &|h, t| {
                h.tap_key(KEY_A);
                in_front(h, t)
            }),
            ("10 seconds after the Enter", false, &|h, t| {
                h.state.turns.enter.as_mut().expect("an Enter").1 -= COMMAND_GRACE;
                in_front(h, t)
            }),
        ];
        for (what, comes, carrier) in cases {
            let open = || Terminal::open("bash".as_ref(), &dir);
            let mut terminals = vec![open(), open()];
            let mut h = Harness::new();
            h.output("o", 1024, 768);
            let mut clients = Vec::new();
            for t in terminals.iter().rev() {
                let mut c = h.connect_as(t.pid());
                let w = h.map_toplevel(&mut c, "foot", 400, 300);
                h.state.focus_window(w.id);
                clients.push(c);
            }
            h.tap_key(KEY_ENTER);
            let pid = carrier(&mut h, &mut terminals);
            let mut c = h.connect_as(pid);
            let w = h.map_toplevel(&mut c, "xclock", 300, 200);
            assert_eq!(h.state.focused == Some(w.id), comes, "{what}");
            TEST_SCOPE.take();
        }
    }

    #[test]
    fn a_command_typed_in_the_terminal_in_front_brings_up_one_window_of_its_program() {
        use crate::harness::keys::*;
        use crate::harness::{Harness, TestClient};
        type Do<'a> = &'a dyn Fn(&mut Harness, &mut [Terminal; 2], &mut Vec<TestClient>);
        let dir = crate::harness::scratch_dir("typed").canonicalize().unwrap();
        let running = sleep_as(&dir, "code");
        drop(sleep_as(&dir, "other"));
        let tmux = tmux_in(&dir);
        let [code, other] = ["code", "other"].map(|name| dir.join(name));
        let front = |t: &[Terminal; 2]| t[0].pid();
        // The other tests' starts are in the same list.
        let typed_code = |l: &Launch| l.typed.as_ref().is_some_and(|((file, _), _)| *file == code);
        let connects: Do = &|h, t, c| c.push(h.connect_as(t[0].start("below", &code)));
        let left = |h: &mut Harness, t: &mut [Terminal; 2], c: &mut Vec<TestClient>, mates| {
            let pid = t[0].start("left", &code);
            let mates = if mates { vec![pid, front(t), t[1].pid()] } else { vec![pid] };
            TEST_SCOPE.set(mates);
            c.push(h.connect_as(pid));
        };
        let cases: [(&str, bool, bool, Do); 22] = [
            ("it connects", false, true, connects),
            ("detached", false, true, &|h, t, c| left(h, t, c, true)),
            ("detached", true, true, &|h, t, c| left(h, t, c, true)),
            ("detached, from another scope", false, false, &|h, t, c| left(h, t, c, false)),
            ("detached, from another scope", true, false, &|h, t, c| left(h, t, c, false)),
            ("detached, in the scope of its tab", false, true, &|h, t, c| {
                let pid = t[0].start("left", &code);
                TEST_SCOPE.set(vec![pid, t[0].start("below", &other)]);
                c.push(h.connect_as(pid));
            }),
            ("in a pane of its tmux", false, true, &|h, t, c| {
                t[0].start("below", &tmux);
                let mut server = Terminal::open(&tmux, &dir);
                c.push(h.connect_as(server.start("below", &code)));
            }),
            ("a key since", false, false, &|h, t, c| {
                connects(h, t, c);
                h.tap_key(KEY_A);
            }),
            ("a press since", true, false, &|h, t, c| {
                left(h, t, c, true);
                h.state.turns.input_to(None);
            }),
            ("the Enter of another command since", false, false, &|h, t, c| {
                connects(h, t, c);
                h.tap_key(KEY_ENTER);
            }),
            ("the Enter went into a panel", false, false, &|h, t, c| {
                let mut panel = h.connect();
                h.map_exclusive_layer_on(&mut panel, None, Layer::Overlay);
                h.tap_key(KEY_ENTER);
                drop(panel);
                h.until("the panel is gone", |s| s.layers_shell.focused.is_none());
                connects(h, t, c);
            }),
            ("a panel has the keyboard", false, false, &|h, t, c| {
                connects(h, t, c);
                let front = h.state.focused.and_then(|f| h.state.win(f)).expect("the terminal");
                h.state.layers_shell.focused = Some(front.wl_surface().clone());
            }),
            ("another window came in front since", false, false, &|h, t, c| {
                connects(h, t, c);
                h.state.focus_window(h.state.windows[1].id);
            }),
            ("it began before the Enter", false, false, &|h, t, c| {
                let pid = t[0].start("below", &code);
                h.state.turns.enter.as_mut().expect("an Enter").1 += Duration::from_secs(1);
                c.push(h.connect_as(pid));
            }),
            ("typed in another terminal of the same scope", false, false, &|h, t, c| {
                let pid = t[1].start("below", &code);
                TEST_SCOPE.set(vec![pid, front(t), t[1].pid()]);
                c.push(h.connect_as(pid));
            }),
            ("in a sandbox", false, false, &|h, t, c| {
                c.push(h.connect_sandboxed_as(t[0].start("below", &code)));
            }),
            ("detached, in a sandbox", true, false, &|h, t, c| {
                let pid = t[0].start("left", &code);
                TEST_SCOPE.set(vec![pid, front(t)]);
                c.push(h.connect_sandboxed_as(pid));
            }),
            ("another program file", false, false, &|h, t, c| {
                c.push(h.connect_as(t[0].start("below", &other)));
            }),
            ("it never connects", false, false, &|_, t, _| {
                t[0].start("below", &code);
            }),
            ("10 seconds after it connected", false, false, &|h, t, c| {
                connects(h, t, c);
                let mut starts = lock(&LAUNCHES);
                starts.iter_mut().filter(|l| typed_code(l)).for_each(|l| l.at -= COMMAND_GRACE);
            }),
            ("10 seconds after it began", true, false, &|h, t, c| {
                let old = began(1).expect("process 1") + COMMAND_GRACE;
                h.until("process 1 is old enough", |_| since_boot() >= old);
                TEST_SCOPE.set(vec![1, front(t)]);
                c.push(h.connect_as(1));
                h.state.turns.enter.as_mut().expect("an Enter").1 = Duration::ZERO;
            }),
            ("a letter for the Enter", false, false, &|h, t, c| {
                h.tap_key(KEY_A);
                connects(h, t, c);
            }),
        ];
        for (what, own, comes, typed) in cases {
            for raises in [false, true] {
                if raises && own {
                    continue;
                }
                let mut terminals = [(); 2].map(|()| Terminal::open("bash".as_ref(), &dir));
                let copy = running();
                let mut h = Harness::new();
                h.output("o", 1024, 768);
                let mut app = h.connect_as(copy.id() as i32);
                let open = h.map_toplevel(&mut app, "code", 300, 200);
                let mut clients = Vec::new();
                for t in terminals.iter().rev() {
                    let mut c = h.connect_as(t.pid());
                    let w = h.map_toplevel(&mut c, "foot", 400, 300);
                    h.state.focus_window(w.id);
                    clients.push(c);
                }
                lock(&LAUNCHES).retain(|l| !typed_code(l));
                h.tap_key(KEY_ENTER);
                typed(&mut h, &mut terminals, &mut clients);
                let terminal = h.state.focused;
                // The windows that come while nothing is typed, and whether each takes the keyboard.
                let mut order = vec![(false, comes), (false, false)];
                if own {
                    order.splice(0..0, [(true, comes), (true, comes)]);
                }
                for (nth, (own, comes)) in order.into_iter().enumerate() {
                    let c = if own { clients.last_mut().expect("the command") } else { &mut app };
                    let w = match raises {
                        true => {
                            c.token_on(0, open);
                            h.roundtrip(c);
                            let token = c.side.tokens.last().expect("a token").clone();
                            c.activate(&token, open);
                            h.roundtrip(c);
                            open
                        }
                        false => h.map_toplevel(c, "code", 300, 200),
                    };
                    let front = if comes { Some(w.id) } else { terminal };
                    assert_eq!(h.state.focused, front, "{what}, window {nth}, raised: {raises}");
                    h.state.focus_window(terminal.expect("the terminal"));
                }
                TEST_SCOPE.take();
                reap(copy);
            }
        }
    }

    #[test]
    fn a_versioned_screen_counts_as_a_multiplexer() {
        assert!(is_multiplexer("screen-5.0.1"));
        assert!(is_multiplexer("tmux"));
        assert!(!is_multiplexer("tmuxinator"));
        assert!(!is_multiplexer("bash"));
    }

    #[test]
    fn a_dialog_the_focused_window_owns_takes_focus_from_another_program() {
        let dialog = Arrival { client: Some(OTHER), lineage: STRANGER, ..Arrival::default() };
        let owner = editor_focused().map(|h| Holder { owns: true, ..h });
        assert!(takes_focus(&dialog, owner));
        let held = holder(true, owner);
        assert!(!takes_focus(&dialog, held));
    }

    #[test]
    fn a_note_takes_focus_only_with_a_token_and_its_box_from_its_focused_program() {
        let note = |n: Arrival<'static>| Arrival {
            client: Some(OTHER),
            lineage: STRANGER,
            note: true,
            ..n
        };
        assert!(!takes_focus(&note(Arrival::default()), None), "nobody focused");
        let launched = note(Arrival { launched: true, ..Arrival::default() });
        assert!(!takes_focus(&launched, None), "an autostart's launch");
        let activated = note(Arrival { activated: true, ..Arrival::default() });
        assert!(takes_focus(&activated, None), "a token");
        let notes_focused = Some(Holder { client: Some(OTHER), ..Holder::default() });
        assert!(takes_focus(&activated, notes_focused), "its focused note's +");
        let late = note(Arrival::default());
        assert!(
            !takes_focus(&late, notes_focused),
            "a kept note read late, behind the note being typed"
        );
        let confirm = note(Arrival { parented: true, ..Arrival::default() });
        assert!(takes_focus(&confirm, notes_focused), "a box of its program");
        assert!(!takes_focus(&confirm, editor_focused()), "behind another program");
    }

    #[test]
    fn the_focus_holder_is_the_focused_process_or_one_below_it() {
        assert!(holds_focus(&[500], None, editor_focused()));
        assert!(holds_focus(&[700, 500], None, editor_focused()), "a child");
        assert!(holds_focus(&[700], Some(500), editor_focused()), "in its session");
        assert!(!holds_focus(STRANGER, Some(800), editor_focused()));
        assert!(!holds_focus(&[500], None, holder(true, editor_focused())), "a dialog holds it");
        assert!(!holds_focus(&[500], None, None));
    }

    #[test]
    fn a_window_maps_behind_a_dialog_with_the_keyboard() {
        let held = holder(true, None);
        let stranger = Arrival { client: Some(OTHER), lineage: STRANGER, ..Arrival::default() };
        assert!(!takes_focus(&stranger, held));
        let launched = Arrival { launched: true, ..stranger };
        assert!(takes_focus(&launched, held));
        assert!(takes_focus(&stranger, holder(false, None)), "expected focus with no dialog");
    }

    #[test]
    fn a_window_mapping_while_the_taskbar_has_the_keys_asks_for_attention() {
        let held = holder(true, None);
        let stranger = Arrival { client: Some(OTHER), lineage: STRANGER, ..Arrival::default() };
        let mut activated = false;
        let verdict = on_map(false, true, true, &mut activated, |_| takes_focus(&stranger, held));
        assert_eq!(verdict, OnMap::Attention);
        let launched = Arrival { launched: true, ..stranger };
        let verdict = on_map(false, true, true, &mut activated, |_| takes_focus(&launched, held));
        assert_eq!(verdict, OnMap::Focus, "a window the bar launched takes focus");
    }

    #[test]
    fn a_pre_map_activation_focuses_one_map_only() {
        let weigh = |activated| {
            let new =
                Arrival { activated, client: Some(OTHER), lineage: STRANGER, ..Arrival::default() };
            takes_focus(&new, editor_focused())
        };
        let mut activated = true;
        assert_eq!(on_map(false, true, false, &mut activated, weigh), OnMap::Focus);
        assert!(!activated, "expected the activation used up");
        assert_eq!(on_map(false, true, false, &mut activated, weigh), OnMap::Behind);
    }

    #[test]
    fn a_window_mapping_under_the_lock_is_not_weighed() {
        let mut activated = true;
        let verdict = on_map(true, true, false, &mut activated, |_| panic!("weighed"));
        assert_eq!(verdict, OnMap::Locked);
        assert!(activated, "expected the activation kept");
        let verdict = on_map(false, false, false, &mut activated, |_| panic!("weighed"));
        assert_eq!(verdict, OnMap::Elsewhere);
    }

    /// A start of process 42.
    fn start(at: Instant) -> Launch {
        let (output, token, scope, app) = (None, None, None, None);
        Launch {
            pid: Some(42),
            at,
            turns: 0,
            output,
            token,
            scope,
            app,
            typed: None,
            closed: false,
        }
    }

    #[test]
    fn a_launch_is_taken_by_its_first_window_only() {
        let t0 = Instant::now();
        let mut v = vec![start(t0)];
        assert_eq!(
            take_launch(&mut v, &[43, 42], None, None, 0, t0),
            Some(start(t0)),
            "the child matches"
        );
        assert_eq!(take_launch(&mut v, &[44, 42], None, None, 0, t0), None, "taken already");
        v.push(start(t0));
        assert!(take_launch(&mut v, &[43, 1], Some(42), None, 0, t0).is_some(), "by its session");
    }

    #[test]
    fn a_launch_names_its_token_for_30_seconds() {
        let launch = |age: Duration| Launch {
            token: Some("id".into()),
            ..start(Instant::now().checked_sub(age).unwrap())
        };
        assert!(launch(Duration::ZERO).token_live("id"));
        assert!(!launch(Duration::ZERO).token_live("other"));
        assert!(!launch(LAUNCH_GRACE).token_live("id"));
    }

    #[test]
    fn a_launch_handed_back_is_taken_by_the_next_window() {
        // A pid no other test grants: the recorded launches are shared.
        let pid = 900_001;
        grant(pid, 0);
        let first = take_recorded_launch(&[pid], None, None, 0).expect("the first window takes it");
        assert_eq!(take_recorded_launch(&[pid], None, None, 0), None, "taken already");
        give_back(first.clone(), 2);
        assert_eq!(
            take_recorded_launch(&[pid], None, None, 2),
            Some(Launch { turns: 2, ..first }),
            "the next window takes the launch back with its time, at the count it was handed back"
        );
    }

    #[test]
    fn a_launch_taken_by_its_startup_id_is_left_for_the_process_that_took_it() {
        let launch = Launch { token: Some("id".into()), ..start(Instant::now()) };
        let left =
            |lineage: &[i32], session| launch.clone().left_by(lineage, session).pid.expect("a pid");
        assert_eq!(left(&[70, 7], Some(7)), 70, "by the id alone");
        assert_eq!(left(&[70, 42], Some(7)), 42, "a child of the start");
        assert_eq!(left(&[70, 7], Some(42)), 42, "in the session it leads");
        assert_eq!(left(&[], None), 42, "a process unknown");
    }

    #[test]
    fn a_launch_expires_after_the_grace() {
        let t0 = Instant::now();
        let mut v = vec![start(t0)];
        let late = t0 + LAUNCH_GRACE;
        assert_eq!(take_launch(&mut v, &[42], None, None, 0, late), None);
        assert!(v.is_empty());
    }

    #[test]
    fn a_launch_is_taken_only_while_the_turns_are_unchanged() {
        let t0 = Instant::now();
        let launch = Launch { turns: 3, ..start(t0) };
        let mut v = vec![launch.clone()];
        assert_eq!(take_launch(&mut v, &[42], None, None, 3, t0), Some(launch.clone()));
        for lineage in [&[42][..], &[43, 42]] {
            let mut v = vec![launch.clone()];
            assert_eq!(take_launch(&mut v, lineage, None, None, 4, t0), None, "turned");
            assert!(v.is_empty(), "{lineage:?} used it up");
        }
        let mut v = vec![launch.clone()];
        assert_eq!(take_launch(&mut v, &[44], None, None, 4, t0), None);
        assert_eq!(v, [launch], "a window it does not name leaves it alone");
    }

    #[test]
    fn a_bluetooth_device_s_prompt_takes_focus_and_its_other_windows_do_not() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let (_c, editor) = h.client("editor", 400, 300);
        h.state.focus_window(editor.id);
        let mut bt = h.connect_as(TEST_BLUETOOTH_PID);
        h.map_titled(&mut bt, "reprise.bluetooth", "Bluetooth Devices", (300, 200));
        assert_eq!(h.state.focused, Some(editor.id), "the devices window maps behind");
        h.state.focus_window(editor.id);
        h.map_titled(&mut bt, "reprise.bluetooth", "Bluetooth File Transfer", (300, 150));
        assert_eq!(
            h.state.focused,
            Some(editor.id),
            "an untagged window maps behind whatever its title"
        );
        let tag = crate::window::DEVICE_PROMPT_TAG;
        let prompt = h.map_dialog(&mut bt, "reprise.bluetooth", None, tag, (300, 150));
        assert_eq!(h.state.focused, Some(prompt.id));
        let place = h.state.win(prompt.id).and_then(|w| w.place_tag.clone());
        assert_eq!(place, None, "the tag names no place to keep");
        let buttons = h.state.win(prompt.id).map(|w| w.chrome().buttons);
        assert_eq!(
            buttons,
            Some(reprisekit::classic::frame::ButtonSet::Close),
            "a device-prompt has the close box alone"
        );
        let mut other = h.connect_as(i32::MAX - 3);
        h.state.focus_window(editor.id);
        h.map_dialog(&mut other, "reprise.bluetooth", None, tag, (300, 150));
        assert_eq!(h.state.focused, Some(editor.id), "another program's device-prompt maps behind");
    }

    #[test]
    fn the_keyrings_prompt_opens_on_top_with_the_keyboard_and_nobody_elses_does() {
        use reprisekit::classic::frame::ButtonSet;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let (_c, editor) = h.client("editor", 400, 300);
        h.state.set_maximized(editor.id, true);
        let typed = |h: &mut crate::harness::Harness| {
            h.state.focus_window(editor.id);
            h.tap_key(30);
        };
        typed(&mut h);
        h.state.keyring_grant.arm(Instant::now());
        for mut other in [h.connect_as(i32::MAX - 3), h.connect_sandboxed_as(TEST_PROMPTER_PID)] {
            h.map_toplevel(&mut other, "gcr-prompter", 300, 200);
            assert_eq!(h.state.focused, Some(editor.id), "another program's window");
        }
        let x = h.connect_x11();
        let fake = h.map_x11(&x, "gcr-prompter", 300, 200);
        h.state.win_mut(fake).unwrap().x11_pid = Some(TEST_PROMPTER_PID);
        assert_eq!(h.state.client_pid(fake), Some(TEST_PROMPTER_PID));
        assert_eq!(h.state.prompt_pid(fake), None, "an X11 window is no prompt");

        let mut gcr = h.connect_as(TEST_PROMPTER_PID);
        for armed in [true, false] {
            typed(&mut h);
            let prompt = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
            assert_eq!(h.state.focused, Some(prompt.id), "for the network agent: {armed}");
            assert!(crate::window::tests::above(&h, prompt.id, editor.id));
            let buttons = h.state.win(prompt.id).map(|x| x.chrome().buttons);
            assert_eq!(buttons, Some(ButtonSet::Close));
            let stage = h.state.keyring_grant.slot.map(|s| s.stage);
            assert_eq!(stage == Some(Stage::Mapped(prompt.id)), armed);
            h.tap_key(30);
            h.roundtrip(&mut gcr);
            assert_eq!(gcr.side.keys, [], "a key 0.1 s in reaches nothing");
        }

        let lapsed = Slot { serial: 1, at: Instant::now() - KEYRING_GRANT, stage: Stage::Armed };
        h.state.keyring_grant.slot = Some(lapsed);
        h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(h.state.keyring_grant.slot, Some(lapsed), "too late to be the agent's");
    }

    fn arm(h: &mut crate::harness::Harness) -> u64 {
        h.state.keyring_call(crate::tray::KeyringCall::Arm)
    }

    /// Withdraws prompt `serial` as reprise-netagent does: close, then disarm.
    fn withdraw(h: &mut crate::harness::Harness, serial: u64) {
        h.state.keyring_call(crate::tray::KeyringCall::Close(serial));
        h.state.keyring_call(crate::tray::KeyringCall::Disarm(serial));
    }

    /// A chooser focused, its client, and the keyring's prompter connected.
    fn chooser_and_prompter() -> (
        crate::harness::Harness,
        crate::harness::Toplevel,
        crate::harness::TestClient,
        crate::harness::TestClient,
    ) {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut net = h.connect_as(TEST_NETWORK_PID);
        let chooser = h.map_toplevel(&mut net, "reprise.network", 600, 440);
        h.state.focus_window(chooser.id);
        let gcr = h.connect_as(TEST_PROMPTER_PID);
        (h, chooser, net, gcr)
    }

    #[test]
    fn a_withdrawn_keyring_prompt_closes_only_its_own_slots_window() {
        use crate::tray::KeyringCall::{Close, Disarm};
        let (mut h, chooser, _net, mut gcr) = chooser_and_prompter();
        h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        h.state.keyring_call(Close(0));
        h.roundtrip(&mut gcr);
        assert!(gcr.side.closes.is_empty(), "an unarmed prompt stays");

        h.state.focus_window(chooser.id);
        let serial = arm(&mut h);
        let unlock = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(h.state.focused, Some(unlock.id));
        h.state.keyring_call(Close(serial.wrapping_add(1)));
        h.state.keyring_call(Disarm(serial.wrapping_sub(1)));
        h.roundtrip(&mut gcr);
        assert!(gcr.side.closes.is_empty());
        withdraw(&mut h, serial);
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.closes, [unlock.shell]);

        h.state.focus_window(chooser.id);
        let serial = arm(&mut h);
        h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        h.state.keyring_call(Disarm(serial));
        h.state.keyring_call(Close(serial));
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.closes.len(), 1, "an answered prompt stays");

        h.state.focus_window(chooser.id);
        let serial = arm(&mut h);
        h.state.keyring_call(Close(serial));
        h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.closes.len(), 1, "one that maps after the withdrawal stays");

        h.state.focus_window(chooser.id);
        let serial = arm(&mut h);
        let gone = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        h.state.unmap_window(gone.id);
        assert_eq!(h.state.keyring_grant.slot, None, "the unmap emptied the slot");
        h.state.keyring_call(Close(serial));
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.closes.len(), 1, "an unmapped prompt closes nothing");
    }

    #[test]
    fn keys_after_a_focused_keyring_prompt_closes_go_nowhere() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let (mut c, terminal) = h.client("terminal", 400, 300);
        let other = h.map_toplevel(&mut c, "editor", 400, 300);
        h.state.focus_window(terminal.id);
        h.state.focus_window(other.id);
        h.state.unmap_window(other.id);
        assert_eq!(h.state.focused, Some(terminal.id), "a window leaving hands the keyboard on");

        let mut gcr = h.connect_as(TEST_PROMPTER_PID);
        let serial = arm(&mut h);
        let unlock = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        h.state.focus_window(unlock.id);
        withdraw(&mut h, serial);
        h.state.unmap_window(unlock.id);
        assert_eq!(h.state.focused, None, "the closed prompt hands the keyboard to nobody");
        assert_eq!(h.state.keyring_grant.closed, None);
        h.map_toplevel(&mut c, "editor", 400, 300);
        assert_eq!(h.state.focused, None, "nor to a window that opens");

        h.state.pressed_into(None, Default::default());
        h.state.focus_window(terminal.id);
        let serial = arm(&mut h);
        let behind = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        h.state.focus_window(terminal.id);
        withdraw(&mut h, serial);
        h.state.destroy_window(behind.id);
        assert_eq!(
            h.state.focused,
            Some(terminal.id),
            "one the user turned from leaves the keyboard where it is"
        );
    }

    #[test]
    fn a_half_typed_password_goes_nowhere_once_another_programs_box_goes_by_itself() {
        use crate::harness::keys::{
            KEY_BACKSPACE, KEY_D, KEY_ENTER, KEY_ESC, KEY_LEFTALT, KEY_TAB,
        };
        type During = fn(&mut Harness, &mut TestClient, Toplevel);
        type Leave = fn(&mut Harness, TestClient, Toplevel);
        fn taps(h: &mut Harness, codes: &[u32]) {
            codes.iter().for_each(|&code| h.tap_key(code));
        }
        let closes: Leave = |h, mut c, b| {
            c.destroy(b);
            h.roundtrip(&mut c);
        };
        let ends: Leave = |h, c, _| {
            c.hang_up();
            h.until("the box goes", |s| s.windows.len() == 1);
        };
        let letter: During = |h, _, _| taps(h, &[KEY_D]);
        let access_key: During = |h, _, _| {
            h.tap_key(KEY_D);
            h.key(KEY_LEFTALT, true);
            h.tap_key(KEY_D);
            h.key(KEY_LEFTALT, false);
        };
        let clicked: During = |h, c, b| {
            h.tap_key(KEY_D);
            h.click_into(c, b);
        };
        let rows: [(&str, During, Leave, bool); 10] = [
            ("empty", |_, _, _| {}, closes, false),
            ("a letter", letter, closes, true),
            ("a letter, and its program ends", letter, ends, true),
            ("a letter taken out again", |h, _, _| taps(h, &[KEY_D, KEY_BACKSPACE]), closes, true),
            ("on to the next field", |h, _, _| taps(h, &[KEY_D, KEY_TAB]), closes, true),
            ("Enter", |h, _, _| taps(h, &[KEY_D, KEY_ENTER]), closes, false),
            ("a second try", |h, _, _| taps(h, &[KEY_D, KEY_ENTER, KEY_D]), closes, true),
            ("Esc", |h, _, _| taps(h, &[KEY_D, KEY_ESC]), closes, false),
            ("an access key", access_key, closes, false),
            ("Cancel clicked", clicked, closes, false),
        ];
        for pid in [TEST_PROMPTER_PID, TEST_LISTED_PROMPT_PID] {
            for (what, during, leaves, parks) in rows {
                let mut h = Harness::new();
                let (editor, _clients) = typed_into_editor(&mut h);
                let mut c = h.connect_as(pid);
                let b = h.map_modal_of(&mut c, "asks", None, (300, 200));
                assert_eq!(h.state.focused, Some(b.id), "{pid} {what}");
                let arm = h.state.keyring_grant.arm_of(b.id).unwrap();
                arm.focused(Instant::now() - reprisekit::controls::form::CONSENT_ARM);
                during(&mut h, &mut c, b);
                leaves(&mut h, c, b);
                assert_eq!(h.state.keys_nowhere, parks, "{pid} {what}");
                let holds = (!parks).then_some(editor);
                assert_eq!(h.state.focused, holds, "{pid} {what}");
            }
        }
    }

    #[test]
    fn keys_after_a_password_box_whose_program_ended_go_nowhere_until_the_person_acts() {
        use crate::harness::keys::{KEY_D, KEY_ENTER, KEY_LEFTALT, KEY_TAB};
        use crate::window::FIXED_DIALOG_TAG;
        const APP: &str = "org.example.App";
        type Then<'a> = &'a dyn Fn(&mut Harness, &mut TestClient, Toplevel);
        let mut h = Harness::new();
        h.output("o", 1024, 768);
        let mut portal = h.connect_as(TEST_PROMPT_PID);
        let chooser = h.map_dialog(&mut portal, APP, None, FIXED_DIALOG_TAG, (400, 300));
        let mark = reprisebus::tagmark::PASSWORD.onto(FIXED_DIALOG_TAG);
        let asks = h.map_dialog(&mut portal, APP, Some(chooser), &mark, (300, 150));
        assert_eq!(h.state.focused, Some(asks.id));
        portal.destroy(asks);
        h.roundtrip(&mut portal);
        assert_eq!(h.state.focused, Some(chooser.id), "Cancel goes back to the chooser");
        let asks = h.map_dialog(&mut portal, APP, Some(chooser), &mark, (300, 150));
        h.state.set_tag(asks.id, reprisebus::tagmark::WITHDRAWN);
        portal.destroy(asks);
        h.roundtrip(&mut portal);
        assert_eq!(h.state.focused, None, "a box that its program withdrew gives it to nobody");

        let mut h = Harness::new();
        h.output("o", 1024, 768);
        let (mut other, below) = h.client("other", 400, 300);
        let claims = h.map_dialog(&mut other, "other", None, &mark, (300, 150));
        h.state.set_tag(claims.id, reprisebus::tagmark::WITHDRAWN);
        other.destroy(claims);
        h.roundtrip(&mut other);
        assert_eq!(
            h.state.focused,
            Some(below.id),
            "a program that is no prompt's has no such say"
        );

        let left: Then = &|_, _, _| {};
        let maps: Then = &|h, c, _| _ = h.map_toplevel(c, APP, 200, 100);
        let token: Then = &|h, c, w| {
            let token = h.state.new_activation_token();
            c.activate(&token, w);
            h.roundtrip(c);
        };
        let asks_again: Then = &|h, _, _| {
            let mut portal = h.connect_as(TEST_PROMPT_PID);
            h.map_dialog(&mut portal, APP, None, FIXED_DIALOG_TAG, (400, 300));
            std::mem::forget(portal);
        };
        let locates: Then = &|h, _, _| crate::consent::tests::open_location_prompt(h);
        let panel: Then = &|h, _, _| {
            let mut c = h.connect();
            h.map_exclusive_layer_on(&mut c, None, Layer::Overlay);
            std::mem::forget(c);
        };
        let taps: Then = &|h, _, _| {
            let mut c = h.connect();
            c.input_method();
            let vk = c.virtual_keyboard();
            h.map_reserving_panel(&mut c, 40);
            h.click(1000.0, 20.0);
            c.vk_key(vk, KEY_D, true);
            c.vk_key(vk, KEY_D, false);
            h.roundtrip(&mut c);
            std::mem::forget(c);
        };
        for (what, then) in [
            ("it does nothing more", left),
            ("it opens a window", maps),
            ("it raises its window with a good token", token),
            ("it opens the chooser again", asks_again),
            ("it asks for the location", locates),
            ("a panel opens", panel),
            ("the person taps the on-screen keyboard", taps),
        ] {
            let mut h = Harness::new();
            h.output("o", 1024, 768);
            let (mut other, _) = h.client("other", 400, 300);
            let mut app = h.connect_in_flatpak_as(APP, i32::MAX - 1046);
            let w = h.map_toplevel(&mut app, APP, 400, 300);
            h.state.focus_window(w.id);
            let mut portal = h.connect_as(TEST_PROMPT_PID);
            let chooser = h.map_dialog(&mut portal, APP, None, FIXED_DIALOG_TAG, (400, 300));
            let asks = h.map_dialog(&mut portal, APP, Some(chooser), &mark, (300, 150));
            h.click_into(&mut portal, asks);
            h.tap_key(KEY_D);
            for c in [&mut app, &mut other] {
                h.roundtrip(c);
                c.side.keys.clear();
            }
            portal.hang_up();
            h.until("both windows go", |s| s.windows.len() == 2);
            then(&mut h, &mut app, w);
            for code in [KEY_D, KEY_ENTER] {
                h.tap_key(code);
            }
            for c in [&mut app, &mut other] {
                h.roundtrip(c);
                assert_eq!(c.side.keys, [], "{what}");
            }
            let s = &h.state;
            let holds = (s.focused, s.dialog_has_keyboard(), s.desktop_has_keyboard());
            assert_eq!(holds, (None, false, false), "{what}");
            assert_eq!(s.keyboard().current_focus(), None, "{what}");
            match what {
                "it does nothing more" => h.click_into(&mut app, w),
                "it opens a window" => {
                    h.key(KEY_LEFTALT, true);
                    h.tap_key(KEY_TAB);
                    h.key(KEY_LEFTALT, false);
                    assert!(h.state.focused.is_some(), "Alt+Tab gives the keyboard");
                }
                _ => {}
            }
        }
    }

    #[test]
    fn stat_fields_are_read_after_the_last_paren() {
        let stat =
            "1234 (a) b) (c) S 77 1234 88 34816 1234 4194560 1 0 0 0 5 6 0 0 20 0 1 0 9900 7";
        assert_eq!(parse_stat(stat), Some((77, 88, 9900)));
    }

    #[test]
    fn lineage_of_this_test_reaches_its_parent() {
        let me = std::process::id() as i32;
        let (chain, session) = lineage(me);
        assert_eq!(chain.first(), Some(&me));
        // SAFETY: getppid and getsid(0) only read this process's ids.
        let (ppid, sid) = unsafe { (libc::getppid(), libc::getsid(0)) };
        if ppid > 1 {
            assert_eq!(chain.get(1), Some(&ppid), "the parent comes second");
        }
        assert_eq!(session, Some(sid));

        let long = crate::harness::scratch_dir("lineage").join("Калькулятор");
        std::os::unix::fs::symlink("/bin/sh", &long).unwrap();
        let mut child = std::process::Command::new(&long)
            .args(["-c", "read x"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let comm = format!("/proc/{}/comm", child.id());
        reprisebus::testbus::until("the exec is done", || {
            std::fs::read(&comm).is_ok_and(|c| !c.is_ascii())
        });
        let (chain, _) = lineage(child.id() as i32);
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(chain.get(1), Some(&me), "a name the kernel cut inside a letter");
    }

    /// An editor holding the keyboard of `h`, typed into a moment ago, its client, and a client
    /// for a program `[focus] prompts` names by default.
    fn typed_into_editor(
        h: &mut crate::harness::Harness,
    ) -> (WindowId, [crate::harness::TestClient; 2]) {
        h.output("o", 800, 600);
        let (c, editor) = h.client("editor", 400, 300);
        h.tap_key(30);
        assert_eq!(h.state.focused, Some(editor.id));
        (editor.id, [c, h.connect_as(TEST_LISTED_PROMPT_PID)])
    }

    #[test]
    fn a_listed_programs_box_shown_again_at_once_after_keys_into_the_asker_is_armed_again() {
        let mut h = crate::harness::Harness::new();
        let (editor, [mut c, mut kio]) = typed_into_editor(&mut h);
        let login = h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200));
        crate::activation::tests::hide(&mut h, &mut kio, login);
        assert_eq!(h.state.focused, Some(editor), "the keyboard falls");
        h.tap_key(30);
        h.roundtrip(&mut c);
        h.resize_self(&mut kio, login, 300, 200);
        assert_eq!(h.state.focused, Some(login.id));
        assert!(
            h.state.keyring_grant.arm_of(login.id).is_some(),
            "keys reach it only after its arm delay"
        );
    }

    #[test]
    fn a_listed_programs_box_without_recent_input_is_a_prompt_once_it_has_the_keyboard() {
        // Every test shares the launches, so no other one names this process.
        const STARTED: i32 = i32::MAX - 6104;
        #[derive(PartialEq)]
        enum Then {
            Nothing,
            Pick,
            CloseFront,
            CloseLocked,
        }
        for (what, over_editor, modal, then, prompt) in [
            ("over an editor", true, true, Then::Nothing, false),
            ("over an editor, picked", true, true, Then::Pick, true),
            ("over an editor that closes", true, true, Then::CloseFront, true),
            ("over an editor that closes under the lock", true, true, Then::CloseLocked, true),
            ("no window open", false, true, Then::Nothing, true),
            ("no window open, not modal", false, false, Then::Nothing, false),
        ] {
            let mut h = Harness::new();
            let (mut kio, mut front) = if over_editor {
                let (editor, [c, kio]) = typed_into_editor(&mut h);
                h.state.turns.age_client_input(PROMPT_INPUT);
                (kio, Some((editor, c)))
            } else {
                h.output("o", 800, 600);
                (h.connect_as(TEST_LISTED_PROMPT_PID), None)
            };
            h.state.input_to_reprise();
            if then == Then::CloseLocked {
                crate::lockview::lock(&mut h.state);
            }
            let asks = match modal {
                true => h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200)),
                false => h.map_toplevel(&mut kio, "org.kde.kiod6", 300, 200),
            };
            let editor = front.as_ref().map(|(editor, _)| *editor);
            assert_eq!(h.state.focused, editor.or(Some(asks.id)), "{what}");
            match then {
                Then::Nothing => {}
                Then::Pick => h.state.pick_window(asks.id),
                Then::CloseFront | Then::CloseLocked => {
                    front = None;
                    h.dispatch();
                    crate::lockview::unlock(&mut h.state);
                }
            }
            grant(STARTED, h.state.turns.count());
            let mut c = h.connect_as(STARTED);
            let started = h.map_toplevel(&mut c, "started", 300, 200);
            let in_front = if prompt { asks.id } else { started.id };
            assert_eq!(h.state.focused, Some(in_front), "{what}, a started window opens");
            drop(front);
        }
    }

    #[test]
    fn a_listed_programs_box_takes_the_keyboard_until_the_first_input_after_log_on() {
        use crate::harness::keys::{KEY_CAPSLOCK, KEY_D, KEY_NUMLOCK};
        const WELCOME: i32 = i32::MAX - 6261;
        type First = fn(&mut Harness);
        let nothing: First = |_| {};
        let unlock: First = |h| {
            crate::lockview::lock(&mut h.state);
            h.tap_key(KEY_D);
            crate::lockview::unlock(&mut h.state);
        };
        fn remote_tap(h: &mut Harness, code: u32) {
            h.remote_key(code, true);
            h.remote_key(code, false);
        }
        let rows: [(&str, &str, First, bool); 7] = [
            ("nothing yet", "editor", nothing, true),
            ("a remote client's Num Lock", "editor", |h| remote_tap(h, KEY_NUMLOCK), true),
            ("a remote client's Caps Lock", "editor", |h| remote_tap(h, KEY_CAPSLOCK), true),
            ("a remote client's letter", "editor", |h| remote_tap(h, KEY_D), false),
            ("the computer's own Num Lock", "editor", |h| h.tap_key(KEY_NUMLOCK), false),
            ("a key into the lock", "editor", unlock, false),
            ("Welcome is up", "reprise.welcome", nothing, false),
        ];
        for (locked, (what, app, first, takes)) in
            [false, true].into_iter().flat_map(|l| rows.map(|r| (l, r)))
        {
            let mut h = Harness::new();
            h.output("o", 800, 600);
            if locked {
                crate::lockview::lock(&mut h.state);
            }
            grant(WELCOME, crate::activation::LOGIN_TURNS);
            let mut c = h.connect_as(WELCOME);
            let front = h.map_toplevel(&mut c, app, 400, 300);
            first(&mut h);
            h.state.turns.age_client_input(PROMPT_INPUT);
            let mut kio = h.connect_as(TEST_LISTED_PROMPT_PID);
            let asks = h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200));
            crate::lockview::unlock(&mut h.state);
            let want = if takes { asks.id } else { front.id };
            assert_eq!(h.state.focused, Some(want), "{what}, locked {locked}");
        }
    }

    #[test]
    fn a_modal_box_of_a_program_left_off_the_list_maps_behind() {
        let mut h = crate::harness::Harness::new();
        let (editor, [_c, mut kio]) = typed_into_editor(&mut h);
        h.state.config.focus.prompts.clear();
        h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200));
        assert_eq!(h.state.focused, Some(editor), "an empty list names no program");
        let mut stranger = h.connect_as(i32::MAX - 8);
        h.state.config.focus = Default::default();
        h.map_modal_of(&mut stranger, "stranger", None, (300, 200));
        assert_eq!(
            h.state.focused,
            Some(editor),
            "a parentless, tokenless box of an unlisted program maps behind"
        );
    }

    #[test]
    fn a_listed_programs_window_that_is_not_modal_maps_behind() {
        let mut h = crate::harness::Harness::new();
        let (editor, [_c, mut kio]) = typed_into_editor(&mut h);
        h.map_toplevel(&mut kio, "org.kde.kiod6", 300, 200);
        assert_eq!(h.state.focused, Some(editor), "only a modal box takes the keyboard");
    }

    #[test]
    fn a_listed_programs_box_drops_a_key_inside_its_arm_and_takes_one_after() {
        use reprisekit::controls::form::CONSENT_ARM;
        let mut h = crate::harness::Harness::new();
        let (_, [_c, mut kio]) = typed_into_editor(&mut h);
        let login = h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200));
        h.tap_key(30);
        h.roundtrip(&mut kio);
        assert_eq!(kio.side.keys, [], "a key 0.1 s in reaches nothing");
        let arm = h.state.keyring_grant.arm_of(login.id).unwrap();
        arm.focused(Instant::now() - CONSENT_ARM);
        h.tap_key(30);
        h.roundtrip(&mut kio);
        assert_eq!(kio.side.keys, [(30, true), (30, false)], "a key after the arm types");
    }

    #[test]
    fn a_sandboxed_clients_modal_box_maps_behind() {
        let mut h = crate::harness::Harness::new();
        let (editor, _clients) = typed_into_editor(&mut h);
        let mut app = h.connect_sandboxed_as(TEST_LISTED_PROMPT_PID);
        h.map_modal_of(&mut app, "org.kde.kiod6", None, (300, 200));
        assert_eq!(h.state.focused, Some(editor));
    }

    #[test]
    fn a_listed_programs_box_maps_behind_while_a_reprise_dialog_has_the_keyboard() {
        let mut h = crate::harness::Harness::new();
        let (_, [_c, mut kio]) = typed_into_editor(&mut h);
        crate::fsjobs::setup(&mut h.state);
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        assert!(h.state.dialogs.active);
        let login = h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200));
        assert_ne!(h.state.focused, Some(login.id), "the box maps behind");
        assert!(h.state.dialogs.active, "Run keeps the keyboard");
    }

    #[test]
    fn a_listed_programs_box_behind_a_granted_keyring_prompt_leaves_its_arm() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut net = h.connect_as(TEST_NETWORK_PID);
        h.map_toplevel(&mut net, "reprise.network", 600, 440);
        h.tap_key(30);
        h.state.keyring_grant.arm(Instant::now());
        let mut gcr = h.connect_as(TEST_PROMPTER_PID);
        let prompt = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(h.state.focused, Some(prompt.id));
        let mut kio = h.connect_as(TEST_LISTED_PROMPT_PID);
        let login = h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200));
        assert_eq!(h.state.focused, Some(prompt.id), "the login box waits for the keyboard");
        assert!(h.state.keyring_grant.arm_of(prompt.id).is_some());
        assert!(h.state.keyring_grant.arm_of(login.id).is_some());
        h.state.keyring_grant.forget(login.id);
        assert!(h.state.keyring_grant.arm_of(prompt.id).is_some());
    }
}
