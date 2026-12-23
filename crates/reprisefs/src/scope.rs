//! App scopes: a program started from a desktop entry runs in `app-reprise-<id>-<n>.scope`, where
//! xdg-desktop-portal reads a host app's id. The compositor and the programs both launch this way;
//! a launch that must report its own exec error is [`hold`]en before the exec instead. A launch
//! from a session other than the user's display session stays in its session ([`session_kept`]).

use crate::apps::AppId;
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::num::NonZeroUsize;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::time::Duration;

/// Every app scope [`in_scope`] names, as a `systemctl` pattern.
pub const PATTERN: &str = "app-reprise-*.scope";

/// The app scopes launched from logind session `session`, as a `systemctl` pattern.
pub fn session_pattern(session: &str) -> String {
    format!("app-reprise-*-s{session}x*.scope")
}

/// The logind session a process was launched from, when its `/proc/<pid>/cgroup` listing puts it
/// in an app scope [`in_scope`] named with that session ([`session_pattern`]).
pub fn launch_session_of_cgroup(cgroup: &str) -> Option<&str> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    path.split('/').find_map(launch_session_of_scope)
}

/// The logind session an app scope `unit` [`in_scope`] named was launched from; [`unit_escape`]
/// leaves no dash in the app id, so the suffix follows the last one.
pub fn launch_session_of_scope(unit: &str) -> Option<&str> {
    let named = unit.strip_prefix("app-reprise-")?.strip_suffix(".scope")?;
    let (_, suffix) = named.rsplit_once('-')?;
    let (session, _) = suffix.strip_prefix('s')?.split_once('x')?;
    launch_session_of(Some(session))
}

/// The logind session that launches from this process name in their scopes: its
/// `XDG_SESSION_ID`, which programs inherit from the compositor.
pub fn launch_session() -> Option<String> {
    let v = std::env::var("XDG_SESSION_ID").ok();
    launch_session_of(v.as_deref()).map(String::from)
}

/// A logind session id (`3`, `c2`); an `x` would run into the suffix's next field.
fn launch_session_of(v: Option<&str>) -> Option<&str> {
    v.filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric() && b != b'x'))
}

/// `argv` behind the [`scope_argv`] prefix of `app`, or alone without an app, a user manager,
/// a [`session_kept`] scope or a [`scope_unit`] name systemd takes.
pub fn in_scope<S: AsRef<OsStr>>(argv: &[S], app: Option<&AppId>) -> Vec<OsString> {
    let scope = app.filter(|_| user_manager_running() && session_kept());
    let prefix = scope.and_then(|app| scope_argv(app, &unit_suffix()));
    (prefix.into_iter().flatten().map(Into::into))
        .chain(argv.iter().map(|a| a.as_ref().to_os_string()))
        .collect()
}

/// The program `argv` runs, past an [`in_scope`] prefix.
pub fn program<S: AsRef<OsStr>>(argv: &[S]) -> Option<&OsStr> {
    let scoped = argv.first().is_some_and(|a| a.as_ref() == "systemd-run");
    let skip = match scoped {
        true => argv.iter().position(|a| a.as_ref() == "--")? + 1,
        false => 0,
    };
    argv.get(skip).map(AsRef::as_ref)
}

/// How long a held child waits for its scope before it runs unscoped.
const HOLD_LIMIT: Duration = Duration::from_secs(5);

/// Makes `c`'s child wait between fork and exec until it is in an app scope of its own named by
/// `app`, as `systemd-run --scope` does, so the program and whatever it forks run there from their
/// first instruction and the spawn still returns the exec's own error. The spawn then blocks on
/// the session bus. Without a user manager, a [`session_kept`] scope or a [`scope_unit`] name
/// systemd takes, the child runs unscoped.
/// Before it waits, the child closes every close-on-exec fd above 2, so a `pre_exec` that hands
/// it one must clear its flag in a hook added before `hold`. A spawn on another thread meanwhile
/// still returns only once this child execs: its exec-error socket stays open here till then.
pub fn hold(c: &mut std::process::Command, app: &AppId) -> std::io::Result<()> {
    if !user_manager_running() || !session_kept() {
        return Ok(());
    }
    let Some(unit) = scope_unit(app, &unit_suffix()) else {
        return Ok(());
    };
    hold_with(c, HOLD_LIMIT, move |pid| {
        if let Err(e) = adopt(pid, &unit) {
            log::warn!("app scope {unit}: {e}");
        }
    })
}

/// [`hold`] running `settle` with the held child's pid, the child going on to its exec once
/// `settle` returns or after `limit`.
fn hold_with(
    c: &mut std::process::Command,
    limit: Duration,
    settle: impl FnOnce(u32) + Send + 'static,
) -> std::io::Result<()> {
    let (pid_r, pid_w) = pipe()?;
    let (go_r, go_w) = pipe()?;
    let go_w_fd = go_w.as_raw_fd();
    std::thread::spawn(move || {
        let mut pid = [0; 4];
        // EOF: the Command was dropped without a fork reaching the hook.
        if std::fs::File::from(pid_r).read_exact(&mut pid).is_err() {
            return;
        }
        let (done, settled) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            settle(u32::from_ne_bytes(pid));
            let _ = done.send(());
        });
        if settled.recv_timeout(limit).is_err() {
            log::warn!("app scope: no answer in {limit:?}, running unscoped");
        }
        // A byte, not EOF: a sibling forked meanwhile may hold a copy of `go_w` until its exec.
        let _ = std::fs::File::from(go_w).write_all(&[1]);
    });
    // SAFETY: runs between fork and exec; close, getpid, write, read and `close_inherited` are
    // async-signal-safe and nothing allocates. The fds stay open in the parent while the Command
    // lives.
    unsafe {
        c.pre_exec(move || {
            libc::close(go_w_fd);
            let pid = libc::getpid().to_ne_bytes();
            while libc::write(pid_w.as_raw_fd(), pid.as_ptr().cast(), pid.len()) < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() != std::io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
            close_inherited([go_r.as_raw_fd(), pid_w.as_raw_fd()]);
            let mut go = 0u8;
            while libc::read(go_r.as_raw_fd(), (&raw mut go).cast(), 1) < 0 {
                if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                    break;
                }
            }
            Ok(())
        });
    }
    Ok(())
}

/// In a forked child: closes the close-on-exec fds above 2 with `close_range(2)`, but `keep` and
/// std's exec-error channel (an `AF_UNIX` `SOCK_SEQPACKET` socket). Async-signal-safe.
fn close_inherited(keep: [RawFd; 2]) {
    // SAFETY: open takes a directory fd that is closed below; getdents64, fcntl, getsockopt and
    // close_range read or close fds only; dirents are read within the length getdents64 filled.
    unsafe {
        let dir = libc::open(
            c"/proc/self/fd".as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        );
        if dir < 0 {
            return;
        }
        let kept = |fd: RawFd| fd == dir || keep.contains(&fd) || !exec_closes(fd);
        let mut from = 3;
        let mut buf = [0u64; 256];
        // procfs lists fds in ascending order, so a range below the entry read holds no kept fd.
        let listed = 'scan: loop {
            let n = libc::syscall(
                libc::SYS_getdents64,
                dir,
                buf.as_mut_ptr(),
                std::mem::size_of_val(&buf),
            );
            if n <= 0 {
                break n == 0;
            }
            let bytes = std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), n as usize);
            let mut at = 0;
            // linux_dirent64: ino (8), off (8), reclen (2), type (1), then the NUL-ended name.
            while at + 19 <= bytes.len() {
                let len = u16::from_ne_bytes([bytes[at + 16], bytes[at + 17]]) as usize;
                if len < 19 || at + len > bytes.len() {
                    break 'scan false;
                }
                let fd = fd_named(&bytes[at + 19..at + len]);
                at += len;
                let Some(fd) = fd.filter(|&fd| fd >= from && kept(fd)) else {
                    continue;
                };
                if fd > from && !close_range(from, fd - 1) {
                    break 'scan false;
                }
                from = fd + 1;
            }
        };
        if listed {
            close_range(from, RawFd::MAX);
        }
        libc::close(dir);
    }
}

/// The fd a `/proc/self/fd` entry names; none for `.` and `..`.
fn fd_named(name: &[u8]) -> Option<RawFd> {
    let digits = name.split(|&b| b == 0).next()?;
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    digits.iter().try_fold(0 as RawFd, |n, &d| {
        n.checked_mul(10)?.checked_add(RawFd::from(d - b'0'))
    })
}

/// Whether an exec closes `fd`, not counting std's exec-error channel, which it closes too but
/// which must stay open till then.
fn exec_closes(fd: RawFd) -> bool {
    let sockopt = |opt| {
        let mut v: libc::c_int = 0;
        let mut len = std::mem::size_of_val(&v) as libc::socklen_t;
        // SAFETY: getsockopt writes one int into `v`, whose size `len` holds.
        let r =
            unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, opt, (&raw mut v).cast(), &mut len) };
        (r == 0).then_some(v)
    };
    // SAFETY: F_GETFD reads the fd's flags.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    flags >= 0
        && flags & libc::FD_CLOEXEC != 0
        && !(sockopt(libc::SO_DOMAIN) == Some(libc::AF_UNIX)
            && sockopt(libc::SO_TYPE) == Some(libc::SOCK_SEQPACKET))
}

/// Closes fds `lo` to `hi`; false where the kernel has no `close_range` (ENOSYS, EINVAL).
fn close_range(lo: RawFd, hi: RawFd) -> bool {
    // SAFETY: close_range takes two fd numbers and flags; closed numbers in the range are skipped.
    unsafe {
        libc::syscall(
            libc::SYS_close_range,
            lo as libc::c_uint,
            hi as libc::c_uint,
            0,
        ) == 0
    }
}

/// A close-on-exec pipe, read end first.
fn pipe() -> std::io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: `fds` is the two-fd out-param pipe2 fills.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: pipe2 succeeded, so both fds are open and owned by nothing else.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// Moves process `pid` into a new app scope `unit` ([`scope_unit`]) and waits for the scope's
/// start job, as `systemd-run --scope` does before its exec. Blocks on the session bus.
fn adopt(pid: u32, unit: &str) -> zbus::Result<()> {
    const MANAGER: &str = "org.freedesktop.systemd1.Manager";
    let conn = reprisebus::session()?;
    let properties = scope_properties(pid);
    // Matched before the call: the job can end before its reply arrives.
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.systemd1")
        .interface(MANAGER)
        .member("JobRemoved")
        .arg(2, unit)
        .build()?;
    let removed = reprisebus::wait(zbus::MessageStream::for_match_rule(
        rule,
        &conn,
        NonZeroUsize::new(4),
    ))?;
    let aux: Vec<(&str, Vec<(&str, zbus::Variant)>)> = Vec::new();
    let job: zbus::OwnedObjectPath = reprisebus::wait(conn.call_method(
        Some("org.freedesktop.systemd1"),
        "/org/freedesktop/systemd1",
        Some(MANAGER),
        "StartTransientUnit",
        &(unit, "fail", properties, aux),
    ))?
    .body()
    .deserialize()?;
    for m in reprisebus::blocking_iter(removed) {
        let (_, path, _, result): (u32, zbus::OwnedObjectPath, String, String) =
            m?.body().deserialize()?;
        if path == job {
            return match result.as_str() {
                "done" => Ok(()),
                _ => Err(zbus::Error::Failure(format!("{unit}: {result}"))),
            };
        }
    }
    Ok(())
}

/// `StartTransientUnit`'s properties for [`adopt`]: the slice [`scope_argv`] gives, with `pid`
/// moved in.
fn scope_properties(pid: u32) -> Vec<(&'static str, zbus::Variant<'static>)> {
    vec![
        ("PIDs", vec![pid].into()),
        ("Slice", "app.slice".into()),
        ("CollectMode", "inactive-or-failed".into()),
    ]
}

/// systemd refuses a unit name longer than this.
const UNIT_NAME_MAX: usize = 255;

/// The `.scope` unit an app scope of `app` is, or None when its name passes [`UNIT_NAME_MAX`]
/// ([`unit_escape`] writes each byte outside a few ASCII ones as four).
fn scope_unit(app: &AppId, suffix: &str) -> Option<String> {
    let unit = format!("{}.scope", unit_name(app, suffix));
    (unit.len() <= UNIT_NAME_MAX).then_some(unit)
}

/// Whether `unit` is one of `app`'s scopes, whatever its suffix.
pub fn is_app_scope(unit: &str, app: &AppId) -> bool {
    unit.strip_prefix(&unit_name(app, ""))
        .and_then(|rest| rest.strip_suffix(".scope"))
        .is_some_and(|suffix| !suffix.is_empty())
}

/// `app-reprise-<app>-<suffix>`; the id is unit-escaped so its dashes stay apart from the
/// launcher and suffix (systemd's app naming).
fn unit_name(app: &AppId, suffix: &str) -> String {
    format!("app-reprise-{}-{suffix}", unit_escape(app.as_str()))
}

/// Prefix that execs a command, same pid, in the [`unit_name`] scope; None without a
/// [`scope_unit`]. systemd logs a scope's description, by default its whole command line, which may
/// hold a password typed into Run. It also expands `$` in the command's own arguments unless told
/// not to.
fn scope_argv(app: &AppId, suffix: &str) -> Option<Vec<String>> {
    let unit = scope_unit(app, suffix)?;
    Some(vec![
        "systemd-run".into(),
        "--user".into(),
        "--scope".into(),
        "--quiet".into(),
        "--collect".into(),
        "--expand-environment=no".into(),
        "--slice=app.slice".into(),
        format!("--unit={}", unit_name(app, suffix)),
        format!("--description={unit}"),
        "--".into(),
    ])
}

/// `systemd-escape` for one name part.
fn unit_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, b) in s.bytes().enumerate() {
        if b.is_ascii_alphanumeric() || b == b':' || b == b'_' || (b == b'.' && i > 0) {
            out.push(b as char);
        } else {
            out.push_str(&format!("\\x{b:02x}"));
        }
    }
    out
}

/// Two instances of one app need two scopes, also when two processes launch it and when a
/// process re-execs itself, keeping its pid and starting its count over.
fn unit_suffix() -> String {
    static START: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    static SESSION: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    suffix(
        SESSION.get_or_init(launch_session).as_deref(),
        std::process::id(),
        *START.get_or_init(monotonic_us),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
    )
}

fn monotonic_us() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes only the timespec it is given.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    (ts.tv_sec as u64) * 1_000_000 + (ts.tv_nsec as u64) / 1_000
}

/// Launch `n` of process `pid` in the run that started at `start`, from logind session `session`
/// ([`session_pattern`]); each `x` keeps the fields apart, so pid 0x1a's launch 0x23 is not pid
/// 0x1a2's 0x3.
fn suffix(session: Option<&str>, pid: u32, start: u64, n: u32) -> String {
    let session = session.map_or_else(String::new, |s| format!("s{s}x"));
    format!("{session}{pid:x}x{start:x}x{n:x}")
}

/// Without a user manager `systemd-run --user` fails, so the command runs unscoped.
fn user_manager_running() -> bool {
    static UP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *UP.get_or_init(|| {
        std::env::var_os("XDG_RUNTIME_DIR")
            .is_some_and(|d| std::path::Path::new(&d).join("systemd/private").exists())
    })
}

/// Whether polkit judges a child in an app scope by the session it would have unscoped. A scope
/// leaves logind's session, and polkitd then takes the user's display session
/// (`sd_uid_get_display`), whose agent asks the child's passwords.
fn session_kept() -> bool {
    use reprisebus::logind;
    let (own, user) = (logind::own_cgroup(), logind::own_user_record());
    keeps_session(
        logind::session_of_cgroup(&own),
        logind::display_of_user(&user),
    )
}

fn keeps_session(own: Option<&str>, display: Option<&str>) -> bool {
    own.is_none_or(|own| display == Some(own))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::DesktopId;

    fn id(s: &str) -> AppId {
        AppId::new(s).unwrap()
    }

    #[test]
    fn a_held_child_is_settled_before_its_exec() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut c = std::process::Command::new("true");
        hold_with(&mut c, Duration::from_secs(5), move |pid| {
            let _ = tx.send(std::fs::read_link(format!("/proc/{pid}/exe")).ok());
        })
        .unwrap();
        assert!(c.spawn().unwrap().wait().unwrap().success());
        let exe = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            exe,
            std::env::current_exe().ok(),
            "still this program when settled"
        );
    }

    #[test]
    fn a_held_child_lets_go_of_the_parents_files_before_it_waits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("open");
        let file = std::fs::File::create(&path).unwrap();
        // SAFETY: inotify_init1 returns a new fd or -1.
        let inotify = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
        assert!(inotify >= 0);
        // SAFETY: inotify_init1 returned an fd nothing else owns.
        let inotify = unsafe { OwnedFd::from_raw_fd(inotify) };
        let cpath = std::ffi::CString::new(path.into_os_string().into_encoded_bytes()).unwrap();
        // SAFETY: a watch on a NUL-ended path through an open inotify fd.
        let watch = unsafe {
            libc::inotify_add_watch(inotify.as_raw_fd(), cpath.as_ptr(), libc::IN_CLOSE_WRITE)
        };
        assert!(watch >= 0);
        let (tx, rx) = std::sync::mpsc::channel();
        let mut c = std::process::Command::new("true");
        hold_with(&mut c, Duration::from_secs(5), move |_| {
            drop(file);
            let mut poll = libc::pollfd {
                fd: inotify.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: polls the one pollfd given.
            let _ = tx.send(unsafe { libc::poll(&mut poll, 1, 3000) } == 1);
        })
        .unwrap();
        assert!(c.spawn().unwrap().wait().unwrap().success());
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(true),
            "the file closes while the child waits"
        );
    }

    #[test]
    fn a_held_program_that_cannot_exec_reports_the_exec_error() {
        let mut c = std::process::Command::new("/srv/no-such-program");
        hold_with(&mut c, Duration::from_secs(5), |_| {}).unwrap();
        let e = c.spawn().unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn a_held_child_runs_once_settling_outlasts_the_limit() {
        let mut c = std::process::Command::new("true");
        hold_with(&mut c, Duration::from_millis(50), |_| {
            std::thread::sleep(Duration::from_secs(3));
        })
        .unwrap();
        let t = std::time::Instant::now();
        assert!(c.spawn().unwrap().wait().unwrap().success());
        assert!(
            t.elapsed() < Duration::from_secs(2),
            "ran after {:?}",
            t.elapsed()
        );
    }

    #[test]
    fn a_desktop_entry_launch_runs_in_an_app_scope_named_by_its_id() {
        assert_eq!(
            scope_argv(
                &"org.deskflow.deskflow.desktop"
                    .parse::<DesktopId>()
                    .unwrap()
                    .app_id(),
                "1a"
            )
            .unwrap(),
            [
                "systemd-run",
                "--user",
                "--scope",
                "--quiet",
                "--collect",
                "--expand-environment=no",
                "--slice=app.slice",
                "--unit=app-reprise-org.deskflow.deskflow-1a",
                "--description=app-reprise-org.deskflow.deskflow-1a.scope",
                "--",
            ]
        );
    }

    #[test]
    fn a_program_in_an_app_scope_gets_its_arguments_as_written() {
        let scope = scope_argv(&id("reprise-test"), &unit_suffix()).unwrap();
        let name = "a ${HOME} $HOME $$ %h ${v##*/} b";
        if let Some(got) = crate::testfs::printed_in_scope(&scope, name) {
            assert_eq!(got, name);
        }
    }

    #[test]
    fn in_scope_with_a_long_cyrillic_id_names_no_unit_longer_than_systemd_takes() {
        let argv = in_scope(&["true"], Some(&id(&"д".repeat(60))));
        let unit = argv
            .iter()
            .find_map(|a| a.to_str()?.strip_prefix("--unit="));
        assert!(unit.is_none_or(|u| u.len() <= 249), "{argv:?}");
        assert_eq!(argv.last().map(|a| a.as_os_str()), Some(OsStr::new("true")));
    }

    #[test]
    fn an_app_whose_scope_name_passes_255_bytes_runs_unscoped() {
        let suffix = suffix(Some("c12"), u32::MAX, u64::MAX, u32::MAX);
        let cyrillic = id(&"д".repeat(60));
        assert_eq!(scope_unit(&cyrillic, &suffix), None);
        assert_eq!(scope_argv(&cyrillic, &suffix), None);
        let most = 255 - "app-reprise--.scope".len() - suffix.len();
        let unit = scope_unit(&id(&"a".repeat(most)), &suffix);
        assert_eq!(unit.map(|u| u.len()), Some(255));
        assert_eq!(scope_unit(&id(&"a".repeat(most + 1)), &suffix), None);
    }

    #[test]
    fn the_program_of_a_scoped_launch_is_the_one_after_the_prefix() {
        let scoped = [
            scope_argv(&id("notepad"), "1a").unwrap(),
            vec!["/usr/bin/notepad".into()],
        ]
        .concat();
        assert_eq!(program(&scoped), Some(OsStr::new("/usr/bin/notepad")));
        assert_eq!(
            program(&["notepad", "--", "a"]),
            Some(OsStr::new("notepad"))
        );
        assert_eq!(program::<&str>(&[]), None);
    }

    #[test]
    fn an_adopted_process_gets_the_app_scope_a_launch_would_run_in() {
        let unit = scope_unit(&id("run-me.sh"), "1a");
        assert_eq!(unit.as_deref(), Some("app-reprise-run\\x2dme.sh-1a.scope"));
        let properties = scope_properties(4242);
        assert_eq!(
            properties,
            [
                ("PIDs", zbus::Variant::from(vec![4242u32])),
                ("Slice", "app.slice".into()),
                ("CollectMode", "inactive-or-failed".into()),
            ]
        );
        assert_eq!(properties[0].1.value_signature(), "au");
    }

    #[test]
    fn scope_ids_escape_dashes_and_other_bytes() {
        assert_eq!(unit_escape("reprise-settings"), "reprise\\x2dsettings");
        assert_eq!(unit_escape("a b/c"), "a\\x20b\\x2fc");
        assert_eq!(unit_escape(".hidden"), "\\x2ehidden");
        assert_eq!(unit_escape("org.kde.ark"), "org.kde.ark");
    }

    #[test]
    fn an_app_scope_is_told_apart_from_another_apps_with_a_longer_id() {
        assert!(is_app_scope(
            "app-reprise-syncthing-1ax2.scope",
            &id("syncthing")
        ));
        assert!(is_app_scope(
            "app-reprise-run\\x2dme.sh-1a.scope",
            &id("run-me.sh")
        ));
        assert!(!is_app_scope(
            "app-reprise-syncthing\\x2dgtk-1ax2.scope",
            &id("syncthing")
        ));
        assert!(!is_app_scope(
            "app-reprise-syncthing-.scope",
            &id("syncthing")
        ));
        assert!(!is_app_scope(
            "app-reprise-syncthing-1ax2.service",
            &id("syncthing")
        ));
    }

    #[test]
    fn launch_scopes_get_distinct_suffixes() {
        assert_ne!(unit_suffix(), unit_suffix());
    }

    #[test]
    fn two_processes_never_share_a_scope_suffix() {
        assert_ne!(suffix(None, 0x1a, 0x5, 0x23), suffix(None, 0x1a2, 0x5, 0x3));
        assert_eq!(suffix(None, 0x1a, 0x5, 0x23), "1ax5x23");
    }

    #[test]
    fn a_process_restarted_under_its_pid_never_reuses_a_scope_suffix() {
        let run = |start| (0..64).map(move |n| suffix(None, 0x1a, start, n));
        let first: std::collections::HashSet<_> = run(0x10).collect();
        assert!(run(0x11).all(|s| !first.contains(&s)));
        assert!(run(0x100).all(|s| !first.contains(&s)));
        assert!(monotonic_us() > 0);
        let unit = format!("{}.scope", unit_name(&id("syncthing"), &unit_suffix()));
        assert!(is_app_scope(&unit, &id("syncthing")), "{unit}");
    }

    /// `systemctl`'s `*` glob, which matches across dashes.
    fn glob(pattern: &str, name: &str) -> bool {
        match pattern.split_once('*') {
            None => pattern == name,
            Some((head, tail)) => name.strip_prefix(head).is_some_and(|rest| {
                (0..=rest.len()).any(|i| rest.is_char_boundary(i) && glob(tail, &rest[i..]))
            }),
        }
    }

    #[test]
    fn a_scope_names_the_session_it_was_launched_from_and_its_pattern_finds_only_that_sessions() {
        assert_eq!(suffix(Some("7"), 0x1a, 0x5, 0x23), "s7x1ax5x23");
        let own = format!(
            "{}.scope",
            unit_name(&id("foot"), &suffix(Some("7"), 0x1a, 0x5, 0))
        );
        let escaped = format!(
            "{}.scope",
            unit_name(&id("a-s7x"), &suffix(Some("8"), 1, 2, 3))
        );
        let other = format!(
            "{}.scope",
            unit_name(&id("foot"), &suffix(Some("71"), 0x1a, 0x5, 0))
        );
        let sessionless = format!(
            "{}.scope",
            unit_name(&id("s7x"), &suffix(None, 0x1a, 0x5, 0))
        );
        let pattern = session_pattern("7");
        assert!(glob(&pattern, &own), "{pattern} {own}");
        assert!(!glob(&pattern, &escaped), "{pattern} {escaped}");
        assert!(!glob(&pattern, &other), "{pattern} {other}");
        assert!(!glob(&pattern, &sessionless), "{pattern} {sessionless}");
        assert!(glob(PATTERN, &own) && glob(PATTERN, &sessionless));
        assert!(is_app_scope(&own, &id("foot")));
    }

    #[test]
    fn a_process_in_an_app_scope_has_the_session_the_scope_was_launched_from() {
        let cgroup = |unit: String| {
            format!("0::/user.slice/user-1000.slice/user@1000.service/app.slice/{unit}.scope\n")
        };
        let polkit = cgroup(unit_name(
            &id("reprise-polkit"),
            &suffix(Some("7"), 0x1a, 0x5, 0),
        ));
        assert_eq!(launch_session_of_cgroup(&polkit), Some("7"));
        let escaped = cgroup(unit_name(&id("a-s7x"), &suffix(Some("c2"), 1, 2, 3)));
        assert_eq!(launch_session_of_cgroup(&escaped), Some("c2"));
        let sessionless = cgroup(unit_name(&id("s7x"), &suffix(None, 0x1a, 0x5, 0)));
        assert_eq!(launch_session_of_cgroup(&sessionless), None);
        let foreign = cgroup("app-foot-s7x1ax5x0".into());
        assert_eq!(
            launch_session_of_cgroup(&foreign),
            None,
            "not a Reprise scope"
        );
        let tty = "0::/user.slice/user-1000.slice/session-7.scope\n";
        assert_eq!(launch_session_of_cgroup(tty), None);
    }

    #[test]
    fn only_a_logind_session_id_names_a_scope() {
        assert_eq!(launch_session_of(Some("7")), Some("7"));
        assert_eq!(launch_session_of(Some("c2")), Some("c2"));
        assert_eq!(launch_session_of(Some("")), None);
        assert_eq!(
            launch_session_of(Some("7x")),
            None,
            "x ends the session field"
        );
        assert_eq!(launch_session_of(Some("3*")), None);
        assert_eq!(launch_session_of(None), None);
    }

    #[test]
    fn a_launch_is_scoped_only_where_polkit_would_judge_it_by_the_launchers_session() {
        assert!(keeps_session(None, Some("3")), "already outside a session");
        assert!(keeps_session(None, None), "already outside a session");
        assert!(keeps_session(Some("3"), Some("3")), "the display session");
        assert!(!keeps_session(Some("5"), Some("3")), "another session");
        assert!(!keeps_session(Some("5"), None), "no display session");
    }

    #[test]
    fn a_command_without_an_app_runs_as_it_is() {
        assert_eq!(
            in_scope(&["foot", "-e", "top"], None),
            ["foot", "-e", "top"]
        );
    }
}
