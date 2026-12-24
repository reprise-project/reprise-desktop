//! What launching a launcher file runs ([`LaunchPlan`]), worked out once from one read of it. The
//! box before a launcher may launch shows a plan, its Allow Launching runs that plan, and every
//! later launch of the trusted file builds one the same way. A plan is refused ([`Refusal`]) where
//! the box could not show exactly what runs:
//! - The program is an absolute path, a relative one (`./x`, `bin/x`) inside `Path=`, or a bare
//!   name found on the session's `PATH` (its absolute folders only). No `.` or `..` past a
//!   leading `./`.
//! - `Path=` is an absolute path to an existing folder. The launch starts there or fails.
//! - A symlink along the program's path or `Path=` is followed only when only root can retarget
//!   it ([`root_fixed`]).
//! - Drive C of the person's own Wine prefix in `Path=` (`dosdevices/c:`, a link) is read as the
//!   folder Wine keeps it in, where the launch then starts ([`crate::wine::real_drive_c`]). Wine's
//!   menu builder writes `Path=` through the link.
//! - No argument holds a control character or whitespace other than a space.
//! - The first argument holds no field code but `%c`, which is the untranslated `Name=`.
//! - `Terminal=true` needs a terminal whose command form Reprise knows ([`super::command_form`]).
//!   A lone program for a terminal that reads a lone argument as shell text holds no `=`: it runs
//!   after `env`, which would read it as a setting.
//!
//! The plan spawns its program by that absolute path, so nothing looks it up again. In a terminal
//! `/bin/sh` runs it, given the path as an argument ([`held`]).

use super::{AppEntry, AppId, DesktopId, ExecRefused, split_exec};
use crate::program::{Held, held};
use reprisekit::tr;
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

/// Why a launcher has no plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A field code inside quotes.
    Quoted,
    /// A field code other than `%c` in a command line's first argument.
    CodedProgram,
    /// A control character or whitespace other than a space in an argument, program or folder.
    Characters,
    /// `.` or `..` in the program's path or `Path=`.
    Dots,
    /// A relative program and no `Path=`.
    Relative,
    /// `Path=` is not an absolute path to an existing folder.
    Folder(PathBuf),
    /// A symlink along the program's path or `Path=` whose folder someone other than root can
    /// change.
    Link(PathBuf),
    /// No executable file at the program's path, or a bare name not on `PATH`.
    Missing(String),
    /// It runs in a terminal whose command form Reprise doesn't know, or that isn't installed.
    Terminal(String),
    /// It opens a file on the computer of this name, not on this one.
    OtherComputer(String),
    /// It opens a file where only a program may start ([`super::program_argv`]).
    Document,
    /// It is an AppImage handed a file where its question can't be asked ([`crate::appimage`]).
    AsksFirst,
    /// It holds `X-Reprise-Action`, which only Reprise writes.
    BuiltIn,
    /// A lone program holding `=` in a terminal that runs it after `env`.
    Equals,
    /// A copy that looks allowed to launch (a marker or the execute bit) but whose marker doesn't
    /// hold: moved, restored or changed since it was allowed.
    Unmarked,
    /// One that looks allowed, read before the key its marker is checked with.
    Unchecked,
}

impl Refusal {
    /// The reason as the end of a sentence, a value from the file escaped and cut short.
    pub fn why(&self) -> String {
        let (why, value) = match self {
            Refusal::Quoted => ("quoted", String::new()),
            Refusal::CodedProgram => ("coded", String::new()),
            Refusal::Characters => ("characters", String::new()),
            Refusal::Dots => ("dots", String::new()),
            Refusal::Relative => ("relative", String::new()),
            Refusal::Folder(p) => ("folder", shown_value(&p.to_string_lossy())),
            Refusal::Link(p) => ("link", shown_value(&p.to_string_lossy())),
            Refusal::Missing(p) => ("missing", shown_value(p)),
            Refusal::Terminal(t) => ("terminal", shown_value(t)),
            Refusal::OtherComputer(host) => ("other-computer", shown_value(host)),
            Refusal::Document => ("document", String::new()),
            Refusal::AsksFirst => ("asks-first", String::new()),
            Refusal::BuiltIn => ("builtin", String::new()),
            Refusal::Equals => ("equals", String::new()),
            Refusal::Unmarked => ("unmarked", String::new()),
            Refusal::Unchecked => ("unchecked", String::new()),
        };
        tr!("launch-refused-why", why = why, value = &*value)
    }
}

/// The most characters of a value a refusal shows.
const REFUSAL_VALUE_MAX: usize = 200;

/// `text` as [`reprisekit::text::shown_exact`] writes it, cut short past [`REFUSAL_VALUE_MAX`]
/// characters.
pub fn shown_value(text: &str) -> String {
    let shown = reprisekit::text::shown_exact(text);
    match shown.char_indices().nth(REFUSAL_VALUE_MAX) {
        Some((cut, _)) => format!("{}\u{2026}", &shown[..cut]),
        None => shown,
    }
}

/// One command line of a plan: the launcher's own or an action's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedCommand {
    /// `Exec=` as written.
    exec_line: String,
    /// The program it runs, absolute, as written or found.
    pub program: PathBuf,
    /// Where `program` leads, when its path goes through links only root can change.
    pub target: Option<PathBuf>,
    opens: Option<super::Document>,
}

/// A `[Desktop Action]` of a plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedAction {
    pub id: String,
    pub name: String,
    pub command: PlannedCommand,
}

/// What launching a launcher runs ([`LaunchPlan::of`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchPlan {
    id: DesktopId,
    /// `Name=` as written, which `%c` stands for.
    name: String,
    icon: Option<String>,
    pub main: PlannedCommand,
    /// The folder the program starts in: `Path=`, checked ([`checked_folder`]).
    pub dir: Option<PathBuf>,
    /// The terminal command line, its program found, a `Terminal=true` launcher runs in.
    pub terminal: Option<Vec<OsString>>,
    form: Option<super::CommandForm>,
    pub actions: Vec<PlannedAction>,
}

impl LaunchPlan {
    /// The plan of `entry`, parsed from one read of a launcher file, a `Terminal=true` one run in
    /// the `terminal` command line, a bare program found on this process's `PATH`, which its
    /// children inherit. Stats the program's path, so a host builds it off its event loop.
    pub fn of(entry: &AppEntry, terminal: &str) -> Result<LaunchPlan, Refusal> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        Self::with_path(entry, terminal, &path)
    }

    /// [`LaunchPlan::of`] looking bare programs up in `path_var`.
    pub fn with_path(
        entry: &AppEntry,
        terminal: &str,
        path_var: &OsStr,
    ) -> Result<LaunchPlan, Refusal> {
        let name = entry
            .plain_name
            .clone()
            .unwrap_or_else(|| entry.name.clone());
        let dir = match &entry.path {
            Some(dir) => Some(checked_folder(dir)?),
            None => None,
        };
        let (terminal, form) = match entry.terminal {
            true => {
                let form = super::command_form(terminal)
                    .ok_or_else(|| Refusal::Terminal(terminal.to_string()))?;
                let mut argv = super::terminal_argv(terminal);
                let program = argv.first().map(|p| p.to_string_lossy().into_owned());
                let found = program
                    .as_deref()
                    .and_then(|p| match Path::new(p).is_absolute() {
                        true => executable(Path::new(p)).then(|| PathBuf::from(p)),
                        false => find_on(path_var, p),
                    });
                argv[0] = found
                    .ok_or_else(|| Refusal::Terminal(terminal.to_string()))?
                    .into();
                (Some(argv), Some(form))
            }
            false => (None, None),
        };
        let mut plan = LaunchPlan {
            id: entry.id.clone(),
            name,
            icon: entry.icon.clone(),
            main: PlannedCommand {
                exec_line: String::new(),
                program: PathBuf::new(),
                target: None,
                opens: None,
            },
            dir,
            terminal,
            form,
            actions: Vec::new(),
        };
        plan.main = plan.command(&entry.exec_line, path_var)?;
        plan.actions = (entry.actions.iter())
            .map(|a| {
                Ok(PlannedAction {
                    id: a.id.clone(),
                    name: a.name.clone(),
                    command: plan.command(&a.exec_line, path_var)?,
                })
            })
            .collect::<Result<_, Refusal>>()?;
        let commands = std::iter::once(&plan.main).chain(plan.actions.iter().map(|a| &a.command));
        if let Some(form) = plan.form
            && commands
                .map(|c| plan.fill(c, |_| None))
                .any(|argv| super::terminal::reads_as_assignment(form, &argv))
        {
            return Err(Refusal::Equals);
        }
        Ok(plan)
    }

    /// What its command line opens when it is a document shortcut ([`super::document_file`]), in a
    /// terminal or not. The host then opens that and does not run [`LaunchPlan::argv`].
    pub fn opens(&self) -> Option<&super::Document> {
        self.main.opens.as_ref()
    }

    /// [`LaunchPlan::opens`] of its action `id`.
    pub fn action_opens(&self, id: &str) -> Option<&super::Document> {
        let action = self.actions.iter().find(|a| a.id == id)?;
        action.command.opens.as_ref()
    }

    /// What `command` opens as a document shortcut.
    fn document(&self, command: &PlannedCommand) -> Result<Option<super::Document>, Refusal> {
        let mut argv = self.fill(command, |_| None);
        // A bare `xdg-open` counts wherever `PATH` has it.
        let written = split_exec(&command.exec_line, |code| self.field(code));
        if written.first().is_some_and(|program| program == "xdg-open") {
            argv[0] = "xdg-open".into();
        }
        super::document_file(&argv, self.dir.as_deref())
    }

    /// The checked [`PlannedCommand`] of the `Exec=` value `exec_line`.
    fn command(&self, exec_line: &str, path_var: &OsStr) -> Result<PlannedCommand, Refusal> {
        if super::quotes_a_field_code(exec_line) {
            return Err(Refusal::Quoted);
        }
        if super::codes_its_program(exec_line) {
            return Err(Refusal::CodedProgram);
        }
        let argv = split_exec(exec_line, |code| self.field(code));
        if !argv.iter().all(|a| plain(&a.to_string_lossy())) {
            return Err(Refusal::Characters);
        }
        let written = argv.first().map(|a| a.to_string_lossy().into_owned());
        let written = written.unwrap_or_default();
        let path = Path::new(&written);
        let program = if path.is_absolute() {
            no_dots(&written)?;
            path.components().collect()
        } else if written.contains('/') {
            let dir = self.dir.as_ref().ok_or(Refusal::Relative)?;
            let rest = written.strip_prefix("./").unwrap_or(&written);
            no_dots(rest)?;
            dir.join(rest).components().collect()
        } else {
            find_on(path_var, &written).ok_or_else(|| Refusal::Missing(written.clone()))?
        };
        let (real, linked) = walk(&program)?;
        if !executable(&real) {
            return Err(Refusal::Missing(program.to_string_lossy().into_owned()));
        }
        let mut command = PlannedCommand {
            exec_line: exec_line.to_string(),
            program,
            target: linked.then_some(real),
            opens: None,
        };
        command.opens = self.document(&command)?;
        Ok(command)
    }

    /// What field code `code` stands for that names the launcher: `%c` its untranslated name,
    /// `%i` `--icon <Icon>`. Any other code drops.
    fn field(&self, code: char) -> Vec<OsString> {
        match code {
            'c' => vec![self.name.clone().into()],
            'i' => (self.icon.iter())
                .filter(|i| !i.is_empty())
                .flat_map(|i| ["--icon".into(), i.into()])
                .collect(),
            _ => Vec::new(),
        }
    }

    /// `command`'s arguments, the first its program's absolute path, a file code taking what
    /// `files` gives for it.
    fn fill(
        &self,
        command: &PlannedCommand,
        mut files: impl FnMut(char) -> Option<Vec<OsString>>,
    ) -> Vec<OsString> {
        let mut argv = split_exec(&command.exec_line, |code| match code {
            'f' | 'F' | 'u' | 'U' => files(code).unwrap_or_default(),
            code => self.field(code),
        });
        if let Some(first) = argv.first_mut() {
            *first = command.program.clone().into();
        }
        argv
    }

    /// The arguments the launcher's own command line runs with no file, before any terminal.
    pub fn command_argv(&self) -> Vec<OsString> {
        self.fill(&self.main, |_| None)
    }

    /// Action `action`'s arguments, before any terminal.
    pub fn action_command_argv(&self, action: &PlannedAction) -> Vec<OsString> {
        self.fill(&action.command, |_| None)
    }

    /// The argument vector that launches it with no file.
    pub fn argv(&self) -> Vec<OsString> {
        self.wrap(self.held(&self.name, self.command_argv()))
    }

    /// The argument vector that runs its action `id`, None when it has none of that id.
    pub fn action_argv(&self, id: &str) -> Option<Vec<OsString>> {
        let action = self.actions.iter().find(|a| a.id == id)?;
        Some(self.wrap(self.held(&action.name, self.action_command_argv(action))))
    }

    /// The argument vector that opens `path` with it, as [`super::open_argv`] fills the file
    /// codes: the path in the first `%f`/`%F`, its `file://` URI in a `%u`/`%U`.
    pub fn open_argv(&self, path: &Path) -> Vec<OsString> {
        self.files_argv(&[path])
    }

    /// The argument vectors that open `paths` with it: one for them all in a `%F` or `%U`, one
    /// per path in a `%f` or `%u`, none when there is no path or its command takes no file.
    pub fn open_argvs(&self, paths: &[PathBuf]) -> Vec<Vec<OsString>> {
        if paths.is_empty() {
            return Vec::new();
        }
        match super::file_code(&self.main.exec_line) {
            None => Vec::new(),
            Some('F' | 'U') => vec![self.files_argv(paths)],
            Some(_) => paths.iter().map(|p| self.open_argv(p)).collect(),
        }
    }

    /// The argument vector with `paths` in its first file code, as [`LaunchPlan::open_argv`]
    /// fills one.
    fn files_argv(&self, paths: &[impl AsRef<Path>]) -> Vec<OsString> {
        let mut used = false;
        let argv = self.fill(&self.main, |code| {
            if std::mem::replace(&mut used, true) {
                return None;
            }
            Some(
                (paths.iter().map(AsRef::as_ref))
                    .map(|path| match code {
                        'f' | 'F' => path.as_os_str().to_owned(),
                        _ => format!("file://{}", crate::trash::percent_encode(path)).into(),
                    })
                    .collect(),
            )
        });
        self.wrap(argv)
    }

    /// `argv` as a `Terminal=true` launcher runs it in its terminal ([`Held::Launcher`]).
    fn held(&self, title: &str, argv: Vec<OsString>) -> Vec<OsString> {
        match self.terminal {
            Some(_) => held(title, Held::Launcher, argv),
            None => argv,
        }
    }

    fn wrap(&self, argv: Vec<OsString>) -> Vec<OsString> {
        let (Some(terminal), Some(form)) = (&self.terminal, self.form) else {
            return argv;
        };
        super::terminal::wrap_in(terminal.clone(), form, argv)
    }

    /// The app scope it runs in.
    pub fn app_id(&self) -> AppId {
        self.id.app_id()
    }

    /// Launching it with no file, as a host spawns an opening. A document shortcut's
    /// ([`LaunchPlan::opens`]) is Explorer on what it names, which starts nothing.
    pub fn opening(&self) -> crate::props::Opening {
        crate::props::Opening {
            argv: match self.opens() {
                Some(doc) => super::open_folder_argv(&doc.file),
                None => self.argv(),
            },
            app: Some(self.id.clone()),
            dir: self.dir.clone(),
        }
    }
}

/// The plan of `entry` as a host launches it: refused with the launcher's name and the reason.
pub fn launch_plan(entry: &AppEntry, terminal: &str) -> Result<LaunchPlan, ExecRefused> {
    LaunchPlan::of(entry, terminal).map_err(|why| ExecRefused {
        name: entry.name.clone(),
        why: Box::new(why),
    })
}

/// Whether `text` holds no control character and no whitespace but a plain space.
pub(crate) fn plain(text: &str) -> bool {
    !text
        .chars()
        .any(|c| c.is_control() || (c.is_whitespace() && c != ' '))
}

/// `path`, a written path, refused when a `.` or `..` part is in it.
fn no_dots(path: &str) -> Result<(), Refusal> {
    match path.split('/').any(|part| part == "." || part == "..") {
        true => Err(Refusal::Dots),
        false => Ok(()),
    }
}

/// `dir`, `Path=`, as an absolute path to an existing folder along which every link is one only
/// root can change, Wine's drive C as its real folder.
fn checked_folder(dir: &Path) -> Result<PathBuf, Refusal> {
    let written = dir.to_string_lossy();
    if !plain(&written) {
        return Err(Refusal::Characters);
    }
    if !dir.is_absolute() {
        return Err(Refusal::Folder(dir.to_path_buf()));
    }
    no_dots(&written)?;
    let dir: PathBuf = dir.components().collect();
    let dir = crate::wine::real_drive_c(&dir).unwrap_or(dir);
    let (real, _) = walk(&dir)?;
    match std::fs::metadata(&real).is_ok_and(|m| m.is_dir()) {
        true => Ok(dir),
        false => Err(Refusal::Folder(dir)),
    }
}

/// The first executable file named `name` in an absolute folder of `path_var`, as `execvp` picks
/// it.
fn find_on(path_var: &OsStr, name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains('/') {
        return None;
    }
    std::env::split_paths(path_var)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|p| executable(p))
}

/// Whether `path` leads to a regular file with an execute bit.
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Whether only root can replace `link` or any folder above it. Each folder from `/` down to the
/// link's own is root's and either writable by no one else, or sticky and writable by its group
/// but not by others with the entry below it on the path (folder or link) root's too. In a sticky
/// folder only an entry's owner, the folder's owner or root can rename or remove the entry, which
/// covers `/nix/store` (`1775 root:nixbld`).
fn root_fixed(link: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    root_fixed_with(link, |p| {
        std::fs::symlink_metadata(p)
            .ok()
            .map(|m| (m.uid(), m.mode()))
    })
}

/// [`root_fixed`], `stat` giving a path's owner and mode, not following a link.
fn root_fixed_with(link: &Path, stat: impl Fn(&Path) -> Option<(u32, u32)>) -> bool {
    const STICKY: u32 = 0o1000;
    let mut below = link;
    for folder in link.ancestors().skip(1) {
        let Some((uid, mode)) = stat(folder) else {
            return false;
        };
        let fixed = match mode & 0o022 {
            0 => true,
            0o020 => mode & STICKY != 0 && stat(below).is_some_and(|(uid, _)| uid == 0),
            _ => false,
        };
        if uid != 0 || !fixed {
            return false;
        }
        below = folder;
    }
    true
}

/// The real path absolute `path` leads to, and whether it went through a link. A link is followed
/// only when only root can retarget it ([`root_fixed`]); any other link is refused with its path.
/// A missing part ends the walk where it is.
fn walk(path: &Path) -> Result<(PathBuf, bool), Refusal> {
    const HOPS: usize = 40;
    let mut real = PathBuf::from("/");
    let mut rest: Vec<OsString> = (path.components().rev())
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part.to_owned()),
            _ => None,
        })
        .collect();
    let (mut linked, mut hops) = (false, 0);
    while let Some(part) = rest.pop() {
        if part == ".." {
            real.pop();
            continue;
        }
        let next = real.join(&part);
        let Ok(meta) = std::fs::symlink_metadata(&next) else {
            real = next;
            real.extend(rest.drain(..).rev());
            break;
        };
        if !meta.file_type().is_symlink() {
            real = next;
            continue;
        }
        hops += 1;
        if hops > HOPS || !root_fixed(&next) {
            return Err(Refusal::Link(next));
        }
        let to = std::fs::read_link(&next).map_err(|_| Refusal::Link(next.clone()))?;
        if to.is_absolute() {
            real = PathBuf::from("/");
        }
        for c in to.components().rev() {
            match c {
                Component::Normal(p) => rest.push(p.to_owned()),
                Component::ParentDir => rest.push("..".into()),
                _ => {}
            }
        }
        linked = true;
    }
    Ok((real, linked))
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
