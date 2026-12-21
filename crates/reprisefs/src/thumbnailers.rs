//! The freedesktop `*.thumbnailer` programs and [`Runner::run`]: no shell, idle priority, inside
//! a [`Jail`], its process group killed past [`DEADLINE`].

use crate::flock::Locked;
use crate::ops::at;
use reprisexdg::under_home;
use reprisexdg::worker::{WAIT, Worker};
use std::ffi::OsString;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

/// Thumbnailers running at once, counted across every Reprise process.
pub const SLOTS: usize = 2;

/// How long a thumbnailer may run before its process group is killed.
pub const DEADLINE: Duration = Duration::from_secs(10);

/// The memory a jailed thumbnailer's scope may use, in bytes.
pub const MEMORY_MAX: u64 = 512 << 20;

/// The largest PNG a thumbnailer may leave, in bytes and on either side.
const MAX_PNG_BYTES: u64 = 16 << 20;

/// The most [`Runner::stdout_each`] reads of a program's output for one input, in bytes.
pub const STDOUT_MAX: u64 = 64 << 10;
pub const MAX_SIDE: u32 = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thumbnailer {
    /// The file name without `.thumbnailer`: one in an earlier folder hides any later one.
    pub id: String,
    exec: String,
    try_exec: Option<String>,
    mimes: Vec<String>,
    /// Programs it starts, bound read-only into the jail at their own paths.
    helpers: Vec<PathBuf>,
}

impl Thumbnailer {
    /// The `[Thumbnailer Entry]` of `text`; None without an `Exec` or a `MimeType`.
    pub fn parse(text: &str, id: &str) -> Option<Thumbnailer> {
        let kv = reprisexdg::keyfile::group(text, "[Thumbnailer Entry]");
        let exec = kv.get("Exec")?.trim().to_string();
        let mimes: Vec<String> = kv
            .get("MimeType")?
            .split(';')
            .map(|m| m.trim().to_ascii_lowercase())
            .filter(|m| !m.is_empty())
            .collect();
        if crate::apps::exec_argv(&exec).is_empty() || mimes.is_empty() {
            return None;
        }
        let try_exec = kv.get("TryExec").map(|t| t.trim().to_string());
        Some(Thumbnailer {
            id: id.to_string(),
            exec,
            try_exec: try_exec.filter(|t| !t.is_empty()),
            mimes,
            helpers: Vec::new(),
        })
    }

    /// A thumbnailer of Reprise's own that runs the command line `exec`, for no type.
    pub fn command(id: &str, exec: String) -> Thumbnailer {
        Thumbnailer {
            id: id.to_string(),
            exec,
            try_exec: None,
            mimes: Vec::new(),
            helpers: Vec::new(),
        }
    }

    /// The thumbnailer with `program` reachable in the jail at its path.
    pub fn with_helper(mut self, program: PathBuf) -> Thumbnailer {
        self.helpers.push(program);
        self
    }

    /// The program runs: its `TryExec`, else its first argument, is an executable file (by
    /// absolute path or on `path`).
    fn runnable(&self, path: Option<&std::ffi::OsStr>) -> bool {
        let program = self
            .try_exec
            .clone()
            .or_else(|| crate::apps::exec_argv(&self.exec).into_iter().next());
        program.is_some_and(|p| resolve(&p, path).is_some())
    }

    /// The command line for a thumbnail of `input` fitted inside `size` px, written to `output`:
    /// `%i` is the input path, `%u` its URI, `%o` the output path, `%s` the size and `%%` a
    /// percent. Other field codes are dropped.
    pub fn argv(&self, input: &Path, output: &Path, size: u32) -> Vec<OsString> {
        crate::apps::split_exec(&self.exec, |code| match code {
            'i' => vec![input.as_os_str().to_os_string()],
            'u' => vec![crate::thumbnails::file_uri(input).into()],
            'o' => vec![output.as_os_str().to_os_string()],
            's' => vec![size.to_string().into()],
            _ => Vec::new(),
        })
    }
}

/// The executable file `program` names: itself when absolute, else the first on `path`.
fn resolve(program: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let is_exe = |p: &Path| {
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if program.contains('/') {
        let p = Path::new(program);
        return (p.is_absolute() && is_exe(p)).then(|| p.to_path_buf());
    }
    if program.is_empty() {
        return None;
    }
    std::env::split_paths(path?)
        .map(|dir| dir.join(program))
        .find(|p| p.is_absolute() && is_exe(p))
}

/// The runnable thumbnailers, the user's folder's first, then each of `$XDG_DATA_DIRS` in turn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Thumbnailers {
    list: Vec<Thumbnailer>,
}

impl Thumbnailers {
    /// Every `*.thumbnailer` in `dirs`, Reprise's own (`reprise-*`) first within a folder, then
    /// in name order; a name already seen in an earlier folder is skipped, and so is one whose
    /// program is not installed.
    pub fn load(dirs: &[PathBuf]) -> Thumbnailers {
        Thumbnailers::load_on(dirs, std::env::var_os("PATH").as_deref())
    }

    /// [`Thumbnailers::load`] with programs looked up on `bins`.
    fn load_on(dirs: &[PathBuf], bins: Option<&std::ffi::OsStr>) -> Thumbnailers {
        let mut seen = std::collections::HashSet::new();
        let mut list = Vec::new();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            let mut files: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "thumbnailer"))
                .collect();
            files.sort_by_cached_key(|p| {
                let name = p.file_name().unwrap_or_default().to_owned();
                (!name.as_encoded_bytes().starts_with(b"reprise-"), name)
            });
            for path in files {
                let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if !seen.insert(id.to_string()) {
                    continue;
                }
                let parsed = crate::apps::read_desktop_file(&path)
                    .ok()
                    .and_then(|text| Thumbnailer::parse(&text, id));
                list.extend(parsed.filter(|t| t.runnable(bins)));
            }
        }
        Thumbnailers { list }
    }

    /// The thumbnailer for `mime`: the first naming it exactly, else the first naming its
    /// `major/*`.
    pub fn for_mime(&self, mime: &str) -> Option<&Thumbnailer> {
        let mime = mime.to_ascii_lowercase();
        let major = mime.split_once('/').map(|(m, _)| format!("{m}/*"));
        let names = |t: &&Thumbnailer, m: &str| t.mimes.iter().any(|x| x == m);
        (self.list.iter().find(|t| names(t, &mime)))
            .or_else(|| major.and_then(|m| self.list.iter().find(|t| names(t, &m))))
    }
}

/// `thumbnailers/` in `$XDG_DATA_HOME` (or `~/.local/share`), then in each of `$XDG_DATA_DIRS`.
pub fn dirs() -> Vec<PathBuf> {
    (reprisexdg::data_home().into_iter())
        .chain(reprisexdg::data_dirs())
        .map(|d| d.join("thumbnailers"))
        .collect()
}

/// How long [`installed`] trusts its list before it stats the folders again.
const RESTAT: Duration = Duration::from_secs(2);

struct Installed {
    stamps: Vec<Option<SystemTime>>,
    checked: Instant,
    list: Arc<Thumbnailers>,
}

/// A read of the folders that went on past [`installed`]'s wait.
#[derive(Default)]
struct HomeRead {
    ended: bool,
    /// What [`HomeReadWait::on_end`] holds until the read ends.
    on_end: Vec<Box<dyn Send>>,
}

/// Ends its [`HomeRead`] when dropped: after the read landed, or when its job panicked.
struct Ends(Arc<Mutex<HomeRead>>);

impl Drop for Ends {
    fn drop(&mut self) {
        let on_end = {
            let mut read = reprisebus::mutex::lock(&self.0);
            read.ended = true;
            std::mem::take(&mut read.on_end)
        };
        drop(on_end);
    }
}

/// The read [`installed`] stopped waiting for, while it is out.
static HOME_READ: Mutex<std::sync::Weak<Mutex<HomeRead>>> = Mutex::new(std::sync::Weak::new());

/// The read of the folders that [`installed`] stopped waiting for; see [`home_read`].
pub struct HomeReadWait(Arc<Mutex<HomeRead>>);

impl HomeReadWait {
    /// Drops `token` when the read ends, or now if it has: a host hands it what wakes its loop.
    pub fn on_end(&self, token: impl Send + 'static) {
        let mut read = reprisebus::mutex::lock(&self.0);
        if !read.ended {
            read.on_end.push(Box::new(token));
        }
    }

    /// Whether the read ended: [`installed`] then lists home's thumbnailers too.
    pub fn ended(&self) -> bool {
        reprisebus::mutex::lock(&self.0).ended
    }
}

/// The read of the user's folders that [`installed`] stopped waiting for, while it is out. A host
/// that got no thumbnail for a type waits for it to end and asks again.
pub fn home_read() -> Option<HomeReadWait> {
    let out = reprisebus::mutex::lock(&HOME_READ).upgrade()?;
    let ended = reprisebus::mutex::lock(&out).ended;
    (!ended).then_some(HomeReadWait(out))
}

/// The thumbnailers in [`dirs`], read again when a folder changes, on a worker for [`WAIT`]; past
/// it and while that read is out ([`home_read`]), the last list stands, or before any [`system`].
pub fn installed() -> Arc<Thumbnailers> {
    use reprisebus::mutex::lock;
    static INSTALLED: Mutex<Option<Installed>> = Mutex::new(None);
    static LANDED: Mutex<Option<Installed>> = Mutex::new(None);
    static READS: LazyLock<Worker> = LazyLock::new(|| Worker::new("thumbnailers"));
    let mut held = lock(&INSTALLED);
    // The late read keeps off INSTALLED: an ask holds it while the worker runs the late answer.
    if let Some(landed) = lock(&LANDED).take() {
        *held = Some(landed);
    }
    if let Some(i) = held.as_ref().filter(|i| i.checked.elapsed() < RESTAT) {
        return i.list.clone();
    }
    let fallback = |held: &mut Option<Installed>| match held {
        Some(i) => {
            i.checked = Instant::now();
            i.list.clone()
        }
        None => system(),
    };
    if home_read().is_some() {
        return fallback(&mut held);
    }
    let last = held.as_ref().map(|i| (i.stamps.clone(), i.list.clone()));
    let read = Arc::new(Mutex::new(HomeRead::default()));
    *lock(&HOME_READ) = Arc::downgrade(&read);
    let ends = Ends(read);
    let late = move |(stamps, list)| {
        *lock(&LANDED) = Some(Installed {
            stamps,
            checked: Instant::now(),
            list,
        });
        drop(ends);
    };
    let job = move || {
        let dirs = dirs();
        let stamps: Vec<_> = (dirs.iter())
            .map(|d| std::fs::metadata(d).and_then(|m| m.modified()).ok())
            .collect();
        let list = match last {
            Some((was, list)) if was == stamps => list,
            _ => Arc::new(Thumbnailers::load(&dirs)),
        };
        (stamps, list)
    };
    match READS.ask_or_leave("installed", WAIT, job, late) {
        Some((stamps, list)) => {
            *held = Some(Installed {
                stamps,
                checked: Instant::now(),
                list: list.clone(),
            });
            list
        }
        None => fallback(&mut held),
    }
}

/// The thumbnailers in the [`dirs`] outside home, whose programs are on the `PATH` folders
/// outside home: what [`installed`] has while home does not answer. Read on a worker for [`WAIT`]
/// too, as `under_home` goes by the paths' text and a folder can still reach home; none past it.
fn system() -> Arc<Thumbnailers> {
    static SYSTEM: OnceLock<Arc<Thumbnailers>> = OnceLock::new();
    static READS: LazyLock<Worker> = LazyLock::new(|| Worker::new("system thumbnailers"));
    let read = || {
        log::warn!("thumbnailers: home does not answer; its thumbnailers are left out");
        let dirs: Vec<PathBuf> = dirs().into_iter().filter(|d| !under_home(d)).collect();
        let path = std::env::var_os("PATH").map(|p| {
            let outside = std::env::split_paths(&p).filter(|d| !under_home(d));
            std::env::join_paths(outside).unwrap_or_default()
        });
        Arc::new(Thumbnailers::load_on(&dirs, path.as_deref()))
    };
    if let Some(list) = SYSTEM.get() {
        return list.clone();
    }
    (READS.ask(WAIT, move || SYSTEM.get_or_init(read).clone())).unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunError {
    /// Every slot stayed taken for the whole deadline: nothing ran, so try again later.
    Busy,
    /// The jail does not start here, or not around this file: nothing ran, so the file is not
    /// marked failed.
    NoJail(String),
    /// It ran and left no usable PNG.
    Failed(String),
    /// Killed at the deadline, which a busy disk or machine can cause: try again later.
    TimedOut,
}

/// How a thumbnailer is confined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Jail {
    /// bubblewrap in a systemd user scope capped at [`MEMORY_MAX`]: no network, a new pid
    /// namespace, `/usr`, `/opt` and the input read-only, only the scratch folder writable. A
    /// [`Runner::stdout_each`] batch shares one scope, and each of its inputs gets a bubblewrap
    /// and a scratch folder of its own.
    Bwrap {
        bwrap: PathBuf,
        systemd_run: PathBuf,
    },
    /// None: the program runs as the user. For tests of the run itself.
    Bare,
}

impl Jail {
    /// The bubblewrap jail when `bwrap` and `systemd-run` are on `path`.
    pub fn find(path: Option<&std::ffi::OsStr>) -> Option<Jail> {
        Some(Jail::Bwrap {
            bwrap: resolve("bwrap", path)?,
            systemd_run: resolve("systemd-run", path)?,
        })
    }

    /// The command line running `argv` here, reading `input` and writing in `scratch`.
    fn wrap(
        &self,
        argv: Vec<OsString>,
        helpers: &[PathBuf],
        input: &Path,
        scratch: &Path,
    ) -> Option<Vec<OsString>> {
        let mut out = self.scope(&file_name(argv.first()?));
        out.extend(self.confine(argv, helpers, input, scratch)?);
        Some(out)
    }

    /// The words starting a command in a systemd user scope capped at [`MEMORY_MAX`], described
    /// by `name`; none when Bare.
    fn scope(&self, name: &str) -> Vec<OsString> {
        let Jail::Bwrap { systemd_run, .. } = self else {
            return Vec::new();
        };
        let mut out = vec![os(systemd_run)];
        out.extend(["--user", "--scope", "--quiet", "--collect"].map(os));
        // The user manager logs each scope's start with its description, which defaults to this
        // whole command line.
        out.extend([
            os("--description"),
            os(format!("Reprise thumbnailer {name}")),
        ]);
        out.extend([os("-p"), os(format!("MemoryMax={MEMORY_MAX}"))]);
        out.extend([os("-p"), os("MemorySwapMax=0"), os("--")]);
        out
    }

    /// The command line running `argv` in bubblewrap, reading only `input` and writing only in
    /// `scratch`; `argv` itself when Bare.
    fn confine(
        &self,
        argv: Vec<OsString>,
        helpers: &[PathBuf],
        input: &Path,
        scratch: &Path,
    ) -> Option<Vec<OsString>> {
        let Jail::Bwrap { bwrap, .. } = self else {
            return Some(argv);
        };
        let (program, args) = argv.split_first()?;
        let program = resolve(program.to_str()?, std::env::var_os("PATH").as_deref())?;
        let mut out = vec![os(bwrap)];
        out.extend(
            [
                "--unshare-all",
                "--die-with-parent",
                "--new-session",
                "--clearenv",
            ]
            .map(os),
        );
        out.extend(["--ro-bind", "/usr", "/usr"].map(os));
        for top in ["/bin", "/sbin", "/lib", "/lib64", "/lib32"] {
            match std::fs::symlink_metadata(top) {
                Ok(m) if m.is_symlink() => {
                    let to = std::fs::read_link(top).ok()?;
                    out.extend([os("--symlink"), os(to), os(top)]);
                }
                Ok(m) if m.is_dir() => out.extend(["--ro-bind", top, top].map(os)),
                _ => {}
            }
        }
        for shared in [
            "/opt",
            "/etc/ld.so.cache",
            "/etc/fonts",
            "/var/cache/fontconfig",
        ] {
            out.extend(["--ro-bind-try", shared, shared].map(os));
        }
        out.extend(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"].map(os));
        for bound in std::iter::once(&program).chain(helpers) {
            if !bound.starts_with("/usr") && !bound.starts_with("/opt") {
                out.extend([os("--ro-bind"), os(bound), os(bound)]);
            }
        }
        out.extend([os("--ro-bind"), os(input), os(input)]);
        out.extend([
            os("--bind"),
            os(scratch),
            os(scratch),
            os("--chdir"),
            os(scratch),
        ]);
        out.extend(["--setenv", "PATH", "/usr/bin"].map(os));
        out.extend([os("--setenv"), os("HOME"), os(scratch)]);
        for lang in ["LANG", "LC_ALL"] {
            if let Some(v) = std::env::var_os(lang) {
                out.extend([os("--setenv"), os(lang), v]);
            }
        }
        out.extend([os("--"), os(program)]);
        out.extend(args.iter().cloned());
        Some(out)
    }
}

/// `program`'s file name, for a scope's description.
fn file_name(program: &std::ffi::OsStr) -> String {
    let name = Path::new(program).file_name().unwrap_or(program);
    name.to_string_lossy().into_owned()
}

fn os(s: impl AsRef<std::ffi::OsStr>) -> OsString {
    s.as_ref().to_os_string()
}

/// Where [`Runner::run`] takes its slots and makes its scratch folders, how long it waits, and
/// how it confines the thumbnailer.
pub struct Runner {
    pub slot_dir: PathBuf,
    pub scratch: PathBuf,
    pub deadline: Duration,
    pub jail: Jail,
    /// A batch's input of this file name has this deadline in place of `deadline`.
    #[cfg(test)]
    pub(crate) short: Option<(&'static str, Duration)>,
    /// Whether the jail ran `true`, tried at the first run and again after one that timed out.
    starts: Mutex<Option<Result<(), String>>>,
}

impl Runner {
    /// Slots and scratch folders in `dir`.
    pub fn new(dir: &Path, deadline: Duration, jail: Jail) -> Runner {
        Runner {
            slot_dir: dir.to_path_buf(),
            scratch: dir.to_path_buf(),
            deadline,
            jail,
            #[cfg(test)]
            short: None,
            starts: Mutex::new(None),
        }
    }

    /// How long a batch's run of `input` may take.
    #[cfg(not(test))]
    fn deadline_of(&self, _input: &Path) -> Duration {
        self.deadline
    }

    #[cfg(test)]
    fn deadline_of(&self, input: &Path) -> Duration {
        (self.short.filter(|(name, _)| input.ends_with(name))).map_or(self.deadline, |(_, d)| d)
    }

    /// Slots and scratch folders in `$XDG_RUNTIME_DIR` (else the temp folder), each run in the
    /// bubblewrap [`Jail`]. None without bubblewrap: no thumbnailer runs unconfined.
    pub fn jailed() -> Option<Runner> {
        let jail = Jail::find(std::env::var_os("PATH").as_deref())?;
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(std::env::temp_dir);
        Some(Runner::new(&dir, DEADLINE, jail))
    }

    /// The PNG `t` makes of `input` fitted inside `size` px. Its header is checked (at most
    /// [`MAX_SIDE`] a side); decoding the pixels is the caller's.
    pub fn run(&self, t: &Thumbnailer, input: &Path, size: u32) -> Result<Vec<u8>, RunError> {
        let _slot = self.slot().ok_or(RunError::Busy)?;
        let scratch = Scratch::new(&self.scratch).map_err(|e| fail("no scratch folder", e))?;
        self.jail_starts(&scratch.0)?;
        let output = scratch.0.join("thumbnail.png");
        let argv = (self.jail)
            .wrap(t.argv(input, &output, size), &t.helpers, input, &scratch.0)
            .ok_or_else(|| RunError::Failed(format!("{}: no program to run", t.id)))?;
        let status = self.wait(&argv, &scratch.0).map_err(|e| e.of(&t.id))?;
        if !status.success() {
            // bubblewrap's own setup (a bind it cannot make) fails before the thumbnailer runs.
            self.jail_runs_true(input, &scratch.0)?;
            return Err(RunError::Failed(format!("{}: {status}", t.id)));
        }
        // The jail wrote this folder, so a symlink it left there is not followed out of it.
        let png = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(&output)
            .and_then(|f| crate::ops::read_opened(&f, MAX_PNG_BYTES))
            .map_err(|e| fail(&t.id, e))?;
        let header = png::Decoder::new(std::io::Cursor::new(&png))
            .read_info()
            .map_err(|e| fail(&t.id, e))?;
        let (w, h) = (header.info().width, header.info().height);
        if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
            return Err(RunError::Failed(format!("{}: a {w}x{h} PNG", t.id)));
        }
        Ok(png)
    }

    /// What `argv` writes to stdout run for each of `inputs` in turn, the input its last
    /// argument: one slot and one scope for the batch, and for each input a fresh jail of its own
    /// as [`Runner::run`] gives a thumbnailer, with the deadline and [`STDOUT_MAX`] bytes to
    /// itself. The answers follow `inputs`, and a run that fails or floods answers for its own
    /// input alone. A run that hangs answers TimedOut and ends the batch there, so hanging files
    /// hold a slot for one deadline each batch. Setting `stop` ends the batch with the answers so
    /// far. The error is for a batch where nothing ran.
    pub fn stdout_each(
        &self,
        argv: Vec<OsString>,
        inputs: &[&Path],
        stop: &AtomicBool,
    ) -> Result<Vec<Result<String, RunError>>, RunError> {
        let _slot = self.slot().ok_or(RunError::Busy)?;
        let scratch = Scratch::new(&self.scratch).map_err(|e| fail("no scratch folder", e))?;
        self.jail_starts(&scratch.0)?;
        let name = argv.first().map(|p| file_name(p)).unwrap_or_default();
        let script = (self.batch_script(argv, inputs, &scratch.0))
            .ok_or_else(|| RunError::Failed(format!("{name}: no program to run")))?;
        let file = scratch.0.join("batch.sh");
        let mut open = std::fs::OpenOptions::new();
        open.write(true).create_new(true).mode(0o600);
        (open.open(&file))
            .and_then(|mut f| std::io::Write::write_all(&mut f, script.as_bytes()))
            .map_err(|e| fail("no batch script", e))?;
        let mut cmd = self.jail.scope(&name);
        cmd.extend([os("sh"), os(&file)]);
        // A file's own deadline, then timeout's KILL a second later, then the frame's writing.
        let per_file = |i: usize| {
            let deadline = inputs.get(i).map_or(self.deadline, |p| self.deadline_of(p));
            deadline + Duration::from_secs(2)
        };
        let mut due = Instant::now() + self.deadline + per_file(0);
        let max = inputs.len() as u64 * (STDOUT_MAX + 1 + HEADER_MAX as u64);
        let mut frames = Frames::default();
        let ran = self.stream(&cmd, &scratch.0, due, max, stop, |bytes| {
            let before = frames.answers.len();
            if !frames.feed(bytes) {
                frames.broken = true;
                return None;
            }
            if frames.answers.len() > before {
                due = Instant::now() + per_file(frames.answers.len());
            }
            (frames.answers.len() < inputs.len() && !frames.ran_out).then_some(due)
        });
        let mut answers: Vec<_> = (frames.answers.into_iter())
            .map(|(status, out)| match status {
                _ if out.len() as u64 > STDOUT_MAX => Err(fail(&name, "it wrote too much")),
                0 => Ok(String::from_utf8(out).unwrap_or_default()),
                n if timed_out(n) => Err(RunError::TimedOut),
                n => Err(fail(&name, format!("exit status {n}"))),
            })
            .collect();
        if answers.len() < inputs.len() && !frames.ran_out && !stop.load(Ordering::Relaxed) {
            answers.push(Err(match ran {
                Err(e) => e.of(&name),
                Ok(()) if frames.broken => fail(&name, "the batch wrote a broken frame"),
                Ok(()) => fail(&name, "the batch ended early"),
            }));
        }
        Ok(answers)
    }

    /// The host shell script behind [`Runner::stdout_each`]: for each input, a scratch folder
    /// `scratch/INDEX`, the jailed run under `timeout`, its stdout cut past [`STDOUT_MAX`] bytes,
    /// then the frame [`Frames`] reads. The frame is written outside the jail, so a run cannot
    /// forge another input's answer. The script goes in a file, as 16 deep paths would pass the
    /// kernel's limit on one argument.
    fn batch_script(
        &self,
        argv: Vec<OsString>,
        inputs: &[&Path],
        scratch: &Path,
    ) -> Option<OsString> {
        // The shell's death signal is TERM (see run_streamed): `timeout` outlives its parent, so
        // the trap kills the group, and `wait` lets the trap run while a file is read. A jailed
        // run may have taken its own bits off its scratch folder.
        let mut script = OsString::from(format!(
            r#"trap 'kill -s KILL 0' TERM
one() {{
	i=$1 d=$2
	shift 2
	st=
	: >out
	if mkdir -m 700 "$d"; then
		{{ "$@"; echo $? >status; }} | head -c {cap} >out &
		wait
		st=$(cat status)
	fi
	printf '%s %s %s\n' "$i" $(( $(wc -c <out) )) "${{st:-126}}"
	cat out
	chmod -R u+rwX "$d"
	rm -rf "$d" status out
}}"#,
            cap = STDOUT_MAX + 1
        ));
        for (i, input) in inputs.iter().enumerate() {
            let dir = scratch.join(i.to_string());
            let run = argv.iter().cloned().chain([os(input)]).collect();
            let run = self.jail.confine(run, &[], input, &dir)?;
            script.push(format!("\none {i}"));
            let secs = os(self.deadline_of(input).as_secs_f64().to_string());
            let timeout = ["timeout", "--foreground", "-k", "1"].map(os);
            for word in [os(&dir)]
                .into_iter()
                .chain(timeout)
                .chain([secs])
                .chain(run)
            {
                script.push(" ");
                script.push(quoted(&word));
            }
        }
        Some(script)
    }

    /// [`Runner::jail_runs_true`] in `scratch`, kept for the process unless it timed out.
    fn jail_starts(&self, scratch: &Path) -> Result<(), RunError> {
        let mut known = reprisebus::mutex::lock(&self.starts);
        if let Some(known) = known.as_ref() {
            return known.clone().map_err(RunError::NoJail);
        }
        let probe = self.jail_runs_true(scratch, scratch);
        match &probe {
            Ok(()) => *known = Some(Ok(())),
            Err(RunError::NoJail(why)) => *known = Some(Err(why.clone())),
            Err(_) => {}
        }
        probe
    }

    /// Whether the jail starts `true` around `input` and `scratch`: `NoJail` with why not when it
    /// does not, `TimedOut` when it did not answer in time.
    fn jail_runs_true(&self, input: &Path, scratch: &Path) -> Result<(), RunError> {
        if self.jail == Jail::Bare {
            return Ok(());
        }
        let no = |why: String| RunError::NoJail(why);
        let argv = (self.jail)
            .wrap(vec![os("true")], &[], input, scratch)
            .ok_or_else(|| no("no true to run".into()))?;
        match self.wait(&argv, scratch) {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(no(format!("bubblewrap or systemd-run: {status}"))),
            Err(Waited::TimedOut) => Err(RunError::TimedOut),
            Err(Waited::Failed(e)) => Err(no(e)),
        }
    }

    /// Run `argv` in `dir` at idle priority through [`crate::subprocess::run`].
    fn wait(&self, argv: &[OsString], dir: &Path) -> Result<std::process::ExitStatus, Waited> {
        let mut cmd = idle(argv, dir, Stdio::null())?;
        match crate::subprocess::run(&mut cmd, self.deadline) {
            Ok(ran) => Ok(ran.status),
            Err(e) => Err(e.into()),
        }
    }

    /// Run `argv` in `dir` at idle priority through [`crate::subprocess::run_streamed`].
    fn stream(
        &self,
        argv: &[OsString],
        dir: &Path,
        due: Instant,
        max: u64,
        stop: &AtomicBool,
        each: impl FnMut(&[u8]) -> Option<Instant>,
    ) -> Result<(), Waited> {
        let mut cmd = idle(argv, dir, Stdio::piped())?;
        // The host shell gets a fixed PATH and none of Explorer's environment but the two
        // systemd-run finds the user bus by.
        cmd.env_clear().env("PATH", "/usr/bin:/bin");
        for keep in ["XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"] {
            if let Some(v) = std::env::var_os(keep) {
                cmd.env(keep, v);
            }
        }
        crate::subprocess::run_streamed(&mut cmd, due, max, stop, each).map_err(Waited::from)
    }

    /// One of the [`SLOTS`] lock files, held until the file is dropped; None when all stay taken
    /// for the whole deadline.
    fn slot(&self) -> Option<Locked> {
        let end = Instant::now() + self.deadline;
        loop {
            for n in 0..SLOTS {
                let path = self.slot_dir.join(format!("reprise-thumbnailer-{n}.lock"));
                let Ok(f) = std::fs::File::options()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .mode(0o600)
                    .open(&path)
                else {
                    continue;
                };
                if let Ok(f) = Locked::try_new(f, libc::LOCK_EX) {
                    return Some(f);
                }
            }
            if Instant::now() >= end {
                return None;
            }
            std::thread::sleep(POLL * 2);
        }
    }
}

/// `argv` to run in `dir` at idle priority, its stdout sent to `stdout`.
fn idle(argv: &[OsString], dir: &Path, stdout: Stdio) -> Result<Command, Waited> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| Waited::Failed("no Exec".into()))?;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(Stdio::null());
    // SAFETY: runs between fork and exec; setpriority and ioprio_set are plain system calls,
    // async-signal-safe, and nothing allocates.
    unsafe {
        cmd.pre_exec(|| {
            libc::setpriority(libc::PRIO_PROCESS, 0, 19);
            libc::syscall(libc::SYS_ioprio_set, IOPRIO_WHO_PROCESS, 0, IOPRIO_IDLE);
            Ok(())
        });
    }
    Ok(cmd)
}

/// `word` in single quotes for `sh`, a quote in it closed, escaped and reopened.
fn quoted(word: &std::ffi::OsStr) -> OsString {
    use std::os::unix::ffi::OsStringExt;
    let mut out = vec![b'\''];
    for &b in word.as_bytes() {
        match b {
            b'\'' => out.extend(b"'\\''"),
            b => out.push(b),
        }
    }
    out.push(b'\'');
    OsString::from_vec(out)
}

/// Whether `status` is coreutils `timeout`'s for a run it stopped: 124, or 137 once its `-k`
/// KILL followed.
fn timed_out(status: i32) -> bool {
    matches!(status, 124 | 137)
}
/// The longest frame header [`Frames`] waits for.
const HEADER_MAX: usize = 64;

/// The answers on a [`Runner::stdout_each`] batch's stdout: for each input in turn, a line
/// `INDEX LENGTH STATUS` from the shell outside the jails, then LENGTH bytes of the run's stdout.
#[derive(Default)]
struct Frames {
    buf: Vec<u8>,
    /// Each run's exit status and stdout, in order.
    answers: Vec<(i32, Vec<u8>)>,
    broken: bool,
    /// The last answer is a run that ran out of time: the batch ends there.
    ran_out: bool,
}

impl Frames {
    /// Takes the next `bytes`; false once they break the format. Nothing after an answer that ran
    /// out of time is taken.
    fn feed(&mut self, bytes: &[u8]) -> bool {
        self.buf.extend_from_slice(bytes);
        while !self.ran_out {
            let Some(end) = self.buf.iter().position(|&b| b == b'\n') else {
                return self.buf.len() <= HEADER_MAX;
            };
            let header = std::str::from_utf8(&self.buf[..end]).ok().and_then(|h| {
                let mut words = h.split(' ');
                let index: usize = words.next()?.parse().ok()?;
                let len: usize = words.next()?.parse().ok()?;
                let status: i32 = words.next()?.parse().ok()?;
                let fits = index == self.answers.len() && len as u64 <= STDOUT_MAX + 1;
                (fits && words.next().is_none()).then_some((len, status))
            });
            let Some((len, status)) = header else {
                return false;
            };
            let body = end + 1..end + 1 + len;
            if self.buf.len() < body.end {
                return true;
            }
            let out = self.buf[body.clone()].to_vec();
            self.buf.drain(..body.end);
            self.ran_out = timed_out(status);
            self.answers.push((status, out));
        }
        true
    }
}

const POLL: Duration = Duration::from_millis(25);
const IOPRIO_WHO_PROCESS: libc::c_int = 1;
/// `IOPRIO_CLASS_IDLE` in the class bits.
const IOPRIO_IDLE: libc::c_int = 3 << 13;

/// Why [`Runner::wait`] has no exit status.
enum Waited {
    TimedOut,
    Failed(String),
}

impl From<crate::subprocess::Error> for Waited {
    fn from(e: crate::subprocess::Error) -> Waited {
        match e {
            crate::subprocess::Error::Timeout => Waited::TimedOut,
            e => Waited::Failed(e.to_string()),
        }
    }
}

impl Waited {
    fn of(self, id: &str) -> RunError {
        match self {
            Waited::TimedOut => RunError::TimedOut,
            Waited::Failed(e) => fail(id, e),
        }
    }
}

fn fail(what: &str, e: impl std::fmt::Display) -> RunError {
    RunError::Failed(format!("{what}: {e}"))
}

const SCRATCH_PREFIX: &str = "reprise-thumbnailer-";

/// The most folders one [`sweep`] removes.
const SWEEP_MAX: usize = 256;

/// How many folders deep [`empty`] goes: each level holds an open folder.
const EMPTY_DEPTH: usize = 128;

/// A private folder for one run, removed with what the thumbnailer left in it.
struct Scratch(PathBuf);

impl Scratch {
    /// The first one a process makes also starts a [`sweep`] of `parent` on a thread.
    fn new(parent: &Path) -> std::io::Result<Scratch> {
        use std::sync::atomic::AtomicU64;
        static SEQ: AtomicU64 = AtomicU64::new(0);
        static SWEEP: std::sync::Once = std::sync::Once::new();
        SWEEP.call_once(|| {
            let parent = parent.to_path_buf();
            // SAFETY: geteuid has no preconditions and cannot fail.
            let me = unsafe { libc::geteuid() };
            let _ = std::thread::Builder::new()
                .name("thumbnailer-sweep".into())
                .spawn(move || sweep(&parent, me));
        });
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = parent.join(format!("{SCRATCH_PREFIX}{}-{n}", std::process::id()));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(Scratch(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Ok(dir) = open_folder(at::cwd(), &self.0) {
            remove(&self.0, &dir);
        }
    }
}

/// The process that made the scratch folder `name`; None for any other name.
fn scratch_pid(name: &str) -> Option<u32> {
    let (pid, n) = name.strip_prefix(SCRATCH_PREFIX)?.split_once('-')?;
    let (pid, n) = (pid.parse::<u32>().ok()?, n.parse::<u64>().ok()?);
    // `parse` also takes a leading `+` or zero, which no scratch folder's name has.
    (name == format!("{SCRATCH_PREFIX}{pid}-{n}")).then_some(pid)
}

/// Removes the scratch folders in `parent` that belong to the user `owner` and whose process no
/// longer runs. A folder whose pid another process has taken since stays.
fn sweep(parent: &Path, owner: u32) {
    let left = std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            (e.file_name().to_str().and_then(scratch_pid)).is_some_and(|pid| {
                pid != std::process::id() && !Path::new(&format!("/proc/{pid}")).exists()
            })
        });
    for path in left.map(|e| e.path()).take(SWEEP_MAX) {
        let Ok(dir) = open_folder(at::cwd(), &path) else {
            continue;
        };
        if at::stat_fd(dir.as_fd()).is_ok_and(|st| st.st_uid == owner) {
            remove(&path, &dir);
        }
    }
}

/// Opens the folder `path` from `at`, never through a link and whatever its permissions.
fn open_folder(at: BorrowedFd, path: &Path) -> std::io::Result<OwnedFd> {
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
    at::open_at(at, &at::c_path(path)?, flags)
}

/// Empties the open folder `dir`, then removes `path`, its name. A name that has come to mean
/// something else keeps it: only an empty folder goes, and a link is not one.
fn remove(path: &Path, dir: &OwnedFd) {
    empty(dir, EMPTY_DEPTH);
    let _ = std::fs::remove_dir(path);
}

/// Removes what the open folder `dir` holds. A jailed run may have taken its own read, write or
/// search bit off a folder, so each one gets them back first.
fn empty(dir: &OwnedFd, depth: usize) {
    // An `O_PATH` fd takes no fchmod; its /proc link leads to the open folder itself.
    let open = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    let _ = std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o700));
    for entry in std::fs::read_dir(&open).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Ok(c_name) = at::c_name(&name) else {
            continue;
        };
        if crate::ops::unlink_at(dir.as_fd(), &c_name, 0).is_ok() || depth == 0 {
            continue;
        }
        if let Ok(inner) = open_folder(dir.as_fd(), Path::new(&name)) {
            empty(&inner, depth - 1);
            let _ = crate::ops::unlink_at(dir.as_fd(), &c_name, libc::AT_REMOVEDIR);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
