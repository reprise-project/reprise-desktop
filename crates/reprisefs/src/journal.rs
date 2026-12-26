//! A unit's journal lines, as Scheduled Tasks' View Output and Task Manager's Open Log show them.

use crate::subprocess;
use serde_json::Value;
use std::process::{Command, Stdio};
use std::time::Duration;

/// More than 200 lines of 48 KiB, which journald cuts a line at, as JSON.
const READ_MOST: u64 = 64 << 20;

/// The `journalctl` options that write what [`lines`] reads: one JSON object an entry, holding its
/// message and time. Without `--all` the JSON output writes a field over 4096 bytes as null.
pub const JSON_ARGS: [&str; 3] = ["--all", "--output=json", "--output-fields=MESSAGE"];

/// [`JSON_ARGS`] for [`output`], which also reads the unit an entry came from.
pub const OUTPUT_ARGS: [&str; 3] =
    ["--all", "--output=json", "--output-fields=MESSAGE,_SYSTEMD_USER_UNIT"];

/// Entry `e`'s message; None for one with no text.
fn message(e: &Value) -> Option<String> {
    Some(match e.get("MESSAGE")? {
        Value::String(s) => s.clone(),
        // The journal writes a message that is not UTF-8 as its bytes.
        Value::Array(bytes) => {
            let bytes: Vec<u8> = bytes.iter().filter_map(Value::as_u64).map(|b| b as u8).collect();
            String::from_utf8_lossy(&bytes).into_owned()
        }
        _ => return None,
    })
}

/// `journalctl`'s JSON as `time message` lines, without the `name[pid]:` the journal puts before a
/// message. An entry with no text message is left out.
pub fn lines(json: &str, is_12h: bool) -> String {
    let line = |l: &str| {
        let e: Value = serde_json::from_str(l).ok()?;
        let message = message(&e)?;
        let us: u64 = e.get("__REALTIME_TIMESTAMP")?.as_str()?.parse().ok()?;
        let at = crate::listing::date_text((us / 1_000_000) as i64, is_12h);
        Some(format!("{at} {}", message.trim_end()))
    };
    json.lines().filter_map(line).collect::<Vec<_>>().join("\n")
}

/// What a program in the app scope `scope` wrote, oldest first, from its identifier's entries in
/// `json` ([`OUTPUT_ARGS`]), newest first. The lines of another app scope are another start's. One
/// that names no unit counts: the journal finds none for a process that ended before it looked.
pub fn output(json: &str, scope: Option<&str>) -> String {
    let line = |l: &str| {
        let e: Value = serde_json::from_str(l).ok()?;
        let unit = e.get("_SYSTEMD_USER_UNIT").and_then(Value::as_str);
        let other = scope.is_some()
            && unit != scope
            && unit.is_some_and(|u| u.starts_with("app-reprise-") && u.ends_with(".scope"));
        message(&e).filter(|_| !other)
    };
    let mut lines: Vec<String> = json.lines().filter_map(line).collect();
    lines.reverse();
    lines.join("\n")
}

/// The last `cap` bytes of the stdout of `cmd`, a `journalctl`, from the start of a line. An error
/// is its own words, or empty.
pub fn read(mut cmd: Command, cap: usize, deadline: Duration) -> Result<String, String> {
    let cmd = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut ran = subprocess::run_capped(cmd, deadline, READ_MOST).map_err(|e| {
        log::warn!("journalctl: {e}");
        reprisekit::ioerr::why(&match e {
            subprocess::Error::Spawn(e) | subprocess::Error::Wait(e) => e,
            subprocess::Error::Timeout => std::io::ErrorKind::TimedOut.into(),
            subprocess::Error::TooMuch => std::io::ErrorKind::FileTooLarge.into(),
        })
    })?;
    if !ran.status.success() {
        let err = ran.stderr.trim();
        log::warn!("journalctl: {}: {err}", ran.status);
        return Err(err.to_string());
    }
    if let Some(past) = ran.stdout.len().checked_sub(cap + 1) {
        // One byte before the window stays, to tell whether a line starts right at it.
        let past = ran.stdout.floor_char_boundary(past);
        let line = ran.stdout[past..].find('\n').map_or(ran.stdout.len(), |i| past + i + 1);
        ran.stdout.drain(..line);
    }
    Ok(ran.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_its_time_as_the_list_writes_it_and_its_message() {
        let at = 1_764_219_292_000_000u64;
        let when = crate::listing::date_text((at / 1_000_000) as i64, false);
        let json = [
            format!(r#"{{"__REALTIME_TIMESTAMP":"{at}","MESSAGE":"Starting hg test..."}}"#),
            format!(r#"{{"__REALTIME_TIMESTAMP":"{at}","MESSAGE":[104,105,255]}}"#),
            format!(r#"{{"__REALTIME_TIMESTAMP":"{at}","MESSAGE":null}}"#),
            format!(r#"{{"__REALTIME_TIMESTAMP":"{at}","MESSAGE":"sent 4 files\n"}}"#),
            "not json".to_string(),
        ]
        .join("\n");
        assert_eq!(
            lines(&json, false),
            format!("{when} Starting hg test...\n{when} hi\u{fffd}\n{when} sent 4 files")
        );
    }
    #[test]
    fn a_programs_output_leaves_out_another_start_and_keeps_a_line_with_no_unit() {
        let json = [
            r#"{"MESSAGE":"no display"}"#,
            r#"{"MESSAGE":"theirs","_SYSTEMD_USER_UNIT":"app-reprise-tool-2.scope"}"#,
            r#"{"MESSAGE":[27,91,109],"_SYSTEMD_USER_UNIT":"app-flatpak-tool-3.scope"}"#,
            r#"{"MESSAGE":"starting","_SYSTEMD_USER_UNIT":"app-reprise-tool-1.scope"}"#,
            r#"{"MESSAGE":"cut of"#,
        ]
        .join("\n");
        assert_eq!(
            output(&json, Some("app-reprise-tool-1.scope")),
            "starting\n\u{1b}[m\nno display"
        );
        assert!(output(&json, None).contains("theirs"));
    }

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    }

    #[test]
    fn a_command_s_output_is_capped_and_a_slow_one_killed() {
        let second = Duration::from_secs(10);
        assert_eq!(read(sh("printf one"), 1024, second), Ok("one".into()));
        assert_eq!(
            read(sh("seq 1 100000"), 20, second),
            Ok("99998\n99999\n100000\n".into()),
            "past the cap the newest lines stay, from a line's start"
        );
        assert_eq!(read(sh("echo bad >&2; exit 3"), 1024, second), Err("bad".into()));
        assert_eq!(read(sh("kill -9 $$"), 1024, second), Err(String::new()));
        assert_eq!(
            read(sh("sleep 30"), 1024, Duration::from_millis(100)),
            Err(reprisekit::ioerr::why(&std::io::ErrorKind::TimedOut.into()))
        );
        assert_eq!(
            read(Command::new("/nonexistent/journalctl"), 1024, second),
            Err(reprisekit::ioerr::why(&std::io::ErrorKind::NotFound.into()))
        );
    }
}
