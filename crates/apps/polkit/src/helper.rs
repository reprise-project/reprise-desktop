//! polkit's agent helper (`polkit-agent-helper-1`) and its line protocol. systemd starts it for
//! each connection to its socket; it runs PAM and tells polkitd the result.
//!
//! A conversation starts before the password only when a finger may end it (`takes_finger`), and
//! then once the box has the keyboard ([`Session::listen`]). A helper that finds its input closed
//! at the password prompt fails PAM, and pam_faillock counts that against the account. It does not
//! notice a hang-up while it waits on the reader, and nothing stops it from reaching that prompt:
//! [`Failures`] keeps the next boxes from adding to the count.
//!
//! Typed text answers a prompt only when the box showed that prompt while it was typed ([`Tag`]).
//! When PAM asks something else, the text is wiped and the box asks PAM's prompt.

use repriseapp::Poster;
use reprisebus::mutex::lock;
use repriselogin::is_login_prompt;
use std::cell::{Cell, RefCell};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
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
/// How long a helper may stay silent while we wait on it, so a wedged one cannot hold the thread.
/// Time waiting for the user's typing or finger does not count.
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
    /// The helper could not be reached at all, or went with no verdict before any answer of the
    /// conversation went out, so no attempt was judged: this consumes no retry.
    Unreachable,
}

/// What one attempt tells the dialog, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    /// The reader starts with [`Session::listen`].
    FingerWaits,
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

/// Run one PAM conversation over an open transport whose header lines (user, cookie) have been
/// written. Each prompt reports [`Report::Prompt`] and takes a fresh answer from `password`, which
/// blocks until the dialog has one; the user name answers a login prompt that comes first.
/// `password` returning None, or a line outside the protocol, ends the conversation. Each answer is
/// wiped once written. `deadline` hears whether the next read waits on the helper (true) or on the
/// user's finger (false): an info line before any hidden prompt is the fingerprint reader's.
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
                report(Report::Prompt { text: t.trim_end().to_string(), echo });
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
    let verdict = verdict.unwrap_or(if answered { Verdict::Failed } else { Verdict::Unreachable });
    report(Report::Done(verdict));
}

/// The longest answer the helper reads as one line: `fgets` into PAM_MAX_RESP_SIZE (512)
/// bytes holds 510 and the newline. The rest of a longer line would answer the next prompt.
const MAX_ANSWER: usize = 510;
/// How much of a hung-up helper's output is read for a verdict it printed before going.
const DRAIN: u64 = 4096;

/// A failed write of one line: whether any of its bytes went out, and whether the helper hung up.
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
        Unsent { partly: sent > 0, hung_up: matches!(e.kind(), BrokenPipe | ConnectionReset) }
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

/// Ends a conversation from outside its thread, even one blocked on the fingerprint reader. A
/// stop that came before the thread hooked its socket runs the hook at once.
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
        Prompt { text: "Password:".into(), echo: false }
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

/// A conversation running on its own thread. Dropping it ends the conversation: a password still
/// waiting in it is wiped, and the helper is hung up on.
pub struct Session {
    password: Sender<Answer>,
    listen: Sender<()>,
    stop: Arc<Stop>,
}

impl Session {
    /// The box has the keyboard.
    pub fn listen(&self) {
        let _ = self.listen.send(());
    }

    /// Hand over `text`, typed while the box showed `tag`. False when the conversation is
    /// already over.
    pub fn answer(&self, tag: Tag, text: Zeroizing<String>) -> bool {
        self.password.send(Answer { tag, text }).is_ok()
    }
}

#[cfg(test)]
impl Session {
    /// A session with no helper behind it, and the end its passwords arrive at.
    pub fn detached() -> (Session, Receiver<Answer>) {
        let (password, rx) = mpsc::channel();
        (Session { password, listen: mpsc::channel().0, stop: Arc::default() }, rx)
    }

    /// A session with no helper behind it, and the end that hears [`Session::listen`].
    pub fn listening() -> (Session, Receiver<()>) {
        let (listen, rx) = mpsc::channel();
        (Session { password: mpsc::channel().0, listen, stop: Arc::default() }, rx)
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

/// Reach the helper and write the header lines, the user first.
fn connect_at(socket: &Path, user: &str, cookie: &str) -> std::io::Result<UnixStream> {
    let mut s = UnixStream::connect(socket)
        .inspect_err(|e| log::warn!("cannot use {} ({e})", socket.display()))?;
    s.set_read_timeout(Some(HELPER_TIMEOUT))?;
    write!(s, "{user}\n{cookie}\n")?;
    Ok(s)
}

/// Start a conversation for `user` on its own thread: connect, converse,
/// post every `Report`. None when the thread could not start.
pub fn authenticate(user: String, cookie: String, poster: Poster<Report>) -> Option<Session> {
    authenticate_at(
        PathBuf::from(SOCKET),
        crate::agent::current_user,
        takes_finger,
        &FAILURES,
        user,
        cookie,
        poster,
    )
}

/// Whether a conversation for `user` can end with a finger before it asks for a password. The
/// stack comes first, so fprintd starts only for one that reads it.
fn takes_finger(user: &str) -> bool {
    stack_reads_finger(&PAM_DIRS.map(Path::new), "polkit-1", 4)
        && reprisebus::fprint::has_finger(user)
}

/// Longer than the 15 minutes in which `pam_faillock` adds failures up (its `fail_interval`),
/// with room for the reader step that runs on after a hang-up.
const FAILURES_ADD_UP: Duration = Duration::from_secs(20 * 60);
static FAILURES: Failures = Failures::new();

/// Whether a conversation over the socket ended unanswered, which `pam_faillock` may count as a
/// wrong password though nobody typed one. For [`FAILURES_ADD_UP`] after it no conversation starts
/// before the password is in, so the next box cancelled untouched costs nothing. A password that
/// succeeds ends that; a finger's success does not, as it ends the stack before `pam_faillock`
/// clears its count. A wrong password does not start it: the reader stays on for the retry.
struct Failures(Mutex<Counted>);

struct Counted {
    /// Conversations under way, each a failure until it succeeds.
    open: u32,
    last: Option<Instant>,
}

impl Failures {
    const fn new() -> Failures {
        Failures(Mutex::new(Counted { open: 0, last: None }))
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
const PAM_FILE_MAX: u64 = 64 * 1024;

/// Whether the first `auth` line of the stack `name` in `dirs` is the fingerprint reader's, an
/// include followed up to `includes` deep. False when that cannot be told.
fn stack_reads_finger(dirs: &[&Path], name: &str, includes: u32) -> bool {
    let Some(text) = pam_file(dirs, name) else {
        return false;
    };
    for line in text.split('\n') {
        let line = line.split('#').next().unwrap_or_default().trim_matches(PAM_BLANK);
        // libpam goes on with it in the next line.
        if line.ends_with('\\') {
            return false;
        }
        let (kind, rest) = line.split_once(PAM_BLANK).unwrap_or((line, ""));
        let rest = rest.trim_start_matches(PAM_BLANK);
        let (control, module) = match kind.trim_start_matches('-') {
            "" | "account" | "password" | "session" => continue,
            "@include" => ("include", rest),
            "auth" => match rest.strip_prefix('[') {
                Some(rest) => rest.split_once(']').unwrap_or_default(),
                None => rest.split_once(PAM_BLANK).unwrap_or_default(),
            },
            _ => return false,
        };
        let module = module.trim_start_matches(PAM_BLANK).split(PAM_BLANK).next();
        let module = module.unwrap_or_default();
        return match control {
            "include" | "substack" => {
                includes > 0 && stack_reads_finger(dirs, module, includes - 1)
            }
            _ => module.rsplit('/').next() == Some("pam_fprintd.so"),
        };
    }
    false
}

const PAM_BLANK: [char; 2] = [' ', '\t'];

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

/// [`authenticate`] with the socket, the session user, the finger check and the failures given, so
/// a test can stand in for each.
#[allow(clippy::too_many_arguments)]
fn authenticate_at(
    socket: PathBuf,
    session_user: fn() -> Option<String>,
    finger: fn(&str) -> bool,
    failures: &'static Failures,
    user: String,
    cookie: String,
    poster: Poster<Report>,
) -> Option<Session> {
    let (password_tx, password_rx) = mpsc::channel::<Answer>();
    let (listen, listen_rx) = mpsc::channel();
    let stop = Arc::new(Stop::default());
    let thread_stop = stop.clone();
    let spawned =
        std::thread::Builder::new().name("reprise-polkit-helper".into()).spawn(move || {
            let mut report = |r: Report| poster.post(r);
            // fprintd asks polkit before it answers about another user's
            // fingers, and that question would come back to this agent.
            let own = session_user().as_deref() == Some(user.as_str());
            let early = own && !failures.may_add_up(Instant::now()) && finger(&user);
            run(
                &socket,
                early,
                own.then_some(failures),
                &user,
                &cookie,
                listen_rx,
                password_rx,
                &thread_stop,
                &mut report,
            );
        });
    match spawned {
        Ok(_) => Some(Session { password: password_tx, listen, stop }),
        Err(e) => {
            log::error!("cannot start the helper thread: {e}");
            None
        }
    }
}

/// `early` reaches the helper before the password, for the fingerprint reader, once `listen_rx`
/// hears that the box has the keyboard. Else no password leaves no attempt behind.
#[allow(clippy::too_many_arguments)]
fn run(
    socket: &Path,
    early: bool,
    failures: Option<&Failures>,
    user: &str,
    cookie: &str,
    listen_rx: Receiver<()>,
    password_rx: Receiver<Answer>,
    stop: &Stop,
    report: &mut dyn FnMut(Report),
) {
    let mut first = None;
    if early {
        report(Report::FingerWaits);
        if listen_rx.recv().is_err() {
            return;
        }
    } else {
        match password_rx.recv() {
            Ok(p) => first = Some(p),
            Err(_) => return,
        }
    }
    if stop.stopped() {
        return;
    }
    let asked = RefCell::new(Tag { n: 0, prompt: Prompt::password() });
    let report = &mut |r: Report| {
        if let Report::Prompt { text, echo } = &r {
            let mut asked = asked.borrow_mut();
            asked.n += 1;
            asked.prompt = Prompt { text: text.clone(), echo: *echo };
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
    match connect_at(socket, user, cookie) {
        Ok(s) => {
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
            // Ends a read blocked on the helper; the helper sees the hang-up on its next write.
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
        Err(e) => {
            report(Report::Error(match e.kind() {
                std::io::ErrorKind::NotFound => reprisekit::tr!("polkit-helper-no-socket"),
                _ => format!("{}: {}", unreachable(), reprisekit::ioerr::why(&e)),
            }));
            report(Report::Done(Verdict::Unreachable));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::RecvTimeoutError;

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
        assert_eq!(parse_line("PAM_TEXT_INFO hello"), Some(Line::Info("hello".into())));
        assert_eq!(parse_line("SUCCESS"), Some(Line::Success));
        assert_eq!(parse_line("FAILURE"), Some(Line::Failure));
        assert_eq!(parse_line("SUCCESS\n"), Some(Line::Success));
        assert_eq!(parse_line("PAM_PROMPT_ECHO_OFF"), None, "a prompt needs its space");
        assert_eq!(parse_line("garbage"), None);
        assert_eq!(parse_line("SUCCESSFUL"), None, "not just a prefix match");
    }

    #[test]
    fn converse_answers_the_prompts_and_reports_the_verdict() {
        const FINGER: &str = "PAM_TEXT_INFO Place your finger on the fingerprint reader\n";
        const PASSWORD: &str = "PAM_PROMPT_ECHO_OFF Password: \n";
        let finger = || Report::Info("Place your finger on the fingerprint reader".into());
        let asks = |text: &str, echo| Report::Prompt { text: text.into(), echo };
        let password = || asks("Password:", false);
        let done = Report::Done;
        for (name, helper, answers, written, deadlines, reports) in [
            (
                "a login name, then the password",
                format!("PAM_PROMPT_ECHO_ON login: \n{PASSWORD}SUCCESS\n"),
                &["hunter2"][..],
                "alice\nhunter2\n",
                &[][..],
                vec![password(), done(Verdict::Success)],
            ),
            (
                "FAILURE",
                format!("{PASSWORD}FAILURE\n"),
                &["x"],
                "x\n",
                &[],
                vec![password(), done(Verdict::Failed)],
            ),
            (
                "end of input after the password",
                PASSWORD.into(),
                &["x"],
                "x\n",
                &[],
                vec![password(), done(Verdict::Failed)],
            ),
            (
                "a finger",
                format!("{FINGER}SUCCESS\n"),
                &[],
                "",
                &[false, true],
                vec![finger(), done(Verdict::Success)],
            ),
            (
                "password, then a hidden code",
                format!("{PASSWORD}PAM_PROMPT_ECHO_OFF Verification code: \nSUCCESS\n"),
                &["hunter2", "123456"],
                "hunter2\n123456\n",
                &[],
                vec![password(), asks("Verification code:", false), done(Verdict::Success)],
            ),
            (
                "password, then a shown code",
                format!("{PASSWORD}PAM_PROMPT_ECHO_ON Passcode: \nSUCCESS\n"),
                &["hunter2", "123456"],
                "hunter2\n123456\n",
                &[],
                vec![password(), asks("Passcode:", true), done(Verdict::Success)],
            ),
            (
                "the reader's text, then the password",
                format!("{FINGER}{PASSWORD}PAM_TEXT_INFO Account expires soon\nSUCCESS\n"),
                &["hunter2"],
                "hunter2\n",
                &[false, true],
                vec![
                    finger(),
                    password(),
                    Report::Info("Account expires soon".into()),
                    done(Verdict::Success),
                ],
            ),
            ("end of input at once", String::new(), &[], "", &[], vec![done(Verdict::Unreachable)]),
            (
                "no answer from the box",
                PASSWORD.into(),
                &[],
                "",
                &[],
                vec![password(), done(Verdict::Unreachable)],
            ),
        ] {
            let mut given = answers.iter();
            let (mut wrote, mut waits, mut said) = (Vec::new(), Vec::new(), Vec::new());
            converse(
                helper.as_bytes(),
                &mut wrote,
                "alice",
                &mut || given.next().map(|a| Zeroizing::new(a.to_string())),
                &mut |on| waits.push(on),
                &mut |r| said.push(r),
            );
            assert_eq!(said, reports, "{name}");
            assert_eq!(String::from_utf8(wrote).unwrap(), written, "{name}");
            assert_eq!(waits, deadlines, "{name}");
            assert_eq!(given.next(), None, "{name}");
        }
    }

    #[test]
    fn a_helper_gone_without_a_verdict_spends_an_attempt_once_an_answer_went_out() {
        // A login name is no such answer; once a password or code went out, PAM may have judged it.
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

    #[test]
    fn a_failed_write_spends_an_attempt_only_once_part_of_an_answer_went_out() {
        // The part of an answer that went out may have reached PAM.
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

    #[test]
    fn a_verdict_printed_before_the_hang_up_wins() {
        // Our write to the helper fails, yet its verdict is already there to read.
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

    #[test]
    fn an_answer_goes_out_cut_to_what_the_helper_reads_as_one_line() {
        // It reads 512 bytes (PAM_MAX_RESP_SIZE) with fgets: the rest would answer the next prompt.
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

    #[test]
    fn dropping_the_session_hangs_up_on_a_silent_helper() {
        // As one waiting on the fingerprint reader is.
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
        let (session, rx) = start(&sock, |_| true, failures());
        accepted.recv_timeout(reprisebus::testbus::CEILING).expect("the thread connects");
        drop(session);
        assert_eq!(
            rx.recv_timeout(reprisebus::testbus::CEILING),
            Ok(Report::Done(Verdict::Unreachable))
        );
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_socket_is_told_unless_a_stop_came_first() {
        let reports = |stop: &Stop| {
            let (_ptx, prx) = mpsc::channel();
            let (listen, listen_rx) = mpsc::channel();
            listen.send(()).unwrap();
            let mut reports = Vec::new();
            let socket = Path::new("/nonexistent/socket");
            run(socket, true, None, "alice", "c", listen_rx, prx, stop, &mut |r| reports.push(r));
            reports
        };
        let stop = Stop::default();
        assert_eq!(
            reports(&stop),
            [
                Report::FingerWaits,
                Report::Error(reprisekit::tr!("polkit-helper-no-socket")),
                Report::Done(Verdict::Unreachable)
            ]
        );
        stop.fire();
        assert_eq!(reports(&stop), [Report::FingerWaits]);
    }

    #[test]
    fn without_a_finger_the_helper_waits_for_the_password() {
        // A box closed before OK never connects, so PAM sees no conversation hung up on.
        let dir = scratch("late");
        let sock = dir.join("agent-helper.socket");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        listener.set_nonblocking(true).unwrap();

        let (session, rx) = start(&sock, |_| false, failures());
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            listener.accept().map(|_| ()).map_err(|e| e.kind()),
            Err(std::io::ErrorKind::WouldBlock),
            "no connection before the password"
        );
        drop(session);
        assert_eq!(
            rx.recv_timeout(reprisebus::testbus::CEILING),
            Err(RecvTimeoutError::Disconnected),
            "the thread ends with no report"
        );
        assert_eq!(
            listener.accept().map(|_| ()).map_err(|e| e.kind()),
            Err(std::io::ErrorKind::WouldBlock),
            "no connection after the drop"
        );

        let (session, rx) = start(&sock, |_| false, failures());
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
        assert_eq!(got, ["alice", "c-1", "hunter2"]);
        let reports: Vec<Report> =
            (0..2).map(|_| rx.recv_timeout(reprisebus::testbus::CEILING).unwrap()).collect();
        assert_eq!(
            reports,
            [
                Report::Prompt { text: "Password:".into(), echo: false },
                Report::Done(Verdict::Success)
            ]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_reader_starts_once_the_box_has_the_keyboard() {
        let dir = scratch("keyboard");
        let sock = dir.join("agent-helper.socket");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let start = || {
            let (poster, rx) = Poster::channel(repriseapp::waker());
            let (sock, alice) = (sock.clone(), || Some("alice".into()));
            let (user, cookie) = ("alice".into(), "c-1".into());
            let session = authenticate_at(sock, alice, |_| true, failures(), user, cookie, poster);
            (session.expect("the thread starts"), rx)
        };
        let next = |rx: &Receiver<Report>| rx.recv_timeout(reprisebus::testbus::CEILING);

        let (session, rx) = start();
        assert_eq!(next(&rx), Ok(Report::FingerWaits));
        drop(session);
        assert_eq!(next(&rx), Err(RecvTimeoutError::Disconnected));
        listener.set_nonblocking(true).unwrap();
        let none = listener.accept().map(|_| ()).map_err(|e| e.kind());
        assert_eq!(none, Err(std::io::ErrorKind::WouldBlock));

        listener.set_nonblocking(false).unwrap();
        let (session, rx) = start();
        assert_eq!(next(&rx), Ok(Report::FingerWaits));
        session.listen();
        accept(&listener).write_all(b"SUCCESS\n").unwrap();
        assert_eq!(next(&rx), Ok(Report::Done(Verdict::Success)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn no_finger_check_for_another_user() {
        static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let dir = scratch("other-user");
        for user in ["bob", "alice"] {
            let (poster, rx) = Poster::channel(repriseapp::waker());
            let session = authenticate_at(
                dir.join("agent-helper.socket"),
                || Some("alice".into()),
                |user| {
                    lock(&ASKED).push(user.to_string());
                    false
                },
                failures(),
                user.into(),
                "c-12".into(),
                poster,
            )
            .expect("the thread starts");
            drop(session);
            assert_eq!(
                rx.recv_timeout(reprisebus::testbus::CEILING),
                Err(RecvTimeoutError::Disconnected)
            );
        }
        assert_eq!(*lock(&ASKED), ["alice"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn start(
        sock: &Path,
        finger: fn(&str) -> bool,
        failures: &'static Failures,
    ) -> (Session, Receiver<Report>) {
        start_for("alice", sock, finger, failures)
    }

    /// A conversation for `user` in alice's session, whose box has the keyboard.
    fn start_for(
        user: &str,
        sock: &Path,
        finger: fn(&str) -> bool,
        failures: &'static Failures,
    ) -> (Session, Receiver<Report>) {
        let (poster, rx) = Poster::channel(repriseapp::waker());
        let alice = || Some("alice".into());
        let (sock, cookie) = (sock.to_path_buf(), "c-1".into());
        let early = user == "alice" && !failures.may_add_up(Instant::now()) && finger(user);
        let session = authenticate_at(sock, alice, finger, failures, user.into(), cookie, poster)
            .expect("the thread starts");
        if early {
            assert_eq!(rx.recv_timeout(reprisebus::testbus::CEILING), Ok(Report::FingerWaits));
        }
        session.listen();
        (session, rx)
    }

    /// A box that opens and is cancelled untouched `when` no conversation may start early. The
    /// finger check never returns, so one that is asked shows as a wait that ran out.
    fn assert_held(sock: &Path, failures: &'static Failures, when: &str) {
        let never = |_: &str| loop {
            std::thread::park();
        };
        let (untouched, rx) = start(sock, never, failures);
        drop(untouched);
        let end = rx.recv_timeout(reprisebus::testbus::CEILING);
        assert_eq!(end, Err(RecvTimeoutError::Disconnected), "{when}");
    }

    fn failures() -> &'static Failures {
        Box::leak(Box::new(Failures::new()))
    }

    /// The box's own Password field, before PAM has asked anything.
    fn own_field() -> Tag {
        tag(1, "Password:", false)
    }

    fn tag(n: u32, text: &str, echo: bool) -> Tag {
        Tag { n, prompt: Prompt { text: text.into(), echo } }
    }

    fn accept(listener: &std::os::unix::net::UnixListener) -> UnixStream {
        listener.set_nonblocking(true).unwrap();
        let mut conn = None;
        reprisebus::testbus::until("a connection", || {
            conn = listener.accept().ok();
            conn.is_some()
        });
        let (conn, _) = conn.unwrap();
        conn.set_nonblocking(false).unwrap();
        conn.set_read_timeout(Some(reprisebus::testbus::CEILING)).unwrap();
        conn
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

    #[test]
    fn a_password_typed_before_another_first_prompt_never_answers_it() {
        // With or without a finger the password is typed before PAM asks anything.
        for (echo, finger) in [(true, false), (true, true), (false, false), (false, true)] {
            let dir = scratch(&format!("code-{echo}-{finger}"));
            let prompts: &[&str] = if echo {
                &["PAM_PROMPT_ECHO_ON Verification code: ", "PAM_PROMPT_ECHO_OFF Password: "]
            } else {
                &["PAM_PROMPT_ECHO_OFF Verification code: ", "PAM_PROMPT_ECHO_OFF Password: "]
            };
            let (helper, go) =
                prompting_helper(dir.join("agent-helper.socket"), prompts, &["424242", "hunter2"]);
            let (session, rx) = start(
                &dir.join("agent-helper.socket"),
                if finger { |_| true } else { |_| false },
                failures(),
            );
            assert!(session.answer(own_field(), Zeroizing::new("hunter2".into())));
            go.send(()).unwrap();
            let next = || rx.recv_timeout(reprisebus::testbus::CEILING).unwrap();
            let case = format!("echo {echo}, finger {finger}");
            assert_eq!(
                next(),
                Report::Prompt { text: "Verification code:".into(), echo },
                "{case}"
            );
            assert!(
                session.answer(tag(1, "Verification code:", echo), Zeroizing::new("424242".into()))
            );
            assert_eq!(next(), Report::Prompt { text: "Password:".into(), echo: false }, "{case}");
            assert!(session.answer(tag(2, "Password:", false), Zeroizing::new("hunter2".into())));
            assert_eq!(next(), Report::Done(Verdict::Success), "{case}");
            assert_eq!(
                helper.join().unwrap(),
                ["alice", "c-1", "424242", "hunter2"],
                "the code prompt gets the code and the password prompt the password ({case})"
            );
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn text_typed_under_the_first_prompt_pam_asks_answers_it() {
        // The box opened on a remembered code label, before PAM asked anything.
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
        let (session, rx) = start(&dir.join("agent-helper.socket"), |_| false, failures());
        assert!(
            session.answer(tag(1, "Verification code:", echo), Zeroizing::new("424242".into()))
        );
        go.send(()).unwrap();
        let next = || rx.recv_timeout(reprisebus::testbus::CEILING).unwrap();
        assert!(matches!(next(), Report::Prompt { .. }));
        assert_eq!(next(), Report::Done(Verdict::Success));
        assert_eq!(helper.join().unwrap(), ["alice", "c-1", "424242"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_stale_tag_at_a_later_prompt_is_dropped() {
        // Stale is an earlier prompt's place, or the right place with another text or echo.
        let dir = scratch("stale");
        let (helper, go) = prompting_helper(
            dir.join("agent-helper.socket"),
            &["PAM_PROMPT_ECHO_OFF Password: ", "PAM_PROMPT_ECHO_OFF Password: "],
            &["first", "second"],
        );
        let (session, rx) = start(&dir.join("agent-helper.socket"), |_| false, failures());
        let pw = |s: &str| Zeroizing::new(s.to_string());
        assert!(session.answer(own_field(), pw("first")));
        go.send(()).unwrap();
        let next = || rx.recv_timeout(reprisebus::testbus::CEILING).unwrap();
        assert!(matches!(next(), Report::Prompt { .. }));
        assert!(matches!(next(), Report::Prompt { .. }));
        assert!(session.answer(own_field(), pw("stale place")));
        assert!(session.answer(tag(2, "Verification code:", false), pw("stale text")));
        assert!(session.answer(tag(2, "Password:", true), pw("stale echo")));
        assert!(session.answer(tag(2, "Password:", false), pw("second")));
        assert_eq!(next(), Report::Done(Verdict::Success));
        assert_eq!(helper.join().unwrap(), ["alice", "c-1", "first", "second"]);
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
        // common-auth of libpam-runtime 1.7.0-8ubuntu1 with the profile of libpam-fprintd 1.94.5-4.
        const UBUNTU: &str = "# here are the per-package modules (the \"Primary\" block)\n\
            auth\t[success=2 default=ignore]\tpam_fprintd.so max-tries=1 timeout=10 # debug\n\
            auth\t[success=1 default=ignore]\tpam_unix.so nullok try_first_pass\n";
        /// A name, the files as path and text, and whether the stack reads a finger.
        type Case = (&'static str, &'static [(&'static str, &'static str)], bool);
        let cases: &[Case] = &[
            ("stock", &[("lib/polkit-1", STOCK), ("etc/system-auth", UNIX)], false),
            ("direct", &[("etc/polkit-1", READER)], true),
            ("included", &[("lib/polkit-1", STOCK), ("etc/system-auth", READER)], true),
            (
                "included from the second folder",
                &[("etc/polkit-1", STOCK), ("lib/system-auth", READER)],
                true,
            ),
            (
                "substack",
                &[("etc/polkit-1", "auth substack finger\n"), ("etc/finger", READER)],
                true,
            ),
            (
                "Ubuntu's, its fingerprint profile on",
                &[("etc/polkit-1", "@include common-auth\n"), ("etc/common-auth", UBUNTU)],
                true,
            ),
            ("commented out", &[("etc/polkit-1", "#auth sufficient pam_fprintd.so\n")], false),
            (
                "bracket control, full path",
                &[(
                    "etc/polkit-1",
                    "-auth [success=1 default=bad] /usr/lib/security/pam_fprintd.so\n",
                )],
                true,
            ),
            (
                "a line that goes on in the next",
                &[(
                    "etc/polkit-1",
                    "account required pam_unix.so \\\nauth sufficient pam_fprintd.so\n\
                     auth required pam_unix.so\n",
                )],
                false,
            ),
            (
                "an unknown type, then the reader",
                &[("etc/polkit-1", "AUTH required pam_unix.so\nauth sufficient pam_fprintd.so\n")],
                false,
            ),
            ("another type", &[("etc/polkit-1", "account required pam_fprintd.so\n")], false),
            (
                "the first folder's service wins",
                &[("etc/polkit-1", UNIX), ("lib/polkit-1", READER)],
                false,
            ),
            ("no service", &[], false),
            (
                "password, then the reader",
                &[("etc/polkit-1", "auth sufficient pam_unix.so\nauth required pam_fprintd.so\n")],
                false,
            ),
            (
                "an included password, then the reader",
                &[
                    ("etc/polkit-1", "auth include system-auth\nauth sufficient pam_fprintd.so\n"),
                    ("etc/system-auth", UNIX),
                ],
                false,
            ),
            (
                "a module that asks beside the reader",
                &[("etc/polkit-1", "auth sufficient pam_fprintd_grosshack.so\n")],
                false,
            ),
            (
                "the reader named by another module's argument",
                &[("etc/polkit-1", "auth required pam_exec.so /opt/pam_fprintd.so\n")],
                false,
            ),
            (
                "a missing include, then the reader",
                &[("etc/polkit-1", "auth include gone\nauth sufficient pam_fprintd.so\n")],
                false,
            ),
            (
                "a line without a module, then the reader",
                &[("etc/polkit-1", "auth required\nauth sufficient pam_fprintd.so\n")],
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
            let got = stack_reads_finger(&[&dirs[0], &dirs[1]], "polkit-1", 4);
            if got != *reads {
                wrong.push(*name);
            }
            std::fs::remove_dir_all(&dir).unwrap();
        }
        assert_eq!(wrong, [""; 0]);
    }

    #[test]
    fn an_include_past_the_fourth_is_not_followed() {
        let dir = scratch("pam-depth");
        std::fs::write(dir.join("polkit-1"), "auth include 1\n").unwrap();
        for n in 1..5 {
            std::fs::write(dir.join(n.to_string()), format!("auth include {}\n", n + 1)).unwrap();
        }
        std::fs::write(dir.join("5"), "auth sufficient pam_fprintd.so\n").unwrap();
        assert!(!stack_reads_finger(&[&dir], "polkit-1", 4));
        std::fs::write(dir.join("4"), "auth sufficient pam_fprintd.so\n").unwrap();
        assert!(stack_reads_finger(&[&dir], "polkit-1", 4));
        std::fs::remove_dir_all(&dir).unwrap();
    }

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
        let s = connect_at(&sock, "alice", "c-1").unwrap();
        assert_eq!(
            s.read_timeout().unwrap(),
            Some(HELPER_TIMEOUT),
            "a silent helper times the read out"
        );
        assert_eq!(server.join().unwrap(), ("alice\n".to_string(), "c-1\n".to_string()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_success_after_the_hang_up_is_not_passed_on() {
        let dir = scratch("late-success");
        let sock = dir.join("agent-helper.socket");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let (session, rx) = start(&sock, |_| true, failures());
        let mut helper = accept(&listener);
        helper.write_all(b"PAM_TEXT_INFO Place your finger on the reader\n").unwrap();
        assert!(matches!(rx.recv_timeout(reprisebus::testbus::CEILING), Ok(Report::Info(_))));
        drop(session);
        assert!(helper.write_all(b"SUCCESS\n").is_err());
        assert_eq!(
            rx.recv_timeout(reprisebus::testbus::CEILING),
            Ok(Report::Done(Verdict::Unreachable))
        );
        assert_eq!(
            rx.recv_timeout(reprisebus::testbus::CEILING),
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
        let start = || start(&sock, |_| true, failures);
        let (cancelled, cancelled_rx) = start();
        let _helper = accept(&listener);
        assert_held(&sock, failures, "beside one under way");
        drop(cancelled);
        assert_eq!(
            cancelled_rx.recv_timeout(reprisebus::testbus::CEILING),
            Ok(Report::Done(Verdict::Unreachable))
        );
        assert_held(&sock, failures, "after its hang-up");
        let (session, rx) = start();
        assert!(session.answer(own_field(), Zeroizing::new("hunter2".into())));
        let mut helper = accept(&listener);
        helper.write_all(b"PAM_PROMPT_ECHO_OFF Password: \nSUCCESS\n").unwrap();
        assert!(matches!(rx.recv_timeout(reprisebus::testbus::CEILING), Ok(Report::Prompt { .. })));
        assert_eq!(
            rx.recv_timeout(reprisebus::testbus::CEILING),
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
        let start = || start(&sock, |_| true, failures);
        let (cancelled, rx) = start();
        let _helper = accept(&listener);
        drop(cancelled);
        assert_eq!(
            rx.recv_timeout(reprisebus::testbus::CEILING),
            Ok(Report::Done(Verdict::Unreachable))
        );

        let (session, rx) = start();
        assert!(session.answer(own_field(), Zeroizing::new("typed".into())));
        accept(&listener).write_all(b"SUCCESS\n").unwrap();
        assert_eq!(
            rx.recv_timeout(reprisebus::testbus::CEILING),
            Ok(Report::Done(Verdict::Success)),
            "the finger, before any prompt"
        );
        assert_held(&sock, failures, "after a finger");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_wrong_password_over_the_socket_leaves_the_reader_on_for_the_retry() {
        let dir = scratch("retry");
        let sock = dir.join("agent-helper.socket");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let failures = failures();
        let start = || start(&sock, |_| true, failures);
        let (session, rx) = start();
        assert!(session.answer(own_field(), Zeroizing::new("wrong".into())));
        let mut helper = accept(&listener);
        helper.write_all(b"PAM_PROMPT_ECHO_OFF Password: \nFAILURE\n").unwrap();
        assert!(matches!(rx.recv_timeout(reprisebus::testbus::CEILING), Ok(Report::Prompt { .. })));
        assert_eq!(
            rx.recv_timeout(reprisebus::testbus::CEILING),
            Ok(Report::Done(Verdict::Failed))
        );
        let (_retry, _rx) = start();
        accept(&listener);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn another_users_unanswered_end_does_not_hold_the_session_users_next_box() {
        let dir = scratch("other-failure");
        let sock = dir.join("agent-helper.socket");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let failures = failures();
        let (admin, rx) = start_for("root", &sock, |_| true, failures);
        assert!(admin.answer(own_field(), Zeroizing::new("typed".into())));
        assert!(BufReader::new(accept(&listener)).lines().nth(1).is_some(), "the header");
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(60)),
            Ok(Report::Done(Verdict::Unreachable))
        );
        let (_session, _rx) = start(&sock, |_| true, failures);
        accept(&listener);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_read_has_no_time_limit_while_the_helper_waits_for_a_finger() {
        let dir = scratch("finger-wait");
        let sock = dir.join("agent-helper.socket");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let (_session, rx) = start(&sock, |_| true, failures());
        let mut helper = accept(&listener);
        for (line, limit) in [
            ("PAM_TEXT_INFO Place your finger on the reader", None),
            ("PAM_PROMPT_ECHO_OFF Password: ", Some(HELPER_TIMEOUT)),
        ] {
            writeln!(helper, "{line}").unwrap();
            rx.recv_timeout(Duration::from_secs(60)).expect("its report");
            assert_eq!(read_limit(&sock), limit, "{line}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The read time limit on this process's connection to `sock`.
    fn read_limit(sock: &Path) -> Option<Duration> {
        use rustix::process::{PidfdFlags, PidfdGetfdFlags, getpid, pidfd_getfd, pidfd_open};
        let me = pidfd_open(getpid(), PidfdFlags::empty()).unwrap();
        let connection = (0..1024)
            .filter_map(|fd| pidfd_getfd(&me, fd, PidfdGetfdFlags::empty()).ok())
            .map(UnixStream::from)
            .find(|s| s.peer_addr().is_ok_and(|a| a.as_pathname() == Some(sock)));
        connection.expect("a connection to the helper").read_timeout().unwrap()
    }
}
