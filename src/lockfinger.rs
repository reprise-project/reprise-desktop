//! The lock screen's PAM conversations, each in a child of the compositor binary so no PAM module runs in the compositor and the lock can end one at any time: the fingerprint's (`--fingerprint-conversation USER`) and the password's (`--password-conversation USER`, the password on stdin).
//! A child writes `I <info>` and `E <error>` lines and `= <pam_authenticate rc>` last, or the fingerprint's `-` when there is no reader or enrolled finger to ask PAM for; only `= 0` unlocks, and for the password also `= 12` (`PAM_NEW_AUTHTOK_REQD`): the right password, expired.
//! The password's child asks a further prompt with `? <text>` (blind) or `?? <text>` (echoed) and reads its answer as the next line of stdin, which stays open until the conversation ends.
//! reprise-rdp and lock mode's remote lock screen run it as `--rdp-password-conversation USER`, under the Remote Desktop PAM service.

use crate::lock::{self, Verdict, Verifier};
use repriselogin::greeter::AuthKind;
use repriselogin::{add_prompt_lines, clean_prompt};
use reprisepam::{Converse, Pam, ffi};
use std::ffi::c_int;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

pub const SERVICE: &str = "reprise-fingerprint";
pub const FLAG: &str = "--fingerprint-conversation";
pub const PASSWORD_FLAG: &str = "--password-conversation";
pub const RDP_PASSWORD_FLAG: &str = "--rdp-password-conversation";
pub const RDP_SERVICE: &str = "reprise-rdp";
/// Time an ended conversation gets to release the reader after SIGINT before it is killed.
pub const RELEASE_GRACE: Duration = Duration::from_millis(500);

/// Ended conversations still running, unreaped so their pids stay theirs, and when each is killed.
type Ending = Vec<(libc::pid_t, Instant)>;

#[cfg(not(test))]
static ENDING: std::sync::Mutex<Ending> = std::sync::Mutex::new(Vec::new());

// Tests run side by side, each reaping and killing only the conversations it ended.
#[cfg(test)]
thread_local! {
    static ENDING: std::cell::RefCell<Ending> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(not(test))]
fn ending<R>(f: impl FnOnce(&mut Ending) -> R) -> R {
    f(&mut crate::mutex::lock(&ENDING))
}

#[cfg(test)]
fn ending<R>(f: impl FnOnce(&mut Ending) -> R) -> R {
    ENDING.with_borrow_mut(f)
}

/// Without the service libpam would fall back to the `other` service.
pub fn service_installed() -> bool {
    Path::new("/etc/pam.d").join(SERVICE).exists()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    Info(String),
    Error(String),
    Prompt(lock::Prompt),
    Result(c_int),
    /// No PAM service, reader or enrolled finger. PAM's `PAM_AUTHINFO_UNAVAIL` says less: it also
    /// stands for a reader that is busy, asleep or just gone.
    NoFinger,
}

const NO_FINGER: &str = "-";

pub fn parse(line: &str) -> Option<Line> {
    let prompt = |text: &str, echo| {
        Line::Prompt(lock::Prompt {
            text: text.to_string(),
            echo,
        })
    };
    if let Some(t) = line.strip_prefix("?? ") {
        Some(prompt(t, true))
    } else if let Some(t) = line.strip_prefix("? ") {
        Some(prompt(t, false))
    } else if let Some(t) = line.strip_prefix("I ") {
        Some(Line::Info(t.to_string()))
    } else if let Some(t) = line.strip_prefix("E ") {
        Some(Line::Error(t.to_string()))
    } else if let Some(rc) = line.strip_prefix("= ") {
        rc.parse().ok().map(Line::Result)
    } else if line == NO_FINGER {
        Some(Line::NoFinger)
    } else {
        None
    }
}

/// The fingerprint conversation's command for `user`; None when its PAM service is not installed.
pub fn finger_command(user: &str) -> Option<Command> {
    if !service_installed() {
        return None;
    }
    let mut c = Command::new("/proc/self/exe");
    c.arg0("reprise").arg(format!("{FLAG}={user}"));
    Some(c)
}

pub fn password_command(user: &str, purpose: PasswordFor) -> Command {
    let flag = match purpose {
        PasswordFor::Unlock => PASSWORD_FLAG,
        PasswordFor::RemoteDesktop => RDP_PASSWORD_FLAG,
    };
    let mut c = Command::new("/proc/self/exe");
    c.arg0("reprise").arg(format!("{flag}={user}"));
    c
}

/// Folds the password conversation's lines into its verdict: the text lines are the notices of a rejection.
#[derive(Default)]
pub struct PasswordAnswer {
    notices: Vec<String>,
}

impl PasswordAnswer {
    /// The verdict, once the result line arrives.
    pub fn line(&mut self, line: Line) -> Option<Verdict> {
        match line {
            Line::Info(t) | Line::Error(t) => {
                add_prompt_lines(&mut self.notices, &t);
                None
            }
            Line::Prompt(_) | Line::NoFinger => None,
            Line::Result(ffi::PAM_SUCCESS) => Some(Ok(lock::Passed::Current)),
            Line::Result(ffi::PAM_NEW_AUTHTOK_REQD) => Some(Ok(lock::Passed::Expired)),
            Line::Result(_) => Some(Err(std::mem::take(&mut self.notices))),
        }
    }

    /// The notices so far, for the screen to show with a further prompt.
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }
}

pub struct Conversation {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: ChildStdout,
    buf: Vec<u8>,
}

impl Conversation {
    pub fn start(c: Command) -> std::io::Result<Conversation> {
        Conversation::spawn(c, false)
    }

    /// Start `c` and hand it `password` as the first line of stdin, never in argv or the environment.
    pub fn start_password(c: Command, password: &[u8]) -> std::io::Result<Conversation> {
        let mut c = Conversation::spawn(c, true)?;
        if let Err(e) = c.answer(password) {
            log::warn!("lock: cannot hand the password to its conversation: {e}");
        }
        Ok(c)
    }

    /// Write `line` and a newline to the child's stdin. Cannot block: the lock's field stops at
    /// `lock::INPUT_CAPACITY`, under a pipe's one page, and the child reads each line before it asks.
    pub fn answer(&mut self, line: &[u8]) -> std::io::Result<()> {
        let stdin = self.stdin.as_mut().ok_or(std::io::ErrorKind::BrokenPipe)?;
        stdin.write_all(line)?;
        stdin.write_all(b"\n")
    }

    /// Spawn `c` as the child: stdout piped, stdin piped with `input` or else /dev/null, empty signal mask, SIGINT at its default action (an ignored SIGINT survives exec) and SIGKILL when the compositor dies. A restart after a panic execs in place, which sends no death signal: `spawn::adopt_orphans` interrupts a fingerprint child then, so it lets go of the reader.
    fn spawn(mut c: Command, input: bool) -> std::io::Result<Conversation> {
        c.stdin(if input { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped());
        // SAFETY: the closure runs between fork and exec; sigemptyset,
        // pthread_sigmask, signal and prctl are async-signal-safe and
        // nothing allocates.
        unsafe {
            c.pre_exec(|| {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut set);
                libc::pthread_sigmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
        let mut child = c.spawn()?;
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::ErrorKind::BrokenPipe.into());
        };
        let stdin = child.stdin.take();
        // SAFETY: `stdout` is an open pipe we own; F_GETFL/F_SETFL take no
        // pointers.
        unsafe {
            let fd = stdout.as_raw_fd();
            let flags = libc::fcntl(fd, libc::F_GETFL);
            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
        Ok(Conversation {
            child,
            stdin,
            stdout,
            buf: Vec::new(),
        })
    }

    /// SIGKILL the child, for a conversation that hangs; dropping it reaps it.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
    }

    #[cfg(test)]
    pub fn pid(&self) -> libc::pid_t {
        self.child.id() as libc::pid_t
    }

    pub fn fd(&self) -> RawFd {
        self.stdout.as_raw_fd()
    }

    pub fn read(&mut self) -> (Vec<Line>, bool) {
        let mut eof = false;
        let mut chunk = [0u8; 1024];
        loop {
            match self.stdout.read(&mut chunk) {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => {
                    eof = true;
                    break;
                }
            }
        }
        let mut lines = Vec::new();
        while let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
            let raw: Vec<u8> = self.buf.drain(..=i).collect();
            if let Some(l) = parse(String::from_utf8_lossy(&raw[..i]).as_ref()) {
                lines.push(l);
            }
        }
        (lines, eof)
    }
}

/// SIGINT and no wait: the fingerprint child blocks it, so pam_fprintd's own signal watch stops
/// verifying and releases the reader before PAM returns. A child still running goes on `ENDING` for
/// `reap_ended`.
impl Drop for Conversation {
    fn drop(&mut self) {
        let pid = self.child.id() as libc::pid_t;
        if let Ok(None) = self.child.try_wait() {
            // SAFETY: `pid` is our unreaped child, so it cannot be reused.
            unsafe { libc::kill(pid, libc::SIGINT) };
            ending(|e| e.push((pid, Instant::now() + RELEASE_GRACE)));
        }
    }
}

/// Reap the ended conversations that are gone and kill those still running past their grace at `now`,
/// leaving them to `spawn::reap_children`. Returns when the next one is due.
pub fn reap_ended(now: Instant) -> Option<Instant> {
    ending(|e| reap(e, now))
}

fn reap(ending: &mut Ending, now: Instant) -> Option<Instant> {
    ending.retain(|&(pid, deadline)| {
        let mut status = 0;
        // SAFETY: `status` is a valid out-param; `pid` is our unreaped child.
        if unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) } != 0 {
            return false;
        }
        if now < deadline {
            return true;
        }
        log::warn!("lock: the PAM conversation {pid} did not end; killing it");
        // SAFETY: as above.
        unsafe { libc::kill(pid, libc::SIGKILL) };
        crate::spawn::adopt(pid, "PAM conversation");
        false
    });
    ending.iter().map(|&(_, d)| d).min()
}

/// Who a password conversation checks the password for: the console's lock, or a Remote Desktop
/// login and lock mode's remote lock screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasswordFor {
    Unlock,
    RemoteDesktop,
}

impl PasswordFor {
    /// The PAM service; Remote Desktop's never falls back to the lock screen's stack.
    fn service(self) -> &'static str {
        match self {
            PasswordFor::Unlock => lock::PamVerifier::lock_service(),
            PasswordFor::RemoteDesktop => RDP_SERVICE,
        }
    }

    /// A remote login also passes the account stack, so an expired or locked account is refused; a
    /// password that must be changed still reaches the running session it serves.
    fn verifier(self) -> lock::PamVerifier {
        lock::PamVerifier {
            service: self.service(),
            account: self == PasswordFor::RemoteDesktop,
        }
    }
}

/// The password conversation's child: the password and further answers from stdin, `lock::PamVerifier`, and its prompts and verdict as lines on stdout.
pub fn password_main(user: &str, purpose: PasswordFor) -> i32 {
    log::set_max_level(log::LevelFilter::Warn);
    // SAFETY: no other thread exists yet; the sigset is a zeroed local. `main` blocked SIGINT,
    // which here is to end the conversation at once.
    unsafe {
        libc::setlocale(libc::LC_ALL, c"".as_ptr());
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::pthread_sigmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
    }
    let (Ok(input), Some(out)) = (std::io::stdin().as_fd().try_clone_to_owned(), lines_out())
    else {
        return 1;
    };
    // `File`, not `Stdin`: stdin's buffer would keep a copy of the password nobody zeroes.
    password_conversation(&purpose.verifier(), user, std::fs::File::from(input), out);
    0
}

/// A copy of stdout for a child's lines, with fd 1 pointed at /dev/null so nothing a PAM module
/// prints can pass for a line.
fn lines_out() -> Option<std::fs::File> {
    let out = std::io::stdout().as_fd().try_clone_to_owned().ok()?;
    let null = std::fs::File::options()
        .write(true)
        .open("/dev/null")
        .ok()?;
    // SAFETY: both fds are open; dup2 replaces fd 1, which nothing here holds a borrow of.
    if unsafe { libc::dup2(null.as_raw_fd(), libc::STDOUT_FILENO) } < 0 {
        return None;
    }
    Some(out.into())
}

/// Read the password, verify it with `v` and write the verdict's lines to `out`. A further prompt goes
/// out as a `?` or `??` line and its answer is the next line of `input`; at EOF the prompt has none.
fn password_conversation(v: &dyn Verifier, user: &str, mut input: impl Read, mut out: impl Write) {
    let verdict = match read_answer(&mut input) {
        Some(password) => {
            let mut ask = |text: &str, echo: bool| {
                let text = clean_prompt(text).join(" ");
                let tag = if echo { "??" } else { "?" };
                out.write_all(format!("{tag} {text}\n").as_bytes()).ok()?;
                out.flush().ok()?;
                read_answer(&mut input)
            };
            v.verify(user, &password, &mut ask)
        }
        None => Err(Vec::new()),
    };
    let mut lines = String::new();
    match &verdict {
        Ok(lock::Passed::Current) => lines.push_str(&format!("= {}\n", ffi::PAM_SUCCESS)),
        Ok(lock::Passed::Expired) => lines.push_str(&format!("= {}\n", ffi::PAM_NEW_AUTHTOK_REQD)),
        Err(notices) => {
            for t in notices {
                lines.push_str(&format!("E {t}\n"));
            }
            lines.push_str(&format!("= {}\n", ffi::PAM_AUTH_ERR));
        }
    }
    let _ = out.write_all(lines.as_bytes());
    let _ = out.flush();
}

/// One line of `input` (up to a newline or EOF), read a byte at a time so nothing past it is taken,
/// into a string zeroed on drop. None at EOF before any byte, for a line that is not UTF-8, or for one
/// longer than `lock::INPUT_CAPACITY`, which is still read to its end.
fn read_answer(input: &mut impl Read) -> Option<zeroize::Zeroizing<String>> {
    let mut buf = zeroize::Zeroizing::new([0u8; lock::INPUT_CAPACITY + 1]);
    let mut n = 0;
    let mut ended = false;
    loop {
        // Past the capacity every byte lands in the last slot, so the line ends where it ends.
        let at = n.min(lock::INPUT_CAPACITY);
        match input.read(&mut buf[at..=at]) {
            Ok(0) => break,
            Ok(_) if buf[at] == b'\n' => {
                ended = true;
                break;
            }
            Ok(_) => n += 1,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    if n > lock::INPUT_CAPACITY || (n == 0 && !ended) {
        return None;
    }
    let mut s = zeroize::Zeroizing::new(String::with_capacity(n));
    s.push_str(std::str::from_utf8(&buf[..n]).ok()?);
    Some(s)
}

pub fn child_main(user: &str) -> i32 {
    log::set_max_level(log::LevelFilter::Warn);
    // SAFETY: no other thread exists yet; the sigset is a zeroed local.
    unsafe {
        libc::setlocale(libc::LC_ALL, c"".as_ptr());
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
    let Some(mut out) = lines_out() else {
        return 1;
    };
    let Ok(lines) = out.try_clone() else {
        return 1;
    };
    let last = if service_installed() && reprisebus::fprint::has_finger(user) {
        format!("= {}", authenticate(user, lines))
    } else {
        NO_FINGER.to_string()
    };
    let _ = writeln!(out, "{last}");
    let _ = out.flush();
    0
}

/// `pam_authenticate` on `SERVICE` for `user`, its messages written to `out`; a prompt fails it, as
/// there is no password in this conversation.
fn authenticate(user: &str, out: std::fs::File) -> c_int {
    let mut pam = match Pam::start(SERVICE, user, Box::new(FingerLines(out))) {
        Ok(pam) => pam,
        Err(e) => {
            log::error!("pam: cannot start service {SERVICE}: {e}");
            return match e.code {
                ffi::PAM_SUCCESS => ffi::PAM_AUTHINFO_UNAVAIL,
                rc => rc,
            };
        }
    };
    // A failure is final here (the conversation is not started over), so
    // libpam's delay after one would only hold the lock's SIGINT up.
    let _ = pam.skip_fail_delay();
    pam.authenticate()
        .err()
        .map_or(ffi::PAM_SUCCESS, |e| e.code)
}

/// The child's conversation: text lines go out as `I` or `E` lines; a prompt ends the conversation, since there is nothing to answer it with.
struct FingerLines(std::fs::File);

impl Converse for FingerLines {
    fn prompt(&mut self, kind: AuthKind, text: &str) -> Option<zeroize::Zeroizing<String>> {
        let tag = match kind {
            AuthKind::Info => 'I',
            AuthKind::Error => 'E',
            AuthKind::Visible | AuthKind::Secret => return None,
        };
        let lines: String = text.lines().map(|l| format!("{tag} {l}\n")).collect();
        let _ = self.0.write_all(lines.as_bytes());
        None
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use reprisebus::testbus::until;

    #[test]
    fn only_the_known_line_kinds_parse() {
        assert_eq!(
            parse("I Place your finger on the fingerprint reader"),
            Some(Line::Info(
                "Place your finger on the fingerprint reader".into()
            ))
        );
        assert_eq!(
            parse("E Failed to match fingerprint"),
            Some(Line::Error("Failed to match fingerprint".into()))
        );
        assert_eq!(parse("= 0"), Some(Line::Result(0)));
        assert_eq!(parse("= 7"), Some(Line::Result(7)));
        assert_eq!(parse("=0"), None, "the result needs its space");
        assert_eq!(parse("= 0 "), None, "nothing after the code");
        assert_eq!(parse("= ok"), None);
        assert_eq!(parse("OK"), None);
        assert_eq!(parse("-"), Some(Line::NoFinger));
        assert_eq!(parse("- "), None);
        assert_eq!(parse("I"), None, "a text line needs its space");
        let prompt = |text: &str, echo| {
            Some(Line::Prompt(lock::Prompt {
                text: text.into(),
                echo,
            }))
        };
        assert_eq!(parse("? One-time code:"), prompt("One-time code:", false));
        assert_eq!(
            parse("?? Verification code:"),
            prompt("Verification code:", true)
        );
        assert_eq!(parse("?Code:"), None, "a prompt needs its space");
    }

    fn sh(script: &str) -> Conversation {
        let mut c = Command::new("sh");
        c.arg("-c").arg(script);
        Conversation::start(c).expect("sh starts")
    }

    #[test]
    fn the_remote_desktop_conversation_runs_its_own_pam_service() {
        assert_eq!(PasswordFor::RemoteDesktop.service(), "reprise-rdp");
        assert!(matches!(PasswordFor::Unlock.service(), "reprise" | "login"));
    }

    #[test]
    fn only_the_remote_desktop_conversation_checks_the_account() {
        let rdp = PasswordFor::RemoteDesktop.verifier();
        assert_eq!((rdp.service, rdp.account), ("reprise-rdp", true));
        assert!(!PasswordFor::Unlock.verifier().account);
    }

    struct FakeVerifier(Verdict);
    impl Verifier for FakeVerifier {
        fn verify(&self, user: &str, password: &str, _: &mut lock::Ask<'_>) -> Verdict {
            assert_eq!(user, "someone");
            assert_eq!(password, "hunter2");
            self.0.clone()
        }
    }

    #[test]
    fn the_password_conversation_carries_the_verifiers_verdict_back() {
        let locked = vec!["Account locked.".to_string(), "(10 minutes left)".into()];
        let passed = [Ok(lock::Passed::Current), Ok(lock::Passed::Expired)];
        for expected in passed.into_iter().chain([Err(Vec::new()), Err(locked)]) {
            let mut out = Vec::new();
            password_conversation(
                &FakeVerifier(expected.clone()),
                "someone",
                &b"hunter2\n"[..],
                &mut out,
            );
            let mut answer = PasswordAnswer::default();
            let verdicts: Vec<Verdict> = String::from_utf8(out)
                .unwrap()
                .lines()
                .filter_map(parse)
                .filter_map(|l| answer.line(l))
                .collect();
            assert_eq!(verdicts, [expected]);
        }
    }

    /// Asks the password, then two prompts, and accepts only "hunter2", "123456" and "4321".
    struct TwoPrompts;
    impl Verifier for TwoPrompts {
        fn verify(&self, user: &str, password: &str, ask: &mut lock::Ask<'_>) -> Verdict {
            assert_eq!(user, "someone");
            let code = ask("Verification code:", true);
            let pin = ask("PIN:", false);
            match (
                password,
                code.as_deref().map(String::as_str),
                pin.as_deref().map(String::as_str),
            ) {
                ("hunter2", Some("123456"), Some("4321")) => Ok(lock::Passed::Current),
                _ => Err(Vec::new()),
            }
        }
    }

    #[test]
    fn each_further_prompt_goes_out_and_takes_the_next_line_as_its_answer() {
        let mut out = Vec::new();
        password_conversation(
            &TwoPrompts,
            "someone",
            &b"hunter2\n123456\n4321\n"[..],
            &mut out,
        );
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "?? Verification code:\n? PIN:\n= 0\n"
        );
        let mut out = Vec::new();
        password_conversation(&TwoPrompts, "someone", &b"hunter2\n123456\n"[..], &mut out);
        assert!(
            String::from_utf8(out).unwrap().ends_with("? PIN:\n= 7\n"),
            "a prompt past the end of stdin has no answer"
        );
    }

    /// Takes a password of `lock::INPUT_CAPACITY` bytes, then "123456" and "4321".
    struct LongPassword;
    impl Verifier for LongPassword {
        fn verify(&self, _: &str, password: &str, ask: &mut lock::Ask<'_>) -> Verdict {
            let code = ask("Verification code:", true);
            let pin = ask("PIN:", false);
            match (
                password.len(),
                code.as_deref().map(String::as_str),
                pin.as_deref().map(String::as_str),
            ) {
                (lock::INPUT_CAPACITY, Some("123456"), Some("4321")) => Ok(lock::Passed::Current),
                _ => Err(Vec::new()),
            }
        }
    }

    #[test]
    fn what_a_module_prints_on_stdout_never_reaches_the_lines() {
        const ALONE: &str = "REPRISE_LINES_OUT_TEST_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let name = "lockfinger::tests::what_a_module_prints_on_stdout_never_reaches_the_lines";
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name, "--quiet", "--test-threads=1"])
                .env(ALONE, "1")
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "the child passes: {text}");
            assert!(text.contains("= 0\n"), "the line arrives: {text}");
            assert!(!text.contains("stray"), "fd 1 goes nowhere: {text}");
            return;
        }
        let mut out = lines_out().unwrap();
        // SAFETY: writes a static buffer to fd 1, as a module's printf would.
        unsafe { libc::write(libc::STDOUT_FILENO, b"stray\n".as_ptr().cast(), 6) };
        out.write_all(b"= 0\n").unwrap();
    }

    #[test]
    fn a_password_as_long_as_the_field_leaves_the_later_prompts_their_own_answers() {
        let mut input = vec![b'p'; lock::INPUT_CAPACITY];
        input.extend_from_slice(b"\n123456\n4321\n");
        let mut out = Vec::new();
        password_conversation(&LongPassword, "someone", &input[..], &mut out);
        assert!(String::from_utf8(out).unwrap().ends_with("= 0\n"));
    }

    #[test]
    fn a_line_past_the_field_is_refused_and_read_to_its_end() {
        let mut input = vec![b'p'; lock::INPUT_CAPACITY + 3];
        input.extend_from_slice(b"\nnext\n");
        let mut input = &input[..];
        assert_eq!(read_answer(&mut input), None, "too long for PAM");
        assert_eq!(
            read_answer(&mut input).as_deref().map(String::as_str),
            Some("next")
        );
    }

    #[test]
    fn a_prompt_waits_on_stdin_for_the_next_answer() {
        let mut c = Command::new("sh");
        c.arg("-c").arg(
            r#"read p; echo '? One-time code:'; read o; [ "$p $o" = "hunter2 123456" ] && echo '= 0' || echo '= 7'"#,
        );
        let mut c = Conversation::start_password(c, b"hunter2").expect("sh starts");
        let end = Instant::now() + Duration::from_secs(5);
        let mut lines = Vec::new();
        while lines.is_empty() {
            assert!(Instant::now() < end, "the prompt arrives");
            lines = c.read().0;
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            lines,
            [Line::Prompt(lock::Prompt {
                text: "One-time code:".into(),
                echo: false
            })]
        );
        c.answer(b"123456").expect("the child reads on");
        assert_eq!(read_all(&mut c), [Line::Result(0)]);
    }

    fn read_all(c: &mut Conversation) -> Vec<Line> {
        let end = Instant::now() + Duration::from_secs(5);
        let mut all = Vec::new();
        loop {
            let (lines, eof) = c.read();
            all.extend(lines);
            if eof {
                return all;
            }
            assert!(Instant::now() < end, "the child's stdout closes");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_lines_arrive_in_order_up_to_the_result() {
        let mut c = sh("printf 'I Place your finger\\nE Failed to match\\nnoise\\n= 0\\n'");
        assert_eq!(
            read_all(&mut c),
            [
                Line::Info("Place your finger".into()),
                Line::Error("Failed to match".into()),
                Line::Result(0),
            ]
        );
    }

    #[test]
    fn a_line_split_across_reads_is_joined() {
        let mut c = sh("printf 'I Pla'; sleep 0.1; printf 'ce\\n= 9\\n'");
        assert_eq!(
            read_all(&mut c),
            [Line::Info("Place".into()), Line::Result(9)]
        );
    }

    /// Whether `pid` is gone or a zombie: no longer running.
    pub(crate) fn ended(pid: libc::pid_t) -> bool {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => stat
                .rsplit(')')
                .next()
                .is_some_and(|s| s.trim_start().starts_with('Z')),
            Err(_) => true,
        }
    }

    #[test]
    fn dropping_interrupts_the_child_without_waiting_and_reap_ended_reaps_it() {
        let dir = std::env::temp_dir().join(format!("reprise-finger-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mark, go) = (dir.join("released"), dir.join("go"));
        let mut c = sh(&format!(
            "trap 'while [ ! -e {go} ]; do sleep 0.01; done; echo released > {mark}; exit 0' INT; \
             echo 'I ready'; while :; do sleep 0.01; done",
            go = go.display(),
            mark = mark.display()
        ));
        let pid = c.pid();
        until("the child says ready", || !c.read().0.is_empty());
        drop(c);
        assert!(!ended(pid), "drop returns while the child is still ending");
        std::fs::write(&go, "").unwrap();
        until("the child hears SIGINT", || {
            std::fs::read_to_string(&mark).ok().as_deref() == Some("released\n")
        });
        until("reap_ended reaps it", || {
            reap_ended(Instant::now());
            // SAFETY: signal 0 only checks that the pid exists.
            unsafe { libc::kill(pid, 0) == -1 }
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_child_that_ignores_the_interrupt_is_killed_once_its_grace_is_over() {
        let mut c = sh("trap '' INT; echo 'I ready'; exec sleep 60");
        let pid = c.pid();
        until("the child says ready", || !c.read().0.is_empty());
        let start = Instant::now();
        drop(c);
        assert!(!ended(pid), "drop returns while the child runs");
        let due = reap_ended(start);
        assert!(due.is_some(), "the child waits out its grace");
        assert!(!ended(pid), "still running within the grace");
        until("the child is killed", || {
            reap_ended(Instant::now());
            ended(pid)
        });
        assert!(
            start.elapsed() >= RELEASE_GRACE,
            "killed only after its grace"
        );
        crate::spawn::reap_children();
    }
}
