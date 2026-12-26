//! A task's last run once the user manager forgot it, as at log off: from the file that the service
//! of a task New Task made leaves after each run ([`keep`]). A power cut ends a run before its file.

use crate::model::{Run, Task};
use crate::units;
use std::io;
use std::path::{Path, PathBuf};

/// The `CLD_*` code systemd words as `how`; 0 for none, when the program never started.
fn exit_code(how: &str) -> i32 {
    match how {
        "" => 0,
        "exited" => libc::CLD_EXITED,
        "dumped" => libc::CLD_DUMPED,
        _ => libc::CLD_KILLED,
    }
}

/// `status` is a signal's name when one ended the run.
pub fn ended(at: u64, result: &str, code: &str, status: &str) -> Run {
    Run {
        at,
        result: result.into(),
        exit_code: exit_code(code),
        exit_status: status.parse().unwrap_or(0),
    }
}

pub fn folder() -> Option<PathBuf> {
    Some(reprisexdg::state_home()?.join("reprise/schedtasks"))
}

/// None for a service New Task did not make.
fn file(dir: &Path, service: &str) -> Option<PathBuf> {
    let stem = service.strip_suffix(".service")?;
    units::is_our_stem(stem).then(|| dir.join(format!("{stem}.last")))
}

pub fn keep(dir: &Path, service: &str, run: &Run) -> io::Result<()> {
    let Some(file) = file(dir, service) else {
        return Ok(());
    };
    std::fs::create_dir_all(dir)?;
    reprisefs::ops::write_atomic(&file, serde_json::to_string(run)?.as_bytes())
}

fn kept(dir: &Path, service: &str) -> Option<Run> {
    serde_json::from_str(&std::fs::read_to_string(file(dir, service)?).ok()?).ok()
}

pub fn forget(dir: &Path, service: &str) {
    if let Some(file) = file(dir, service)
        && let Err(e) = std::fs::remove_file(&file)
        && e.kind() != io::ErrorKind::NotFound
    {
        log::warn!("{} stays: {e}", file.display());
    }
}

/// Gives each task whose run the manager forgot the one in its file.
pub fn recall(dir: &Path, tasks: &mut [Task]) {
    for t in tasks.iter_mut().filter(|t| t.run_forgotten()) {
        if let Some(run) = kept(dir, &t.service) {
            t.keep_run(&run);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u64 = 1_000_000;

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
            let read = Run { at: 100 * S, result: word.into(), exit_code, exit_status };
            assert_eq!(run, read);
            keep(&dir, service, &run).unwrap();
            assert_eq!(kept(&dir, service), Some(run));
        }
        keep(&dir, "app-firefox.service", &Run::default()).unwrap();
        forget(&dir, service);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[test]
    fn a_task_shows_the_run_in_its_file_only_when_the_manager_knows_no_later_one() {
        let dir = tempfile::tempdir().unwrap();
        let failed = |at| ended(at * S, "exit-code", "exited", "23");
        let task = |service: &str| Task {
            service: service.into(),
            service_state: "inactive".into(),
            result: "success".into(),
            ..Task::default()
        };
        let forgot = task("reprise-task-a.service");
        let ran = Task { last: Some(200 * S), exit_code: libc::CLD_EXITED, ..forgot.clone() };
        let running = Task { service_state: "activating".into(), ..forgot.clone() };
        for service in ["reprise-task-a.service", "backup.service"] {
            keep(dir.path(), service, &failed(100)).unwrap();
        }
        for (what, mut t, shown) in [
            ("after a log off", forgot, Some(failed(100))),
            ("the manager has the end of a later run", ran.clone(), ran.run()),
            ("a run in progress", running, None),
            ("no run yet", task("reprise-task-b.service"), None),
            ("made elsewhere", task("backup.service"), None),
        ] {
            recall(dir.path(), std::slice::from_mut(&mut t));
            assert_eq!(t.run(), shown, "{what}");
        }
    }
}
