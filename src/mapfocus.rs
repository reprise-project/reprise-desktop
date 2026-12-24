//! Whether a toplevel takes the keyboard when it first maps: when it presents a trusted activation token, belongs to or is owned by the focused window's program, Reprise just started or clicked its program and the user has not turned since, follows its program's window that just left with the keyboard, is the next window of the program that took a drop within [`crate::activation::PICK_GRACE`], before the user turned or gave input to another client (the same grace in which that program could already raise its windows with a token it minted), is one of Reprise's own prompts (a Bluetooth device's, and the key box of a network the user is joining, included), is the prompter's first window while reprise-netagent's grant is armed (5 s at most, ended with its prompt), whichever program asked the prompter for it, and the network program or its agent holds the keyboard ([`KeyringGrant::map`]), is a modal box of a `[focus] prompts` program right after the user's input ([`runs_listed_prompt`], [`PROMPT_INPUT`]), or nothing has focus and the user did not press the desktop since. A sticky note is the exception: it takes the keyboard only with a token (or a handover from its own program's window that left with the keyboard or was asked to close), never through a drop, so one restored at login or read late never holds it unasked. Any other window maps behind the focused one, so a background program cannot pop up mid-typing and read the keys.
//!
//! A window shown again within 0.5 s of hiding keeps the keyboard and its stacking place while the
//! keyboard is still on the window it fell to and the user only typed into that window since
//! (`LastFrame::keeps_focus`), and a prompt keeps its input guard. A main window made again in a
//! hidden or closed one's place within those 0.5 s keeps them the same way
//! ([`Departure::made_again_by`]): drawn by the same Wayland connection with the same app id and
//! title, or by the same X11 process under the same class, in the same X window or with the same
//! title (the same X window of the same class where X-Resource names neither process). It is
//! placed as a new window: the departed one's frame, maximized and fullscreen state stay behind.
//! A new window takes the newest departure it matches and each departure has one heir. A box (a
//! window another one owns, a modal or a tagged dialog) leaves no departure, since it closes once
//! answered: the program's next box follows the handover ([`Handover`]).

use crate::mutex::lock;
use crate::window::WindowId;
use reprisefs::apps::DesktopId;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a launch lets its program's first window take focus. Matches
/// an activation token's lifetime (`activation::TOKEN_LIFETIME`).
pub const LAUNCH_GRACE: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub pid: i32,
    pub at: Instant,
    /// The user's turn count (`activation::Turns`) when Reprise started or asked `pid`; its
    /// windows take the launch only while the count is unchanged.
    pub turns: u64,
    /// The connector of the screen the start was made on; its windows open there.
    pub output: Option<String>,
    /// The activation token the start was handed. An X11 window that presents it as its startup
    /// id is the start's, whatever its process descends from.
    pub token: Option<String>,
}

/// Every launch still within `LAUNCH_GRACE` that has not mapped a window.
/// A static rather than a `Server` field so `spawn` can record into it.
static LAUNCHES: Mutex<Vec<Launch>> = Mutex::new(Vec::new());

/// Records `pid`, a process Reprise just started, or a running one it asked to act (a tray click,
/// a notification action, a search result), at the user's turn count `turns` ([`Launch::turns`]).
pub fn grant(pid: i32, turns: u64) {
    grant_on(pid, turns, None, None);
}

/// [`grant`] for a start made on the screen with connector `output`, handed `token`.
pub fn grant_on(pid: i32, turns: u64, output: Option<String>, token: Option<String>) {
    if pid <= 0 {
        return;
    }
    let mut v = lock(&LAUNCHES);
    let now = Instant::now();
    v.retain(|l| now.duration_since(l.at) < LAUNCH_GRACE);
    v.push(Launch {
        pid,
        at: now,
        turns,
        output,
        token,
    });
}

impl Launch {
    /// Whether it started the process of `lineage` in `session`, or handed out the token
    /// `startup` ([`Launch::token`]).
    fn names(&self, lineage: &[i32], session: Option<i32>, startup: Option<&str>) -> bool {
        lineage.contains(&self.pid)
            || session == Some(self.pid)
            || startup.is_some_and(|id| self.names_token(id))
    }

    /// Whether the session made it on its own, not the user.
    pub fn at_login(&self) -> bool {
        self.turns == crate::activation::LOGIN_TURNS
    }

    /// This launch, left for the next window of the process of `lineage`: one that took it by its
    /// startup id alone is the only one to present that id.
    pub fn left_by(self, lineage: &[i32], session: Option<i32>) -> Launch {
        let pid = (lineage.first()).filter(|_| !self.names(lineage, session, None));
        Launch {
            pid: pid.copied().unwrap_or(self.pid),
            ..self
        }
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

/// Drop the expired launches and take the one `lineage`, `session` or `startup` names
/// ([`Launch::names`]), at turn count `turns`.
/// A launch the user turned away from since is dropped by the first window that names it, so
/// neither its process nor the processes it starts take it later. Every child Reprise starts leads
/// its own session, so `session` still names the launch once the process between has exited.
pub fn take_launch(
    launches: &mut Vec<Launch>,
    lineage: &[i32],
    session: Option<i32>,
    startup: Option<&str>,
    turns: u64,
    now: Instant,
) -> Option<Launch> {
    let named = |l: &Launch| l.names(lineage, session, startup);
    let refused = |l: &Launch| named(l) && l.turns != turns;
    launches.retain(|l| now.duration_since(l.at) < LAUNCH_GRACE && !refused(l));
    let i = launches.iter().position(named)?;
    Some(launches.remove(i))
}

/// The screen connector of the launch still within `LAUNCH_GRACE` that `lineage`, `session` or
/// `startup` names, whatever the user turned to since: a window opens where it was started.
pub fn launch_output(
    lineage: &[i32],
    session: Option<i32>,
    startup: Option<&str>,
) -> Option<String> {
    let now = Instant::now();
    (lock(&LAUNCHES).iter().rev())
        .filter(|l| now.duration_since(l.at) < LAUNCH_GRACE)
        .find(|l| l.names(lineage, session, startup))
        .and_then(|l| l.output.clone())
}

/// Starts of a desktop entry, each one's entry, screen connector and time. A start the program
/// hands to its running copy, over D-Bus or by its own means, leaves no process of Reprise's to
/// follow; its program's first window to map after it opens on its screen. Only the event loop's
/// thread records and reads them, so each test's harness keeps its own.
type AppStarts = std::cell::RefCell<Vec<(DesktopId, String, Instant)>>;
thread_local! {
    static APP_STARTS: AppStarts = const { std::cell::RefCell::new(Vec::new()) };
}

/// Records a start of `app` made on the screen with connector `output`.
pub fn app_start_on(app: &DesktopId, output: Option<String>) {
    let Some(output) = output else {
        return;
    };
    let now = Instant::now();
    APP_STARTS.with_borrow_mut(|v| {
        v.retain(|(a, _, at)| now.duration_since(*at) < LAUNCH_GRACE && a != app);
        v.push((app.clone(), output, now));
    });
}

/// The screen connector of the start of `app` still within `LAUNCH_GRACE` ([`app_start_on`]).
pub fn app_start_output(app: &DesktopId) -> Option<String> {
    let now = Instant::now();
    APP_STARTS.with_borrow(|v| {
        (v.iter())
            .find(|(a, _, at)| a == app && now.duration_since(*at) < LAUNCH_GRACE)
            .map(|(_, o, _)| o.clone())
    })
}

/// Drops the start of `app`, whose window just mapped.
pub fn app_start_mapped(app: &DesktopId) {
    APP_STARTS.with_borrow_mut(|v| v.retain(|(a, _, _)| a != app));
}

pub fn take_recorded_launch(
    lineage: &[i32],
    session: Option<i32>,
    startup: Option<&str>,
    turns: u64,
) -> Option<Launch> {
    let mut v = lock(&LAUNCHES);
    take_launch(&mut v, lineage, session, startup, turns, Instant::now())
}

/// The launch [`take_recorded_launch`] would take for a window without a startup id, left in place.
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
        .find(|l| l.pid == pid && l.turns == turns && now.duration_since(l.at) < LAUNCH_GRACE)
        .cloned()
}

/// Hand a taken launch back at turn count `turns`, keeping its time: its window withdrew while it
/// still had the focus, so every turn since went to its program or to Reprise. The program's next
/// window (after a toolkit's first map, a splash, a chooser) takes the focus in its place.
pub fn give_back(launch: Launch, turns: u64) {
    let mut v = lock(&LAUNCHES);
    if Instant::now().duration_since(launch.at) < LAUNCH_GRACE {
        v.push(Launch { turns, ..launch });
    }
}

/// How long after a window leaves with the keyboard a window of its program maps with it in its
/// place: the box a program puts up once the one before it is answered.
pub const HANDOVER: Duration = Duration::from_secs(1);

/// How long after the user's last press or key a box about a file handed over from elsewhere opens
/// without the keyboard.
pub const JUST_TYPED: Duration = Duration::from_secs(10);

/// How long after a close asked from outside a window (`State::note_close_asked`) a window of
/// its program maps with the keyboard: the save prompt it answers with.
pub const CLOSE_ANSWER: Duration = Duration::from_secs(5);

/// A program whose window left while it had the keyboard, whose window was asked to close from
/// another window ([`CLOSE_ANSWER`]), or that took a drop: its Wayland connection or X11 process
/// (`client`), the window that holds the keyboard meanwhile (`heir`), the user's turn count then,
/// when, and for how long its next window may take the keyboard.
#[derive(Clone, Copy, Debug)]
pub struct Handover {
    pub client: usize,
    pub heir: Option<crate::window::WindowId>,
    pub turns: u64,
    /// The user's input count then, where any input since ends it: X11 programs share a
    /// connection, so going from one to another is no turn.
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
    /// The session its process is in. A program that double-forks its
    /// children (a file manager opening a file) leaves them under init but
    /// in its own session.
    pub session: Option<i32>,
    pub launched: bool,
    /// A prompt another program or device asked for ([`is_prompt_window`], [`KeyringGrant::map`]).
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
    /// The focused window owns the new one, up its owner chain: a dialog
    /// another program draws for it, as a portal's print dialog is made
    /// the child of its caller through xdg-foreign.
    pub owns: bool,
}

/// Whether a toplevel mapping while `focused` holds the keyboard takes it.
/// `None` means no window has focus. A program owns the focused window when
/// it shares its Wayland connection, or its process is the focused one's,
/// descends from it or sits in the session it leads (a dialog, a second
/// window, a program it started). A
/// window the focused one owns takes it too, whichever program draws it. A sticky note takes it
/// only by the user's act: a token (its own note's + asks one on the click); a note its program
/// shows unasked (an autostart restoring it, kept notes read late) maps behind. A box of a note
/// takes it from the focused program.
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
    if reprise {
        Some(Holder::default())
    } else {
        window
    }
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
    /// Under the lock: placed but not focused; `unlock` hands the keyboard
    /// back.
    Locked,
    Elsewhere,
    Focus,
    Behind,
    /// Behind the taskbar's keys: on top, its task button asking for
    /// attention, the keyboard left on the bar.
    Attention,
}

/// How a toplevel mapping shown (on the current desktop, no owner hidden)
/// or not treats the keyboard. `activated` is a trusted activation it presented before
/// the map. A map that may focus at all hands it to `weigh`
/// (`takes_focus`) and uses it up, so the window's next map has to earn
/// the focus again. One that may not while the taskbar has the keyboard
/// (`bar_keys`) asks for attention.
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

/// The parent pid and session id from the text of `/proc/<pid>/stat`.
/// `comm` sits in parentheses and may hold spaces or `)`, so the fields
/// are read after the last `)`.
fn parse_stat(stat: &str) -> Option<(i32, i32)> {
    let rest = &stat[stat.rfind(')')? + 1..];
    let mut f = rest.split_whitespace();
    let ppid = f.nth(1)?.parse().ok()?;
    let session = f.nth(1)?.parse().ok()?;
    Some((ppid, session))
}

/// Deepest ancestry `lineage` follows; a real chain is a handful deep.
const MAX_LINEAGE: usize = 32;

pub fn lineage(pid: i32) -> (Vec<i32>, Option<i32>) {
    let read = |p: i32| {
        std::fs::read_to_string(format!("/proc/{p}/stat"))
            .ok()
            .and_then(|s| parse_stat(&s))
    };
    let mut chain = vec![pid];
    let first = read(pid);
    let mut next = first.map(|(ppid, _)| ppid);
    while let Some(p) = next
        && p > 1
        && chain.len() < MAX_LINEAGE
    {
        chain.push(p);
        next = read(p).map(|(ppid, _)| ppid);
    }
    (chain, first.map(|(_, sid)| sid))
}

/// Whether the root of `lineage`, a server detached under init, runs the
/// same program as a process below `focused`: a terminal multiplexer whose
/// client sits in the focused terminal, so a program started in one of its
/// panes was started from that terminal. Scans `/proc`, so a host asks it
/// only once every cheaper check has failed.
pub fn serves(lineage: &[i32], focused: i32) -> bool {
    let exe = |p: i32| {
        let exe = std::fs::read_link(format!("/proc/{p}/exe")).ok()?;
        Some((exe, reprisefs::multicall::program_of(p)))
    };
    let Some(&root) = lineage.last().filter(|_| lineage.len() < MAX_LINEAGE) else {
        return false;
    };
    let Some(server) = exe(root) else {
        return false;
    };
    descendants(focused)
        .into_iter()
        .any(|p| p != root && exe(p).as_ref() == Some(&server))
}

/// Terminal multiplexer servers by executable name; a versioned name (`screen-5.0.1`) counts.
const MULTIPLEXERS: &[&str] = &["tmux", "screen", "zellij", "abduco", "dtach"];

/// [`serves`] for a root that runs a known terminal multiplexer: the narrower rule a hand-off
/// token is minted by, so a detached script running a shell the terminal also runs gets none.
pub fn serves_multiplexer(lineage: &[i32], focused: i32) -> bool {
    let Some(&root) = lineage.last() else {
        return false;
    };
    let multiplexer = std::fs::read_link(format!("/proc/{root}/exe"))
        .ok()
        .and_then(|exe| Some(exe.file_name()?.to_str()?.to_owned()))
        .is_some_and(|name| is_multiplexer(&name));
    multiplexer && serves(lineage, focused)
}

fn is_multiplexer(name: &str) -> bool {
    MULTIPLEXERS.iter().any(|m| {
        name.strip_prefix(m)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
    })
}

/// Every process below `pid`, read from `/proc`.
fn descendants(pid: i32) -> Vec<i32> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let parents: Vec<(i32, i32)> = dir
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<i32>().ok())
        .filter_map(|p| {
            let stat = std::fs::read_to_string(format!("/proc/{p}/stat")).ok()?;
            Some((p, parse_stat(&stat)?.0))
        })
        .collect();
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

/// Whether process `pid` is the drives applet, whose passphrase box waits for the password box its
/// unlock may need.
pub fn asks_passphrases(pid: i32) -> bool {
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

/// The installed programs whose boxes marked by [`reprisebus::passwordbox`] queue with the prompts.
const PASSWORD_BOXES: &[&str] = &[
    "reprise-accounts",
    "reprise-docview",
    "reprise-explorer",
    "reprise-netagent",
    "reprise-network",
];

/// Whether process `pid` runs one of [`PASSWORD_BOXES`].
pub fn asks_passwords(pid: i32) -> bool {
    PASSWORD_BOXES.iter().any(|p| runs_installed(pid, p))
}

/// The installed program each of whose windows is a box for a key: reprise-netagent, whose box
/// that maps behind the focused window carries no tag.
const KEY_BOXES: &str = "reprise-netagent";

/// Whether a window of process `pid` may hold a prompt that arms as the keyboard enters it: an
/// [`is_prompt_window`], any window of [`KEY_BOXES`], or a dialog (`dialog`: it has a parent) of
/// a [`PROMPT_DIALOGS`] program.
pub fn arms_on_enter(pid: i32, device_prompt: bool, dialog: bool) -> bool {
    is_prompt_window(pid, device_prompt)
        || runs_installed(pid, KEY_BOXES)
        || dialog && PROMPT_DIALOGS.iter().any(|p| runs_installed(pid, p))
}

/// The Secret Service's system prompter, which draws the keyring's unlock prompt, at its
/// install path on Arch and on Debian.
const KEYRING_PROMPTERS: &[&str] = &["/usr/lib/gcr-prompter", "/usr/libexec/gcr-prompter"];

/// The installed programs any window of which may hand the keyboard to the keyring's prompt.
const KEYRING_CALLERS: &[&str] = &["reprise-network", "reprise-netagent"];

pub use reprisebus::view::KEYRING_GRANT;

/// Where reprise-netagent's keyring prompt is ([`KeyringGrant`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Waiting for the prompter's next window.
    Armed,
    /// Shown in `window`, which took the keyboard when `focus`.
    Mapped { window: WindowId, focus: bool },
    /// Withdrawn before its window mapped: that window is closed as it maps.
    Withdrawn,
}

/// reprise-netagent's prompt `serial`, armed `at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    pub serial: u64,
    pub at: Instant,
    pub stage: Stage,
}

/// What a window mapping is to the keyring prompt's slot ([`KeyringGrant::map`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyringMap {
    /// Not the prompter's, or the slot waits for no window.
    None,
    /// Prompt `serial`'s window, which takes the keyboard when `focus`.
    Prompt { serial: u64, focus: bool },
    /// A withdrawn prompt's window, to be closed at once.
    Withdrawn,
}

/// The one keyring prompt reprise-netagent has in flight, from its arm until it is over. The
/// compositor cannot tell which prompt a prompter window shows, so the prompter's first window
/// after the arm, within [`KEYRING_GRANT`], counts as the slot's. An arm while a withdrawn prompt
/// still waits for its window is held until that window came or can no longer come, so netagent's
/// next prompt never fills an old slot. A slot still waiting for its window at [`KEYRING_GRANT`]
/// after its arm has lapsed and holds nothing.
#[derive(Debug)]
pub struct KeyringGrant {
    /// Starts at random, so a serial from before a compositor restart names no slot after it.
    last: u64,
    pub slot: Option<Slot>,
    /// An arm held behind a withdrawn prompt, answered with its serial once that slot ends, and
    /// when it came.
    pub held: Option<(async_channel::Sender<u64>, Instant)>,
    /// The timer that ends a withdrawn slot as it lapses.
    pub lapse: Option<smithay::reexports::calloop::RegistrationToken>,
    /// A prompt window closed on its withdrawal: leaving with the keyboard, it hands it to nobody.
    pub closed: Option<WindowId>,
    /// The windows a grant or `[focus] prompts` gave the keyboard, until each unmaps, and their
    /// arms: keys and presses reach one only [`reprisekit::controls::form::CONSENT_ARM`] after each
    /// time it gets the keyboard, so typing meant for the window it opened over doesn't land in it.
    arms: Vec<(WindowId, reprisekit::controls::form::Arm)>,
}

impl Default for KeyringGrant {
    fn default() -> Self {
        use std::hash::BuildHasher;
        KeyringGrant {
            last: std::collections::hash_map::RandomState::new().hash_one(0u8),
            slot: None,
            held: None,
            lapse: None,
            closed: None,
            arms: Vec::new(),
        }
    }
}

impl KeyringGrant {
    /// The slot at `now`, emptied first when it waited for its window past [`KEYRING_GRANT`].
    fn live(&mut self, now: Instant) -> Option<&mut Slot> {
        let lapsed = self.slot.is_some_and(|s| {
            !matches!(s.stage, Stage::Mapped { .. })
                && now.saturating_duration_since(s.at) >= KEYRING_GRANT
        });
        if lapsed {
            self.slot = None;
        }
        self.slot.as_mut()
    }

    /// Until when an arm at `now` is held: a withdrawn prompt's window may come until then.
    pub fn busy_until(&mut self, now: Instant) -> Option<Instant> {
        let s = self.live(now)?;
        (s.stage == Stage::Withdrawn).then_some(s.at + KEYRING_GRANT)
    }

    /// Arms a new prompt at `now` in place of the slot's; its serial.
    pub fn arm(&mut self, now: Instant) -> u64 {
        self.last = self.last.wrapping_add(1);
        self.slot = Some(Slot {
            serial: self.last,
            at: now,
            stage: Stage::Armed,
        });
        self.last
    }

    /// Ends prompt `serial`, answered or failed; true when it was still waiting for its window. A
    /// withdrawn prompt keeps waiting.
    pub fn disarm(&mut self, serial: u64, now: Instant) -> bool {
        let Some(s) = self.live(now).filter(|s| s.serial == serial) else {
            return false;
        };
        let waiting = match s.stage {
            Stage::Withdrawn => return false,
            stage => stage == Stage::Armed,
        };
        self.slot = None;
        waiting
    }

    /// Withdraws prompt `serial`: its window, for the caller to close, or with none mapped yet, the
    /// slot turns [`Stage::Withdrawn`].
    pub fn close(&mut self, serial: u64, now: Instant) -> Option<WindowId> {
        let s = self.live(now).filter(|s| s.serial == serial)?;
        match s.stage {
            Stage::Armed => {
                s.stage = Stage::Withdrawn;
                None
            }
            Stage::Mapped { window, .. } => {
                self.slot = None;
                self.closed = Some(window);
                Some(window)
            }
            Stage::Withdrawn => None,
        }
    }

    /// What window `w` of `pid`, mapping at `now` while `focused` holds the keyboard, is to the
    /// slot. It takes the keyboard only from a [`KEYRING_CALLERS`] window.
    pub fn map(&mut self, pid: i32, w: WindowId, focused: Option<i32>, now: Instant) -> KeyringMap {
        if !runs_prompter(pid) {
            return KeyringMap::None;
        }
        let Some(s) = self.live(now) else {
            return KeyringMap::None;
        };
        match s.stage {
            Stage::Armed => {
                let focus =
                    focused.is_some_and(|f| KEYRING_CALLERS.iter().any(|p| runs_installed(f, p)));
                s.stage = Stage::Mapped { window: w, focus };
                let serial = s.serial;
                if focus {
                    self.arm_window(w);
                }
                KeyringMap::Prompt { serial, focus }
            }
            Stage::Withdrawn => {
                self.slot = None;
                KeyringMap::Withdrawn
            }
            Stage::Mapped { .. } => KeyringMap::None,
        }
    }

    /// Whether `w` is the slot's window and took the keyboard through it.
    pub fn focuses(&self, w: WindowId) -> bool {
        self.slot.is_some_and(|s| {
            s.stage
                == Stage::Mapped {
                    window: w,
                    focus: true,
                }
        })
    }

    pub fn forget(&mut self, w: WindowId) {
        if self
            .slot
            .is_some_and(|s| matches!(s.stage, Stage::Mapped { window, .. } if window == w))
        {
            self.slot = None;
        }
        if self.closed == Some(w) {
            self.closed = None;
        }
        self.arms.retain(|(a, _)| *a != w);
    }

    /// Gives window `w` an arm, as a grant or `[focus] prompts` gives it the keyboard.
    pub fn arm_window(&mut self, w: WindowId) {
        if self.arm_ref(w).is_none() {
            self.arms.push((w, Default::default()));
        }
    }

    /// The arm of window `w`, when a grant gave it the keyboard.
    pub fn arm_of(&mut self, w: WindowId) -> Option<&mut reprisekit::controls::form::Arm> {
        (self.arms.iter_mut())
            .find(|(a, _)| *a == w)
            .map(|(_, arm)| arm)
    }

    /// [`KeyringGrant::arm_of`], read only.
    pub fn arm_ref(&self, w: WindowId) -> Option<&reprisekit::controls::form::Arm> {
        (self.arms.iter())
            .find(|(a, _)| *a == w)
            .map(|(_, arm)| arm)
    }
}

/// Whether process `pid` runs one of [`KEYRING_PROMPTERS`].
pub fn runs_prompter(pid: i32) -> bool {
    use std::os::unix::ffi::OsStrExt;
    #[cfg(test)]
    if pid == TEST_PROMPTER_PID {
        return true;
    }
    std::fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| {
        let exe = exe.as_os_str().as_bytes();
        let exe = exe.strip_suffix(b" (deleted)").unwrap_or(exe);
        KEYRING_PROMPTERS.iter().any(|p| exe == p.as_bytes())
    })
}

fn runs_installed(pid: i32, program: &str) -> bool {
    #[cfg(test)]
    match pid {
        TEST_BLUETOOTH_PID => return program == "reprise-bluetooth",
        TEST_NETWORK_PID => return program == "reprise-network",
        TEST_DRIVES_PID => return program == "reprise-drives",
        TEST_NETAGENT_PID => return program == "reprise-netagent",
        _ => {}
    }
    crate::inputproto::runs_installed(pid, program)
}

/// In tests, the pid [`is_prompt_window`] takes for the installed reprise-bluetooth.
#[cfg(test)]
pub const TEST_BLUETOOTH_PID: i32 = i32::MAX - 2;

/// In tests, the pids [`KeyringGrant::map`] takes for the installed reprise-network and
/// reprise-netagent and the keyring's prompter.
#[cfg(test)]
pub const TEST_NETWORK_PID: i32 = i32::MAX - 4;
/// In tests, the pid taken for the installed reprise-drives.
#[cfg(test)]
pub const TEST_DRIVES_PID: i32 = i32::MAX - 9;
#[cfg(test)]
pub const TEST_NETAGENT_PID: i32 = i32::MAX - 6;
#[cfg(test)]
pub const TEST_PROMPTER_PID: i32 = i32::MAX - 5;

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
mod tests {
    use super::*;

    const EDITOR: usize = 0x10;
    const OTHER: usize = 0x20;

    fn editor_focused() -> Option<Holder> {
        Some(Holder {
            client: Some(EDITOR),
            pid: Some(500),
            owns: false,
        })
    }

    const STRANGER: &[i32] = &[900, 800];

    #[test]
    fn a_background_window_maps_without_focus() {
        let new = Arrival {
            client: Some(OTHER),
            lineage: STRANGER,
            ..Arrival::default()
        };
        assert!(!takes_focus(&new, editor_focused()), "expected no focus");
    }

    #[test]
    fn an_activated_window_takes_focus() {
        let new = Arrival {
            activated: true,
            client: Some(OTHER),
            lineage: STRANGER,
            ..Arrival::default()
        };
        assert!(takes_focus(&new, editor_focused()), "expected focus");
    }

    #[test]
    fn a_second_window_of_the_focused_client_takes_focus() {
        let new = Arrival {
            client: Some(EDITOR),
            lineage: &[500, 1],
            ..Arrival::default()
        };
        assert!(takes_focus(&new, editor_focused()), "expected focus");
    }

    #[test]
    fn an_x11_window_of_the_focused_process_takes_focus() {
        let focused = Some(Holder {
            client: None,
            pid: Some(700),
            owns: false,
        });
        let dialog = Arrival {
            lineage: &[700],
            ..Arrival::default()
        };
        assert!(takes_focus(&dialog, focused), "expected focus");
        let stranger = Arrival {
            lineage: &[701],
            ..Arrival::default()
        };
        assert!(!takes_focus(&stranger, focused), "expected no focus");
    }

    #[test]
    fn a_window_restoring_itself_takes_the_keyboard_only_from_nobody_or_its_own_process() {
        let held = |pid| {
            Some(Holder {
                pid,
                ..Holder::default()
            })
        };
        let restores = |pid, focused| takes_focus_on_restore(false, true, pid, focused);
        assert!(restores(Some(700), None), "no window has the keyboard");
        assert!(
            restores(Some(700), held(Some(700))),
            "its own process has it"
        );
        assert!(
            !restores(Some(700), held(Some(500))),
            "another program has it"
        );
        assert!(
            !restores(None, held(None)),
            "a Reprise dialog or the taskbar has it"
        );
        assert!(!restores(None, held(Some(500))), "no pid matches none");
        assert!(
            !takes_focus_on_restore(false, false, Some(700), None),
            "on another desktop, which is not shown"
        );
        assert!(
            !takes_focus_on_restore(true, true, Some(700), None),
            "under the lock"
        );
    }

    #[test]
    fn x11_windows_do_not_match_on_the_shared_xwayland_client() {
        let focused = Some(Holder {
            client: None,
            pid: Some(700),
            owns: false,
        });
        let new = Arrival {
            client: None,
            lineage: &[701],
            ..Arrival::default()
        };
        assert!(!takes_focus(&new, focused), "expected no focus");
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
                guarded: false,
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
        assert!(
            !gone.made_again_by(Drawer::Wayland(EDITOR), "viewer", "Notes"),
            "another app id"
        );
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
        assert!(
            gone.made_again_by(x11(9, Some(700)), "game", "Game"),
            "a new X window"
        );
        assert!(
            !gone.made_again_by(x11(9, Some(700)), "game", "Options"),
            "a box of the same process"
        );
        assert!(
            !gone.made_again_by(x11(7, Some(701)), "game", "Game"),
            "another process given the freed X window"
        );
        assert!(
            !gone.made_again_by(Drawer::Wayland(EDITOR), "game", "Game"),
            "a Wayland window"
        );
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
            depart(
                &mut gone,
                departed(wl, "editor", &i.to_string(), Duration::ZERO),
            );
        }
        let titles: Vec<&str> = gone.iter().map(|d| d.title.as_str()).collect();
        let newest: Vec<String> = (4..20).map(|i| i.to_string()).collect();
        assert_eq!(
            titles, newest,
            "the lapsed one and the four oldest are dropped"
        );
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

    #[test]
    fn a_program_the_focused_one_started_takes_focus() {
        let new = Arrival {
            client: Some(OTHER),
            lineage: &[600, 500, 1],
            ..Arrival::default()
        };
        assert!(takes_focus(&new, editor_focused()), "expected focus");
    }

    #[test]
    fn a_program_in_the_session_the_focused_one_leads_takes_focus() {
        let orphan = Arrival {
            client: Some(OTHER),
            lineage: &[600],
            session: Some(500),
            ..Arrival::default()
        };
        assert!(takes_focus(&orphan, editor_focused()), "expected focus");
        let stranger = Arrival {
            session: Some(501),
            ..orphan
        };
        assert!(
            !takes_focus(&stranger, editor_focused()),
            "expected no focus"
        );
    }

    /// Spawns `sleep 30` from a private copy named `name` in `dir`, so no other test's child
    /// runs the same program. Returns once the child's `/proc/<pid>/exe` names the copy.
    fn sleep_as(dir: &std::path::Path, name: &str) -> impl Fn() -> std::process::Child + use<> {
        std::fs::create_dir_all(dir).unwrap();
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
            let deadline = Instant::now() + Duration::from_secs(5);
            while std::fs::read_link(&link).ok().as_ref() != Some(&exe) {
                assert!(Instant::now() < deadline, "expected {link} to name {exe:?}");
                std::thread::sleep(Duration::from_millis(1));
            }
            child
        }
    }

    fn reap(mut c: std::process::Child) {
        c.kill().unwrap();
        c.wait().unwrap();
    }

    #[test]
    fn a_server_whose_client_runs_below_the_focused_process_serves_it() {
        let dir = std::env::temp_dir().join(format!("reprise-serves-{}", std::process::id()));
        let sleep = sleep_as(&dir, "server");
        let (server, client) = (sleep(), sleep());
        let me = std::process::id() as i32;
        let lineage = [12345, server.id() as i32];
        assert!(
            serves(&lineage, me),
            "expected the client to tie the server to us"
        );
        reap(client);
        assert!(!serves(&lineage, me), "expected no tie without a client");
        reap(server);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_multiplexer_server_serves_a_hand_off() {
        let dir = std::env::temp_dir().join(format!("reprise-mux-{}", std::process::id()));
        let me = std::process::id() as i32;
        let shell = sleep_as(&dir.join("a"), "bash");
        let (server, client) = (shell(), shell());
        let lineage = [12345, server.id() as i32];
        assert!(
            serves(&lineage, me),
            "expected the map-time rule to tie them"
        );
        assert!(
            !serves_multiplexer(&lineage, me),
            "expected no hand-off for a detached shell"
        );
        reap(client);
        reap(server);
        let tmux = sleep_as(&dir.join("b"), "tmux");
        let (server, client) = (tmux(), tmux());
        let lineage = [12345, server.id() as i32];
        assert!(
            serves_multiplexer(&lineage, me),
            "expected a hand-off for a tmux pane"
        );
        reap(client);
        reap(server);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_versioned_screen_counts_as_a_multiplexer() {
        assert!(is_multiplexer("screen-5.0.1"));
        assert!(is_multiplexer("tmux"));
        assert!(!is_multiplexer("tmuxinator"));
        assert!(!is_multiplexer("bash"));
    }

    #[test]
    fn a_launched_window_takes_focus() {
        let new = Arrival {
            client: Some(OTHER),
            lineage: STRANGER,
            launched: true,
            ..Arrival::default()
        };
        assert!(takes_focus(&new, editor_focused()), "expected focus");
    }

    #[test]
    fn a_prompt_takes_focus() {
        let new = Arrival {
            client: Some(OTHER),
            lineage: STRANGER,
            prompt: true,
            ..Arrival::default()
        };
        assert!(takes_focus(&new, editor_focused()), "expected focus");
    }

    #[test]
    fn a_dialog_the_focused_window_owns_takes_focus_from_another_program() {
        let dialog = Arrival {
            client: Some(OTHER),
            lineage: STRANGER,
            ..Arrival::default()
        };
        let owner = editor_focused().map(|h| Holder { owns: true, ..h });
        assert!(takes_focus(&dialog, owner), "expected focus");
        let held = holder(true, owner);
        assert!(!takes_focus(&dialog, held), "expected no focus");
    }

    #[test]
    fn any_window_takes_focus_when_nothing_has_it() {
        let new = Arrival {
            client: Some(OTHER),
            lineage: STRANGER,
            ..Arrival::default()
        };
        assert!(takes_focus(&new, None), "expected focus");
    }

    #[test]
    fn a_note_takes_focus_only_with_a_token_and_its_box_from_its_focused_program() {
        let note = |n: Arrival<'static>| Arrival {
            client: Some(OTHER),
            lineage: STRANGER,
            note: true,
            ..n
        };
        assert!(
            !takes_focus(&note(Arrival::default()), None),
            "nobody focused"
        );
        let launched = note(Arrival {
            launched: true,
            ..Arrival::default()
        });
        assert!(!takes_focus(&launched, None), "an autostart's launch");
        let activated = note(Arrival {
            activated: true,
            ..Arrival::default()
        });
        assert!(takes_focus(&activated, None), "a token");
        let notes_focused = Some(Holder {
            client: Some(OTHER),
            ..Holder::default()
        });
        assert!(
            takes_focus(&activated, notes_focused),
            "its focused note's +"
        );
        let late = note(Arrival::default());
        assert!(
            !takes_focus(&late, notes_focused),
            "a kept note read late, behind the note being typed"
        );
        let confirm = note(Arrival {
            parented: true,
            ..Arrival::default()
        });
        assert!(takes_focus(&confirm, notes_focused), "a box of its program");
        assert!(
            !takes_focus(&confirm, editor_focused()),
            "behind another program"
        );
    }

    #[test]
    fn the_focus_holder_is_the_focused_process_or_one_below_it() {
        assert!(holds_focus(&[500], None, editor_focused()));
        assert!(holds_focus(&[700, 500], None, editor_focused()), "a child");
        assert!(
            holds_focus(&[700], Some(500), editor_focused()),
            "in its session"
        );
        assert!(!holds_focus(STRANGER, Some(800), editor_focused()));
        assert!(
            !holds_focus(&[500], None, holder(true, editor_focused())),
            "a dialog holds it"
        );
        assert!(!holds_focus(&[500], None, None), "nothing has focus");
    }

    #[test]
    fn a_window_maps_behind_a_dialog_with_the_keyboard() {
        let held = holder(true, None);
        let stranger = Arrival {
            client: Some(OTHER),
            lineage: STRANGER,
            ..Arrival::default()
        };
        assert!(!takes_focus(&stranger, held), "expected no focus");
        let launched = Arrival {
            launched: true,
            ..stranger
        };
        assert!(takes_focus(&launched, held), "expected focus");
        assert!(
            takes_focus(&stranger, holder(false, None)),
            "expected focus with no dialog"
        );
    }

    #[test]
    fn a_window_mapping_while_the_taskbar_has_the_keys_asks_for_attention() {
        let held = holder(true, None);
        let stranger = Arrival {
            client: Some(OTHER),
            lineage: STRANGER,
            ..Arrival::default()
        };
        let mut activated = false;
        let verdict = on_map(false, true, true, &mut activated, |_| {
            takes_focus(&stranger, held)
        });
        assert_eq!(verdict, OnMap::Attention);
        let launched = Arrival {
            launched: true,
            ..stranger
        };
        let verdict = on_map(false, true, true, &mut activated, |_| {
            takes_focus(&launched, held)
        });
        assert_eq!(
            verdict,
            OnMap::Focus,
            "a window the bar launched takes focus"
        );
    }

    #[test]
    fn a_pre_map_activation_focuses_one_map_only() {
        let weigh = |activated| {
            let new = Arrival {
                activated,
                client: Some(OTHER),
                lineage: STRANGER,
                ..Arrival::default()
            };
            takes_focus(&new, editor_focused())
        };
        let mut activated = true;
        assert_eq!(
            on_map(false, true, false, &mut activated, weigh),
            OnMap::Focus
        );
        assert!(!activated, "expected the activation used up");
        assert_eq!(
            on_map(false, true, false, &mut activated, weigh),
            OnMap::Behind
        );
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

    #[test]
    fn a_launch_is_taken_by_its_first_window_only() {
        let t0 = Instant::now();
        let mut v = vec![Launch {
            pid: 42,
            at: t0,
            turns: 0,
            output: None,
            token: None,
        }];
        assert_eq!(
            take_launch(&mut v, &[43, 42], None, None, 0, t0),
            Some(Launch {
                pid: 42,
                at: t0,
                turns: 0,
                output: None,
                token: None,
            }),
            "the child matches"
        );
        assert_eq!(
            take_launch(&mut v, &[44, 42], None, None, 0, t0),
            None,
            "taken already"
        );
    }

    #[test]
    fn a_launch_names_its_token_for_30_seconds() {
        let launch = |age: Duration| Launch {
            pid: 1,
            at: Instant::now().checked_sub(age).unwrap(),
            turns: 0,
            output: None,
            token: Some("id".into()),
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
        assert_eq!(
            take_recorded_launch(&[pid], None, None, 0),
            None,
            "taken already"
        );
        give_back(first.clone(), 2);
        assert_eq!(
            take_recorded_launch(&[pid], None, None, 2),
            Some(Launch { turns: 2, ..first }),
            "the next window takes the launch back with its time, at the count it was handed back"
        );
    }

    #[test]
    fn a_launch_taken_by_its_startup_id_is_left_for_the_process_that_took_it() {
        let launch = Launch {
            pid: 42,
            at: Instant::now(),
            turns: 0,
            output: None,
            token: Some("id".into()),
        };
        let left = |lineage: &[i32], session| launch.clone().left_by(lineage, session).pid;
        assert_eq!(left(&[70, 7], Some(7)), 70, "by the id alone");
        assert_eq!(left(&[70, 42], Some(7)), 42, "a child of the start");
        assert_eq!(left(&[70, 7], Some(42)), 42, "in the session it leads");
        assert_eq!(left(&[], None), 42, "a process unknown");
    }

    #[test]
    fn a_launch_matches_through_the_session_it_leads() {
        let t0 = Instant::now();
        let mut v = vec![Launch {
            pid: 42,
            at: t0,
            turns: 0,
            output: None,
            token: None,
        }];
        assert!(
            take_launch(&mut v, &[43, 1], Some(42), None, 0, t0).is_some(),
            "expected a match"
        );
    }

    #[test]
    fn a_launch_expires_after_the_grace() {
        let t0 = Instant::now();
        let mut v = vec![Launch {
            pid: 42,
            at: t0,
            turns: 0,
            output: None,
            token: None,
        }];
        let late = t0 + LAUNCH_GRACE;
        assert_eq!(
            take_launch(&mut v, &[42], None, None, 0, late),
            None,
            "expected expiry"
        );
        assert!(v.is_empty(), "the expired launch is dropped");
    }

    #[test]
    fn a_launch_is_taken_only_while_the_turns_are_unchanged() {
        let t0 = Instant::now();
        let launch = Launch {
            pid: 42,
            at: t0,
            turns: 3,
            output: None,
            token: None,
        };
        let mut v = vec![launch.clone()];
        assert_eq!(
            take_launch(&mut v, &[42], None, None, 3, t0),
            Some(launch.clone())
        );
        for lineage in [&[42][..], &[43, 42]] {
            let mut v = vec![launch.clone()];
            assert_eq!(
                take_launch(&mut v, lineage, None, None, 4, t0),
                None,
                "turned"
            );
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
        let mut c = h.connect();
        let editor = h.map_toplevel(&mut c, "editor", 400, 300);
        h.state.focus_window(editor.id);
        let mut bt = h.connect_as(TEST_BLUETOOTH_PID);
        h.map_titled(
            &mut bt,
            "reprise.bluetooth",
            "Bluetooth Devices",
            (300, 200),
        );
        assert_eq!(
            h.state.focused,
            Some(editor.id),
            "the devices window maps behind"
        );
        h.state.focus_window(editor.id);
        h.map_titled(
            &mut bt,
            "reprise.bluetooth",
            "Bluetooth File Transfer",
            (300, 150),
        );
        assert_eq!(
            h.state.focused,
            Some(editor.id),
            "an untagged window maps behind whatever its title"
        );
        let tag = crate::window::DEVICE_PROMPT_TAG;
        let prompt = h.map_dialog(&mut bt, "reprise.bluetooth", None, tag, (300, 150));
        assert_eq!(
            h.state.focused,
            Some(prompt.id),
            "a device-prompt takes focus"
        );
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
        assert_eq!(
            h.state.focused,
            Some(editor.id),
            "another program's device-prompt maps behind"
        );
    }

    #[test]
    fn the_keyring_prompt_takes_focus_only_through_an_armed_grant_from_the_network_program() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect();
        let editor = h.map_toplevel(&mut c, "editor", 400, 300);
        let mut net = h.connect_as(TEST_NETWORK_PID);
        h.state.focus_window(editor.id);
        let chooser = h.map_toplevel(&mut net, "reprise.network", 600, 440);
        h.state.focus_window(chooser.id);
        let mut gcr = h.connect_as(TEST_PROMPTER_PID);
        h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(
            h.state.focused,
            Some(chooser.id),
            "an unarmed prompt maps behind the chooser"
        );

        h.state.keyring_grant.arm(Instant::now());
        let mut other = h.connect_as(i32::MAX - 3);
        h.map_toplevel(&mut other, "gcr-prompter", 300, 200);
        assert_eq!(
            h.state.focused,
            Some(chooser.id),
            "another program's window maps behind the chooser"
        );
        let unlock = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(
            h.state.focused,
            Some(unlock.id),
            "the armed prompt maps focused over the chooser"
        );
        assert!(
            matches!(
                h.state.keyring_grant.slot.map(|s| s.stage),
                Some(Stage::Mapped { focus: true, .. })
            ),
            "the prompt filled the slot"
        );
        h.state.focus_window(chooser.id);
        h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(
            h.state.focused,
            Some(chooser.id),
            "a second prompt maps behind"
        );

        let mut agent = h.connect_as(TEST_NETAGENT_PID);
        let key_box = h.map_toplevel(&mut agent, "reprise.netagent", 360, 200);
        h.state.focus_window(key_box.id);
        h.state.keyring_grant.arm(Instant::now());
        let unlock = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(
            h.state.focused,
            Some(unlock.id),
            "the armed prompt maps focused over the key box"
        );

        h.state.focus_window(editor.id);
        h.state.keyring_grant.arm(Instant::now());
        h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(
            h.state.focused,
            Some(editor.id),
            "the armed prompt maps behind another program"
        );
        assert!(
            matches!(
                h.state.keyring_grant.slot.map(|s| s.stage),
                Some(Stage::Mapped { focus: false, .. })
            ),
            "and filled the slot without the keyboard"
        );

        h.state.focus_window(chooser.id);
        h.state.keyring_grant.slot = Some(Slot {
            serial: 1,
            at: Instant::now() - KEYRING_GRANT,
            stage: Stage::Armed,
        });
        h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(
            h.state.focused,
            Some(chooser.id),
            "a lapsed grant gives nothing"
        );
    }

    /// reprise-netagent's `call` on the keyring prompt's slot; the reply, empty while an arm is held.
    fn keyring(
        h: &mut crate::harness::Harness,
        call: crate::tray::KeyringCall,
    ) -> async_channel::Receiver<u64> {
        let (reply, answer) = async_channel::bounded(1);
        h.state.keyring_call(call, reply);
        answer
    }

    fn arm(h: &mut crate::harness::Harness) -> u64 {
        let answer = keyring(h, crate::tray::KeyringCall::Arm);
        answer.try_recv().expect("an arm answered at once")
    }

    /// Withdraws prompt `serial` as reprise-netagent does: close, then disarm.
    fn withdraw(h: &mut crate::harness::Harness, serial: u64) {
        keyring(h, crate::tray::KeyringCall::Close(serial));
        keyring(h, crate::tray::KeyringCall::Disarm(serial));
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
        keyring(&mut h, Close(0));
        h.roundtrip(&mut gcr);
        assert!(gcr.side.closes.is_empty(), "an unarmed prompt stays");

        h.state.focus_window(chooser.id);
        let serial = arm(&mut h);
        let unlock = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(h.state.focused, Some(unlock.id));
        keyring(&mut h, Close(serial.wrapping_add(1)));
        keyring(&mut h, Disarm(serial.wrapping_sub(1)));
        h.roundtrip(&mut gcr);
        assert!(gcr.side.closes.is_empty(), "another serial leaves it up");
        withdraw(&mut h, serial);
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.closes, [unlock.shell], "its own close closes it");

        h.state.focus_window(chooser.id);
        let serial = arm(&mut h);
        h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        keyring(&mut h, Disarm(serial));
        keyring(&mut h, Close(serial));
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.closes.len(), 1, "an answered prompt stays");

        h.state.focus_window(chooser.id);
        let serial = arm(&mut h);
        let gone = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        h.state.unmap_window(gone.id);
        assert_eq!(
            h.state.keyring_grant.slot, None,
            "the unmap emptied the slot"
        );
        keyring(&mut h, Close(serial));
        h.roundtrip(&mut gcr);
        assert_eq!(
            gcr.side.closes.len(),
            1,
            "an unmapped prompt closes nothing"
        );
    }

    #[test]
    fn a_withdrawn_keyring_prompt_that_mapped_without_the_keyboard_closes() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect();
        let editor = h.map_toplevel(&mut c, "editor", 400, 300);
        h.state.focus_window(editor.id);
        let mut gcr = h.connect_as(TEST_PROMPTER_PID);
        let serial = arm(&mut h);
        let unlock = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(
            h.state.focused,
            Some(editor.id),
            "the prompt maps behind another program"
        );
        withdraw(&mut h, serial);
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.closes, [unlock.shell], "its withdrawal closes it");
        h.state.unmap_window(unlock.id);
        assert_eq!(
            h.state.focused,
            Some(editor.id),
            "the editor keeps the keyboard"
        );
    }

    #[test]
    fn a_keyring_prompt_withdrawn_before_it_maps_closes_as_it_maps_and_holds_the_next_arm() {
        let (mut h, chooser, _net, mut gcr) = chooser_and_prompter();
        let withdrawn = arm(&mut h);
        withdraw(&mut h, withdrawn);
        let next = keyring(&mut h, crate::tray::KeyringCall::Arm);
        assert!(next.try_recv().is_err(), "the next arm waits");
        assert!(
            h.state.keyring_grant.lapse.is_some(),
            "until the slot lapses at most"
        );

        let stale = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        h.roundtrip(&mut gcr);
        assert_eq!(
            gcr.side.closes,
            [stale.shell],
            "the withdrawn prompt closes as it maps"
        );
        assert_eq!(
            h.state.focused,
            Some(chooser.id),
            "and never takes the keyboard"
        );
        assert!(
            h.state.windows.iter().all(|w| w.attention.is_none()),
            "nor flashes its task button"
        );
        let serial = next
            .try_recv()
            .expect("the held arm is answered once its window closed");
        assert!(h.state.keyring_grant.lapse.is_none());

        let unlock = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(
            h.state.focused,
            Some(unlock.id),
            "the next prompt takes its own slot"
        );
        keyring(&mut h, crate::tray::KeyringCall::Disarm(serial));
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.closes.len(), 1, "an answered prompt stays");
    }

    #[test]
    fn a_withdrawn_prompt_whose_window_never_comes_lapses_and_closes_nothing() {
        let (mut h, chooser, _net, mut gcr) = chooser_and_prompter();
        let withdrawn = arm(&mut h);
        withdraw(&mut h, withdrawn);
        let next = keyring(&mut h, crate::tray::KeyringCall::Arm);
        assert!(next.try_recv().is_err(), "the retry's arm waits");
        let slot = h.state.keyring_grant.slot.as_mut().unwrap();
        slot.at -= KEYRING_GRANT;
        // What the lapse timer does.
        h.state.keyring_slot_ended(Instant::now());
        let serial = next.try_recv().expect("the lapse answers the held arm");
        assert_ne!(serial, withdrawn);
        keyring(&mut h, crate::tray::KeyringCall::Close(withdrawn));

        let retry = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        h.roundtrip(&mut gcr);
        assert!(
            gcr.side.closes.is_empty(),
            "the retry's window is not closed"
        );
        assert_eq!(
            h.state.focused,
            Some(retry.id),
            "it takes the keyboard from the chooser"
        );
        assert_ne!(h.state.focused, Some(chooser.id));

        h.state.focus_window(chooser.id);
        keyring(&mut h, crate::tray::KeyringCall::Disarm(serial));
        let lapsed = arm(&mut h);
        withdraw(&mut h, lapsed);
        h.state.keyring_grant.slot.as_mut().unwrap().at -= KEYRING_GRANT;
        h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        h.roundtrip(&mut gcr);
        assert!(gcr.side.closes.is_empty(), "a lapsed slot closes nothing");
    }

    #[test]
    fn the_lapse_timer_answers_an_arm_held_behind_a_withdrawn_prompt() {
        let (mut h, _chooser, _net, _gcr) = chooser_and_prompter();
        let withdrawn = arm(&mut h);
        withdraw(&mut h, withdrawn);
        let lapse = KEYRING_GRANT - Duration::from_millis(50);
        h.state.keyring_grant.slot.as_mut().unwrap().at -= lapse;
        let held = keyring(&mut h, crate::tray::KeyringCall::Arm);
        assert!(held.try_recv().is_err(), "held until the lapse");
        h.run_for(300);
        assert!(held.try_recv().is_ok(), "the timer answered it");
        assert!(h.state.keyring_grant.lapse.is_none());
    }

    #[test]
    fn an_arm_held_past_what_netagent_waits_is_dropped() {
        let (mut h, _chooser, _net, _gcr) = chooser_and_prompter();
        let withdrawn = arm(&mut h);
        withdraw(&mut h, withdrawn);
        let late = keyring(&mut h, crate::tray::KeyringCall::Arm);
        h.state
            .keyring_slot_ended(Instant::now() + KEYRING_GRANT * 2);
        assert!(
            late.try_recv().is_err() && late.is_closed(),
            "no serial for a caller gone on"
        );
        assert_eq!(h.state.keyring_grant.slot, None, "and nothing armed for it");
    }

    #[test]
    fn a_withdrawn_prompt_mapping_while_locked_still_closes() {
        let (mut h, _chooser, _net, mut gcr) = chooser_and_prompter();
        let withdrawn = arm(&mut h);
        withdraw(&mut h, withdrawn);
        crate::lockview::lock(&mut h.state);
        let stale = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.closes, [stale.shell]);
    }

    #[test]
    fn keys_after_a_focused_keyring_prompt_closes_go_nowhere() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect();
        let terminal = h.map_toplevel(&mut c, "terminal", 400, 300);
        let other = h.map_toplevel(&mut c, "editor", 400, 300);
        h.state.focus_window(terminal.id);
        h.state.focus_window(other.id);
        h.state.unmap_window(other.id);
        assert_eq!(
            h.state.focused,
            Some(terminal.id),
            "a window leaving hands the keyboard on"
        );

        let mut gcr = h.connect_as(TEST_PROMPTER_PID);
        let serial = arm(&mut h);
        let unlock = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        h.state.focus_window(unlock.id);
        withdraw(&mut h, serial);
        h.state.unmap_window(unlock.id);
        assert_eq!(
            h.state.focused, None,
            "the closed prompt hands the keyboard to nobody"
        );
        assert_eq!(h.state.keyring_grant.closed, None);

        h.state.focus_window(terminal.id);
        let serial = arm(&mut h);
        // A new prompter, as the closed one's client would take a handover from its last window.
        let mut gcr = h.connect_as(TEST_PROMPTER_PID);
        let behind = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(h.state.focused, Some(terminal.id));
        withdraw(&mut h, serial);
        h.state.destroy_window(behind.id);
        assert_eq!(
            h.state.focused,
            Some(terminal.id),
            "one closed behind leaves the keyboard where it was"
        );
    }

    #[test]
    fn the_keyring_prompt_the_grant_focuses_has_the_close_box_alone() {
        use reprisekit::classic::frame::ButtonSet;
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut net = h.connect_as(TEST_NETWORK_PID);
        let chooser = h.map_toplevel(&mut net, "reprise.network", 600, 440);
        h.state.focus_window(chooser.id);
        let mut gcr = h.connect_as(TEST_PROMPTER_PID);
        let behind = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        h.state.keyring_grant.arm(Instant::now());
        let unlock = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(h.state.focused, Some(unlock.id));
        let buttons = |w: crate::window::WindowId| h.state.win(w).map(|x| x.chrome().buttons);
        assert_eq!(
            buttons(unlock.id),
            Some(ButtonSet::Close),
            "the granted prompt has the close box alone"
        );
        assert_ne!(
            buttons(behind.id),
            Some(ButtonSet::Close),
            "a prompt mapped behind keeps its own caption"
        );
    }

    #[test]
    fn stat_fields_are_read_after_the_last_paren() {
        let stat = "1234 (a) b) (c) S 77 1234 88 34816 1234 4194560";
        assert_eq!(parse_stat(stat), Some((77, 88)));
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
    }

    /// An editor holding the keyboard of `h`, typed into a moment ago, its client, and a client
    /// for a program `[focus] prompts` names by default.
    fn typed_into_editor(
        h: &mut crate::harness::Harness,
    ) -> (WindowId, [crate::harness::TestClient; 2]) {
        h.output("o", 800, 600);
        let mut c = h.connect();
        let editor = h.map_toplevel(&mut c, "editor", 400, 300);
        h.key(30, true);
        h.key(30, false);
        assert_eq!(h.state.focused, Some(editor.id));
        (editor.id, [c, h.connect_as(TEST_LISTED_PROMPT_PID)])
    }

    #[test]
    fn a_listed_programs_modal_box_takes_the_keyboard_right_after_input_and_is_armed() {
        let mut h = crate::harness::Harness::new();
        let (_, [_c, mut kio]) = typed_into_editor(&mut h);
        let login = h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200));
        assert_eq!(
            h.state.focused,
            Some(login.id),
            "the login box has the keyboard"
        );
        assert!(
            h.state.keyring_grant.arm_of(login.id).is_some(),
            "keys reach it only after its arm delay"
        );
    }

    #[test]
    fn a_listed_programs_box_shown_again_at_once_after_keys_into_the_asker_is_armed_again() {
        let mut h = crate::harness::Harness::new();
        let (editor, [mut c, mut kio]) = typed_into_editor(&mut h);
        let login = h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200));
        crate::activation::tests::hide(&mut h, &mut kio, login);
        assert_eq!(h.state.focused, Some(editor), "the keyboard falls");
        h.key(30, true);
        h.key(30, false);
        h.roundtrip(&mut c);
        h.resize_self(&mut kio, login, 300, 200);
        assert_eq!(
            h.state.focused,
            Some(login.id),
            "it takes the keyboard back"
        );
        assert!(
            h.state.keyring_grant.arm_of(login.id).is_some(),
            "keys reach it only after its arm delay"
        );
    }

    #[test]
    fn a_listed_programs_modal_box_maps_behind_without_recent_input() {
        let mut h = crate::harness::Harness::new();
        let (editor, [_c, mut kio]) = typed_into_editor(&mut h);
        h.state.turns.age_client_input(PROMPT_INPUT);
        h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200));
        assert_eq!(
            h.state.focused,
            Some(editor),
            "the box maps behind the editor"
        );
    }

    #[test]
    fn a_modal_box_of_a_program_left_off_the_list_maps_behind() {
        let mut h = crate::harness::Harness::new();
        let (editor, [_c, mut kio]) = typed_into_editor(&mut h);
        h.state.config.focus.prompts.clear();
        h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200));
        assert_eq!(
            h.state.focused,
            Some(editor),
            "an empty list names no program"
        );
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
        assert_eq!(
            h.state.focused,
            Some(editor),
            "only a modal box takes the keyboard"
        );
    }

    #[test]
    fn a_listed_programs_box_drops_a_key_inside_its_arm_and_takes_one_after() {
        use reprisekit::controls::form::CONSENT_ARM;
        let mut h = crate::harness::Harness::new();
        let (_, [_c, mut kio]) = typed_into_editor(&mut h);
        let login = h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200));
        h.key(30, true);
        h.key(30, false);
        h.roundtrip(&mut kio);
        assert_eq!(kio.side.keys, [], "a key 0.1 s in reaches nothing");
        let arm = h.state.keyring_grant.arm_of(login.id).unwrap();
        arm.focused(Instant::now() - CONSENT_ARM);
        h.key(30, true);
        h.key(30, false);
        h.roundtrip(&mut kio);
        assert_eq!(
            kio.side.keys,
            [(30, true), (30, false)],
            "a key after the arm types"
        );
    }

    #[test]
    fn a_sandboxed_clients_modal_box_maps_behind() {
        let mut h = crate::harness::Harness::new();
        let (editor, _clients) = typed_into_editor(&mut h);
        let mut app = h.connect_sandboxed_as(TEST_LISTED_PROMPT_PID);
        h.map_modal_of(&mut app, "org.kde.kiod6", None, (300, 200));
        assert_eq!(
            h.state.focused,
            Some(editor),
            "the box maps behind the editor"
        );
    }

    #[test]
    fn a_listed_programs_box_maps_behind_while_a_reprise_dialog_has_the_keyboard() {
        let mut h = crate::harness::Harness::new();
        let (_, [_c, mut kio]) = typed_into_editor(&mut h);
        crate::fsjobs::setup(&mut h.state);
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        assert!(h.state.dialogs.active, "Run has the keyboard");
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
        h.key(30, true);
        h.key(30, false);
        h.state.keyring_grant.arm(Instant::now());
        let mut gcr = h.connect_as(TEST_PROMPTER_PID);
        let prompt = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(
            h.state.focused,
            Some(prompt.id),
            "the keyring prompt has the keyboard"
        );
        let mut kio = h.connect_as(TEST_LISTED_PROMPT_PID);
        let login = h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200));
        assert_eq!(
            h.state.focused,
            Some(prompt.id),
            "the login box waits for the keyboard"
        );
        assert!(
            h.state.keyring_grant.arm_of(prompt.id).is_some(),
            "the keyring prompt keeps its arm"
        );
        assert!(
            h.state.keyring_grant.arm_of(login.id).is_some(),
            "the login box has its own"
        );
        h.state.keyring_grant.forget(login.id);
        assert!(
            h.state.keyring_grant.arm_of(prompt.id).is_some(),
            "the login box leaving takes only its own arm"
        );
    }
}
