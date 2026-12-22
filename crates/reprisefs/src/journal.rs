//! A unit's last journal lines as Scheduled Tasks' View Output and Task Manager's Open Log show
//! them: each entry as its time in the file lists' form and its message.

use serde_json::Value;

/// The `journalctl` options that write what [`lines`] reads: one JSON object an entry, holding its
/// message and time. Without `--all` the JSON output writes a field over 4096 bytes as null.
pub const JSON_ARGS: [&str; 3] = ["--all", "--output=json", "--output-fields=MESSAGE"];

/// [`JSON_ARGS`] for [`output`], which also reads the unit an entry came from.
pub const OUTPUT_ARGS: [&str; 3] = [
    "--all",
    "--output=json",
    "--output-fields=MESSAGE,_SYSTEMD_USER_UNIT",
];

/// Entry `e`'s message; None for one with no text.
fn message(e: &Value) -> Option<String> {
    Some(match e.get("MESSAGE")? {
        Value::String(s) => s.clone(),
        // The journal writes a message that is not UTF-8 as its bytes.
        Value::Array(bytes) => {
            let bytes: Vec<u8> = bytes
                .iter()
                .filter_map(Value::as_u64)
                .map(|b| b as u8)
                .collect();
            String::from_utf8_lossy(&bytes).into_owned()
        }
        _ => return None,
    })
}

/// The journal's entries, one JSON object a line, as `time message` lines: the time as
/// [`crate::listing::date_text`] writes one, without the `name[pid]:` the journal puts before a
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
}
