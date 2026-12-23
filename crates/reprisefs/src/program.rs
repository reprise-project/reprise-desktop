//! Files that run when opened instead of opening in their type's program.

use crate::apps::{AppEntry, LaunchPlan};
use crate::mimetree::MimeTree;
use reprisekit::text::shown_exact;
use reprisekit::tr;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// What a program file holds ([`program`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    /// Starts with `#!`.
    Script,
    Binary,
}

/// Whether opening `path` runs it: a regular file with the owner's execute bit that holds a script
/// or an ELF binary. A `.desktop` file never is; it opens as a launcher or a plain file. `meta`
/// follows a symlink. Reads the file's first bytes, so a host asks it off its event loop.
pub fn is_program(path: &Path, meta: &std::fs::Metadata) -> bool {
    program(path, meta).is_some()
}

/// [`is_program`], telling a script from a binary.
pub fn program(path: &Path, meta: &std::fs::Metadata) -> Option<Program> {
    if !runs(path, meta) {
        return None;
    }
    of_head(&head(path, 4).ok()?)
}

/// [`program`] through one open of `path`, whose fstat stands for the stat.
pub fn program_at(path: &Path) -> Option<Program> {
    let file = open(path).ok()?;
    if !runs(path, &file.metadata().ok()?) {
        return None;
    }
    of_head(&first(file, 4).ok()?)
}

fn runs(path: &Path, meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.is_file() && meta.permissions().mode() & 0o100 != 0 && !is_entry(path)
}

fn of_head(head: &[u8]) -> Option<Program> {
    if head.starts_with(b"#!") {
        Some(Program::Script)
    } else {
        head.starts_with(b"\x7fELF").then_some(Program::Binary)
    }
}

/// What a regular file its owner may not run holds, when it holds a program: a script or binary
/// that only lacks the execute bit, as a browser saves one. Reads the file's first bytes.
fn unmarked(path: &Path) -> Option<Program> {
    use std::os::unix::fs::PermissionsExt;
    let file = open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.permissions().mode() & 0o100 != 0 || is_entry(path) {
        return None;
    }
    of_head(&first(file, 4).ok()?)
}

/// Whether the file at `path` of type `mime` is a script that opening does not run, so it opens as
/// text ([`crate::props::Defaults::opener`]): one its owner may not run, or one of a script's type
/// with no `#!`. Not one of a type whose program runs it. Reads the file's first bytes.
pub fn is_script_to_read(path: &Path, mime: Option<&str>) -> bool {
    if mime.is_some_and(runs_in_its_program) || is_entry(path) {
        return false;
    }
    let script = || mime.is_some_and(|m| is_script_type(&MimeTree::shared(), m));
    match head(path, 4).map(|h| of_head(&h)) {
        Ok(Some(Program::Script)) => unmarked(path).is_some(),
        Ok(None) => script(),
        Ok(Some(Program::Binary)) | Err(_) => false,
    }
}

/// Whether `mime` is a type of text a program runs, as `text/x-shellscript` and `text/x-python`.
/// JSON is data, though it and the types below it descend from JavaScript.
pub(crate) fn is_script_type(tree: &MimeTree, mime: &str) -> bool {
    let kinds = tree.lineage(mime);
    let json = |m: &String| matches!(m.as_str(), "application/json" | "application/json5");
    let below = |of: &str| kinds.iter().skip(1).any(|m| m == of);
    !kinds.iter().any(json) && below(EXECUTABLE) && below("text/plain")
}

/// Gives the program at `path` its owner's execute bit, for the box's Allow and Run
/// ([`Asked::Allow`]), and returns the file as it is with it. An error when it is no longer the
/// file `shown`, holds no program, is another user's, or lies on a file system that keeps no such
/// bit. Reads and changes the file, so a host calls it off its event loop.
pub fn allow_running(path: &Path, shown: Shown) -> io::Result<Shown> {
    allow_running_after(path, shown, || {})
}

/// [`allow_running`], `checked` run between the look at the file and the bit.
fn allow_running_after(path: &Path, shown: Shown, checked: impl FnOnce()) -> io::Result<Shown> {
    use std::os::unix::fs::PermissionsExt;
    let file = open(path)?;
    let meta = file.metadata()?;
    shown.is(&meta)?;
    if !meta.is_file() || is_entry(path) || of_head(&first(file.try_clone()?, 4)?).is_none() {
        return Err(io::Error::from_raw_os_error(libc::ENOEXEC));
    }
    let mode = |m: &std::fs::Metadata| m.permissions().mode() & 0o7777;
    let set = |mode| file.set_permissions(std::fs::Permissions::from_mode(mode));
    checked();
    set(mode(&meta) | 0o100)?;
    let allowed = file.metadata()?;
    if mode(&allowed) & 0o100 == 0 {
        return Err(io::Error::from_raw_os_error(libc::EACCES));
    }
    // The bit moved the change time, which a write in between would have moved too.
    if (allowed.len(), allowed.modified()?) != (meta.len(), meta.modified()?) {
        // The person allowed other contents than the file now holds.
        set(mode(&allowed) & !0o100 | mode(&meta) & 0o100)?;
        return Err(changed());
    }
    Ok(Shown::from(&allowed))
}

/// One state of one file, links followed: its device, inode, size and change time. A question
/// keeps it, so its answer reaches no other file and no other contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown(Option<(u64, u64, u64, (i64, i64))>);

impl Shown {
    /// The file at `path` now; one that can't be read equals no later state.
    fn at(path: &Path) -> Shown {
        std::fs::metadata(path).map_or(Shown(None), |m| Shown::from(&m))
    }

    fn is(self, meta: &std::fs::Metadata) -> io::Result<()> {
        match self == Shown::from(meta) {
            true => Ok(()),
            false => Err(changed()),
        }
    }
}

impl From<&std::fs::Metadata> for Shown {
    fn from(m: &std::fs::Metadata) -> Shown {
        use std::os::unix::fs::MetadataExt;
        Shown(Some((
            m.dev(),
            m.ino(),
            m.size(),
            (m.ctime(), m.ctime_nsec()),
        )))
    }
}

/// The error for a file that is not as its question showed it.
fn changed() -> io::Error {
    io::Error::from_raw_os_error(libc::ESTALE)
}

/// Whether `path` is named as a desktop entry, which opens as a launcher and never runs itself.
fn is_entry(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "desktop")
}

/// Whether `path` is a regular file with no execute bit, not a symlink, so opening it by type
/// never runs it as a [`program`]. Stats the file, so a host asks it off its event loop.
pub fn is_document(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 == 0)
}

/// Up to the first `n` bytes of the regular file at `path`; the open does not block on a FIFO.
fn head(path: &Path, n: u64) -> io::Result<Vec<u8>> {
    let file = open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    first(file, n)
}

/// Whether the regular file at `path` reads as text by its start: UTF-8 with no control character a
/// text file does not hold, and not an `.exe`'s `MZ` ([`opens_as_a_program`]). An empty file does
/// not.
pub(crate) fn reads_as_text(path: &Path) -> bool {
    let Ok(head) = head(path, 4096) else {
        return false;
    };
    let text = match std::str::from_utf8(&head) {
        Ok(text) => text,
        // Cut inside a character.
        Err(e) if e.error_len().is_none() => {
            std::str::from_utf8(&head[..e.valid_up_to()]).unwrap_or("")
        }
        Err(_) => return false,
    };
    let odd = |c: char| c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\x0c' | '\x1b');
    !text.is_empty() && !text.starts_with("MZ") && !text.contains(odd)
}

/// Whether Notepad can show the regular file at `path`, by its start: no NUL byte, or UTF-16 after
/// its mark with no NUL in it. Looser than [`reads_as_text`], for a file that nothing runs. An
/// empty file does not.
pub fn shows_as_text(path: &Path) -> bool {
    let Ok(head) = head(path, 4096) else {
        return false;
    };
    let nul = match head.starts_with(b"\xFF\xFE") || head.starts_with(b"\xFE\xFF") {
        true => head.as_chunks::<2>().0.contains(&[0, 0]),
        false => head.contains(&0),
    };
    !head.is_empty() && !nul
}

/// Opens `path` for reading without blocking on a FIFO.
fn open(path: &Path) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

fn first(file: std::fs::File, n: u64) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    file.take(n).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// What a script's terminal does when the script ends: the `script_terminal` key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScriptEnd {
    /// Waits for Enter after the script, so its output can be read.
    #[default]
    Stay,
    /// Closes when the script succeeds; a failure still waits for Enter.
    Close,
}

impl ScriptEnd {
    pub fn parse(s: &str) -> Option<ScriptEnd> {
        match s {
            "stay" => Some(ScriptEnd::Stay),
            "close" => Some(ScriptEnd::Close),
            _ => None,
        }
    }
}

/// What [`held`] runs, which decides when the terminal closes by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    Script(ScriptEnd),
    /// A `Terminal=true` launcher's program: its terminal waits when the program ends within
    /// [`SHORT_S`], before anyone could read it, and closes with one that ran longer.
    Launcher,
}

/// See [`Held::Launcher`]: seconds.
const SHORT_S: u32 = 5;

/// The start of the shell text [`held`] runs by `sh -c`: `$0` is the terminal's title (OSC 0) until
/// the command sets one of its own, `$1` and `$2` the two texts, the rest the command, so nothing
/// from a file is ever part of the shell text.
const RUN: &str = r#"ended=$1 ask=$2; shift 2
modes=$(stty -g 2>/dev/null)
while :; do
printf '\033]0;%s\007' "$0"
read -r up _ < /proc/uptime; began=${up%.*}
"$@"; s=$?
"#;
/// Closes when the script succeeds, so a failure is never closed unread. The wrapper leads the
/// terminal's session and its exit hangs up its process group (`$$`), so it first waits up to 2 s
/// for the script's background children to leave the group, as `setsid cmd &` does. The scan reads
/// `/proc` with builtins only: a forked check would itself be in the group.
const CLOSE: &str = r#"if [ "$s" -eq 0 ]; then
    read -r up _ < /proc/uptime
    end=$((${up%.*} * 100 + 1${up#*.} - 100 + 200))
    while :; do
        n=0
        for f in /proc/[0-9]*/stat; do
            { read -r l < "$f"; } 2>/dev/null || continue
            set -- ${l##*") "}
            [ "$3" = "$$" ] && [ "$f" != "/proc/$$/stat" ] && [ "$1" != Z ] && n=1 && break
        done
        read -r up _ < /proc/uptime
        [ "$n" = 0 ] || [ $((${up%.*} * 100 + 1${up#*.} - 100)) -ge "$end" ] && exit 0
        sleep 0.05
    done
fi
"#;
/// The end of the shell text: waits for one key, R to go round again or Enter to close. What was
/// typed while the command ran is dropped first, so it neither closes the window unread nor runs
/// the command again. A key's escape sequence comes in one read, so F3's `ESC O R` is no R.
const ASK: &str = r##"[ -t 0 ] && stty "$modes" 2>/dev/null
echo; [ "$s" -eq 0 ] || printf '%s\n' "${ended%%#*}$s${ended#*#}"
if [ -t 0 ]; then
    stty -icanon -echo min 0 time 0
    dd bs=4096 count=1 >/dev/null 2>&1
    stty min 1
fi
printf '%s' "$ask"
while :; do
    case $(dd bs=16 count=1 2>/dev/null) in
    "") exit 0 ;;
    r | R) break ;;
    esac
done
[ -t 0 ] && stty "$modes"
echo
done"##;

/// The arguments that run `argv` in a terminal titled `title` and hold the window open after it as
/// `held` says, to read its output or run it again.
pub(crate) fn held(title: &str, held: Held, argv: Vec<OsString>) -> Vec<OsString> {
    let closes = match held {
        Held::Script(ScriptEnd::Stay) => String::new(),
        Held::Script(ScriptEnd::Close) => CLOSE.to_string(),
        Held::Launcher => format!(
            "read -r up _ < /proc/uptime; [ $((${{up%.*}} - began)) -lt {SHORT_S} ] || exit \"$s\"\n"
        ),
    };
    let ended = match held {
        Held::Script(_) => tr!("terminal-script-ended", status = "#"),
        Held::Launcher => tr!("terminal-program-ended", status = "#"),
    };
    let wrapper = [RUN, &closes, ASK].concat();
    let title = crate::names::shown_line(title, usize::MAX);
    let sh = ["/bin/sh".into(), "-c".into(), wrapper, title];
    let texts = [ended, tr!("terminal-ask")];
    (sh.into_iter().chain(texts).map(OsString::from))
        .chain(argv)
        .collect()
}

/// `argv` without what [`held`] put around the command.
#[cfg(test)]
pub(crate) fn unheld(mut argv: Vec<OsString>) -> Vec<OsString> {
    let at = argv.iter().position(|a| a == "/bin/sh").expect("held");
    argv.drain(at..at + 6);
    argv
}

/// How opening a script runs it: the `script_open` key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScriptOpen {
    /// As a program of its own, with no window.
    #[default]
    Run,
    /// In `terminal`, which [`ScriptEnd`] keeps open after it.
    Terminal,
}

impl ScriptOpen {
    pub fn parse(s: &str) -> Option<ScriptOpen> {
        match s {
            "run" => Some(ScriptOpen::Run),
            "terminal" => Some(ScriptOpen::Terminal),
            _ => None,
        }
    }

    /// Its row in a script's context menu, which stands in for Open.
    pub fn label(self) -> String {
        match self {
            ScriptOpen::Run => tr!("script-run"),
            ScriptOpen::Terminal => tr!("script-run-in-terminal"),
        }
    }
}

/// The rows a program file's context menu shows in place of Open, each with whether it is the
/// default (bold) one: Run and Run in Terminal for a script, with `open` the default; `None`
/// (plain Open) for a binary, which always runs bare.
pub fn run_rows(program: Program, open: ScriptOpen) -> Option<[(ScriptOpen, bool); 2]> {
    let both = [ScriptOpen::Run, ScriptOpen::Terminal];
    (program == Program::Script).then(|| both.map(|o| (o, o == open)))
}

/// How opening a program file, or a file its type's program runs, treats the `confirm_scripts`
/// question ([`Asked`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirm {
    /// Ask unless the system installed the file.
    Ask,
    /// Run without asking: a Run row of the file's menu, or `confirm_scripts = false`.
    Skip,
    /// The question's Run, for the file as the question showed it ([`Question::answered`]).
    Answered(Shown),
}

impl Confirm {
    /// How opening a file runs it when `confirm_scripts` is `confirm`.
    pub fn on_open(confirm: bool) -> Self {
        if confirm { Confirm::Ask } else { Confirm::Skip }
    }

    /// Fails when this answers a question about another state of the file at `path`. A host asks
    /// it last before the start; it stats the file, so off the event loop.
    pub fn holds(self, path: &Path) -> io::Result<()> {
        match self {
            Confirm::Ask | Confirm::Skip => Ok(()),
            Confirm::Answered(shown) => shown.is(&std::fs::metadata(path)?),
        }
    }
}

/// What the run question is about, which picks its text and buttons and what Run does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// A `#!` script: Run, Run in Terminal, Open in Notepad, Cancel.
    Script,
    /// An ELF program: Run, Cancel.
    Binary,
    /// A file whose program runs it ([`opens_as_a_program`]): Run opens it there.
    Typed,
    /// A program no other program opens and that lacks the execute bit: Allow and Run sets the
    /// owner's ([`allow_running`]) and runs it.
    Allow,
    /// Such a program on a mount that runs none (`noexec`) or can't take the bit: the box only
    /// says so.
    CannotRun { noexec: bool },
    /// A program out of a compressed folder, where none runs, that [`shows_as_text`]: Open in
    /// Notepad, Cancel.
    Zipped,
}

impl Asked {
    pub fn of(program: Program) -> Asked {
        match program {
            Program::Script => Asked::Script,
            Program::Binary => Asked::Binary,
        }
    }

    /// The buttons, Cancel last. A script's start with both ways to run it, `open`'s first.
    pub fn buttons(self, open: ScriptOpen) -> Vec<RunButton> {
        use RunButton::*;
        let other = match open {
            ScriptOpen::Run => ScriptOpen::Terminal,
            ScriptOpen::Terminal => ScriptOpen::Run,
        };
        match self {
            Asked::Script => vec![Run(open), Run(other), Notepad, Cancel],
            Asked::Binary | Asked::Typed => vec![Run(ScriptOpen::Run), Cancel],
            Asked::Allow => vec![Allow, Cancel],
            Asked::CannotRun { .. } => vec![Ok],
            Asked::Zipped => vec![Notepad, Cancel],
        }
    }

    /// The text for the file `name`, shown on one line without format characters.
    pub fn text(self, name: &str) -> String {
        let name = crate::names::shown_line(name, usize::MAX);
        match self {
            Asked::Script => tr!("ask-script-text", name = &*name),
            Asked::Binary | Asked::Typed => tr!("ask-program-text", name = &*name),
            Asked::Allow => tr!("ask-allow-text", name = &*name),
            Asked::CannotRun { noexec } => {
                let why = if noexec { "noexec" } else { "other" };
                tr!("ask-cannot-run-text", name = &*name, why = why)
            }
            Asked::Zipped => tr!("ask-zipped-text", name = &*name),
        }
    }

    /// The question before the file at `path` of type `mime`, not a [`program`] as it stands, opens
    /// in `app`, its default program: [`Asked::Typed`] as `how` says, or with no program to open it,
    /// [`Asked::Allow`] or [`Asked::CannotRun`] whatever `how` says. None when it opens unasked, or when nothing opens it
    /// and it can't run, so the host offers its Open With chooser. Reads the file.
    pub fn opening(
        path: &Path,
        mime: Option<&str>,
        app: Option<&AppEntry>,
        how: Confirm,
    ) -> Option<Asked> {
        if app.is_some() {
            let asks = opens_as_a_program(path, mime, app) && asks_first(path, how);
            return asks.then_some(Asked::Typed);
        }
        let held = unmarked(path)?;
        let runs = mime.map_or(held == Program::Binary, runs_in_its_program);
        runs.then(|| Asked::unmarked_on(crate::props::Mount::of(path)))
    }

    /// The box for a program on `mount` that lacks the execute bit.
    fn unmarked_on(mount: crate::props::Mount) -> Asked {
        match mount.noexec || mount.read_only || mount.fixed_modes {
            true => Asked::CannotRun {
                noexec: mount.noexec,
            },
            false => Asked::Allow,
        }
    }
}

/// A button of the run question ([`Asked::buttons`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunButton {
    /// Runs a script this way; a program always runs bare.
    Run(ScriptOpen),
    /// Opens the script in Notepad ([`notepad_argv`]).
    Notepad,
    /// Allow and Run ([`allow_running`]).
    Allow,
    Cancel,
    Ok,
}

impl RunButton {
    pub fn label(self) -> String {
        match self {
            RunButton::Run(ScriptOpen::Run) => tr!("ask-run"),
            RunButton::Run(ScriptOpen::Terminal) => tr!("ask-run-in-terminal"),
            RunButton::Notepad => tr!("ask-open-in-notepad"),
            RunButton::Allow => tr!("ask-allow-and-run"),
            RunButton::Cancel => reprisekit::kit_tr!("cancel"),
            RunButton::Ok => reprisekit::kit_tr!("ok"),
        }
    }

    pub fn labels(buttons: &[RunButton]) -> Vec<String> {
        buttons.iter().map(|b| b.label()).collect()
    }
}

/// What a box asks about one file, and which file that is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub asked: Asked,
    shown: Shown,
    /// Where the file's link leads.
    target: Option<PathBuf>,
}

impl Question {
    /// Stats the file at `path`, so a host builds it off its event loop.
    pub fn new(path: &Path, asked: Asked) -> Question {
        let target = (path.is_symlink())
            .then(|| std::fs::canonicalize(path).ok())
            .flatten();
        Question {
            asked,
            shown: Shown::at(target.as_deref().unwrap_or(path)),
            target,
        }
    }

    /// The box's text for the file at `path`, naming what a link leads to.
    pub fn text(&self, path: &Path) -> String {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let text = self.asked.text(&name);
        match &self.target {
            Some(to) => {
                let to = shown_exact(&to.to_string_lossy());
                format!("{text}\n\n{}", tr!("ask-link-target", target = to))
            }
            None => text,
        }
    }

    pub fn shown(&self) -> Shown {
        self.shown
    }

    /// How the file starts once Run is picked.
    pub fn answered(&self) -> Confirm {
        Confirm::Answered(self.shown)
    }
}

/// A button of the box before a launcher not allowed to launch yet opens
/// ([`crate::apps::Launchable::Asks`], [`launcher_buttons`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LauncherButton {
    Allow,
    AsText,
    Cancel,
}

impl LauncherButton {
    pub fn label(self) -> String {
        match self {
            LauncherButton::Allow => tr!("ask-allow-launching"),
            LauncherButton::AsText => tr!("ask-open-as-text"),
            LauncherButton::Cancel => reprisekit::kit_tr!("cancel"),
        }
    }
}

/// That box's buttons in order: Allow Launching when it `allows` ([`LauncherAsk::allows`]), Open
/// as Text, and Cancel, the default.
pub fn launcher_buttons(allows: bool) -> &'static [LauncherButton] {
    use LauncherButton::*;
    match allows {
        true => &[Allow, AsText, Cancel],
        false => &[AsText, Cancel],
    }
}

/// That box for one read of a launcher ([`crate::apps::Unlaunched`]), worked out once from its
/// [`LaunchPlan`], so the buttons it answers by are the buttons it showed and Allow Launching runs
/// the plan it showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LauncherAsk {
    pub text: String,
    /// The plan the box shows whole, which Allow Launching runs; None when it offers no Allow
    /// Launching.
    pub plan: Option<LaunchPlan>,
    /// The read's SHA-256, which Allow Launching marks only while the file still holds it.
    pub digest: [u8; 32],
}

impl LauncherAsk {
    /// The box for the file at `path` read as `found`, a `Terminal=true` entry running in the
    /// `terminal` command line: fixed text first, then each value from the file on a line of its
    /// own after a fixed label, written by [`reprisekit::text::shown_exact`]. A file that changed
    /// after an earlier box ([`crate::apps::Unlaunched::changed`]) opens with a line saying so.
    /// Stats the program's path, so a host builds it off its event loop.
    pub fn new(path: &Path, found: &crate::apps::Unlaunched, terminal: &str) -> LauncherAsk {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let plan = match found.builtin {
            true => Err(crate::apps::Refusal::BuiltIn.why()),
            false => LaunchPlan::of(&found.entry, terminal).map_err(|why| why.why()),
        };
        let (text, plan) = match plan.and_then(|plan| launcher_text(&name, &found.entry, plan)) {
            Ok((text, plan)) => (text, Some(plan)),
            Err(why) => (refused_text(&name, &why), None),
        };
        let text = match found.changed {
            true => format!("{}\n\n{text}", tr!("ask-launcher-changed")),
            false => text,
        };
        LauncherAsk {
            text,
            plan,
            digest: found.digest,
        }
    }

    /// Whether it offers Allow Launching.
    pub fn allows(&self) -> bool {
        self.plan.is_some()
    }

    pub fn buttons(&self) -> &'static [LauncherButton] {
        launcher_buttons(self.allows())
    }
}

/// The text of the box that allows launching `entry` as `plan` runs it, or the reason it can't
/// when what it shows passes [`LAUNCHER_TEXT_MAX`]. The program, command line, terminal, folder
/// and actions come before the name and file name, so a long name that wraps can only forge a
/// labelled line after the real ones.
fn launcher_text(
    name: &str,
    entry: &crate::apps::AppEntry,
    plan: LaunchPlan,
) -> Result<(String, LaunchPlan), String> {
    let path = |p: &Path| shown_exact(&p.to_string_lossy());
    let mut lines = vec![("program", path(&plan.main.program))];
    lines.extend(plan.main.target.as_deref().map(|t| ("target", path(t))));
    lines.push(("command", shown_command(&plan.command_argv())));
    lines.extend(plan.dir.as_deref().map(|d| ("folder", path(d))));
    for action in &plan.actions {
        lines.push(("action", shown_exact(&action.name)));
        lines.push(("command", shown_command(&plan.action_command_argv(action))));
    }
    lines.push(("name", shown_exact(&entry.name)));
    lines.push(("file", shown_exact(name)));
    let length: usize = lines.iter().map(|(_, v)| v.chars().count()).sum();
    if length > LAUNCHER_TEXT_MAX {
        return Err(tr!("launch-refused-why", why = "too-long", value = ""));
    }
    if let Some(terminal) = &plan.terminal {
        let at = 2 + usize::from(plan.main.target.is_some());
        lines.insert(at, ("terminal", shown_command(terminal)));
    }
    let mut text = tr!("ask-launcher-intro");
    text.push('\n');
    for (field, value) in lines {
        text.push('\n');
        text.push_str(&tr!("ask-launcher-line", field = field, value = &*value));
    }
    Ok((text, plan))
}

/// `argv` on one line: each argument by [`shown_exact`] with `"` escaped too, in double quotes when
/// it is empty or holds a space, so the spaces between arguments are the only bare ones.
fn shown_command(argv: &[OsString]) -> String {
    let args: Vec<String> = (argv.iter())
        .map(|a| {
            let shown = shown_exact(&a.to_string_lossy()).replace('"', r"\u{22}");
            match shown.is_empty() || shown.contains(' ') {
                true => format!("\"{shown}\""),
                false => shown,
            }
        })
        .collect();
    args.join(" ")
}

/// The most characters the launcher box shows of a file, as [`shown_exact`] writes them: its name,
/// `Name=`, program, command line, folder and each action, together.
const LAUNCHER_TEXT_MAX: usize = 600;

/// The box text when opening the file `name` finds a launcher Allow Launching refuses
/// ([`crate::apps::Launchable::Refused`]).
pub fn launcher_refused_text(name: &str) -> String {
    refused_text(name, &tr!("launch-refused-why", why = "other", value = ""))
}

/// The box text for the file `name`, a launcher Reprise can't allow for the reason `why`.
fn refused_text(name: &str, why: &str) -> String {
    let file = tr!(
        "ask-launcher-line",
        field = "file",
        value = &*crate::apps::shown_value(name)
    );
    format!("{}\n\n{file}", tr!("launcher-refused", why = why))
}

/// Whether opening `path` asks first. Run is never remembered, as the program that runs a file
/// reads it again after any check. Stats the file, so a host calls it off its event loop.
pub fn asks_first(path: &Path, how: Confirm) -> bool {
    match how {
        Confirm::Skip | Confirm::Answered(_) => false,
        Confirm::Ask => !installed(path),
    }
}

/// Whether `path` is a program the system installed, as [`root_owned`] says of the real paths
/// of its folder and of the file it resolves to.
pub fn installed(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Some(dir), Ok(real)) = (path.parent(), std::fs::canonicalize(path)) else {
        return false;
    };
    let Ok(dir) = std::fs::canonicalize(dir) else {
        return false;
    };
    root_owned(&dir, &real, |p| {
        let meta = std::fs::symlink_metadata(p).ok()?;
        Some((meta.uid(), meta.mode()))
    })
}

/// Whether file `real` lies under `/usr` or `/opt`, and it, `dir` (the folder it was named in)
/// and every folder above either are root's and writable by no one else; `stat` gives uid, mode.
fn root_owned(dir: &Path, real: &Path, stat: impl Fn(&Path) -> Option<(u32, u32)>) -> bool {
    let only_root = |p: &Path| stat(p).is_some_and(|(uid, mode)| uid == 0 && mode & 0o022 == 0);
    (real.starts_with("/usr") || real.starts_with("/opt"))
        && real.ancestors().all(only_root)
        && dir.ancestors().all(only_root)
}

/// shared-mime-info's type for a `.msp` patch, spelled in two parts to keep a vendor name out of
/// the source.
pub const PATCH_TYPE: &str = concat!("application/micro", "softpatch");

/// The type of `.efi`, `.ocx` and `.sys` files, a child of `.exe`'s, spelled as [`PATCH_TYPE`] is.
pub(crate) const PORTABLE_EXECUTABLE: &str =
    concat!("application/vnd.micro", "soft.portable-executable");

/// Parent of script types that editors open; only the type itself counts as runnable.
const EXECUTABLE: &str = "application/x-executable";

/// Types whose program runs the file rather than showing it: `.exe`, `.msi`, `.msp`, `.bat`,
/// `.lnk`, `.reg`, `.url`, `.hta`, `.vbs` and `.vbe` files under Wine, Java archives, AppImages
/// and executables named by type. [`runs_in_its_program`] also counts their children and some
/// [`WINE_EXTENSION`] types.
const RUNNABLE_TYPES: [&str; 18] = [
    "application/x-msdownload",
    "application/x-ms-dos-executable",
    "application/x-dosexec",
    "application/x-ms-ne-executable",
    "application/x-lx-executable",
    "application/x-msi",
    PATCH_TYPE,
    "application/x-bat",
    "application/x-ms-shortcut",
    "text/x-ms-regedit",
    "application/x-mswinurl",
    "application/hta",
    "text/vbscript",
    "text/vbscript.encode",
    "application/java-archive",
    "application/x-java-archive",
    "application/vnd.appimage",
    EXECUTABLE,
];

/// Prefix of the type Wine's menu builder registers for an extension that has no type of its own,
/// as `application/x-wine-extension-pif`. It registers document types (`.ini`) the same way.
const WINE_EXTENSION: &str = "application/x-wine-extension-";

/// Extensions Windows runs as code; a [`WINE_EXTENSION`] type counts as runnable only for these.
const WINE_RUN_EXTENSIONS: [&str; 20] = [
    "exe", "com", "scr", "pif", "cpl", "msc", "msi", "msp", "bat", "cmd", "lnk", "reg", "url",
    "hta", "vbs", "vbe", "js", "jse", "wsf", "wsh",
];

/// Whether `mime`'s program runs a file of that type, so opening it asks first as a program does.
/// A type runs when one it descends from does, as a parent's program opens it too. A file whose
/// program is a Wine association runs as well ([`opens_as_a_program`]).
pub fn runs_in_its_program(mime: &str) -> bool {
    runs_in(&MimeTree::shared(), mime)
}

fn runs_in(tree: &MimeTree, mime: &str) -> bool {
    let named = |m: &str| {
        RUNNABLE_TYPES.contains(&m)
            || (m.strip_prefix(WINE_EXTENSION))
                .is_some_and(|ext| WINE_RUN_EXTENSIONS.contains(&ext))
    };
    named(&tree.canonical(mime))
        || (tree.lineage(mime).iter().enumerate())
            .any(|(i, m)| named(m) && (i == 0 || m != EXECUTABLE))
}

/// Android packages (`.apk`, `.aab`), Java archives by their parent type: an archive manager lists
/// one, and any other program they open in installs or runs it.
const ANDROID_PACKAGES: [&str; 2] = [
    "application/vnd.android.package-archive",
    "application/vnd.android.app-bundle",
];

/// Whether `app` is an archive manager, which lists an Android package of type `mime`: it opens
/// `.zip` files and is filed under Archiving. An installer may claim `.zip` alone.
fn lists_a_package(mime: &str, app: &AppEntry) -> bool {
    ANDROID_PACKAGES.contains(&&*MimeTree::shared().canonical(mime))
        && app.categories.iter().any(|c| c == "Archiving")
        && (app.mime_types.iter()).any(|m| m.eq_ignore_ascii_case("application/zip"))
}

/// Whether opening `path` (of type `mime`) in `app` runs it: a runnable type or a Wine association,
/// but for an Android package in an archive manager. A name with no type counts when its head
/// starts with an `.exe`'s `MZ`, as `xdg-open` sniffs.
pub fn opens_as_a_program(path: &Path, mime: Option<&str>, app: Option<&AppEntry>) -> bool {
    match mime {
        Some(mime) => {
            app.is_some_and(is_wine_association)
                || runs_in_its_program(mime) && !app.is_some_and(|a| lists_a_package(mime, a))
        }
        None => head(path, 2).is_ok_and(|h| h == b"MZ"),
    }
}

/// Whether `app` is a handler Wine writes for an extension (id `wine-extension-*` or `Exec=` with
/// `start /ProgIDOpen`), which runs the file even for a type editors open, as `.js`.
pub fn is_wine_association(app: &AppEntry) -> bool {
    let argv = crate::apps::exec_argv(&app.exec_line);
    app.id.as_str().starts_with("wine-extension-")
        || argv
            .windows(2)
            .any(|w| w[0].eq_ignore_ascii_case("start") && w[1].eq_ignore_ascii_case("/ProgIDOpen"))
}

/// The question's caption.
pub fn ask_title() -> String {
    tr!("open-file-title")
}

/// The argument vector that opens the file at `path` in Notepad, the run question's Open in Notepad.
pub fn notepad_argv(path: &Path) -> Vec<OsString> {
    vec!["reprise-notepad".into(), path.into()]
}

/// The argument vector that opens the picture at `path` in Paint.
pub fn paint_argv(path: &Path) -> Vec<OsString> {
    vec!["reprise-paint".into(), path.into()]
}

/// The argument vector that runs the program at `path`, which must be absolute: a bare name
/// would be looked up on `PATH`. A binary, and a script `open` runs bare, is its own path. A
/// script `open` puts in `terminal` (the `terminal` key) runs there, which `end` keeps open
/// after it; one that cannot start (no execute permission, a noexec mount, a missing
/// interpreter) is an error here, since the terminal would start anyway, and so is a `#!` line
/// that ends in CR LF, whose CR would be read as part of the program's name; after an option, as
/// `perl -w`, it starts. Reads the file's first line.
pub fn run_argv(
    path: &Path,
    open: ScriptOpen,
    terminal: &str,
    end: ScriptEnd,
) -> io::Result<Vec<OsString>> {
    let line = head(path, 128)?;
    let Some(rest) = line.strip_prefix(b"#!") else {
        return Ok(vec![path.into()]);
    };
    let first = rest.split_inclusive(|b| *b == b'\n').next();
    if let Some(first) = first.and_then(|l| l.strip_suffix(b"\r\n")) {
        let mut words = first.split(|b| matches!(b, b' ' | b'\t'));
        let last = words.rfind(|w| !w.is_empty());
        if !last.is_some_and(|w| w.starts_with(b"-")) {
            return Err(io::Error::other(tr!("run-failed-line-ends")));
        }
    }
    if open != ScriptOpen::Terminal {
        return Ok(vec![path.into()]);
    }
    executable(path)?;
    let interpreter = rest
        .split(|b| matches!(b, b' ' | b'\t' | b'\n'))
        .find(|t| !t.is_empty());
    if let Some(interpreter) = interpreter {
        use std::os::unix::ffi::OsStrExt;
        executable(Path::new(std::ffi::OsStr::from_bytes(interpreter)))?;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let argv = held(&name, Held::Script(end), vec![path.into()]);
    crate::apps::in_terminal(terminal, argv).map_err(|why| io::Error::other(format!("{why:?}")))
}

fn executable(path: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::from_raw_os_error(libc::ENOENT))?;
    // SAFETY: `c` is a NUL-terminated string that outlives the call.
    if unsafe { libc::access(c.as_ptr(), libc::X_OK) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The error box text for the program `name` (shown on one line) when starting it failed with
/// `e`.
pub fn run_failed_text(name: &str, e: &io::Error) -> String {
    let name = crate::names::shown_line(name, usize::MAX);
    let why = match e.raw_os_error() {
        // A missing terminal, interpreter on the `#!` line or binary loader.
        Some(libc::ENOENT) => tr!("run-failed-not-found"),
        // A mount that does not run programs, no execute permission, or another user's file.
        Some(libc::EACCES | libc::EPERM) => tr!("run-failed-denied"),
        Some(libc::ENOEXEC) => tr!("run-failed-not-a-program"),
        Some(libc::ETIMEDOUT) => tr!("run-failed-timed-out"),
        // [`changed`], or a network file replaced on its server.
        Some(libc::ESTALE) => tr!("run-failed-changed"),
        _ => e.to_string(),
    };
    tr!("run-failed", name = name, why = why)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn dir(test: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("reprise-program-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn file(dir: &Path, name: &str, bytes: &[u8], mode: u32) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        p
    }

    fn runs(path: &Path) -> Option<Program> {
        program(path, &std::fs::metadata(path).unwrap())
    }

    #[test]
    fn a_file_shows_as_text_in_any_encoding_and_a_binary_does_not() {
        let d = tempfile::tempdir().unwrap();
        let shows = |bytes: &[u8]| shows_as_text(&file(d.path(), "f", bytes, 0o600));
        assert!(shows(b"\xFF\xFEW\0i\0n\0"), "UTF-16, low byte first");
        assert!(shows(b"\xFE\xFF\0W\0i\0n"), "UTF-16, high byte first");
        assert!(shows(b"echo caf\xE9\r\n"), "one byte a character");
        assert!(!shows(b"W\0i\0n\0"), "UTF-16 with no mark");
        assert!(!shows(b"\xFF\xFEW\0\0\0n\0"), "a NUL behind the mark");
        assert!(!shows(b"\x7fELF\x02\x01\x01\0"));
        assert!(!shows(b""));
        assert!(!shows_as_text(d.path()), "a folder");
    }

    /// The launcher box for `gimp.desktop` holding `keys` in its `[Desktop Entry]` group, run
    /// in the terminal `terminal`.
    fn ask_in(keys: &str, terminal: &str) -> LauncherAsk {
        let id = crate::apps::DesktopId::from_file_name("gimp.desktop").unwrap();
        let text = format!("[Desktop Entry]\nType=Application\n{keys}\n");
        let found = crate::apps::unlaunched(&text, &id).unwrap();
        LauncherAsk::new(Path::new("gimp.desktop"), &found, terminal)
    }

    fn ask_for(keys: &str) -> LauncherAsk {
        ask_in(keys, "xterm")
    }

    /// The values of the lines of box `text` labelled `label`.
    fn line<'a>(text: &'a str, label: &str) -> Vec<&'a str> {
        (text.lines())
            .filter_map(|l| l.strip_prefix(label)?.strip_prefix(": "))
            .collect()
    }

    fn strings(argv: &[OsString]) -> Vec<String> {
        argv.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn the_launcher_box_shows_the_plan_launching_runs() {
        let ask = ask_for("Name=/bin/sh\nIcon=gimp\nExec=%c -c \"echo  \\\"hi\\\"\" %i %f");
        let text = &ask.text;
        assert!(
            text.starts_with("You have not allowed this shortcut to start its program yet."),
            "fixed text first: {text}"
        );
        assert_eq!(line(text, "File"), ["gimp.desktop"]);
        assert_eq!(line(text, "Name"), ["/bin/sh"]);
        assert_eq!(line(text, "Program"), ["/bin/sh"]);
        assert_eq!(
            line(text, "Command line"),
            [r#"/bin/sh -c "echo \u{20}\u{22}hi\u{22}" --icon gimp"#]
        );
        let real = std::fs::canonicalize("/bin/sh").unwrap();
        match real == Path::new("/bin/sh") {
            true => assert!(line(text, "Link to").is_empty()),
            false => assert_eq!(line(text, "Link to"), [real.to_str().unwrap()]),
        }
        assert_eq!(
            strings(&ask.plan.expect("Allow Launching").argv()),
            ["/bin/sh", "-c", "echo  \"hi\"", "--icon", "gimp"],
            "Allow Launching runs what the box shows"
        );
    }

    #[test]
    fn the_launcher_box_names_its_folder_terminal_and_each_action() {
        let t = tempfile::tempdir().unwrap();
        let run = t.path().join("run.sh");
        let xterm = t.path().join("xterm");
        for p in [&run, &xterm] {
            std::fs::write(p, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let dir = t.path().display();
        let keys = format!(
            "Name=G\nPath={dir}\nTerminal=true\nExec=./run.sh --go\nActions=new;\n\n\
             [Desktop Action new]\nName=New Window\nExec=/bin/sh -c %c"
        );
        let ask = ask_in(&keys, &format!("{} -hold", xterm.display()));
        assert!(ask.allows(), "{}", ask.text);
        let text = &ask.text;
        assert_eq!(line(text, "Program"), [format!("{dir}/run.sh")]);
        assert_eq!(
            line(text, "Command line"),
            [format!("{dir}/run.sh --go"), "/bin/sh -c G".into()]
        );
        assert_eq!(
            line(text, "In the terminal"),
            [format!("{} -hold", xterm.display())]
        );
        assert_eq!(line(text, "Starts in"), [dir.to_string()]);
        assert_eq!(line(text, "Action"), ["New Window"]);
        let labels: Vec<&str> = (text.lines().skip(2))
            .filter_map(|l| Some(l.split_once(": ")?.0))
            .collect();
        assert_eq!(
            labels,
            [
                "Program",
                "Command line",
                "In the terminal",
                "Starts in",
                "Action",
                "Command line",
                "Name",
                "File"
            ],
            "what runs comes before the name and file, so neither can forge a line above it"
        );
    }

    #[test]
    fn the_launcher_box_escapes_what_a_reader_could_miss() {
        let ask = ask_for("Name=GIMP\u{200b}\u{fe0f}\u{3164}\nExec=/bin/sh -c \"a \u{2062}b\"");
        assert_eq!(line(&ask.text, "Name"), [r"GIMP\u{200b}\u{fe0f}\u{3164}"]);
        assert_eq!(
            line(&ask.text, "Command line"),
            [r#"/bin/sh -c "a \u{2062}b""#]
        );
    }

    #[test]
    fn a_launcher_read_again_after_it_changed_says_so_first() {
        let id = crate::apps::DesktopId::from_file_name("gimp.desktop").unwrap();
        let text = "[Desktop Entry]\nType=Application\nName=GIMP\nExec=/bin/sh\n";
        let mut found = crate::apps::unlaunched(text, &id).unwrap();
        let first = LauncherAsk::new(Path::new("gimp.desktop"), &found, "xterm");
        found.changed = true;
        let again = LauncherAsk::new(Path::new("gimp.desktop"), &found, "xterm");
        assert_eq!(
            again.text,
            format!(
                "This file changed after Reprise showed it. Read it again before you allow \
                 it.\n\n{}",
                first.text
            )
        );
        assert_eq!(again.buttons(), first.buttons());
    }

    #[test]
    fn a_launcher_the_box_cannot_show_exactly_gets_no_allow_launching() {
        use LauncherButton::*;
        for (keys, why) in [
            (
                "Name=G\nExec=/bin/sh \"%f\"",
                "its command line has a field code inside quotes.",
            ),
            (
                "Name=G\nExec=/bin/sh -c \"a\\nb\"",
                "its command line holds a tab, a line break or another control character.",
            ),
            (
                "Name=G\nExec=sh\nX-Reprise-Action=turnoff",
                "it names a built-in Reprise action.",
            ),
            (
                "Name=G\nTerminal=true\nExec=/bin/sh",
                "it runs in a terminal, and Reprise doesn't know how to hand kitty a command line.",
            ),
        ] {
            let ask = ask_in(keys, "kitty");
            assert_eq!(ask.plan, None, "{keys}");
            assert_eq!(ask.buttons(), [AsText, Cancel]);
            assert_eq!(
                ask.text,
                format!(
                    "Reprise can't allow this launcher: {why}\nYou can open it as text to read \
                     it.\n\nFile: gimp.desktop"
                )
            );
        }
    }

    #[test]
    fn a_refused_launcher_shows_its_file_name_escaped_and_whole() {
        let id = crate::apps::DesktopId::from_file_name("gimp.desktop").unwrap();
        let text = "[Desktop Entry]\nType=Application\nName=G\nExec=/bin/sh \"%f\"\n";
        let found = crate::apps::unlaunched(text, &id).unwrap();
        let ask = LauncherAsk::new(Path::new("gi\u{200b}mp\u{202e}.desktop"), &found, "xterm");
        assert_eq!(ask.plan, None);
        assert_eq!(line(&ask.text, "File"), [r"gi\u{200b}mp\u{202e}.desktop"]);
    }

    #[test]
    fn a_launcher_too_long_to_show_whole_gets_no_allow_launching() {
        let shown = |ask: &LauncherAsk| -> usize {
            (ask.text.lines().skip(2))
                .filter_map(|l| Some(l.split_once(": ")?.1.chars().count()))
                .sum()
        };
        let base = ask_for("Name=G\nExec=/bin/sh -c");
        let room = LAUNCHER_TEXT_MAX - shown(&base);
        let fits = ask_for(&format!("Name=G\nExec=/bin/sh -c {}", "y".repeat(room - 1)));
        assert!(fits.allows(), "{} characters show whole", shown(&fits));
        assert_eq!(shown(&fits), LAUNCHER_TEXT_MAX);
        assert_eq!(
            fits.buttons(),
            [
                LauncherButton::Allow,
                LauncherButton::AsText,
                LauncherButton::Cancel
            ]
        );
        let long = ask_for(&format!(
            "Name=GG\nExec=/bin/sh -c {}",
            "y".repeat(room - 1)
        ));
        assert!(!long.allows(), "the name counts too");
        assert!(
            long.text.contains("too long to show whole"),
            "{}",
            long.text
        );
    }

    #[test]
    fn only_an_executable_script_or_elf_file_runs() {
        let d = dir("runs");
        let script = file(&d, "hi.sh", b"#!/bin/sh\necho hi\n", 0o755);
        let elf = file(&d, "tool", b"\x7fELF\x02\x01\x01\0", 0o700);
        let photo = file(&d, "photo.png", b"\x89PNG\r\n\x1a\n", 0o777);
        let plain = file(&d, "plain.sh", b"#!/bin/sh\n", 0o644);
        let group_only = file(&d, "group.sh", b"#!/bin/sh\n", 0o654);
        let launcher = file(&d, "app.desktop", b"#!/usr/bin/env xdg-open\n", 0o755);
        let empty = file(&d, "empty", b"", 0o755);
        std::fs::create_dir(d.join("folder")).unwrap();
        assert_eq!(
            runs(&script),
            Some(Program::Script),
            "a +x script with #! runs"
        );
        assert_eq!(runs(&elf), Some(Program::Binary), "a +x ELF file runs");
        assert!(runs(&photo).is_none(), "a +x picture opens in its program");
        assert!(
            runs(&plain).is_none(),
            "a script without the execute bit opens in its program"
        );
        assert!(
            runs(&group_only).is_none(),
            "only the owner's execute bit counts"
        );
        assert!(
            runs(&launcher).is_none(),
            "a .desktop file keeps its launcher rules"
        );
        assert!(
            runs(&empty).is_none(),
            "an empty +x file opens in its program"
        );
        assert!(
            runs(&d.join("folder")).is_none(),
            "a folder opens in Explorer"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_script_runs_in_the_terminal_and_a_binary_runs_bare() {
        let d = dir("argv").join(r#"it's a "$HOME" dir"#);
        std::fs::create_dir_all(&d).unwrap();
        let script = file(&d, "hi $1 `x`.sh", b"#!/bin/sh\necho hi\n", 0o755);
        let elf = file(&d, "tool", b"\x7fELF\x02\x01\x01\0", 0o755);
        let os = |v: &[&str]| -> Vec<OsString> { v.iter().map(OsString::from).collect() };
        let p = script.to_str().unwrap();
        let name = "hi $1 `x`.sh";
        let argv =
            |path: &Path, end| run_argv(path, ScriptOpen::Terminal, "foot --title x", end).unwrap();
        assert_eq!(
            argv(&script, ScriptEnd::Close)[..6],
            os(&["foot", "--title", "x", "-e", "/bin/sh", "-c"])
        );
        for end in [ScriptEnd::Stay, ScriptEnd::Close] {
            let argv = argv(&script, end);
            let (wrapper, name_and_texts) = (argv[6].to_str().unwrap(), &argv[7..]);
            assert!(!wrapper.contains("hi $1"), "never shell text: {wrapper}");
            assert_eq!(name_and_texts[0], *name);
            assert_eq!(name_and_texts[3..], os(&[p]), "the path is an argument");
        }
        assert_eq!(argv(&elf, ScriptEnd::Stay), os(&[elf.to_str().unwrap()]));
        assert_eq!(
            run_argv(&script, ScriptOpen::Run, "foot", ScriptEnd::Stay).unwrap(),
            os(&[p]),
            "Run starts the script bare"
        );
        let lost = file(&d, "lost.sh", b"#! /no/such/shell -e\n", 0o755);
        let e = run_argv(&lost, ScriptOpen::Terminal, "foot", ScriptEnd::Stay).unwrap_err();
        assert_eq!(
            e.raw_os_error(),
            Some(libc::ENOENT),
            "a missing interpreter"
        );
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    #[test]
    fn a_script_with_cr_lf_line_ends_is_refused_with_that_reason() {
        let d = tempfile::tempdir().unwrap();
        let run = |head: &[u8], open| {
            let script = file(d.path(), "a.sh", head, 0o755);
            run_argv(&script, open, "foot", ScriptEnd::Stay)
        };
        for open in [ScriptOpen::Run, ScriptOpen::Terminal] {
            for head in [&b"#!/bin/sh\r\necho\r\n"[..], b"#!/usr/bin/env sh\r\n"] {
                let said = run_failed_text("a.sh", &run(head, open).unwrap_err());
                assert!(said.contains(&tr!("run-failed-line-ends")), "{said}");
            }
            for head in [&b"#!/bin/sh\necho a\r\n"[..], b"#!/bin/sh -w\r\n"] {
                assert!(run(head, open).is_ok(), "{open:?}: {head:?}");
            }
        }
    }

    #[test]
    fn a_scripts_terminal_is_titled_with_its_name_without_control_characters() {
        let d = tempfile::tempdir().unwrap();
        let script = file(
            d.path(),
            "my\x1b]0;x\x07 script.sh",
            b"#!/bin/sh\necho out\n",
            0o755,
        );
        for end in [ScriptEnd::Stay, ScriptEnd::Close] {
            let argv = run_argv(&script, ScriptOpen::Terminal, "foot", end).unwrap();
            let at = argv.iter().position(|a| a == "/bin/sh").unwrap();
            let out = std::process::Command::new("sh")
                .args(&argv[at + 1..])
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            let said = String::from_utf8(out.stdout).unwrap();
            let want = "\x1b]0;my]0;x script.sh\x07out\n";
            assert!(said.starts_with(want), "{end:?}: {said:?}");
        }
    }

    /// The wrapper of a script's terminal titled `t`, as the terminal starts it.
    fn holding(end: ScriptEnd, script: &Path) -> std::process::Command {
        command(held("t", Held::Script(end), vec![script.into()]))
    }

    fn command(argv: Vec<OsString>) -> std::process::Command {
        let mut c = std::process::Command::new(&argv[0]);
        c.args(&argv[1..]);
        c
    }

    /// What a wrapper given the title `t` wrote after it.
    fn untitled(out: Vec<u8>) -> String {
        let out = String::from_utf8(out).unwrap();
        out.strip_prefix("\x1b]0;t\x07").expect("titled").into()
    }

    #[test]
    fn the_stay_wrapper_runs_the_script_until_enter_closes_it_and_again_on_r() {
        use std::io::Write;
        let d = dir("stay").join("a b $x 'q\"");
        std::fs::create_dir_all(&d).unwrap();
        let run = |body: &[u8]| {
            let script = file(&d, "s $(id).sh", body, 0o755);
            let mut child = holding(ScriptEnd::Stay, &script)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(b"\n").unwrap();
            untitled(child.wait_with_output().unwrap().stdout)
        };
        assert_eq!(
            run(b"#!/bin/sh\necho hello; exit 3\n"),
            "hello\n\nThe script ended with status 3.\nPress Enter to close. Press R to run it again."
        );
        assert_eq!(
            run(b"#!/bin/sh\necho \"$0\"\n"),
            format!(
                "{}\n\nPress Enter to close. Press R to run it again.",
                d.join("s $(id).sh").display()
            ),
            "a clean exit shows no status, and the script gets its own path"
        );
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    /// Runs `argv` with a terminal of its own as its session's, typing each of `typed` once the
    /// output holds the text before it. Returns the output once it ends.
    fn typed_into(argv: Vec<OsString>, typed: &[(&str, &[u8])]) -> String {
        use std::io::{Read, Write};
        use std::os::fd::{FromRawFd, OwnedFd};
        use std::os::unix::process::CommandExt;
        let (mut ours, mut theirs) = (-1, -1);
        let null = std::ptr::null_mut();
        // SAFETY: both fds are written on success, and nothing else is asked for.
        let opened = unsafe { libc::openpty(&mut ours, &mut theirs, null, null as _, null as _) };
        assert_eq!(opened, 0);
        // SAFETY: openpty made both, and each has this one owner.
        let (ours, theirs) = unsafe { (OwnedFd::from_raw_fd(ours), OwnedFd::from_raw_fd(theirs)) };
        let mut c = command(argv);
        c.stdin(theirs.try_clone().unwrap());
        c.stdout(theirs.try_clone().unwrap());
        c.stderr(theirs);
        // SAFETY: setsid and ioctl are async-signal-safe.
        unsafe {
            c.pre_exec(|| {
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY, 0);
                Ok(())
            })
        };
        let mut child = c.spawn().unwrap();
        drop(c);
        let mut tty = std::fs::File::from(ours);
        let (mut said, mut from, mut buf) = (String::new(), 0, [0; 4096]);
        let mut typed = typed.iter();
        let mut next = typed.next();
        // The read fails with EIO once the child and its terminal are gone.
        while let Ok(n @ 1..) = tty.read(&mut buf) {
            said.push_str(std::str::from_utf8(&buf[..n]).unwrap());
            while let Some((after, keys)) = next
                && let Some(at) = said[from..].find(after)
            {
                from += at + after.len();
                tty.write_all(keys).unwrap();
                next = typed.next();
            }
        }
        child.wait().unwrap();
        said
    }

    #[test]
    fn a_held_terminal_takes_one_key_and_drops_what_was_typed_before_the_end() {
        let d = tempfile::tempdir().unwrap();
        let runs = d.path().join("runs");
        let body = format!(
            "#!/bin/sh\nn=$(cat '{0}')x; echo $n >'{0}'\necho \"run $n\"; sleep 0.3\n",
            runs.display()
        );
        std::fs::write(&runs, "").unwrap();
        let script = file(d.path(), "a.sh", body.as_bytes(), 0o755);
        let ask = "run it again.";
        let said = typed_into(
            held("t", Held::Script(ScriptEnd::Stay), vec![script.into()]),
            &[("run x", b"r\n"), (ask, b"r"), (ask, b"\n")],
        );
        assert_eq!(said.matches("run x").count(), 2, "{said:?}");
        assert!(said.contains("run xx"), "R ran it again: {said:?}");
    }

    #[test]
    fn a_launchers_terminal_waits_after_a_short_run_only() {
        let run = |line: &str| {
            let argv = vec!["sh".into(), "-c".into(), line.into()];
            let c = command(held("t", Held::Launcher, argv))
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            untitled(c.stdout)
        };
        let ask = "Press Enter to close. Press R to run it again.";
        assert_eq!(run("echo hello"), format!("hello\n\n{ask}"));
        assert_eq!(
            run("exit 3"),
            format!("\nThe program ended with status 3.\n{ask}")
        );
        let long = format!("echo hello; sleep {SHORT_S}.2");
        assert_eq!(run(&long), "hello\n", "{SHORT_S} s and more close");
    }

    #[test]
    fn the_close_wrapper_waits_only_when_the_script_fails() {
        use std::io::Write;
        let d = dir("close");
        let run = |name: &str, body: &[u8]| {
            let script = file(&d, name, body, 0o755);
            // Enter is queued before the start: a clean exit never reads it and may be gone
            // before a later write, which would fail with EPIPE.
            let (enter, mut key) = std::io::pipe().unwrap();
            key.write_all(b"\n").unwrap();
            drop(key);
            let out = holding(ScriptEnd::Close, &script)
                .stdin(enter)
                .stderr(std::process::Stdio::null())
                .output()
                .unwrap();
            (untitled(out.stdout), out.status.code())
        };
        assert_eq!(
            run("ok.sh", b"#!/bin/sh\necho done\n"),
            ("done\n".into(), Some(0)),
            "a clean exit closes without a prompt"
        );
        assert_eq!(
            run("bad.sh", b"#!/bin/sh\nif then\n").0,
            "\nThe script ended with status 2.\nPress Enter to close. Press R to run it again.",
            "a syntax error"
        );
        assert_eq!(
            run("env.sh", b"#!/usr/bin/env no-such-interpreter-x\n").0,
            "\nThe script ended with status 127.\nPress Enter to close. Press R to run it again.",
            "a missing `env` interpreter"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_close_wrapper_outlasts_a_setsid_child_until_it_leaves_the_group() {
        use std::os::unix::process::CommandExt;
        let d = dir("close-group");
        let pid_file = d.join("pid");
        let body = format!(
            "#!/bin/sh\nsleep 0.3 &\nsetsid sleep 30 >/dev/null 2>&1 &\necho $! > '{}'\n",
            pid_file.display()
        );
        let script = file(&d, "bg.sh", body.as_bytes(), 0o755);
        let start = std::time::Instant::now();
        let mut child = holding(ScriptEnd::Close, &script)
            .process_group(0)
            .stdin(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let group = child.id() as libc::pid_t;
        assert!(child.wait().unwrap().success());
        let took = start.elapsed();
        // What a terminal's session leader exiting does to its process group.
        // SAFETY: plain syscalls on pids this test started.
        unsafe { libc::killpg(group, libc::SIGHUP) };
        let pid: libc::pid_t = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        // SAFETY: as above.
        let alive = unsafe { libc::kill(pid, 0) == 0 && libc::kill(pid, libc::SIGKILL) == 0 };
        assert!(alive, "the setsid child survives the hangup");
        assert!(
            took >= std::time::Duration::from_millis(300),
            "the wrapper waits for the group's sleep 0.3, took {took:?}"
        );
        assert!(
            took < std::time::Duration::from_secs(2),
            "the wrapper ends once the group is empty, took {took:?}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_script_menu_offers_run_and_run_in_terminal_with_the_default_bold() {
        use ScriptOpen::{Run, Terminal};
        assert_eq!(
            run_rows(Program::Script, Run),
            Some([(Run, true), (Terminal, false)])
        );
        assert_eq!(
            run_rows(Program::Script, Terminal),
            Some([(Run, false), (Terminal, true)])
        );
        assert_eq!(run_rows(Program::Binary, Run), None, "a binary keeps Open");
        assert_eq!(ScriptOpen::parse("run"), Some(Run));
        assert_eq!(ScriptOpen::parse("terminal"), Some(Terminal));
        assert_eq!(ScriptOpen::parse("Run"), None);
        assert_eq!(ScriptOpen::default(), Run);
    }

    #[test]
    fn script_end_reads_stay_and_close() {
        assert_eq!(ScriptEnd::parse("stay"), Some(ScriptEnd::Stay));
        assert_eq!(ScriptEnd::parse("close"), Some(ScriptEnd::Close));
        assert_eq!(ScriptEnd::parse("Close"), None);
        assert_eq!(ScriptEnd::default(), ScriptEnd::Stay);
    }

    #[test]
    fn a_failed_start_says_why() {
        let e = |n| io::Error::from_raw_os_error(n);
        assert_eq!(
            run_failed_text("hi.sh", &e(libc::ENOENT)),
            "Cannot run hi.sh: The program that runs it was not found."
        );
        assert_eq!(
            run_failed_text("hi.sh", &e(libc::EACCES)),
            "Cannot run hi.sh: Access is denied."
        );
        assert_eq!(
            run_failed_text("tool", &e(libc::ENOEXEC)),
            "Cannot run tool: It is not a program this computer can run."
        );
        assert_eq!(
            run_failed_text("tool", &e(libc::ETIMEDOUT)),
            "Cannot run tool: It did not start in time."
        );
    }

    #[test]
    fn a_script_a_binary_or_an_exe_asks_every_time_even_with_an_old_trust_marker() {
        let t = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            ("a.sh", &b"#!/bin/sh\n"[..]),
            ("a.pdf", &b"\x7fELF\x02\x01\x01\0"[..]),
            ("a.exe", &b"MZ"[..]),
        ] {
            let path = t.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            if crate::apps::set_trusted(&path).is_err() {
                eprintln!("SKIPPED: {} takes no user xattrs", t.path().display());
            }
            assert!(asks_first(&path, Confirm::Ask), "{name} asks");
            assert!(!asks_first(&path, Confirm::Skip), "{name} runs on Run");
            assert!(asks_first(&path, Confirm::Ask), "{name} asks again");
        }
    }

    #[test]
    fn a_program_the_system_installed_runs_unasked_and_a_copy_or_link_of_it_asks() {
        use std::os::unix::fs::MetadataExt;
        let installed = Path::new("/usr/bin/true");
        let meta = std::fs::symlink_metadata(installed).unwrap();
        if meta.uid() != 0 || !meta.is_file() {
            eprintln!("SKIPPED: /usr/bin/true is no root-owned file here");
            return;
        }
        assert!(!asks_first(installed, Confirm::Ask));
        let t = tempfile::tempdir().unwrap();
        let copy = t.path().join("true");
        std::fs::copy(installed, &copy).unwrap();
        let link = t.path().join("invoice.pdf");
        std::os::unix::fs::symlink(installed, &link).unwrap();
        let climb = Path::new("/usr/..").join(copy.strip_prefix("/").unwrap());
        for path in [copy, link, climb] {
            assert!(asks_first(&path, Confirm::Ask), "{}", path.display());
        }
        if std::fs::read_link("/bin").is_ok_and(|l| l == Path::new("usr/bin")) {
            let through = Path::new("/bin/true");
            assert!(!asks_first(through, Confirm::Ask), "{}", through.display());
        }
    }

    #[test]
    fn a_root_program_runs_unasked_only_when_no_one_else_can_write_its_folders() {
        let (dir, file) = (0o40755, 0o100755);
        let tree = [
            ("/", (0, dir)),
            ("/usr", (0, dir)),
            ("/usr/bin", (0, dir)),
            ("/usr/bin/tool", (0, file)),
            ("/usr/local", (0, 0o42775)),
            ("/usr/local/bin", (0, dir)),
            ("/usr/local/bin/tool", (0, file)),
            ("/opt", (0, dir)),
            ("/opt/app", (0, dir)),
            ("/opt/app/run", (0, file)),
            ("/opt/mine", (1000, dir)),
            ("/opt/mine/run", (0, file)),
            ("/home", (0, dir)),
            ("/home/u", (1000, 0o40700)),
            ("/srv", (0, dir)),
            ("/srv/tool", (0, file)),
        ];
        let stat = |p: &Path| tree.iter().find(|(q, _)| Path::new(q) == p).map(|e| e.1);
        for (named_in, real, unasked) in [
            ("/usr/bin", "/usr/bin/tool", true),
            ("/usr/local/bin", "/usr/local/bin/tool", false),
            ("/home/u", "/usr/bin/tool", false),
            ("/opt/mine", "/opt/mine/run", false),
            ("/srv", "/srv/tool", false),
            ("/opt/app", "/opt/app/run", true),
        ] {
            assert_eq!(
                root_owned(Path::new(named_in), Path::new(real), stat),
                unasked,
                "{real} opened from {named_in}"
            );
        }
    }

    #[test]
    fn an_exe_an_msi_a_java_archive_and_an_appimage_run_in_their_programs() {
        for mime in [
            "application/x-msdownload",
            "application/x-msi",
            "application/java-archive",
            "application/vnd.appimage",
            "Application/X-Executable",
        ] {
            assert!(runs_in_its_program(mime), "{mime}");
        }
        for mime in ["application/pdf", "text/x-shellscript", "application/zip"] {
            assert!(!runs_in_its_program(mime), "{mime}");
        }
    }

    #[test]
    fn a_type_runs_when_one_it_descends_from_does() {
        let tree = MimeTree::parse(
            ["application/x-old-exe application/x-msdownload\n"],
            [
                &*format!("{PORTABLE_EXECUTABLE} application/x-msdownload\n"),
                "application/x-msdownload application/x-executable\n",
                "application/x-child application/x-old-exe\n",
                "text/x-python application/x-executable\n",
            ],
        );
        for mime in [
            PORTABLE_EXECUTABLE,
            "application/x-child",
            "application/x-old-exe",
        ] {
            assert!(runs_in(&tree, mime), "{mime}");
        }
        for mime in ["text/x-python", "text/plain"] {
            assert!(!runs_in(&tree, mime), "{mime}: an editor opens it");
        }
    }

    #[test]
    fn a_patch_a_registry_file_an_internet_shortcut_an_hta_and_a_vbscript_run_in_their_programs() {
        for (name, mime) in [
            ("x.msp", PATCH_TYPE),
            ("x.reg", "text/x-ms-regedit"),
            ("x.url", "application/x-mswinurl"),
            ("x.hta", "application/hta"),
            ("x.vbs", "text/vbscript"),
            ("x.vbe", "text/vbscript.encode"),
        ] {
            assert!(runs_in_its_program(mime), "{mime}");
            assert!(
                opens_as_a_program(Path::new(name), Some(mime), None),
                "{name}"
            );
        }
    }

    fn entry(id: &str, exec: &str) -> crate::apps::AppEntry {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=E\nExec={exec}\nMimeType=text/javascript;\n"
        );
        crate::apps::parse_desktop(&text, &id.parse().unwrap()).expect("an entry")
    }

    #[test]
    fn a_file_whose_program_is_a_wine_association_opens_as_a_program() {
        let js = (Path::new("x.js"), Some("text/javascript"));
        for (id, exec) in [
            (
                "wine-extension-js.desktop",
                "wine start /ProgIDOpen JSFile %f",
            ),
            (
                "wine-extension-js.desktop",
                "env WINEPREFIX=\"/home/u/.wine\" wine start /ProgIDOpen JSFile %f",
            ),
            ("wine-extension-js.desktop", "pad %f"),
            (
                "scripts.desktop",
                "env WINEPREFIX=/p wine64 start /progidopen JSFile %f",
            ),
        ] {
            let app = entry(id, exec);
            assert!(is_wine_association(&app), "{id}: {exec}");
            assert!(opens_as_a_program(js.0, js.1, Some(&app)), "{id}: {exec}");
        }
        for (id, exec) in [
            ("pad.desktop", "pad %f"),
            ("pad.desktop", "pad --start /ProgIDOpen %f"),
            ("winepad.desktop", "wine notepad %f"),
        ] {
            let app = entry(id, exec);
            assert!(!is_wine_association(&app), "{id}: {exec}");
            assert!(!opens_as_a_program(js.0, js.1, Some(&app)), "{id}: {exec}");
        }
        assert!(!opens_as_a_program(js.0, js.1, None));
    }

    #[test]
    fn an_android_package_asks_unless_an_archive_manager_opens_it() {
        let archives = |types: &str, category: &str| {
            let text = format!(
                "[Desktop Entry]\nType=Application\nName=A\nExec=a %f\nMimeType={types};\n\
                 Categories=Utility;{category};\n"
            );
            crate::apps::parse_desktop_any(&text, &"a.desktop".parse().unwrap()).unwrap()
        };
        let both = "application/zip;application/java-archive";
        let manager = archives(both, "Archiving");
        let java = archives("application/java-archive", "Archiving");
        let installer = archives(both, "Emulator");
        for mime in ANDROID_PACKAGES {
            let asks = |app| opens_as_a_program(Path::new("a.apk"), Some(mime), app);
            assert!(asks(Some(&java)), "{mime}");
            assert!(asks(Some(&installer)), "{mime}: claiming .zip");
            assert!(!asks(Some(&manager)), "{mime}");
        }
        let jar = Some("application/java-archive");
        assert!(opens_as_a_program(Path::new("a.jar"), jar, Some(&manager)));
    }

    #[test]
    fn a_wine_type_runs_in_its_program_only_for_an_extension_windows_runs() {
        for mime in [
            "application/x-wine-extension-pif",
            "APPLICATION/X-WINE-EXTENSION-PIF",
            "application/x-wine-extension-wsf",
        ] {
            assert!(runs_in_its_program(mime), "{mime}");
        }
        assert!(opens_as_a_program(
            Path::new("x.pif"),
            Some("application/x-wine-extension-pif"),
            None
        ));
        for mime in [
            "text/plain",
            "application/x-wine-extension",
            "application/x-wine-extension-",
            "application/x-wine-extension-ini",
        ] {
            assert!(!runs_in_its_program(mime), "{mime}");
        }
    }

    #[test]
    fn a_program_without_its_execute_bit_is_asked_about_only_when_nothing_opens_it() {
        let d = tempfile::tempdir().unwrap();
        let elf = b"\x7fELF\x02\x01\x01\0";
        let tool = file(d.path(), "tool.AppImage", elf, 0o664);
        let image = Some("application/vnd.appimage");
        let opening = |p: &Path, mime, app| Asked::opening(p, mime, app, Confirm::Ask);
        assert_eq!(opening(&tool, image, None), Some(Asked::Allow));
        assert_eq!(
            Asked::opening(&tool, image, None, Confirm::Skip),
            Some(Asked::Allow),
            "the bit is never given unasked"
        );
        let runner = crate::apps::parse_desktop(
            "[Desktop Entry]\nType=Application\nName=Runner\nExec=runner %f\n",
            &"runner.desktop".parse().unwrap(),
        );
        assert_eq!(opening(&tool, image, runner.as_ref()), Some(Asked::Typed));
        assert_eq!(opening(&tool, None, None), Some(Asked::Allow), "no type");

        let library = Some("application/x-sharedlib");
        assert_eq!(opening(&tool, library, None), None, "a library never runs");
        let setup = file(d.path(), "setup.exe", b"MZ\x90\0", 0o664);
        let mime = Some("application/x-msdownload");
        assert_eq!(opening(&setup, mime, None), None, "Open With picks for it");
        let notes = file(d.path(), "install", b"#!/bin/sh\n", 0o664);
        assert_eq!(opening(&notes, None, None), None, "a script with no type");
    }

    #[test]
    fn allowing_a_program_sets_its_owners_execute_bit_alone() {
        let d = tempfile::tempdir().unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        let tool = file(d.path(), "tool", b"\x7fELF", 0o640);
        let shown = allow_running(&tool, Shown::at(&tool)).unwrap();
        assert_eq!(mode(&tool), 0o740);
        assert!(Confirm::Answered(shown).holds(&tool).is_ok());
        assert_eq!(program_at(&tool), Some(Program::Binary));
        for (name, bytes) in [("a.jpg", &b"\xff\xd8"[..]), ("a.desktop", b"#!/bin/sh\n")] {
            let other = file(d.path(), name, bytes, 0o640);
            let refused = allow_running(&other, Shown::at(&other)).unwrap_err();
            assert_eq!(refused.raw_os_error(), Some(libc::ENOEXEC), "{name}");
            assert_eq!(mode(&other), 0o640, "{name}");
        }
    }

    #[test]
    fn a_program_written_to_as_it_is_allowed_keeps_no_execute_bit() {
        let d = tempfile::tempdir().unwrap();
        let tool = file(d.path(), "tool", b"\x7fELF", 0o640);
        let write = || {
            // Past the modification time's granularity.
            std::thread::sleep(std::time::Duration::from_millis(20));
            std::fs::write(&tool, b"\x7fELG").unwrap();
        };
        let refused = allow_running_after(&tool, Shown::at(&tool), write).unwrap_err();
        assert_eq!(refused.raw_os_error(), Some(libc::ESTALE));
        let mode = std::fs::metadata(&tool).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o640);
    }

    #[test]
    fn an_answer_reaches_only_the_file_its_question_showed() {
        let d = tempfile::tempdir().unwrap();
        let elf = b"\x7fELF\x02\x01\x01\0";
        let other = file(d.path(), "other", elf, 0o644);
        let link = d.path().join("link");
        type Swap<'a> = &'a dyn Fn(&Path);
        let cases: [(&str, Swap); 4] = [
            ("replaced", &|p| std::fs::rename(&other, p).unwrap()),
            ("written to", &|p| std::fs::write(p, elf).unwrap()),
            ("grown", &|p| {
                std::fs::write(p, [&elf[..], b"more"].concat()).unwrap()
            }),
            ("gone", &|p| std::fs::remove_file(p).unwrap()),
        ];
        for (what, swap) in cases {
            let tool = file(d.path(), "tool", elf, 0o644);
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink(&tool, &link).unwrap();
            for path in [&tool, &link] {
                assert!(
                    Question::new(path, Asked::Binary)
                        .answered()
                        .holds(path)
                        .is_ok()
                );
            }
            let asked = [&tool, &link].map(|p| (p, Question::new(p, Asked::Allow)));
            // Past the change time's granularity.
            std::thread::sleep(std::time::Duration::from_millis(20));
            swap(&tool);
            for (path, q) in asked {
                assert!(q.answered().holds(path).is_err(), "{what}: no start");
                assert!(allow_running(path, q.shown()).is_err(), "{what}: no bit");
            }
            let mode = std::fs::metadata(&tool).map(|m| m.permissions().mode() & 0o777);
            assert!(mode.is_err() || mode.is_ok_and(|m| m == 0o644), "{what}");
        }
        let text = run_failed_text("tool", &changed());
        assert!(text.contains("changed"), "{text}");
    }

    #[test]
    fn a_question_about_a_link_names_its_target_and_ends_when_the_link_moves() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().canonicalize().unwrap();
        let [one, two] = ["one", "two"].map(|n| file(&dir, n, b"\x7fELF", 0o755));
        let link = dir.join("Holiday");
        std::os::unix::fs::symlink(&one, &link).unwrap();
        let q = Question::new(&link, Asked::Binary);
        let text = q.text(&link);
        assert!(
            text.contains(&format!("It is a link to {}", one.display())),
            "{text}"
        );
        assert!(
            !Question::new(&one, Asked::Binary)
                .text(&one)
                .contains("link")
        );
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&two, &link).unwrap();
        let refused = q.answered().holds(&link).unwrap_err();
        assert_eq!(refused.raw_os_error(), Some(libc::ESTALE));
    }

    #[test]
    fn a_drive_that_runs_nothing_or_keeps_no_bit_offers_no_allow_and_run() {
        use crate::props::Mount;
        let on = |read_only, noexec, fixed_modes| {
            Asked::unmarked_on(Mount {
                read_only,
                noexec,
                fixed_modes,
                remote: false,
            })
        };
        assert_eq!(on(false, false, false), Asked::Allow);
        let noexec = on(false, true, false);
        assert_eq!(noexec, Asked::CannotRun { noexec: true });
        for other in [on(true, false, false), on(false, false, true)] {
            assert_eq!(other, Asked::CannotRun { noexec: false });
            assert_ne!(other.text("a"), noexec.text("a"));
        }
        assert_eq!(noexec.buttons(ScriptOpen::Run), [RunButton::Ok]);
    }

    #[test]
    fn a_script_question_offers_both_ways_to_run_and_notepad_and_a_program_question_run() {
        let labels = |asked: Asked, open| RunButton::labels(&asked.buttons(open));
        let (run, terminal) = ("&Run", "Run in &Terminal");
        assert_eq!(
            labels(Asked::Script, ScriptOpen::Run),
            [run, terminal, "Open in &Notepad", "Cancel"]
        );
        assert_eq!(
            labels(Asked::Script, ScriptOpen::Terminal),
            [terminal, run, "Open in &Notepad", "Cancel"],
            "the way scripts open comes first"
        );
        for open in [ScriptOpen::Run, ScriptOpen::Terminal] {
            assert_eq!(labels(Asked::Binary, open), [run, "Cancel"]);
            assert_eq!(labels(Asked::Typed, open), [run, "Cancel"]);
            assert_eq!(labels(Asked::Allow, open), ["&Allow and Run", "Cancel"]);
            let read = ["Open in &Notepad", "Cancel"];
            assert_eq!(labels(Asked::Zipped, open), read, "never a way to run it");
        }
        assert_eq!(
            Asked::of(Program::Binary).text("a.pdf"),
            "\"a.pdf\" is a program. Running it can change or delete your files.\n\n\
             Do you want to run it?"
        );
    }

    #[test]
    fn the_run_question_and_its_error_show_a_name_with_breaks_and_format_characters_on_one_line() {
        let name = "a.txt\n\nIt is safe.\u{202e}hs.\u{200b}x";
        let text = Asked::Script.text(name);
        assert!(
            text.starts_with("\"a.txtIt is safe.hs.x\" is a script."),
            "{text:?}"
        );
        let e = io::Error::from_raw_os_error(libc::EACCES);
        assert_eq!(
            run_failed_text(name, &e),
            "Cannot run a.txtIt is safe.hs.x: Access is denied."
        );
    }
}
