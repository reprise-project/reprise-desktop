//! The H.264 encoder probe in a process of its own, `reprise-rdp --probe NODE`, so the GPU drivers
//! it loads and what they allocate end with it. The server starts it, never a client.

use crate::encode::probe::Found;
use reprisefs::subprocess::run_streamed;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

pub const ARG: &str = "--probe";
/// How long the probe may take in all; it leaves a backend that hangs out after 5 s itself.
const LIMIT: Duration = Duration::from_secs(15);
/// The most it may write: a few lines of a few modifiers each.
const MOST: u64 = 64 * 1024;

/// What a child of this server finds on render node `device`; None when it fails.
pub fn find(device: &Path) -> Option<Found> {
    // /proc/self/exe still execs after an upgrade replaced the file.
    let mut cmd = Command::new("/proc/self/exe");
    cmd.arg0("reprise-rdp").arg(ARG).arg(device);
    find_by(&mut cmd, LIMIT)
}

/// The find `cmd` writes. It counts once it is all there, and `cmd` is then killed, as a driver
/// may keep it from ending.
fn find_by(cmd: &mut Command, within: Duration) -> Option<Found> {
    let due = Instant::now() + within;
    let (mut text, mut found) = (Vec::new(), None);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped());
    let ran = run_streamed(cmd, due, MOST, &AtomicBool::new(false), |bytes| {
        text.extend_from_slice(bytes);
        found = Found::parse(&String::from_utf8_lossy(&text));
        found.is_none().then_some(due)
    });
    match ran {
        Err(e) => log::warn!("the encoder probe: {e}"),
        Ok(()) if found.is_none() => log::warn!("the encoder probe ended without an answer"),
        Ok(()) => {}
    }
    found
}

/// `--probe NODE`: what works on `device`, on stdout.
pub fn answer(device: &Path) -> ! {
    let text = Found::on(device).to_text();
    let mut out = std::io::stdout().lock();
    let written = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    // SAFETY: _exit takes no pointers. It skips the drivers' exit handlers, which a thread still
    // hung in a driver could hold up.
    unsafe { libc::_exit(written.is_err().into()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::tests::SCRIPTS;
    use crate::encode::probe::Backend;

    const LONG: Duration = Duration::from_secs(60);

    /// The find of a shell running `script`, with a find's text as `$1`.
    fn sh(script: &str, within: Duration) -> Option<Found> {
        let args = ["-c", script, "sh", &software().to_text()];
        find_by(Command::new("/bin/sh").args(args), within)
    }

    fn software() -> Found {
        Found {
            working: vec![(Backend::Software, vec![0])],
            ..Found::default()
        }
    }

    #[test]
    fn a_whole_find_counts_however_the_probe_ends_and_whatever_a_driver_printed() {
        let _scripts = SCRIPTS.blocking_lock();
        let found = Some(software());
        assert_eq!(sh("printf %s \"$1\"", LONG), found);
        assert_eq!(sh("printf %s \"$1\"; exit 1", LONG), found);
        assert_eq!(sh("printf %s \"$1\"; exec sleep 600", LONG), found);
        let noise = "printf 'driver \\377 unfinished'; printf %s \"$1\"";
        assert_eq!(sh(noise, LONG), found);
    }

    #[test]
    fn a_probe_that_ends_hangs_or_floods_before_its_find_is_whole_fails() {
        let _scripts = SCRIPTS.blocking_lock();
        let part = "echo encoder software 0x0;";
        assert_eq!(sh(part, LONG), None);
        assert_eq!(sh(&format!("{part} kill -KILL $$"), LONG), None);
        let hangs = format!("{part} exec sleep 600");
        assert_eq!(sh(&hangs, Duration::from_millis(200)), None);
        assert_eq!(sh(&format!("{part} exec yes"), LONG), None);
        let missing = &mut Command::new("/nonexistent/reprise-rdp");
        assert_eq!(find_by(missing, LONG), None);
    }
}
