//! The file dialog child's contract (`reprise-portal --file`): the [`Input`] it reads as TOML on
//! stdin and the [`Output`] it prints as TOML on stdout when it closes. The portal's FileChooser,
//! the compositor's Browse... buttons and Save as PDF start it.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::process::Child;

/// Follows the answer on the child's stdout. The pipe's own end can come long after the child's
/// exit: a thread blocked on a mount that does not answer holds it open.
pub const END: u8 = 0;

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
    /// Empty opens where the app's last dialog was confirmed.
    pub start: Vec<u8>,
    /// Empty when unknown. The dialog keeps its folder and view under it.
    pub app_id: String,
    pub name: String,
    /// `name`'s real bytes, when it is not UTF-8.
    pub name_raw: Option<Vec<u8>>,
    /// SaveFiles' names, as bytes with their trailing NUL.
    pub files: Vec<Vec<u8>>,
    pub choices: Vec<Choice>,
    /// Said in a box over the dialog as it opens; empty for none.
    pub refused: String,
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

#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// Something was picked: `paths` is not empty.
    Picked(Output),
    Cancelled,
    /// The child failed, was killed or could not be talked to: why, for the log.
    Failed(String),
}

/// `child` was spawned with piped stdin and stdout. Blocks until it answers, or ends without.
pub fn exchange(mut child: Child, input: &Input) -> Answer {
    let text = toml::to_string(input).expect("strings, numbers and lists");
    // A child that did not take its input gives no answer.
    let _ = child.stdin.take().expect("piped").write_all(text.as_bytes());
    let mut answer = Vec::new();
    let _ = BufReader::new(child.stdout.take().expect("piped")).read_until(END, &mut answer);
    if answer.pop() != Some(END) {
        return Answer::Failed(format!("no answer: {:?}", child.wait()));
    }
    crate::subprocess::reap(child);
    match toml::from_slice::<Output>(&answer) {
        Ok(out) if out.paths.is_empty() => Answer::Cancelled,
        Ok(out) => Answer::Picked(out),
        Err(e) => Answer::Failed(format!("answer: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    /// `script`'s answer, its `$1` being `out` as the child prints it.
    fn run(script: &str, out: &Output) -> Answer {
        let mut c = Command::new("sh");
        c.args(["-c", script, "sh", &toml::to_string(out).unwrap()]);
        crate::subprocess::die_with_thread(&mut c);
        let child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("sh starts");
        exchange(child, &Input::default())
    }

    #[test]
    fn the_answer_counts_once_it_is_whole_and_waits_for_no_exit() {
        let none = Output::default();
        let out = Output { paths: vec![b"/tmp/a.pdf".to_vec()], filter: Some(1), choices: vec![] };
        let hangs = "cat >/dev/null; printf '%s\\0' \"$1\"; exec sleep 60";
        let start = Instant::now();
        assert_eq!(run(hangs, &out), Answer::Picked(out.clone()));
        assert_eq!(run(hangs, &none), Answer::Cancelled);
        assert!(start.elapsed() < Duration::from_secs(60));
        for script in ["printf %s \"$1\"", "printf %s \"$1\"; kill -9 $$", "exit 3"] {
            assert!(matches!(run(script, &out), Answer::Failed(_)), "{script}");
        }
    }
}
