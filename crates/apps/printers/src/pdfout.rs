//! Where a job on a cups-pdf queue left its PDF. cups-pdf tells cupsd nothing about its output, so
//! the folder is its config's `Out` (`/etc/cups/cups-pdf.conf`, or `cups-pdf-NAME.conf` for a
//! `cups-pdf:/NAME` queue) with `${HOME}` and `${USER}` filled in, and the file is the oldest one
//! there with the config's `OutExtension`, owned by the user, written while the job ran and not
//! yet named for an earlier job. Jobs are looked up in the order they ended, so of several short
//! jobs ending within a second each names its own file.

use reprisefs::props::Opening;
use std::collections::HashSet;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, UNIX_EPOCH};

const CONFIG_DIR: &str = "/etc/cups";
const DEFAULT_OUT: &str = "/var/spool/cups-pdf/${USER}";
const DEFAULT_EXTENSION: &str = "pdf";

/// How long a job's balloon waits for its PDF before it names none.
const DEADLINE: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub folder: PathBuf,
    /// `None` when no file in `folder` fits the job (a post-processing script moved it), or when
    /// others may write to `folder`.
    pub file: Option<Pdf>,
}

/// A file a job wrote, and the inode and modification time it had when found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pdf {
    pub path: PathBuf,
    dev: u64,
    ino: u64,
    modified: Duration,
}

/// A file as written once: its device, inode and modification time. A later job writing the
/// same path again makes another.
type Seen = (u64, u64, Duration);

impl Pdf {
    #[cfg(test)]
    pub fn at(path: impl Into<PathBuf>) -> Pdf {
        Pdf {
            path: path.into(),
            dev: 0,
            ino: 0,
            modified: Duration::ZERO,
        }
    }

    fn seen(&self) -> Seen {
        (self.dev, self.ino, self.modified)
    }

    /// Whether `path` is still the regular file of `uid` it was when found, unreplaced.
    pub fn unchanged(&self, uid: u32) -> bool {
        std::fs::symlink_metadata(&self.path).is_ok_and(|m| {
            m.is_file() && m.uid() == uid && (m.dev(), m.ino()) == (self.dev, self.ino)
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Open,
    OpenFolder,
}

impl Written {
    /// The balloon's buttons, in [`reprisetray::Msg::BalloonButton`] order.
    pub fn buttons(&self) -> &'static [Button] {
        match self.file {
            Some(_) => &[Button::Open, Button::OpenFolder],
            None => &[Button::OpenFolder],
        }
    }

    /// What `button` runs: the PDF in its type's program, or Explorer with it selected, while
    /// it is still the file `uid` wrote; else Explorer on the folder. It reads the folder, so it
    /// runs off the loop.
    pub fn opening(&self, button: Button, uid: u32) -> Opening {
        match &self.file {
            Some(pdf) if pdf.unchanged(uid) => match button {
                Button::Open => {
                    let apps = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
                    let globs = reprisefs::apps::mime_globs();
                    let terminal = repriseconf::current().terminal.clone();
                    let found = reprisefs::props::open_in(&pdf.path, &globs, &apps, &terminal);
                    reprisefs::props::open_command(&pdf.path, found)
                }
                Button::OpenFolder => reprisefs::props::shown_in_folder(&pdf.path),
            },
            _ => Opening {
                argv: reprisefs::apps::open_folder_argv(&self.folder),
                app: None,
                dir: None,
            },
        }
    }
}

/// The config file a queue sending to `device_uri` reads, or `None` for a queue that is not
/// cups-pdf's.
pub fn config_file(device_uri: &str) -> Option<PathBuf> {
    let rest = device_uri.strip_prefix("cups-pdf:")?;
    let name = match rest.strip_prefix('/') {
        Some(n) if !n.is_empty() => format!("cups-pdf-{n}.conf"),
        _ => "cups-pdf.conf".into(),
    };
    Some(Path::new(CONFIG_DIR).join(name))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    out: String,
    extension: String,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            out: DEFAULT_OUT.into(),
            extension: DEFAULT_EXTENSION.into(),
        }
    }
}

impl Config {
    /// cups-pdf's reading of a config file: `Key value` lines, keys in any case, `#` comments,
    /// the last setting winning.
    pub fn parse(text: &str) -> Config {
        let mut c = Config::default();
        for line in text.lines() {
            let line = line.trim_start();
            let Some((key, value)) = line.split_once(char::is_whitespace) else {
                continue;
            };
            let value = value.trim();
            if key.starts_with('#') || value.is_empty() {
                continue;
            }
            if key.eq_ignore_ascii_case("Out") {
                c.out = value.into();
            } else if key.eq_ignore_ascii_case("OutExtension") {
                c.extension = value.into();
            }
        }
        c
    }

    /// The folder cups-pdf writes `user`'s jobs to.
    pub fn folder(&self, home: &Path, user: &str) -> PathBuf {
        let home = home.to_string_lossy();
        PathBuf::from(self.out.replace("${HOME}", &home).replace("${USER}", user))
    }

    /// The file in `folder` a job running from `from` to `to` (cupsd's whole seconds since the
    /// epoch) wrote: the oldest regular file named `*.<extension>` owned by `uid`, changed in that
    /// span and not in `named`. cupsd and the file share the clock, and the backend writes after
    /// the job starts and before it ends, so the span needs no slack.
    pub fn written_in(
        &self,
        folder: &Path,
        uid: u32,
        from: i64,
        to: i64,
        named: &HashSet<Seen>,
    ) -> Option<Pdf> {
        let suffix = format!(".{}", self.extension);
        std::fs::read_dir(folder)
            .ok()?
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(&suffix))
            .filter_map(|e| {
                let m = std::fs::symlink_metadata(e.path()).ok()?;
                let modified = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
                let secs = modified.as_secs() as i64;
                let pdf = Pdf {
                    path: e.path(),
                    dev: m.dev(),
                    ino: m.ino(),
                    modified,
                };
                (m.is_file()
                    && m.uid() == uid
                    && (from..=to).contains(&secs)
                    && !named.contains(&pdf.seen()))
                .then_some((modified, pdf))
            })
            .min_by(|a, b| a.0.cmp(&b.0))
            .map(|(_, pdf)| pdf)
    }
}

/// Whether only `uid` and root may put files in `folder`: it is theirs, and group and others may
/// not write to it unless its sticky bit keeps them to their own files.
fn kept(folder: &std::fs::Metadata, uid: u32) -> bool {
    let mode = folder.permissions().mode();
    (folder.uid() == uid || folder.uid() == 0) && (mode & 0o022 == 0 || mode & 0o1000 != 0)
}

/// A job whose PDF to look for: the queue's device URI, the job's owner and its times (seconds
/// since the epoch, 0 when cupsd did not say).
pub struct Lookup {
    pub device_uri: String,
    pub user: String,
    pub created: i64,
    pub completed: i64,
}

type Done = Box<dyn FnOnce(Option<Written>) + Send>;

/// A job's `done`, called once: by the look-up with its answer, else by its waiter at the
/// deadline.
type Answer = Arc<Mutex<Option<Done>>>;

/// A job, its answer, and a sender the look-up drops once it answered, which wakes the waiter.
type Ask = (Lookup, Answer, mpsc::Sender<()>);

/// Looks jobs up one at a time on a thread of its own, as the folder may sit on a mount that
/// stops answering: a hung look-up holds that one thread, and the jobs queued behind it get their
/// answer `None` at the deadline.
#[derive(Default)]
pub struct Finder {
    asks: Option<mpsc::Sender<Ask>>,
}

impl Finder {
    /// Calls `done` with where `job` left its PDF, or with `None` after [`DEADLINE`]. Jobs asked
    /// in the order they ended name their files, and are answered, in that order.
    pub fn find(&mut self, job: Lookup, done: impl FnOnce(Option<Written>) + Send + 'static) {
        let answer: Answer = Arc::new(Mutex::new(Some(Box::new(done))));
        let (tx, rx) = mpsc::channel();
        let mut ask = (job, answer.clone(), tx);
        if let Some(asks) = &self.asks {
            match asks.send(ask) {
                Ok(()) => return wait(rx, answer),
                Err(mpsc::SendError(back)) => ask = back,
            }
        }
        let (asks, queue) = mpsc::channel();
        std::thread::spawn(move || serve(queue));
        let _ = asks.send(ask);
        self.asks = Some(asks);
        wait(rx, answer);
    }
}

fn take(answer: &Answer) -> Option<Done> {
    answer.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Answers `None` on a thread of its own when the look-up has not answered by [`DEADLINE`].
fn wait(answered: mpsc::Receiver<()>, answer: Answer) {
    std::thread::spawn(move || {
        let _ = answered.recv_timeout(DEADLINE);
        if let Some(done) = take(&answer) {
            done(None);
        }
    });
}

fn serve(queue: mpsc::Receiver<Ask>) {
    let mut named = HashSet::new();
    for (job, answer, _answered) in queue {
        let written = find(&job, &named);
        if let Some(pdf) = written.as_ref().and_then(|w| w.file.as_ref()) {
            named.insert(pdf.seen());
        }
        if let Some(done) = take(&answer) {
            done(written);
        }
    }
}

/// Where `job` left its PDF, skipping files in `named`.
fn find(job: &Lookup, named: &HashSet<Seen>) -> Option<Written> {
    let conf = config_file(&job.device_uri)?;
    let config = match std::fs::read_to_string(&conf) {
        Ok(text) => Config::parse(&text),
        Err(e) => {
            log::info!(
                "{}: {e}; taking cups-pdf's default output folder",
                conf.display()
            );
            Config::default()
        }
    };
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    let home = reprisefs::sysinfo::home(uid).unwrap_or_default();
    let folder = config.folder(&home, &job.user);
    let meta = match std::fs::metadata(&folder) {
        Ok(m) if m.is_dir() => m,
        _ => {
            log::info!("{}: no cups-pdf output folder there", folder.display());
            return None;
        }
    };
    if !kept(&meta, uid) {
        log::info!(
            "{}: others may write there; naming no file",
            folder.display()
        );
        return Some(Written { folder, file: None });
    }
    let now = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let to = if job.completed > 0 {
        job.completed
    } else {
        now
    };
    let file = config.written_in(&folder, uid, job.created, to, named);
    Some(Written { folder, file })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{File, FileTimes};
    use std::time::{Duration, SystemTime};

    #[test]
    fn a_cups_pdf_queue_reads_its_instance_config_else_the_shared_one() {
        let conf = |u| config_file(u).map(|p| p.display().to_string());
        assert_eq!(
            conf("cups-pdf:/").as_deref(),
            Some("/etc/cups/cups-pdf.conf")
        );
        assert_eq!(
            conf("cups-pdf:").as_deref(),
            Some("/etc/cups/cups-pdf.conf")
        );
        assert_eq!(
            conf("cups-pdf:/work").as_deref(),
            Some("/etc/cups/cups-pdf-work.conf")
        );
        assert_eq!(conf("ipp://host/printers/a"), None);
        assert_eq!(conf("usb://HP/LaserJet"), None);
    }

    #[test]
    fn the_config_sets_out_and_the_extension_in_any_case_skipping_comments() {
        let c = Config::parse(
            "### Key: Out\n#Out /nowhere\n  out   ${HOME}/PDF  \nOUTEXTENSION ps\nOut /var/pdf/${USER}\r\n",
        );
        assert_eq!(c.out, "/var/pdf/${USER}");
        assert_eq!(c.extension, "ps");
        assert_eq!(Config::parse("# nothing set\nGrp lp\n"), Config::default());
    }

    #[test]
    fn the_folder_fills_in_home_and_user() {
        let home = Path::new("/home/ann");
        assert_eq!(
            Config::default().folder(home, "ann"),
            PathBuf::from("/var/spool/cups-pdf/ann")
        );
        let c = Config::parse("Out ${HOME}/PDF/${USER}\n");
        assert_eq!(c.folder(home, "ann"), PathBuf::from("/home/ann/PDF/ann"));
    }

    fn touch(dir: &Path, name: &str, at: i64) -> PathBuf {
        let path = dir.join(name);
        let f = File::create(&path).unwrap();
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(at as u64);
        f.set_times(FileTimes::new().set_modified(t)).unwrap();
        path
    }

    fn found(dir: &Path, c: &Config, from: i64, to: i64, named: &HashSet<Seen>) -> Option<Pdf> {
        let uid = std::fs::metadata(dir).unwrap().uid();
        c.written_in(dir, uid, from, to, named)
    }

    fn found_path(
        dir: &Path,
        c: &Config,
        from: i64,
        to: i64,
        named: &HashSet<Seen>,
    ) -> Option<PathBuf> {
        found(dir, c, from, to, named).map(|p| p.path)
    }

    #[test]
    fn the_file_is_the_oldest_unnamed_pdf_of_the_user_written_while_the_job_ran() {
        let dir = tempfile::tempdir().unwrap();
        let uid = std::fs::metadata(dir.path()).unwrap().uid();
        let c = Config::default();
        let none = HashSet::new();
        touch(dir.path(), "old.pdf", 1_000);
        let first = touch(dir.path(), "list.pdf", 2_001);
        let second = touch(dir.path(), "list_2.pdf", 2_010);
        touch(dir.path(), "notes.ps", 2_011);
        touch(dir.path(), "later.pdf", 2_100);
        let named_first =
            HashSet::from([found(dir.path(), &c, 2_000, 2_010, &none).unwrap().seen()]);
        assert_eq!(
            found_path(dir.path(), &c, 2_000, 2_010, &none),
            Some(first.clone())
        );
        assert_eq!(
            found_path(dir.path(), &c, 2_000, 2_010, &named_first),
            Some(second.clone())
        );
        assert_eq!(
            found_path(dir.path(), &c, 2_002, 2_009, &none),
            None,
            "a file a second past the job's end is another job's"
        );
        assert_eq!(found_path(dir.path(), &c, 3_000, 3_010, &none), None);
        assert_eq!(c.written_in(dir.path(), uid + 1, 2_000, 2_010, &none), None);
        let ps = Config::parse("OutExtension ps\n");
        assert!(
            found_path(dir.path(), &ps, 2_000, 2_011, &none)
                .unwrap()
                .ends_with("notes.ps")
        );
    }

    #[test]
    fn jobs_ending_in_the_same_second_each_name_their_own_pdf() {
        let dir = tempfile::tempdir().unwrap();
        let c = Config::default();
        let at = |name: &str, nanos: u32| {
            let path = dir.path().join(name);
            let f = File::create(&path).unwrap();
            let t = SystemTime::UNIX_EPOCH + Duration::new(5_000, nanos);
            f.set_times(FileTimes::new().set_modified(t)).unwrap();
            path
        };
        let files = [
            at("a.pdf", 100),
            at("b.pdf", 400_000_000),
            at("c.pdf", 900_000_000),
        ];
        let mut named = HashSet::new();
        for (job, file) in files.iter().enumerate() {
            let got = found(dir.path(), &c, 5_000, 5_000, &named).unwrap();
            assert_eq!(&got.path, file, "job {job}");
            named.insert(got.seen());
        }
    }

    #[test]
    fn a_pdf_written_again_at_a_named_path_is_named_again() {
        let dir = tempfile::tempdir().unwrap();
        let c = Config::default();
        let path = touch(dir.path(), "list.pdf", 2_000);
        let mut named = HashSet::new();
        named.insert(found(dir.path(), &c, 2_000, 2_000, &named).unwrap().seen());
        assert_eq!(found(dir.path(), &c, 2_000, 2_005, &named), None);
        std::fs::rename(&path, dir.path().join("kept.txt")).unwrap();
        touch(dir.path(), "list.pdf", 2_005);
        let again = found(dir.path(), &c, 2_004, 2_005, &named).unwrap();
        assert_eq!(again.path, path, "the same name printed again");
        named.insert(again.seen());
        touch(dir.path(), "list.pdf", 2_009);
        assert_eq!(
            found(dir.path(), &c, 2_008, 2_009, &named).map(|p| p.path),
            Some(path),
            "the same file written over"
        );
    }

    #[test]
    fn a_found_pdf_is_unchanged_until_another_file_takes_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let uid = std::fs::metadata(dir.path()).unwrap().uid();
        let path = touch(dir.path(), "a.pdf", 2_000);
        let pdf = Config::default()
            .written_in(dir.path(), uid, 2_000, 2_000, &HashSet::new())
            .unwrap();
        assert!(pdf.unchanged(uid));
        assert!(!pdf.unchanged(uid + 1));
        let other = touch(dir.path(), "b.pdf", 2_000);
        std::fs::rename(&other, &path).unwrap();
        assert!(!pdf.unchanged(uid), "a file renamed over it");
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&other, &path).unwrap();
        assert!(!pdf.unchanged(uid), "a symlink in its place");
    }

    #[test]
    fn open_folder_selects_the_pdf_while_it_is_the_file_found_else_opens_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let uid = std::fs::metadata(dir.path()).unwrap().uid();
        let path = touch(dir.path(), "a.pdf", 2_000);
        let w = Written {
            folder: dir.path().into(),
            file: Config::default().written_in(dir.path(), uid, 2_000, 2_000, &HashSet::new()),
        };
        assert_eq!(
            w.opening(Button::OpenFolder, uid),
            reprisefs::props::shown_in_folder(&path)
        );
        std::fs::remove_file(&path).unwrap();
        let folder = reprisefs::apps::open_folder_argv(dir.path());
        assert_eq!(w.opening(Button::OpenFolder, uid).argv, folder);
        assert_eq!(
            w.opening(Button::Open, uid).argv,
            folder,
            "a PDF gone since"
        );
    }

    #[test]
    fn a_folder_others_may_write_to_names_no_file_unless_it_is_sticky() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let uid = std::fs::metadata(dir.path()).unwrap().uid();
        let mode = |m: u32| {
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(m)).unwrap();
            kept(&std::fs::metadata(dir.path()).unwrap(), uid)
        };
        assert!(mode(0o700));
        assert!(mode(0o755));
        assert!(!mode(0o775));
        assert!(!mode(0o777));
        assert!(mode(0o1777));
        assert!(!kept(&std::fs::metadata(dir.path()).unwrap(), uid + 1));
    }

    #[test]
    fn a_found_file_offers_open_and_its_folder_else_the_folder_alone() {
        let w = |file: Option<&str>| Written {
            folder: "/f".into(),
            file: file.map(Pdf::at),
        };
        assert_eq!(
            w(Some("/f/a.pdf")).buttons(),
            [Button::Open, Button::OpenFolder]
        );
        assert_eq!(w(None).buttons(), [Button::OpenFolder]);
    }
}
