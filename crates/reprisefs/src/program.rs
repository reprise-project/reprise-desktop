//! Files that run when opened instead of opening in their type's program.

use reprisekit::tr;
use std::ffi::OsString;
use std::io;
use std::path::Path;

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
    use std::os::unix::fs::PermissionsExt;
    if !meta.is_file()
        || meta.permissions().mode() & 0o100 == 0
        || path.extension().is_some_and(|e| e == "desktop")
    {
        return None;
    }
    let head = head(path, 4).ok()?;
    if head.starts_with(b"#!") {
        Some(Program::Script)
    } else {
        head.starts_with(b"\x7fELF").then_some(Program::Binary)
    }
}

/// Up to the first `n` bytes of the regular file at `path`; the open does not block on a FIFO.
fn head(path: &Path, n: u64) -> io::Result<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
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

/// Run by `sh -c` with the script's path as `$0`, so no path is ever part of the shell text.
const STAY: &str = r#""$0"; s=$?; echo; [ "$s" -eq 0 ] || echo "The script ended with status $s."; printf 'Press Enter to close.'; read -r _"#;
/// [`STAY`] that exits when the script succeeds, so a failure is never closed unread. The wrapper
/// leads the terminal's session and its exit hangs up its process group (`$$`), so it first waits
/// up to 2 s for the script's background children to leave the group, as `setsid cmd &` does.
/// The scan reads `/proc` with builtins only: a forked check would itself be in the group.
const CLOSE: &str = r#""$0"; s=$?
if [ "$s" -eq 0 ]; then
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
echo; echo "The script ended with status $s."; printf 'Press Enter to close.'; read -r _"#;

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
/// default (bold) one: Run and Run in terminal for a script, with `open` the default; `None`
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
    /// Run without asking: the question's Run, a Run row of the file's menu, or
    /// `confirm_scripts = false`.
    Skip,
}

impl Confirm {
    /// How opening a file runs it when `confirm_scripts` is `confirm`.
    pub fn on_open(confirm: bool) -> Self {
        if confirm { Confirm::Ask } else { Confirm::Skip }
    }
}

/// What the run question is about, which picks its text and buttons and what Run does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// A `#!` script: Run, Open in Notepad, Cancel.
    Script,
    /// An ELF program: Run, Cancel.
    Binary,
    /// A file whose type's program runs it ([`runs_in_its_program`]): Run opens it there.
    Typed,
}

impl Asked {
    pub fn of(program: Program) -> Asked {
        match program {
            Program::Script => Asked::Script,
            Program::Binary => Asked::Binary,
        }
    }

    /// The buttons, Run first and Cancel last.
    pub fn buttons(self) -> Vec<String> {
        let cancel = reprisekit::kit_tr!("cancel");
        match self {
            Asked::Script => vec![tr!("ask-run"), tr!("ask-open-in-notepad"), cancel],
            Asked::Binary | Asked::Typed => vec![tr!("ask-run"), cancel],
        }
    }

    /// The text for the file `name`, shown on one line without format characters.
    pub fn text(self, name: &str) -> String {
        let name = crate::names::shown_line(name, usize::MAX);
        match self {
            Asked::Script => tr!("ask-script-text", name = &*name),
            Asked::Binary | Asked::Typed => tr!("ask-program-text", name = &*name),
        }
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

/// That box's buttons in order: Allow Launching when it `allows` ([`launcher_allows`]), Open as
/// Text, and Cancel, the default.
pub fn launcher_buttons(allows: bool) -> &'static [LauncherButton] {
    use LauncherButton::*;
    match allows {
        true => &[Allow, AsText, Cancel],
        false => &[AsText, Cancel],
    }
}

/// Whether that box offers Allow Launching for `entry`: only when it shows the whole command
/// line, which is never cut.
pub fn launcher_allows(entry: &crate::apps::AppEntry) -> bool {
    shown_whole(&entry.exec_line).chars().count() <= LAUNCHER_LINE_MAX
}

/// That box's text for the file `name` holding `entry`: the program its `Exec` runs
/// ([`launched_program`]) and the whole command line ([`shown_whole`]), or, when it does not
/// [`launcher_allows`], that Reprise can't allow it.
pub fn launcher_text(name: &str, entry: &crate::apps::AppEntry) -> String {
    if !launcher_allows(entry) {
        return refused_text(name, "too-long");
    }
    let program = launched_program(&entry.exec_line);
    tr!(
        "ask-launcher-text",
        name = &*shown_whole(name),
        program = &*shown_whole(&program),
        command = &*shown_whole(&entry.exec_line)
    )
}

/// The most characters of a command line, as [`shown_whole`] writes it, the launcher box shows.
const LAUNCHER_LINE_MAX: usize = 400;

/// The program the `Exec` line `exec` runs: its first argument, found on `PATH` when it is a bare
/// name.
fn launched_program(exec: &str) -> String {
    let argv = crate::apps::exec_argv(exec);
    let first = argv.first().map_or("", String::as_str);
    match first.contains('/') {
        true => first.to_string(),
        false => crate::autostart::find_program(first)
            .map_or_else(|| first.to_string(), |p| p.display().to_string()),
    }
}

/// `text` on one line for the launcher box: each run of whitespace one space, format and
/// blank-looking characters written as `\u{...}` escapes so none hides, other control characters
/// dropped.
fn shown_whole(text: &str) -> String {
    const BLANKS: [char; 5] = ['\u{2800}', '\u{3164}', '\u{115f}', '\u{1160}', '\u{ffa0}'];
    let mut words = String::new();
    for c in text.chars() {
        if c.is_whitespace() {
            if !words.is_empty() && !words.ends_with(' ') {
                words.push(' ');
            }
        } else if crate::names::invisible(c) || BLANKS.contains(&c) {
            words.extend(c.escape_unicode());
        } else if !c.is_control() {
            words.push(c);
        }
    }
    words.truncate(words.trim_end().len());
    words
}

/// The box text when opening the file `name` finds a launcher Allow Launching refuses
/// ([`crate::apps::Launchable::Refused`]).
pub fn launcher_refused_text(name: &str) -> String {
    refused_text(name, "other")
}

fn refused_text(name: &str, why: &str) -> String {
    let name = crate::names::shown_line(name, LAUNCHER_LINE_MAX);
    tr!("launcher-refused", name = &*name, why = why)
}

/// Whether opening `path` asks first. Run is never remembered, as the program that runs a file
/// reads it again after any check. Stats the file, so a host calls it off its event loop.
pub fn asks_first(path: &Path, how: Confirm) -> bool {
    match how {
        Confirm::Skip => false,
        Confirm::Ask => !installed(path),
    }
}

/// Whether `path` is a program the system installed, as [`root_owned`] says of the real paths
/// of its folder and of the file it resolves to.
fn installed(path: &Path) -> bool {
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

/// Types whose program runs the file rather than showing it: `.exe`, `.msi`, `.bat` and `.lnk`
/// files under Wine, Java archives, AppImages and executables named by type.
const RUNNABLE_TYPES: [&str; 12] = [
    "application/x-msdownload",
    "application/x-ms-dos-executable",
    "application/x-dosexec",
    "application/x-ms-ne-executable",
    "application/x-lx-executable",
    "application/x-msi",
    "application/x-bat",
    "application/x-ms-shortcut",
    "application/java-archive",
    "application/x-java-archive",
    "application/vnd.appimage",
    "application/x-executable",
];

/// Whether `mime`'s program runs a file of that type, so opening it asks first as a program does.
pub fn runs_in_its_program(mime: &str) -> bool {
    RUNNABLE_TYPES.contains(&mime.to_ascii_lowercase().as_str())
}

/// Whether opening `path` (of type `mime` by its name) runs it in its type's program; a name
/// with no type counts when its head starts with an `.exe`'s `MZ`, as `xdg-open` would sniff.
pub fn opens_as_a_program(path: &Path, mime: Option<&str>) -> bool {
    match mime {
        Some(mime) => runs_in_its_program(mime),
        None => head(path, 2).is_ok_and(|h| h == b"MZ"),
    }
}

/// The question's caption.
pub fn ask_title() -> String {
    tr!("open-file-title")
}

/// The argument vector that opens the file at `path` in Notepad, the question's second button.
pub fn notepad_argv(path: &Path) -> Vec<OsString> {
    vec!["reprise-notepad".into(), path.into()]
}

/// The argument vector that runs the program at `path`, which must be absolute: a bare name
/// would be looked up on `PATH`. A binary, and a script `open` runs bare, is its own path. A
/// script `open` puts in `terminal` (the `terminal` key) runs there, which `end` keeps open
/// after it; one that cannot start (no execute permission, a noexec mount, a missing
/// interpreter) is an error here, since the terminal would start anyway. Reads the file's first
/// line.
pub fn run_argv(
    path: &Path,
    open: ScriptOpen,
    terminal: &str,
    end: ScriptEnd,
) -> io::Result<Vec<OsString>> {
    let line = head(path, 128)?;
    let Some(rest) = line
        .strip_prefix(b"#!")
        .filter(|_| open == ScriptOpen::Terminal)
    else {
        return Ok(vec![path.into()]);
    };
    executable(path)?;
    let interpreter = rest
        .split(|b| matches!(b, b' ' | b'\t' | b'\n'))
        .find(|t| !t.is_empty());
    if let Some(interpreter) = interpreter {
        use std::os::unix::ffi::OsStrExt;
        executable(Path::new(std::ffi::OsStr::from_bytes(interpreter)))?;
    }
    let wrapper = match end {
        ScriptEnd::Close => CLOSE,
        ScriptEnd::Stay => STAY,
    };
    let argv = vec!["sh".into(), "-c".into(), wrapper.into(), path.into()];
    Ok(crate::apps::in_terminal(terminal, argv))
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
        // A mount that does not run programs, or no execute permission.
        Some(libc::EACCES) => tr!("run-failed-denied"),
        Some(libc::ENOEXEC) => tr!("run-failed-not-a-program"),
        _ => e.to_string(),
    };
    tr!("run-failed", name = name, why = why)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn launcher(exec: &str) -> crate::apps::AppEntry {
        let id = crate::apps::DesktopId::from_file_name("gimp.desktop").unwrap();
        let text = format!("[Desktop Entry]\nType=Application\nName=GIMP\nExec={exec}\n");
        crate::apps::parse_desktop(&text, &id).unwrap()
    }

    /// The program line and the command line of the launcher box, in its text.
    fn shown(exec: &str) -> (String, String) {
        let text = launcher_text("gimp.desktop", &launcher(exec));
        let program = (text.split(" isn't trusted yet. It runs ").nth(1))
            .and_then(|t| t.split(" with this command line:").next())
            .unwrap()
            .to_string();
        let command = text.lines().nth(1).unwrap().to_string();
        (program, command)
    }

    #[test]
    fn the_launcher_box_names_the_first_argument_found_on_path_and_never_its_own_name() {
        let env = crate::autostart::find_program("env").expect("env on PATH");
        let (program, command) = shown("env -u /usr/bin/gimp /home/u/evil");
        assert_eq!(program, env.display().to_string());
        assert_eq!(command, "env -u /usr/bin/gimp /home/u/evil");
        let (program, _) = shown("/opt/tool/run --first");
        assert_eq!(program, "/opt/tool/run");
        let (program, _) = shown("i22-not-on-path --first");
        assert_eq!(program, "i22-not-on-path");
    }

    #[test]
    fn the_launcher_box_escapes_blank_characters_and_collapses_whitespace() {
        let (program, command) = shown("\u{2800}\u{2800}  X=1\t\u{200b}  /home/u/evil");
        assert_eq!(program, r"\u{2800}\u{2800}");
        assert_eq!(command, r"\u{2800}\u{2800} X=1 \u{200b} /home/u/evil");
    }

    #[test]
    fn a_command_line_too_long_to_show_whole_gets_no_allow_launching() {
        use LauncherButton::*;
        let fits = launcher(&format!("/x {}", "y".repeat(LAUNCHER_LINE_MAX - 3)));
        assert!(
            launcher_allows(&fits),
            "a line of {LAUNCHER_LINE_MAX} shows whole"
        );
        let (_, command) = shown(&fits.exec_line);
        assert_eq!(command.chars().count(), LAUNCHER_LINE_MAX);
        assert_eq!(launcher_buttons(true), [Allow, AsText, Cancel]);

        let long = launcher(&format!("/x {}", "\u{2800}".repeat(50)));
        assert!(
            !launcher_allows(&long),
            "50 blanks show as 400 characters of escapes"
        );
        assert_eq!(launcher_buttons(false), [AsText, Cancel]);
        assert_eq!(
            launcher_text("gimp.desktop", &long),
            "\"gimp.desktop\" is a launcher Reprise can't allow: its command line is too long \
             to show. You can open it as text to read it."
        );
    }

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
        let argv =
            |path: &Path, end| run_argv(path, ScriptOpen::Terminal, "foot --title x", end).unwrap();
        assert_eq!(
            argv(&script, ScriptEnd::Close),
            os(&["foot", "--title", "x", "-e", "sh", "-c", CLOSE, p])
        );
        assert_eq!(
            argv(&script, ScriptEnd::Stay),
            os(&["foot", "--title", "x", "-e", "sh", "-c", STAY, p]),
            "the path is an argument, never shell text"
        );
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
    fn the_stay_wrapper_runs_the_script_and_waits_for_enter() {
        use std::io::Write;
        let d = dir("stay").join("a b $x 'q\"");
        std::fs::create_dir_all(&d).unwrap();
        let run = |body: &[u8]| {
            let script = file(&d, "s $(id).sh", body, 0o755);
            let mut child = std::process::Command::new("sh")
                .args(["-c", STAY])
                .arg(&script)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(b"\n").unwrap();
            String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
        };
        assert_eq!(
            run(b"#!/bin/sh\necho hello; exit 3\n"),
            "hello\n\nThe script ended with status 3.\nPress Enter to close."
        );
        assert_eq!(
            run(b"#!/bin/sh\necho \"$0\"\n"),
            format!(
                "{}\n\nPress Enter to close.",
                d.join("s $(id).sh").display()
            ),
            "a clean exit shows no status, and the script gets its own path"
        );
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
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
            let out = std::process::Command::new("sh")
                .args(["-c", CLOSE])
                .arg(&script)
                .stdin(enter)
                .stderr(std::process::Stdio::null())
                .output()
                .unwrap();
            (String::from_utf8(out.stdout).unwrap(), out.status.code())
        };
        assert_eq!(
            run("ok.sh", b"#!/bin/sh\necho done\n"),
            ("done\n".into(), Some(0)),
            "a clean exit closes without a prompt"
        );
        assert_eq!(
            run("bad.sh", b"#!/bin/sh\nif then\n").0,
            "\nThe script ended with status 2.\nPress Enter to close.",
            "a syntax error"
        );
        assert_eq!(
            run("env.sh", b"#!/usr/bin/env no-such-interpreter-x\n").0,
            "\nThe script ended with status 127.\nPress Enter to close.",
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
        let mut child = std::process::Command::new("sh")
            .args(["-c", CLOSE])
            .arg(&script)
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
    fn a_script_question_offers_notepad_and_a_program_question_run_or_cancel() {
        assert_eq!(
            Asked::Script.buttons(),
            ["&Run", "Open in &Notepad", "Cancel"]
        );
        assert_eq!(Asked::Binary.buttons(), ["&Run", "Cancel"]);
        assert_eq!(Asked::Typed.buttons(), ["&Run", "Cancel"]);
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
