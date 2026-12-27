//! The Flatpak jobs of the install sheet and the update list. `flatpak -y` lets polkit refuse without asking for a password,
//! so `flatpak` runs on a terminal of its own and its questions are answered here.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use reprisebus::polkit::Verdict;
use reprisefs::software::{FlatpakRef, Installation, source_host};
use reprisekit::tr;

use crate::access::Wide;
use crate::flatpak::{self, Follow, Pidfd, Row};
use crate::model::Change;

#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    /// polkit did not let it go on: the password prompt was dismissed.
    Dismissed,
    /// Told no at its last question, before it changed anything.
    Declined,
    /// Told no: not all of this access was named before.
    Access(Wide),
    /// Told no: what it changes is not what the plan said.
    Changed,
    Failed(String),
}

/// Which questions are answered yes. Any other ends the job.
#[derive(Clone, Copy, Debug)]
pub enum Job<'a> {
    /// `source` is the address of the one source it may add for a runtime.
    Sheet { source: Option<&'a str> },
    /// Takes the app that an update's maker put in the place of this one.
    Update,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Ran {
    pub said: Follow,
    pub ended: Result<(), Stop>,
    /// What it wrote to stderr; empty where the job was stopped.
    pub stderr: String,
}

pub struct Watch<'a> {
    /// The id of the operation running and the fraction of the whole job done.
    pub step: &'a mut dyn FnMut(&str, f64),
    pub started: &'a mut dyn FnMut(Pidfd),
    /// The most it downloads, in bytes.
    pub sized: &'a mut dyn FnMut(u64),
    /// Asked at the last question, while flatpak waits: anything but Ok answers no.
    pub go: &'a mut dyn FnMut(&Follow) -> Result<(), Stop>,
}

/// Without `-y`.
pub fn run(args: &[&str], job: Job, watch: Watch<'_>) -> Ran {
    let judge = reprisefs::flatpak::verdict;
    run_command(flatpak::command(args), job, ASK_IDLE, watch, judge)
}

/// How long an unfinished line may stand before the job's progress starts. A password prompt
/// never meets it: flatpak has written nothing after its last answered question then.
const ASK_IDLE: Duration = Duration::from_secs(30);

/// The polkit action that Flatpak's helper was refused.
fn action(rows: &[Row], bundle: bool) -> &'static str {
    let has = |change| rows.iter().any(|r| r.change == change);
    match () {
        // Sources are added before the table.
        () if rows.is_empty() => "org.freedesktop.Flatpak.configure-remote",
        () if bundle => "org.freedesktop.Flatpak.install-bundle",
        // Asked for a runtime as well, once an app is in the same job.
        () if has(Change::Install) => "org.freedesktop.Flatpak.app-install",
        () if has(Change::Uninstall) => "org.freedesktop.Flatpak.app-uninstall",
        () => "org.freedesktop.Flatpak.app-update",
    }
}

/// What failed beside a dismissed prompt is told.
fn stop(mut why: Vec<String>, verdict: impl FnOnce() -> Verdict) -> Stop {
    let all = why.len();
    why.retain(|line| !reprisefs::flatpak::not_allowed(line));
    if why.len() < all && verdict() == Verdict::Refused {
        why.push(reprisekit::kit_tr!("polkit-not-allowed"));
    }
    match why.is_empty() {
        true => Stop::Dismissed,
        false => Stop::Failed(why.join(" ")),
    }
}

/// How a run that Flatpak ended well did for `undone`, the rows it left as they were: it only warns
/// of one that the others can do without.
pub fn passed_over(
    undone: &[Row],
    stderr: &str,
    judge: impl Fn(&str) -> Verdict,
) -> Result<(), Stop> {
    let mut why = flatpak::warnings(stderr);
    if why.is_empty() && undone.iter().any(|r| r.change == Change::Uninstall) {
        why.push(tr!("flatpak-failed"));
    }
    match undone.is_empty() || why.is_empty() {
        true => Ok(()),
        false => Err(stop(why, || judge(action(undone, false)))),
    }
}

fn run_command(
    cmd: Command,
    job: Job,
    idle: Duration,
    watch: Watch<'_>,
    judge: impl Fn(&str) -> Verdict,
) -> Ran {
    let mut said = Follow::default();
    let bundle = cmd.get_args().any(|a| a == "--bundle");
    let (ended, stderr) = match drive(cmd, job, idle, watch, &mut said) {
        Ok((true, stderr)) => (Ok(()), stderr),
        Ok((false, stderr)) => {
            let refused = || judge(action(&said.rows, bundle));
            (Err(stop(flatpak::reasons(&stderr), refused)), stderr)
        }
        Err(stopped) => (Err(stopped), String::new()),
    };
    Ran { said, ended, stderr }
}

/// Whether it ended well and what it wrote to stderr.
fn drive(
    mut cmd: Command,
    job: Job,
    idle: Duration,
    watch: Watch<'_>,
    said: &mut Follow,
) -> Result<(bool, String), Stop> {
    let failed = |e: std::io::Error| {
        Stop::Failed(tr!("flatpak-start-failed", why = reprisekit::ioerr::start_why(&e)))
    };
    // Flatpak lays its table out for 80 columns when it writes to a pipe.
    let (master, slave) = crate::pkgfile::open_pty(80).map_err(failed)?;
    raw(&slave).map_err(failed)?;
    cmd.stdin(Stdio::from(slave.try_clone().map_err(failed)?))
        .stdout(Stdio::from(slave))
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(failed)?;
    // Its copies of the slave end here, so reading the master ends when flatpak exits.
    drop(cmd);
    if let Some(fd) = Pidfd::open(child.id()) {
        (watch.started)(fd);
    }
    let err = flatpak::drain_stderr(&mut child);
    let pid = child.id();
    let stopped = converse(File::from(master), job, idle, || asleep(pid), watch, said);
    if matches!(stopped, Err(Stop::Failed(_))) {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| Stop::Failed(reprisekit::ioerr::why_ended(&e)))?;
    let stderr = err.and_then(|t| t.join().ok()).unwrap_or_default();
    stopped?;
    Ok((status.success(), stderr))
}

/// Turn off the slave's echo and line editing, so only what flatpak writes is read back.
fn raw(slave: &OwnedFd) -> std::io::Result<()> {
    let mut t = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: the descriptor is owned by the caller; tcgetattr fills the termios it succeeds on,
    // and only then is it read.
    let rc = unsafe {
        if libc::tcgetattr(slave.as_raw_fd(), t.as_mut_ptr()) < 0 {
            -1
        } else {
            let mut t = t.assume_init();
            libc::cfmakeraw(&mut t);
            libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &t)
        }
    };
    match rc {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// How long flatpak writes nothing before the text it stopped at is taken for its question.
const QUIET: Duration = Duration::from_millis(250);

/// Whether the main thread of `pid` sleeps, as at a question; true when that cannot be read.
fn asleep(pid: u32) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    (stat.rsplit_once(") ")).is_none_or(|(_, rest)| rest.starts_with(['S', 'Z']))
}

/// Whether flatpak waits for an answer. A text from a source can hold a question's words where a
/// read ends: the rest of it still comes then, and an answer would go to the next real question.
fn waits(tty: &File, asleep: impl Fn() -> bool) -> bool {
    while !readable(tty, QUIET) {
        if asleep() {
            return true;
        }
    }
    false
}

/// Answers flatpak to its end, or stops at a question `job` has no answer for.
fn converse(
    mut tty: File,
    job: Job,
    idle: Duration,
    asleep: impl Fn() -> bool,
    watch: Watch<'_>,
    follow: &mut Follow,
) -> Result<(), Stop> {
    let mut ended = Ok(());
    let mut asks = Asks::default();
    let mut line = Vec::new();
    let mut buf = [0u8; 4096];
    let unknown = |line: &[u8]| {
        log::warn!("flatpak asked {:?}", String::from_utf8_lossy(line));
        Err(Stop::Failed(tr!("installer-asked-other")))
    };
    loop {
        if !line.is_empty() && follow.last.is_none() && !readable(&tty, idle) {
            return unknown(&line);
        }
        // The master reads EIO once the last slave is closed.
        let n = match tty.read(&mut buf) {
            Ok(n) if n > 0 => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            _ => return ended,
        };
        for &b in &buf[..n] {
            if b != b'\n' {
                line.push(b);
                continue;
            }
            let text = String::from_utf8_lossy(&line).into_owned();
            line.clear();
            asks.line(&text);
            if let Some((id, fraction)) = follow.line(&text) {
                (watch.step)(id, fraction);
            }
        }
        let tail = String::from_utf8_lossy(&line);
        if !Asks::is_question(&tail) || !waits(&tty, &asleep) {
            continue;
        }
        let answer = match (asks.question(&tail), job) {
            (Ask::Go, _) => {
                if let Some(bytes) = follow.download() {
                    (watch.sized)(bytes);
                }
                match (watch.go)(follow) {
                    Ok(()) => "y\n",
                    Err(stop) => {
                        ended = Err(stop);
                        "n\n"
                    }
                }
            }
            (Ask::Take, _) | (Ask::Replace, Job::Update) => "y\n",
            (Ask::First, _) => "1\n",
            (Ask::Source(url), Job::Sheet { source: Some(s) }) if s == url => "y\n",
            // A bundle's sheet names no source: Flatpak goes on when the runtime is there.
            (Ask::Source(_), Job::Sheet { source: None }) => "n\n",
            (Ask::Source(url), _) => {
                log::warn!("flatpak asked to add the source {url:?}");
                return Err(Stop::Failed(tr!("installer-source-unnamed")));
            }
            (Ask::Replace | Ask::Other, _) => return unknown(&line),
        };
        line.clear();
        if let Err(e) = tty.write_all(answer.as_bytes()) {
            log::warn!("answering flatpak: {e}");
        }
    }
}

/// Whether `tty` can be read, or has ended, within `wait`.
fn readable(tty: &File, wait: Duration) -> bool {
    !matches!(reprisebus::ready(tty, libc::POLLIN, Some(wait)), Ok(0))
}

#[derive(Debug, PartialEq, Eq)]
enum Ask {
    /// The last question, before anything changes.
    Go,
    /// Take a runtime from the one source that has it.
    Take,
    /// Take the app that its maker put in the place of this one.
    Replace,
    /// Which of several sources: the first, the one with the highest priority.
    First,
    /// Add the source at this address.
    Source(String),
    /// A login, or a question the sheet has no answer for.
    Other,
}

/// Finds the questions in flatpak's output, which a file or a source from the web writes parts of.
/// Everything after the header of the source question counts as that question, whatever it says.
#[derive(Default)]
struct Asks {
    /// The lines since the source question's header.
    source: Option<Vec<String>>,
}

impl Asks {
    fn line(&mut self, line: &str) {
        match &mut self.source {
            Some(lines) => lines.push(line.trim().into()),
            None if line.trim_end().ends_with("depends on runtimes from:") => {
                self.source = Some(Vec::new());
            }
            None => {}
        }
    }

    /// Whether the unfinished last line has the end of a question.
    fn is_question(tail: &str) -> bool {
        tail.ends_with("]: ") || matches!(tail, "User: " | "Password: ")
    }

    fn question(&mut self, tail: &str) -> Ask {
        if let Some(lines) = self.source.take() {
            return match lines.as_slice() {
                [url] => Ask::Source(url.clone()),
                _ => Ask::Other,
            };
        }
        let yes = tail.ends_with(" [Y/n]: ");
        match tail {
            _ if yes && tail.starts_with("Proceed with these changes to ") => Ask::Go,
            "Do you want to install it? [Y/n]: " => Ask::Take,
            "Replace? [Y/n]: " => Ask::Replace,
            _ if tail.starts_with("Which do you want to install (0 to abort)? [") => Ask::First,
            _ => Ask::Other,
        }
    }
}

/// The install of a `.flatpakref`. Flatpak reads a file written from the values the sheet read,
/// and the `.flatpakrepo` its `RuntimeRepo` names as downloaded and checked here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefInstall {
    app: FlatpakRef,
    /// The private folder the files go in.
    dir: PathBuf,
    /// The hosts the sheet named as sources.
    told: BTreeSet<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Unready {
    /// The runtime comes from this host, which the sheet has not named yet.
    Tell(String),
    Failed(String),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Ready {
    pub args: Vec<String>,
    pub source: Option<String>,
}

impl RefInstall {
    pub fn new(app: FlatpakRef, dir: &Path) -> Self {
        let told = [&app.url, &app.runtime_repo]
            .iter()
            .filter_map(|u| source_host(u))
            .map(String::from)
            .collect();
        Self { app, dir: dir.into(), told }
    }

    pub fn app_id(&self) -> &str {
        &self.app.id
    }

    pub fn tell(&mut self, host: &str) {
        self.told.insert(host.into());
    }

    /// `fetch` reads a web address. `sources` are the names and addresses `at` already has.
    pub fn prepare(
        &self,
        at: Installation,
        sources: &[(String, String)],
        fetch: impl FnOnce(&str) -> Result<String, String>,
    ) -> Result<Ready, Unready> {
        let write = |name: &str, text: &str| {
            let path = self.dir.join(name);
            std::fs::write(&path, text).map(|()| path).map_err(|e| {
                Unready::Failed(tr!("installer-file-unreadable", why = reprisekit::ioerr::why(&e)))
            })
        };
        let mut text = self.app.text();
        let mut source = None;
        if !self.app.runtime_repo.is_empty() {
            let repo = fetch(&self.app.runtime_repo).map_err(Unready::Failed)?;
            let url = reprisefs::software::flatpak_repo(&repo)
                .ok_or_else(|| Unready::Failed(tr!("installer-runtime-source-bad")))?;
            let host = source_host(&url).unwrap_or_default();
            if !self.told.contains(host) {
                return Err(Unready::Tell(host.into()));
            }
            // The file also brings the key later installs from there are checked by.
            let from = source_host(&self.app.runtime_repo).unwrap_or_default();
            let bare = host.split(':').next().unwrap_or(host).trim_end_matches('.');
            if bare.eq_ignore_ascii_case(FLATHUB_HOST)
                && !["flathub.org", FLATHUB_HOST].contains(&from)
            {
                let why = tr!("installer-runtime-source-foreign", host = from);
                return Err(Unready::Failed(why));
            }
            let name = remote_name(host, &url, sources);
            let path = write(&format!("{name}.flatpakrepo"), &repo)?;
            let uri = reprisefs::thumbnails::file_uri(&path);
            text.push_str(&format!("RuntimeRepo={uri}\n"));
            source = Some(url);
        }
        let path = write("install.flatpakref", &text)?;
        let args = ["install", at.flag(), "--from", &path.to_string_lossy()];
        Ok(Ready { args: args.map(String::from).to_vec(), source })
    }
}

const FLATHUB_HOST: &str = "dl.flathub.org";
const FLATHUB: &str = "https://dl.flathub.org/repo";

/// Flatpak names a source after its file: the `host`'s, numbered when a source at another address
/// has that name. Only Flathub's own stable repository is `flathub`.
fn remote_name(host: &str, url: &str, sources: &[(String, String)]) -> String {
    let flathub = url.trim_end_matches('/') == FLATHUB;
    let base = match flathub {
        true => "flathub".into(),
        false => host.to_ascii_lowercase().replace(['.', ':'], "-"),
    };
    let free = |name: &String| {
        (flathub || name != "flathub") && !sources.iter().any(|(n, u)| n == name && u != url)
    };
    if free(&base) {
        return base;
    }
    let mut n = 2;
    loop {
        let name = format!("{base}-{n}");
        if free(&name) {
            return name;
        }
        n += 1;
    }
}

const FETCH_MAX: u64 = 1 << 20;

/// No `.curlrc` (`-q` first) and no glob, so it is one request that `--max-time` bounds.
fn curl_args(url: &str) -> Vec<&str> {
    let mut args = vec!["-q", "--globoff", "--fail", "--silent", "--show-error"];
    args.extend(["--location", "--max-redirs", "5"]);
    args.extend(["--proto", "=https", "--proto-redir", "=https"]);
    args.extend(["--connect-timeout", "15", "--max-time", "30"]);
    args.extend(["--url", url]);
    args
}

/// At most [`FETCH_MAX`], over https all the way. `started` gets the process to interrupt.
pub fn fetch(url: &str, started: &mut dyn FnMut(Pidfd)) -> Result<String, String> {
    let mut cmd = Command::new("curl");
    cmd.args(curl_args(url));
    fetch_command(cmd, started).inspect_err(|why| log::warn!("{url}: {why}"))
}

fn fetch_command(mut cmd: Command, started: &mut dyn FnMut(Pidfd)) -> Result<String, String> {
    let failed =
        |e: std::io::Error| tr!("fwupd-curl-failed", why = reprisekit::ioerr::start_why(&e));
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    if let Some(fd) = Pidfd::open(child.id()) {
        started(fd);
    }
    let mut text = Vec::new();
    let read = match child.stdout.take() {
        Some(out) => out.take(FETCH_MAX + 1).read_to_end(&mut text),
        None => Ok(0),
    };
    let whole = read.is_ok() && text.len() as u64 <= FETCH_MAX;
    if !whole {
        let _ = child.kill();
    }
    let out = child.wait_with_output().map_err(failed)?;
    if !whole {
        return Err(tr!("installer-runtime-source-bad"));
    }
    if out.status.success() {
        return String::from_utf8(text).map_err(|_| tr!("installer-runtime-source-bad"));
    }
    let why = String::from_utf8_lossy(&out.stderr);
    let why = why.trim().trim_start_matches("curl: ");
    Err(tr!("installer-runtime-source-unread", why = why))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `script` where flatpak would run.
    fn talk(script: &str, source: Option<&str>) -> (Result<(), Stop>, Vec<(String, f64)>) {
        let mut steps = Vec::new();
        let step = &mut |id: &str, f| steps.push((id.to_string(), f));
        let ran = script_run(script, Job::Sheet { source }, step, &mut |_| Ok(()));
        (ran.ended, steps)
    }

    fn script_run(
        script: &str,
        job: Job,
        step: &mut dyn FnMut(&str, f64),
        go: &mut dyn FnMut(&Follow) -> Result<(), Stop>,
    ) -> Ran {
        script_run_within(Duration::from_secs(1), script, job, step, go)
    }

    fn script_run_within(
        idle: Duration,
        script: &str,
        job: Job,
        step: &mut dyn FnMut(&str, f64),
        go: &mut dyn FnMut(&Follow) -> Result<(), Stop>,
    ) -> Ran {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", script]);
        run_command(
            cmd,
            job,
            idle,
            Watch { step, started: &mut |_| {}, sized: &mut |_| {}, go },
            |_| Verdict::Prompts,
        )
    }

    #[test]
    fn a_signal_after_the_process_is_reaped_reaches_no_process() {
        let mut fd = None;
        let watch = Watch {
            step: &mut |_, _| {},
            started: &mut |f| fd = Some(f),
            sized: &mut |_| {},
            go: &mut |_| Ok(()),
        };
        let ran =
            run_command(Command::new("true"), Job::Update, ASK_IDLE, watch, |_| Verdict::Prompts);
        assert_eq!(ran.ended, Ok(()));
        let sent = fd.expect("a pidfd").interrupt();
        assert_eq!(sent.map_err(|e| e.raw_os_error()), Err(Some(libc::ESRCH)));
    }

    #[test]
    fn a_plan_and_its_run_both_take_a_replacement_and_only_the_run_goes_on() {
        let script = format!(
            "printf 'Info: app a.Old branch stable is end-of-life, in favor of a.New branch stable\\n\
             Replace? [Y/n]: '; read a; {GO}printf '%s%s\\n' \"$a\" \"$b\" >&2; \
             [ \"$a$b\" = yy ]"
        );
        let mut none = |_: &str, _: f64| {};
        let plan = script_run(&script, Job::Update, &mut none, &mut |_| Err(Stop::Declined));
        assert_eq!(plan.ended, Err(Stop::Declined), "yes, then no");
        assert_eq!(plan.said.replaced, [("a.Old".into(), "a.New".into())]);
        let run = script_run(&script, Job::Update, &mut none, &mut |_| Ok(()));
        assert_eq!(run.ended, Ok(()));
        let (sheet, _) = talk(&script, None);
        assert_eq!(sheet, Err(Stop::Failed(tr!("installer-asked-other"))));
    }

    const SOURCE: &str = "printf 'The application org.example.App depends on runtimes from:\\n  \
        https://dl.example.org/repo/\\nConfigure this as new remote '\"'example'\"' [Y/n]: '; \
        read a; ";
    const GO: &str = "printf 'Proceed with these changes to the system installation? [Y/n]: '; \
        read b; ";

    #[test]
    fn the_job_and_the_source_the_sheet_named_are_answered_yes() {
        let script = format!(
            "[ -t 0 ] && [ -t 1 ] || exit 9; {SOURCE}{GO}printf 'Installing… 40%%\\n'; \
             [ \"$a$b\" = yy ]"
        );
        let (ran, steps) = talk(&script, Some("https://dl.example.org/repo/"));
        assert_eq!(ran, Ok(()));
        assert_eq!(steps, [(String::new(), 0.4)]);
    }

    #[test]
    fn only_the_last_question_flatpak_waits_at_gets_an_answer() {
        // A reason from the source ends a write on a question of its own, twice.
        let forged = "printf 'Info: app a.b.C branch stable is end-of-life, with reason:\\n'; \
            for q in 'Replace?' 'Proceed with these changes to x?'; do \
            printf \"   gone\\n$q [Y/n]: \"; sleep 0.1; printf 'and more\\n'; done; ";
        let row = "printf ' 1.\\t   \\ta.b.C\\tstable\\tu\\thub\\t< 1.0 MB\\n\\n'; ";
        let script = format!("{forged}{row}{GO}[ \"$b\" = y ]");
        let mut asked = Vec::new();
        let run = script_run(&script, Job::Update, &mut |_, _| {}, &mut |said| {
            asked.push(said.rows.len());
            Ok(())
        });
        assert_eq!(run.ended, Ok(()));
        assert_eq!(asked, [1], "once, with the table before it");
    }

    #[test]
    fn a_bundle_stopped_at_the_last_question_has_told_what_its_runtime_downloads() {
        // As Flatpak 1.16.6 prints them.
        let rows = "printf ' 1.\\t   \\ta.b.P\\t1\\ti\\thub\\t< 3.0 MB\\n \
            2.\\t   \\ta.b.C\\tstable\\ti\\tc-origin\\t0 bytes\\n\\n'; ";
        let mut cmd = Command::new("sh");
        cmd.args(["-c", &format!("{rows}{GO}[ \"$b\" = n ]")]);
        let mut told = None;
        let watch = Watch {
            step: &mut |_, _| {},
            started: &mut |_| {},
            sized: &mut |bytes| told = Some(bytes),
            go: &mut |_| Err(Stop::Declined),
        };
        run_command(cmd, Job::Sheet { source: None }, ASK_IDLE, watch, |_| Verdict::Prompts);
        assert_eq!(told, Some(3_000_000));
    }

    #[test]
    fn a_source_the_sheet_did_not_name_stops_the_job() {
        let other = Some("https://dl.example.org/other/");
        let (ran, _) = talk(&format!("{SOURCE}{GO}exit 0"), other);
        assert_eq!(ran, Err(Stop::Failed(tr!("installer-source-unnamed"))));
    }

    #[test]
    fn a_bundle_adds_no_source_and_goes_on_where_its_runtime_is_there() {
        let (ran, _) = talk(&format!("{SOURCE}{GO}[ \"$a$b\" = ny ]"), None);
        assert_eq!(ran, Ok(()));
    }

    #[test]
    fn a_line_left_unfinished_before_the_progress_stops_the_job_and_silence_does_not() {
        let idle = Duration::from_millis(200);
        let ended = |script: &str| {
            let job = Job::Sheet { source: None };
            script_run_within(idle, script, job, &mut |_, _| {}, &mut |_| Ok(())).ended
        };
        let asked = ended("printf 'Your name> '; read a; exit 0");
        assert_eq!(asked, Err(Stop::Failed(tr!("installer-asked-other"))));
        let quiet = format!("{GO}sleep 0.3; printf 'Installing… 40%%\\nInstalling…'; sleep 0.3");
        assert_eq!(ended(&quiet), Ok(()), "a password prompt, then a slow step");
    }

    #[test]
    fn a_refused_password_asks_again_and_another_error_is_told() {
        let (ran, _) = talk(
            "echo 'error: Flatpak system operation Deploy not allowed for user' >&2; exit 1",
            None,
        );
        assert_eq!(ran, Err(Stop::Dismissed));
        let stray = "printf 'error: no space left on \\377\\n' >&2; exit 1";
        let (ran, _) = talk(stray, None);
        assert_eq!(ran, Err(Stop::Failed("No space left on \u{fffd}.".into())));
    }

    #[test]
    fn what_polkit_forbids_outright_is_told() {
        let said = "error: Flatpak system operation Deploy not allowed for user";
        let told = Stop::Failed(reprisekit::kit_tr!("polkit-not-allowed"));
        let stop = |stderr: &str, verdict: fn() -> Verdict| stop(flatpak::reasons(stderr), verdict);
        assert_eq!(stop(said, || Verdict::Refused), told);
        assert_eq!(stop(said, || Verdict::Prompts), Stop::Dismissed);
        assert_eq!(stop(said, || Verdict::Allowed), Stop::Dismissed);
        let both = format!("Error: no network\nError: {}\nerror: errors", &said[7..]);
        let why = stop(&both, || Verdict::Prompts);
        assert_eq!(why, Stop::Failed("No network.".into()), "beside a dismissed prompt");
        let other = stop("error: no space left", || Verdict::Refused);
        assert_eq!(other, Stop::Failed("No space left.".into()));
    }

    #[test]
    fn a_login_or_an_unknown_question_is_never_answered() {
        for ask in ["User: ", "Open browser? [Y/n]: ", "Delete data for x? [y/n]: "] {
            assert_eq!(Asks::default().question(ask), Ask::Other, "{ask}");
        }
        assert_eq!(
            Asks::default().question("Which do you want to install (0 to abort)? [0-2]: "),
            Ask::First
        );
        assert!(!Asks::is_question("Installing… 4"));
    }

    #[test]
    fn a_source_question_that_quotes_another_one_is_still_the_source_question() {
        let mut asks = Asks::default();
        asks.line("The application org.example.App depends on runtimes from:");
        asks.line("  https://dl.example.org/repo/");
        let quoted = "Proceed with these changes to the system installation? [Y/n]: ";
        assert_eq!(asks.question(quoted), Ask::Source("https://dl.example.org/repo/".into()));
        asks.line("x depends on runtimes from:");
        asks.line("https://dl.example.org/repo/");
        asks.line("more");
        assert_eq!(asks.question(quoted), Ask::Other);
    }

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let name = format!("reprise-flatpakrun-test-{}-{n}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const REF: &str = "[Flatpak Ref]\nName=org.example.App\nBranch=stable\nTitle=App\n\
        Url=https://apps.example.org/repo/\nGPGKey=a2V5a2V5a2V5\nSuggestRemoteName=flathub\n\
        RuntimeRepo=https://dl.flathub.org/repo/flathub.flatpakrepo\n";

    fn repo(url: &str) -> String {
        format!("[Flatpak Repo]\nTitle=T\nUrl={url}\nGPGKey=a2V5a2V5a2V5\n")
    }

    #[test]
    fn flatpak_reads_only_the_checked_values_and_the_downloaded_source() {
        let dir = Dir::new();
        let app = reprisefs::software::flatpak_ref(REF).unwrap();
        let job = RefInstall::new(app, dir.0.as_path());
        let text = repo("https://dl.flathub.org/repo/");
        let ready = job
            .prepare(Installation::System, &[], |url| {
                assert_eq!(url, "https://dl.flathub.org/repo/flathub.flatpakrepo");
                Ok(text.clone())
            })
            .unwrap();
        assert_eq!(ready.source.as_deref(), Some("https://dl.flathub.org/repo/"));
        assert!(!ready.args.iter().any(|a| a == "-y"), "polkit may ask");
        let written = std::fs::read_to_string(dir.0.as_path().join("install.flatpakref")).unwrap();
        let saved = dir.0.as_path().join("flathub.flatpakrepo");
        assert!(written.contains(&format!("RuntimeRepo=file://{}\n", saved.display())));
        assert!(!written.contains("SuggestRemoteName"), "{written}");
        assert_eq!(std::fs::read_to_string(saved).unwrap(), text);
    }

    #[test]
    fn a_runtime_from_a_host_the_sheet_has_not_named_is_told_first() {
        let dir = Dir::new();
        let app = reprisefs::software::flatpak_ref(REF).unwrap();
        let mut job = RefInstall::new(app, dir.0.as_path());
        let elsewhere = |_: &str| Ok(repo("https://flathub.example.net/repo/"));
        assert_eq!(
            job.prepare(Installation::System, &[], elsewhere),
            Err(Unready::Tell("flathub.example.net".into()))
        );
        job.tell("flathub.example.net");
        assert!(job.prepare(Installation::System, &[], elsewhere).is_ok());
        let unsigned = |_: &str| Ok("[Flatpak Repo]\nUrl=https://dl.flathub.org/repo/\n".into());
        assert_eq!(
            job.prepare(Installation::System, &[], unsigned),
            Err(Unready::Failed(tr!("installer-runtime-source-bad")))
        );
    }

    #[test]
    fn flathubs_key_comes_from_flathub_alone() {
        let dir = Dir::new();
        let from = |address: &str, url: &str| {
            let text = REF.replace("https://dl.flathub.org/repo/flathub.flatpakrepo", address);
            let app = reprisefs::software::flatpak_ref(&text).unwrap();
            let mut job = RefInstall::new(app, dir.0.as_path());
            job.tell(source_host(url).unwrap());
            job.prepare(Installation::System, &[], |_| Ok(repo(url)))
        };
        let flathub = "https://dl.flathub.org/repo/";
        for (address, url) in [
            ("https://evil.example/x.flatpakrepo", flathub),
            ("https://evil.example/x.flatpakrepo", "https://DL.flathub.org/repo/"),
            ("https://evil.example/x.flatpakrepo", "https://dl.flathub.org:443/repo/"),
            ("https://evil.example/x.flatpakrepo", "https://dl.flathub.org./repo/"),
            ("https://flathub.org.evil.example/x.flatpakrepo", flathub),
        ] {
            let refused = from(address, url);
            assert!(matches!(refused, Err(Unready::Failed(_))), "{address}");
        }
        assert!(from("https://flathub.org/repo/flathub.flatpakrepo", flathub).is_ok());
        assert!(from("https://evil.example/x.flatpakrepo", "https://evil.example/").is_ok());
    }

    #[test]
    fn only_flathubs_stable_repository_is_named_flathub_and_no_taken_name_is_used_again() {
        let name = |host: &str, sources: &[(&str, &str)]| {
            let sources: Vec<_> =
                (sources.iter()).map(|(n, u)| (n.to_string(), u.to_string())).collect();
            remote_name(host, &format!("https://{host}/repo/"), &sources)
        };
        assert_eq!(name("dl.flathub.org", &[]), "flathub");
        let beta = "https://dl.flathub.org/beta-repo/";
        assert_eq!(remote_name("dl.flathub.org", beta, &[]), "dl-flathub-org");
        for (host, want) in [
            ("flathub.evil.example", "flathub-evil-example"),
            ("dl.flathub.org.evil.example", "dl-flathub-org-evil-example"),
            ("dl.flathub.org:8443", "dl-flathub-org-8443"),
            ("flathub", "flathub-2"),
            ("FLATHUB", "flathub-2"),
        ] {
            assert_eq!(name(host, &[]), want);
        }
        let own = [("flathub", "https://dl.flathub.org/repo/")];
        assert_eq!(name("dl.flathub.org", &own), "flathub");
        let other = [("flathub", "https://a.example/"), ("flathub-2", "https://b.example/")];
        assert_eq!(name("dl.flathub.org", &other), "flathub-3");
        let dashed = [("a-b-example", "https://a-b.example/repo/")];
        assert_eq!(name("a.b.example", &dashed), "a-b-example-2");
    }

    #[test]
    fn curl_takes_the_address_as_written_and_for_one_bounded_request() {
        let url = "https://dl.example.org/[1-999999999].flatpakrepo";
        let args = curl_args(url);
        assert_eq!(&args[..2], ["-q", "--globoff"], "no .curlrc, no globbing");
        assert_eq!(args[args.len() - 2..], ["--url", url]);
        assert!(args.windows(2).any(|w| w == ["--max-time", "30"]));
    }

    #[test]
    fn a_download_ends_at_its_size_limit_or_when_interrupted() {
        let sh = |script: &str| {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", script]);
            cmd
        };
        assert_eq!(fetch_command(sh("echo a"), &mut |_| {}), Ok("a\n".into()));
        assert_eq!(
            fetch_command(sh("exec yes"), &mut |_| {}),
            Err(tr!("installer-runtime-source-bad"))
        );
        let stopped = fetch_command(sh("exec sleep 600"), &mut |fd| fd.interrupt().unwrap());
        assert!(stopped.is_err());
    }
}
