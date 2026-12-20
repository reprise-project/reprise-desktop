//! The file dialog child's contract (`reprise-portal --file`): the [`Input`] it reads as TOML on
//! stdin and the [`Output`] it prints as TOML on stdout when it closes. The portal's FileChooser,
//! the compositor's Browse... buttons and Save as PDF start it.

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::process::Child;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Open,
    Save,
    SaveFiles,
}

/// A Files of type pattern: a glob on the name, a MIME type, or the execute bit.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum Pattern {
    Glob(String),
    Mime(String),
    /// A file with an execute bit (`listing::Item::exec`); no FileChooser call can send it.
    Exec,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Filter {
    pub label: String,
    pub patterns: Vec<Pattern>,
}

/// A caller's extra question: a check box when it has no options, else a combo box.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub options: Vec<(String, String)>,
    pub initial: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Input {
    pub parent: Option<String>,
    pub modal: bool,
    /// Always set; an `Option` only so `Input` has a `Default`.
    pub kind: Option<Kind>,
    pub folder_mode: bool,
    pub multiple: bool,
    pub title: String,
    pub accept_label: String,
    pub filters: Vec<Filter>,
    pub filter: usize,
    /// The folder the caller asked to start in; empty opens where the app's last dialog was
    /// confirmed.
    pub start: Vec<u8>,
    /// The requesting app's id, empty when unknown: what the dialog keeps its folder and view
    /// under.
    pub app_id: String,
    pub name: String,
    /// `name`'s real bytes, when it is not UTF-8.
    pub name_raw: Option<Vec<u8>>,
    /// SaveFiles' names, as bytes with their trailing NUL.
    pub files: Vec<Vec<u8>>,
    pub choices: Vec<Choice>,
    /// Every file with an execute bit wears the program icon (`application-x-executable`).
    pub exec_icon: bool,
}

/// What the dialog child answers. The default (nothing picked) is a cancel.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Output {
    pub paths: Vec<Vec<u8>>,
    pub filter: Option<usize>,
    pub choices: Vec<(String, String)>,
}

/// How the file dialog child closed.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// Something was picked: `paths` is not empty.
    Picked(Output),
    Cancelled,
    /// The child failed, was killed or could not be talked to: why, for the log.
    Failed(String),
}

/// Hands `input` to `child`, spawned with piped stdin and stdout, and reads its answer. Blocks
/// until the child exits, and reaps it.
pub fn exchange(child: &mut Child, input: &Input) -> Answer {
    let text = match toml::to_string(input) {
        Ok(t) => t,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Answer::Failed(format!("input: {e}"));
        }
    };
    let wrote = match child.stdin.take() {
        Some(mut stdin) => stdin.write_all(text.as_bytes()),
        None => Err(std::io::ErrorKind::BrokenPipe.into()),
    };
    let mut answer = String::new();
    let read = match child.stdout.take() {
        Some(mut out) => out.read_to_string(&mut answer).map(drop),
        None => Err(std::io::ErrorKind::BrokenPipe.into()),
    };
    match child.wait() {
        Ok(status) if !status.success() => return Answer::Failed(status.to_string()),
        Ok(_) => {}
        Err(e) => return Answer::Failed(e.to_string()),
    }
    if let Err(e) = wrote {
        return Answer::Failed(format!("writing the input: {e}"));
    }
    if let Err(e) = read {
        return Answer::Failed(format!("reading the answer: {e}"));
    }
    if answer.trim().is_empty() {
        return Answer::Cancelled;
    }
    match toml::from_str::<Output>(&answer) {
        Ok(out) if out.paths.is_empty() => Answer::Cancelled,
        Ok(out) => Answer::Picked(out),
        Err(e) => Answer::Failed(format!("answer: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    fn run(script: &str, answer: &str) -> Answer {
        let mut child = Command::new("sh")
            .args(["-c", script, "sh", answer])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("sh starts");
        exchange(&mut child, &Input::default())
    }

    #[test]
    fn an_answer_printed_on_a_clean_exit_is_a_pick() {
        let out = Output {
            paths: vec![b"/tmp/a.pdf".to_vec()],
            filter: Some(1),
            choices: vec![],
        };
        let text = toml::to_string(&out).unwrap();
        assert_eq!(
            run("cat >/dev/null; printf %s \"$1\"", &text),
            Answer::Picked(out)
        );
    }

    #[test]
    fn a_clean_exit_with_nothing_picked_is_a_cancel() {
        assert_eq!(run("cat >/dev/null", ""), Answer::Cancelled);
        let none = toml::to_string(&Output::default()).unwrap();
        assert_eq!(
            run("cat >/dev/null; printf %s \"$1\"", &none),
            Answer::Cancelled
        );
    }

    #[test]
    fn a_failed_or_killed_child_is_a_failure_not_a_cancel() {
        assert!(matches!(
            run("cat >/dev/null; exit 3", ""),
            Answer::Failed(_)
        ));
        assert!(matches!(run("kill -9 $$", ""), Answer::Failed(_)));
    }
}
