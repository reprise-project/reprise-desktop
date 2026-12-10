//! A VPN plugin's auth dialog run with a window of its own, for a plugin without the external UI
//! mode. It starts as [`super::dialog`] starts one (stdin only, a cleared environment, a process
//! group of its own) and reads the same input, with the display's variables kept so it can show its
//! window, and the accessibility bus's address so a screen reader sees it. It answers with
//! `key\nvalue\n` pairs, ended by two empty lines, which the agent answers with `QUIT\n\n`. The
//! answer counts once the dialog exits with 0; any other exit is the user's cancel. Its window is
//! no prompt of the agent's, so it maps behind the focused one.

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::ops::Range;
use std::time::{Duration, Instant};

use futures_lite::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

use super::dialog::{self, Failed, OUTPUT_MAX, Request};
use super::{KEY_MAX, Secrets};
use reprise_network::vpnplugin::Program;

/// The most secrets taken from the dialog.
pub const PAIRS_MAX: usize = 64;
/// What tells the dialog its answer was read.
const QUIT: &[u8] = b"QUIT\n\n";
/// The display's variables the dialog keeps, so one for X11 only runs on Xwayland too.
const DISPLAY_ENV: [&str; 3] = ["WAYLAND_DISPLAY", "DISPLAY", "XAUTHORITY"];
/// How long the output left in the pipe is read once the dialog has exited, as what it started
/// can hold the pipe open.
const DRAIN: Duration = Duration::from_millis(500);
/// How often the dialog is checked for its exit.
const EXIT_POLL: Duration = Duration::from_millis(50);

/// The dialog's arguments after its name.
pub fn argv(r: &Request<'_>, takes_hints: bool) -> Vec<OsString> {
    dialog::args(r, takes_hints, false)
}

/// The part of `vars` the dialog keeps: [`dialog::env`]'s and [`DISPLAY_ENV`], with the
/// accessibility bus at `a11y`, which has no keyring, in place of the session bus.
pub fn env(
    vars: impl Iterator<Item = (OsString, OsString)>,
    a11y: Option<&str>,
) -> Vec<(OsString, OsString)> {
    let a11y = a11y.map(|a| (OsString::from("AT_SPI_BUS_ADDRESS"), OsString::from(a)));
    dialog::with_no_bus(
        (vars.filter(|(k, _)| dialog::kept(k) || DISPLAY_ENV.iter().any(|d| k == d))).chain(a11y),
    )
}

#[derive(Debug, PartialEq, Eq)]
pub enum Bad {
    NotText,
    /// The pair at this index, from 0, has no secret's name; its text may be a secret.
    Key(usize),
    TooMany,
}

impl fmt::Display for Bad {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Bad::NotText => f.write_str("it wrote a value that is not UTF-8"),
            Bad::Key(i) => write!(f, "pair {i} has no secret's name"),
            Bad::TooMany => write!(f, "it gave more than {PAIRS_MAX} secrets"),
        }
    }
}

/// Follows the dialog's output line by line into its pairs, up to the two empty lines that end
/// them.
#[derive(Debug, Default)]
pub struct Reader {
    /// Where the next line starts.
    at: usize,
    /// The line read as a key, waiting for its value.
    key: Option<Range<usize>>,
    pairs: Vec<(Range<usize>, Range<usize>)>,
    ended: bool,
}

impl Reader {
    /// Reads the lines `out`, all the output so far, completed since the last call; whether the
    /// answer has ended.
    pub fn feed(&mut self, out: &[u8]) -> bool {
        while !self.ended
            && let Some(n) = out[self.at..].iter().position(|&b| b == b'\n')
        {
            let line = self.at..self.at + n;
            self.at += n + 1;
            self.line(line);
        }
        self.ended
    }

    fn line(&mut self, line: Range<usize>) {
        match self.key.take() {
            Some(k) if k.is_empty() && line.is_empty() => self.ended = true,
            // One past the cap is kept, so a dialog that gives too many is told.
            Some(_) if self.pairs.len() > PAIRS_MAX => {}
            Some(k) => self.pairs.push((k, line)),
            None => self.key = Some(line),
        }
    }

    /// The secrets in `out`, the whole output; a last line without its newline counts. An empty
    /// value is no secret, and a key given twice keeps its last value.
    pub fn finish(mut self, out: &[u8]) -> Result<Secrets, Bad> {
        if !self.feed(out) && self.at < out.len() {
            self.line(self.at..out.len());
        }
        if self.pairs.len() > PAIRS_MAX {
            return Err(Bad::TooMany);
        }
        let mut secrets = Secrets::default();
        for (i, (k, v)) in self.pairs.into_iter().enumerate() {
            let key = std::str::from_utf8(&out[k.clone()]).ok().filter(|k| {
                !k.is_empty() && k.len() <= KEY_MAX && !k.chars().any(char::is_control)
            });
            let Some(key) = key else {
                return Err(Bad::Key(i));
            };
            let value = std::str::from_utf8(&out[v]).map_err(|_| Bad::NotText)?;
            if !value.is_empty() {
                secrets.set(key, Zeroizing::new(value.to_owned()));
            }
        }
        Ok(secrets)
    }
}

/// The secrets the dialog's output `out` gives.
pub fn read(out: &[u8]) -> Result<Secrets, Bad> {
    Reader::default().finish(out)
}

/// Runs `program` with `argv` and `env`, writes `input` to it, answers the end of its pairs with
/// `QUIT`, and reads what it writes until it closes its stdout, or for [`DRAIN`] after it exits.
/// The output counts only once the dialog exits with 0. It runs until the user answers its window;
/// the caller ends the run by dropping it, which kills the dialog's group.
pub async fn run(
    program: &Program,
    argv: &[OsString],
    env: &[(OsString, OsString)],
    input: &[u8],
) -> Result<Zeroizing<Vec<u8>>, Failed> {
    let (group, mut stdin, mut stdout) = dialog::start(program, argv, env).await?;
    let (quit, quitting) = async_channel::bounded::<()>(1);
    let write = async {
        // A dialog that stops reading closes the pipe; its answer is what counts.
        let _ = stdin.write_all(input).await;
        if quitting.recv().await.is_ok() {
            let _ = stdin.write_all(QUIT).await;
        }
        drop(stdin);
        std::future::pending().await
    };
    let read = async {
        // One more byte than is taken, so an answer too large is told from one that fits.
        let mut buf = Zeroizing::new(vec![0u8; OUTPUT_MAX + 1]);
        let (mut len, mut lines, mut quitted) = (0, Reader::default(), false);
        let mut drain_until = None;
        loop {
            let chunk = async { Some(stdout.read(&mut buf[len..]).await) };
            let stop = async {
                match drain_until {
                    Some(at) => {
                        async_io::Timer::at(at).await;
                    }
                    None => {
                        while group.ended().is_none() {
                            async_io::Timer::after(EXIT_POLL).await;
                        }
                    }
                }
                None
            };
            let next = futures_lite::future::or(chunk, stop).await;
            match next {
                Some(Ok(0)) => break,
                Some(Ok(n)) => len += n,
                Some(Err(e)) if e.kind() == io::ErrorKind::Interrupted => {}
                Some(Err(e)) => return Err(Failed::Read(e)),
                None if drain_until.is_none() => {
                    drain_until = Some(Instant::now() + DRAIN);
                    continue;
                }
                None => break,
            }
            if len > OUTPUT_MAX {
                return Err(Failed::TooLarge);
            }
            if !quitted && lines.feed(&buf[..len]) {
                quitted = true;
                let _ = quit.try_send(());
            }
        }
        buf.truncate(len);
        loop {
            match group.ended() {
                Some(Failed::Exited(0)) => return Ok(buf),
                Some(failed) => return Err(failed),
                None => async_io::Timer::after(Duration::from_millis(10)).await,
            };
        }
    };
    futures_lite::future::or(read, write).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vpn::testdir::TestDir;

    fn req<'a>() -> Request<'a> {
        Request {
            uuid: "u-1",
            id: "Office",
            service: "org.freedesktop.NetworkManager.openconnect",
            interactive: true,
            renew: true,
            hints: &[],
        }
    }

    #[test]
    fn the_argv_has_no_external_ui_mode_and_the_environment_has_the_display_and_a11y_bus() {
        let a: Vec<String> = argv(&req(), false)
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        assert_eq!(
            a,
            [
                "-u",
                "u-1",
                "-n",
                "Office",
                "-s",
                "org.freedesktop.NetworkManager.openconnect",
                "-i",
                "-r"
            ]
        );
        let vars = [
            ("LANG", "C"),
            ("WAYLAND_DISPLAY", "wayland-1"),
            ("DISPLAY", ":0"),
            ("HOME", "/home/user"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let a11y = "unix:path=/run/user/1000/at-spi/bus";
        let kept: Vec<_> = env(vars.clone().into_iter(), Some(a11y))
            .into_iter()
            .collect();
        let want = [
            ("LANG", "C"),
            ("WAYLAND_DISPLAY", "wayland-1"),
            ("DISPLAY", ":0"),
            ("AT_SPI_BUS_ADDRESS", a11y),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        assert_eq!(kept, want);
        let without: Vec<_> = env(vars.into_iter(), None)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(
            without,
            [
                "LANG",
                "WAYLAND_DISPLAY",
                "DISPLAY",
                "DBUS_SESSION_BUS_ADDRESS"
            ]
        );
    }

    #[test]
    fn the_pairs_end_at_two_empty_lines_where_a_key_would_start() {
        let mut r = Reader::default();
        let mut out = b"cookie\nabc\ngateway\n".to_vec();
        assert!(!r.feed(&out));
        out.extend_from_slice(b"\n");
        assert!(!r.feed(&out), "an empty value is no end");
        out.extend_from_slice(b"\n");
        assert!(!r.feed(&out), "one empty line where a key starts is no end");
        out.extend_from_slice(b"\nleft\nover\n");
        assert!(r.feed(&out));
        let s = r.finish(&out).unwrap();
        assert_eq!(s.get("cookie"), Some("abc"));
        assert_eq!(
            s.0.len(),
            1,
            "the empty gateway is no secret, nothing past the end is read"
        );
    }

    #[test]
    fn a_last_line_without_its_newline_counts_and_the_last_value_given_wins() {
        let s = read(b"password\nold\npassword\nhunter22").unwrap();
        assert_eq!(s.get("password"), Some("hunter22"));
        assert_eq!(s.0.len(), 1);
        assert!(read(b"").unwrap().is_empty());
        assert!(read(b"key-without-value\n").unwrap().is_empty());
    }

    #[test]
    fn a_bad_name_a_value_not_utf8_or_too_many_secrets_are_refused() {
        assert_eq!(read(b"\nvalue\n"), Err(Bad::Key(0)));
        let cr = read(b"user\nalice\nhunter22\r\nv\n");
        assert_eq!(cr, Err(Bad::Key(1)));
        assert_eq!(
            cr.unwrap_err().to_string(),
            "pair 1 has no secret's name",
            "the text, which may be a secret, stays out"
        );
        let long = format!("{}\nv\n", "k".repeat(KEY_MAX + 1));
        assert_eq!(read(long.as_bytes()), Err(Bad::Key(0)));
        assert_eq!(read(b"password\n\xff\n"), Err(Bad::NotText));
        let many: String = (0..=PAIRS_MAX).map(|i| format!("k{i}\nv\n")).collect();
        assert_eq!(read(many.as_bytes()), Err(Bad::TooMany));
        let fits: String = (0..PAIRS_MAX).map(|i| format!("k{i}\nv\n")).collect();
        assert_eq!(read(fits.as_bytes()).unwrap().0.len(), PAIRS_MAX);
    }

    fn run_script(d: &TestDir, body: &str) -> Result<Zeroizing<Vec<u8>>, Failed> {
        let script = d.script("auth-dialog", body);
        let program = crate::vpn::testdir::trusting(&[], d.path())
            .open(&script)
            .unwrap();
        let env = env(std::env::vars_os(), None);
        let a = argv(&req(), false);
        zbus::block_on(run(
            &program,
            &a,
            &env,
            b"DATA_KEY=a\nDATA_VAL=b\n\nDONE\n\n",
        ))
    }

    #[test]
    fn the_dialog_reads_the_profile_answers_and_hears_quit() {
        let d = TestDir::new();
        let seen = d.path().join("seen");
        let body = format!(
            "while read -r l; do echo \"$l\" >> {seen}; [ \"$l\" = DONE ] && break; done\n\
             printf 'password\\nhunter22\\n\\n\\n'\n\
             while read -r l; do [ \"$l\" = QUIT ] && {{ echo QUIT >> {seen}; exit 0; }}; done\n\
             exit 3",
            seen = seen.display()
        );
        let out = run_script(&d, &body).unwrap();
        assert_eq!(read(&out).unwrap().get("password"), Some("hunter22"));
        assert_eq!(
            std::fs::read_to_string(&seen).unwrap(),
            "DATA_KEY=a\nDATA_VAL=b\n\nDONE\nQUIT\n"
        );
    }

    #[test]
    fn the_answer_is_read_once_the_dialog_exits_though_a_helper_holds_its_stdout() {
        let d = TestDir::new();
        let body = "printf 'password\\nhunter22\\n\\n\\n'\n\
                    sleep 30 &\n\
                    while read -r l; do [ \"$l\" = QUIT ] && exit 0; done\n\
                    exit 3";
        let start = Instant::now();
        let out = run_script(&d, body).unwrap();
        assert_eq!(read(&out).unwrap().get("password"), Some("hunter22"));
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "finished {:?} after the start",
            start.elapsed()
        );
    }

    #[test]
    fn a_dialog_that_exits_with_another_code_gives_nothing() {
        let d = TestDir::new();
        let out = run_script(&d, "printf 'password\\nx\\n\\n\\n'\nexit 1");
        assert!(matches!(out, Err(Failed::Exited(1))), "{out:?}");
    }
}
