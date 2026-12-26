//! View Output: the journal's last lines for a task's service.

use repriseapp::logsheet::LogSheet;
use reprisefs::subprocess;
use reprisekit::tr;
use std::process::{Command, Stdio};
use std::time::Duration;

pub const LINES: u32 = 200;
const LIMIT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub service: String,
    /// The invocation ID of the one run shown; None for the service's latest lines.
    pub run: Option<String>,
}

impl Source {
    /// An empty `run` is the service's latest lines.
    pub fn new(service: &str, run: &str) -> Source {
        Source { service: service.into(), run: (!run.is_empty()).then(|| run.into()) }
    }

    /// The service's own lines and the manager's about it.
    fn filter(&self) -> Vec<String> {
        let mut args = vec![format!("--user-unit={}", self.service)];
        if let Some(run) = &self.run {
            // The first field is on the run's own lines, the second on the manager's.
            args.push(format!("_SYSTEMD_INVOCATION_ID={run}"));
            args.push("+".into());
            args.push(format!("USER_INVOCATION_ID={run}"));
        }
        args
    }
}

pub struct Output {
    pub source: Source,
    pub sheet: LogSheet,
}

impl Output {
    pub fn new(source: Source, name: &str, is_12h: bool) -> Output {
        let title = tr!("output-title", name = name);
        let sheet = LogSheet::new(title, &tr!("output-refresh"), tr!("output-reading"), is_12h);
        Output { source, sheet }
    }

    pub fn show(&mut self, read: Result<String, String>) {
        let read = read.map_err(|why| tr!("output-unread", why = why));
        self.sheet.show(read, &tr!("output-none"));
    }
}

/// The entries as `journalctl --output=json` writes them.
pub fn journal(source: &Source) -> Result<String, String> {
    let mut journalctl = Command::new("journalctl");
    journalctl.args(source.filter()).arg(format!("--lines={LINES}"));
    journalctl.args(reprisefs::journal::JSON_ARGS).args(["--no-pager", "--quiet"]);
    printed(&mut journalctl, LIMIT)
}

fn printed(cmd: &mut Command, limit: Duration) -> Result<String, String> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let out = subprocess::run(cmd, limit).map_err(|e| match e {
        subprocess::Error::Timeout => tr!("output-slow", seconds = limit.as_secs() as i64),
        e => e.to_string(),
    })?;
    match out.stderr.trim() {
        _ if out.status.success() => Ok(out.stdout),
        "" => Err(out.status.to_string()),
        why => Err(why.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_answers_says_why_not_or_is_cut_off() {
        let sh = |script: &str, limit| printed(Command::new("sh").args(["-c", script]), limit);
        assert_eq!(sh("echo lines", LIMIT), Ok("lines\n".into()));
        assert_eq!(sh("echo why >&2; exit 1", LIMIT), Err("why".into()));
        assert_eq!(sh("exit 1", LIMIT), Err("exit status: 1".into()));
        let slow = sh("sleep 20", Duration::from_millis(50));
        assert_eq!(slow, Err("no answer in 0 s".into()));
    }

    #[test]
    fn a_runs_output_leaves_out_the_services_other_runs() {
        let latest = Source::new("backup.service", "");
        assert_eq!(latest.filter(), ["--user-unit=backup.service"]);
        let run = "8ad5d81b5f154701a47dc7732deb907d";
        assert_eq!(
            Source::new("backup.service", run).filter(),
            [
                "--user-unit=backup.service",
                "_SYSTEMD_INVOCATION_ID=8ad5d81b5f154701a47dc7732deb907d",
                "+",
                "USER_INVOCATION_ID=8ad5d81b5f154701a47dc7732deb907d",
            ]
        );
    }
}
