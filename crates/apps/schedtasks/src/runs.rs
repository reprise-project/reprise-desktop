//! A task's last run once the user manager forgot it, as it does at log off: from the manager's
//! messages in the journal and, for a task New Task made, from a file its service leaves after
//! each run ([`keep`]). The file is there when the journal has dropped the run; the journal has the
//! run a power cut ended before the file.

use crate::model::{Run, Task};
use crate::units::{self, Folders};
use reprisebus::mutex::lock;
use serde_json::Value;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The `MESSAGE_ID`s the manager gives a unit's start and end (systemd's `sd-messages.h`). It
/// writes [`STARTED`] when a oneshot service finished well, when any other service started and
/// when a condition skipped a start.
const STARTING: &str = "7d4958e842da4a758f6c1cdc7b36dcc5";
const STARTED: &str = "39f53479d3a045ac8e11786248231fbf";
const EXITED: &str = "98e322203f7a4ed290d09fe03c09fe15";
const FAILED: &str = "d9b373ed55a64feb8242e02dbe79a49c";

/// More entries than one run writes with those ids, and room for the starts skipped after it.
const LINES: u32 = 100;

/// How many reads of the journal run at once, right after a log on as a rule.
const READERS: usize = 4;

const FIELDS: &str = "--output-fields=MESSAGE,MESSAGE_ID,USER_INVOCATION_ID,UNIT_RESULT,\
                      EXIT_CODE,EXIT_STATUS";

/// The last run of `service` the journal knows, None as well when it cannot be read.
pub fn journal(service: &str) -> Option<Run> {
    // SAFETY: getuid has no failure and touches no memory.
    let uid = unsafe { libc::getuid() };
    let ids = [STARTING, STARTED, EXITED, FAILED].map(|id| format!("MESSAGE_ID={id}"));
    let json = crate::output::journalctl(|c| {
        c.arg(format!("USER_UNIT={service}"))
            .arg(format!("_UID={uid}"))
            .args(&ids)
            .arg(format!("--lines={LINES}"))
            .args(["--reverse", "--all", "--output=json", FIELDS])
    })
    .inspect_err(|e| log::info!("the last run of {service}: {e}"))
    .ok()?;
    last(&json)
}

/// The run the newest entry of `json` (newest first, one JSON object a line) belongs to. Its
/// result stays empty when the journal has its start and no end. A skipped start is no run: its
/// entry has the invocation id of the run before it, or an empty one when this manager never ran
/// the service.
fn last(json: &str) -> Option<Run> {
    let text = |e: &Value, k: &str| e.get(k).and_then(Value::as_str).map(String::from);
    let entries: Vec<Value> = json
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .filter(|e| text(e, "USER_INVOCATION_ID").is_some_and(|id| !id.is_empty()))
        .collect();
    let id = text(entries.first()?, "USER_INVOCATION_ID")?;
    let mut run = Run::default();
    let of_run = |e: &&Value| text(e, "USER_INVOCATION_ID").as_ref() == Some(&id);
    for e in entries.iter().rev().filter(of_run) {
        let at = text(e, "__REALTIME_TIMESTAMP")?.parse().ok()?;
        if run.at == 0 {
            run.at = at;
        }
        match text(e, "MESSAGE_ID")?.as_str() {
            STARTED if run.result.is_empty() => run.result = "success".into(),
            FAILED => run.result = text(e, "UNIT_RESULT").unwrap_or_default(),
            // A "Control process" is an ExecStartPre= or ExecStopPost= command.
            EXITED if text(e, "MESSAGE")?.contains(": Main process exited") => {
                run.exit_code = exit_code(&text(e, "EXIT_CODE")?);
                run.exit_status = text(e, "EXIT_STATUS")?.parse().ok()?;
            }
            _ => {}
        }
    }
    Some(run)
}

/// The `CLD_*` code systemd words as `how`; 0 for none, when the program never started.
fn exit_code(how: &str) -> i32 {
    match how {
        "" => 0,
        "exited" => libc::CLD_EXITED,
        "dumped" => libc::CLD_DUMPED,
        _ => libc::CLD_KILLED,
    }
}

/// The run that started at `at` and ended as `$SERVICE_RESULT`, `$EXIT_CODE` and `$EXIT_STATUS`
/// say, the last a signal's name when one ended it.
pub fn ended(at: u64, result: &str, code: &str, status: &str) -> Run {
    Run {
        at,
        result: result.into(),
        exit_code: exit_code(code),
        exit_status: status.parse().unwrap_or(0),
    }
}

/// Where the last runs' files are, beside the stamps of at-startup tasks.
pub fn folder() -> Option<PathBuf> {
    Some(reprisexdg::state_home()?.join("reprise/schedtasks"))
}

/// The file of `service`'s last run in `dir`; None for a service New Task did not make.
fn file(dir: &Path, service: &str) -> Option<PathBuf> {
    let stem = service.strip_suffix(".service")?;
    units::is_our_stem(stem).then(|| dir.join(format!("{stem}.last")))
}

/// Has `dir` hold `run` as `service`'s last.
pub fn keep(dir: &Path, service: &str, run: &Run) -> io::Result<()> {
    let Some(file) = file(dir, service) else {
        return Ok(());
    };
    std::fs::create_dir_all(dir)?;
    units::put_over(&file, &serde_json::to_string(run)?)
}

fn kept(dir: &Path, service: &str) -> Option<Run> {
    serde_json::from_str(&std::fs::read_to_string(file(dir, service)?).ok()?).ok()
}

/// Drops the run [`keep`] left for `service`, whose task is new or gone.
pub fn forget(dir: &Path, service: &str) {
    if let Some(file) = file(dir, service)
        && let Err(e) = std::fs::remove_file(&file)
        && e.kind() != io::ErrorKind::NotFound
    {
        log::warn!("{} stays: {e}", file.display());
    }
}

/// Gives `found` each of `tasks` whose run the manager forgot, by its timer, once for as long as the
/// timer is listed: `asked` holds the timers read. The run in its file ([`keep`]) comes at once, and
/// `read`'s ([`journal`]) after it if that is later or there is no file. Each has a read of its own,
/// as a task that runs often would push a rare one's run past any line limit, and [`READERS`]
/// threads share them. A run in the journal from before the task was made can be a deleted task's
/// of the same name and stays out.
pub fn recall(
    tasks: &[Task],
    asked: &mut HashSet<String>,
    folders: Option<&Folders>,
    read: impl Fn(&str) -> Option<Run> + Clone + Send + 'static,
    found: impl Fn(String, Option<Run>) + Clone + Send + 'static,
) {
    asked.retain(|a| tasks.iter().any(|t| t.timer == *a));
    let dir = folders.and_then(|f| f.runs.as_deref());
    let forgotten: Vec<(String, String, Option<u64>, Option<Run>)> = tasks
        .iter()
        .filter(|t| t.run_forgotten() && asked.insert(t.timer.clone()))
        .map(|t| {
            let since = folders
                .filter(|_| t.ours)
                .and_then(|f| units::made_at(&f.own, &t.timer));
            let kept = dir.and_then(|d| kept(d, &t.service));
            if kept.is_some() {
                found(t.timer.clone(), kept.clone());
            }
            (t.timer.clone(), t.service.clone(), since, kept)
        })
        .collect();
    let readers = forgotten.len().min(READERS);
    let left = Arc::new(Mutex::new(forgotten.into_iter()));
    for _ in 0..readers {
        let (left, read, found) = (Arc::clone(&left), read.clone(), found.clone());
        crate::systemd::spawn("reprise-schedtasks-runs", move || {
            let next = || lock(&left).next();
            while let Some((timer, service, since, kept)) = next() {
                let logged = read(&service).filter(|r| since.is_none_or(|s| r.at >= s));
                let later = logged.as_ref().map(|r| r.at) > kept.as_ref().map(|r| r.at);
                if later || kept.is_none() {
                    found(timer, logged);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::mpsc::channel;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    const S: u64 = 1_000_000;

    fn entry(at: u64, run: &str, id: &str, rest: &str) -> String {
        format!(
            r#"{{"__REALTIME_TIMESTAMP":"{}","USER_INVOCATION_ID":"{run}","MESSAGE_ID":"{id}"{rest}}}"#,
            at * S
        )
    }

    fn exited(at: u64, run: &str, which: &str, code: &str, status: i32) -> String {
        let rest = format!(
            r#","MESSAGE":"backup.service: {which} process exited, code={code}, status={status}","EXIT_CODE":"{code}","EXIT_STATUS":"{status}""#
        );
        entry(at, run, EXITED, &rest)
    }

    fn failed(at: u64, run: &str, result: &str) -> String {
        entry(at, run, FAILED, &format!(r#","UNIT_RESULT":"{result}""#))
    }

    /// The run in `entries`, given oldest first.
    fn read(entries: &[String]) -> Option<Run> {
        let newest_first: Vec<&str> = entries.iter().rev().map(String::as_str).collect();
        last(&newest_first.join("\n"))
    }

    #[test]
    fn the_journal_gives_the_newest_runs_start_and_result() {
        let run = |at, result: &str, exit_code, exit_status| {
            Some(Run {
                at: at * S,
                result: result.into(),
                exit_code,
                exit_status,
            })
        };
        assert_eq!(read(&[]), None);
        let mut entries = vec![
            entry(100, "a", STARTING, ""),
            exited(105, "a", "Main", "exited", 23),
            failed(105, "a", "exit-code"),
        ];
        assert_eq!(read(&entries), run(100, "exit-code", libc::CLD_EXITED, 23));
        entries.extend([entry(200, "b", STARTING, ""), entry(260, "b", STARTED, "")]);
        assert_eq!(read(&entries), run(200, "success", 0, 0));
        entries.extend([
            entry(300, "c", STARTING, ""),
            exited(301, "c", "Main", "killed", 15),
            exited(302, "c", "Control", "exited", 1),
            failed(302, "c", "signal"),
        ]);
        assert_eq!(read(&entries), run(300, "signal", libc::CLD_KILLED, 15));
        entries.push(entry(400, "d", STARTING, ""));
        assert_eq!(read(&entries), run(400, "", 0, 0), "the power went");
        entries.push(entry(500, "e", STARTED, ""));
        assert_eq!(
            read(&entries),
            run(500, "success", 0, 0),
            "a simple service"
        );
        entries.extend([
            entry(600, "f", STARTING, ""),
            exited(601, "f", "Control", "exited", 1),
            failed(601, "f", "exit-code"),
        ]);
        assert_eq!(
            read(&entries),
            run(600, "exit-code", 0, 0),
            "the program never started"
        );
    }

    #[test]
    fn a_skipped_start_leaves_the_run_before_it_and_its_result() {
        let failed_run = [
            entry(100, "a", STARTING, ""),
            exited(105, "a", "Main", "exited", 23),
            failed(105, "a", "exit-code"),
        ];
        let run = Run {
            at: 100 * S,
            result: "exit-code".into(),
            exit_code: libc::CLD_EXITED,
            exit_status: 23,
        };
        let then = |skip: String| read(&[&failed_run[..], &[skip]].concat());
        assert_eq!(then(entry(200, "a", STARTED, "")), Some(run.clone()));
        assert_eq!(
            then(entry(200, "", STARTED, "")),
            Some(run),
            "skipped after the next log on"
        );
        assert_eq!(read(&[entry(200, "", STARTED, "")]), None, "never ran");
    }

    /// What [`recall`] answers for `tasks`, by timer.
    fn recalled(
        tasks: &[Task],
        asked: &mut HashSet<String>,
        folders: Option<&Folders>,
        read: impl Fn(&str) -> Option<Run> + Clone + Send + 'static,
    ) -> BTreeMap<String, Option<Run>> {
        let (tx, rx) = channel();
        recall(tasks, asked, folders, read, move |timer, run| {
            tx.send((timer, run)).unwrap();
        });
        rx.iter().collect()
    }

    fn at(at: u64) -> Run {
        Run {
            at: at * S,
            ..Run::default()
        }
    }

    #[test]
    fn a_run_the_manager_forgot_is_read_once() {
        let task = |service: &str| Task {
            timer: service.replace(".service", ".timer"),
            service: service.into(),
            timer_state: "active".into(),
            service_state: "inactive".into(),
            result: "success".into(),
            ..Task::default()
        };
        let ran = Task {
            last: Some(200 * S),
            exit_code: libc::CLD_EXITED,
            ..task("ran.service")
        };
        // The trigger of a Persistent= timer outlives the log off, its service's result does not.
        let persistent = Task {
            last: Some(99 * S),
            ..task("persistent.service")
        };
        let tasks = [task("backup.service"), task("new.service"), ran, persistent];
        let read = |service: &str| (service != "new.service").then(|| at(100));
        let mut asked = HashSet::new();
        assert_eq!(
            recalled(&tasks, &mut asked, None, read),
            [
                ("backup.timer".to_string(), Some(at(100))),
                ("new.timer".to_string(), None),
                ("persistent.timer".to_string(), Some(at(100))),
            ]
            .into()
        );
        assert_eq!(
            recalled(&tasks, &mut asked, None, read),
            BTreeMap::new(),
            "asked for already"
        );
        recalled(&tasks[1..], &mut asked, None, read);
        assert_eq!(
            recalled(&tasks, &mut asked, None, read),
            [("backup.timer".to_string(), Some(at(100)))].into(),
            "missing from one list and back"
        );
    }

    #[test]
    fn four_runs_are_read_at_a_time_and_none_is_waited_for() {
        let journal = Arc::new(Mutex::new(()));
        let slow = reprisebus::mutex::lock(&journal);
        let (started, starts) = channel();
        let read = {
            let journal = Arc::clone(&journal);
            move |_: &str| {
                started.send(()).unwrap();
                let _answers = reprisebus::mutex::lock(&journal);
                Some(at(100))
            }
        };
        let (tx, found) = channel();
        let tasks: Vec<Task> = ('a'..='j')
            .map(|c| Task {
                timer: format!("{c}.timer"),
                ..Task::default()
            })
            .collect();
        recall(&tasks, &mut HashSet::new(), None, read, move |timer, _| {
            tx.send(timer).unwrap();
        });
        for _ in 0..READERS {
            let started = starts.recv_timeout(Duration::from_secs(20));
            started.expect("four reads start before any ends");
        }
        assert!(starts.recv_timeout(Duration::from_millis(50)).is_err());
        assert!(found.try_recv().is_err());
        drop(slow);
        let mut found: Vec<String> = found.iter().collect();
        found.sort();
        let all: Vec<&str> = tasks.iter().map(|t| t.timer.as_str()).collect();
        assert_eq!(found, all);
    }

    #[test]
    fn a_kept_run_shows_while_the_journal_gives_no_answer_and_a_later_one_replaces_it() {
        let dir = tempfile::tempdir().unwrap();
        let folders = Folders {
            own: dir.path().into(),
            search: vec![],
            runs: Some(dir.path().into()),
        };
        let tasks: Vec<Task> = (0..READERS + 2)
            .map(|i| Task {
                timer: format!("reprise-task-{i}.timer"),
                service: format!("reprise-task-{i}.service"),
                ..Task::default()
            })
            .collect();
        for t in &tasks {
            keep(dir.path(), &t.service, &at(100)).unwrap();
        }
        let journal = Arc::new(Mutex::new(()));
        let silent = lock(&journal);
        let read = {
            let journal = Arc::clone(&journal);
            move |service: &str| {
                let _answers = lock(&journal);
                Some(at(if service.contains("-0") { 200 } else { 100 }))
            }
        };
        let (tx, found) = channel();
        let asked = &mut HashSet::new();
        recall(&tasks, asked, Some(&folders), read, move |timer, run| {
            tx.send((timer, run)).unwrap();
        });
        let shown = |run: u64| move |t: &Task| (t.timer.clone(), Some(at(run)));
        let at_once: Vec<_> = found.try_iter().collect();
        assert_eq!(at_once, tasks.iter().map(shown(100)).collect::<Vec<_>>());
        drop(silent);
        assert_eq!(found.iter().collect::<Vec<_>>(), [shown(200)(&tasks[0])]);
    }

    #[test]
    fn a_kept_run_reads_back_until_it_is_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("schedtasks");
        let service = "reprise-task-back-up.service";
        assert_eq!(kept(&dir, service), None);
        for (word, code, status, exit_code, exit_status) in [
            ("success", "exited", "0", libc::CLD_EXITED, 0),
            ("exit-code", "exited", "23", libc::CLD_EXITED, 23),
            ("signal", "killed", "TERM", libc::CLD_KILLED, 0),
            ("exit-code", "", "", 0, 0),
        ] {
            let run = ended(100 * S, word, code, status);
            let read = Run {
                at: 100 * S,
                result: word.into(),
                exit_code,
                exit_status,
            };
            assert_eq!(run, read);
            keep(&dir, service, &run).unwrap();
            assert_eq!(kept(&dir, service), Some(run));
        }
        keep(&dir, "app-firefox.service", &at(100)).unwrap();
        forget(&dir, service);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[test]
    fn the_later_of_the_journals_run_and_the_kept_one_shows_and_an_edit_hides_only_the_first() {
        let tmp = tempfile::tempdir().unwrap();
        let folders = Folders {
            own: tmp.path().into(),
            search: vec![],
            runs: Some(tmp.path().join("runs")),
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let ago = |s: u64| now.as_secs() - s;
        // The journal's run, the kept one and the one shown; the service's file is new.
        let cases = [
            ("edited", Some(ago(100)), Some(ago(100)), Some(ago(100))),
            ("dropped", None, Some(ago(900)), Some(ago(900))),
            (
                "cut-off",
                Some(ago(0) + 60),
                Some(ago(900)),
                Some(ago(0) + 60),
            ),
            ("older", Some(ago(100)), None, None),
        ];
        let tasks = cases.map(|(name, _, kept, _)| {
            let service = format!("reprise-task-{name}.service");
            std::fs::write(tmp.path().join(&service), "").unwrap();
            if let Some(s) = kept {
                keep(folders.runs.as_deref().unwrap(), &service, &at(s)).unwrap();
            }
            Task {
                timer: format!("reprise-task-{name}.timer"),
                service,
                ours: true,
                ..Task::default()
            }
        });
        let read = move |service: &str| {
            let name = service.strip_prefix("reprise-task-")?;
            let case = cases
                .iter()
                .find(|c| name.strip_suffix(".service") == Some(c.0));
            Some(at(case?.1?))
        };
        let shown = recalled(&tasks, &mut HashSet::new(), Some(&folders), read);
        for (name, _, _, run) in cases {
            let timer = format!("reprise-task-{name}.timer");
            assert_eq!(shown[&timer], run.map(at), "{name}");
        }
    }

    #[test]
    fn a_task_leaves_only_the_runs_from_before_it_was_made() {
        let dir = tempfile::tempdir().unwrap();
        let wants = dir.path().join("timers.target.wants");
        std::fs::create_dir(&wants).unwrap();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        // When the service's file was written, whether the timer was enabled just now, and a run.
        let cases = [
            ("new", now, true, now - 100),
            ("new-disabled", now, false, now - 100),
            ("enabled-again", now - 200, true, now - 100),
            ("edited", now + 200, true, now + 100),
        ];
        let tasks = cases.map(|(stem, written, enabled, _)| {
            let timer = format!("{stem}.timer");
            let service = format!("{stem}.service");
            let file = std::fs::File::create(dir.path().join(&service)).unwrap();
            let written = UNIX_EPOCH + Duration::from_secs(written);
            file.set_modified(written).unwrap();
            if enabled {
                std::os::unix::fs::symlink(format!("../{timer}"), wants.join(&timer)).unwrap();
            }
            Task {
                timer,
                service,
                ours: true,
                ..Task::default()
            }
        });
        let read = move |service: &str| {
            let mut cases = cases.iter();
            let case = cases.find(|c| service.strip_suffix(".service") == Some(c.0));
            case.map(|c| at(c.3))
        };
        let folders = Folders {
            own: dir.path().into(),
            search: vec![],
            runs: None,
        };
        let found = recalled(&tasks, &mut HashSet::new(), Some(&folders), read);
        let shown = found.into_iter().filter(|(_, run)| run.is_some());
        assert_eq!(
            shown.map(|(timer, _)| timer).collect::<Vec<_>>(),
            ["edited.timer", "enabled-again.timer"]
        );
    }
}
