//! The profiles seen shared with another user ([`crate::model::Expected::shared`]), kept in the
//! state folder ([`statefile`]) as `netagent-shared-<machine id>`, one uuid per line, so an agent
//! that starts after a change made such a profile the user's alone still keeps only typed values
//! in its saves. Each session of the user on this computer shares the file. A mark costs only "a
//! key edited outside Network Connections isn't kept", so a uuid goes only once NetworkManager no
//! longer has its profile.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::statefile::{Folder, StateFile};

/// This computer's marks in `folder`, for its id `machine`.
pub fn file(folder: &Arc<Folder>, machine: &str) -> StateFile {
    folder.file(&format!("netagent-shared-{machine}"))
}

/// The marks file without a machine id, which agents on every computer sharing the home wrote:
/// read at start, never written.
pub fn unkeyed(folder: &Arc<Folder>) -> StateFile {
    folder.file("netagent-shared")
}

/// A uuid that can be written as a line.
fn writable(uuid: &str) -> bool {
    !uuid.is_empty()
        && uuid.len() <= crate::model::UUID_MAX
        && uuid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn parse(text: &str) -> Vec<&str> {
    text.lines().filter(|l| writable(l)).collect()
}

/// Every mark in `file`. Lines that aren't a uuid are skipped.
pub fn load(file: &StateFile) -> std::io::Result<Vec<String>> {
    let text = file.read().known()?;
    Ok(parse(&text).into_iter().map(str::to_owned).collect())
}

/// Marks `add` and drops the marks of `gone` in `file`, in one write.
pub fn write(file: &StateFile, add: &[String], gone: &[String]) -> std::io::Result<()> {
    let (add, unwritable): (Vec<&String>, Vec<&String>) = add.iter().partition(|u| writable(u));
    for uuid in unwritable {
        log::warn!("{uuid:?}: the shared profile stays marked only until the agent stops");
    }
    file.rewrite(|text| {
        let mut all = parse(text);
        all.retain(|u| !gone.iter().any(|g| g == u));
        for uuid in add {
            if !all.contains(&uuid.as_str()) {
                all.push(uuid);
            }
        }
        all.iter().map(|u| format!("{u}\n")).collect()
    })
}

/// How long the [`Writer`] waits before it tries a failed write again, doubling up to
/// [`RETRY_MAX`].
const RETRY_FIRST: Duration = Duration::from_millis(500);
const RETRY_MAX: Duration = Duration::from_secs(30);

/// Writes marks to a file on a thread of its own, one write at a time: the changes queued while
/// a write runs go into the next one together, and a write that failed is tried again with them.
#[derive(Clone)]
pub struct Writer {
    queue: Arc<Mutex<Queue>>,
}

/// Where a [`Writer`] writes.
enum Target {
    /// Not known yet ([`Writer::open`]): changes wait.
    Pending,
    File(StateFile),
    /// Nowhere: changes are dropped.
    Off,
}

struct Queue {
    add: BTreeSet<String>,
    gone: BTreeSet<String>,
    /// One per call whose changes aren't written yet; each closes once they are.
    waiting: Vec<async_channel::Sender<()>>,
    target: Target,
    writing: bool,
}

impl Queue {
    fn idle(&self) -> bool {
        self.add.is_empty() && self.gone.is_empty()
    }
}

/// A receiver that is already closed.
fn closed() -> async_channel::Receiver<()> {
    async_channel::bounded(1).1
}

impl Writer {
    /// A writer whose file comes later ([`Writer::open`]).
    pub fn pending() -> Writer {
        Writer {
            queue: Arc::new(Mutex::new(Queue {
                add: BTreeSet::new(),
                gone: BTreeSet::new(),
                waiting: Vec::new(),
                target: Target::Pending,
                writing: false,
            })),
        }
    }

    /// A writer to `file`.
    #[cfg(test)]
    pub fn new(file: StateFile) -> Writer {
        let w = Writer::pending();
        w.open(Some(file));
        w
    }

    /// Whether this writes to a file now ([`Writer::open`]).
    pub fn has_file(&self) -> bool {
        matches!(self.lock().target, Target::File(_))
    }

    /// The file this writes to.
    #[cfg(test)]
    pub fn file(&self) -> StateFile {
        match &self.lock().target {
            Target::File(file) => file.clone(),
            _ => panic!("the writer has no file"),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes to `file` from now on, the changes queued so far first; None drops them and every
    /// later one.
    pub fn open(&self, file: Option<StateFile>) {
        let mut q = self.lock();
        q.target = match file {
            Some(file) => Target::File(file),
            None => Target::Off,
        };
        self.start(&mut q);
    }

    /// Queues `uuids` to be marked; the receiver closes once they are written.
    pub fn queue(&self, uuids: impl IntoIterator<Item = String>) -> async_channel::Receiver<()> {
        self.change(|q| {
            for uuid in uuids {
                q.gone.remove(&uuid);
                q.add.insert(uuid);
            }
        })
    }

    /// Queues the marks of `gone` to be dropped; the receiver closes once that is written.
    pub fn remove(&self, gone: &[String]) -> async_channel::Receiver<()> {
        self.change(|q| {
            for uuid in gone {
                q.add.remove(uuid);
                q.gone.insert(uuid.clone());
            }
        })
    }

    fn change(&self, f: impl FnOnce(&mut Queue)) -> async_channel::Receiver<()> {
        let mut q = self.lock();
        f(&mut q);
        if q.idle() {
            return closed();
        }
        let (tx, rx) = async_channel::bounded(1);
        q.waiting.push(tx);
        self.start(&mut q);
        rx
    }

    fn start(&self, q: &mut Queue) {
        if let Target::Off = q.target {
            q.add.clear();
            q.gone.clear();
            q.waiting.clear();
        }
        if q.writing || q.idle() || !matches!(q.target, Target::File(_)) {
            return;
        }
        q.writing = true;
        let w = self.clone();
        blocking::unblock(move || w.drain()).detach();
    }

    fn drain(&self) {
        /// Lets a later change start the writing again should a write panic.
        struct Draining<'a>(&'a Writer);
        impl Drop for Draining<'_> {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    self.0.lock().writing = false;
                }
            }
        }
        let _draining = Draining(self);
        let mut pause = RETRY_FIRST;
        loop {
            let (file, add, gone, waiting) = {
                let mut q = self.lock();
                let file = match &q.target {
                    Target::File(file) if !q.idle() => file.clone(),
                    _ => {
                        q.writing = false;
                        return;
                    }
                };
                let add: Vec<String> = std::mem::take(&mut q.add).into_iter().collect();
                let gone: Vec<String> = std::mem::take(&mut q.gone).into_iter().collect();
                (file, add, gone, std::mem::take(&mut q.waiting))
            };
            match write(&file, &add, &gone) {
                Ok(()) => {
                    drop(waiting);
                    pause = RETRY_FIRST;
                    continue;
                }
                Err(e) if pause == RETRY_FIRST => {
                    log::warn!("{file}: cannot write the shared-profile marks ({e}); trying again");
                }
                Err(_) => {}
            }
            {
                // A change queued since the failed write is newer and stands.
                let mut q = self.lock();
                for uuid in add {
                    if !q.gone.contains(&uuid) {
                        q.add.insert(uuid);
                    }
                }
                for uuid in gone {
                    if !q.add.contains(&uuid) {
                        q.gone.insert(uuid);
                    }
                }
                q.waiting.extend(waiting);
            }
            std::thread::sleep(pause);
            pause = (pause * 2).min(RETRY_MAX);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::statefile;

    fn uuids(u: &[&str]) -> Vec<String> {
        u.iter().map(|u| (*u).to_owned()).collect()
    }

    #[test]
    fn a_mark_is_kept_once_and_dropped_only_for_the_profiles_gone() {
        let file = statefile::scratch("shared-marks", "netagent-shared");
        assert!(write(&file, &uuids(&["u-1"]), &[]).is_ok());
        assert!(write(&file, &uuids(&["u-2", "u-1"]), &[]).is_ok());
        assert_eq!(load(&file).unwrap(), ["u-1", "u-2"]);
        assert!(write(&file, &[], &uuids(&["u-1", "u-9"])).is_ok());
        assert_eq!(load(&file).unwrap(), ["u-2"]);
    }

    #[test]
    fn the_marks_are_the_users_alone_and_a_line_that_isnt_a_uuid_is_skipped() {
        let file = statefile::scratch("shared-private", "netagent-shared");
        assert!(write(&file, &uuids(&["u 1", "u-1"]), &[]).is_ok());
        assert_eq!(
            load(&file).unwrap(),
            ["u-1"],
            "a uuid with a space is never written"
        );
        let dir =
            std::env::temp_dir().join(format!("netagent-{}-shared-private", std::process::id()));
        std::fs::write(dir.join("netagent-shared"), "u-1\n../x\n\nu-2\n").unwrap();
        assert_eq!(load(&file).unwrap(), ["u-1", "u-2"]);
    }

    #[test]
    fn two_computers_keep_each_others_marks() {
        let dir =
            std::env::temp_dir().join(format!("netagent-{}-shared-machines", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = statefile::Folder::open(&dir).known().unwrap();
        let (x, y) = (file(&folder, "aaaa"), file(&folder, "bbbb"));
        write(&x, &uuids(&["u-x"]), &[]).unwrap();
        write(&y, &uuids(&["u-y"]), &[]).unwrap();
        write(&x, &[], &uuids(&["u-x", "u-y"])).unwrap();
        assert_eq!(load(&x).unwrap(), [] as [String; 0]);
        assert_eq!(load(&y).unwrap(), ["u-y"], "x's prune leaves y's marks");
    }

    #[test]
    fn marks_queued_together_take_one_write_and_those_queued_during_a_write_the_next() {
        let file = statefile::scratch("shared-writer", "netagent-shared");
        let w = Writer::new(file.clone());
        let _ = w.queue(uuids(&["u-1", "u-2", "u-3"])).recv_blocking();
        assert_eq!(file.writes(), 1);
        let held = file.lock().unwrap();
        let first = w.queue(uuids(&["u-4"]));
        reprisebus::testbus::until("the writer takes u-4", || w.lock().idle());
        let later = [w.queue(uuids(&["u-5"])), w.queue(uuids(&["u-6"]))];
        drop(held);
        for done in std::iter::once(first).chain(later) {
            assert!(done.recv_blocking().is_err());
        }
        let all = load(&file).unwrap();
        assert_eq!(all, ["u-1", "u-2", "u-3", "u-4", "u-5", "u-6"]);
        // u-4's write lands, or times out on the held lock and goes again with u-5 and u-6.
        assert!(file.writes() <= 3, "u-5 and u-6 went in one write");
    }

    #[test]
    fn a_failed_write_goes_again_without_another_change() {
        let file = statefile::scratch("shared-retry", "netagent-shared");
        let w = Writer::new(file.clone());
        let held = file.lock().unwrap();
        let done = w.queue(uuids(&["u-1"]));
        reprisebus::testbus::until("the writer takes u-1", || w.lock().idle());
        reprisebus::testbus::until("its write fails and u-1 waits again", || !w.lock().idle());
        drop(held);
        assert!(done.recv_blocking().is_err(), "closed once written");
        assert_eq!(load(&file).unwrap(), ["u-1"]);
    }

    #[test]
    fn changes_queued_before_the_file_is_known_are_written_to_it() {
        let file = statefile::scratch("shared-pending", "netagent-shared");
        write(&file, &uuids(&["u-old"]), &[]).unwrap();
        let w = Writer::pending();
        let done = w.queue(uuids(&["u-new"]));
        w.open(Some(file.clone()));
        assert!(done.recv_blocking().is_err());
        assert_eq!(
            load(&file).unwrap(),
            ["u-old", "u-new"],
            "merged with what was there"
        );
        let off = Writer::pending();
        let dropped = off.queue(uuids(&["u-x"]));
        off.open(None);
        assert!(dropped.recv_blocking().is_err());
    }
}
