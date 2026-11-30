//! Whether a toplevel takes the keyboard when it first maps: when it presents a trusted activation token, belongs to or is owned by the focused window's program, Reprise just started or clicked its program, follows its program's window that just left with the keyboard, is one of Reprise's own prompts (a Bluetooth device's, and the key box of a network the user is joining, included), is the prompter's first window while reprise-netagent's grant is armed (5 s at most, ended with its prompt), whichever program asked the prompter for it, and the network program or its agent holds the keyboard ([`keyring_granted`]), or nothing has focus. A sticky note is the exception: it takes the keyboard only with a token or from the focused program, so one restored at login never holds it unasked. Any other window maps behind the focused one, so a background program cannot pop up mid-typing and read the keys.

use crate::mutex::lock;
use crate::window::WindowId;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a launch lets its program's first window take focus. Matches
/// an activation token's lifetime (`activation::TOKEN_LIFETIME`).
pub const LAUNCH_GRACE: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Launch {
    pub pid: i32,
    pub at: Instant,
}

/// Every launch still within `LAUNCH_GRACE` that has not mapped a window.
/// A static rather than a `Server` field so `spawn` can record into it.
static LAUNCHES: Mutex<Vec<Launch>> = Mutex::new(Vec::new());

pub fn grant(pid: i32) {
    if pid <= 0 {
        return;
    }
    let mut v = lock(&LAUNCHES);
    let now = Instant::now();
    v.retain(|l| now.duration_since(l.at) < LAUNCH_GRACE);
    v.push(Launch { pid, at: now });
}

/// Drop the expired launches and take the one `lineage` or `session` names.
/// Every child Reprise starts leads its own session, so `session` still
/// names the launch once the process between has exited.
pub fn take_launch(
    launches: &mut Vec<Launch>,
    lineage: &[i32],
    session: Option<i32>,
    now: Instant,
) -> Option<Launch> {
    launches.retain(|l| now.duration_since(l.at) < LAUNCH_GRACE);
    let named = |l: &Launch| lineage.contains(&l.pid) || session == Some(l.pid);
    let i = launches.iter().position(named)?;
    Some(launches.remove(i))
}

pub fn take_recorded_launch(lineage: &[i32], session: Option<i32>) -> Option<Launch> {
    let mut v = lock(&LAUNCHES);
    take_launch(&mut v, lineage, session, Instant::now())
}

/// Hand a taken launch back, keeping its time: its window withdrew while
/// it still had the focus, so the program's next window takes the focus
/// in its place. Many X11 toolkits map a first window, then unmap it and
/// map the real one.
pub fn give_back(launch: Launch) {
    let mut v = lock(&LAUNCHES);
    if Instant::now().duration_since(launch.at) < LAUNCH_GRACE {
        v.push(launch);
    }
}

/// How long after a window leaves with the keyboard a window of its program maps with it in its
/// place: the box a program puts up once the one before it is answered.
pub const HANDOVER: Duration = Duration::from_secs(1);

/// A window that left while it had the keyboard: its client, the window the keyboard went to
/// (`heir`) and when.
#[derive(Clone, Copy, Debug)]
pub struct Handover {
    pub client: usize,
    pub heir: Option<crate::window::WindowId>,
    pub at: Instant,
}

impl Handover {
    /// Whether a window of `client` mapping at `now` takes the keyboard back: within [`HANDOVER`],
    /// with the keyboard still on the heir (`focused`), so a window the user turned to since keeps
    /// it.
    pub fn hands_to(
        &self,
        client: Option<usize>,
        focused: Option<crate::window::WindowId>,
        now: Instant,
    ) -> bool {
        client == Some(self.client)
            && focused == self.heir
            && now.saturating_duration_since(self.at) < HANDOVER
    }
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
    /// A prompt another program or device asked for ([`is_prompt_window`], [`keyring_granted`]).
    pub prompt: bool,
    /// Its program's window left with the keyboard a moment ago ([`Handover::hands_to`]).
    pub handed: bool,
    /// A sticky note ([`NOTE_APP_ID`]): a launch alone does not focus it.
    pub note: bool,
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
/// only by the user's act: a token, or a start from the focused program (its own note's +); an
/// autostart restoring it, or nothing having focus, leaves the keyboard alone.
pub fn takes_focus(new: &Arrival, focused: Option<Holder>) -> bool {
    let by_hand = new.activated || new.handed;
    let Some(f) = focused else {
        return by_hand || !new.note;
    };
    let same_client = new.client.is_some() && new.client == f.client;
    let descends = holds_focus(new.lineage, new.session, Some(f));
    let from_focused = same_client || descends || f.owns;
    by_hand || from_focused || !new.note && (new.launched || new.prompt)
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

/// How a toplevel mapping on the current desktop (`here`) or not treats
/// the keyboard. `activated` is a trusted activation it presented before
/// the map. A map that may focus at all hands it to `weigh`
/// (`takes_focus`) and uses it up, so the window's next map has to earn
/// the focus again. One that may not while the taskbar has the keyboard
/// (`bar_keys`) asks for attention.
pub fn on_map(
    locked: bool,
    here: bool,
    bar_keys: bool,
    activated: &mut bool,
    weigh: impl FnOnce(bool) -> bool,
) -> OnMap {
    if locked {
        OnMap::Locked
    } else if !here {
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

/// In tests, the pid [`is_prompt`] takes for an installed prompt program.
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

/// The Secret Service's system prompter, which draws the keyring's unlock prompt, at its
/// install path on Arch and on Debian.
const KEYRING_PROMPTERS: &[&str] = &["/usr/lib/gcr-prompter", "/usr/libexec/gcr-prompter"];

/// The installed programs any window of which may hand the keyboard to the keyring's prompt.
const KEYRING_CALLERS: &[&str] = &["reprise-network", "reprise-netagent"];

/// How long a grant reprise-netagent arms waits for the prompt's window, at most: the bus may have
/// to start the prompter first.
pub const KEYRING_GRANT: Duration = Duration::from_secs(5);

/// The serial of the grant `armed` (serial, when) through which a prompter window of `pid`
/// mapping at `now` takes the keyboard from a [`KEYRING_CALLERS`] window `focused`; the first one
/// uses the grant up.
pub fn keyring_granted(
    pid: i32,
    armed: &mut Option<(u64, Instant)>,
    focused: Option<i32>,
    now: Instant,
) -> Option<u64> {
    if !runs_prompter(pid) {
        return None;
    }
    let (serial, at) = armed.take()?;
    let live = now.saturating_duration_since(at) < KEYRING_GRANT;
    (live && focused.is_some_and(|f| KEYRING_CALLERS.iter().any(|p| runs_installed(f, p))))
        .then_some(serial)
}

/// reprise-netagent's grants for the keyring's prompt, which it arms one at a time. Each arm gets
/// a serial, and a disarm or close acts only on the grant its serial names, so a late call from a
/// finished prompt leaves the next one alone.
#[derive(Debug)]
pub struct KeyringGrant {
    /// Starts at random, so a serial from before a compositor restart names no grant after it.
    last: u64,
    /// The grant armed last and when, until the prompter's next window takes it.
    pub armed: Option<(u64, Instant)>,
    /// The prompter window a grant gave the keyboard, until it unmaps or that grant ends.
    pub window: Option<(u64, WindowId)>,
}

impl Default for KeyringGrant {
    fn default() -> Self {
        use std::hash::BuildHasher;
        KeyringGrant {
            last: std::collections::hash_map::RandomState::new().hash_one(0u8),
            armed: None,
            window: None,
        }
    }
}

impl KeyringGrant {
    /// Arms a new grant at `now`, replacing a waiting one; its serial.
    pub fn arm(&mut self, now: Instant) -> u64 {
        self.last = self.last.wrapping_add(1);
        self.armed = Some((self.last, now));
        self.last
    }

    /// Ends grant `serial`; true when it was still waiting for its window.
    pub fn disarm(&mut self, serial: u64) -> bool {
        if self.window.is_some_and(|(s, _)| s == serial) {
            self.window = None;
        }
        let waiting = self.armed.is_some_and(|(s, _)| s == serial);
        if waiting {
            self.armed = None;
        }
        waiting
    }

    /// The window grant `serial` gave the keyboard, forgotten.
    pub fn take_window(&mut self, serial: u64) -> Option<WindowId> {
        let (s, w) = self.window?;
        (s == serial).then(|| {
            self.window = None;
            w
        })
    }

    pub fn forget(&mut self, w: WindowId) {
        if self.window.is_some_and(|(_, x)| x == w) {
            self.window = None;
        }
    }
}

fn runs_prompter(pid: i32) -> bool {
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
        TEST_NETAGENT_PID => return program == "reprise-netagent",
        _ => {}
    }
    crate::inputproto::runs_installed(pid, program)
}

/// In tests, the pid [`is_prompt_window`] takes for the installed reprise-bluetooth.
#[cfg(test)]
pub const TEST_BLUETOOTH_PID: i32 = i32::MAX - 2;

/// In tests, the pids [`keyring_granted`] takes for the installed reprise-network and
/// reprise-netagent and the keyring's prompter.
#[cfg(test)]
pub const TEST_NETWORK_PID: i32 = i32::MAX - 4;
#[cfg(test)]
pub const TEST_NETAGENT_PID: i32 = i32::MAX - 6;
#[cfg(test)]
pub const TEST_PROMPTER_PID: i32 = i32::MAX - 5;

/// The app id of Sticky Notes' windows.
pub const NOTE_APP_ID: &str = "reprise.notes";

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
    fn a_note_takes_focus_only_with_a_token_or_from_its_focused_program() {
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
        let plus = note(Arrival::default());
        assert!(takes_focus(&plus, notes_focused), "its focused note's +");
        assert!(
            !takes_focus(&plus, editor_focused()),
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
        let mut v = vec![Launch { pid: 42, at: t0 }];
        assert_eq!(
            take_launch(&mut v, &[43, 42], None, t0),
            Some(Launch { pid: 42, at: t0 }),
            "the child matches"
        );
        assert_eq!(
            take_launch(&mut v, &[44, 42], None, t0),
            None,
            "taken already"
        );
    }

    #[test]
    fn a_launch_handed_back_is_taken_by_the_next_window() {
        // A pid no other test grants: the recorded launches are shared.
        let pid = 900_001;
        grant(pid);
        let first = take_recorded_launch(&[pid], None).expect("the first window takes it");
        assert_eq!(take_recorded_launch(&[pid], None), None, "taken already");
        give_back(first);
        assert_eq!(
            take_recorded_launch(&[pid], None),
            Some(first),
            "the next window takes the launch back with its time"
        );
    }

    #[test]
    fn a_launch_matches_through_the_session_it_leads() {
        let t0 = Instant::now();
        let mut v = vec![Launch { pid: 42, at: t0 }];
        assert!(
            take_launch(&mut v, &[43, 1], Some(42), t0).is_some(),
            "expected a match"
        );
    }

    #[test]
    fn a_launch_expires_after_the_grace() {
        let t0 = Instant::now();
        let mut v = vec![Launch { pid: 42, at: t0 }];
        let late = t0 + LAUNCH_GRACE;
        assert_eq!(
            take_launch(&mut v, &[42], None, late),
            None,
            "expected expiry"
        );
        assert!(v.is_empty(), "the expired launch is dropped");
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
        assert_eq!(
            h.state.keyring_grant.armed, None,
            "the prompt took the grant"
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
        assert_eq!(h.state.keyring_grant.armed, None, "and used up the grant");

        h.state.focus_window(chooser.id);
        h.state.keyring_grant.armed = Instant::now().checked_sub(KEYRING_GRANT).map(|t| (1, t));
        h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(
            h.state.focused,
            Some(chooser.id),
            "a lapsed grant gives nothing"
        );
    }

    #[test]
    fn a_withdrawn_keyring_prompt_closes_only_the_window_its_own_grant_focused() {
        use crate::tray::KeyringCall::{Arm, Close, Disarm};
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut agent = h.connect_as(TEST_NETAGENT_PID);
        let key_box = h.map_toplevel(&mut agent, "reprise.netagent", 360, 200);
        h.state.focus_window(key_box.id);
        let mut gcr = h.connect_as(TEST_PROMPTER_PID);
        h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        h.state.keyring_call(Close(0));
        h.roundtrip(&mut gcr);
        assert!(gcr.side.closes.is_empty(), "an ungranted prompt stays");

        let first = h.state.keyring_call(Arm);
        let unlock = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(
            h.state.focused,
            Some(unlock.id),
            "the armed prompt takes the keyboard"
        );
        let second = h.state.keyring_call(Arm);
        assert_ne!(first, second, "each arm has its own serial");
        h.state.keyring_call(Close(second));
        h.state.keyring_call(Disarm(second));
        h.roundtrip(&mut gcr);
        assert!(
            gcr.side.closes.is_empty(),
            "another grant's end leaves the prompt up"
        );
        assert_eq!(
            h.state.keyring_grant.armed, None,
            "the second grant is disarmed"
        );
        h.state.keyring_call(Close(first));
        h.state.keyring_call(Disarm(first));
        h.roundtrip(&mut gcr);
        assert_eq!(
            gcr.side.closes,
            [unlock.shell],
            "its own grant's close closes it"
        );

        h.state.focus_window(key_box.id);
        let serial = h.state.keyring_call(Arm);
        let next = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(
            h.state.focused,
            Some(next.id),
            "the next armed prompt takes the keyboard"
        );
        h.state.keyring_call(Disarm(serial));
        h.state.keyring_call(Close(serial));
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.closes.len(), 1, "a disarmed grant closes nothing");

        h.state.focus_window(key_box.id);
        let serial = h.state.keyring_call(Arm);
        let gone = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(h.state.focused, Some(gone.id));
        h.state.unmap_window(gone.id);
        assert_eq!(
            h.state.keyring_grant.window, None,
            "the unmap forgot the prompt"
        );
        h.state.keyring_call(Close(serial));
        h.roundtrip(&mut gcr);
        assert_eq!(
            gcr.side.closes.len(),
            1,
            "an unmapped prompt closes nothing"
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
}
