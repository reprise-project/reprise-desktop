//! The freedesktop `*.thumbnailer` programs and [`Runner::run`]: no shell, idle priority, inside
//! a [`Jail`], its process group killed past [`DEADLINE`].

use crate::flock::Locked;
use reprisexdg::under_home;
use reprisexdg::worker::{WAIT, Worker};
use std::ffi::OsString;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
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

/// The most [`Runner::stdout`] reads of a program's output, in bytes.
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

#[derive(Debug, PartialEq, Eq)]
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
    /// namespace, `/usr`, `/opt` and the input read-only, only the scratch folder writable.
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
        let Jail::Bwrap { bwrap, systemd_run } = self else {
            return Some(argv);
        };
        let (program, args) = argv.split_first()?;
        let program = resolve(program.to_str()?, std::env::var_os("PATH").as_deref())?;
        let mut out = vec![os(systemd_run)];
        out.extend(["--user", "--scope", "--quiet", "--collect"].map(os));
        // The user manager logs each scope's start with its description, which defaults to this
        // whole command line.
        let name = program.file_name()?.to_string_lossy();
        out.extend([
            os("--description"),
            os(format!("Reprise thumbnailer {name}")),
        ]);
        out.extend([os("-p"), os(format!("MemoryMax={MEMORY_MAX}"))]);
        out.extend([os("-p"), os("MemorySwapMax=0"), os("--"), os(bwrap)]);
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
            starts: Mutex::new(None),
        }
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

    /// What `argv`, a program reading only `input`, writes to stdout, run in the jail and a slot
    /// as a thumbnailer runs. Past [`STDOUT_MAX`] bytes it is killed and Failed.
    pub fn stdout(&self, argv: Vec<OsString>, input: &Path) -> Result<String, RunError> {
        let _slot = self.slot().ok_or(RunError::Busy)?;
        let scratch = Scratch::new(&self.scratch).map_err(|e| fail("no scratch folder", e))?;
        self.jail_starts(&scratch.0)?;
        let name = argv.first().map(|p| p.to_string_lossy().into_owned());
        let name = name.unwrap_or_default();
        let argv = (self.jail)
            .wrap(argv, &[], input, &scratch.0)
            .ok_or_else(|| RunError::Failed(format!("{name}: no program to run")))?;
        let ran = (self.wait_for(&argv, &scratch.0, Stdio::piped(), STDOUT_MAX))
            .map_err(|e| e.of(&name))?;
        match ran.status.success() {
            true => Ok(ran.stdout),
            false => Err(RunError::Failed(format!("{name}: {}", ran.status))),
        }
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
        self.wait_for(argv, dir, Stdio::null(), u64::MAX)
            .map(|ran| ran.status)
    }

    /// [`Runner::wait`] with its stdout sent to `stdout`, read up to `max` bytes.
    fn wait_for(
        &self,
        argv: &[OsString],
        dir: &Path,
        stdout: Stdio,
        max: u64,
    ) -> Result<crate::subprocess::Ran, Waited> {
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
        match crate::subprocess::run_capped(&mut cmd, self.deadline, max) {
            Ok(ran) => Ok(ran),
            Err(crate::subprocess::Error::Timeout) => Err(Waited::TimedOut),
            Err(e) => Err(Waited::Failed(e.to_string())),
        }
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

const POLL: Duration = Duration::from_millis(25);
const IOPRIO_WHO_PROCESS: libc::c_int = 1;
/// `IOPRIO_CLASS_IDLE` in the class bits.
const IOPRIO_IDLE: libc::c_int = 3 << 13;

/// Why [`Runner::wait`] has no exit status.
enum Waited {
    TimedOut,
    Failed(String),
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

/// A private folder for one run, removed with what the thumbnailer left in it.
struct Scratch(PathBuf);

impl Scratch {
    fn new(parent: &Path) -> std::io::Result<Scratch> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = parent.join(format!("reprise-thumbnailer-{}-{n}", std::process::id()));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(Scratch(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests;
