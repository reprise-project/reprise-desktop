//! Hashes for AccountsService's `SetPassword`. Your own password changes through `passwd` on a
//! pseudo-terminal instead: AccountsService would want an administrator's.

use std::ffi::CStr;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::acct::Failure;
use reprisekit::{ioerr, tr};
use zeroize::Zeroizing;

#[link(name = "crypt")]
unsafe extern "C" {
    fn crypt_gensalt_ra(
        prefix: *const libc::c_char,
        count: libc::c_ulong,
        rbytes: *const libc::c_char,
        nrbytes: libc::c_int,
    ) -> *mut libc::c_char;
    fn crypt_ra(
        phrase: *const libc::c_char,
        setting: *const libc::c_char,
        data: *mut *mut libc::c_void,
        size: *mut libc::c_int,
    ) -> *mut libc::c_char;
}

/// The person can do the same about each of these causes, so only the log names it.
fn not_set(cause: impl std::fmt::Display) -> String {
    log::warn!("the password is not set: {cause}");
    tr!("passwd-not-set")
}

pub fn crypt(password: &str) -> Result<String, String> {
    if password.contains('\0') {
        return Err(not_set("it holds a NUL"));
    }
    let mut phrase = Zeroizing::new(Vec::with_capacity(password.len() + 1));
    phrase.extend_from_slice(password.as_bytes());
    phrase.push(0);
    // SAFETY: a null prefix picks the default method and null random bytes make libcrypt draw its
    // own; the result is malloc'd (or null) and freed below.
    let setting = unsafe { crypt_gensalt_ra(std::ptr::null(), 0, std::ptr::null(), 0) };
    if setting.is_null() {
        return Err(not_set("libcrypt has no method"));
    }
    let mut data: *mut libc::c_void = std::ptr::null_mut();
    let mut size: libc::c_int = 0;
    // SAFETY: both strings are NUL-terminated and live across the call;
    // crypt_ra allocates `data`, which holds the result until freed.
    let out = unsafe { crypt_ra(phrase.as_ptr().cast(), setting, &mut data, &mut size) };
    let hash = if out.is_null() {
        None
    } else {
        // SAFETY: a non-null result is a NUL-terminated string in `data`.
        let s = unsafe { CStr::from_ptr(out) };
        Some(s.to_string_lossy().into_owned())
    };
    // SAFETY: both were allocated by libcrypt with malloc; `data` is `size` bytes, its work
    // area holding state derived from the phrase.
    unsafe {
        libc::free(setting.cast());
        if !data.is_null() {
            libc::explicit_bzero(data, size.max(0) as usize);
        }
        libc::free(data);
    }
    match hash {
        Some(h) if !h.starts_with('*') => Ok(h),
        _ => Err(not_set("libcrypt made no hash")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Current,
    New,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Wait,
    Answer(Ask),
    /// `passwd` refused the new password or asked something it is not given here; the text is why.
    Refused(String),
}

/// Prompts end in a colon and are told apart by their text; PAM may skip the current password's
/// when there is none. Other output is kept for the error box, in buffers wiped when dropped.
#[derive(Default)]
pub struct Dialogue {
    asked_current: bool,
    asked_new: u8,
    /// Up to the end of its line, what follows an answer is that answer where the terminal echoed it.
    answered: bool,
    pending: Zeroizing<String>,
    said: Zeroizing<Vec<String>>,
}

/// Appends `s` to `buf`, moving to a larger buffer first so no copy is left in a freed one.
fn push_wiped(buf: &mut Zeroizing<String>, s: &str) {
    if buf.capacity() - buf.len() < s.len() {
        let mut grown = String::with_capacity((buf.len() + s.len()).max(2 * buf.capacity()));
        grown.push_str(buf);
        *buf = Zeroizing::new(grown);
    }
    buf.push_str(s);
}

impl Dialogue {
    pub fn feed(&mut self, out: &str) -> Step {
        let mut clean = Zeroizing::new(String::with_capacity(out.len()));
        clean.extend(out.chars().filter(|&c| c != '\r'));
        push_wiped(&mut self.pending, &clean);
        if self.answered
            && let Some(end) = self.pending.find('\n')
        {
            self.pending.drain(..=end);
            self.answered = false;
        }
        let tail = self.pending.trim_end();
        if !tail.ends_with(':') {
            return Step::Wait;
        }
        let mut lines: Zeroizing<Vec<String>> =
            Zeroizing::new(self.pending.lines().map(str::to_string).collect());
        let before_prompt = lines.len().saturating_sub(1);
        self.said.extend(lines.drain(..before_prompt).filter(|l| !l.trim().is_empty()));
        let prompt = lines.pop().unwrap_or_default().to_lowercase();
        self.pending.clear();
        let (retype, new) = (prompt.contains("retype"), prompt.contains("new"));
        self.answered = true;
        if prompt.contains("current") && !self.asked_current && self.asked_new == 0 {
            self.asked_current = true;
            Step::Answer(Ask::Current)
        } else if retype && self.asked_new == 1 {
            self.asked_new = 2;
            Step::Answer(Ask::New)
        } else if new && !retype && self.asked_new == 0 {
            self.asked_new = 1;
            Step::Answer(Ask::New)
        } else if new && self.asked_new > 0 {
            Step::Refused(self.why())
        } else {
            Step::Refused(tr!("passwd-cannot-change"))
        }
    }

    /// The last line that says more than that it failed. Without one, how far passwd came tells: it
    /// asks for a new password only once the current one is right.
    pub fn why(&self) -> String {
        const FAILED: [&str; 2] = ["Authentication token manipulation", "Authentication failure"];
        const GENERIC: [&str; 2] = ["Changing password", "password unchanged"];
        let holds = |l: &str, any: &[&str]| any.iter().any(|part| l.contains(part));
        let pending = match self.answered {
            true => "",
            false => self.pending.as_str(),
        };
        let lines = || (self.said.iter().map(String::as_str)).chain(pending.lines());
        let telling = |l: &&str| !l.trim().is_empty() && !holds(l, &FAILED) && !holds(l, &GENERIC);
        let Some(last) = lines().rev().find(telling) else {
            return match self.asked_new == 0 && lines().any(|l| holds(l, &FAILED)) {
                true => tr!("passwd-current-incorrect"),
                false => tr!("passwd-not-changed"),
            };
        };
        let last = last.trim();
        let last = last.strip_prefix("passwd: ").unwrap_or(last);
        let last = last.strip_prefix("BAD PASSWORD: ").unwrap_or(last);
        reprisekit::names::sentence(last)
    }
}

const QUIET: Duration = Duration::from_secs(20);
const PASSWD: &str = "/usr/bin/passwd";
/// How long an answer waits for `passwd` to turn echo off after its prompt.
const ECHO_WAIT: Duration = Duration::from_secs(1);

/// From `passwd -S`, which is setuid and so reads your shadow entry; false when it cannot tell.
pub fn own_has_none() -> bool {
    let out = Command::new(PASSWD)
        .arg("-S")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match out {
        Ok(o) if o.status.success() => says_none(&String::from_utf8_lossy(&o.stdout)),
        Ok(o) => {
            log::warn!("passwd -S: {}", o.status);
            false
        }
        Err(e) => {
            log::warn!("passwd -S could not start: {e}");
            false
        }
    }
}

/// A `passwd -S` line's second field: `NP` no password, `P` one, `L` locked.
fn says_none(status: &str) -> bool {
    status.split_whitespace().nth(1) == Some("NP")
}

pub fn change_own(current: &str, new: &str) -> Result<(), Failure> {
    let keyring = reprisexdg::runtime_dir().map(|dir| dir.join("keyring/control"));
    change(Command::new(PASSWD), keyring, current, new)
}

fn change(
    passwd: Command,
    keyring: Option<PathBuf>,
    current: &str,
    new: &str,
) -> Result<(), Failure> {
    talk(passwd, current, new)?;
    // Without an old password pam_gnome_keyring leaves the keyring alone too.
    if let Some(control) = keyring.filter(|_| !current.is_empty()) {
        match change_keyring(&control, current, new) {
            Ok(0) => {}
            kept => log::info!("the login keyring keeps its password ({kept:?})"),
        }
    }
    Ok(())
}

/// Sends gnome-keyring what `pam_gnome_keyring` sends it, which Arch's `passwd` does not run. The
/// answer is 0, or 1 for a keyring with another password, also where `passwd` changed it already.
fn change_keyring(control: &Path, current: &str, new: &str) -> std::io::Result<u32> {
    const CHANGE: u32 = 2;
    let len = 16 + current.len() + new.len();
    let mut packet = Zeroizing::new(Vec::with_capacity(1 + len));
    packet.push(0);
    packet.extend_from_slice(&(len as u32).to_be_bytes());
    packet.extend_from_slice(&CHANGE.to_be_bytes());
    for password in [current, new] {
        packet.extend_from_slice(&(password.len() as u32).to_be_bytes());
        packet.extend_from_slice(password.as_bytes());
    }
    let mut daemon = UnixStream::connect(control)?;
    daemon.set_read_timeout(Some(QUIET))?;
    daemon.write_all(&packet)?;
    // Its own length, then the result.
    let mut answer = [0; 8];
    daemon.read_exact(&mut answer)?;
    Ok(u64::from_be_bytes(answer) as u32)
}

fn talk(mut cmd: Command, current: &str, new: &str) -> Result<(), Failure> {
    let (master, slave) = reprisefs::pty::open_pty(None).map_err(not_set)?;
    let tty = |fd: &OwnedFd| fd.try_clone().map(Stdio::from);
    cmd.env("LC_ALL", "C")
        .stdin(tty(&slave).map_err(|e| ioerr::why(&e))?)
        .stdout(tty(&slave).map_err(|e| ioerr::why(&e))?)
        .stderr(tty(&slave).map_err(|e| ioerr::why(&e))?);
    // SAFETY: setsid and the ioctl are async-signal-safe; the child makes the pty its
    // controlling terminal, as passwd's PAM conversation expects.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn().map_err(not_set)?;
    // The command keeps its copies of the slave until dropped; any left open here
    // stop the master hanging up when passwd exits.
    drop(cmd);
    drop(slave);
    let mut talk = Dialogue::default();
    let mut file = std::fs::File::from(master);
    let mut buf = Zeroizing::new([0u8; 512]);
    let mut last = Instant::now();
    let refused = loop {
        let look = Duration::from_millis(500);
        if matches!(reprisebus::ready(&file, libc::POLLIN, Some(look)), Ok(0)) {
            if matches!(child.try_wait(), Ok(Some(_))) {
                break None;
            }
            if last.elapsed() > QUIET {
                break Some(Failure::Text(tr!("passwd-stopped")));
            }
            continue;
        }
        let read = match file.read(&mut buf[..]) {
            Ok(0) | Err(_) => break None,
            Ok(r) => r,
        };
        last = Instant::now();
        let text = Zeroizing::new(String::from_utf8_lossy(&buf[..read]).into_owned());
        match talk.feed(&text) {
            Step::Wait => {}
            Step::Answer(ask) => {
                wait_echo_off(&file);
                let answer = match ask {
                    Ask::Current => current,
                    Ask::New => new,
                };
                let mut line = Zeroizing::new(Vec::with_capacity(answer.len() + 1));
                line.extend_from_slice(answer.as_bytes());
                line.push(b'\n');
                if file.write_all(&line).is_err() {
                    break None;
                }
            }
            Step::Refused(why) => break Some(Failure::Refused(why)),
        }
    };
    if refused.is_some() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| ioerr::why(&e))?;
    match refused {
        Some(why) => Err(why),
        None if status.success() => Ok(()),
        None => Err(Failure::Refused(talk.why())),
    }
}

/// Waits up to [`ECHO_WAIT`] for the terminal to stop echoing: `passwd` turns echo off with
/// `TCSAFLUSH` after its prompt, which echoes and then drops an answer written before then.
fn wait_echo_off(master: &std::fs::File) {
    let end = Instant::now() + ECHO_WAIT;
    loop {
        let mut t = std::mem::MaybeUninit::<libc::termios>::uninit();
        // SAFETY: tcgetattr fills the termios on success; on a pty master Linux reports the
        // pair's settings, which are the slave's.
        let echo = unsafe {
            libc::tcgetattr(master.as_raw_fd(), t.as_mut_ptr()) == 0
                && t.assume_init().c_lflag & libc::ECHO != 0
        };
        if !echo || Instant::now() >= end {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::sync::mpsc;

    #[test]
    fn a_hash_is_a_crypt_string_that_checks_out() {
        let h = crypt("s3cret pass").unwrap();
        assert!(h.starts_with('$'), "{h}");
        assert_ne!(h, crypt("s3cret pass").unwrap(), "each hash gets its own salt");
    }

    /// Prompts read with echo off: "old-Pass-1", then the same new one twice, succeeds.
    fn fake_passwd() -> Command {
        let mut c = Command::new("sh");
        c.arg("-c").arg(
            "ask() { printf '%s' \"$1\"; stty -echo; read -r \"$2\"; stty echo; printf '\\n'; }; \
             fail() { echo 'passwd: Authentication token manipulation error'; exit 10; }; \
             printf 'Changing password for jo.\\n'; \
             ask 'Current password: ' a; [ \"$a\" = old-Pass-1 ] || fail; \
             ask 'New password: ' b; ask 'Retype new password: ' c; \
             [ \"$b\" = \"$c\" ] || fail; echo 'passwd: password updated successfully'",
        );
        c
    }

    #[test]
    fn a_pty_talk_ends_when_the_program_exits() {
        let start = Instant::now();
        assert_eq!(talk(fake_passwd(), "old-Pass-1", "new pw"), Ok(()));
        assert_eq!(
            talk(fake_passwd(), "wrong", "new pw"),
            Err(Failure::Refused("The current password is not correct.".into()))
        );
        assert!(start.elapsed() < QUIET);
    }

    fn passwd_without_an_old_one() -> Command {
        let mut c = Command::new("sh");
        c.arg("-c").arg(
            "printf 'Changing password for jo.\\nNew password: '; read b; \
             printf 'Retype new password: '; read c; \
             if [ \"$b\" = 'new pw' ] && [ \"$c\" = 'new pw' ]; then \
               echo 'passwd: password updated successfully'; \
             else echo 'passwd: Authentication token manipulation error'; exit 10; fi",
        );
        c
    }

    #[test]
    fn an_account_without_a_password_gets_the_new_one_twice() {
        assert_eq!(talk(passwd_without_an_old_one(), "", "new pw"), Ok(()));
    }

    #[test]
    fn the_keyring_hears_of_a_new_password_once_passwd_took_it_for_an_old_one() {
        // From pam_gnome_keyring 51.1 for these two passwords.
        const SENT: &[u8] = b"\0\0\0\0\x24\0\0\0\x02\0\0\0\x0aold-Pass-1\0\0\0\x0anew-Pass-2";
        let control = std::env::temp_dir().join(format!("accounts-keyring-{}", std::process::id()));
        let _ = std::fs::remove_file(&control);
        let daemon = UnixListener::bind(&control).unwrap();
        let (tell, told) = mpsc::channel();
        std::thread::spawn(move || {
            for client in daemon.incoming() {
                let (mut client, mut got) = (client.unwrap(), [0; 100]);
                let n = client.read(&mut got).unwrap();
                client.write_all(&[0, 0, 0, 8, 0, 0, 0, 1]).unwrap();
                tell.send(got[..n].to_vec()).unwrap();
            }
        });
        let change = |passwd, current, new| change(passwd, Some(control.clone()), current, new);
        assert!(change(fake_passwd(), "wrong", "new-Pass-2").is_err());
        assert_eq!(change(passwd_without_an_old_one(), "", "new pw"), Ok(()));
        assert_eq!(change(fake_passwd(), "old-Pass-1", "new-Pass-2"), Ok(()));
        let first = told.recv_timeout(Duration::from_secs(60)).unwrap();
        std::fs::remove_file(&control).unwrap();
        assert_eq!(first.escape_ascii().to_string(), SENT.escape_ascii().to_string());
    }

    /// Like PAM's terminal conversation, throws away input from before it turned echo off.
    fn slow_echo_passwd() -> Command {
        let mut c = Command::new("bash");
        c.arg("-c").arg(
            "ask() { printf '%s' \"$1\"; sleep 0.3; while read -r -t 0.05 _; do :; done; \
                     stty -echo; read -r \"$2\"; stty echo; printf '\\n'; }; \
             ask 'Current password: ' a; ask 'New password: ' b; ask 'Retype new password: ' c; \
             if [ \"$a\" = old ] && [ \"$b\" = \"$c\" ]; then \
               echo 'passwd: password updated successfully'; \
             else echo 'passwd: Authentication token manipulation error'; exit 10; fi",
        );
        c
    }

    #[test]
    fn each_answer_waits_until_passwd_has_turned_echo_off() {
        let start = Instant::now();
        assert_eq!(talk(slow_echo_passwd(), "old", "new pw"), Ok(()));
        assert!(start.elapsed() < QUIET);
    }

    #[test]
    fn the_three_prompts_are_answered_in_order() {
        let mut d = Dialogue::default();
        assert_eq!(d.feed("Changing password for jo.\r\n"), Step::Wait);
        assert_eq!(d.feed("Current pass"), Step::Wait);
        assert_eq!(d.feed("word: "), Step::Answer(Ask::Current));
        assert_eq!(d.feed("\r\nNew password: "), Step::Answer(Ask::New));
        assert_eq!(d.feed("\r\nRetype new password: "), Step::Answer(Ask::New));
        assert_eq!(d.feed("\r\npasswd: password updated successfully\r\n"), Step::Wait);
    }

    #[test]
    fn passwd_status_says_none_only_for_np() {
        assert!(says_none("jo NP 1970-01-01 -1 -1 -1 -1\n"));
        for line in ["jo P 1970-01-01 -1 -1 -1 -1\n", "jo L 2026-11-19 0 99999 7 -1\n", "jo NP", ""]
        {
            assert_eq!(says_none(line), line == "jo NP", "{line:?}");
        }
    }

    #[test]
    fn a_prompt_for_anything_else_is_refused_unanswered() {
        let mut d = Dialogue::default();
        assert_eq!(d.feed("Verification code: "), Step::Refused(tr!("passwd-cannot-change")));
        let mut d = Dialogue::default();
        d.feed("Current password: ");
        assert_eq!(
            d.feed("\nCurrent password: "),
            Step::Refused(tr!("passwd-cannot-change")),
            "the current password is typed once"
        );
    }

    #[test]
    fn a_fourth_prompt_is_a_refusal_with_its_reason() {
        let mut d = Dialogue::default();
        d.feed("Current password: ");
        d.feed("\nNew password: ");
        d.feed("\nRetype new password: ");
        let step =
            d.feed("\nBAD PASSWORD: The password is shorter than 8 characters\nNew password: ");
        assert_eq!(step, Step::Refused("The password is shorter than 8 characters.".into()));
    }

    #[test]
    fn a_new_password_asked_again_before_the_retype_is_a_refusal_with_its_reason() {
        let mut d = Dialogue::default();
        d.feed("Current password: ");
        d.feed("\nNew password: ");
        assert_eq!(
            d.feed("\nBAD PASSWORD: it is based on a dictionary word\nNew password: "),
            Step::Refused("It is based on a dictionary word.".into())
        );
    }

    #[test]
    fn a_wrong_current_password_reads_as_passwd_says_it() {
        let mut d = Dialogue::default();
        d.feed("Current password: ");
        d.feed("\npasswd: Authentication token manipulation error\npasswd: password unchanged\n");
        assert_eq!(d.why(), "The current password is not correct.");
        let mut d = Dialogue::default();
        assert_eq!(d.why(), "The password was not changed.");
        d.feed("Current password: ");
        d.feed("hunter2");
        assert_eq!(d.why(), "The password was not changed.", "an echoed answer");
        d.feed("\r\npasswd: Authentication token manipulation error\r\n");
        assert_eq!(d.why(), "The current password is not correct.");
        let mut d = Dialogue::default();
        d.feed("Current password: ");
        d.feed("\npasswd: Have exhausted maximum number of retries for service\n");
        assert_eq!(d.why(), "Have exhausted maximum number of retries for service.");
    }

    #[test]
    fn a_right_current_password_is_never_called_wrong() {
        const FAILED: &str = "passwd: Authentication token manipulation error\r\n\
                              passwd: password unchanged\r\n";
        let mut d = Dialogue::default();
        d.feed("Changing password for jo.\r\nCurrent password: ");
        d.feed("\r\nYou must wait longer to change your password.\r\n");
        d.feed(FAILED);
        assert_eq!(d.why(), "You must wait longer to change your password.");
        let mut d = Dialogue::default();
        d.feed("Current password: ");
        d.feed("\r\nNew password: ");
        d.feed("\r\nRetype new password: ");
        d.feed(&format!("\r\n{FAILED}"));
        assert_eq!(d.why(), "The password was not changed.");
    }
}
