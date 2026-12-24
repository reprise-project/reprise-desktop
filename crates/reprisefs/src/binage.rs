//! `[recycle_bin] older_than_days`: items deleted longer ago than that are erased from every
//! Recycle Bin, on a thread of their own, at session start and then daily ([`start`]).

use crate::bincap::Policy;
use crate::bindir::{Arrival, BinDir};
use crate::trash::{self, Bins};
use reprisebus::mutex::lock;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

const DAY: Duration = Duration::from_secs(86_400);

/// `deleted` and `now` are epoch seconds. Never while `days` is 0.
pub fn expired(deleted: i64, now: i64, days: u16) -> bool {
    days > 0 && now.saturating_sub(deleted) >= i64::from(days) * DAY.as_secs() as i64
}

/// Returns how many items went. One whose `.trashinfo` has no readable `DeletionDate` stays. No
/// link is followed ([`crate::bindir::BinDir`]).
pub fn purge_in(root: &Path, days: u16, now: i64) -> usize {
    if days == 0 {
        return 0;
    }
    let Ok(bin) = BinDir::open(root) else {
        return 0;
    };
    erase_old(root, &bin, &old_in(&bin, days, now))
}

/// The records in `bin` that [`expired`] at `now`, each with the arrival whose date it was.
fn old_in(bin: &BinDir, days: u16, now: i64) -> Vec<(OsString, Arrival)> {
    let mut old = Vec::new();
    for record in bin.infos() {
        // Read before the date, which is then this arrival's.
        let Ok(arrival) = bin.record_arrival(&record) else {
            continue;
        };
        let body = bin.read_info(&record).unwrap_or_default();
        if trash::deletion_date(&body).is_some_and(|d| expired(d, now, days)) {
            old.push((record, arrival));
        }
    }
    old
}

/// Each item goes only while it still is that arrival. Returns how many went.
fn erase_old(root: &Path, bin: &BinDir, old: &[(OsString, Arrival)]) -> usize {
    let mut count = 0;
    for (record, arrival) in old {
        let Some(name) = trash::item_of(record) else {
            continue;
        };
        if bin.stat(name).is_none() {
            let _ = trash::forget_record(bin, record, arrival);
            continue;
        }
        let files = root.join("files").join(name);
        match trash::erase_counted(&files, Some(arrival), None) {
            Ok(()) => count += 1,
            Err(e) => log::warn!("recycle bin: kept {}: {e}", files.display()),
        }
    }
    count
}

/// The home trash, then each listed drive's, less one that does not answer `within` (a dead mount).
pub fn live_roots(bins: &Bins, within: Duration) -> Vec<PathBuf> {
    let b = bins.clone();
    live_roots_with(bins, |_| within, move |top| b.drive_roots(top))
}

fn live_roots_with(
    bins: &Bins,
    within: impl Fn(&Path) -> Duration,
    probe: impl Fn(&Path) -> Vec<PathBuf> + Clone + Send + 'static,
) -> Vec<PathBuf> {
    let mut out = vec![bins.home.clone()];
    let answered = ask_drives(bins, within, probe).filter_map(|(_, roots)| roots);
    for root in answered.flatten() {
        if !out.contains(&root) {
            out.push(root);
        }
    }
    out
}

/// Whether any Recycle Bin holds something, less those of a drive that does not answer `within`.
pub fn any_items(bins: &Bins, within: Duration) -> bool {
    let full = |b: &Bins, root: &Path| {
        (b.files_of(root)).is_some_and(|files| !crate::places::trash_empty(&files))
    };
    let b = bins.clone();
    let ask = move |top: &Path| b.drive_roots(top).iter().any(|r| full(&b, r));
    full(bins, &bins.home)
        || ask_drives(bins, |_| within, ask).any(|(_, full)| full.unwrap_or(false))
}

/// What `ask` answers for the top of each drive, each asked at once on a thread of its own. None
/// for one that does not answer `within` its time from now (a dead mount).
pub(crate) fn ask_drives<T: Send + 'static>(
    bins: &Bins,
    within: impl Fn(&Path) -> Duration,
    ask: impl Fn(&Path) -> T + Clone + Send + 'static,
) -> impl Iterator<Item = (PathBuf, Option<T>)> {
    let start = Instant::now();
    let tops = bins.mounts.iter().filter(|m| !bins.unlisted.contains(*m));
    let asked: Vec<_> = tops
        .map(|top| {
            let (tx, rx) = mpsc::channel();
            let (ask, t) = (ask.clone(), top.clone());
            // One that cannot start drops `tx`, which reads as no answer.
            let _ = std::thread::Builder::new()
                .name("bin-ask-drive".into())
                .spawn(move || tx.send(ask(&t)));
            (top.clone(), start + within(top), rx)
        })
        .collect();
    asked.into_iter().map(|(top, until, rx)| {
        let answer = rx
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .inspect_err(|_| {
                log::info!("recycle bin: {} is not answering, skipped", top.display());
            });
        (top, answer.ok())
    })
}

pub fn purge(bins: &Bins, now: i64) -> usize {
    let days = bins.policy.older_than_days;
    if days == 0 {
        return 0;
    }
    (live_roots(bins, crate::deadline::ACTION_DEADLINE).iter())
        .map(|root| purge_in(root, days, now))
        .sum()
}

static POKE: std::sync::Mutex<Option<Sender<()>>> = std::sync::Mutex::new(None);

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// When the auto-empty passes: on its first wake, a day after its last pass by the wall clock, and
/// whenever `older_than_days` changed. A wake for any other reason leaves the day alone.
#[derive(Debug, Default)]
struct Schedule {
    /// Epoch seconds of the next daily pass.
    due: i64,
    days: Option<u16>,
}

impl Schedule {
    fn wake(&mut self, now: i64, days: u16) -> bool {
        let changed = self.days.is_some_and(|d| d != days);
        self.days = Some(days);
        // A clock set back must not hold the next pass off for longer than a day.
        self.due = self.due.min(now + DAY_SECS);
        if now >= self.due {
            self.due = now + DAY_SECS;
            return true;
        }
        changed
    }

    /// At most [`CHECK`], since a sleep's clock stops while the machine is suspended. None, until
    /// the settings change, while the days are 0.
    fn wait(&self, now: i64) -> Option<Duration> {
        let left = self.due.saturating_sub(now);
        (self.days != Some(0))
            .then(|| Duration::from_secs(left.clamp(0, CHECK.as_secs() as i64) as u64))
    }
}

/// The pass, if one is due, and how long to sleep after it (None: until the settings change).
/// Settings that can't be read are tried again after [`CHECK`], since nothing tells when they can.
fn wake(schedule: &mut Schedule, now: i64) -> Option<Duration> {
    let policy = Policy::read()
        .map_err(|e| log::warn!("recycle bin: the settings can't be read: {e}"))
        .ok();
    let (Some(bins), Some(policy)) = (Bins::system(), policy) else {
        return Some(CHECK);
    };
    let days = policy.older_than_days;
    if schedule.wake(now, days) {
        let n = purge(&Bins { policy, ..bins }, now);
        if n > 0 {
            log::info!("recycle bin: erased {n} items older than {days} days");
        }
    }
    schedule.wait(now)
}

const DAY_SECS: i64 = DAY.as_secs() as i64;
const CHECK: Duration = Duration::from_secs(3600);

/// The session's auto-empty, on a thread of its own; [`poke`] makes it reread the settings.
pub fn start() {
    let (tx, rx) = mpsc::channel();
    *lock(&POKE) = Some(tx);
    let run = move || {
        let mut schedule = Schedule::default();
        loop {
            let woken = match wake(&mut schedule, now()) {
                Some(wait) => rx.recv_timeout(wait),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            if woken == Err(RecvTimeoutError::Disconnected) {
                return;
            }
        }
    };
    if let Err(e) = std::thread::Builder::new()
        .name("bin-age".into())
        .spawn(run)
    {
        log::warn!("recycle bin: no auto-empty thread: {e}");
    }
}

/// The Recycle Bin settings may have changed: the [`start`]ed thread rereads them.
pub fn poke() {
    if let Some(tx) = lock(&POKE).as_ref() {
        let _ = tx.send(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const NOW: i64 = 1_800_000_000;

    fn item(root: &Path, name: &str, info: &str) -> PathBuf {
        fs::create_dir_all(root.join("files")).unwrap();
        fs::create_dir_all(root.join("info")).unwrap();
        let files = root.join("files").join(name);
        fs::write(&files, name).unwrap();
        fs::write(root.join("info").join(format!("{name}.trashinfo")), info).unwrap();
        files
    }

    fn aged(root: &Path, name: &str, days_ago: i64) -> PathBuf {
        let body = trash::trashinfo(Path::new("/home/u/x"), NOW - days_ago * 86_400);
        item(root, name, &body)
    }

    #[test]
    fn settings_that_cannot_be_read_are_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let _bin = trash::TempBin::at(dir.path());
        let config = dir.path().join("config.toml");
        let mut s = Schedule::default();
        assert_eq!(
            wake(&mut s, NOW),
            None,
            "no file: off until the settings change"
        );
        fs::create_dir(&config).unwrap();
        assert_eq!(wake(&mut s, NOW), Some(CHECK), "a file that can't be read");
        fs::remove_dir(&config).unwrap();
        fs::write(&config, "[recycle_bin]\nolder_than_days = 30\n").unwrap();
        aged(&dir.path().join("Trash"), "old", 31);
        assert_eq!(wake(&mut s, NOW), Some(CHECK));
        assert!(
            !dir.path().join("Trash/files/old").exists(),
            "the next look passes"
        );
    }

    #[test]
    fn the_auto_empty_passes_daily_by_the_wall_clock_and_when_the_days_change() {
        let mut s = Schedule::default();
        assert!(s.wake(NOW, 30), "the first wake passes");
        assert!(!s.wake(NOW + 60, 30), "a reload with the same days");
        assert!(!s.wake(NOW + DAY_SECS - 1, 30), "reloads keep the day");
        assert!(s.wake(NOW + DAY_SECS, 30), "a day after the last pass");
        assert!(s.wake(NOW + DAY_SECS + 5, 7), "the days changed");
        assert!(!s.wake(NOW + DAY_SECS + 9, 7));
        assert!(
            s.wake(NOW + 2 * DAY_SECS, 7),
            "a changed days keeps the day"
        );
        assert_eq!(
            s.wait(NOW + 2 * DAY_SECS),
            Some(CHECK),
            "a sleep stops in a suspend"
        );
        assert_eq!(
            s.wait(NOW + 3 * DAY_SECS - 10),
            Some(Duration::from_secs(10))
        );
        assert_eq!(s.wait(NOW + 4 * DAY_SECS), Some(Duration::ZERO));
        let mut back = Schedule::default();
        assert!(back.wake(NOW, 30));
        assert!(!back.wake(NOW - 400 * DAY_SECS, 30));
        assert!(
            back.wake(NOW - 399 * DAY_SECS, 30),
            "a clock set back waits a day, not until the old due time"
        );
    }

    #[test]
    fn the_auto_empty_sleeps_until_the_settings_change_while_it_is_off() {
        let mut s = Schedule::default();
        s.wake(NOW, 0);
        assert_eq!(s.wait(NOW), None);
        assert_eq!(s.wait(NOW + 2 * DAY_SECS), None);
        assert!(s.wake(NOW + 2 * DAY_SECS, 30), "turned on, it passes");
        assert_eq!(s.wait(NOW + 2 * DAY_SECS), Some(CHECK));
    }

    #[test]
    fn an_item_expires_once_its_days_have_passed_and_never_at_zero() {
        let day = 86_400;
        assert!(!expired(NOW - 30 * day + 1, NOW, 30));
        assert!(expired(NOW - 30 * day, NOW, 30));
        assert!(expired(NOW - 400 * day, NOW, 30));
        assert!(!expired(NOW - 400 * day, NOW, 0), "0 is off");
        assert!(!expired(NOW + day, NOW, 1), "a date ahead of the clock");
    }

    #[test]
    fn a_pass_erases_the_old_items_and_keeps_new_and_undated_ones() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let old = aged(&root, "old.txt", 31);
        let new = aged(&root, "new.txt", 29);
        let missing = item(&root, "missing.txt", "[Trash Info]\nPath=/home/u/m\n");
        let garbled = item(
            &root,
            "garbled.txt",
            "[Trash Info]\nPath=/home/u/g\nDeletionDate=last tuesday\n",
        );
        assert_eq!(purge_in(&root, 30, NOW), 1);
        assert!(!old.exists());
        assert!(!root.join("info/old.txt.trashinfo").exists());
        for kept in [&new, &missing, &garbled] {
            assert!(kept.exists(), "{} stays", kept.display());
        }
        assert_eq!(purge_in(&root, 0, NOW), 0, "0 erases nothing");
        assert!(new.exists());
    }

    #[test]
    fn an_old_folder_goes_whole_and_an_old_record_without_its_item_goes_too() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let dir = root.join("files/dir");
        fs::create_dir_all(dir.join("deep")).unwrap();
        fs::write(dir.join("deep/f"), "f").unwrap();
        let body = trash::trashinfo(Path::new("/home/u/dir"), NOW - 90 * 86_400);
        fs::create_dir_all(root.join("info")).unwrap();
        fs::write(root.join("info/dir.trashinfo"), &body).unwrap();
        fs::write(root.join("info/orphan.trashinfo"), &body).unwrap();
        assert_eq!(purge_in(&root, 30, NOW), 1);
        assert!(!dir.exists());
        assert!(!root.join("info/orphan.trashinfo").exists());
    }

    #[test]
    fn a_pass_leaves_an_item_that_took_an_old_ones_name_after_its_date_was_read() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
        for name in ["old", "again", "alone"] {
            aged(&root, name, 31);
            let record = root.join("info").join(format!("{name}.trashinfo"));
            (fs::File::open(record).unwrap().set_modified(hour_ago)).unwrap();
        }
        fs::remove_file(root.join("files/alone")).unwrap();
        let bin = BinDir::open(&root).unwrap();
        let old = old_in(&bin, 30, NOW);
        assert_eq!(old.len(), 3);

        aged(&root, "again", 0);
        aged(&root, "alone", 0);
        fs::remove_file(root.join("files/alone")).unwrap();
        erase_old(&root, &bin, &old);

        assert!(!root.join("files/old").exists());
        assert!(root.join("files/again").exists());
        for kept in ["again", "alone"] {
            let record = root.join("info").join(format!("{kept}.trashinfo"));
            assert!(record.exists(), "the record of {kept} stays");
        }
    }

    #[test]
    fn every_drives_bin_is_aged_and_an_unlisted_one_is_left() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("data/Trash");
        let (stick, proc_like) = (t.path().join("STICK"), t.path().join("PROC"));
        fs::create_dir_all(&stick).unwrap();
        fs::create_dir_all(&proc_like).unwrap();
        let mut bins = Bins::new(home.clone(), vec![stick.clone(), proc_like.clone()]);
        bins.unlisted.insert(proc_like.clone());
        bins.policy.older_than_days = 7;
        let uid = bins.uid;
        let a = aged(&home, "a", 8);
        let b = aged(&stick.join(format!(".Trash-{uid}")), "b", 8);
        let c = aged(&proc_like.join(format!(".Trash-{uid}")), "c", 8);
        let d = aged(&stick.join(format!(".Trash-{uid}")), "d", 6);
        assert_eq!(purge(&bins, NOW), 2);
        assert!(!a.exists() && !b.exists());
        assert!(c.exists(), "an unlisted file system's bin is left");
        assert!(d.exists());
        let within = Duration::from_secs(60);
        assert!(any_items(&bins, within), "on the stick alone");
        fs::remove_file(&d).unwrap();
        assert!(!any_items(&bins, within), "the unlisted one is not asked");
        aged(&home, "e", 0);
        assert!(any_items(&bins, within));
        bins.policy.older_than_days = 0;
        assert_eq!(purge(&bins, NOW + 86_400 * 100), 0);
    }

    #[test]
    fn a_drive_that_does_not_answer_is_skipped() {
        let (dead, live) = (
            PathBuf::from("/media/u/DEAD"),
            PathBuf::from("/media/u/LIVE"),
        );
        let bins = Bins::new(
            "/home/u/.local/share/Trash".into(),
            vec![dead.clone(), live],
        );
        let (_hold, wait) = mpsc::channel::<()>();
        let wait = std::sync::Arc::new(std::sync::Mutex::new(wait));
        let within = |top: &Path| {
            if top.ends_with("DEAD") {
                Duration::from_millis(200)
            } else {
                Duration::from_secs(60)
            }
        };
        let roots = live_roots_with(&bins, within, move |top: &Path| {
            if top.ends_with("DEAD") {
                let _ = lock(&wait).recv();
            }
            vec![top.join(".Trash-1000")]
        });
        assert_eq!(
            roots,
            [
                PathBuf::from("/home/u/.local/share/Trash"),
                "/media/u/LIVE/.Trash-1000".into()
            ]
        );
    }
}
