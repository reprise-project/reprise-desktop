//! A VPN plugin's auth dialog run in the external UI mode. The profile's data and secrets go on
//! its stdin only; its argv carries the uuid, name, service, flags and hints. It runs with an
//! environment cleared to the locale, `PATH`, `XDG_RUNTIME_DIR` and a session bus that reaches
//! nothing ([`NO_BUS`]), stderr on `/dev/null`, in a process group of its own that is killed with
//! everything in it once the run ends, however it ends, and when the agent's `main` returns or
//! unwinds ([`KillLive`]). Its stdout is read up to [`OUTPUT_MAX`] within [`RUN_MAX`]. An agent
//! killed outright takes only the dialog itself with it (`PR_SET_PDEATHSIG`); what the dialog
//! started lives on until the session's scope ends.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::future::Future;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use futures_lite::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

use reprise_network::vpnplugin::Program;

/// The most bytes read from the dialog.
pub const OUTPUT_MAX: usize = 64 * 1024;
/// How long the dialog has to answer.
pub const RUN_MAX: Duration = Duration::from_secs(10);
/// The environment the dialog keeps, besides every `LC_*`.
const KEPT_ENV: [&str; 3] = ["LANG", "PATH", "XDG_RUNTIME_DIR"];
/// The dialog's session bus: none, so it cannot read the keyring itself. Without the variable a
/// client falls back to `$XDG_RUNTIME_DIR/bus`.
pub const NO_BUS: (&str, &str) = ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent");
/// How often a spawn is tried while the program is held open for writing (ETXTBSY).
const SPAWN_TRIES: u32 = 5;

/// What the dialog is asked about.
pub struct Request<'a> {
    pub uuid: &'a str,
    /// `connection.id`.
    pub id: &'a str,
    pub service: &'a str,
    /// ALLOW_INTERACTION: the dialog may say a secret should be asked (`-i`).
    pub interactive: bool,
    /// REQUEST_NEW: the last secrets were refused (`-r`).
    pub renew: bool,
    /// NetworkManager's hints, passed (`-t`) only to a dialog that takes them.
    pub hints: &'a [String],
}

/// The dialog's arguments after its name.
pub fn argv(r: &Request<'_>, takes_hints: bool) -> Vec<OsString> {
    args(r, takes_hints, true)
}

/// [`argv`], with `--external-ui-mode` only when `external`.
pub(super) fn args(r: &Request<'_>, takes_hints: bool, external: bool) -> Vec<OsString> {
    let mode = external.then_some("--external-ui-mode");
    let mut out: Vec<OsString> = ["-u", r.uuid, "-n", r.id, "-s", r.service]
        .into_iter()
        .chain(mode)
        .map(OsString::from)
        .collect();
    if r.interactive {
        out.push("-i".into());
    }
    if r.renew {
        out.push("-r".into());
    }
    if takes_hints {
        for h in r.hints {
            out.extend(["-t".into(), h.into()]);
        }
    }
    out
}

pub(super) fn kept(name: &OsStr) -> bool {
    KEPT_ENV.iter().any(|k| name == *k) || name.as_bytes().starts_with(b"LC_")
}

/// The part of `vars` the dialog keeps, and [`NO_BUS`].
pub fn env(vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<(OsString, OsString)> {
    with_no_bus(vars.filter(|(k, _)| kept(k)))
}

pub(super) fn with_no_bus(
    vars: impl Iterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    let (k, v) = NO_BUS;
    vars.chain([(k.into(), v.into())]).collect()
}

/// The dialog's stdin: each data item, each secret, then `DONE`. A key or value holding a newline
/// can't be written in this form and is left out.
pub fn input<'a>(
    data: impl Iterator<Item = (&'a str, &'a str)>,
    secrets: impl Iterator<Item = (&'a str, &'a str)>,
) -> Zeroizing<Vec<u8>> {
    let fits = |(k, v): &(&str, &str)| {
        let ok = !k.contains('\n') && !v.contains('\n');
        if !ok {
            log::info!("{k}: not passed to the auth dialog, it holds a newline");
        }
        ok
    };
    let parts = [
        ("DATA", data.filter(fits).collect::<Vec<_>>()),
        ("SECRET", secrets.filter(fits).collect()),
    ];
    let frame = |kind: &str| 2 * kind.len() + "_KEY=\n_VAL=\n\n".len();
    let len = (parts.iter())
        .flat_map(|(kind, items)| items.iter().map(|(k, v)| frame(kind) + k.len() + v.len()))
        .sum::<usize>()
        + "DONE\n\n".len();
    // Sized up front, so the secrets are never left behind in a buffer a push outgrew.
    let mut out = Zeroizing::new(Vec::with_capacity(len));
    for (kind, items) in &parts {
        for (k, v) in items {
            for part in [kind, "_KEY=", k, "\n", kind, "_VAL=", v, "\n\n"] {
                out.extend_from_slice(part.as_bytes());
            }
        }
    }
    out.extend_from_slice(b"DONE\n\n");
    out
}

#[derive(Debug)]
pub enum Failed {
    Spawn(io::Error),
    Read(io::Error),
    TooLarge,
    TimedOut,
    /// The run was stopped: the request ended.
    Stopped,
    /// It wrote nothing and exited with this code.
    Exited(i32),
    /// It wrote nothing and a signal ended it.
    Killed(i32),
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failed::Spawn(e) => write!(f, "cannot run it: {e}"),
            Failed::Read(e) => write!(f, "cannot read its answer: {e}"),
            Failed::TooLarge => write!(f, "it wrote more than {OUTPUT_MAX} bytes"),
            Failed::TimedOut => write!(f, "it did not answer within {RUN_MAX:?}"),
            Failed::Stopped => f.write_str("the request ended first"),
            Failed::Exited(code) => write!(f, "it answered nothing and exited with {code}"),
            Failed::Killed(sig) => write!(f, "it answered nothing and signal {sig} ended it"),
        }
    }
}

/// The process groups of the dialogs running. A leader leaves the list before it is reaped, so
/// each pid listed still names its group.
static LIVE: Mutex<Vec<libc::pid_t>> = Mutex::new(Vec::new());

/// Kills every dialog's group still running when dropped; `main` holds one while the agent runs.
pub struct KillLive;

impl Drop for KillLive {
    fn drop(&mut self) {
        let live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
        for &pid in live.iter() {
            // SAFETY: killpg takes no pointers; a listed leader is unreaped.
            unsafe { libc::killpg(pid, libc::SIGKILL) };
        }
    }
}

/// The dialog's process group, killed when dropped. The leader is reaped only after the kill,
/// so its pid still names the group.
pub(super) struct Group(Option<Child>);

impl Group {
    fn new(child: Child) -> Group {
        let pid = child.id() as libc::pid_t;
        LIVE.lock().unwrap_or_else(|e| e.into_inner()).push(pid);
        Group(Some(child))
    }

    /// How the leader ended, without reaping it; None while it runs.
    pub(super) fn ended(&self) -> Option<Failed> {
        let pid = self.0.as_ref()?.id();
        // SAFETY: an all-zero siginfo_t is valid, and waitid writes only into it.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        // SAFETY: as above; WNOWAIT leaves the leader unreaped.
        if unsafe { libc::waitid(libc::P_PID, pid, &mut info, flags) } != 0 {
            return None;
        }
        // SAFETY: waitid filled `info` for a child that changed state, or left si_pid 0.
        let (who, status) = unsafe { (info.si_pid(), info.si_status()) };
        match info.si_code {
            _ if who == 0 => None,
            libc::CLD_EXITED => Some(Failed::Exited(status)),
            _ => Some(Failed::Killed(status)),
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        let Some(mut child) = self.0.take() else {
            return;
        };
        let pid = child.id() as libc::pid_t;
        let mut live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
        live.retain(|&p| p != pid);
        // SAFETY: killpg takes no pointers; the leader is unreaped, so the group is still ours.
        unsafe { libc::killpg(pid, libc::SIGKILL) };
        drop(live);
        blocking::unblock(move || child.wait()).detach();
    }
}

fn spawn(program: &Program, argv: &[OsString], env: &[(OsString, OsString)]) -> io::Result<Child> {
    let parent = std::process::id() as libc::pid_t;
    let fd = program.fd();
    // Run from the descriptor the checks saw, never the path again.
    let mut cmd = Command::new(format!("/proc/self/fd/{fd}"));
    cmd.arg0(&program.path)
        .args(argv)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    // SAFETY: prctl, getppid and fcntl are async-signal-safe, and nothing allocates between fork
    // and exec. A parent gone before prctl leaves the child reparented, which getppid catches.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            // Kept open across exec, so a `#!` dialog's interpreter can open its script.
            if libc::fcntl(fd, libc::F_SETFD, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn()
}

/// A dialog started: its group, and its stdin and stdout.
pub(super) type Started = (
    Group,
    async_io::Async<ChildStdin>,
    async_io::Async<ChildStdout>,
);

/// Starts `program` with `argv` and `env`.
pub(super) async fn start(
    program: &Program,
    argv: &[OsString],
    env: &[(OsString, OsString)],
) -> Result<Started, Failed> {
    let mut tries = 0;
    let mut child = loop {
        match spawn(program, argv, env) {
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy && tries < SPAWN_TRIES => {
                tries += 1;
                async_io::Timer::after(Duration::from_millis(20)).await;
            }
            out => break out.map_err(Failed::Spawn)?,
        }
    };
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let group = Group::new(child);
    let (Some(stdin), Some(stdout)) = (stdin, stdout) else {
        return Err(Failed::Spawn(io::ErrorKind::BrokenPipe.into()));
    };
    let stdin = async_io::Async::new(stdin).map_err(Failed::Spawn)?;
    let stdout = async_io::Async::new(stdout).map_err(Failed::Spawn)?;
    Ok((group, stdin, stdout))
}

/// Runs `program` with `argv` and `env`, writes `input` to it, and reads what it writes until it
/// closes its stdout. Nothing written counts only once it exits with 0. Ends early once `stop`
/// does, or at [`RUN_MAX`].
pub async fn run(
    program: &Program,
    argv: &[OsString],
    env: &[(OsString, OsString)],
    input: &[u8],
    stop: impl Future<Output = ()>,
) -> Result<Zeroizing<Vec<u8>>, Failed> {
    let (group, mut stdin, mut stdout) = start(program, argv, env).await?;
    // The answer is what counts: the run ends with the read, written out or not.
    let write = async {
        // A dialog that answers without reading all of it closes the pipe; that is its business.
        let _ = stdin.write_all(input).await;
        drop(stdin);
        std::future::pending().await
    };
    let read = async {
        // One more byte than is taken, so an answer too large is told from one that fits.
        let mut buf = Zeroizing::new(vec![0u8; OUTPUT_MAX + 1]);
        let mut len = 0;
        loop {
            match stdout.read(&mut buf[len..]).await {
                Ok(0) => break,
                Ok(n) => len += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(Failed::Read(e)),
            }
            if len > OUTPUT_MAX {
                return Err(Failed::TooLarge);
            }
        }
        buf.truncate(len);
        while buf.is_empty() {
            match group.ended() {
                Some(Failed::Exited(0)) => break,
                Some(failed) => return Err(failed),
                None => async_io::Timer::after(Duration::from_millis(10)).await,
            };
        }
        Ok(buf)
    };
    let ran = futures_lite::future::or(read, write);
    let late = async {
        async_io::Timer::after(RUN_MAX).await;
        Err(Failed::TimedOut)
    };
    let stopped = async {
        stop.await;
        Err(Failed::Stopped)
    };
    futures_lite::future::or(ran, futures_lite::future::or(stopped, late)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vpn::testdir::TestDir;
    use std::time::Instant;

    fn req<'a>(hints: &'a [String]) -> Request<'a> {
        Request {
            uuid: "u-1",
            id: "Office",
            service: "org.freedesktop.NetworkManager.openvpn",
            interactive: true,
            renew: false,
            hints,
        }
    }

    #[test]
    fn the_argv_carries_the_request_and_hints_only_for_a_dialog_that_takes_them() {
        let hints = vec!["password".to_owned(), "x-vpn-message:Code".to_owned()];
        let r = Request {
            renew: true,
            ..req(&hints)
        };
        let s = |v: Vec<OsString>| {
            v.into_iter()
                .map(|a| a.into_string().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            s(argv(&r, true)),
            [
                "-u",
                "u-1",
                "-n",
                "Office",
                "-s",
                "org.freedesktop.NetworkManager.openvpn",
                "--external-ui-mode",
                "-i",
                "-r",
                "-t",
                "password",
                "-t",
                "x-vpn-message:Code"
            ]
        );
        let quiet = Request {
            interactive: false,
            ..req(&hints)
        };
        assert_eq!(s(argv(&quiet, false)).last().unwrap(), "--external-ui-mode");
    }

    #[test]
    fn the_environment_keeps_only_the_locale_path_and_runtime_dir_and_has_no_session_bus() {
        let vars = [
            ("LANG", "de_DE.UTF-8"),
            ("LC_TIME", "C"),
            ("PATH", "/usr/bin"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"),
            ("WAYLAND_DISPLAY", "wayland-1"),
            ("HOME", "/home/user"),
            ("LD_PRELOAD", "/tmp/x.so"),
            ("XLANG", "x"),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let kept: Vec<_> = env(vars.into_iter()).into_iter().collect();
        let want = [
            ("LANG", "de_DE.UTF-8"),
            ("LC_TIME", "C"),
            ("PATH", "/usr/bin"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        assert_eq!(kept, want);
    }

    #[test]
    fn stdin_holds_the_data_then_the_secrets_then_done() {
        let data = [("remote", "vpn.example.com"), ("password-flags", "1")];
        let secrets = [("password", "hunter22"), ("bad", "a\nSECRET_KEY=x")];
        let text = input(data.into_iter(), secrets.into_iter());
        assert_eq!(
            std::str::from_utf8(&text).unwrap(),
            "DATA_KEY=remote\nDATA_VAL=vpn.example.com\n\n\
             DATA_KEY=password-flags\nDATA_VAL=1\n\n\
             SECRET_KEY=password\nSECRET_VAL=hunter22\n\n\
             DONE\n\n"
        );
        assert_eq!(text.len(), text.capacity(), "sized up front");
    }

    fn run_script(
        d: &TestDir,
        body: &str,
        input: &[u8],
        stop: impl Future<Output = ()>,
    ) -> Result<Zeroizing<Vec<u8>>, Failed> {
        let script = d.script("auth-dialog", body);
        let program = crate::vpn::testdir::trusting(&[], d.path())
            .open(&script)
            .unwrap();
        let env = env(std::env::vars_os());
        let a = argv(&req(&[]), false);
        zbus::block_on(run(&program, &a, &env, input, stop))
    }

    #[test]
    fn the_dialog_reads_its_stdin_and_its_answer_is_read() {
        let d = TestDir::new();
        let seen = d.path().join("seen");
        let body = format!(
            "cat > {seen}\necho '[VPN Plugin UI]'\necho Version=2\necho \"args $*\"\n\
             echo oops >&2\nreadlink /proc/$$/fd/2 >> {seen}.fd\nenv > {seen}.env",
            seen = seen.display()
        );
        let out = run_script(
            &d,
            &body,
            b"DATA_KEY=a\nDATA_VAL=b\n\nDONE\n\n",
            std::future::pending(),
        )
        .unwrap();
        let out = std::str::from_utf8(&out).unwrap();
        assert!(
            out.starts_with("[VPN Plugin UI]\nVersion=2\nargs -u u-1 -n Office"),
            "{out}"
        );
        assert!(out.ends_with("--external-ui-mode -i\n"), "{out}");
        assert_eq!(
            std::fs::read_to_string(&seen).unwrap(),
            "DATA_KEY=a\nDATA_VAL=b\n\nDONE\n\n"
        );
        let fd2 = std::fs::read_to_string(seen.with_extension("fd")).unwrap();
        assert_eq!(fd2.trim(), "/dev/null", "stderr goes nowhere");
        let envs = std::fs::read_to_string(seen.with_extension("env")).unwrap();
        let no_bus = format!("{}={}", NO_BUS.0, NO_BUS.1);
        assert!(envs.lines().any(|l| l == no_bus), "{envs}");
        for line in envs.lines().filter(|l| *l != no_bus) {
            let name = line.split('=').next().unwrap();
            assert!(
                kept(OsStr::new(name)) || ["PWD", "SHLVL", "_", "OLDPWD"].contains(&name),
                "{name} reached the dialog"
            );
        }
    }

    /// Whether `pid` is gone or a zombie.
    fn dead(pid: &str) -> bool {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
        stat.map_or(true, |s| {
            s.rsplit(')')
                .next()
                .is_some_and(|r| r.trim_start().starts_with('Z'))
        })
    }

    fn wait_dead(pid: &str) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if dead(pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn a_stopped_run_kills_the_dialog_and_what_it_started() {
        let d = TestDir::new();
        let pids = d.path().join("pids");
        let body = format!(
            "sleep 60 &\necho $$ $! > {p}.tmp\nmv {p}.tmp {p}\nsleep 60",
            p = pids.display()
        );
        let started = pids.clone();
        let stop = async move {
            while !started.exists() {
                async_io::Timer::after(Duration::from_millis(10)).await;
            }
        };
        let out = run_script(&d, &body, b"DONE\n\n", stop);
        assert!(matches!(out, Err(Failed::Stopped)), "{out:?}");
        let text = std::fs::read_to_string(&pids).unwrap();
        for pid in text.split_whitespace() {
            assert!(wait_dead(pid), "{pid} still runs");
        }
    }

    #[test]
    fn nothing_written_counts_only_from_a_dialog_that_exits_with_0() {
        let d = TestDir::new();
        let quiet = |body| run_script(&d, body, b"DONE\n\n", std::future::pending());
        assert!(quiet("cat >/dev/null").unwrap().is_empty());
        let out = quiet("exec >&-\nsleep 0.2\nexit 0");
        assert!(out.unwrap().is_empty(), "waits for the exit");
        let out = quiet("exit 127");
        assert!(matches!(out, Err(Failed::Exited(127))), "{out:?}");
        // A 1-byte core limit skips the core dump handler, which can hold the exit past RUN_MAX;
        // a limit of 0 still runs it.
        let out = quiet("prlimit --core=1 --pid $$; kill -SEGV $$");
        assert!(matches!(out, Err(Failed::Killed(libc::SIGSEGV))), "{out:?}");
    }

    #[test]
    fn the_agent_ending_kills_every_dialog_still_running() {
        // KillLive reaches every dialog in the process, so it runs in a process of its own.
        const CHILD: &str = "NETAGENT_KILL_LIVE_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let d = TestDir::new();
            let pids = d.path().join("pids");
            let body = format!(
                "sleep 60 &\necho $$ $! > {p}.tmp\nmv {p}.tmp {p}\nsleep 60",
                p = pids.display()
            );
            let started = pids.clone();
            let stop = async move {
                while !started.exists() {
                    async_io::Timer::after(Duration::from_millis(10)).await;
                }
                drop(KillLive);
                std::future::pending::<()>().await;
            };
            let out = run_script(&d, &body, b"DONE\n\n", stop);
            println!("PIDS {}", std::fs::read_to_string(&pids).unwrap().trim());
            println!("OUT {out:?}");
            return;
        }
        let out = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "vpn::dialog::tests::the_agent_ending_kills_every_dialog_still_running",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("OUT Err(Killed(9))"), "{stdout}");
        let pids = stdout
            .lines()
            .find_map(|l| l.strip_prefix("PIDS "))
            .expect("the dialog's pids");
        for pid in pids.split_whitespace() {
            assert!(wait_dead(pid), "{pid} still runs");
        }
    }

    #[test]
    fn an_answer_past_the_cap_is_refused() {
        let d = TestDir::new();
        let body = format!("head -c {} /dev/zero", OUTPUT_MAX + 1);
        let out = run_script(&d, &body, b"DONE\n\n", std::future::pending());
        assert!(matches!(out, Err(Failed::TooLarge)), "{out:?}");
        let fits = format!("head -c {OUTPUT_MAX} /dev/zero");
        let out = run_script(&d, &fits, b"DONE\n\n", std::future::pending()).unwrap();
        assert_eq!(out.len(), OUTPUT_MAX);
    }
}
