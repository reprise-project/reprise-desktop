//! View Output: the journal's last lines for a task's service, newest at the bottom.

use reprisefs::subprocess;
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::multiedit::{MultiEdit, Pos};
use reprisekit::raster::Rect;
use reprisekit::tr;
use std::process::{Command, Stdio};
use std::time::Duration;

pub const CLIENT: (i32, i32) = (600, 400);
pub const LINES: u32 = 200;
const LIMIT: Duration = Duration::from_secs(10);

const MARGIN: i32 = 8;
pub const TEXT: &str = "text";
pub const REFRESH: &str = "refresh";
pub const CLOSE: &str = "close";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub service: String,
    /// The invocation ID of the one run shown; None for the service's latest lines.
    pub run: Option<String>,
}

impl Source {
    /// An empty `run` is the service's latest lines.
    pub fn new(service: &str, run: &str) -> Source {
        Source {
            service: service.into(),
            run: (!run.is_empty()).then(|| run.into()),
        }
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
    name: String,
    is_12h: bool,
    pub form: Form,
    reading: bool,
}

pub enum Outcome {
    None,
    Redraw,
    Refresh,
    Close,
}

impl Output {
    pub fn new(source: Source, name: &str, is_12h: bool) -> Output {
        let by = CLIENT.1 - MARGIN - BUTTON_H;
        let memo = Rect::new(MARGIN, MARGIN, CLIENT.0 - 2 * MARGIN, by - 2 * MARGIN);
        let refresh_x = CLIENT.0 - MARGIN - 2 * BUTTON_W - 6;
        let items = vec![
            Item::memo(TEXT, memo, "", true).read_only(),
            Item::button_at(
                REFRESH,
                refresh_x,
                by,
                BUTTON_W,
                &tr!("output-refresh"),
                true,
            ),
            Item::button(
                CLOSE,
                Rect::new(CLIENT.0 - MARGIN - BUTTON_W, by, BUTTON_W, BUTTON_H),
                &tr!("output-close"),
                true,
                true,
            ),
        ];
        let mut o = Output {
            source,
            name: name.into(),
            is_12h,
            form: Form::new(items),
            reading: false,
        };
        o.read();
        o
    }

    fn read(&mut self) {
        self.reading = true;
        self.put(&tr!("output-reading"));
    }

    pub fn title(&self) -> String {
        tr!("output-title", name = self.name.as_str())
    }

    pub fn show(&mut self, read: Result<String, String>) {
        self.reading = false;
        let text = match read.map(|json| reprisefs::journal::lines(&json, self.is_12h)) {
            Ok(t) if t.trim().is_empty() => tr!("output-none"),
            Ok(t) => t.trim_end().to_string(),
            Err(why) => tr!("output-unread", why = why),
        };
        self.put(&text);
    }

    pub(crate) fn put(&mut self, text: &str) {
        if let Some(Control::Memo(m)) = self.form.item_mut(TEXT).map(|i| &mut i.control) {
            m.edit = MultiEdit::new(text);
            m.edit.set_read_only(true);
            m.edit.place(
                Pos {
                    line: usize::MAX,
                    col: 0,
                },
                false,
            );
        }
    }

    #[cfg(test)]
    pub fn text(&self) -> String {
        match self.form.item(TEXT).map(|i| &i.control) {
            Some(Control::Memo(m)) => m.edit.text(),
            _ => String::new(),
        }
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Pressed(REFRESH) if self.reading => Outcome::None,
            form::Event::Pressed(REFRESH) => {
                self.read();
                Outcome::Refresh
            }
            form::Event::Pressed(CLOSE) | form::Event::Default | form::Event::Cancel => {
                Outcome::Close
            }
            form::Event::None => Outcome::None,
            _ => Outcome::Redraw,
        }
    }
}

/// The entries as `journalctl --output=json` writes them.
pub fn journal(source: &Source) -> Result<String, String> {
    journalctl(|c| {
        c.args(source.filter())
            .arg(format!("--lines={LINES}"))
            .args(reprisefs::journal::JSON_ARGS)
    })
}

pub fn journalctl(ask: impl FnOnce(&mut Command) -> &mut Command) -> Result<String, String> {
    let mut journalctl = Command::new("journalctl");
    ask(&mut journalctl).args(["--no-pager", "--quiet"]);
    printed(&mut journalctl, LIMIT)
}

fn printed(cmd: &mut Command, limit: Duration) -> Result<String, String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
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
