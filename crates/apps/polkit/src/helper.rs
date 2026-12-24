//! polkit's agent helper (`polkit-agent-helper-1`) and its line protocol. It runs PAM and tells
//! polkitd the result; we feed it the cookie, user and password, one line each, and read its
//! prompts back. Since polkit 125 it is socket-activated at `/run/polkit/agent-helper.socket`;
//! older installs have it setuid root, spawned by the agent. After the header lines both speak
//! the same prompts.
//!
//! A conversation starts when the dialog opens. With an fprintd finger enrolled and `pam_fprintd`
//! ahead of any password prompt in the `polkit-1` stack it reaches the helper at once, so the
//! stack can take the finger (a match ends it with SUCCESS); the password prompt waits for the
//! dialog's OK. Otherwise it reaches the helper only on OK, with the password.
//!
//! A helper that finds its input closed at the password prompt fails PAM, and pam_faillock counts
//! that against the account. The setuid helper keeps our real user ID, so Cancel ends it by
//! signal before its pipes close and no further PAM module runs. The socket's helper is root's
//! alone: it does not notice a hang-up while it waits on the reader, and nothing stops it from
//! reaching the prompt after that. [`Failures`] keeps the next boxes from adding to that count.
//!
//! Typed text answers a prompt only when the box showed that prompt, by its place in the
//! conversation, its text and its echo, while the text was typed. The box opens on a guess at
//! the first prompt (see `first`); when PAM asks something else, the text is dropped and wiped,
//! and the box asks PAM's prompt.

use reprisebus::mutex::lock;
use repriselogin::is_login_prompt;
use std::cell::{Cell, RefCell};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

/// One line from the helper, its `g_strescape` undone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// A prompt whose answer must not be shown: the password.
    PromptEchoOff(String),
    /// A prompt whose answer may be shown: the login name, or a one-time code.
    PromptEchoOn(String),
    Error(String),
    Info(String),
    Success,
    Failure,
}

/// Undo `g_strescape`: C escapes and octal `\ooo` bytes (how non-ASCII arrives, as UTF-8
/// bytes). An octal escape past 0o377 becomes `?`.
pub fn unescape(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        let Some(&next) = bytes.get(i + 1) else {
            out.push(b'\\');
            break;
        };
        i += 2;
        match next {
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'b' => out.push(0x08),
            b'f' => out.push(0x0c),
            b'v' => out.push(0x0b),
            b'"' => out.push(b'"'),
            b'\\' => out.push(b'\\'),
            b'0'..=b'7' => {
                let mut v = u32::from(next - b'0');
                let mut n = 1;
                while n < 3 && i < bytes.len() && (b'0'..=b'7').contains(&bytes[i]) {
                    v = v * 8 + u32::from(bytes[i] - b'0');
                    i += 1;
                    n += 1;
                }
                out.push(u8::try_from(v).unwrap_or(b'?'));
            }
            other => {
                out.push(b'\\');
                out.push(other);
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// One helper line, newline and escapes removed. `None` for a line the
/// protocol does not have, which ends the session as a failure.
pub fn parse_line(raw: &str) -> Option<Line> {
    let line = raw.strip_suffix('\n').unwrap_or(raw);
    let prompt = |prefix: &str| line.strip_prefix(prefix).map(unescape);
    if let Some(t) = prompt("PAM_PROMPT_ECHO_OFF ") {
        Some(Line::PromptEchoOff(t))
    } else if let Some(t) = prompt("PAM_PROMPT_ECHO_ON ") {
        Some(Line::PromptEchoOn(t))
    } else if let Some(t) = prompt("PAM_ERROR_MSG ") {
        Some(Line::Error(t))
    } else if let Some(t) = prompt("PAM_TEXT_INFO ") {
        Some(Line::Info(t))
    } else if line.trim() == "SUCCESS" {
        Some(Line::Success)
    } else if line.trim() == "FAILURE" {
        Some(Line::Failure)
    } else {
        None
    }
}

const SOCKET: &str = "/run/polkit/agent-helper.socket";
const SETUID_HELPER: &str = "/usr/lib/polkit-1/polkit-agent-helper-1";
/// How long a helper may stay silent (socket) or run (spawned) while we wait on it, so a wedged
/// helper cannot hold the thread. Time waiting for the user's typing or finger does not count.
const HELPER_TIMEOUT: Duration = Duration::from_secs(120);
/// The status line's start for a helper that cannot be reached, or went before it judged anything.
pub fn unreachable() -> String {
    reprisekit::tr!("polkit-helper-unreachable")
}

/// How one attempt ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The helper has already told polkitd.
    Success,
    Failed,
    /// The helper could not be reached or spawned at all, or went with no
    /// verdict before any answer of the conversation went out, so no attempt
    /// was judged: this consumes no retry.
    Unreachable,
}

/// What one attempt tells the dialog, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    Info(String),
    Error(String),
    /// The helper asks a question (the password, then any second factor) and waits for
    /// [`Session::answer`]. `echo` asks for an answer shown as it is typed (a one-time code).
    /// Text before the first belonged to an earlier step of the PAM stack (the fingerprint
    /// reader's, say).
    Prompt {
        text: String,
        echo: bool,
    },
    Done(Verdict),
}

/// Run one PAM conversation over an open transport whose header lines
/// (user, cookie) have been written. Each prompt reports [`Report::Prompt`]
/// and takes a fresh answer from `password`, which blocks until the dialog
/// has one; the user name answers a login prompt that comes first.
/// `password` returning None, or a line outside the protocol, ends the
/// conversation. Each answer is wiped once written. `deadline` hears
/// whether the next read waits on the helper (true) or on the user's
/// finger (false): an info line before any hidden prompt is the
/// fingerprint reader's.
pub fn converse<R: BufRead, W: Write>(
    mut reader: R,
    mut writer: W,
    user: &str,
    password: &mut dyn FnMut() -> Option<Zeroizing<String>>,
    deadline: &mut dyn FnMut(bool),
    report: &mut dyn FnMut(Report),
) {
    let mut line = String::new();
    let mut answered = false;
    let mut prompted = false;
    let mut timed = true;
    let verdict = loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break None,
            Ok(_) => {}
        }
        let parsed = parse_line(&line);
        let on = !(matches!(parsed, Some(Line::Info(_))) && !answered);
        if on != timed {
            timed = on;
            deadline(on);
        }
        let echo = matches!(parsed, Some(Line::PromptEchoOn(_)));
        match parsed {
            Some(Line::PromptEchoOn(t))
                if !std::mem::replace(&mut prompted, true) && is_login_prompt(&t) =>
            {
                if let Err(e) = send(&mut writer, user) {
                    break unsent(&mut reader, &e);
                }
            }
            Some(Line::PromptEchoOff(t) | Line::PromptEchoOn(t)) => {
                prompted = true;
                report(Report::Prompt {
                    text: t.trim_end().to_string(),
                    echo,
                });
                let Some(p) = password() else {
                    break None;
                };
                if let Err(e) = send(&mut writer, &p) {
                    answered |= e.partly;
                    break unsent(&mut reader, &e);
                }
                answered = true;
            }
            Some(Line::Error(t)) => report(Report::Error(t.trim_end().to_string())),
            Some(Line::Info(t)) => report(Report::Info(t.trim_end().to_string())),
            Some(Line::Success) => break Some(Verdict::Success),
            Some(Line::Failure) | None => break Some(Verdict::Failed),
        }
    };
    // No verdict line: once any answer went out, PAM may have judged it (and a second prompt
    // would tell a guesser the password was right), so it counts.
    let verdict = verdict.unwrap_or(if answered {
        Verdict::Failed
    } else {
        Verdict::Unreachable
    });
    report(Report::Done(verdict));
}

/// The longest answer the helper reads as one line: `fgets` into PAM_MAX_RESP_SIZE (512)
/// bytes holds 510 and the newline. The rest of a longer line would answer the next prompt.
const MAX_ANSWER: usize = 510;
/// How much of a hung-up helper's output is read for a verdict it printed before going.
const DRAIN: u64 = 4096;

/// A failed write of one line: whether any of its bytes went out, and whether the helper
/// hung up.
struct Unsent {
    partly: bool,
    hung_up: bool,
}

/// Write one answer line, cut to [`MAX_ANSWER`].
fn send(writer: &mut dyn Write, answer: &str) -> Result<(), Unsent> {
    use std::io::ErrorKind::{BrokenPipe, ConnectionReset, Interrupted, WriteZero};
    let answer = &answer.as_bytes()[..answer.len().min(MAX_ANSWER)];
    let mut line = Zeroizing::new(Vec::with_capacity(answer.len() + 1));
    line.extend_from_slice(answer);
    line.push(b'\n');
    let mut sent = 0;
    let written = loop {
        if sent == line.len() {
            break writer.flush();
        }
        match writer.write(&line[sent..]) {
            Ok(0) => break Err(WriteZero.into()),
            Ok(n) => sent += n,
            Err(e) if e.kind() == Interrupted => {}
            Err(e) => break Err(e),
        }
    };
    written.map_err(|e| {
        log::warn!("cannot write to the polkit helper: {e}");
        Unsent {
            partly: sent > 0,
            hung_up: matches!(e.kind(), BrokenPipe | ConnectionReset),
        }
    })
}

/// The verdict a hung-up helper printed before it went, if any. A helper still there after
/// another write error may be waiting on us, so nothing is read from it.
fn unsent<R: BufRead>(reader: &mut R, e: &Unsent) -> Option<Verdict> {
    if !e.hung_up {
        return None;
    }
    let mut rest = std::io::Read::take(reader, DRAIN);
    let mut line = String::new();
    loop {
        line.clear();
        match rest.read_line(&mut line) {
            Ok(0) | Err(_) => return None,
            Ok(_) => {}
        }
        match parse_line(&line) {
            Some(Line::Success) => return Some(Verdict::Success),
            Some(Line::Failure) => return Some(Verdict::Failed),
            _ => {}
        }
    }
}

/// Ends a conversation from outside its thread, even one blocked reading a helper waiting on
/// the fingerprint reader: the thread registers how (shut the socket, kill the child) once it
/// has a transport; a stop that came first runs it then.
#[derive(Default)]
struct Stop(Mutex<StopState>);

#[derive(Default)]
enum StopState {
    #[default]
    Armed,
    Hooked(Box<dyn FnOnce() + Send>),
    Fired,
}

impl Stop {
    fn on_stop(&self, f: Box<dyn FnOnce() + Send>) {
        let mut s = lock(&self.0);
        if matches!(*s, StopState::Fired) {
            drop(s);
            f();
        } else {
            *s = StopState::Hooked(f);
        }
    }

    fn stopped(&self) -> bool {
        matches!(*lock(&self.0), StopState::Fired)
    }

    fn fire(&self) {
        let prev = std::mem::replace(&mut *lock(&self.0), StopState::Fired);
        if let StopState::Hooked(f) = prev {
            f();
        }
    }
}

/// A prompt as the box shows it: PAM's text with its end trimmed, and whether the answer shows
/// as it is typed.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Prompt {
    pub text: String,
    pub echo: bool,
}

impl Prompt {
    /// What `pam_unix` asks on an untranslated system: the box's own Password field.
    pub fn password() -> Prompt {
        Prompt {
            text: "Password:".into(),
            echo: false,
        }
    }
}

/// The prompt the box showed while text was typed: its place among the prompts the conversation
/// reports (from 1; a login prompt answered with the user name is not one), and what it asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub n: u32,
    pub prompt: Prompt,
}

/// Text the box submitted, and the prompt it was typed under.
pub struct Answer {
    pub tag: Tag,
    pub text: Zeroizing<String>,
}

/// A conversation running on its own thread. Dropping it ends the
/// conversation: a password still waiting in it is wiped, and the
/// helper is hung up on.
pub struct Session {
    password: Sender<Answer>,
    stop: Arc<Stop>,
}

impl Session {
    /// Hand over `text`, typed while the box showed `tag`. False when the conversation is
    /// already over.
    pub fn answer(&self, tag: Tag, text: Zeroizing<String>) -> bool {
        self.password.send(Answer { tag, text }).is_ok()
    }
}

#[cfg(test)]
impl Session {
    /// A session with no helper behind it, and the end its passwords
    /// arrive at.
    pub fn detached() -> (Session, Receiver<Answer>) {
        let (password, rx) = mpsc::channel();
        let stop = Arc::new(Stop::default());
        (Session { password, stop }, rx)
    }

    /// A session with no helper behind it that runs `stopped` as it ends.
    pub fn stopping(stopped: impl FnOnce() + Send + 'static) -> Session {
        let (session, _) = Session::detached();
        session.stop.on_stop(Box::new(stopped));
        session
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.fire();
    }
}

/// A connected helper to read lines from and write ours to, header lines sent.
enum Transport {
    Socket(UnixStream),
    Child(std::process::Child),
}

/// Reach the helper: the systemd socket (polkit 125+), else the setuid binary. Writes the
/// header lines (the socket wants the user first; the child takes it as an argument). Paths are
/// parameters so tests can stand in.
fn connect_at(
    socket: &Path,
    helper: &Path,
    user: &str,
    cookie: &str,
) -> std::io::Result<Transport> {
    match UnixStream::connect(socket) {
        Ok(mut s) => {
            s.set_read_timeout(Some(HELPER_TIMEOUT))?;
            write!(s, "{user}\n{cookie}\n")?;
            Ok(Transport::Socket(s))
        }
        // Only a missing socket means an older polkit: from 125 on the
        // binary is not setuid, so spawning it would only fail PAM.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            log::info!(
                "no {} ({e}); spawning {}",
                socket.display(),
                helper.display()
            );
            let mut child = std::process::Command::new(helper)
                .arg(user)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()?;
            let stdin = child.stdin.as_mut().ok_or(std::io::ErrorKind::BrokenPipe)?;
            writeln!(stdin, "{cookie}")?;
            Ok(Transport::Child(child))
        }
        Err(e) => {
            log::warn!("cannot use {} ({e})", socket.display());
            Err(e)
        }
    }
}

/// What the spawned helper's watchdog hears.
enum Watch {
    /// We wait on the user, not the helper: the deadline is off.
    Pause,
    /// We wait on the helper again: a fresh deadline.
    Resume,
}

/// [`converse`] with a spawned helper, which is killed if it keeps us
/// waiting past `timeout` (a pipe has no read timeout), when `stop`
/// fires, and once the conversation is over. Its pipes close only after that.
fn converse_child(
    mut child: std::process::Child,
    user: &str,
    password: &mut dyn FnMut() -> Option<Zeroizing<String>>,
    timeout: Duration,
    stop: &Stop,
    report: &mut dyn FnMut(Report),
) {
    let (Some(stdout), Some(mut stdin)) = (child.stdout.take(), child.stdin.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        report(Report::Done(Verdict::Unreachable));
        return;
    };
    let child = Arc::new(Mutex::new(child));
    let kill = {
        let child = child.clone();
        move || {
            if let Err(e) = lock(&child).kill() {
                log::warn!("cannot end the polkit helper: {e}");
            }
        }
    };
    // In the caller of `fire`, so the signal is out before a dropped `Session` lets go of the
    // password `converse` waits for.
    stop.on_stop(Box::new(kill.clone()));
    let (watch_tx, watch_rx) = mpsc::channel::<Watch>();
    let mut stdout = BufReader::new(stdout);
    std::thread::scope(|scope| {
        let kill = &kill;
        scope.spawn(move || {
            let mut paused = false;
            // Killing closes the helper's stdout, which ends the read in
            // `converse`; the sender gone means the conversation is over.
            loop {
                let next = if paused {
                    watch_rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
                } else {
                    watch_rx.recv_timeout(timeout)
                };
                match next {
                    Ok(Watch::Pause) => paused = true,
                    Ok(Watch::Resume) => paused = false,
                    Err(RecvTimeoutError::Timeout) => {
                        kill();
                        break;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        let mut paused_password = || {
            let _ = watch_tx.send(Watch::Pause);
            let p = password();
            let _ = watch_tx.send(Watch::Resume);
            p
        };
        let mut deadline = |on: bool| {
            let _ = watch_tx.send(if on { Watch::Resume } else { Watch::Pause });
        };
        converse(
            &mut stdout,
            &mut stdin,
            user,
            &mut paused_password,
            &mut deadline,
            report,
        );
        drop(watch_tx);
    });
    kill();
    drop((stdin, stdout));
    stop.on_stop(Box::new(|| {}));
    let _ = lock(&child).wait();
}

/// Start a conversation for `user` on its own thread: connect, converse,
/// send every `Report` down `tx` and wake the app after each. None when
/// the thread could not start.
pub fn authenticate(
    user: String,
    cookie: String,
    tx: Sender<Report>,
    waker: repriseapp::Waker,
) -> Option<Session> {
    authenticate_at(
        PathBuf::from(SOCKET),
        PathBuf::from(SETUID_HELPER),
        crate::agent::current_user,
        takes_finger,
        &FAILURES,
        user,
        cookie,
        tx,
        Box::new(move || waker.wake()),
    )
}

/// Whether a conversation for `user` can end with a finger before it asks for a password. The
/// stack comes first, so fprintd starts only for one that reads it.
fn takes_finger(user: &str) -> bool {
    stack_reads_finger(&PAM_DIRS.map(Path::new)) && reprisebus::fprint::has_finger(user)
}

/// Longer than the 15 minutes in which `pam_faillock` adds failures up (its `fail_interval`),
/// with room for the reader step that runs on after a hang-up.
const FAILURES_ADD_UP: Duration = Duration::from_secs(20 * 60);
static FAILURES: Failures = Failures::new();

/// Whether a conversation over the socket ended unanswered, which `pam_faillock` may count as a
/// wrong password though nobody typed one. For [`FAILURES_ADD_UP`] after it no conversation
/// starts before the password is in, so the next box cancelled untouched costs nothing. A
/// password that succeeds ends that; a finger's success does not, as it ends the stack before
/// `pam_faillock` clears its count. A wrong password does not start it: the reader stays on for
/// the retry.
struct Failures(Mutex<Counted>);

struct Counted {
    /// Conversations under way, each a failure until it succeeds.
    open: u32,
    last: Option<Instant>,
}

impl Failures {
    const fn new() -> Failures {
        Failures(Mutex::new(Counted {
            open: 0,
            last: None,
        }))
    }

    fn may_add_up(&self, now: Instant) -> bool {
        let c = lock(&self.0);
        c.open > 0 || (c.last).is_some_and(|t| now.saturating_duration_since(t) < FAILURES_ADD_UP)
    }

    fn begin(&self) {
        lock(&self.0).open += 1;
    }

    /// A conversation ended with `verdict`; `answered` once the person's answer went to it.
    fn end(&self, verdict: Verdict, answered: bool, now: Instant) {
        let mut c = lock(&self.0);
        c.open = c.open.saturating_sub(1);
        match (verdict, answered) {
            (Verdict::Success, true) => c.last = None,
            (Verdict::Failed | Verdict::Unreachable, false) => c.last = Some(now),
            (Verdict::Success, false) | (Verdict::Failed | Verdict::Unreachable, true) => {}
        }
    }
}

/// Where libpam looks for a service and for a file one includes, the first that has it.
const PAM_DIRS: [&str; 2] = ["/etc/pam.d", "/usr/lib/pam.d"];
const PAM_INCLUDE_DEPTH: u32 = 8;
const PAM_FILE_MAX: u64 = 64 * 1024;

/// Modules whose `auth` step never prompts. `pam_faillock` is one only as `preauth`.
const NEVER_ASK: [&str; 11] = [
    "pam_deny",
    "pam_env",
    "pam_faildelay",
    "pam_localuser",
    "pam_nologin",
    "pam_permit",
    "pam_rootok",
    "pam_shells",
    "pam_succeed_if",
    "pam_usertype",
    "pam_warn",
];

/// What an `auth` stack does first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum First {
    Finger,
    /// It may ask for a password, or cannot be told.
    MayAsk,
    /// Neither: what follows it decides.
    Nothing,
}

/// Whether the `polkit-1` stack in `dirs` reaches `pam_fprintd` before any module that may ask
/// for a password.
fn stack_reads_finger(dirs: &[&Path]) -> bool {
    file_first(dirs, "polkit-1", 0, &mut Vec::new()) == First::Finger
}

/// What the `auth` lines of the file `name`, `depth` includes down, do first. `seen` holds the
/// files read so far: each is read once, so a loop ends.
fn file_first(dirs: &[&Path], name: &str, depth: u32, seen: &mut Vec<String>) -> First {
    if depth > PAM_INCLUDE_DEPTH || seen.iter().any(|s| s == name) {
        return First::MayAsk;
    }
    seen.push(name.to_string());
    let Some(text) = pam_file(dirs, name) else {
        return First::MayAsk;
    };
    for line in pam_lines(&text) {
        let Some((kind, rest)) = pam_token(&line) else {
            continue;
        };
        let kind = kind.strip_prefix('-').unwrap_or(kind);
        let is = |k: &str| kind.eq_ignore_ascii_case(k);
        let first = if is("@include") {
            match pam_token(rest) {
                Some((file, _)) => file_first(dirs, file, depth + 1, seen),
                None => First::MayAsk,
            }
        } else if is("auth") {
            auth_first(dirs, rest, depth, seen)
        } else if is("account") || is("password") || is("session") {
            First::Nothing
        } else {
            First::MayAsk
        };
        if first != First::Nothing {
            return first;
        }
    }
    First::Nothing
}

/// [`file_first`] for one `auth` line, from its control on.
fn auth_first(dirs: &[&Path], rest: &str, depth: u32, seen: &mut Vec<String>) -> First {
    let Some((control, rest)) = pam_token(rest) else {
        return First::MayAsk;
    };
    let Some((module, args)) = pam_token(rest) else {
        return First::MayAsk;
    };
    if ["include", "substack"]
        .iter()
        .any(|c| control.eq_ignore_ascii_case(c))
    {
        return file_first(dirs, module, depth + 1, seen);
    }
    let module = module.rsplit('/').next().unwrap_or_default();
    let module = module.strip_suffix(".so").unwrap_or(module);
    if module == "pam_fprintd" {
        return First::Finger;
    }
    // A number in a bracketed control skips that many modules, maybe the reader.
    if control.contains(|c: char| c.is_ascii_digit()) {
        return First::MayAsk;
    }
    let preauth = || {
        let mut args = args.split(PAM_BLANK);
        args.clone().any(|a| a == "preauth") && !args.any(|a| a == "authfail" || a == "authsucc")
    };
    if NEVER_ASK.contains(&module) || (module == "pam_faillock" && preauth()) {
        First::Nothing
    } else {
        First::MayAsk
    }
}

const PAM_BLANK: [char; 2] = [' ', '\t'];

/// The first token of `line` and what follows it, as libpam cuts them: a `[...]` is one token
/// that a `\]` does not end. None for a line with no more tokens.
fn pam_token(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start_matches(PAM_BLANK);
    if let Some(inner) = line.strip_prefix('[') {
        let mut escaped = false;
        let end = inner.find(|c| {
            let ends = c == ']' && !escaped;
            escaped = c == '\\';
            ends
        });
        return Some(end.map_or((inner, ""), |i| (&inner[..i], &inner[i + 1..])));
    }
    let end = line.find(PAM_BLANK).unwrap_or(line.len());
    (end > 0).then(|| line.split_at(end))
}

/// The file `name` from the first of `dirs` that has it.
fn pam_file(dirs: &[&Path], name: &str) -> Option<String> {
    for dir in dirs {
        match reprisefs::ops::read_regular(&dir.join(name), PAM_FILE_MAX) {
            Ok(text) => return Some(String::from_utf8_lossy(&text).into_owned()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                log::info!("cannot read the PAM file {name}: {e}");
                return None;
            }
        }
    }
    None
}

/// `text`'s lines as libpam reads them: cut at a `#`, else one ending in a backslash joined to
/// the next.
fn pam_lines(text: &str) -> Vec<String> {
    let mut lines = vec![String::new()];
    for raw in text.split('\n') {
        let (part, joined) = match raw.split_once('#') {
            Some((p, _)) => (p, false),
            None => match raw.trim_end_matches(PAM_BLANK).strip_suffix('\\') {
                Some(p) => (p, true),
                None => (raw, false),
            },
        };
        if let Some(line) = lines.last_mut() {
            line.push_str(part);
            line.push(' ');
        }
        if !joined {
            lines.push(String::new());
        }
    }
    lines
}

/// [`authenticate`] with the socket, the binary, the session user, the
/// finger check and the failures given, so a test can stand in for each.
#[allow(clippy::too_many_arguments)]
fn authenticate_at(
    socket: PathBuf,
    helper: PathBuf,
    session_user: fn() -> Option<String>,
    finger: fn(&str) -> bool,
    failures: &'static Failures,
    user: String,
    cookie: String,
    tx: Sender<Report>,
    wake: Box<dyn Fn() + Send>,
) -> Option<Session> {
    let (password_tx, password_rx) = mpsc::channel::<Answer>();
    let stop = Arc::new(Stop::default());
    let thread_stop = stop.clone();
    let spawned = std::thread::Builder::new()
        .name("reprise-polkit-helper".into())
        .spawn(move || {
            let mut report = |r: Report| {
                if tx.send(r).is_ok() {
                    wake();
                }
            };
            // fprintd asks polkit before it answers about another user's
            // fingers, and that question would come back to this agent.
            let own = session_user().as_deref() == Some(user.as_str());
            let early = own && !failures.may_add_up(Instant::now()) && finger(&user);
            run(
                &socket,
                &helper,
                early,
                own.then_some(failures),
                &user,
                &cookie,
                password_rx,
                &thread_stop,
                &mut report,
            );
        });
    match spawned {
        Ok(_) => Some(Session {
            password: password_tx,
            stop,
        }),
        Err(e) => {
            log::error!("cannot start the helper thread: {e}");
            None
        }
    }
}

/// The helper thread's body. `early` reaches the helper before the
/// password is in, for a PAM step (the fingerprint reader) that may come
/// first; otherwise nothing happens until the password is, and a session
/// dropped before then leaves no attempt behind. `failures` hears of a
/// conversation over the socket.
#[allow(clippy::too_many_arguments)]
fn run(
    socket: &Path,
    helper: &Path,
    early: bool,
    failures: Option<&Failures>,
    user: &str,
    cookie: &str,
    password_rx: Receiver<Answer>,
    stop: &Stop,
    report: &mut dyn FnMut(Report),
) {
    let mut first = None;
    if !early {
        match password_rx.recv() {
            Ok(p) => first = Some(p),
            Err(_) => return,
        }
    }
    if stop.stopped() {
        return;
    }
    let asked = RefCell::new(Tag {
        n: 0,
        prompt: Prompt::password(),
    });
    let report = &mut |r: Report| {
        if let Report::Prompt { text, echo } = &r {
            let mut asked = asked.borrow_mut();
            asked.n += 1;
            asked.prompt = Prompt {
                text: text.clone(),
                echo: *echo,
            };
        }
        report(r);
    };
    let answered = Cell::new(false);
    // Text typed under another prompt is dropped, wiped, and the next answer awaited.
    let mut password = || loop {
        let a = first.take().or_else(|| password_rx.recv().ok())?;
        if a.tag == *asked.borrow() {
            answered.set(true);
            break Some(a.text);
        }
    };
    match connect_at(socket, helper, user, cookie) {
        Ok(Transport::Socket(s)) => {
            if let Some(f) = failures {
                f.begin();
            }
            // Heard before the box is, which may open the next conversation at once.
            let report = &mut |r: Report| {
                if let (Report::Done(verdict), Some(f)) = (&r, failures) {
                    f.end(*verdict, answered.get(), Instant::now());
                }
                report(r);
            };
            let (reader, hangup) = match (s.try_clone(), s.try_clone()) {
                (Ok(r), Ok(h)) => (BufReader::new(r), h),
                (Err(e), _) | (_, Err(e)) => {
                    report(Report::Error(e.to_string()));
                    report(Report::Done(Verdict::Unreachable));
                    return;
                }
            };
            // Ends a read blocked on the helper; the helper sees the
            // hang-up on its next write.
            stop.on_stop(Box::new(move || {
                let _ = hangup.shutdown(std::net::Shutdown::Both);
            }));
            let timer = s.try_clone().ok();
            let mut deadline = |on: bool| {
                if let Some(t) = &timer {
                    let _ = t.set_read_timeout(on.then_some(HELPER_TIMEOUT));
                }
            };
            converse(reader, s, user, &mut password, &mut deadline, report);
        }
        Ok(Transport::Child(child)) => {
            converse_child(child, user, &mut password, HELPER_TIMEOUT, stop, report);
        }
        Err(e) => {
            report(Report::Error(format!("{}: {e}", unreachable())));
            report(Report::Done(Verdict::Unreachable));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescape_undoes_g_strescape() {
        assert_eq!(unescape("plain"), "plain");
        assert_eq!(unescape(r#"a\nb\tc\"d\\e"#), "a\nb\tc\"d\\e");
        // Non-ASCII bytes come as octal escapes of the UTF-8 bytes.
        assert_eq!(unescape(r"caf\303\251"), "café");
        // A trailing lone backslash is kept, not dropped.
        assert_eq!(unescape(r"end\"), "end\\");
        // An octal escape past one byte becomes '?'.
        assert_eq!(unescape(r"a\777b"), "a?b");
    }

    #[test]
    fn parse_line_knows_every_prefix() {
        assert_eq!(
            parse_line("PAM_PROMPT_ECHO_OFF Password: "),
            Some(Line::PromptEchoOff("Password: ".into()))
        );
        assert_eq!(
            parse_line("PAM_PROMPT_ECHO_ON login: "),
            Some(Line::PromptEchoOn("login: ".into()))
        );
        assert_eq!(
            parse_line(r"PAM_ERROR_MSG Authentication failure\n"),
            Some(Line::Error("Authentication failure\n".into()))
        );
        assert_eq!(
            parse_line("PAM_TEXT_INFO hello"),
            Some(Line::Info("hello".into()))
        );
        assert_eq!(parse_line("SUCCESS"), Some(Line::Success));
        assert_eq!(parse_line("FAILURE"), Some(Line::Failure));
        assert_eq!(parse_line("SUCCESS\n"), Some(Line::Success));
        assert_eq!(
            parse_line("PAM_PROMPT_ECHO_OFF"),
            None,
            "a prompt needs its space"
        );
        assert_eq!(parse_line("garbage"), None);
        assert_eq!(parse_line("SUCCESSFUL"), None, "not just a prefix match");
    }

    /// Play the helper on one end of a socket pair: read the two
    /// header lines, prompt, read the answer, say `verdict`.
    fn fake_helper(
        sock: UnixStream,
        verdict: &'static str,
    ) -> std::thread::JoinHandle<Vec<String>> {
        std::thread::spawn(move || {
            let mut r = BufReader::new(sock.try_clone().unwrap());
            let mut w = sock;
            let mut got = Vec::new();
            let mut line = String::new();
            for _ in 0..2 {
                line.clear();
                r.read_line(&mut line).unwrap();
                got.push(line.trim_end().to_string());
            }
            w.write_all(b"PAM_TEXT_INFO hi\n").unwrap();
            for prompt in [
                "PAM_PROMPT_ECHO_ON login: ",
                "PAM_PROMPT_ECHO_OFF Password: ",
            ] {
                writeln!(w, "{prompt}").unwrap();
                line.clear();
                r.read_line(&mut line).unwrap();
                got.push(line.trim_end().to_string());
            }
            w.write_all(verdict.as_bytes()).unwrap();
            w.write_all(b"\n").unwrap();
            got
        })
    }

    /// A password source that answers `p` and counts the asks.
    fn answers(p: &'static str, asked: &mut u32) -> impl FnMut() -> Option<Zeroizing<String>> {
        move || {
            *asked += 1;
            Some(Zeroizing::new(p.to_string()))
        }
    }

    #[test]
    fn converse_answers_the_prompts_and_reports_the_verdict() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let helper = fake_helper(theirs, "SUCCESS");
        let mut reports = Vec::new();
        let reader = BufReader::new(ours.try_clone().unwrap());
        let mut w = ours;
        w.write_all(b"alice\ncookie-1\n").unwrap();
        let mut asked = 0;
        converse(
            reader,
            w,
            "alice",
            &mut answers("hunter2", &mut asked),
            &mut |_| {},
            &mut |r| reports.push(r),
        );
        assert_eq!(
            helper.join().unwrap(),
            ["alice", "cookie-1", "alice", "hunter2"]
        );
        assert_eq!(
            reports,
            [
                Report::Info("hi".into()),
                Report::Prompt {
                    text: "Password:".into(),
                    echo: false,
                },
                Report::Done(Verdict::Success)
            ]
        );
        assert_eq!(asked, 1);
    }

    #[test]
    fn converse_reports_failure_and_eof_after_the_password_as_failed() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let helper = fake_helper(theirs, "FAILURE");
        let mut reports = Vec::new();
        let reader = BufReader::new(ours.try_clone().unwrap());
        let mut w = ours;
        w.write_all(b"bob\nc\n").unwrap();
        let mut asked = 0;
        converse(
            reader,
            w,
            "bob",
            &mut answers("x", &mut asked),
            &mut |_| {},
            &mut |r| reports.push(r),
        );
        helper.join().unwrap();
        assert_eq!(reports.last(), Some(&Report::Done(Verdict::Failed)));

        // A helper that hangs up after the password is a failure too.
        let (ours, theirs) = UnixStream::pair().unwrap();
        let helper = std::thread::spawn(move || {
            let mut r = BufReader::new(theirs.try_clone().unwrap());
            let mut w = theirs;
            w.write_all(b"PAM_PROMPT_ECHO_OFF Password: \n").unwrap();
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
        });
        let mut reports = Vec::new();
        let reader = BufReader::new(ours.try_clone().unwrap());
        converse(
            reader,
            ours,
            "bob",
            &mut answers("x", &mut asked),
            &mut |_| {},
            &mut |r| reports.push(r),
        );
        helper.join().unwrap();
        assert_eq!(
            reports,
            [
                Report::Prompt {
                    text: "Password:".into(),
                    echo: false,
                },
                Report::Done(Verdict::Failed)
            ]
        );
    }

    /// With `pam_fprintd` ahead of the password, a finger ends the
    /// conversation before any prompt: no password is asked for.
    #[test]
    fn a_finger_succeeds_without_a_password() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let helper = std::thread::spawn(move || {
            let mut w = theirs;
            w.write_all(b"PAM_TEXT_INFO Place your finger on the fingerprint reader\n")
                .unwrap();
            w.write_all(b"SUCCESS\n").unwrap();
        });
        let mut reports = Vec::new();
        let mut asked = 0;
        converse(
            BufReader::new(ours.try_clone().unwrap()),
            ours,
            "alice",
            &mut answers("unused", &mut asked),
            &mut |_| {},
            &mut |r| reports.push(r),
        );
        helper.join().unwrap();
        assert_eq!(asked, 0);
        assert_eq!(
            reports,
            [
                Report::Info("Place your finger on the fingerprint reader".into()),
                Report::Done(Verdict::Success)
            ]
        );
    }

    /// A second hidden prompt (a second factor) asks the dialog again, with its own text, and
    /// gets the new answer rather than the password.
    #[test]
    fn a_second_prompt_gets_a_fresh_answer() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let helper = std::thread::spawn(move || {
            let mut r = BufReader::new(theirs.try_clone().unwrap());
            let mut w = theirs;
            let mut got = Vec::new();
            for prompt in ["Password: ", "Verification code: "] {
                writeln!(w, "PAM_PROMPT_ECHO_OFF {prompt}").unwrap();
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                got.push(line.trim_end().to_string());
            }
            w.write_all(b"SUCCESS\n").unwrap();
            got
        });
        let mut reports = Vec::new();
        let mut given = ["hunter2", "123456"].into_iter();
        converse(
            BufReader::new(ours.try_clone().unwrap()),
            ours,
            "alice",
            &mut || given.next().map(|a| Zeroizing::new(a.to_string())),
            &mut |_| {},
            &mut |r| reports.push(r),
        );
        assert_eq!(helper.join().unwrap(), ["hunter2", "123456"]);
        assert_eq!(
            reports,
            [
                Report::Prompt {
                    text: "Password:".into(),
                    echo: false,
                },
                Report::Prompt {
                    text: "Verification code:".into(),
                    echo: false,
                },
                Report::Done(Verdict::Success)
            ]
        );
    }

    /// Only a login prompt that comes first gets the user name; a shown prompt after it (a
    /// one-time code) is the dialog's to answer, shown as typed.
    #[test]
    fn a_shown_prompt_past_the_first_is_asked_of_the_dialog() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let helper = std::thread::spawn(move || {
            let mut r = BufReader::new(theirs.try_clone().unwrap());
            let mut w = theirs;
            let mut got = Vec::new();
            for prompt in [
                "PAM_PROMPT_ECHO_OFF Password: ",
                "PAM_PROMPT_ECHO_ON Passcode: ",
            ] {
                writeln!(w, "{prompt}").unwrap();
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                got.push(line.trim_end().to_string());
            }
            w.write_all(b"SUCCESS\n").unwrap();
            got
        });
        let mut reports = Vec::new();
        let mut given = ["hunter2", "123456"].into_iter();
        converse(
            BufReader::new(ours.try_clone().unwrap()),
            ours,
            "alice",
            &mut || given.next().map(|a| Zeroizing::new(a.to_string())),
            &mut |_| {},
            &mut |r| reports.push(r),
        );
        assert_eq!(helper.join().unwrap(), ["hunter2", "123456"]);
        assert_eq!(
            reports[1],
            Report::Prompt {
                text: "Passcode:".into(),
                echo: true,
            }
        );
    }

    /// The reader's info line before any prompt lifts the deadline; the next line puts it back.
    #[test]
    fn the_deadline_rests_while_the_reader_waits() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let helper = std::thread::spawn(move || {
            let mut r = BufReader::new(theirs.try_clone().unwrap());
            let mut w = theirs;
            w.write_all(b"PAM_TEXT_INFO Place your finger on the fingerprint reader\n")
                .unwrap();
            w.write_all(b"PAM_PROMPT_ECHO_OFF Password: \n").unwrap();
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            w.write_all(b"PAM_TEXT_INFO Account expires soon\nSUCCESS\n")
                .unwrap();
        });
        let mut deadlines = Vec::new();
        let mut asked = 0;
        converse(
            BufReader::new(ours.try_clone().unwrap()),
            ours,
            "alice",
            &mut answers("hunter2", &mut asked),
            &mut |on| deadlines.push(on),
            &mut |_| {},
        );
        helper.join().unwrap();
        assert_eq!(
            deadlines,
            [false, true],
            "an info line after the password waits on the helper"
        );
    }

    /// A hang-up before any password judged nothing, and no password
    /// from the dialog (it closed) ends the conversation the same way.
    #[test]
    fn ending_before_the_password_spends_no_attempt() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        drop(theirs);
        let mut reports = Vec::new();
        let mut asked = 0;
        converse(
            BufReader::new(ours.try_clone().unwrap()),
            ours,
            "bob",
            &mut answers("x", &mut asked),
            &mut |_| {},
            &mut |r| reports.push(r),
        );
        assert_eq!(reports, [Report::Done(Verdict::Unreachable)]);

        let (ours, theirs) = UnixStream::pair().unwrap();
        let mut w = theirs;
        w.write_all(b"PAM_PROMPT_ECHO_OFF Password: \n").unwrap();
        let mut reports = Vec::new();
        converse(
            BufReader::new(ours.try_clone().unwrap()),
            ours,
            "bob",
            &mut || None,
            &mut |_| {},
            &mut |r| reports.push(r),
        );
        assert_eq!(
            reports,
            [
                Report::Prompt {
                    text: "Password:".into(),
                    echo: false,
                },
                Report::Done(Verdict::Unreachable)
            ]
        );
    }

    /// A helper that goes with no verdict line spends no attempt while no answer of the
    /// conversation went out (a login name is not one); once one did, PAM may have judged it.
    #[test]
    fn a_helper_gone_without_a_verdict_spends_an_attempt_once_an_answer_went_out() {
        const PASSWORD: &str = "PAM_PROMPT_ECHO_OFF Password: ";
        const CODE: &str = "PAM_PROMPT_ECHO_OFF Verification code: ";
        const SHOWN_CODE: &str = "PAM_PROMPT_ECHO_ON Verification code: ";
        const LOGIN: &str = "PAM_PROMPT_ECHO_ON login: ";
        for (prompts, reads_last, verdict) in [
            (&[PASSWORD][..], false, Verdict::Unreachable),
            (&[SHOWN_CODE], false, Verdict::Unreachable),
            (&[LOGIN, PASSWORD], false, Verdict::Unreachable),
            (&[PASSWORD, CODE], false, Verdict::Failed),
            (&[PASSWORD, SHOWN_CODE], false, Verdict::Failed),
            (&[PASSWORD, CODE], true, Verdict::Failed),
        ] {
            let shown = prompts.iter().filter(|p| **p != LOGIN).count();
            let (ours, theirs) = UnixStream::pair().unwrap();
            let helper = std::thread::spawn(move || {
                let mut r = BufReader::new(theirs.try_clone().unwrap());
                let mut w = theirs;
                for (n, prompt) in prompts.iter().enumerate() {
                    writeln!(w, "{prompt}").unwrap();
                    if n + 1 < prompts.len() || reads_last {
                        r.read_line(&mut String::new()).unwrap();
                    }
                }
                // Not by the close alone: a helper another test thread forks holds a copy of
                // the fd until it execs.
                w.shutdown(std::net::Shutdown::Both).unwrap();
            });
            let mut helper = Some(helper);
            let mut asked = 0;
            let mut reports = Vec::new();
            converse(
                BufReader::new(ours.try_clone().unwrap()),
                ours,
                "bob",
                &mut || {
                    asked += 1;
                    if asked == shown && !reads_last {
                        helper.take().unwrap().join().unwrap();
                    }
                    Some(Zeroizing::new(format!("answer {asked}")))
                },
                &mut |_| {},
                &mut |r| reports.push(r),
            );
            if let Some(h) = helper {
                h.join().unwrap();
            }
            assert_eq!(
                reports.last(),
                Some(&Report::Done(verdict)),
                "{prompts:?}, last answer read: {reads_last}"
            );
        }
    }

    /// A writer that takes `room` bytes, then fails with `fails`.
    struct Refusing {
        room: usize,
        fails: std::io::ErrorKind,
    }

    impl Write for Refusing {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.room == 0 {
                return Err(self.fails.into());
            }
            let n = buf.len().min(self.room);
            self.room -= n;
            Ok(n)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Any write error that left no byte of an answer out spends no attempt, the login name's
    /// included; one that left part of an answer out may have reached PAM.
    #[test]
    fn a_failed_write_spends_an_attempt_only_once_part_of_an_answer_went_out() {
        use std::io::ErrorKind::{BrokenPipe, Other};
        let login = "PAM_PROMPT_ECHO_ON login: \nPAM_PROMPT_ECHO_OFF Password: \n";
        let password = "PAM_PROMPT_ECHO_OFF Password: \n";
        let two = "PAM_PROMPT_ECHO_OFF Password: \nPAM_PROMPT_ECHO_ON Verification code: \n";
        for (lines, room, fails, verdict) in [
            (login, 0, BrokenPipe, Verdict::Unreachable),
            (login, 0, Other, Verdict::Unreachable),
            (login, 2, Other, Verdict::Unreachable),
            (password, 0, Other, Verdict::Unreachable),
            (password, 3, Other, Verdict::Failed),
            (password, 3, BrokenPipe, Verdict::Failed),
            (two, "pw\n".len(), Other, Verdict::Failed),
            (two, "pw\n".len(), BrokenPipe, Verdict::Failed),
        ] {
            let mut reports = Vec::new();
            converse(
                std::io::Cursor::new(lines),
                Refusing { room, fails },
                "bob",
                &mut || Some(Zeroizing::new("pw".to_string())),
                &mut |_| {},
                &mut |r| reports.push(r),
            );
            assert_eq!(
                reports.last(),
                Some(&Report::Done(verdict)),
                "{lines:?}: {room} bytes taken, then {fails:?}"
            );
        }
    }

    /// A helper that judged and printed its verdict before it went is heard, though our write
    /// to it failed.
    #[test]
    fn a_verdict_printed_before_the_hang_up_wins() {
        for (said, verdict) in [("FAILURE", Verdict::Failed), ("SUCCESS", Verdict::Success)] {
            let (ours, theirs) = UnixStream::pair().unwrap();
            let mut w = theirs;
            writeln!(w, "PAM_PROMPT_ECHO_OFF Password: \n{said}").unwrap();
            drop(w);
            let mut reports = Vec::new();
            converse(
                BufReader::new(ours.try_clone().unwrap()),
                ours,
                "bob",
                &mut || Some(Zeroizing::new("pw".to_string())),
                &mut |_| {},
                &mut |r| reports.push(r),
            );
            assert_eq!(reports.last(), Some(&Report::Done(verdict)), "{said}");
        }
    }

    /// The helper reads an answer with `fgets` into PAM_MAX_RESP_SIZE (512) bytes: a longer line
    /// would leave its rest to answer the next prompt.
    #[test]
    fn an_answer_goes_out_cut_to_what_the_helper_reads_as_one_line() {
        let mut written = Vec::new();
        converse(
            std::io::Cursor::new("PAM_PROMPT_ECHO_OFF Password: \n"),
            &mut written,
            "bob",
            &mut || Some(Zeroizing::new("a".repeat(600))),
            &mut |_| {},
            &mut |_| {},
        );
        assert_eq!(written.len(), 511, "510 bytes and the newline");
        assert!(written[..510].iter().all(|&b| b == b'a') && written[510] == b'\n');
    }

    /// Dropping the session ends a conversation blocked on a helper
    /// that says nothing (one waiting on the fingerprint reader).
    #[test]
    fn dropping_the_session_hangs_up_on_a_silent_helper() {
        let dir = scratch("stop");
        let sock = dir.join("agent-helper.socket");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let (accepted_tx, accepted) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let (conn, _) = listener.accept().unwrap();
            let _ = accepted_tx.send(());
            let mut r = BufReader::new(conn);
            let mut rest = Vec::new();
            // Returns once the agent hangs up.
            let _ = std::io::Read::read_to_end(&mut r, &mut rest);
        });
        let (tx, rx) = mpsc::channel();
        let session = authenticate_at(
            sock,
            dir.join("no-helper"),
            || Some("alice".into()),
            |_| true,
            failures(),
            "alice".into(),
            "c-5".into(),
            tx,
            Box::new(|| {}),
        )
        .expect("the thread starts");
        accepted
            .recv_timeout(Duration::from_secs(5))
            .expect("the thread connects");
        drop(session);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(Report::Done(Verdict::Unreachable))
        );
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A session dropped before its thread connects never reaches the
    /// helper at all.
    #[test]
    fn a_stop_before_connecting_reaches_nothing() {
        let stop = Stop::default();
        stop.fire();
        let (_ptx, prx) = mpsc::channel();
        let mut reports = Vec::new();
        run(
            Path::new("/nonexistent/socket"),
            Path::new("/nonexistent/helper"),
            true,
            None,
            "alice",
            "c",
            prx,
            &stop,
            &mut |r| reports.push(r),
        );
        assert!(reports.is_empty());
    }

    /// Without a finger the helper is reached only with the password in
    /// hand: a session dropped before OK never connects, so PAM never
    /// sees a hung-up conversation.
    #[test]
    fn without_a_finger_the_helper_waits_for_the_password() {
        let dir = scratch("late");
        let sock = dir.join("agent-helper.socket");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        listener.set_nonblocking(true).unwrap();
        let start = |tx| {
            authenticate_at(
                sock.clone(),
                dir.join("no-helper"),
                || Some("alice".into()),
                |_| false,
                failures(),
                "alice".into(),
                "c-8".into(),
                tx,
                Box::new(|| {}),
            )
            .expect("the thread starts")
        };

        let (tx, rx) = mpsc::channel();
        let session = start(tx);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            listener.accept().map(|_| ()).map_err(|e| e.kind()),
            Err(std::io::ErrorKind::WouldBlock),
            "no connection before the password"
        );
        drop(session);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Err(RecvTimeoutError::Disconnected),
            "the thread ends with no report"
        );
        assert_eq!(
            listener.accept().map(|_| ()).map_err(|e| e.kind()),
            Err(std::io::ErrorKind::WouldBlock),
            "no connection after the drop"
        );

        let (tx, rx) = mpsc::channel();
        let session = start(tx);
        assert!(session.answer(own_field(), Zeroizing::new("hunter2".into())));
        listener.set_nonblocking(false).unwrap();
        let (conn, _) = listener.accept().unwrap();
        let mut r = BufReader::new(conn.try_clone().unwrap());
        let mut w = conn;
        let mut got = Vec::new();
        for _ in 0..2 {
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            got.push(line.trim_end().to_string());
        }
        w.write_all(b"PAM_PROMPT_ECHO_OFF Password: \n").unwrap();
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        got.push(line.trim_end().to_string());
        w.write_all(b"SUCCESS\n").unwrap();
        assert_eq!(got, ["alice", "c-8", "hunter2"]);
        let reports: Vec<Report> = (0..2)
            .map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap())
            .collect();
        assert_eq!(
            reports,
            [
                Report::Prompt {
                    text: "Password:".into(),
                    echo: false,
                },
                Report::Done(Verdict::Success)
            ]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn no_finger_check_for_another_user() {
        static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let dir = scratch("other-user");
        for user in ["bob", "alice"] {
            let (tx, rx) = mpsc::channel();
            let session = authenticate_at(
                dir.join("agent-helper.socket"),
                dir.join("no-helper"),
                || Some("alice".into()),
                |user| {
                    lock(&ASKED).push(user.to_string());
                    false
                },
                failures(),
                user.into(),
                "c-12".into(),
                tx,
                Box::new(|| {}),
            )
            .expect("the thread starts");
            drop(session);
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(5)),
                Err(RecvTimeoutError::Disconnected)
            );
        }
        assert_eq!(*lock(&ASKED), ["alice"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn failures() -> &'static Failures {
        Box::leak(Box::new(Failures::new()))
    }

    /// The box's own Password field, before PAM has asked anything.
    fn own_field() -> Tag {
        tag(1, "Password:", false)
    }

    fn tag(n: u32, text: &str, echo: bool) -> Tag {
        Tag {
            n,
            prompt: Prompt {
                text: text.into(),
                echo,
            },
        }
    }

    /// Accept the agent's connection, failing after 5 s instead of waiting for ever.
    fn accept(listener: &std::os::unix::net::UnixListener) -> UnixStream {
        listener.set_nonblocking(true).unwrap();
        let start = std::time::Instant::now();
        loop {
            match listener.accept() {
                Ok((conn, _)) => {
                    conn.set_nonblocking(false).unwrap();
                    conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                    return conn;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(start.elapsed() < Duration::from_secs(5), "no connection");
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("accept: {e}"),
            }
        }
    }

    /// Play the helper on `sock`: take the header lines, then ask each of `prompts` (whole
    /// lines) once `go` fires, and say SUCCESS only if the answers are `want`. Every read gives
    /// up after 5 s, so an answer the agent holds back fails the test instead of hanging it.
    fn prompting_helper(
        sock: PathBuf,
        prompts: &'static [&'static str],
        want: &'static [&'static str],
    ) -> (std::thread::JoinHandle<Vec<String>>, Sender<()>) {
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let helper = std::thread::spawn(move || {
            let conn = accept(&listener);
            let mut r = BufReader::new(conn.try_clone().unwrap());
            let mut w = conn;
            let mut got = Vec::new();
            let mut read = |got: &mut Vec<String>| {
                let mut line = String::new();
                r.read_line(&mut line).expect("an answer within 5 s");
                got.push(line.trim_end().to_string());
            };
            read(&mut got);
            read(&mut got);
            go_rx.recv().unwrap();
            for prompt in prompts {
                writeln!(w, "{prompt}").unwrap();
                read(&mut got);
            }
            let ok = got[2..] == *want;
            writeln!(w, "{}", if ok { "SUCCESS" } else { "FAILURE" }).unwrap();
            got
        });
        (helper, go_tx)
    }

    /// With a code asked before the password, shown or hidden, the password typed into the
    /// box's own field never goes to the code prompt: the code prompt is asked, then the
    /// password, each with what was typed under it. With or without a finger the password is
    /// typed before PAM asks anything.
    #[test]
    fn a_password_typed_before_another_first_prompt_never_answers_it() {
        for (echo, finger) in [(true, false), (true, true), (false, false), (false, true)] {
            let dir = scratch(&format!("code-{echo}-{finger}"));
            let prompts: &[&str] = if echo {
                &[
                    "PAM_PROMPT_ECHO_ON Verification code: ",
                    "PAM_PROMPT_ECHO_OFF Password: ",
                ]
            } else {
                &[
                    "PAM_PROMPT_ECHO_OFF Verification code: ",
                    "PAM_PROMPT_ECHO_OFF Password: ",
                ]
            };
            let (helper, go) = prompting_helper(
                dir.join("agent-helper.socket"),
                prompts,
                &["424242", "hunter2"],
            );
            let (tx, rx) = mpsc::channel();
            let session = authenticate_at(
                dir.join("agent-helper.socket"),
                dir.join("no-helper"),
                || Some("alice".into()),
                if finger { |_| true } else { |_| false },
                failures(),
                "alice".into(),
                "c-10".into(),
                tx,
                Box::new(|| {}),
            )
            .expect("the thread starts");
            assert!(session.answer(own_field(), Zeroizing::new("hunter2".into())));
            go.send(()).unwrap();
            let next = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let case = format!("echo {echo}, finger {finger}");
            assert_eq!(
                next(),
                Report::Prompt {
                    text: "Verification code:".into(),
                    echo,
                },
                "{case}"
            );
            assert!(session.answer(
                tag(1, "Verification code:", echo),
                Zeroizing::new("424242".into())
            ));
            assert_eq!(
                next(),
                Report::Prompt {
                    text: "Password:".into(),
                    echo: false,
                },
                "{case}"
            );
            assert!(session.answer(tag(2, "Password:", false), Zeroizing::new("hunter2".into())));
            assert_eq!(next(), Report::Done(Verdict::Success), "{case}");
            assert_eq!(
                helper.join().unwrap(),
                ["alice", "c-10", "424242", "hunter2"],
                "the code prompt gets the code and the password prompt the password ({case})"
            );
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// A code typed under a remembered code label before PAM asks anything goes to the code
    /// prompt, hidden or shown.
    #[test]
    fn text_typed_under_the_first_prompt_pam_asks_answers_it() {
        for (echo, line) in [
            (false, &["PAM_PROMPT_ECHO_OFF Verification code: "]),
            (true, &["PAM_PROMPT_ECHO_ON Verification code: "]),
        ] {
            remembered_code_answers_it(echo, line);
        }
    }

    fn remembered_code_answers_it(echo: bool, line: &'static [&'static str]) {
        let dir = scratch(&format!("remembered-{echo}"));
        let (helper, go) = prompting_helper(dir.join("agent-helper.socket"), line, &["424242"]);
        let (tx, rx) = mpsc::channel();
        let session = authenticate_at(
            dir.join("agent-helper.socket"),
            dir.join("no-helper"),
            || Some("alice".into()),
            |_| false,
            failures(),
            "alice".into(),
            "c-11".into(),
            tx,
            Box::new(|| {}),
        )
        .expect("the thread starts");
        assert!(session.answer(
            tag(1, "Verification code:", echo),
            Zeroizing::new("424242".into())
        ));
        go.send(()).unwrap();
        let next = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(next(), Report::Prompt { .. }));
        assert_eq!(next(), Report::Done(Verdict::Success));
        assert_eq!(helper.join().unwrap(), ["alice", "c-11", "424242"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// At a later prompt an answer is dropped when its place is right but its text is not, or
    /// its text is right but its place is an earlier prompt's.
    #[test]
    fn a_stale_tag_at_a_later_prompt_is_dropped() {
        let dir = scratch("stale");
        let (helper, go) = prompting_helper(
            dir.join("agent-helper.socket"),
            &[
                "PAM_PROMPT_ECHO_OFF Password: ",
                "PAM_PROMPT_ECHO_OFF Password: ",
            ],
            &["first", "second"],
        );
        let (tx, rx) = mpsc::channel();
        let session = authenticate_at(
            dir.join("agent-helper.socket"),
            dir.join("no-helper"),
            || Some("alice".into()),
            |_| false,
            failures(),
            "alice".into(),
            "c-12".into(),
            tx,
            Box::new(|| {}),
        )
        .expect("the thread starts");
        let pw = |s: &str| Zeroizing::new(s.to_string());
        assert!(session.answer(own_field(), pw("first")));
        go.send(()).unwrap();
        let next = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(next(), Report::Prompt { .. }));
        assert!(matches!(next(), Report::Prompt { .. }));
        assert!(session.answer(own_field(), pw("stale place")));
        assert!(session.answer(tag(2, "Verification code:", false), pw("stale text")));
        assert!(session.answer(tag(2, "Password:", true), pw("stale echo")));
        assert!(session.answer(tag(2, "Password:", false), pw("second")));
        assert_eq!(next(), Report::Done(Verdict::Success));
        assert_eq!(helper.join().unwrap(), ["alice", "c-12", "first", "second"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A scratch directory of our own, since a helper stand-in must be
    /// executable. It sits in /tmp, not $TMPDIR, because a socket path
    /// must fit sun_path's 108 bytes, which a deep TMPDIR does not.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = Path::new("/tmp").join(format!("reprise-polkit-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_a_stack_whose_auth_lines_name_the_reader_starts_early() {
        const UNIX: &str = "auth required pam_unix.so\n";
        const READER: &str = "auth sufficient pam_fprintd.so\n";
        // The stock Arch service.
        const STOCK: &str = "#%PAM-1.0\n\nauth       include      system-auth\n\
            account    include      system-auth\n";
        /// A name, the files as path and text, and whether the stack reads a finger.
        type Case = (&'static str, &'static [(&'static str, &'static str)], bool);
        let cases: &[Case] = &[
            (
                "stock",
                &[("lib/polkit-1", STOCK), ("etc/system-auth", UNIX)],
                false,
            ),
            ("direct", &[("etc/polkit-1", READER)], true),
            (
                "included",
                &[("lib/polkit-1", STOCK), ("etc/system-auth", READER)],
                true,
            ),
            (
                "included from the second folder",
                &[("etc/polkit-1", STOCK), ("lib/system-auth", READER)],
                true,
            ),
            (
                "substack",
                &[
                    ("etc/polkit-1", "auth substack finger\n"),
                    ("etc/finger", READER),
                ],
                true,
            ),
            (
                "@include",
                &[
                    ("etc/polkit-1", "@include common-auth\n"),
                    ("etc/common-auth", READER),
                ],
                true,
            ),
            (
                "commented out",
                &[("etc/polkit-1", "#auth sufficient pam_fprintd.so\n")],
                false,
            ),
            (
                "behind a comment",
                &[(
                    "etc/polkit-1",
                    "auth required pam_unix.so # not pam_fprintd.so\n",
                )],
                false,
            ),
            (
                "bracket control, full path",
                &[(
                    "etc/polkit-1",
                    "-auth [success=1 default=bad] /usr/lib/security/pam_fprintd.so\n",
                )],
                true,
            ),
            (
                "a line over two",
                &[("etc/polkit-1", "auth sufficient \\\n  pam_fprintd.so\n")],
                true,
            ),
            (
                "another type",
                &[("etc/polkit-1", "account required pam_fprintd.so\n")],
                false,
            ),
            (
                "another type's include",
                &[
                    ("etc/polkit-1", "account include finger\n"),
                    ("etc/finger", READER),
                ],
                false,
            ),
            (
                "the first folder's service wins",
                &[("etc/polkit-1", UNIX), ("lib/polkit-1", READER)],
                false,
            ),
            ("no service", &[], false),
            ("missing include", &[("etc/polkit-1", STOCK)], false),
            (
                "reader, then a password",
                &[(
                    "etc/polkit-1",
                    "auth sufficient pam_fprintd.so\nauth required pam_unix.so\n",
                )],
                true,
            ),
            (
                "password, then the reader",
                &[(
                    "etc/polkit-1",
                    "auth sufficient pam_unix.so\nauth required pam_fprintd.so\n",
                )],
                false,
            ),
            (
                "an included password, then the reader",
                &[
                    (
                        "etc/polkit-1",
                        "auth include system-auth\nauth sufficient pam_fprintd.so\n",
                    ),
                    ("etc/system-auth", UNIX),
                ],
                false,
            ),
            (
                "a substack's password, then the reader",
                &[
                    (
                        "etc/polkit-1",
                        "auth substack system-auth\nauth sufficient pam_fprintd.so\n",
                    ),
                    ("etc/system-auth", UNIX),
                ],
                false,
            ),
            (
                "an include that asks nothing, then the reader",
                &[
                    (
                        "etc/polkit-1",
                        "auth include env\nauth sufficient pam_fprintd.so\n",
                    ),
                    (
                        "etc/env",
                        "auth required pam_env.so\naccount required pam_unix.so\n",
                    ),
                ],
                true,
            ),
            (
                "modules that never ask, then the reader",
                &[(
                    "etc/polkit-1",
                    "auth required pam_faillock.so preauth\nauth required pam_env.so\n\
                     auth optional pam_faildelay.so delay=2000000\n\
                     auth [success=ok default=bad] /usr/lib/security/pam_succeed_if.so uid >= 1000\n\
                     auth sufficient pam_fprintd.so\nauth required pam_unix.so\n",
                )],
                true,
            ),
            (
                "pam_faillock's count, then the reader",
                &[(
                    "etc/polkit-1",
                    "auth required pam_faillock.so authfail\nauth sufficient pam_fprintd.so\n",
                )],
                false,
            ),
            (
                "an unknown module, then the reader",
                &[(
                    "etc/polkit-1",
                    "-auth optional pam_systemd_home.so\nauth sufficient pam_fprintd.so\n",
                )],
                false,
            ),
            (
                "a jump that may pass the reader",
                &[(
                    "etc/polkit-1",
                    "auth [success=1 default=ignore] pam_succeed_if.so uid >= 1000\n\
                     auth sufficient pam_fprintd.so\nauth required pam_unix.so\n",
                )],
                false,
            ),
            (
                "a module that asks beside the reader",
                &[("etc/polkit-1", "auth sufficient pam_fprintd_grosshack.so\n")],
                false,
            ),
            (
                "the reader named by another module's argument",
                &[(
                    "etc/polkit-1",
                    "auth required pam_exec.so /opt/pam_fprintd.so\n",
                )],
                false,
            ),
            (
                "a missing include, then the reader",
                &[(
                    "etc/polkit-1",
                    "auth include gone\nauth sufficient pam_fprintd.so\n",
                )],
                false,
            ),
            (
                "a line without a module, then the reader",
                &[(
                    "etc/polkit-1",
                    "auth required\nauth sufficient pam_fprintd.so\n",
                )],
                false,
            ),
            (
                "a comment ends its line despite a backslash",
                &[(
                    "etc/polkit-1",
                    "auth required pam_env.so \\ # env\nauth required pam_unix.so\n\
                     auth sufficient pam_fprintd.so\n",
                )],
                false,
            ),
            (
                "an include loop, then the reader",
                &[
                    (
                        "etc/polkit-1",
                        "auth include a\nauth sufficient pam_fprintd.so\n",
                    ),
                    ("etc/a", "auth include polkit-1\n"),
                ],
                false,
            ),
            (
                "include loop",
                &[
                    ("etc/polkit-1", "auth include a\nauth include a\n"),
                    ("etc/a", "auth include polkit-1\nauth include a\n"),
                ],
                false,
            ),
        ];
        let mut wrong = Vec::new();
        for (name, files, reads) in cases {
            let dir = scratch("pam");
            for folder in ["etc", "lib"] {
                std::fs::create_dir_all(dir.join(folder)).unwrap();
            }
            for (path, text) in *files {
                std::fs::write(dir.join(path), text).unwrap();
            }
            let dirs = [dir.join("etc"), dir.join("lib")];
            let got = stack_reads_finger(&[&dirs[0], &dirs[1]]);
            if got != *reads {
                wrong.push(*name);
            }
            std::fs::remove_dir_all(&dir).unwrap();
        }
        assert_eq!(wrong, [""; 0]);
    }

    #[test]
    fn an_include_past_the_eighth_is_not_followed() {
        let dir = scratch("pam-depth");
        std::fs::write(dir.join("polkit-1"), "auth include 1\n").unwrap();
        for n in 1..9 {
            std::fs::write(dir.join(n.to_string()), format!("auth include {}\n", n + 1)).unwrap();
        }
        std::fs::write(dir.join("9"), "auth sufficient pam_fprintd.so\n").unwrap();
        assert!(!stack_reads_finger(&[&dir]));
        std::fs::write(dir.join("8"), "auth sufficient pam_fprintd.so\n").unwrap();
        assert!(stack_reads_finger(&[&dir]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// [`connect_at`] spawning the script `helper`, since `dir` has no
    /// socket. A spawn can fail with ETXTBSY while another test thread
    /// forks between writing its own script and running it: the child
    /// holds that write fd until it execs. That passes, so retry.
    fn spawn_helper(
        dir: &Path,
        helper: &Path,
        user: &str,
        cookie: &str,
    ) -> std::io::Result<Transport> {
        let socket = dir.join("no-such.socket");
        let mut tries = 0;
        loop {
            match connect_at(&socket, helper, user, cookie) {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 100 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(10));
                }
                other => return other,
            }
        }
    }

    /// Over the socket the helper reads the user and then the cookie,
    /// one line each.
    #[test]
    fn the_socket_gets_the_user_then_the_cookie() {
        let dir = scratch("sock");
        let sock = dir.join("agent-helper.socket");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (conn, _) = listener.accept().unwrap();
            let mut r = BufReader::new(conn);
            let mut a = String::new();
            let mut b = String::new();
            r.read_line(&mut a).unwrap();
            r.read_line(&mut b).unwrap();
            (a, b)
        });
        let t = connect_at(&sock, Path::new("/nonexistent/helper"), "alice", "c-1").unwrap();
        let Transport::Socket(s) = t else {
            panic!("expected the socket");
        };
        assert_eq!(
            s.read_timeout().unwrap(),
            Some(HELPER_TIMEOUT),
            "a silent helper times the read out"
        );
        assert_eq!(
            server.join().unwrap(),
            ("alice\n".to_string(), "c-1\n".to_string())
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Without the socket the setuid helper is spawned with the user
    /// as its argument and gets only the cookie on stdin.
    #[test]
    fn the_spawned_helper_gets_the_user_as_its_argument() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("spawn");
        let helper = dir.join("helper");
        std::fs::write(&helper, "#!/bin/sh\nread c\necho \"$1 $c\"\n").unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let t = spawn_helper(&dir, &helper, "bob", "c-2").unwrap();
        let Transport::Child(mut child) = t else {
            panic!("expected the spawned helper");
        };
        let mut out = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut out)
            .unwrap();
        let _ = child.wait();
        assert_eq!(out, "bob c-2\n");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A socket that is there but refuses the connection (its unit
    /// stopped) is an error, not a reason to spawn the helper binary.
    #[test]
    fn a_refused_socket_does_not_spawn_the_helper() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("refused");
        let sock = dir.join("agent-helper.socket");
        // A socket inode bound to nothing. A dropped listener would not do: a
        // helper another test thread spawns holds its fd, still listening, until
        // the child execs.
        let path = std::ffi::CString::new(sock.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `path` is NUL-terminated and outlives the call.
        let rc = unsafe { libc::mknod(path.as_ptr(), libc::S_IFSOCK | 0o600, 0) };
        assert_eq!(rc, 0, "mknod: {}", std::io::Error::last_os_error());
        let helper = dir.join("helper");
        std::fs::write(&helper, "#!/bin/sh\ncat\n").unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let err = match connect_at(&sock, &helper, "bob", "c-4") {
            Err(e) => e,
            Ok(_) => panic!("expected an error, not a transport"),
        };
        assert_eq!(err.kind(), std::io::ErrorKind::ConnectionRefused);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A spawned helper that never answers is killed at the deadline,
    /// and the attempt ends without spending a retry.
    #[test]
    fn a_wedged_spawned_helper_is_killed_at_the_deadline() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("wedged");
        let helper = dir.join("helper");
        std::fs::write(&helper, "#!/bin/sh\nexec sleep 60\n").unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let Transport::Child(child) = spawn_helper(&dir, &helper, "bob", "c-3").unwrap() else {
            panic!("expected the spawned helper");
        };
        let start = std::time::Instant::now();
        let mut reports = Vec::new();
        let mut asked = 0;
        converse_child(
            child,
            "bob",
            &mut answers("x", &mut asked),
            std::time::Duration::from_millis(200),
            &Stop::default(),
            &mut |r| reports.push(r),
        );
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "the attempt ends at the 200 ms deadline"
        );
        assert_eq!(reports, [Report::Done(Verdict::Unreachable)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A spawned helper's deadline its own replies cannot miss.
    const HELPER_WAIT: Duration = Duration::from_secs(2);
    /// A wait on the user or the reader longer than [`HELPER_WAIT`].
    const PAST_HELPER_WAIT: Duration = Duration::from_millis(2400);

    /// The deadline is for the helper, not the user: a slow typist past
    /// it still gets the password through.
    #[test]
    fn time_spent_typing_does_not_kill_the_spawned_helper() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("typing");
        let helper = dir.join("helper");
        std::fs::write(
            &helper,
            "#!/bin/sh\nread c\necho 'PAM_PROMPT_ECHO_OFF Password: '\nread p\n\
             [ \"$p\" = hunter2 ] && echo SUCCESS || echo FAILURE\n",
        )
        .unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let Transport::Child(child) = spawn_helper(&dir, &helper, "bob", "c-6").unwrap() else {
            panic!("expected the spawned helper");
        };
        let mut reports = Vec::new();
        let mut slow = || {
            std::thread::sleep(PAST_HELPER_WAIT);
            Some(Zeroizing::new("hunter2".to_string()))
        };
        converse_child(
            child,
            "bob",
            &mut slow,
            HELPER_WAIT,
            &Stop::default(),
            &mut |r| reports.push(r),
        );
        assert_eq!(
            reports,
            [
                Report::Prompt {
                    text: "Password:".into(),
                    echo: false,
                },
                Report::Done(Verdict::Success)
            ]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A spawned helper waiting on the fingerprint reader past the deadline is not killed.
    #[test]
    fn waiting_on_the_reader_does_not_kill_the_spawned_helper() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("finger");
        let helper = dir.join("helper");
        let script = format!(
            "#!/bin/sh\nread c\necho 'PAM_TEXT_INFO Place your finger on the reader'\n\
             sleep {}\necho SUCCESS\n",
            PAST_HELPER_WAIT.as_secs_f64()
        );
        std::fs::write(&helper, script).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let Transport::Child(child) = spawn_helper(&dir, &helper, "bob", "c-9").unwrap() else {
            panic!("expected the spawned helper");
        };
        let mut reports = Vec::new();
        converse_child(
            child,
            "bob",
            &mut || None,
            HELPER_WAIT,
            &Stop::default(),
            &mut |r| reports.push(r),
        );
        assert_eq!(
            reports,
            [
                Report::Info("Place your finger on the reader".into()),
                Report::Done(Verdict::Success)
            ]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A stop kills a spawned helper that is keeping us waiting.
    #[test]
    fn a_stop_kills_the_spawned_helper() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("killed");
        let helper = dir.join("helper");
        std::fs::write(&helper, "#!/bin/sh\nexec sleep 60\n").unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let Transport::Child(child) = spawn_helper(&dir, &helper, "bob", "c-7").unwrap() else {
            panic!("expected the spawned helper");
        };
        let stop = Arc::new(Stop::default());
        let firer = stop.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            firer.fire();
        });
        let start = std::time::Instant::now();
        let mut reports = Vec::new();
        converse_child(
            child,
            "bob",
            &mut || None,
            HELPER_TIMEOUT,
            &stop,
            &mut |r| reports.push(r),
        );
        t.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(reports, [Report::Done(Verdict::Unreachable)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Over the spawned helper's pipes too: gone at the first prompt spends nothing, gone at the
    /// second after the password went out spends an attempt.
    #[test]
    fn a_spawned_helper_gone_at_a_prompt_spends_an_attempt_once_an_answer_went_out() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("gone");
        let helper = dir.join("helper");
        let first = "read c\nexec 0<&-\necho 'PAM_PROMPT_ECHO_OFF Password: '\n";
        let second = "read c\necho 'PAM_PROMPT_ECHO_OFF Password: '\nread p\nexec 0<&-\n\
                      echo 'PAM_PROMPT_ECHO_OFF Verification code: '\n";
        for (script, verdict) in [(first, Verdict::Unreachable), (second, Verdict::Failed)] {
            let _ = std::fs::remove_file(&helper);
            std::fs::write(&helper, format!("#!/bin/sh\n{script}")).unwrap();
            std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
            let Transport::Child(child) = spawn_helper(&dir, &helper, "bob", "c-10").unwrap()
            else {
                panic!("expected the spawned helper");
            };
            let mut reports = Vec::new();
            let mut asked = 0;
            converse_child(
                child,
                "bob",
                &mut answers("pw", &mut asked),
                HELPER_TIMEOUT,
                &Stop::default(),
                &mut |r| reports.push(r),
            );
            assert_eq!(reports.last(), Some(&Report::Done(verdict)), "{script}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A spawned script that asks for the password in a prompt naming its pid, and writes
    /// `counted` when it reads the end of its pipe there, as PAM counts a failure.
    fn counting_helper(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let (helper, counted) = (dir.join("helper"), dir.join("counted"));
        let script = format!(
            "#!/bin/sh\nread c\necho \"PAM_PROMPT_ECHO_OFF $$\"\n\
             read p || echo >{}\necho SUCCESS\n",
            counted.display()
        );
        std::fs::write(&helper, script).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        // One run past ETXTBSY means the script has no writer left.
        let Transport::Child(mut child) = spawn_helper(dir, &helper, "bob", "c").unwrap() else {
            panic!("expected the spawned helper");
        };
        child.kill().unwrap();
        child.wait().unwrap();
        (helper, counted)
    }

    /// Whether `pid` sleeps, with no signal to wake it.
    fn sleeps(pid: &str) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .is_ok_and(|s| s.rsplit(')').next().unwrap().trim_start().starts_with('S'))
    }

    #[test]
    fn a_cancel_at_the_prompt_kills_the_spawned_helper_before_its_pipe_closes() {
        let dir = scratch("cancelled");
        let (helper, counted) = counting_helper(&dir);
        let (tx, rx) = mpsc::channel();
        let session = authenticate_at(
            dir.join("no-such.socket"),
            helper,
            || Some("alice".into()),
            |_| true,
            failures(),
            "alice".into(),
            "c-13".into(),
            tx,
            Box::new(|| {}),
        )
        .expect("the thread starts");
        let Ok(Report::Prompt { text: pid, .. }) = rx.recv_timeout(Duration::from_secs(5)) else {
            panic!("expected the prompt");
        };
        let start = Instant::now();
        while !sleeps(&pid) {
            assert!(start.elapsed() < Duration::from_secs(5), "never waits");
            std::thread::sleep(Duration::from_millis(1));
        }
        session.stop.fire();
        assert!(!sleeps(&pid), "the signal is out while the pipe is open");
        drop(session);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(Report::Done(Verdict::Unreachable))
        );
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Err(RecvTimeoutError::Disconnected),
            "no report after the end"
        );
        assert!(!Path::new("/proc").join(&pid).exists(), "reaped");
        assert!(!counted.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A helper that no longer reads or writes does not outlive its conversation.
    #[test]
    fn a_spawned_helper_that_stays_after_the_verdict_is_killed() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("stays");
        let helper = dir.join("helper");
        std::fs::write(&helper, "#!/bin/sh\necho FAILURE\nexec sleep 60\n").unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let Transport::Child(child) = spawn_helper(&dir, &helper, "bob", "c-14").unwrap() else {
            panic!("expected the spawned helper");
        };
        let start = Instant::now();
        let mut reports = Vec::new();
        converse_child(
            child,
            "bob",
            &mut || None,
            HELPER_TIMEOUT,
            &Stop::default(),
            &mut |r| reports.push(r),
        );
        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(reports, [Report::Done(Verdict::Failed)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_success_after_the_hang_up_is_not_passed_on() {
        let dir = scratch("late-success");
        let sock = dir.join("agent-helper.socket");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let (tx, rx) = mpsc::channel();
        let session = authenticate_at(
            sock,
            dir.join("no-helper"),
            || Some("alice".into()),
            |_| true,
            failures(),
            "alice".into(),
            "c-15".into(),
            tx,
            Box::new(|| {}),
        )
        .expect("the thread starts");
        let mut helper = accept(&listener);
        helper
            .write_all(b"PAM_TEXT_INFO Place your finger on the reader\n")
            .unwrap();
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(Report::Info(_))
        ));
        drop(session);
        assert!(helper.write_all(b"SUCCESS\n").is_err(), "hung up");
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(Report::Done(Verdict::Unreachable))
        );
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Err(RecvTimeoutError::Disconnected)
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_hang_up_over_the_socket_holds_the_next_conversation_until_the_password() {
        let dir = scratch("held");
        let sock = dir.join("agent-helper.socket");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let failures = failures();
        let start = || {
            let (tx, rx) = mpsc::channel();
            let session = authenticate_at(
                sock.clone(),
                dir.join("no-helper"),
                || Some("alice".into()),
                |_| true,
                failures,
                "alice".into(),
                "c-16".into(),
                tx,
                Box::new(|| {}),
            );
            (session.expect("the thread starts"), rx)
        };
        let (cancelled, cancelled_rx) = start();
        let _helper = accept(&listener);
        let (untouched, rx) = start();
        drop(untouched);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Err(RecvTimeoutError::Disconnected),
            "nothing starts beside one under way"
        );
        drop(cancelled);
        assert_eq!(
            cancelled_rx.recv_timeout(Duration::from_secs(5)),
            Ok(Report::Done(Verdict::Unreachable))
        );
        let (untouched, rx) = start();
        drop(untouched);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Err(RecvTimeoutError::Disconnected),
            "nor after its hang-up"
        );
        let (session, rx) = start();
        assert!(session.answer(own_field(), Zeroizing::new("hunter2".into())));
        let mut helper = accept(&listener);
        helper
            .write_all(b"PAM_PROMPT_ECHO_OFF Password: \nSUCCESS\n")
            .unwrap();
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(Report::Prompt { .. })
        ));
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(Report::Done(Verdict::Success))
        );
        let (_session, _rx) = start();
        accept(&listener);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unanswered_end_holds_until_a_password_succeeds_or_its_time_is_over() {
        let t = Instant::now();
        for verdict in [Verdict::Unreachable, Verdict::Failed] {
            let f = Failures::new();
            assert!(!f.may_add_up(t));
            f.begin();
            assert!(f.may_add_up(t), "under way");
            f.end(verdict, false, t);
            assert!(f.may_add_up(t + FAILURES_ADD_UP - Duration::from_secs(1)));
            assert!(!f.may_add_up(t + FAILURES_ADD_UP));
            for (verdict, answered, holds) in [
                (Verdict::Failed, true, true),
                (Verdict::Success, false, true),
                (Verdict::Success, true, false),
            ] {
                f.begin();
                f.end(verdict, answered, t);
                assert_eq!(f.may_add_up(t), holds, "{verdict:?}, answered: {answered}");
            }
        }
    }

    #[test]
    fn a_finger_after_a_cancel_does_not_let_the_next_box_start_early() {
        let dir = scratch("cancel-finger");
        let sock = dir.join("agent-helper.socket");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let failures = failures();
        let start = || {
            let (tx, rx) = mpsc::channel();
            let session = authenticate_at(
                sock.clone(),
                dir.join("no-helper"),
                || Some("alice".into()),
                |_| true,
                failures,
                "alice".into(),
                "c-18".into(),
                tx,
                Box::new(|| {}),
            );
            (session.expect("the thread starts"), rx)
        };
        let (cancelled, rx) = start();
        let _helper = accept(&listener);
        drop(cancelled);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(Report::Done(Verdict::Unreachable))
        );

        let (session, rx) = start();
        assert!(session.answer(own_field(), Zeroizing::new("typed".into())));
        accept(&listener).write_all(b"SUCCESS\n").unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(Report::Done(Verdict::Success)),
            "the finger, before any prompt"
        );

        let (untouched, rx) = start();
        drop(untouched);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Err(RecvTimeoutError::Disconnected),
            "no conversation, so no report"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_wrong_password_over_the_socket_leaves_the_reader_on_for_the_retry() {
        let dir = scratch("retry");
        let sock = dir.join("agent-helper.socket");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let failures = failures();
        let start = || {
            let (tx, rx) = mpsc::channel();
            let session = authenticate_at(
                sock.clone(),
                dir.join("no-helper"),
                || Some("alice".into()),
                |_| true,
                failures,
                "alice".into(),
                "c-17".into(),
                tx,
                Box::new(|| {}),
            );
            (session.expect("the thread starts"), rx)
        };
        let (session, rx) = start();
        assert!(session.answer(own_field(), Zeroizing::new("wrong".into())));
        let mut helper = accept(&listener);
        helper
            .write_all(b"PAM_PROMPT_ECHO_OFF Password: \nFAILURE\n")
            .unwrap();
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(Report::Prompt { .. })
        ));
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(Report::Done(Verdict::Failed))
        );
        let (_retry, _rx) = start();
        accept(&listener);
        let _ = std::fs::remove_dir_all(dir);
    }
}
