//! `reprise-schedtasks --copy-folder FROM INTO MOUNT DRIVE`, the program of New Task's ready folder
//! copy: FROM goes into INTO under its own name, only what is new or changed since the last run
//! ([`copy_newer`]). MOUNT and DRIVE are the [`Drive`] INTO was on when the task was made: without it
//! INTO may be an empty folder on the computer's own drive.

use reprisefs::ops::{CopyNote, Drive, copy_newer};
use reprisekit::{ioerr, tr};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

/// The argument that has `reprise-schedtasks` copy a folder.
pub const COPY: &str = "--copy-folder";

/// A folder to copy, where to, and the drive that is on.
#[derive(Debug, PartialEq, Eq)]
pub struct Job {
    pub from: PathBuf,
    pub into: PathBuf,
    pub drive: Drive,
}

impl Job {
    /// The job that copies `from` into the folder `into`, as that is now.
    pub fn new(from: &Path, into: &Path) -> Job {
        let into = into.canonicalize().unwrap_or_else(|_| into.to_path_buf());
        // One that cannot be told runs only when `into` is a mount itself.
        let drive = Drive::of(&into).unwrap_or_else(|_| Drive {
            at: into.clone(),
            id: String::new(),
        });
        Job {
            from: from.to_path_buf(),
            into,
            drive,
        }
    }

    /// The job `args` ask for with [`COPY`].
    pub fn wanted<S: AsRef<OsStr>>(args: &[S]) -> Option<Job> {
        let [flag, from, into, at, id] = args else {
            return None;
        };
        (flag.as_ref() == COPY).then(|| Job {
            from: from.as_ref().into(),
            into: into.as_ref().into(),
            drive: Drive {
                at: at.as_ref().into(),
                id: id.as_ref().to_string_lossy().into_owned(),
            },
        })
    }

    /// The arguments [`Job::wanted`] reads it from.
    pub fn args(&self) -> [String; 5] {
        let text = |p: &Path| p.to_string_lossy().into_owned();
        [
            COPY.to_string(),
            text(&self.from),
            text(&self.into),
            text(&self.drive.at),
            self.drive.id.clone(),
        ]
    }

    /// Why the folder cannot go there, when it cannot.
    pub fn refused(&self) -> Option<String> {
        self.refused_from(&self.from)
    }

    /// [`Job::refused`] for the folder when it is at `from`.
    fn refused_from(&self, from: &Path) -> Option<String> {
        let to = self.from.file_name().map(|name| self.into.join(name));
        match to {
            Some(to) if from.starts_with(&to) && from != to => Some(tr!("new-copy-over")),
            Some(to) if !to.starts_with(from) => None,
            _ => Some(tr!("new-copy-inside")),
        }
    }

    /// Runs it, prints what it did and what it left out, and ends the program: with 1 when a file or
    /// folder could not be copied.
    pub fn run(&self) -> ! {
        let failed = self.copy(&mut |line| println!("{line}"));
        std::process::exit(i32::from(failed));
    }

    /// Runs it, `say` getting each line as it is known, and returns whether anything failed.
    fn copy(&self, say: &mut dyn FnMut(String)) -> bool {
        let shown = |p: &Path| p.display().to_string();
        let (from, into) = match self.ready() {
            Ok(ready) => ready,
            Err(why) => {
                say(why);
                return true;
            }
        };
        say(tr!(
            "copy-start",
            from = shown(&self.from),
            into = shown(&self.into)
        ));
        let mut left = Left::default();
        let name = self.from.file_name().unwrap_or_default();
        let into = (&into, &*self.into);
        let (copied, done) = copy_newer(&from, into, name, &mut |path, note| {
            left.note(shown(path), note, say);
        });
        if let Err(e) = done {
            left.failed(shown(&self.from), ioerr::why(&e));
        }
        left.end(copied, say)
    }

    /// The folder's own path and the open place it goes to, or why the copy cannot start.
    fn ready(&self) -> Result<(PathBuf, std::fs::File), String> {
        let missing = |p: &Path| tr!("copy-no-folder", folder = p.display().to_string());
        let from = (self.from.canonicalize().ok())
            .filter(|p| p.is_dir())
            .ok_or_else(|| missing(&self.from))?;
        let into = match self.drive.open(&self.into) {
            Ok(Some(into)) => into,
            Ok(None) => {
                let folder = self.into.display().to_string();
                return Err(tr!("copy-other-drive", folder = folder));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(missing(&self.into)),
            Err(e) => {
                let why = match e.raw_os_error() {
                    Some(libc::ELOOP | libc::ENOTDIR) => tr!("copy-now-a-link"),
                    _ => ioerr::why(&e),
                };
                let folder = self.into.display().to_string();
                return Err(tr!("copy-no-place", folder = folder, why = plain(&why)));
            }
        };
        match self.refused_from(&from) {
            Some(why) => Err(why),
            None => Ok((from, into)),
        }
    }
}

/// How many of a sort a run names. View Output shows the last [`crate::output::LINES`] lines, which
/// have to hold some of each sort.
const NAMED: i64 = 10;

/// Paths a run names together: the first [`NAMED`], and how many there are.
#[derive(Default)]
struct Paths {
    named: Vec<String>,
    count: i64,
}

impl Paths {
    fn add(&mut self, path: String) {
        self.count += 1;
        if self.count <= NAMED {
            self.named.push(path);
        }
    }
}

/// What a run did not copy as it is. The links and what failed are told at its end, what failed last,
/// where View Output opens.
#[derive(Default)]
struct Left {
    newer: i64,
    special: i64,
    gone: i64,
    links: Paths,
    /// By the reason, in the order they were met.
    failed: Vec<(String, Paths)>,
}

impl Left {
    fn note(&mut self, path: String, note: CopyNote, say: &mut dyn FnMut(String)) {
        let (count, line) = match note {
            CopyNote::Link => return self.links.add(path),
            CopyNote::Failed(why) => return self.failed(path, why),
            CopyNote::Beside(name) => {
                let name = name.to_string_lossy().into_owned();
                return say(tr!("copy-beside", path = path, name = name));
            }
            CopyNote::Newer => (&mut self.newer, tr!("copy-newer", path = path)),
            CopyNote::Special => (&mut self.special, tr!("copy-no-file", path = path)),
            CopyNote::Gone => (&mut self.gone, tr!("copy-gone", path = path)),
        };
        *count += 1;
        if *count <= NAMED {
            say(line);
        }
    }

    fn failed(&mut self, path: String, why: String) {
        match self.failed.iter_mut().find(|(w, _)| *w == why) {
            Some((_, paths)) => paths.add(path),
            None => {
                let mut paths = Paths::default();
                paths.add(path);
                self.failed.push((why, paths));
            }
        }
    }

    /// Tells the rest after a run that `copied` so many, and returns whether anything failed.
    fn end(self, copied: u64, say: &mut dyn FnMut(String)) -> bool {
        let over = |count: i64| Some(count - NAMED).filter(|&more| more > 0);
        let more = [
            over(self.newer).map(|more| tr!("copy-newer-more", more = more)),
            over(self.special).map(|more| tr!("copy-no-file-more", more = more)),
            over(self.gone).map(|more| tr!("copy-gone-more", more = more)),
        ];
        more.into_iter().flatten().for_each(&mut *say);
        if self.links.count > 0 {
            say(tr!("copy-links", links = self.links.count));
            self.links.named.into_iter().for_each(&mut *say);
            if let Some(more) = over(self.links.count) {
                say(tr!("copy-links-more", more = more));
            }
        }
        say(tr!("copy-done", copied = copied as i64));
        let failed: i64 = self.failed.iter().map(|(_, paths)| paths.count).sum();
        for (why, paths) in self.failed {
            for path in paths.named {
                say(tr!("copy-failed", path = path, why = plain(&why)));
            }
            if let Some(more) = over(paths.count) {
                say(tr!("copy-failed-more", more = more));
            }
        }
        if failed > 0 {
            say(tr!("copy-failures", failed = failed));
        }
        failed > 0
    }
}

/// `why` without the full stop some reasons end with, for a sentence that has its own.
fn plain(why: &str) -> &str {
    why.strip_suffix('.').unwrap_or(why)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::time::{Duration, SystemTime};

    /// `Letters` with `a.txt` and `Old/b.txt`, a day old, beside an empty `disk`.
    fn letters() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().expect("a temp dir");
        let (from, disk) = (t.path().join("Letters"), t.path().join("disk"));
        fs::create_dir_all(from.join("Old")).unwrap();
        fs::create_dir(&disk).unwrap();
        put(&from.join("a.txt"), "one", day_ago());
        put(&from.join("Old/b.txt"), "two", day_ago());
        (t, from, disk)
    }

    fn day_ago() -> SystemTime {
        SystemTime::now() - Duration::from_secs(86_400)
    }

    fn put(path: &Path, text: &str, at: SystemTime) {
        fs::write(path, text).unwrap();
        let f = fs::File::options().write(true).open(path).unwrap();
        f.set_modified(at).unwrap();
    }

    /// What one run says, less its first line, and whether it failed.
    fn run(job: &Job) -> (Vec<String>, bool) {
        let mut lines = Vec::new();
        let failed = job.copy(&mut |line| lines.push(line));
        if lines.first().is_some_and(|l| l.starts_with("Copying ")) {
            lines.remove(0);
        }
        (lines, failed)
    }

    fn copied(count: &str) -> (Vec<String>, bool) {
        (vec![format!("{count} copied.")], false)
    }

    fn text(path: PathBuf) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn a_second_run_copies_only_what_is_new_or_changed_and_deletes_nothing() {
        let (_t, from, disk) = letters();
        symlink("a.txt", from.join("link")).unwrap();
        let job = Job::new(&from, &disk);
        assert_eq!(run(&job), copied("3 files"));
        let to = disk.join("Letters");
        assert_eq!(text(to.join("Old/b.txt")), "two");
        assert_eq!(run(&job), copied("0 files"), "nothing changed");
        fs::remove_file(from.join("a.txt")).unwrap();
        fs::write(from.join("Old/b.txt"), "two, changed").unwrap();
        fs::write(from.join("c.txt"), "three").unwrap();
        assert_eq!(run(&job), copied("2 files"));
        assert_eq!(text(to.join("Old/b.txt")), "two, changed");
        assert_eq!(text(to.join("a.txt")), "one");
        assert_eq!(text(to.join("c.txt")), "three");
    }

    #[test]
    fn a_newer_file_at_the_other_place_stays_and_is_told() {
        let (_t, from, disk) = letters();
        let to = disk.join("Letters");
        fs::create_dir(&to).unwrap();
        put(&to.join("a.txt"), "changed there", SystemTime::now());
        let (lines, failed) = run(&Job::new(&from, &disk));
        assert_eq!((lines.len(), failed), (2, false), "{lines:?}");
        assert!(
            lines[0].contains("Letters/a.txt was not copied"),
            "{lines:?}"
        );
        assert_eq!(text(to.join("a.txt")), "changed there");
    }

    #[test]
    fn a_time_a_drive_cut_makes_no_file_newer_unless_its_size_changed() {
        let (_t, from, disk) = letters();
        let job = Job::new(&from, &disk);
        let day = Duration::from_secs(20_000 * 86_400);
        let at = |ms| SystemTime::UNIX_EPOCH + day + Duration::from_millis(ms);
        let (own, copy) = (from.join("a.txt"), disk.join("Letters/a.txt"));
        put(&own, "one", at(1500));
        run(&job);
        put(&copy, "one", at(0));
        assert_eq!(run(&job), copied("0 files"), "a time in whole even seconds");
        put(&copy, "one", at(1000));
        assert_eq!(run(&job), copied("0 files"), "a time in whole seconds");
        put(&copy, "on", at(0));
        assert_eq!(run(&job), copied("1 file"), "half a file");
        put(&own, "two", at(1900));
        assert_eq!(run(&job), copied("1 file"), "a change within the step");
        assert_eq!(text(copy), "two");
    }

    #[test]
    fn a_read_only_file_is_replaced_by_its_next_version() {
        let (_t, from, disk) = letters();
        let job = Job::new(&from, &disk);
        let a = from.join("a.txt");
        let mode = |mode| fs::set_permissions(&a, fs::Permissions::from_mode(mode)).unwrap();
        mode(0o440);
        run(&job);
        mode(0o640);
        fs::write(&a, "one, changed").unwrap();
        mode(0o440);
        assert_eq!(run(&job), copied("1 file"));
        let copy = disk.join("Letters/a.txt");
        assert_eq!(
            fs::metadata(&copy).unwrap().permissions().mode() & 0o777,
            0o440
        );
        assert_eq!(text(copy), "one, changed");
    }

    #[test]
    fn what_cannot_be_copied_is_named_fails_the_run_and_the_rest_goes() {
        let (_t, from, disk) = letters();
        fs::create_dir_all(disk.join("Letters/a.txt")).unwrap();
        let (lines, failed) = run(&Job::new(&from, &disk));
        assert!(failed);
        let path = from.join("a.txt").display().to_string();
        let why = "Something else has this name there";
        assert_eq!(
            lines,
            [
                "1 file copied.".into(),
                format!("Cannot copy {path}: {why}."),
                "1 file or folder could not be copied.".into()
            ]
        );
    }

    #[test]
    fn many_of_one_sort_leave_what_failed_in_view_output() {
        let mut lines = Vec::new();
        let say = &mut |line| lines.push(line);
        let mut left = Left::default();
        left.note("a:b.txt".into(), CopyNote::Failed("Refused.".into()), say);
        for i in 0..230 {
            left.note(format!("link{i}"), CopyNote::Link, say);
            left.note(format!("new{i}"), CopyNote::Newer, say);
            left.note(format!("pipe{i}"), CopyNote::Special, say);
            left.note(format!("gone{i}"), CopyNote::Gone, say);
            left.note(format!("big{i}"), CopyNote::Failed("Full".into()), say);
        }
        assert!(left.end(5, say), "failed");
        assert!(lines.len() < crate::output::LINES as usize / 2);
        let at = |line: &str| {
            (lines.iter().position(|l| l == line)).unwrap_or_else(|| panic!("{line}: {lines:?}"))
        };
        assert_eq!(lines[0], "new0 was not copied, as the one there is newer.");
        at("220 more were not copied, as the ones there are newer.");
        at("220 more were left out, as they hold no data to copy.");
        at("220 more were gone before they could be copied.");
        let links = at("230 links were left out, as the drive there cannot hold links:");
        assert_eq!(lines[links + 1], "link0");
        assert_eq!(lines[links + 10..][..2], ["link9", "and 220 more links"]);
        assert_eq!(lines[links + 12], "5 files copied.");
        assert_eq!(lines[links + 13], "Cannot copy a:b.txt: Refused.");
        assert_eq!(lines[links + 14], "Cannot copy big0: Full.");
        assert_eq!(
            lines[links + 24..],
            [
                "220 more could not be copied for the same reason.",
                "231 files or folders could not be copied."
            ]
        );
    }

    #[test]
    fn a_place_that_is_not_there_or_lies_in_the_folder_gets_nothing() {
        let (_t, from, disk) = letters();
        let gone = disk.join("not plugged in");
        let (lines, failed) = run(&Job::new(&from, &gone));
        assert!(failed && lines.len() == 1 && lines[0].contains("not plugged in is not there"));
        assert!(!gone.exists());
        for into in [&from, &from.join("Old"), from.parent().unwrap()] {
            let (lines, failed) = run(&Job::new(&from, into));
            assert!(failed, "{lines:?}");
        }
        let inner = from.join("Old/Letters");
        fs::create_dir(&inner).unwrap();
        put(&inner.join("b.txt"), "newer", SystemTime::now());
        let (lines, failed) = run(&Job::new(&inner, &from));
        assert!(!failed, "a namesake goes anywhere else: {lines:?}");
        let (lines, failed) = run(&Job::new(&inner, from.parent().unwrap()));
        assert_eq!(
            (lines, failed),
            (vec![tr!("new-copy-over")], true),
            "over the folder it is in"
        );
        assert_eq!(text(from.join("Old/b.txt")), "two");
    }

    #[test]
    fn a_folder_that_is_not_on_the_tasks_drive_gets_nothing() {
        let (_t, from, disk) = letters();
        let job = Job::new(&from, &disk);
        let not_mounted = Drive {
            at: job.into.clone(),
            ..job.drive.clone()
        };
        let another = Drive {
            id: "another".into(),
            ..job.drive.clone()
        };
        for drive in [not_mounted, another] {
            let job = Job {
                from: from.clone(),
                into: job.into.clone(),
                drive,
            };
            let folder = job.into.display().to_string();
            let said = tr!("copy-other-drive", folder = folder);
            assert_eq!(run(&job), (vec![said], true), "{:?}", job.drive);
        }
        assert_eq!(fs::read_dir(&disk).unwrap().count(), 0);
        assert_eq!(run(&job), copied("2 files"));
    }

    #[test]
    fn a_place_that_became_a_link_gets_nothing() {
        let (t, from, disk) = letters();
        let job = Job::new(&from, &disk);
        let own = t.path().join("Projects");
        fs::rename(&disk, &own).unwrap();
        symlink(&own, &disk).unwrap();
        let (lines, failed) = run(&job);
        assert!(failed && lines.len() == 1, "{lines:?}");
        assert_eq!(fs::read_dir(&own).unwrap().count(), 0);
        let anew = Job::new(&from, &disk);
        assert_eq!(anew.into, own.canonicalize().unwrap(), "picked through it");
        assert_eq!(run(&anew), copied("2 files"));
    }

    #[test]
    fn a_job_comes_back_from_its_arguments() {
        let (_t, from, disk) = letters();
        let mut job = Job::new(&from, &disk);
        assert_eq!(Job::wanted(&job.args()).as_ref(), Some(&job));
        job.drive.id = String::new();
        let line = crate::units::join_args(&job.args());
        let args = crate::units::split_args(&line).unwrap();
        assert_eq!(Job::wanted(&args), Some(job));
        assert_eq!(Job::wanted(&args[..3]), None);
    }
}
