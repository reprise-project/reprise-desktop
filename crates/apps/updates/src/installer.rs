//! The install sheet of `--install FILE` and `--uninstall`: it asks first, then PackageKit,
//! Flatpak, snapd or a Wine program's own uninstaller does the work. A launcher an app installed is
//! deleted here, and an AppImage goes to the Recycle Bin.

use reprisebus::mutex::lock;
use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use repriseapp::keys::form_input;
use repriseapp::{App, Caption, Ctx, Event, MAIN, Reply, WinId};
use reprisebus::instance::{self, Claim, Handoff};
use reprisefs::apps::{AppEntry, AppId, DesktopId, file_gone};
use reprisefs::software::{BadRef, Installation, Remover};
use reprisekit::access::Tree;
use reprisekit::controls::form::{self, Event as FormEvent, Form};
use reprisekit::controls::installsheet::{self, Choice, Installed, Sheet, Stage, Verb};
use reprisekit::raster::Canvas;
use reprisekit::theme::FontConfig;
use reprisekit::tr;
use zbus::Connection;

use crate::access::{self, Access, Wide};
use crate::flatpakrun::{self, Job, RefInstall, Unready};
use crate::leftover::Unneeded;
use crate::model::{Install, split_package_id};
use crate::ownsettings::Settings;
use crate::programs::Named;
use crate::startcalls::Called;
use crate::startplace::{self, Entries, InStart};
use crate::stillopen::Programs;
use crate::{flatpak, guard, packagekit, pkgfile, programs, snap, wineprograms};

/// The desktop entry that opens package files, whose task button shows the progress.
const DESKTOP_ID: &str = "reprise-install";
/// Disk Usage with its Clean Up box open and only the unused Flatpak runtimes checked.
const CLEAN_UP: [&str; 2] = ["reprise-diskusage", "--cleanup=runtimes"];

/// How long a look at a file that may be on a dead mount holds up the sheet.
const LOOK_WAIT: Duration = Duration::from_millis(300);

/// How long a start waits for the sheet that asks the same to come forward.
pub(crate) const RAISE_WAIT: Duration = Duration::from_secs(2);

/// How often the sheet looks whether the open program it names is still open.
const LOOK_EVERY: Duration = Duration::from_secs(1);

fn is_gone(app: &AppEntry) -> bool {
    let app = app.clone();
    let look = repriseapp::listjob::Job::spawn(None, move || reprisefs::apps::gone(&app).is_some());
    look.wait(LOOK_WAIT).unwrap_or(false)
}

fn no_packagekit(verb: Verb) -> String {
    tr!("installer-no-packagekit", verb = guard::spelled(verb))
}

fn unknown() -> String {
    tr!("installer-unknown")
}

/// What the size row of a sheet says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SizeRow {
    /// The same all the time.
    #[default]
    Fixed,
    /// A `.flatpakref`'s: all of it is a download.
    Download,
    /// A bundle's: the size of its file, and what it downloads besides.
    File(String),
}

/// A `.flatpakref`'s size until Flatpak says how much it downloads.
fn size_later() -> String {
    tr!("installer-size-later")
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    /// A package file, `.flatpakref` or `.flatpak` bundle.
    Install(PathBuf),
    /// The program with this desktop file.
    Uninstall(PathBuf),
    /// The package of this name, which holds only commands.
    Package(String),
    /// The app of this ref (`ID/ARCH/BRANCH`) in this installation.
    Flatpak(Installation, String),
    Snap(String),
    /// The program with this key in this Wine prefix.
    Wine(PathBuf, String),
}

impl Target {
    fn verb(&self) -> Verb {
        match self {
            Target::Install(_) => Verb::Install,
            _ => Verb::Uninstall,
        }
    }

    /// The name on the session bus of the sheet that asks this. Another file saved under the path
    /// has a sheet of its own.
    fn bus_name(&self) -> String {
        let stamp = match self {
            Target::Install(file) => {
                let file = file.clone();
                let read = move || file.metadata().ok().map(|m| (m.len(), m.modified().ok()));
                repriseapp::listjob::Job::spawn(None, read).wait(LOOK_WAIT).flatten()
            }
            _ => None,
        };
        let mut hash = DefaultHasher::new();
        (self, stamp).hash(&mut hash);
        format!("org.reprise.Install.P{:016x}", hash.finish())
    }

    /// What the sheet calls it until it has read it.
    fn first_name(&self) -> String {
        match self {
            Target::Install(p) => shown_name(p.file_name()),
            Target::Uninstall(p) => shown_name(p.file_stem()),
            Target::Package(n) | Target::Snap(n) => shown_name(Some(n.as_ref())),
            Target::Flatpak(_, r) => shown_name(r.split('/').next().map(AsRef::as_ref)),
            Target::Wine(_, key) => shown_name(Some(key.as_ref())),
        }
    }
}

pub fn asks_for_sheet(args: &[std::ffi::OsString]) -> bool {
    args.first().is_some_and(|a| a == "--install" || a == "--uninstall")
}

/// The path is made absolute, so no tool it reaches can read it as an option.
pub fn target(args: &[std::ffi::OsString]) -> Option<Target> {
    let path = |p| std::path::absolute(PathBuf::from(p)).ok();
    let text = |p: &std::ffi::OsString| p.to_str().map(String::from);
    match args {
        [flag, by, name] if flag == "--uninstall" => Some(match by.to_str()? {
            "--package" => Target::Package(text(name)?),
            "--snap" => Target::Snap(text(name)?),
            "--flatpak=system" => Target::Flatpak(Installation::System, text(name)?),
            "--flatpak=user" => Target::Flatpak(Installation::User, text(name)?),
            _ => return None,
        }),
        [flag, by, prefix, key] if flag == "--uninstall" && by == "--wine" => {
            Some(Target::Wine(path(prefix)?, text(key)?))
        }
        [flag, p] if flag == "--install" => Some(Target::Install(path(p)?)),
        [flag, p] if flag == "--uninstall" => Some(Target::Uninstall(path(p)?)),
        _ => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub name: String,
    pub icon: Option<String>,
    pub facts: Vec<(String, String)>,
    pub note: String,
    /// What the last page says in place of `note`, once a package went with the others `note` names.
    pub gone: String,
    /// The note when it installs only for this user, which the sheet then offers.
    pub mine: Option<String>,
    /// What Start lists of the copies that are installed already, as [`FOR`] has them.
    pub there: [Option<InStart>; 2],
    /// How the last of `facts` follows what Flatpak downloads.
    pub size: SizeRow,
    pub ready: bool,
    /// It may never go ahead: the note says why.
    pub refused: bool,
    pub installed: Installed,
    /// Going ahead asks for an administrator's password.
    pub shield: bool,
    /// The hosts it installs from, which the sheet must show whole.
    pub hosts: Vec<String>,
    pub programs: Programs,
    /// The settings that can go with it, which the sheet then offers.
    pub settings: Option<Settings>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Plan {
    #[default]
    Nothing,
    Flatpak {
        at: Installation,
        args: Vec<String>,
    },
    FlatpakRef {
        at: Installation,
        job: RefInstall,
    },
    /// Remove this snap.
    Snap(String),
    /// Remove this package id and what needs it.
    Remove(String),
    /// Install the package in `file`, named `name`; `replace` lets it reinstall or downgrade.
    InstallFile {
        file: String,
        name: String,
        replace: bool,
    },
    /// Install the Arch package in `file`, named `name`, with `pkexec pacman -U`.
    Pacman {
        file: PathBuf,
        name: String,
    },
    /// Delete the portal-installed launcher with this desktop file.
    Launcher(PathBuf),
    /// Move this AppImage to the Recycle Bin and take its entry out of Start.
    AppImage(PathBuf),
    /// Take only the entry: the file was not there when the box said so, and is left alone when its
    /// drive comes back before the answer.
    AppImageEntry(PathBuf),
    Wine {
        prefix: PathBuf,
        key: String,
    },
}

impl Plan {
    /// Whether it changes the system's packages or Flatpak installation, which takes an
    /// administrator, not only the user's own files.
    fn system(&self) -> bool {
        match self {
            Plan::Pacman { .. } | Plan::Snap(_) | Plan::Remove(_) | Plan::InstallFile { .. } => {
                true
            }
            Plan::Flatpak { at, .. } | Plan::FlatpakRef { at, .. } => *at == Installation::System,
            Plan::Nothing
            | Plan::Launcher(_)
            | Plan::AppImage(_)
            | Plan::AppImageEntry(_)
            | Plan::Wine { .. } => false,
        }
    }

    fn adds_sources(&self, verb: Verb) -> Option<Installation> {
        match self {
            Plan::FlatpakRef { at, .. } => Some(*at),
            Plan::Flatpak { at, .. } if verb == Verb::Install => Some(*at),
            _ => None,
        }
    }

    /// What nothing installed needs before this uninstall; None for one that leaves nothing.
    fn unneeded(&self) -> Option<Unneeded> {
        match self {
            Plan::Flatpak { .. } => Some(Unneeded::runtimes()),
            Plan::Remove(_) => Some(Unneeded::packages()),
            _ => None,
        }
    }

    /// What a bundle's installation exports, as a Flatpak bundle names no app.
    fn exported(&self) -> Entries {
        match self {
            Plan::Flatpak { at, .. } => startplace::exported(*at),
            _ => Entries::new(),
        }
    }

    /// `had` is what [`Plan::exported`] gave before the install.
    fn brought(&self, had: &Entries) -> Entries {
        use reprisefs::sysinfo::Family;
        match self {
            Plan::InstallFile { name, .. } => startplace::of_package(name, Family::Debian),
            Plan::Pacman { name, .. } => startplace::of_package(name, Family::Arch),
            Plan::FlatpakRef { at, job } => startplace::of_app(*at, job.app_id()),
            Plan::Flatpak { .. } => {
                (self.exported().into_iter()).filter(|(id, _)| !had.contains_key(id)).collect()
            }
            _ => Entries::new(),
        }
    }

    fn install_into(&mut self, only_me: bool) {
        let into = match only_me {
            true => Installation::User,
            false => Installation::System,
        };
        match self {
            Plan::FlatpakRef { at, .. } => *at = into,
            Plan::Flatpak { at, args } => {
                for a in args.iter_mut().filter(|a| *a == at.flag()) {
                    *a = into.flag().into();
                }
                *at = into;
            }
            _ => {}
        }
    }
}

#[derive(Debug)]
pub enum Msg {
    Found(Box<Found>),
    Progress {
        fraction: Option<f64>,
        doing: String,
    },
    Cancellable(bool),
    /// The most the job downloads, in bytes.
    Download(u64),
    /// The hosts of the sources the job added, all its runs together.
    Added(Vec<String>),
    /// The note of the page that says it went through, in place of the one it asked with.
    DoneNote(String),
    /// Whether shared parts the uninstall left are there, which Clean Up in Disk Usage removes.
    CleanUp(bool),
    /// The one program the install put in Start, which the last page offers to run.
    Runs(Box<AppEntry>),
    /// The command line that asks to uninstall the app again: it got access that the sheet had not
    /// told, which the last page does.
    Late(Vec<String>),
    Ended(Result<(), Failure>),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The password prompt was dismissed: the sheet asks again.
    Dismissed,
    /// The runtime comes from this host, which the sheet has not named: it does, and asks again.
    Source(String),
    /// The app gets this access, which the sheet has not told: it does, and asks again.
    Access(Wide),
    Text(String),
}

impl From<crate::model::Failure> for Failure {
    fn from(e: crate::model::Failure) -> Failure {
        match e {
            crate::model::Failure::Dismissed => Failure::Dismissed,
            crate::model::Failure::Text(why) => Failure::Text(why),
        }
    }
}

/// What stops a running job: a PackageKit transaction's path or a `flatpak` process's pidfd.
#[derive(Debug, Default)]
struct Stopper {
    tid: Option<String>,
    pidfd: Option<flatpak::Pidfd>,
    cancelled: bool,
    /// The private copy's folder, removed by `emergency` as the sheet goes. It outlives every
    /// run, so `Stopper::new_run` leaves it.
    copy: Option<PathBuf>,
}

impl Stopper {
    fn new_run(&mut self) {
        self.tid = None;
        self.pidfd = None;
        self.cancelled = false;
    }
}

type Poster = repriseapp::Poster<Msg>;

#[derive(Debug, Default)]
struct Go {
    /// Its box is checked: an install only for this user, an uninstall with the settings.
    checked: bool,
    /// The sheet's right to the front, for a program that asks on in a window of its own.
    handoff: Handoff,
}

fn fact(label: &str, value: impl Into<String>) -> (String, String) {
    let v = value.into();
    let v = if v.is_empty() { unknown() } else { v };
    (label.into(), v)
}

fn size_text(bytes: Option<u64>) -> String {
    bytes.map(reprisefs::props::short_size).unwrap_or_default()
}

/// With apt's `:arch` on a foreign architecture.
fn names(ids: &[String], native: &str) -> Vec<String> {
    ids.iter().map(|id| guard::package_name(id, native)).collect()
}

/// How many `names` there are, and them sorted: "a, b, c, d, e, f and 2 more".
fn named(names: &[String]) -> (usize, String) {
    named_to(6, names)
}

fn named_to(most: usize, names: &[String]) -> (usize, String) {
    let mut names: Vec<&str> = names.iter().map(String::as_str).collect();
    names.sort_unstable();
    names.dedup();
    let n = names.len();
    let mut list = guard::listed(&names[..n.min(most)]);
    if n > most {
        list = tr!("guard-more", list = list, count = n - most);
    }
    (n, list)
}

/// "Uninstalling it also removes 2 packages that need it: a, b.", or nothing without `names`.
fn also(names: &[String], verb: Verb) -> String {
    if names.is_empty() {
        return String::new();
    }
    let (n, list) = named(names);
    match verb {
        Verb::Uninstall => tr!("installer-also-uninstall", count = n, list = list),
        Verb::Install => tr!("installer-also-install", count = n, list = list),
    }
}

/// What goes stands before what comes along: a note too long for its room is cut at its end.
fn install_note(t: &packagekit::Touched, native: &str) -> String {
    let added = names(&t.added, native);
    if t.removed.is_empty() {
        return also(&added, Verb::Install);
    }
    let (n, list) = named(&names(&t.removed, native));
    let removes = tr!("installer-note-removes", count = n, list = list);
    if added.is_empty() {
        return removes;
    }
    let (n, list) = named(&added);
    tr!("installer-note-removes-also", removes = removes, count = n, list = list)
}

fn pk_text(e: packagekit::Error, verb: Verb) -> String {
    match e {
        packagekit::Error::Unavailable => no_packagekit(verb),
        packagekit::Error::Dismissed => tr!("installer-password-dismissed"),
        packagekit::Error::Failed(e) | packagekit::Error::SystemPackage(e) => e,
    }
}

fn snap_text(e: crate::model::Failure) -> String {
    match e {
        crate::model::Failure::Text(why) => why,
        crate::model::Failure::Dismissed => tr!("installer-password-dismissed"),
    }
}

fn install_of(i: Installation) -> Install {
    match i {
        Installation::System => Install::System,
        Installation::User => Install::User,
    }
}

fn read_program(file: &Path, conn: Option<&Connection>) -> (Found, Plan) {
    let text = reprisefs::apps::read_desktop_file(file).unwrap_or_default();
    let id = file.file_name().and_then(|n| DesktopId::from_file_name(&n.to_string_lossy()));
    let entry = id.and_then(|id| reprisefs::apps::parse_desktop_any(&text, &id));
    let image = entry.as_ref().and_then(reprisefs::appimage::of_entry);
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned());
    // The id Start and the launcher run it under: the folders it is in count.
    let id = reprisefs::apps::program_id(&reprisefs::apps::default_dirs(), file);
    let id = id.map(|id| id.stem().to_string()).or(stem.clone());
    let mut found = Found {
        name: (entry.as_ref().map(|e| e.name.clone())).or(stem).unwrap_or_default(),
        icon: entry.and_then(|e| e.icon),
        ..Found::default()
    };
    found.programs = Programs::new(&id.unwrap_or_default(), &found.name);
    if let Some(image) = image {
        let plan = appimage_plan(image, &mut found);
        return (found, plan);
    }
    let plan = match reprisefs::software::remover_of(file) {
        Remover::Flatpak(at) => match reprisefs::software::flatpak_app(&text, file) {
            Some(app) => {
                let listed = flatpak::apps(install_of(at));
                match flatpak_of(listed, &app, &text, &mut found) {
                    Some(a) => read_flatpak(a, at, &mut found),
                    None => Plan::Nothing,
                }
            }
            None => {
                found.note = tr!("installer-bad-app-id");
                Plan::Nothing
            }
        },
        Remover::Snap => match reprisefs::software::snap_name(&text, file) {
            Some(name) => {
                let listed = snap::installed().map_err(snap_text);
                match known(listed, |s| s.name == name, &mut found) {
                    Some(s) => read_snap(s, file, &mut found),
                    None => Plan::Nothing,
                }
            }
            None => {
                found.note = tr!("installer-note-no-owner");
                Plan::Nothing
            }
        },
        Remover::Package => match conn {
            Some(c) => zbus::block_on(read_package(c, file, &mut found)),
            None => {
                found.note = no_packagekit(Verb::Uninstall);
                Plan::Nothing
            }
        },
        Remover::Launcher => {
            found.facts = launcher_facts(&text, |id| {
                let id = AppId::new(id)?.desktop_ids().into_iter().next()?;
                let text = reprisefs::apps::read_desktop_file(&reprisefs::apps::find_file(&id)?);
                reprisefs::apps::parse_desktop_any(&text.ok()?, &id).map(|e| e.name)
            });
            found.note = tr!("installer-launcher-note");
            found.ready = true;
            Plan::Launcher(file.to_path_buf())
        }
        Remover::None => {
            found.note = tr!("installer-note-no-remover");
            Plan::Nothing
        }
    };
    (found, plan)
}

/// The installed app that the entry `text` starts. Flatpak exports one entry for all branches of an
/// app, which names its own in `Exec`; without that, one of several is not guessed.
fn flatpak_of(
    listed: Result<Vec<flatpak::AppOf>, String>,
    app: &str,
    text: &str,
    found: &mut Found,
) -> Option<flatpak::AppOf> {
    let kv = reprisefs::apps::desktop_entry_kv(text);
    let mut args = kv.get("Exec").map(|e| e.split_whitespace()).into_iter().flatten();
    let branch = args.find_map(|a| a.strip_prefix("--branch="));
    let is = |a: &flatpak::AppOf| {
        a.id == app && branch.is_none_or(|b| a.reference.rsplit('/').next() == Some(b))
    };
    if listed.as_ref().is_ok_and(|all| all.iter().filter(|a| is(a)).count() > 1) {
        found.note = tr!("installer-note-branches");
        return None;
    }
    known(listed, is, found)
}

fn read_flatpak(a: flatpak::AppOf, at: Installation, found: &mut Found) -> Plan {
    found.programs.add(&startplace::of_app(at, &a.id));
    found.programs.add_app(&a.id);
    found.settings = own_settings(&a.id);
    found.note = tr!("installer-note-kept-files");
    let source = tr!("installer-source-flatpak-install", origin = a.origin.as_str(), who = who(at));
    found.facts = vec![
        fact(&tr!("installer-fact-app-id"), a.id),
        fact(&tr!("installer-fact-version"), a.version),
        fact(&tr!("installer-fact-size"), size_text(a.size)),
        fact(&tr!("installer-fact-source"), source),
    ];
    found.ready = true;
    let args = vec!["uninstall".into(), at.flag().into(), format!("app/{}", a.reference)];
    Plan::Flatpak { at, args }
}

fn read_named(target: &Target, conn: Option<&Connection>) -> (Found, Plan) {
    let name = target.first_name();
    let mut found = Found { programs: Programs::new("", &name), name, ..Found::default() };
    let plan = match target {
        Target::Flatpak(at, reference) => {
            let listed = flatpak::apps(install_of(*at));
            match known(listed, |a| a.reference == *reference, &mut found) {
                Some(a) => {
                    found.programs = Programs::new(&a.id, &a.name);
                    found.icon = Some(a.id.clone());
                    found.name = a.name.clone();
                    read_flatpak(a, *at, &mut found)
                }
                None => Plan::Nothing,
            }
        }
        Target::Snap(name) => {
            let listed = snap::installed().map_err(snap_text);
            match known(listed, |s| s.starts && s.name == *name, &mut found) {
                Some(s) => {
                    found.programs = Programs::new("", &s.title);
                    found.name = s.title.clone();
                    let file = s.files.first().cloned().unwrap_or_default();
                    read_snap(s, &file, &mut found)
                }
                None => Plan::Nothing,
            }
        }
        Target::Package(name) => {
            command_plan(name, programs::package_named(name), conn, &mut found)
        }
        Target::Wine(prefix, key) => {
            let known = (wineprograms::installed(prefix).into_iter()).find(|p| p.key == *key);
            match known {
                Some(p) => {
                    let version = if p.version.is_empty() { unknown() } else { p.version };
                    found.name = p.name;
                    found.icon = Some("wine".into());
                    found.facts = vec![
                        fact(&tr!("installer-fact-version"), version),
                        fact(&tr!("installer-fact-size"), size_text(p.size)),
                        fact(&tr!("installer-fact-source"), prefix.to_string_lossy()),
                    ];
                    found.note = tr!("installer-note-wine");
                    found.ready = true;
                    Plan::Wine { prefix: prefix.clone(), key: p.key }
                }
                None => not_there(&mut found),
            }
        }
        Target::Install(_) | Target::Uninstall(_) => Plan::Nothing,
    };
    (found, plan)
}

fn command_plan(name: &str, named: Named, conn: Option<&Connection>, found: &mut Found) -> Plan {
    let (commands, unread) = match named {
        Named::Command(commands, unread) => (commands, unread),
        Named::Gone => return not_there(found),
        Named::Other => {
            found.refused = true;
            found.note = tr!("installer-note-not-listed");
            return Plan::Nothing;
        }
    };
    let Some(c) = conn else {
        found.note = no_packagekit(Verb::Uninstall);
        return Plan::Nothing;
    };
    let plan = zbus::block_on(async {
        match packagekit::named(c, name, guard::native_arch()).await {
            Ok(Some(id)) => package_plan(c, id, found).await,
            Ok(None) => not_there(found),
            Err(e) => {
                found.note = pk_text(e, Verb::Uninstall);
                Plan::Nothing
            }
        }
    });
    if matches!(plan, Plan::Remove(_)) {
        found.note = command_note(&commands, &unread, &found.note);
    }
    plan
}

/// Without one the note says that it is gone, or why it can't be told.
fn known<T>(all: Result<Vec<T>, String>, is: impl Fn(&T) -> bool, found: &mut Found) -> Option<T> {
    match all {
        Ok(all) => {
            let it = all.into_iter().find(is);
            if it.is_none() {
                not_there(found);
            }
            it
        }
        Err(why) => {
            found.note = tr!("installer-note-not-known", why = why);
            None
        }
    }
}

/// It went since the list was read, or never was there.
fn not_there(found: &mut Found) -> Plan {
    found.note = tr!("installer-note-not-there");
    Plan::Nothing
}

/// The settings that could not be read come first, as a long note is cut at its end.
fn command_note(commands: &[String], unread: &[String], kept: &str) -> String {
    let (count, list) = named(commands);
    let stops = tr!("installer-note-commands", count = count, list = list);
    if unread.is_empty() {
        return format!("{kept} {stops}");
    }
    let unchecked = tr!("installer-note-unchecked", places = named(unread).1);
    format!("{unchecked} {stops} {kept}")
}

/// Only the entry goes where the file is not there.
fn appimage_plan(image: PathBuf, found: &mut Found) -> Plan {
    let size = image.metadata().ok().map(|m| m.len());
    let path = reprisefs::names::shown_line(&reprisefs::netshare::shown_path(&image), usize::MAX);
    found.facts = vec![
        fact(&tr!("installer-fact-size"), size_text(size)),
        fact(&tr!("installer-fact-source"), tr!("installer-source-appimage")),
    ];
    found.ready = true;
    match size {
        Some(_) => {
            found.note = tr!("installer-note-appimage", file = path);
            Plan::AppImage(image)
        }
        None => {
            found.note = tr!("installer-note-appimage-gone", file = path);
            Plan::AppImageEntry(image)
        }
    }
}

/// A file that can't go keeps its entry.
fn remove_appimage(
    image: &Path,
    trash: impl FnOnce(&Path) -> std::io::Result<()>,
    leave_start: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<(), Failure> {
    match trash(image) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound || !file_gone(image) => Err(e),
        _ => leave_start(image),
    }
    .map_err(|e| Failure::Text(reprisekit::ioerr::why_ended(&e)))
}

fn to_recycle_bin(path: &Path) -> std::io::Result<()> {
    reprisefs::trash::trash(path).map(drop)
}

fn own_settings(app: &str) -> Option<Settings> {
    let installs = reprisefs::flatpak::installations();
    Settings::of(app, &std::env::home_dir()?, &installs)
}

/// snapd wrote the entries of its programs beside `file`.
fn read_snap(snap: snap::Snap, file: &Path, found: &mut Found) -> Plan {
    found.programs.snap = Some(snap.name.clone());
    found.programs.add(&startplace::of_snap(file, &snap.name));
    let source = match snap.publisher.as_str() {
        "" => tr!("installer-source-snap"),
        p => tr!("installer-source-snap-by", publisher = p),
    };
    found.facts = vec![
        fact(&tr!("installer-fact-package"), &snap.name),
        fact(&tr!("installer-fact-version"), snap.version),
        fact(&tr!("installer-fact-size"), size_text(snap.size)),
        fact(&tr!("installer-fact-source"), source),
    ];
    found.note = snap_note(&snap.name, snap.runs_by_itself);
    found.ready = true;
    Plan::Snap(snap.name)
}

fn snap_note(name: &str, runs_by_itself: bool) -> String {
    let files = tr!("installer-note-snap-files", name = name);
    match runs_by_itself {
        true => format!("{} {files}", tr!("installer-note-by-itself")),
        false => files,
    }
}

/// `name_of` names the Flatpak app that installed it, where it can.
fn launcher_facts(text: &str, name_of: impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    let kv = reprisefs::apps::desktop_entry_kv(text);
    match kv.get("X-Flatpak").map(|v| v.trim()).filter(|v| !v.is_empty()) {
        Some(id) => vec![fact(
            &tr!("installer-fact-installed-by"),
            name_of(id).unwrap_or_else(|| id.into()),
        )],
        None => Vec::new(),
    }
}

async fn read_package(c: &Connection, file: &Path, found: &mut Found) -> Plan {
    let id = match packagekit::owner(c, &file.to_string_lossy()).await {
        Ok(Some(id)) => id,
        Ok(None) => {
            found.note = tr!("installer-note-no-owner");
            return Plan::Nothing;
        }
        Err(e) => {
            found.note = pk_text(e, Verb::Uninstall);
            return Plan::Nothing;
        }
    };
    package_plan(c, id, found).await
}

async fn package_plan(c: &Connection, id: String, found: &mut Found) -> Plan {
    let native = guard::native_arch();
    let name = guard::package_name(&id, native);
    let files = startplace::files_of(&name, reprisefs::sysinfo::family());
    found.programs.add(&startplace::among(&files));
    let version = split_package_id(&id).1;
    let size = packagekit::size(c, &id).await.ok().flatten();
    found.facts = vec![
        fact(&tr!("installer-fact-package"), &name),
        fact(&tr!("installer-fact-version"), version),
        fact(&tr!("installer-fact-size"), size_text(size)),
        fact(&tr!("installer-fact-source"), tr!("installer-source-package")),
    ];
    match packagekit::remove(c, &id, true, &mut |_, _| {}, &mut |_| {}).await {
        Ok(others) => {
            let plan = remove_plan(id, &others, native, guard::essential, found);
            if !matches!(plan, Plan::Remove(_)) {
                return plan;
            }
            let called = Called::read(Path::new("/"));
            used_plan(plan, &files, &programs::login_shells(), &called, found)
        }
        Err(packagekit::Error::SystemPackage(details)) => {
            found.note = guard::held(&details);
            found.refused = true;
            Plan::Nothing
        }
        Err(packagekit::Error::Failed(details)) => {
            let essential = |set: &[&str]| guard::essential(set, native);
            (found.note, found.refused) = guard::dry_run_failed(&name, &details, essential);
            Plan::Nothing
        }
        Err(e) => {
            found.note = pk_text(e, Verb::Uninstall);
            Plan::Nothing
        }
    }
}

/// Refused when the dry run, which also removes `others`, takes a package the guard keeps. Packages
/// of a foreign architecture go by `name:arch` ([`guard::package_name`]).
fn remove_plan(
    id: String,
    others: &[String],
    native: &str,
    essential: impl FnOnce(&[&str], &str) -> BTreeSet<String>,
    found: &mut Found,
) -> Plan {
    let others = names(others, native);
    let set: Vec<String> =
        std::iter::once(guard::package_name(&id, native)).chain(others.iter().cloned()).collect();
    let set: Vec<&str> = set.iter().map(String::as_str).collect();
    let blocks = guard::blocks(&set, &essential(&set, native));
    if !blocks.is_empty() {
        found.note = guard::refusal(Verb::Uninstall, &blocks);
        found.refused = true;
        return Plan::Nothing;
    }
    (found.note, found.gone) = match others.is_empty() {
        true => (tr!("installer-note-kept-files"), tr!("installer-note-kept-files")),
        false => {
            let (n, list) = named(&others);
            let gone = tr!("installer-also-uninstalled", count = n, list = list);
            (also(&others, Verb::Uninstall), gone)
        }
    };
    found.ready = true;
    Plan::Remove(id)
}

/// Refused when a command in `list` is among the `shells` accounts sign in with. The note names
/// what goes before the settings that call it, as a long note is cut at its end.
fn used_plan(
    plan: Plan,
    list: &str,
    shells: &BTreeSet<String>,
    called: &Called,
    found: &mut Found,
) -> Plan {
    let files = programs::listed_files(list);
    if programs::commands(&files).iter().any(|c| shells.contains(c)) {
        found.note = tr!("installer-note-not-listed");
        (found.ready, found.refused) = (false, true);
        return Plan::Nothing;
    }
    if programs::runs_by_itself(&files) {
        found.note = format!("{} {}", found.note, tr!("installer-note-by-itself"));
    }
    let calls: Vec<String> = (called.naming(&files).into_iter()).map(String::from).collect();
    if !calls.is_empty() {
        let places = named_to(1, &calls).1;
        let calls = tr!("installer-note-called", places = places);
        found.note = format!("{} {calls}", found.note);
    }
    plan
}

/// Who a Flatpak is installed for, as the notes' `$who` spells it: every user, then this one.
const FOR: [&str; 2] = ["all", "me"];

fn who(at: Installation) -> &'static str {
    FOR[usize::from(at == Installation::User)]
}

/// Both repositories stay as remotes, so the note says where the runtime comes from.
fn ref_found(r: &reprisefs::software::FlatpakRef, found: &mut Found) {
    let host = |url| reprisefs::software::source_host(url).unwrap_or_default();
    let source = host(&r.url);
    let runtime = host(&r.runtime_repo);
    found.name = r.title.clone();
    found.hosts =
        [source, runtime].iter().filter(|h| !h.is_empty()).map(|h| h.to_string()).collect();
    found.icon = Some(r.id.clone());
    found.facts = vec![
        fact(&tr!("installer-fact-app-id"), &r.id),
        fact(&tr!("installer-fact-branch"), &r.branch),
        fact(&tr!("installer-fact-source"), tr!("installer-source-flatpak", source = source)),
        fact(&tr!("installer-fact-size"), size_later()),
    ];
    found.size = SizeRow::Download;
    let [all, me] = FOR.map(|who| {
        if runtime.is_empty() {
            tr!("installer-note-ref-runtime-unnamed", who = who)
        } else if runtime == source {
            tr!("installer-note-ref-same-source", who = who)
        } else {
            tr!("installer-note-ref-runtime", who = who, runtime = runtime)
        }
    });
    (found.note, found.mine) = (all, Some(me));
    found.ready = true;
}

/// Whether the installation at `root` has the app of `r` already, so that Flatpak refuses it.
fn has(root: &Path, r: &reprisefs::software::FlatpakRef) -> bool {
    // Flatpak's own branch, where the file names none.
    let branch = if r.branch.is_empty() { "master" } else { &r.branch };
    let app = root.join("app").join(&r.id).join(std::env::consts::ARCH).join(branch);
    app.join("active").exists()
}

fn bad_ref(why: BadRef) -> String {
    match why {
        BadRef::Unreadable => tr!("installer-note-not-flatpak"),
        BadRef::Runtime => tr!("installer-note-ref-is-runtime"),
        BadRef::Address => tr!("installer-note-ref-address"),
        BadRef::Unsigned => tr!("installer-note-ref-unsigned"),
    }
}

/// `checked`: pacman checks a `.sig` as it installs, which proves a key it trusts signed the file,
/// not that the named packager did.
fn packager(name: String, checked: bool) -> String {
    match (name.is_empty(), checked) {
        (true, _) => String::new(),
        (false, true) => tr!("installer-packager-checked", name = name),
        (false, false) => tr!("installer-packager-unverified", name = name),
    }
}

/// On one line, without format characters.
fn shown_name(name: Option<&std::ffi::OsStr>) -> String {
    name.map(|n| reprisefs::names::shown_line(&n.to_string_lossy(), usize::MAX)).unwrap_or_default()
}

/// `path` is the sheet's private copy.
fn read_file(path: &Path, signed: bool, conn: Option<&Connection>) -> (Found, Plan) {
    let file_name = shown_name(path.file_name());
    let mut found = Found {
        name: file_name.clone(),
        icon: Some("package-x-generic".into()),
        ..Found::default()
    };
    let arg = path.to_string_lossy().into_owned();
    let plan = match pkgfile::kind_of(path) {
        None => {
            found.note = tr!("installer-note-bad-kind");
            Plan::Nothing
        }
        Some(pkgfile::Kind::FlatpakRef | pkgfile::Kind::FlatpakBundle) if !flatpak::present() => {
            found.note = tr!("installer-no-flatpak");
            Plan::Nothing
        }
        Some(pkgfile::Kind::FlatpakRef) => {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            match reprisefs::software::flatpak_ref(&text) {
                Ok(r) => {
                    ref_found(&r, &mut found);
                    found.there = [Installation::System, Installation::User].map(|at| {
                        startplace::root(at).filter(|root| has(root, &r))?;
                        Some(startplace::in_start(&startplace::of_app(at, &r.id)))
                    });
                    let dir = path.parent().unwrap_or(Path::new("/"));
                    Plan::FlatpakRef { at: Installation::System, job: RefInstall::new(r, dir) }
                }
                Err(why) => {
                    found.note = bad_ref(why);
                    found.refused = true;
                    Plan::Nothing
                }
            }
        }
        Some(pkgfile::Kind::FlatpakBundle) => {
            let size = size_text(std::fs::metadata(path).ok().map(|m| m.len()));
            found.name = file_name.trim_end_matches(".flatpak").to_string();
            found.facts = vec![
                fact(&tr!("installer-fact-file"), file_name),
                fact(&tr!("installer-fact-version"), ""),
                fact(&tr!("installer-fact-source"), tr!("installer-source-bundle")),
                fact(&tr!("installer-fact-size"), size.as_str()),
            ];
            found.size = SizeRow::File(size);
            let [all, me] = FOR.map(|who| tr!("installer-note-bundle", who = who));
            (found.note, found.mine) = (all, Some(me));
            found.ready = true;
            let args = ["install", "--system", "--bundle", &arg];
            Plan::Flatpak { at: Installation::System, args: args.map(String::from).to_vec() }
        }
        Some(kind @ (pkgfile::Kind::Pacman | pkgfile::Kind::Deb)) => {
            match (pkgfile::read(path, kind), conn) {
                (Err(e), _) => {
                    found.note = e;
                    Plan::Nothing
                }
                (Ok(facts), conn) => {
                    let conflicts = match kind {
                        pkgfile::Kind::Pacman => pkgfile::pacman_conflicts(&facts),
                        _ => Vec::new(),
                    };
                    found.name = facts.name.clone();
                    let name = guard::arch_name(&facts.name, &facts.arch, guard::native_arch());
                    found.installed = standing(
                        pkgfile::installed_version(kind, &facts.name, &facts.arch),
                        &facts.version,
                        |a, b| pkgfile::version_order(kind, a, b),
                    );
                    found.facts = vec![
                        fact(&tr!("installer-fact-package"), &name),
                        fact(&tr!("installer-fact-version"), facts.version),
                        fact(&tr!("installer-fact-size"), size_text(facts.size)),
                        fact(
                            &tr!("installer-fact-packager"),
                            packager(
                                facts.packager,
                                signed
                                    && kind == pkgfile::Kind::Pacman
                                    && pkgfile::local_sigs_checked(),
                            ),
                        ),
                    ];
                    match conn {
                        // PackageKit's pacman backend takes no zstd packages and wants every file
                        // signed.
                        _ if kind == pkgfile::Kind::Pacman => {
                            pacman_plan(path, &facts.name, &conflicts, &mut found)
                        }
                        Some(c) => zbus::block_on(deb_plan(c, &arg, &name, &mut found)),
                        None => {
                            found.note = no_packagekit(Verb::Install);
                            Plan::Nothing
                        }
                    }
                }
            }
        }
    };
    (found, plan)
}

async fn deb_plan(c: &Connection, file: &str, name: &str, found: &mut Found) -> Plan {
    let debs = ["application/vnd.debian.binary-package", "application/x-deb"];
    found.note = match packagekit::file_types(c).await {
        Ok(types) if types.iter().any(|t| debs.contains(&t.as_str())) => {
            return simulate_file(c, file, name, found).await;
        }
        Ok(_) => tr!("installer-note-other-packages"),
        Err(e) => pk_text(e, Verb::Install),
    };
    Plan::Nothing
}

/// Refused when it `conflicts` with installed packages: `pacman -U --noconfirm` declines to remove
/// them. The note is the guard's when one of them is kept.
fn pacman_plan(path: &Path, name: &str, conflicts: &[String], found: &mut Found) -> Plan {
    if !conflicts.is_empty() {
        let names: Vec<&str> = conflicts.iter().map(String::as_str).collect();
        let blocks = guard::blocks(&names, &guard::essential(&names, guard::native_arch()));
        found.note = if blocks.is_empty() {
            conflict_note(conflicts)
        } else {
            guard::refusal(Verb::Install, &blocks)
        };
        found.refused = true;
        return Plan::Nothing;
    }
    match pkgfile::pacman_targets(path) {
        Ok(targets) => {
            let others: Vec<String> = targets.into_iter().filter(|t| t != name).collect();
            found.note = also(&others, Verb::Install);
            found.ready = true;
            Plan::Pacman { file: path.into(), name: name.into() }
        }
        Err(e) => {
            found.note = e;
            Plan::Nothing
        }
    }
}

/// "It conflicts with 1 installed package: foo. Uninstall it first."
fn conflict_note(names: &[String]) -> String {
    let (n, list) = named(names);
    tr!("installer-conflicts", count = n, list = list)
}

/// `order` ranks the two versions.
fn standing(
    installed: Option<String>,
    file: &str,
    order: impl Fn(&str, &str) -> Option<std::cmp::Ordering>,
) -> Installed {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let Some(from) = installed else {
        return Installed::No;
    };
    let to = file.to_string();
    match order(&from, file) {
        Some(Equal) => Installed::Same(from),
        None if from == file => Installed::Same(from),
        Some(Less) => Installed::Update { from, to },
        Some(Greater) => Installed::Downgrade { from, to },
        None => Installed::No,
    }
}

fn replaces(installed: &Installed) -> bool {
    matches!(installed, Installed::Same(_) | Installed::Downgrade { .. })
}

async fn simulate_file(c: &Connection, file: &str, name: &str, found: &mut Found) -> Plan {
    let replace = replaces(&found.installed);
    let mut progress = |_: Option<f64>, _: Option<String>| {};
    let mut watch = |_: packagekit::Tx| {};
    match packagekit::install_file(c, file, name, true, replace, &mut progress, &mut watch).await {
        Ok(touched) => file_plan(&touched, guard::native_arch(), file, name, found),
        Err(e) => {
            found.note = pk_text(e, Verb::Install);
            Plan::Nothing
        }
    }
}

/// Refused when the dry run removes a package the guard keeps.
fn file_plan(
    touched: &packagekit::Touched,
    native: &str,
    file: &str,
    name: &str,
    found: &mut Found,
) -> Plan {
    let removed = names(&touched.removed, native);
    let removed: Vec<&str> = removed.iter().map(String::as_str).collect();
    let blocks = guard::blocks(&removed, &guard::essential(&removed, native));
    if !blocks.is_empty() {
        found.note = guard::refusal(Verb::Install, &blocks);
        found.refused = true;
        return Plan::Nothing;
    }
    found.note = install_note(touched, native);
    found.ready = true;
    Plan::InstallFile { file: file.into(), name: name.into(), replace: replaces(&found.installed) }
}

/// `handoff` is for a program that asks on in its own window.
fn run(
    plan: &Plan,
    verb: Verb,
    conn: Option<&Connection>,
    poster: &Poster,
    stop: &Mutex<Stopper>,
    handoff: &Handoff,
    known: &mut Known,
) -> Result<(), Failure> {
    lock(stop).new_run();
    let mut doing = tr!("installer-preparing");
    let mut report = |fraction: Option<f64>, line: Option<String>| {
        if let Some(l) = line {
            doing = l;
        }
        poster.post(Msg::Progress { fraction, doing: doing.clone() });
    };
    report(None, None);
    let mut watch = |tx: packagekit::Tx| match tx {
        packagekit::Tx::Created(tid) => lock(stop).tid = Some(tid),
        packagekit::Tx::Cancellable(can) => poster.post(Msg::Cancellable(can)),
    };
    let pk = |r: Result<Vec<String>, packagekit::Error>| match r {
        Ok(_) => Ok(()),
        Err(packagekit::Error::Dismissed) => Err(Failure::Dismissed),
        Err(e) => Err(Failure::Text(pk_text(e, verb))),
    };
    let done = match (plan, conn) {
        (Plan::Nothing, _) => Err(Failure::Text(tr!("installer-nothing-to-do"))),
        (Plan::Pacman { file, .. }, _) => {
            pkgfile::pacman_install(file, &mut |f, s| report(Some(f), s)).map_err(Failure::from)
        }
        (Plan::Launcher(file), _) => reprisefs::software::remove_launcher(file).map_err(|e| {
            Failure::Text(tr!("installer-launcher-failed", why = reprisekit::ioerr::why(&e)))
        }),
        (Plan::AppImage(image), _) => {
            remove_appimage(image, to_recycle_bin, reprisefs::appimage::remove)
        }
        (Plan::AppImageEntry(image), _) => reprisefs::appimage::remove(image)
            .map_err(|e| Failure::Text(reprisekit::ioerr::why_ended(&e))),
        (Plan::Wine { prefix, key }, _) => {
            report(None, Some(tr!("installer-doing-wine")));
            let stays = || report(None, Some(tr!("installer-doing-wine-stays")));
            wineprograms::uninstall(prefix, key, handoff, stays).map_err(Failure::Text)
        }
        (Plan::Snap(name), _) => snap::remove(name, &mut report).map_err(Failure::from),
        (Plan::Flatpak { at, args }, _) => {
            let run = FlatpakRun { args, source: None, app: None, known };
            run_flatpak(*at, run, verb, &mut report, poster, stop)
        }
        (Plan::FlatpakRef { at, job }, _) => {
            let fetch = |url: &str| {
                let text = flatpakrun::fetch(url, &mut |fd| stoppable(fd, poster, stop));
                lock(stop).pidfd = None;
                poster.post(Msg::Cancellable(false));
                text
            };
            let ready = (flatpak::sources(*at).map_err(Unready::Failed))
                .and_then(|sources| job.prepare(*at, &sources, fetch));
            match ready {
                _ if lock(stop).cancelled => Err(Failure::Text(String::new())),
                Ok(r) => {
                    let run = FlatpakRun {
                        args: &r.args,
                        source: r.source.as_deref(),
                        app: Some(job.app_id()),
                        known,
                    };
                    run_flatpak(*at, run, verb, &mut report, poster, stop)
                }
                Err(Unready::Tell(host)) => Err(Failure::Source(host)),
                Err(Unready::Failed(why)) => Err(Failure::Text(why)),
            }
        }
        (_, None) => Err(Failure::Text(tr!("install-no-bus"))),
        (Plan::Remove(id), Some(c)) => {
            pk(zbus::block_on(packagekit::remove(c, id, false, &mut report, &mut watch)))
        }
        (Plan::InstallFile { file, name, replace }, Some(c)) => pk(zbus::block_on(
            packagekit::install_file(c, file, name, false, *replace, &mut report, &mut watch),
        )
        .map(|t| t.added)),
    };
    let cancelled = lock(stop).cancelled;
    match done {
        Err(Failure::Text(_)) if cancelled => Err(Failure::Text(cancelled_text(verb))),
        done => done,
    }
}

fn cancelled_text(verb: Verb) -> String {
    match verb {
        Verb::Install => tr!("cancelled-install"),
        Verb::Uninstall => tr!("cancelled-uninstall"),
    }
}

/// Lets Cancel stop process `fd`: at once when it was pressed just before.
fn stoppable(fd: flatpak::Pidfd, poster: &Poster, stop: &Mutex<Stopper>) {
    let mut s = lock(stop);
    if s.cancelled
        && let Err(e) = fd.interrupt()
    {
        log::warn!("cancelling: {e}");
    }
    s.pidfd = Some(fd);
    drop(s);
    poster.post(Msg::Cancellable(true));
}

/// Stops at the wide access that an app gets and the sheet has not `told`: it tells that alone next.
fn untold(
    rows: &[flatpak::Row],
    gains: Vec<BTreeSet<Access>>,
    told: &mut Wide,
) -> Result<(), flatpakrun::Stop> {
    let mut wide = Wide::new();
    for (row, gets) in rows.iter().zip(gains).filter(|(_, gets)| !gets.is_empty()) {
        wide.entry(row.id.clone()).or_default().extend(gets);
    }
    let known = |(app, gets): (&String, &BTreeSet<Access>)| {
        told.get(app).is_some_and(|told| gets.is_subset(told))
    };
    match wide.iter().all(known) {
        true => Ok(()),
        false => {
            told.clone_from(&wide);
            Err(flatpakrun::Stop::Access(wide))
        }
    }
}

/// What is known of the access of the apps that the sheet installs.
#[derive(Default)]
struct Known {
    /// Told before the answer that installs them.
    told: Wide,
    /// Seen only once one was installed.
    late: Option<Late>,
}

struct Late {
    access: BTreeSet<Access>,
    /// Asks to uninstall the app.
    argv: Vec<String>,
}

struct FlatpakRun<'a> {
    args: &'a [String],
    /// The address of the one source it may add for a runtime.
    source: Option<&'a str>,
    /// The app it installs, where the file names it.
    app: Option<&'a str>,
    known: &'a mut Known,
}

/// Whether Flatpak gets its yes at the last question: what the installation holds now, or what
/// stops the job.
fn consent(
    said: &flatpak::Follow,
    run: &mut FlatpakRun,
    reader: &flatpak::Reader,
    cancelled: &dyn Fn() -> bool,
) -> Result<flatpak::Before, flatpakrun::Stop> {
    let rows = (said.installing(run.app))
        .ok_or_else(|| flatpakrun::Stop::Failed(tr!("installer-plan-unread")))?;
    let before = reader.before(rows);
    let gains = match run.args.iter().any(|a| a == "--bundle") {
        // A bundle names its own source, whose answer then says nothing of the file.
        true => rows.iter().map(|_| [Access::Unread].into()).collect(),
        false => reader.gains(rows, &before.had),
    };
    // What a cancel cut short counts as not read, which the sheet may have told already.
    if cancelled() {
        return Err(flatpakrun::Stop::Declined);
    }
    untold(rows, gains, &mut run.known.told).map(|()| before)
}

fn run_flatpak(
    installation: Installation,
    mut run: FlatpakRun,
    verb: Verb,
    report: &mut dyn FnMut(Option<f64>, Option<String>),
    poster: &Poster,
    stop: &Mutex<Stopper>,
) -> Result<(), Failure> {
    let at = install_of(installation);
    let args: Vec<&str> = run.args.iter().map(String::as_str).collect();
    let before = flatpak::refs(at);
    let cancelled = || lock(stop).cancelled;
    let reader = flatpak::Reader::new(at, &cancelled);
    let source = run.source;
    let mut held = None;
    let mut go = |said: &flatpak::Follow| {
        if verb == Verb::Install {
            held = Some(consent(said, &mut run, &reader, &cancelled)?);
        }
        Ok(())
    };
    flatpak::adopt_orphans();
    let ran = flatpakrun::run(
        &args,
        Job::Sheet { source },
        flatpakrun::Watch {
            step: &mut |id, f| {
                let line = (!id.is_empty()).then(|| match verb {
                    Verb::Install => tr!("installer-doing-install", id = id),
                    Verb::Uninstall => tr!("installer-doing-uninstall", id = id),
                });
                report(Some(f), line);
            },
            started: &mut |fd| stoppable(fd, poster, stop),
            sized: &mut |bytes| poster.post(Msg::Download(bytes)),
            go: &mut go,
        },
    );
    lock(stop).pidfd = None;
    flatpak::sweep_orphans();
    let ended = match (ran.ended, before) {
        (Err(e), Some(before)) if lock(stop).cancelled => {
            poster.post(Msg::Cancellable(false));
            let why = match e {
                flatpakrun::Stop::Failed(why) => why,
                _ => String::new(),
            };
            settle_cancel(at, &before, &ran.said.rows, verb, report)
                .map_err(|()| Failure::Text(why))
        }
        (ran, _) => ran.map_err(|e| match e {
            flatpakrun::Stop::Dismissed
            | flatpakrun::Stop::Declined
            | flatpakrun::Stop::Changed => Failure::Dismissed,
            flatpakrun::Stop::Access(access) => Failure::Access(access),
            flatpakrun::Stop::Failed(why) => Failure::Text(why),
        }),
    };
    if let Some(held) = held {
        let told = |row: &flatpak::Row| run.known.told.get(&row.id).cloned().unwrap_or_default();
        let reader = flatpak::Reader::new(at, &|| false);
        let late = (reader.after(&ran.said.rows, &held, ended.is_ok(), told)).late;
        run.known.late = late.first().map(|(row, _)| Late {
            access: late.iter().flat_map(|(_, got)| got).copied().collect(),
            argv: uninstall_argv(installation, &row.reference()),
        });
    }
    ended
}

/// See [`target`].
fn uninstall_argv(at: Installation, reference: &str) -> Vec<String> {
    let by = format!("--flatpak={}", at.flag().trim_start_matches('-'));
    ["reprise-updates", "--uninstall", &by, reference].map(String::from).to_vec()
}

/// After a cancelled job, once the installation holds still: Ok when its app came or went anyway,
/// else the runtimes among its own `rows` that came for it alone are uninstalled again.
fn settle_cancel(
    at: Install,
    before: &flatpak::Refs,
    rows: &[flatpak::Row],
    verb: Verb,
    report: &mut dyn FnMut(Option<f64>, Option<String>),
) -> Result<(), ()> {
    report(None, Some(tr!("installer-waiting-flatpak")));
    let Some(after) = flatpak::settled_refs(at) else {
        return Err(());
    };
    match flatpak::settle(before, &after, rows, verb == Verb::Install) {
        flatpak::Settled::Done => Ok(()),
        flatpak::Settled::Undo(refs) if refs.is_empty() => Err(()),
        flatpak::Settled::Undo(refs) => {
            report(None, Some(tr!("installer-undoing")));
            let flag = flatpak::flag(at);
            let mut args = vec!["uninstall", &flag];
            args.extend(refs.iter().map(String::as_str));
            let watch = flatpakrun::Watch {
                step: &mut |_, f| report(Some(f), None),
                started: &mut |_| {},
                sized: &mut |_| {},
                go: &mut |_| Ok(()),
            };
            let job = Job::Sheet { source: None };
            let undone = flatpakrun::run(&args, job, watch).ended;
            flatpak::sweep_orphans();
            if let Err(e) = undone {
                log::warn!("removing {refs:?} after a cancel: {e:?}");
            }
            Err(())
        }
    }
}

/// Runs `target` each time `go` says so, until it ends other than by a dismissed password prompt or
/// a source to name first.
fn work(target: Target, go: Receiver<Go>, poster: Poster, stop: Arc<Mutex<Stopper>>) {
    let conn = zbus::block_on(Connection::system()).ok();
    let removes = match &target {
        Target::Uninstall(file) => vec![file.clone()],
        Target::Flatpak(at, r) => {
            let app = r.split('/').next().unwrap_or_default();
            startplace::of_app(*at, app).into_values().collect()
        }
        Target::Snap(name) => startplace::of_snap_named(name).into_values().collect(),
        _ => Vec::new(),
    };
    // `_copy` lives until the job ends: the plan installs it.
    let (found, mut plan, verb, _copy) = match &target {
        Target::Uninstall(file) => {
            let (f, p) = read_program(file, conn.as_ref());
            (f, p, Verb::Uninstall, None)
        }
        Target::Package(_) | Target::Flatpak(..) | Target::Snap(_) | Target::Wine(..) => {
            let (f, p) = read_named(&target, conn.as_ref());
            (f, p, Verb::Uninstall, None)
        }
        // Root's installers read there as well.
        Target::Install(file) => match pkgfile::fresh_dir(Path::new("/var/tmp")).and_then(|dir| {
            // Before the copy begins, so a sheet closed during it leaves nothing.
            lock(&stop).copy = Some(dir.clone());
            pkgfile::private_copy(file, dir)
        }) {
            Ok(c) => {
                let (f, p) = read_file(&c.file, c.signed, conn.as_ref());
                (f, p, Verb::Install, Some(c))
            }
            Err(e) => {
                let found = Found {
                    name: shown_name(file.file_name()),
                    note: tr!("installer-file-unreadable", why = reprisekit::ioerr::why(&e)),
                    ..Found::default()
                };
                (found, Plan::Nothing, Verb::Install, None)
            }
        },
    };
    let found = Found { shield: plan.system() && !reprisebus::polkit::is_admin(), ..found };
    let (settings, programs) = (found.settings.clone(), found.programs.clone());
    let gone = found.gone.clone();
    poster.post(Msg::Found(Box::new(found)));
    // On a thread nothing joins: the package manager may take long to answer. An uninstall that
    // starts before it did says nothing of what it left.
    let (told, unneeded) = channel();
    if verb == Verb::Uninstall {
        let plan = plan.clone();
        std::thread::spawn(move || told.send(plan.unneeded()));
    }
    let mut old = None;
    let mut known = Known::default();
    // Each installation a run may have added sources to, with the ones it had before.
    let mut before: Vec<(Installation, Vec<(String, String)>)> = Vec::new();
    while let Ok(Go { checked, handoff }) = go.recv() {
        if verb == Verb::Install {
            plan.install_into(checked);
        }
        if let Some(at) = plan.adds_sources(verb)
            && !before.iter().any(|(b, _)| *b == at)
            && let Ok(had) = flatpak::sources(at)
        {
            before.push((at, had));
        }
        old = old.or_else(|| unneeded.try_recv().ok().flatten());
        let copies: Vec<_> =
            (removes.iter()).filter_map(|file| reprisefs::apps::Copies::of(file)).collect();
        let had = match verb {
            Verb::Install => plan.exported(),
            Verb::Uninstall => Entries::new(),
        };
        let ended = run(&plan, verb, conn.as_ref(), &poster, &stop, &handoff, &mut known);
        let late = known.late.take();
        // It is installed then, whatever failed after that.
        let (ended, failed) = match (ended, &late) {
            (Err(Failure::Text(why)), Some(_)) => (Ok(()), Some(why)),
            (Err(_), Some(_)) => (Ok(()), None),
            (ended, _) => (ended, None),
        };
        if ended.is_ok() {
            copies.iter().for_each(reprisefs::apps::Copies::remove);
        }
        let added = |(at, had): &(Installation, Vec<(String, String)>)| {
            added_hosts(had, &flatpak::sources(*at).unwrap_or_default())
        };
        if ended.is_err() && !before.is_empty() {
            let added: BTreeSet<String> = before.iter().flat_map(added).collect();
            poster.post(Msg::Added(added.into_iter().collect()));
        }
        if let (Err(Failure::Source(host)), Plan::FlatpakRef { job, .. }) = (&ended, &mut plan) {
            job.tell(host);
        }
        let again =
            matches!(ended, Err(Failure::Dismissed | Failure::Source(_) | Failure::Access(_)));
        let done = ended.is_ok();
        let mut kept = match gone.is_empty() {
            true => tr!("installer-note-kept-files"),
            false => gone.clone(),
        };
        if let Some(note) = last_note(&plan, &gone).filter(|_| done) {
            poster.post(Msg::DoneNote(note));
        }
        if done
            && verb == Verb::Uninstall
            && let Some(stays) = copy_stays(&plan, startplace::root)
        {
            kept = format!("{stays} {kept}");
            poster.post(Msg::DoneNote(kept.clone()));
        }
        if let (true, Some(own)) = (done, &settings) {
            kept = match checked {
                // A cancel that came too late for the uninstall still spares them.
                true if !lock(&stop).cancelled => take_settings(own, &programs, &poster),
                _ => own.note(false, false),
            };
            poster.post(Msg::DoneNote(kept.clone()));
        }
        poster.post(Msg::Ended(ended));
        if let Some(late) = late {
            let access = access::told(&late.access);
            let late_note = tr!("installer-note-access-late", access = access);
            // First, as a long note is cut at its end.
            let notes: Vec<_> = [late_note].into_iter().chain(failed).collect();
            poster.post(Msg::DoneNote(notes.join(" ")));
            poster.post(Msg::Late(late.argv));
            break;
        }
        if done {
            // On a thread nothing joins: Close waits for no look at a mount that hangs.
            std::thread::spawn(move || match verb {
                Verb::Install => tell_start(&plan.brought(&had), &poster),
                Verb::Uninstall => tell_unneeded(old, &kept, &poster),
            });
            break;
        }
        if !again {
            break;
        }
    }
}

/// Says that the other installation, whose folder `root` gives, still has the app that `plan`
/// removed.
fn copy_stays(plan: &Plan, root: impl Fn(Installation) -> Option<PathBuf>) -> Option<String> {
    let Plan::Flatpak { at, args } = plan else {
        return None;
    };
    let app = args.last()?.split('/').nth(1)?;
    let other = match at {
        Installation::System => Installation::User,
        Installation::User => Installation::System,
    };
    let copies = crate::ownsettings::held(app, &[root(other)?])?;
    (copies > 0).then(|| tr!("installer-copy-stays", who = who(other)))
}

/// None keeps the note it asked with; `gone` is [`Found::gone`].
fn last_note(plan: &Plan, gone: &str) -> Option<String> {
    match plan {
        Plan::AppImage(_) | Plan::AppImageEntry(_) => Some(tr!("installer-note-kept-files")),
        Plan::Wine { .. } => Some(String::new()),
        Plan::Remove(_) => Some(gone.into()),
        _ => None,
    }
}

/// Says where in Start the entries are, and offers to run a lone one.
fn tell_start(brought: &Entries, poster: &Poster) {
    let found = startplace::in_start(brought);
    let Some(place) = found.note() else {
        return;
    };
    poster.post(Msg::DoneNote(place));
    if let Some(app) = found.only() {
        poster.post(Msg::Runs(Box::new(app.clone())));
    }
}

/// Returns what the last page says of them.
fn take_settings(own: &Settings, programs: &Programs, poster: &Poster) -> String {
    poster.post(Msg::Progress { fraction: None, doing: tr!("installer-doing-settings") });
    let open = programs.open(&reprisebus::appslice::own_slice()).is_some();
    let installs = reprisefs::flatpak::installations();
    own.remove(open, &installs, to_recycle_bin, crate::ownsettings::forget_permissions)
}

/// How long the Flatpak installations hold still before the last page looks again.
const CLEANED_SETTLE: Duration = Duration::from_secs(1);

/// Adds to the last page, after what it `kept`, what the uninstall left that nothing needs, past
/// what nothing needed before it (`old`), and follows those runtimes until they are gone.
fn tell_unneeded(old: Option<Unneeded>, kept: &str, poster: &Poster) {
    let Some(old) = old else {
        return;
    };
    let runtimes = matches!(old, Unneeded::Runtimes(..));
    // Watched before the first look, so no change falls between.
    let watched = runtimes.then(reprisefs::flatpak::installations);
    let watch = watched.and_then(|dirs| flatpak::Watch::new(&dirs));
    let mut told = false;
    loop {
        let left = old.note(&old.again(), reprisefs::sysinfo::family());
        let more = left.is_some();
        if more || told {
            poster.post(Msg::DoneNote(match left {
                Some(left) => format!("{kept} {left}"),
                None => kept.into(),
            }));
        }
        if runtimes && more != told {
            poster.post(Msg::CleanUp(more));
        }
        told = more;
        let waited = more && watch.as_ref().is_some_and(|w| w.next(CLEANED_SETTLE).is_some());
        if !waited {
            return;
        }
    }
}

/// A source without an address holds a bundle and adds nothing to install from.
fn added_hosts(before: &[(String, String)], now: &[(String, String)]) -> Vec<String> {
    (now.iter().filter(|s| !s.1.is_empty() && !before.contains(s)))
        .map(|(name, url)| reprisefs::software::source_host(url).unwrap_or(name).into())
        .collect()
}

/// `why` a job did not go through, after the sources it `added`, which stay.
fn with_added(added: &[String], why: String) -> String {
    if added.is_empty() {
        return why;
    }
    let (n, list) = named(added);
    tr!("installer-sources-stay", count = n, list = list, why = why)
}

/// SIGINT to `flatpak`, `Cancel` to the PackageKit transaction.
fn cancel(stop: &Arc<Mutex<Stopper>>) {
    let mut s = lock(stop);
    s.cancelled = true;
    if let Some(fd) = &s.pidfd {
        if let Err(e) = fd.interrupt() {
            log::warn!("cancelling flatpak: {e}");
        }
    } else if let Some(tid) = s.tid.clone() {
        std::thread::spawn(move || {
            let asked = zbus::block_on(async {
                let c = Connection::system().await?;
                packagekit::cancel(&c, &tid).await
            });
            if let Err(e) = asked {
                log::warn!("cancelling {tid}: {e}");
            }
        });
    }
}

struct Installer {
    sheet: Sheet,
    /// Later starts that ask the same.
    again: Option<instance::Requests>,
    target: Option<Target>,
    form: Option<Form>,
    /// The sheet changed since the form was built.
    stale: bool,
    programs: Programs,
    settings: Option<Settings>,
    /// Wakes the sheet to look again whether a program it uninstalls is open.
    waker: Option<repriseapp::Waker>,
    /// When it looks again, while one is open.
    look_at: Option<Instant>,
    question: Option<(String, Option<String>)>,
    fonts: Option<FontConfig>,
    worker: Option<Receiver<Msg>>,
    go: Option<Sender<Go>>,
    /// The notes for every user and only for this one, and whether the first takes an
    /// administrator.
    scopes: Option<([String; 2], bool)>,
    /// [`Found::there`].
    there: [Option<InStart>; 2],
    /// [`Found::size`].
    size: SizeRow,
    /// The most it downloads, in bytes, once Flatpak said so for who it is installed for.
    download: Option<u64>,
    stop: Arc<Mutex<Stopper>>,
    hosts: Vec<String>,
    added: Vec<String>,
    /// The note tells what a Flatpak gets access to.
    tells_access: bool,
    /// The note asks for a second Install.
    asks_again: bool,
    runs: Option<Box<AppEntry>>,
    /// Asks to uninstall what the sheet installed.
    uninstall: Vec<String>,
    icon: Option<String>,
    icon_loaded: bool,
}

/// The rows a sheet shows while it reads: as many as every target ends with, so it keeps its size.
fn blank_facts() -> Vec<(String, String)> {
    vec![(String::new(), String::new()); 4]
}

impl Installer {
    fn new(target: Target) -> Installer {
        let sheet = Sheet {
            verb: target.verb(),
            name: target.first_name(),
            icon: None,
            facts: blank_facts(),
            note: String::new(),
            note_lines: installsheet::NOTE_LINES,
            stage: Stage::Reading,
            installed: Installed::No,
            shield: false,
            only_me: None,
            settings: None,
            run: false,
            clean_up: false,
            uninstall: false,
            open: None,
            save_first: false,
            runs_on: matches!(target, Target::Wine(..)),
        };
        Installer {
            sheet,
            again: None,
            target: Some(target),
            form: None,
            stale: true,
            programs: Programs::default(),
            settings: None,
            waker: None,
            look_at: None,
            question: None,
            fonts: None,
            worker: None,
            go: None,
            scopes: None,
            there: [None, None],
            size: SizeRow::Fixed,
            download: None,
            stop: Arc::default(),
            hosts: Vec::new(),
            added: Vec::new(),
            tells_access: false,
            asks_again: false,
            runs: None,
            uninstall: Vec::new(),
            icon: None,
            icon_loaded: false,
        }
    }

    fn set_stage(&mut self, stage: Stage) {
        self.sheet.stage = stage;
        self.stale = true;
    }

    fn form(&mut self, ctx: &Ctx) -> &mut Form {
        let forms = ctx.forms();
        let paint = forms.paint();
        if self.form.as_ref().is_some_and(|f| f.units() != paint.text)
            || self.fonts.as_ref() != Some(&forms.fonts)
        {
            self.stale = true;
            self.fonts = Some(forms.fonts.clone());
        }
        if std::mem::take(&mut self.stale) || self.form.is_none() {
            let px = forms.fonts.size_px;
            let mut f = installsheet::form(&self.sheet, &ctx.text, px, paint.text);
            let whole = |h: &String| installsheet::shows_whole(&self.sheet, &f, h);
            if self.sheet.stage == (Stage::Asking { ready: true }) && !self.hosts.iter().all(whole)
            {
                self.sheet.stage = Stage::Refused;
                self.sheet.note = tr!("installer-note-ref-long");
                f = installsheet::form(&self.sheet, &ctx.text, px, paint.text);
            }
            f.drawn_with(&paint);
            let question = self.sheet.question();
            if let Some(old) = &self.form {
                f.carry_gate(old);
                // A press or key meant for what it asked before is no answer to this.
                if question.is_some() && question != self.question {
                    f.consent_focused(Instant::now());
                }
                let on = old.focus().map(|i| old.items[i].id);
                for id in [installsheet::ONLY_ME, installsheet::SETTINGS] {
                    if on == Some(id) && f.item(id).is_some() {
                        f.focus_id(id);
                    }
                }
            }
            self.question = question;
            self.form = Some(f);
        }
        self.form.get_or_insert_with(|| Form::new(Vec::new()))
    }

    /// The sheet grows until it says whole what else an uninstall takes and what uses it, what the
    /// program gets access to, or why it failed.
    fn make_room(&mut self, ctx: &Ctx) {
        let failed = matches!(self.sheet.stage, Stage::Failed(_));
        if failed || self.sheet.verb == Verb::Uninstall || self.tells_access {
            let forms = ctx.forms();
            let had = self.sheet.note_lines;
            (self.sheet).make_room(&ctx.text, forms.fonts.size_px, forms.text);
            self.stale |= self.sheet.note_lines != had;
        }
    }

    /// A worker gone before it ended the job (it panicked) ends it as failed, so Close works again.
    fn drain(&mut self) {
        while let Some(rx) = &self.worker {
            match rx.try_recv() {
                Ok(m) => self.worker_msg(m),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.worker = None;
                    if matches!(
                        self.sheet.stage,
                        Stage::Reading | Stage::Asking { .. } | Stage::Running { .. }
                    ) {
                        let why = match self.sheet.verb {
                            Verb::Install => tr!("installer-stopped-install"),
                            Verb::Uninstall => tr!("installer-stopped-uninstall"),
                        };
                        self.worker_msg(Msg::Ended(Err(Failure::Text(why))));
                    }
                }
            }
        }
    }

    fn worker_msg(&mut self, m: Msg) {
        match m {
            Msg::Found(f) => {
                let f = *f;
                self.sheet.name = f.name;
                if !f.facts.is_empty() {
                    self.sheet.facts = f.facts;
                }
                // Start runs this user's own copy before the one for every user.
                self.sheet.only_me = f.mine.is_some().then_some(f.there[1].is_some());
                (self.there, self.size) = (f.there, f.size);
                self.scopes = (f.mine).map(|mine| ([f.note.clone(), mine], f.shield));
                self.sheet.note = f.note;
                self.sheet.installed = f.installed;
                self.sheet.shield = f.shield;
                self.hosts = f.hosts;
                self.icon = f.icon;
                self.icon_loaded = false;
                self.programs = f.programs;
                self.sheet.settings = f.settings.is_some().then_some(false);
                self.settings = f.settings;
                self.sheet.save_first = self.programs.snap.is_some();
                self.look_if_open();
                self.follow_box();
                self.set_stage(if f.refused {
                    Stage::Refused
                } else {
                    Stage::Asking { ready: f.ready }
                });
            }
            Msg::Progress { fraction, doing } => {
                let cancellable = match &self.sheet.stage {
                    Stage::Running { cancellable, .. } => *cancellable,
                    _ => false,
                };
                reprisebus::launcher::update(DESKTOP_ID, Some((fraction.unwrap_or(0.0), false)));
                self.set_stage(Stage::Running { fraction, doing, cancellable });
            }
            Msg::Download(bytes) => {
                self.download = Some(bytes);
                self.show_download();
            }
            Msg::Cancellable(can) => {
                if let Stage::Running { cancellable, .. } = &mut self.sheet.stage {
                    *cancellable = can;
                    self.stale = true;
                }
            }
            Msg::Added(hosts) => self.added = hosts,
            Msg::DoneNote(note) => {
                self.sheet.note = note;
                self.stale = true;
            }
            Msg::Runs(app) => {
                self.runs = Some(app);
                self.sheet.run = true;
                self.button_came();
            }
            Msg::Late(argv) => {
                self.uninstall = argv;
                self.sheet.uninstall = true;
                self.tells_access = true;
                self.button_came();
            }
            Msg::CleanUp(true) => {
                self.sheet.clean_up = true;
                self.button_came();
            }
            Msg::CleanUp(false) => {
                self.sheet.clean_up = false;
                self.stale = true;
            }
            Msg::Ended(ended) => {
                reprisebus::launcher::update(DESKTOP_ID, None);
                if let Err(Failure::Source(host)) = &ended {
                    let notes = FOR.map(|who| {
                        tr!("installer-note-ref-new-source", who = who, runtime = host.as_str())
                    });
                    self.sheet.note = notes[usize::from(self.sheet.only_me == Some(true))].clone();
                    if let Some(scopes) = &mut self.scopes {
                        scopes.0 = notes;
                    }
                    self.hosts.push(host.clone());
                    self.tells_access = false;
                }
                if let Err(Failure::Access(access)) = &ended {
                    let every: BTreeSet<_> = access.values().flatten().collect();
                    let note = tr!("installer-note-access", access = access::told(every));
                    let note = with_added(&self.added, note);
                    if let Some(scopes) = &mut self.scopes {
                        scopes.0 = [note.clone(), note.clone()];
                    }
                    self.sheet.note = note;
                    // Named whole before this run added them.
                    self.hosts.clear();
                    self.tells_access = true;
                }
                match &ended {
                    Err(Failure::Source(_) | Failure::Access(_)) => self.asks_again = true,
                    Ok(()) if self.asks_again => self.sheet.note.clear(),
                    _ => {}
                }
                let stage = match ended {
                    Ok(()) => Stage::Done,
                    Err(Failure::Dismissed | Failure::Source(_) | Failure::Access(_)) => {
                        Stage::Asking { ready: true }
                    }
                    Err(Failure::Text(why)) => {
                        log::warn!("{:?}: {why}", self.sheet.verb);
                        Stage::Failed(with_added(&self.added, why))
                    }
                };
                self.set_stage(stage);
                self.show_download();
            }
        }
    }

    /// A row left blank keeps the sheet's size.
    fn show_download(&mut self) {
        let over = self.sheet.stage == Stage::Done
            || matches!(self.sheet.installed, Installed::There { .. });
        let download = self.download.filter(|_| !over).map(|bytes| size_text(Some(bytes)));
        let size = match (&self.size, download) {
            (SizeRow::Fixed, _) => return,
            (SizeRow::Download, None) if over => None,
            (SizeRow::Download, None) => Some(size_later()),
            (SizeRow::Download, Some(size)) => Some(tr!("installer-size-up-to", size = size)),
            (SizeRow::File(file), None) => Some(file.clone()),
            (SizeRow::File(file), Some(size)) => {
                Some(tr!("installer-size-file", file = file.as_str(), size = size))
            }
        };
        if let Some(row) = self.sheet.facts.last_mut() {
            *row = size.map_or_else(Default::default, |s| fact(&tr!("installer-fact-size"), s));
            self.stale = true;
        }
    }

    /// A button came up where Install or Uninstall was: a press meant for that must not press it.
    fn button_came(&mut self) {
        self.stale = true;
        if let Some(f) = &mut self.form {
            f.consent_focused(Instant::now());
        }
    }

    /// True when that changed.
    fn look_if_open(&mut self) -> bool {
        let open = self.programs.open(&reprisebus::appslice::own_slice());
        let changed = open != self.sheet.open.as_deref();
        self.sheet.open = open.map(String::from);
        if changed {
            self.follow_box();
            self.stale = true;
        }
        changed
    }

    /// The window an open program closes with goes, and gives the sheet the focus, before its last
    /// process does.
    fn look_again(&mut self) {
        let names_one =
            matches!(self.sheet.stage, Stage::Asking { .. }) && self.sheet.open.is_some();
        if names_one
            && self.look_at.is_none()
            && let Some(waker) = &self.waker
        {
            // Set first: the wake must not come before it.
            self.look_at = Some(Instant::now() + LOOK_EVERY);
            waker.wake_after(LOOK_EVERY);
        }
    }

    /// The settings of an open program stay.
    fn follow_box(&mut self) {
        if let Some(own) = &self.settings {
            let open = self.sheet.open.is_some();
            let go = self.sheet.settings == Some(true) && !open;
            self.sheet.settings = Some(go);
            self.sheet.note = own.note(go, open);
            self.stale = true;
        }
        if let (Some(only_me), Some((notes, shield))) = (self.sheet.only_me, &self.scopes) {
            self.sheet.shield = *shield && !only_me;
            let there = self.there[usize::from(only_me)].as_ref();
            (self.sheet.installed, self.sheet.note) = match there {
                Some(start) => {
                    (Installed::There { mine: only_me }, start.note().unwrap_or_default())
                }
                None => (Installed::No, notes[usize::from(only_me)].clone()),
            };
            self.runs = there.and_then(InStart::only).cloned().map(Box::new);
            self.sheet.run = self.runs.is_some();
            self.show_download();
            self.stale = true;
        }
    }

    fn load_icon(&mut self, ctx: &mut Ctx) {
        if std::mem::replace(&mut self.icon_loaded, true) {
            return;
        }
        let fallback = match self.sheet.verb {
            Verb::Install => "system-software-install",
            Verb::Uninstall => "application-x-executable",
        };
        let icon = (self.icon.as_deref())
            .and_then(|n| ctx.icons.get(n, 32))
            .or_else(|| ctx.icons.get(fallback, 32));
        if icon.is_some() {
            self.sheet.icon = icon;
            self.stale = true;
        }
    }

    fn start_run(&self, handoff: Handoff) {
        if let Some(go) = &self.go {
            let on = self.sheet.only_me.or(self.sheet.settings);
            let checked = on == Some(true);
            let _ = go.send(Go { checked, handoff });
        }
    }

    fn choose(&mut self, choice: Choice) -> Reply {
        match choice {
            Choice::Go if self.sheet.stage == (Stage::Asking { ready: true }) => {
                self.set_stage(Stage::Running {
                    fraction: None,
                    doing: tr!("installer-preparing"),
                    cancellable: false,
                });
                if self.sheet.runs_on {
                    // The program's own uninstaller asks on, in a window that must come in front.
                    return Reply { handoffs: 1, ..Reply::redraw() };
                }
                self.start_run(Handoff::default());
                Reply::redraw()
            }
            Choice::Go => Reply::none(),
            Choice::Cancel => match &self.sheet.stage {
                Stage::Running { cancellable, .. } => {
                    if *cancellable {
                        cancel(&self.stop);
                    }
                    Reply::none()
                }
                Stage::Asking { .. } if !self.added.is_empty() => {
                    let why = with_added(&self.added, cancelled_text(self.sheet.verb));
                    self.set_stage(Stage::Failed(why));
                    Reply::redraw()
                }
                _ => Reply::quit(),
            },
            Choice::Close => Reply::quit(),
            Choice::Run => self.run_installed(),
            Choice::CleanUp => Reply {
                spawn: vec![CLEAN_UP.map(Into::into).to_vec()],
                spawn_app: AppId::new(CLEAN_UP[0]),
                ..Reply::redraw()
            },
            Choice::Uninstall => Reply {
                spawn: vec![self.uninstall.iter().map(Into::into).collect()],
                spawn_app: AppId::new("reprise-install"),
                ..Reply::redraw()
            },
        }
    }

    /// With the command line, app scope and folder Start gives it.
    fn run_installed(&mut self) -> Reply {
        let Some(app) = &self.runs else {
            return Reply::none();
        };
        if is_gone(app) {
            let name = reprisefs::names::said_name(&app.name);
            return self.not_run(tr!("installer-run-gone", name = name));
        }
        match reprisefs::apps::program_argv(app, &repriseconf::current().terminal) {
            Ok(argv) => Reply {
                spawn: vec![argv],
                spawn_app: Some(app.id.app_id()),
                // With a folder, the host tells of a start that fails.
                spawn_dir: app.path.clone().or_else(std::env::home_dir),
                ..Reply::redraw()
            },
            Err(refused) => self.not_run(refused.to_string()),
        }
    }

    fn not_run(&mut self, why: String) -> Reply {
        log::warn!("run: {why}");
        self.sheet.note = why;
        self.stale = true;
        Reply::redraw()
    }

    fn dispatch(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        self.load_icon(ctx);
        if matches!(ev, Event::Wake) {
            self.drain();
            if self.look_at.is_some_and(|at| at <= Instant::now()) {
                self.look_at = None;
                if matches!(self.sheet.stage, Stage::Asking { .. }) {
                    self.look_if_open();
                }
            }
            self.load_icon(ctx);
            let raised = self.again.as_ref().and_then(instance::Requests::last);
            return Reply { activate: raised.map(|h| (MAIN, h)), ..Reply::redraw() };
        }
        if matches!(ev, Event::CloseRequest) {
            let choice = self.sheet.choice(&FormEvent::Cancel);
            return choice.map_or_else(Reply::none, |c| self.choose(c));
        }
        // It may have been closed, or opened, since the sheet looked.
        let looked = matches!(ev, Event::Focus(true))
            && matches!(self.sheet.stage, Stage::Asking { .. })
            && self.look_if_open();
        if let Event::StartFailed { text, .. } = ev {
            return self.not_run(text);
        }
        if let Event::Handoff(handoff) = ev {
            self.start_run(handoff);
            return Reply::none();
        }
        let Some(fev) = form_input(self.form(ctx), &ev, ctx) else {
            return Reply::redraw_if(looked);
        };
        if let FormEvent::Changed(id @ (installsheet::ONLY_ME | installsheet::SETTINGS)) = fev {
            let on = (self.form.as_ref()).and_then(|f| f.checked(id));
            match id {
                installsheet::SETTINGS => self.sheet.settings = on,
                _ => (self.sheet.only_me, self.download) = (on, None),
            }
            self.follow_box();
            return Reply::redraw();
        }
        match self.sheet.choice(&fev) {
            Some(c) => self.choose(c),
            None if fev == FormEvent::None => Reply::none(),
            None => Reply::redraw(),
        }
    }
}

impl App for Installer {
    fn title(&self) -> String {
        self.sheet.title()
    }

    fn app_id(&self) -> String {
        "reprise.install".into()
    }

    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        ctx.form_units().size(installsheet::client(&self.sheet))
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        self.waker = Some(waker.clone());
        if let Some(again) = &self.again {
            again.wake_with(waker.waking());
            waker.wake();
        }
        let Some(target) = self.target.take() else {
            return repriseapp::Start::Continue;
        };
        let (poster, rx) = Poster::channel(waker);
        let (go, go_rx) = channel();
        let stop = self.stop.clone();
        reprisebus::thread::start("reprise-install", move || work(target, go_rx, poster, stop));
        self.worker = Some(rx);
        self.go = Some(go);
        repriseapp::Start::Continue
    }

    fn event(&mut self, _win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        let reply = self.dispatch(ev, ctx);
        self.look_again();
        self.make_room(ctx);
        reply
    }

    fn draw(&mut self, _win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        let px = forms.fonts.size_px;
        let paint = forms.paint();
        self.form(ctx);
        if let Some(f) = &self.form {
            form::draw_on_face(c, &ctx.text, &paint, f, px);
        }
    }
}

impl repriseapp::Extended for Installer {
    fn emergency(&mut self) {
        if let Some(dir) = lock(&self.stop).copy.take() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    fn fixed(&self) -> bool {
        true
    }

    fn caption(&self, _win: WinId) -> Caption {
        Caption::Fixed
    }

    fn reader(&mut self, _win: WinId, act: repriseapp::Reader, ctx: &Ctx) -> bool {
        repriseapp::formscroll::reader(None, self.form(ctx), act, ctx)
    }

    fn access(&mut self, _win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        let px = forms.fonts.size_px;
        self.form(ctx);
        if let Some(f) = &self.form
            && let Some(focus) = installsheet::access(f, tree, &ctx.text, px)
        {
            tree.set_focus(focus);
        }
    }
}

impl Drop for Installer {
    fn drop(&mut self) {
        repriseapp::Extended::emergency(self);
    }
}

pub fn main(target: Target) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let again = match instance::claim_live(&target.bus_name(), None, RAISE_WAIT) {
        Claim::First(r) => Some(r),
        Claim::Handed => return,
        Claim::Alone => None,
    };
    let mut app = Installer::new(target);
    app.again = again;
    repriseapp::run(Box::new(app)).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests {
    use reprisekit::interface::Interface;

    use super::*;
    use crate::startcalls::tests::root;
    use reprisekit::controls::form::CONSENT_ARM;

    fn test_ctx(text_size: u32) -> Ctx {
        Ctx::new(
            reprisekit::theme::Theme::default(),
            reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            repriseapp::waker(),
        )
        .with_size((300, 300))
        .with_text_size(text_size)
    }

    #[test]
    fn only_for_me_installs_a_flatpak_into_the_users_own_installation() {
        let bundle = Plan::Flatpak {
            at: Installation::System,
            args: ["install", "--system", "--bundle", "/d/x.flatpak"].map(String::from).to_vec(),
        };
        let text = "[Flatpak Ref]\nName=org.example.Pinball\nUrl=https://dl.example.org/repo/\n\
                    GPGKey=a2V5\n";
        let app = reprisefs::software::flatpak_ref(text).unwrap();
        let dir = std::env::temp_dir().join(format!("reprise-only-me-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let link = Plan::FlatpakRef { at: Installation::System, job: RefInstall::new(app, &dir) };
        for mut plan in [bundle, link] {
            for (only_me, at) in [(true, Installation::User), (false, Installation::System)] {
                plan.install_into(only_me);
                assert_eq!(plan.system(), !only_me, "{plan:?}");
                assert_eq!(plan.adds_sources(Verb::Install), Some(at));
                let args = match &plan {
                    Plan::Flatpak { args, .. } => args.clone(),
                    Plan::FlatpakRef { at, job } => {
                        let ready = job.prepare(*at, &[], |_| unreachable!("no runtime source"));
                        ready.unwrap().args
                    }
                    plan => panic!("{plan:?}"),
                };
                assert_eq!(args[..2], ["install", at.flag()]);
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_only_for_me_box_drops_the_shield_names_the_user_and_reaches_the_worker() {
        let mut app = Installer::new(Target::Install("/d/x.flatpak".into()));
        let (go, asked) = channel();
        app.go = Some(go);
        let [all, me] = FOR.map(|who| tr!("installer-note-bundle", who = who));
        app.worker_msg(Msg::Found(Box::new(Found {
            note: all.clone(),
            mine: Some(me.clone()),
            ready: true,
            shield: true,
            ..Found::default()
        })));
        assert_eq!(app.sheet.only_me, Some(false));
        assert_eq!((&app.sheet.note, app.sheet.shield), (&all, true));
        let mut ctx = test_ctx(100);
        app.form(&ctx).focus_id(installsheet::ONLY_ME);
        app.sheet.only_me = Some(true);
        app.follow_box();
        assert_eq!((&app.sheet.note, app.sheet.shield), (&me, false));
        let f = app.form(&ctx);
        let focus = f.focus().map(|i| f.items[i].id);
        assert_eq!(focus, Some(installsheet::ONLY_ME));
        ctx.size = app.initial_size(&ctx);
        assert!(repriseapp::reader_focus_for_tests(&mut app, repriseapp::MAIN, "Install", &ctx));
        app.choose(Choice::Go);
        assert_eq!(asked.try_recv().map(|g| g.checked), Ok(true));
        app.worker_msg(Msg::Ended(Err(Failure::Source("dl.example.org".into()))));
        assert!(app.sheet.note.contains("to add it for you."), "{}", app.sheet.note);
        app.event(repriseapp::MAIN, Event::Resized, &mut ctx);
        assert_eq!(app.sheet.only_me, Some(true), "it asks again with the pick");
    }

    #[test]
    fn a_flatpak_that_is_there_says_so_and_offers_run_until_the_box_picks_the_other_installation() {
        let text = "[Desktop Entry]\nType=Application\nName=Pinball\nExec=true\n";
        let id = "org.example.Pinball.desktop".parse().unwrap();
        let entry = reprisefs::apps::parse_desktop_any(text, &id).unwrap();
        let mine = InStart { apps: vec![entry], folders: vec!["Games".into()] };
        let mut app = Installer::new(Target::Install("/d/x.flatpakref".into()));
        app.worker_msg(Msg::Found(Box::new(Found {
            note: "For all.".into(),
            mine: Some("For me.".into()),
            there: [None, Some(mine)],
            facts: vec![fact(&tr!("installer-fact-size"), size_later())],
            size: SizeRow::Download,
            ready: true,
            ..Found::default()
        })));
        let shown = |app: &Installer| {
            let s = &app.sheet;
            (s.installed.clone(), s.note.clone(), s.run, s.facts[0].1.is_empty())
        };
        assert_eq!(app.sheet.only_me, Some(true));
        let place = "Pinball is in Start under Games.".to_string();
        assert_eq!(shown(&app), (Installed::There { mine: true }, place, true, true));
        app.sheet.only_me = Some(false);
        app.follow_box();
        assert_eq!(shown(&app), (Installed::No, "For all.".into(), false, false));
    }

    #[test]
    fn an_uninstalled_flatpak_names_the_copy_that_the_other_installation_keeps() {
        let dir = root("copy-stays", &[("--system/app/a.b.C/x86_64/beta/active", "")]);
        for (at, stays) in [
            (
                Installation::User,
                Some("The copy for every user of this computer is still installed."),
            ),
            (Installation::System, None),
        ] {
            let args = ["uninstall", at.flag(), "app/a.b.C/x86_64/stable"];
            let plan = Plan::Flatpak { at, args: args.map(String::from).to_vec() };
            let said = copy_stays(&plan, |other| Some(dir.join(other.flag())));
            assert_eq!(said.as_deref(), stays);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_flatpakref_is_there_only_with_the_branch_it_installs() {
        let arch = std::env::consts::ARCH;
        let active = format!("app/org.example.Pinball/{arch}/master/active");
        let dir = root("ref-there", &[(&active, "")]);
        for (branch, there) in [("", true), ("Branch=master\n", true), ("Branch=beta\n", false)] {
            let text = format!(
                "[Flatpak Ref]\nName=org.example.Pinball\nUrl=https://dl.example.org/repo/\n\
                 GPGKey=a2V5\n{branch}"
            );
            let r = reprisefs::software::flatpak_ref(&text).unwrap();
            assert_eq!(has(&dir, &r), there, "{branch}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_plans_on_the_system_wear_the_shield() {
        let flatpak = |at| Plan::Flatpak { at, args: vec![] };
        let file = Plan::InstallFile { file: "/d/x.deb".into(), name: "x".into(), replace: false };
        let system = [
            Plan::Pacman { file: "/d/foot.pkg.tar.zst".into(), name: "foot".into() },
            Plan::Remove("foot;1;x86_64;arch".into()),
            file,
            flatpak(Installation::System),
        ];
        let user =
            [flatpak(Installation::User), Plan::Launcher("/a/maps.desktop".into()), Plan::Nothing];
        assert!(system.iter().all(Plan::system));
        assert!(!user.iter().any(Plan::system));

        let mut app = Installer::new(Target::Install("/d/foot.pkg.tar.zst".into()));
        app.worker_msg(Msg::Found(Box::new(Found {
            ready: true,
            shield: true,
            ..Found::default()
        })));
        assert!(app.sheet.shield);
    }

    #[test]
    fn a_file_opened_again_has_the_name_of_its_sheet_until_it_is_another_file() {
        let dir = root("again", &[("x.deb", "one")]);
        let file = dir.join("x.deb");
        let name = || Target::Install(file.clone()).bus_name();
        let first = name();
        assert_eq!(name(), first);
        assert_ne!(Target::Uninstall(file.clone()).bus_name(), first);
        std::fs::write(&file, "another").unwrap();
        assert_ne!(name(), first);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_command_line_names_the_target() {
        let args = |a: &[&str]| a.iter().map(Into::into).collect::<Vec<std::ffi::OsString>>();
        assert_eq!(
            target(&args(&["--install", "/d/foot.pkg.tar.zst"])),
            Some(Target::Install("/d/foot.pkg.tar.zst".into()))
        );
        assert_eq!(
            target(&args(&["--uninstall", "/usr/share/applications/foot.desktop"])),
            Some(Target::Uninstall("/usr/share/applications/foot.desktop".into()))
        );
        let Some(Target::Install(dashed)) = target(&args(&["--install", "-x.deb"])) else {
            panic!("a relative path is a target");
        };
        assert!(dashed.is_absolute() && dashed.ends_with("-x.deb"), "{dashed:?}");
        assert_eq!(target(&args(&["--tray"])), None);
        assert!(!asks_for_sheet(&args(&["--tray"])));
        assert_eq!(target(&args(&["--install"])), None);
        assert!(asks_for_sheet(&args(&["--install"])), "a restored sheet with no file");
    }

    #[test]
    fn the_note_names_the_other_packages_a_change_touches() {
        let names = |n: &[&str]| -> Vec<String> { n.iter().map(|n| n.to_string()).collect() };
        assert_eq!(also(&[], Verb::Uninstall), "");
        assert_eq!(
            also(&names(&["foot-terminfo"]), Verb::Uninstall),
            "Uninstalling it also removes 1 package that needs it: foot-terminfo."
        );
        assert_eq!(
            also(&names(&["b", "a", "c", "d", "e", "f", "g", "h"]), Verb::Install),
            "Installing it also installs or updates 8 packages: a, b, c, d, e, f and 2 more."
        );
    }

    #[test]
    fn a_package_file_note_says_which_packages_it_removes() {
        let touched = |added: &[&str], removed: &[&str]| packagekit::Touched {
            added: added.iter().map(|n| format!("{n};1-1;amd64;local")).collect(),
            removed: removed.iter().map(|n| format!("{n};1-1;amd64;installed")).collect(),
        };
        assert_eq!(install_note(&touched(&[], &[]), "amd64"), "");
        assert_eq!(
            install_note(&touched(&[], &["foo"]), "amd64"),
            "Installing it removes 1 package: foo."
        );
        assert_eq!(
            install_note(&touched(&["libbar"], &["foo", "baz"]), "amd64"),
            "Installing it removes 2 packages: baz, foo. It also installs or updates 1 package: \
             libbar."
        );
        let long = |i: usize| format!("libqt6webenginewidgets{i}-plugins-base");
        let long: Vec<String> = (0..8).map(long).collect();
        let long: Vec<&str> = long.iter().map(String::as_str).collect();
        let mut app = Installer::new(Target::Install("/d/x.deb".into()));
        app.worker_msg(Msg::Found(Box::new(Found {
            note: install_note(&touched(&long, &["foo"]), "amd64"),
            ready: true,
            ..Found::default()
        })));
        let form = app.form(&test_ctx(100)).clone();
        let lines = form.lines("note").unwrap();
        assert!(lines.last().unwrap().ends_with("..."), "cut: {lines:?}");
        assert!(lines.join(" ").contains("removes 1 package: foo."));
        let mut found = Found::default();
        let plan = file_plan(&touched(&[], &["foo"]), "amd64", "/d/x.deb", "x", &mut found);
        assert!(matches!(plan, Plan::InstallFile { .. }), "{plan:?}");
        assert!(found.ready && !found.refused);
        assert_eq!(found.note, "Installing it removes 1 package: foo.");
    }

    #[test]
    fn a_deb_is_of_another_kind_only_when_packagekit_says_so() {
        use reprisebus::testbus::{bus_with_no_services, connect, serve};
        struct TakesRpms;
        #[zbus::interface(name = "org.freedesktop.PackageKit")]
        impl TakesRpms {
            #[zbus(property)]
            fn mime_types(&self) -> Vec<String> {
                vec!["application/x-rpm".into()]
            }
        }
        zbus::block_on(async {
            let bus = bus_with_no_services();
            let conn = connect(&bus.1).await;
            let mut found = Found::default();
            deb_plan(&conn, "/d/x.deb", "x", &mut found).await;
            assert_eq!(found.note, no_packagekit(Verb::Install));
            let services = connect(&bus.1).await;
            serve(&services, packagekit::PATH, TakesRpms).await;
            services.request_name(packagekit::NAME).await.unwrap();
            deb_plan(&conn, "/d/x.deb", "x", &mut found).await;
            assert_eq!(found.note, tr!("installer-note-other-packages"));
        });
    }

    #[test]
    fn a_package_file_is_told_apart_from_the_installed_version() {
        use std::cmp::Ordering::{Equal, Greater, Less};
        let by = |o: Option<std::cmp::Ordering>| move |_: &str, _: &str| o;
        assert_eq!(standing(None, "2", by(Some(Less))), Installed::No);
        assert_eq!(standing(Some("2".into()), "2", by(Some(Equal))), Installed::Same("2".into()));
        assert_eq!(
            standing(Some("1".into()), "2", by(Some(Less))),
            Installed::Update { from: "1".into(), to: "2".into() }
        );
        assert_eq!(
            standing(Some("3".into()), "2", by(Some(Greater))),
            Installed::Downgrade { from: "3".into(), to: "2".into() }
        );
        assert_eq!(
            standing(Some("2".into()), "2", by(None)),
            Installed::Same("2".into()),
            "the same text with no tool to order it"
        );
        assert_eq!(standing(Some("1".into()), "2", by(None)), Installed::No);

        let mut found = Found { installed: Installed::Same("2".into()), ..Found::default() };
        let plan = file_plan(&Default::default(), "amd64", "/d/x.deb", "x", &mut found);
        assert!(matches!(plan, Plan::InstallFile { replace: true, .. }), "{plan:?}");
        let mut app = Installer::new(Target::Install("/d/x.deb".into()));
        app.worker_msg(Msg::Found(Box::new(found)));
        assert_eq!(app.sheet.installed, Installed::Same("2".into()));
        let mut found = Found {
            installed: Installed::Update { from: "1".into(), to: "2".into() },
            ..Found::default()
        };
        let plan = file_plan(&Default::default(), "amd64", "/d/x.deb", "x", &mut found);
        assert!(matches!(plan, Plan::InstallFile { replace: false, .. }), "{plan:?}");
    }

    #[test]
    fn a_foreign_architecture_package_is_kept_only_for_its_own_flags() {
        let dpkg = |amd64: &str, i386: &str| {
            let out = format!("libc6\tamd64\t\t{amd64}\t\nlibc6\ti386\t\t{i386}\t\n");
            move |_: &[&str], native: &str| guard::dpkg_essential(&out, native)
        };
        let id = || "libc6;2.42-2ubuntu1;i386;installed:resolute-main".to_string();
        let others = ["wine32;10.0-1;i386;installed".to_string()];
        let mut found = Found::default();
        let plan = remove_plan(id(), &others, "amd64", dpkg("required", "optional"), &mut found);
        assert_eq!(plan, Plan::Remove(id()));
        assert!(found.ready && !found.refused);
        assert_eq!(
            found.note,
            "Uninstalling it also removes 1 package that needs it: wine32:i386."
        );
        assert_eq!(
            last_note(&plan, &found.gone).unwrap(),
            "Uninstalling it also removed 1 package that needed it: wine32:i386."
        );
        let mut found = Found::default();
        let plan = remove_plan(id(), &others, "amd64", dpkg("required", "required"), &mut found);
        assert_eq!(plan, Plan::Nothing);
        assert!(found.refused && !found.ready);
        assert_eq!(found.note, "Uninstalling it would remove libc6:i386 (needed by the system).");
        for (amd64, i386) in [("required", "optional"), ("optional", "required")] {
            let mut found = Found::default();
            let plan = remove_plan(id(), &others, "", dpkg(amd64, i386), &mut found);
            assert_eq!(
                plan,
                Plan::Nothing,
                "an unknown native architecture refuses ({amd64}, {i386})"
            );
            assert_eq!(found.note, "Uninstalling it would remove libc6 (needed by the system).");
        }
    }

    #[test]
    fn a_launcher_names_the_flatpak_that_installed_it() {
        let named = |id: &str| (id == "org.gnome.Epiphany").then(|| "Web".to_string());
        let text = "[Desktop Entry]\nName=Maps\nX-Flatpak=org.gnome.Epiphany\n";
        assert_eq!(
            launcher_facts(text, named),
            vec![("Installed by:".to_string(), "Web".to_string())]
        );
        let other = "[Desktop Entry]\nName=Maps\nX-Flatpak=org.example.Store\n";
        assert_eq!(launcher_facts(other, named)[0].1, "org.example.Store");
        assert!(launcher_facts("[Desktop Entry]\nName=Maps\n", named).is_empty());
    }

    #[test]
    fn a_flatpakref_says_where_its_runtime_comes_from_and_that_the_sources_stay() {
        let at = |runtime: &str| {
            let text = format!(
                "[Flatpak Ref]\nName=org.example.Pinball\nUrl=https://dl.example.org/repo/\n\
                 GPGKey=a2V5\nRuntimeRepo={runtime}\n"
            );
            let mut found = Found::default();
            ref_found(&reprisefs::software::flatpak_ref(&text).unwrap(), &mut found);
            found
        };
        let other = at("https://dl.flathub.org/repo/flathub.flatpakrepo");
        assert_eq!(
            other.note,
            "For every user of this computer, with its runtime from \
             dl.flathub.org. Both sources stay added."
        );
        assert_eq!(other.hosts, ["dl.example.org", "dl.flathub.org"]);
        assert_eq!(other.facts[2].1, "dl.example.org (Flatpak)");
        assert!(other.ready);
        assert_eq!(
            at("https://dl.example.org/repo/example.flatpakrepo").note,
            "For every user of this computer, with the runtime it needs from \
             the same source, which stays added for later installs and updates."
        );
        assert_eq!(
            at("").note,
            "For every user of this computer, with the runtime it needs from a \
             source that is already added. Its own source stays added for updates."
        );
    }

    #[test]
    fn an_unsigned_packager_reads_as_unverified() {
        assert_eq!(packager("Arch Linux <a@b>".into(), false), "(unverified) Arch Linux <a@b>");
        assert_eq!(
            packager("Arch Linux <a@b>".into(), true),
            "Arch Linux <a@b> (signature checked when it installs)"
        );
        for level in ["PackageOptional\nPackageTrustedOnly\n", "PackageRequired\n"] {
            assert!(pkgfile::sigs_checked(level), "{level:?} checks a .sig");
        }
        for level in ["PackageNever\n", "Never\n", ""] {
            assert!(!pkgfile::sigs_checked(level), "{level:?} ignores a .sig");
        }
        assert_eq!(
            fact(&tr!("installer-fact-packager"), packager(String::new(), false)).1,
            unknown()
        );
    }

    #[test]
    fn a_runtime_source_not_named_yet_is_told_and_asked_about() {
        let mut app = Installer::new(Target::Install("/d/x.flatpakref".into()));
        app.worker_msg(Msg::Found(Box::new(Found { ready: true, ..Found::default() })));
        app.choose(Choice::Go);
        app.worker_msg(Msg::Ended(Err(Failure::Source("rt.example.net".into()))));
        assert_eq!(app.sheet.stage, Stage::Asking { ready: true });
        assert!(app.sheet.note.contains("rt.example.net"));
        app.form(&test_ctx(100));
        assert_eq!(app.sheet.stage, Stage::Asking { ready: true });
    }

    #[test]
    fn wide_access_is_told_whole_with_the_sources_that_stay_before_a_second_install() {
        let ctx = test_ctx(100);
        let mut app = Installer::new(Target::Install("/tmp/x.flatpakref".into()));
        app.worker_msg(Msg::Found(Box::new(Found {
            note: "Asked first.".into(),
            mine: Some("Only for me.".into()),
            hosts: vec!["rt.example.net".into()],
            ready: true,
            ..Found::default()
        })));
        app.worker_msg(Msg::Added(vec!["dl.example.org".into()]));
        let every = Wide::from([("a.b.C".into(), Access::ALL.into())]);
        app.worker_msg(Msg::Ended(Err(Failure::Access(every))));
        app.make_room(&ctx);
        app.form(&ctx);
        assert_eq!(app.sheet.stage, Stage::Asking { ready: true });
        assert!(
            app.sheet.note.starts_with(
                "The source it added stays: dl.example.org. Reprise could not read what it may do"
            ),
            "{}",
            app.sheet.note
        );
        for word in ["dl.example.org", "sandbox", "system", "again"] {
            let whole = installsheet::shows_whole(&app.sheet, app.form.as_ref().unwrap(), word);
            assert!(whole, "{word}");
        }
        app.worker_msg(Msg::Ended(Ok(())));
        assert_eq!(app.sheet.note, "", "installed: nothing to click again");
    }

    #[test]
    fn the_sheet_stops_at_access_it_has_not_told_of_that_app() {
        let row = |id: &str| flatpak::Row {
            id: id.into(),
            arch: String::new(),
            branch: "stable".into(),
            change: crate::model::Change::Install,
            remote: "hub".into(),
            size: 0,
        };
        let rows = [row("a.b.C"), row("a.b.P")];
        let files = BTreeSet::from([Access::Files]);
        let ask = |gets: &BTreeSet<Access>, told: &mut Wide| {
            untold(&rows, vec![gets.clone(), BTreeSet::new()], told)
        };
        let tells = |access: &BTreeSet<Access>| {
            let wide = Wide::from([("a.b.C".into(), access.clone())]);
            Err(flatpakrun::Stop::Access(wide))
        };
        assert_eq!(ask(&BTreeSet::new(), &mut Wide::new()), Ok(()));
        let mut told = Wide::from([("a.b.D".into(), files.clone())]);
        let devices = BTreeSet::from([Access::Devices]);
        for access in [&files, &devices, &files] {
            assert_eq!(ask(access, &mut told), tells(access));
            assert_eq!(ask(access, &mut told), Ok(()));
        }
        assert_eq!(told.len(), 1, "what the sheet says last: {told:?}");
    }

    #[test]
    fn flatpak_gets_its_yes_only_for_a_table_that_was_read_and_access_that_was_told() {
        use flatpakrun::Stop;
        let row = |id: &str| format!(" 1.\t   \t{id}\tstable\ti\thub\t< 1 kB\n");
        let unread = BTreeSet::from([Access::Unread]);
        let known = || Wide::from([("a.b.C".into(), unread.clone())]);
        let narrow = "[Application]\nname=a.b.C\n";
        let wide = "[Application]\nname=a.b.C\n[Context]\ndevices=all;\n";
        let ask = |table: &str, how: &str, told: Wide, says: &'static str, cancelled: bool| {
            let mut said = flatpak::Follow::default();
            for line in table.lines() {
                said.line(line);
            }
            let reader = flatpak::Reader::asking(Install::User, |_| Some(says.into()));
            let args = ["install", how, "/d/x"].map(String::from);
            let mut run = FlatpakRun {
                args: &args,
                source: None,
                app: (how == "--from").then_some("a.b.C"),
                known: &mut Known { told, late: None },
            };
            consent(&said, &mut run, &reader, &|| cancelled).map(drop)
        };
        let app = row("a.b.C");
        let none = Wide::new;
        let stop = |access| Err(Stop::Access(Wide::from([("a.b.C".into(), access)])));
        let odd = || Err(Stop::Failed(tr!("installer-plan-unread")));
        assert_eq!(ask(&app, "--from", none(), narrow, false), Ok(()));
        let devices = BTreeSet::from([Access::Devices]);
        assert_eq!(ask(&app, "--from", none(), wide, false), stop(devices));
        assert_eq!(ask("", "--from", none(), narrow, false), odd());
        assert_eq!(ask(&row("a.b.D"), "--from", none(), narrow, false), odd());
        let bundle = ask(&app, "--bundle", none(), narrow, false);
        assert_eq!(bundle, stop(unread.clone()), "whatever the source it names says");
        assert_eq!(ask(&app, "--bundle", known(), narrow, false), Ok(()));
        let cancelled = ask(&app, "--bundle", known(), narrow, true);
        assert_eq!(cancelled, Err(Stop::Declined));
    }

    #[test]
    fn access_seen_only_after_the_install_is_told_whole_with_uninstall_in_place_of_run() {
        let ctx = test_ctx(100);
        let mut app = Installer::new(Target::Install("/tmp/x.flatpak".into()));
        app.worker_msg(Msg::Ended(Ok(())));
        let access = access::told(&Access::ALL);
        let note = tr!("installer-note-access-late", access = access);
        app.worker_msg(Msg::DoneNote(note.clone()));
        let argv = uninstall_argv(Installation::User, "a.b.C/x86_64/stable");
        app.worker_msg(Msg::Late(argv.clone()));
        app.make_room(&ctx);
        app.form(&ctx);
        let form = app.form.as_ref().unwrap();
        assert!(installsheet::shows_whole(&app.sheet, form, &note));
        assert!(form.item(installsheet::UNINSTALL).is_some());
        assert!(form.item(installsheet::RUN).is_none());
        let reply = app.choose(Choice::Uninstall);
        let argv: Vec<std::ffi::OsString> = argv.into_iter().map(Into::into).collect();
        assert_eq!(reply.spawn, std::slice::from_ref(&argv));
        assert_eq!(
            target(&argv[1..]),
            Some(Target::Flatpak(Installation::User, "a.b.C/x86_64/stable".into()))
        );
    }

    #[test]
    fn a_source_too_long_to_show_whole_is_refused() {
        let asked = |source: &str, runtime: &str| {
            let text = format!(
                "[Flatpak Ref]\nName=org.example.App\nUrl=https://{source}/repo/\nGPGKey=a2V5\n\
                 RuntimeRepo=https://{runtime}/x.flatpakrepo\n"
            );
            let mut found = Found::default();
            let app = reprisefs::software::flatpak_ref(&text).unwrap();
            ref_found(&app, &mut found);
            let mut app = Installer::new(Target::Install("/d/x.flatpakref".into()));
            app.worker_msg(Msg::Found(Box::new(found)));
            app.form(&test_ctx(100));
            app
        };
        let ready = Stage::Asking { ready: true };
        let flathub = "dl.flathub.org";
        let mut app = asked("nightly.gnome.example.org", flathub);
        assert_eq!(app.sheet.stage, ready);
        let long = format!("{flathub}.{0}.{0}.evil.example", "x".repeat(60));
        for (source, runtime) in [(long.as_str(), flathub), (flathub, long.as_str())] {
            let mut app = asked(source, runtime);
            assert_eq!(app.sheet.stage, Stage::Refused, "{source} {runtime}");
            assert_eq!(app.sheet.note, tr!("installer-note-ref-long"));
            assert!(!app.choose(Choice::Go).redraw, "nothing runs");
        }
        app.choose(Choice::Go);
        app.worker_msg(Msg::Ended(Err(Failure::Source(long))));
        app.form(&test_ctx(100));
        assert_eq!(app.sheet.stage, Stage::Refused, "the runtime's source");
    }

    #[test]
    fn a_font_change_lays_the_sheet_out_again_and_the_first_stage_shows_a_plain_name() {
        let mut app = Installer::new(Target::Install("/d/x\u{202e}bed.exe".into()));
        assert_eq!(app.sheet.name, "xbed.exe");
        app.form(&test_ctx(100));
        let laid = app.fonts.clone().expect("laid out");
        app.fonts = Some(FontConfig { size_px: laid.size_px + 1, ..laid.clone() });
        app.form = Some(Form::new(Vec::new()));
        app.form(&test_ctx(100));
        assert_eq!(app.fonts, Some(laid));
        assert!(app.form.as_ref().is_some_and(|f| !f.items.is_empty()));
    }

    #[test]
    fn sources_a_job_added_are_told_when_it_does_not_go_through() {
        let source = |n: &str, u: &str| (n.to_string(), u.to_string());
        let had = source("flathub", "https://dl.flathub.org/repo/");
        let new = source("app-origin", "https://apps.example.org/repo/");
        let hosts =
            added_hosts(std::slice::from_ref(&had), &[had.clone(), new, source("x-origin", "")]);
        assert_eq!(hosts, ["apps.example.org"]);
        let asking = || {
            let mut app = Installer::new(Target::Install("/d/x.flatpakref".into()));
            app.worker_msg(Msg::Found(Box::new(Found { ready: true, ..Found::default() })));
            app.choose(Choice::Go);
            app.worker_msg(Msg::Added(hosts.clone()));
            app
        };
        let stays = "The source it added stays: apps.example.org. The install was canceled.";
        let mut app = asking();
        app.worker_msg(Msg::Ended(Err(Failure::Text(cancelled_text(Verb::Install)))));
        assert_eq!(app.sheet.stage, Stage::Failed(stays.into()));
        let ctx = test_ctx(100);
        let had = app.initial_size(&ctx).1;
        let reason: Vec<String> = (1..=6).map(|i| format!("foot needs libfoo{i}.")).collect();
        app.set_stage(Stage::Failed(reason.join("\n")));
        app.make_room(&ctx);
        assert!(app.initial_size(&ctx).1 > had, "room for the whole reason");
        let mut app = asking();
        app.worker_msg(Msg::Ended(Err(Failure::Dismissed)));
        assert!(!app.choose(Choice::Cancel).quit, "it tells first");
        assert_eq!(app.sheet.stage, Stage::Failed(stays.into()));
        assert!(app.choose(Choice::Close).quit);
    }

    #[test]
    fn run_starts_the_installed_program_in_its_scope_and_folder_and_a_refused_one_says_why() {
        let mut app = Installer::new(Target::Install("/d/x.deb".into()));
        app.worker_msg(Msg::Ended(Ok(())));
        let run = |app: &mut Installer, exec: &str| {
            let text =
                format!("[Desktop Entry]\nType=Application\nName=T\nPath=/opt\nExec={exec}\n");
            let id = "org.example.Tool.desktop".parse().unwrap();
            let entry = reprisefs::apps::parse_desktop_any(&text, &id).unwrap();
            app.worker_msg(Msg::Runs(Box::new(entry)));
            assert!(app.sheet.run);
            app.choose(Choice::Run)
        };
        let started = run(&mut app, "true --new %U");
        assert_eq!(started.spawn, [["true", "--new"]]);
        let scope = started.spawn_app.as_ref().map(AppId::as_str);
        assert_eq!(scope, Some("org.example.Tool"));
        assert_eq!(started.spawn_dir, Some("/opt".into()));
        assert!(!started.quit, "a start that fails says so on the page");
        assert!(app.sheet.note.is_empty());
        app.runs.as_mut().unwrap().path = None;
        let dir = app.choose(Choice::Run).spawn_dir;
        assert!(dir.is_some(), "a start in a folder tells when it fails");

        assert!(run(&mut app, "xdg-open /home/u/a.exe").spawn.is_empty());
        assert!(!app.sheet.note.is_empty());
        let mut ctx = test_ctx(100);
        let failed = Event::StartFailed { title: "T".into(), text: "It did not start.".into() };
        app.event(repriseapp::MAIN, failed, &mut ctx);
        assert_eq!(app.sheet.note, "It did not start.");
    }

    #[test]
    fn run_of_a_program_gone_since_its_install_names_it_and_starts_nothing() {
        let mut app = Installer::new(Target::Install("/d/x.deb".into()));
        app.worker_msg(Msg::Ended(Ok(())));
        for exec in [
            "/no-such/bin/xfce4-terminal",
            "/usr/bin/env flatpak run --command=t --file-forwarding org.example.NotThere @@u %U @@",
        ] {
            let text =
                format!("[Desktop Entry]\nType=Application\nName=Xfce Terminal\nExec={exec}\n");
            let id = "org.example.NotThere.desktop".parse().unwrap();
            let entry = reprisefs::apps::parse_desktop_any(&text, &id).unwrap();
            app.worker_msg(Msg::Runs(Box::new(entry)));
            app.sheet.note.clear();
            assert!(app.choose(Choice::Run).spawn.is_empty(), "{exec}");
            assert_eq!(
                app.sheet.note,
                "Xfce Terminal did not start because it is no longer installed."
            );
        }
    }

    #[test]
    fn a_press_as_run_comes_up_is_not_taken() {
        let mut app = Installer::new(Target::Install("/d/x.deb".into()));
        app.worker_msg(Msg::Ended(Ok(())));
        let ctx = test_ctx(100);
        let long_ago = Instant::now() - 2 * CONSENT_ARM;
        app.form(&ctx).consent_focused(long_ago);
        assert!(app.form(&ctx).consent_press(Instant::now()));
        let text = "[Desktop Entry]\nType=Application\nName=T\nExec=tool\n";
        let id = "org.example.Tool.desktop".parse().unwrap();
        let entry = reprisefs::apps::parse_desktop_any(text, &id).unwrap();
        app.worker_msg(Msg::Runs(Box::new(entry)));
        let form = app.form(&ctx);
        assert!(form.item(installsheet::RUN).is_some());
        assert!(!form.consent_press(Instant::now()));
        assert!(form.consent_press(Instant::now() + CONSENT_ARM));
    }

    #[test]
    fn a_cancel_pressed_before_the_process_starts_stops_it() {
        use std::os::unix::process::ExitStatusExt;
        let (poster, _rx) = Poster::channel(repriseapp::waker());
        let stop = Mutex::new(Stopper { cancelled: true, ..Stopper::default() });
        let mut child = std::process::Command::new("sleep").arg("600").spawn().unwrap();
        stoppable(flatpak::Pidfd::open(child.id()).unwrap(), &poster, &stop);
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGINT));
    }

    #[test]
    fn a_snaps_note_says_whole_that_every_users_files_go() {
        let mut app = Installer::new(Target::Uninstall("/a/x.desktop".into()));
        let name = "gnome-system-monitor";
        app.worker_msg(Msg::Found(Box::new(Found {
            note: tr!("installer-note-snap-files", name = name),
            ready: true,
            ..Found::default()
        })));
        let ctx = test_ctx(100);
        let f = app.form(&ctx).clone();
        assert!(installsheet::shows_whole(&app.sheet, &f, name));
        assert!(app.sheet.note.contains("every user's home folder"));
    }

    #[test]
    fn the_sheet_runs_only_from_a_ready_ask_and_returns_after_a_dismissal() {
        let mut app = Installer::new(Target::Install("/d/foot.pkg.tar.zst".into()));
        assert_eq!(app.sheet.name, "foot.pkg.tar.zst");
        assert_eq!(app.sheet.facts.len(), 4, "the reading sheet keeps the final size");
        let (go, go_rx) = channel();
        app.go = Some(go);
        assert!(!app.choose(Choice::Go).redraw, "nothing to run while reading");
        app.worker_msg(Msg::Found(Box::new(Found {
            name: "foot".into(),
            facts: blank_facts(),
            ready: true,
            ..Found::default()
        })));
        assert_eq!(app.sheet.stage, Stage::Asking { ready: true });
        app.choose(Choice::Go);
        assert!(go_rx.try_recv().is_ok());
        assert!(matches!(app.sheet.stage, Stage::Running { .. }));
        assert!(!app.choose(Choice::Cancel).quit, "a run is not left behind");
        app.worker_msg(Msg::Ended(Err(Failure::Dismissed)));
        assert_eq!(app.sheet.stage, Stage::Asking { ready: true });
        app.choose(Choice::Go);
        app.worker_msg(Msg::Ended(Ok(())));
        assert_eq!(app.sheet.stage, Stage::Done);
        assert!(app.choose(Choice::Close).quit);
    }

    #[test]
    fn a_worker_gone_mid_run_fails_the_sheet_and_close_quits() {
        let mut app = Installer::new(Target::Install("/d/foot.pkg.tar.zst".into()));
        let (tx, rx) = channel();
        app.worker = Some(rx);
        tx.send(Msg::Found(Box::new(Found { ready: true, ..Found::default() }))).unwrap();
        app.drain();
        app.choose(Choice::Go);
        assert!(!app.choose(Choice::Cancel).quit);
        drop(tx);
        app.drain();
        assert_eq!(app.sheet.stage, Stage::Failed("The install stopped unexpectedly.".into()));
        assert!(app.choose(Choice::Cancel).quit);

        let mut app = Installer::new(Target::Install("/d/foot.pkg.tar.zst".into()));
        let (tx, rx) = channel();
        app.worker = Some(rx);
        tx.send(Msg::Ended(Ok(()))).unwrap();
        drop(tx);
        app.drain();
        assert_eq!(app.sheet.stage, Stage::Done, "a worker done and gone is no failure");
    }

    #[test]
    fn a_flatpakref_size_fills_in_once_flatpak_tells_it_and_goes_with_the_download() {
        let mut app = Installer::new(Target::Install("/d/x.flatpakref".into()));
        let facts = vec![
            fact(&tr!("installer-fact-app-id"), "org.example.X"),
            fact(&tr!("installer-fact-size"), size_later()),
        ];
        let found = Found { facts, size: SizeRow::Download, ready: true, ..Found::default() };
        app.worker_msg(Msg::Found(Box::new(found)));
        app.choose(Choice::Go);
        app.worker_msg(Msg::Download(30_400_000));
        assert_eq!(app.sheet.facts[1].1, "Up to 29.0 MB to download");
        app.worker_msg(Msg::Ended(Ok(())));
        assert_eq!(app.sheet.facts[1], Default::default());

        let mut bundle = Installer::new(Target::Install("/d/x.flatpak".into()));
        bundle.worker_msg(Msg::Found(Box::new(Found {
            facts: vec![fact(&tr!("installer-fact-size"), "12.0 MB")],
            size: SizeRow::File("12.0 MB".into()),
            ready: true,
            ..Found::default()
        })));
        bundle.worker_msg(Msg::Download(30_400_000));
        assert_eq!(bundle.sheet.facts[0].1, "12.0 MB, and up to 29.0 MB to download");
        bundle.worker_msg(Msg::Ended(Ok(())));
        assert_eq!(bundle.sheet.facts[0].1, "12.0 MB");
    }

    #[test]
    fn a_click_that_brings_the_window_back_does_not_answer_a_question_that_changed() {
        let mut app = Installer::new(Target::Uninstall("/d/org.example.App.desktop".into()));
        app.worker_msg(Msg::Found(Box::new(Found {
            ready: true,
            programs: Programs::new("org.example.App", "App"),
            ..Found::default()
        })));
        let mut ctx = test_ctx(100);
        let long_ago = Instant::now() - 2 * CONSENT_ARM;
        app.form(&ctx).consent_focused(long_ago);
        // As if it was open when the sheet last looked: this look finds it closed.
        app.sheet.open = Some("App".into());
        app.stale = true;
        app.form(&ctx).consent_focused(long_ago);
        let reply = app.event(repriseapp::MAIN, Event::Focus(true), &mut ctx);
        assert!(reply.redraw && app.sheet.open.is_none());
        assert!(!app.form(&ctx).consent_press(Instant::now()));

        app.form(&ctx).consent_focused(long_ago);
        app.stale = true;
        assert!(app.form(&ctx).consent_press(Instant::now()), "it asks the same");
        app.sheet.open = Some("App".into());
        app.stale = true;
        assert!(!app.form(&ctx).consent_press(Instant::now()));
    }

    #[test]
    fn the_question_drops_a_program_that_ends_after_its_window_closed() {
        let mut app = Installer::new(Target::Uninstall("/d/org.example.App.desktop".into()));
        app.waker = Some(repriseapp::waker());
        app.worker_msg(Msg::Found(Box::new(Found {
            ready: true,
            programs: Programs::new("org.example.App", "App"),
            ..Found::default()
        })));
        let mut ctx = test_ctx(100);
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert!(app.look_at.is_none());
        app.sheet.open = Some("App".into());
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert!(app.look_at.is_some() && app.sheet.open.is_some());
        app.look_at = Some(Instant::now());
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert!(app.sheet.open.is_none() && app.look_at.is_none());
    }

    #[test]
    fn the_settings_go_only_when_their_box_is_checked_and_the_program_is_closed() {
        let root = std::env::temp_dir().join(format!("reprise-sheet-own-{}", std::process::id()));
        let app_id = "org.example.App";
        for dir in ["var/app", ".var/app"] {
            let version = if dir == "var/app" { "x86_64/stable" } else { "" };
            std::fs::create_dir_all(root.join(dir).join(app_id).join(version)).unwrap();
        }
        let own = Settings::of(app_id, &root, &[root.join("var")]);
        std::fs::remove_dir_all(&root).unwrap();
        let (go, asked) = channel();
        let mut app = Installer::new(Target::Uninstall("/d/org.example.App.desktop".into()));
        app.go = Some(go);
        app.worker_msg(Msg::Found(Box::new(Found {
            ready: true,
            settings: Some(own.unwrap()),
            ..Found::default()
        })));
        let ctx = test_ctx(100);
        assert_eq!(app.form(&ctx).checked(installsheet::SETTINGS), Some(false));
        assert!(app.sheet.note.contains("are kept, in .var/app/org.example.App"));

        app.sheet.settings = Some(true);
        app.follow_box();
        assert!(app.sheet.note.contains("go to the Recycle Bin"));
        assert_eq!(app.form(&ctx).checked(installsheet::SETTINGS), Some(true));
        app.choose(Choice::Go);
        assert_eq!(asked.try_recv().map(|g| g.checked), Ok(true));

        app.set_stage(Stage::Asking { ready: true });
        app.sheet.open = Some("App".into());
        app.follow_box();
        assert!(app.sheet.note.contains("Close it first"));
        assert_eq!(app.form(&ctx).checked(installsheet::SETTINGS), Some(false));
        app.choose(Choice::Go);
        assert_eq!(asked.try_recv().map(|g| g.checked), Ok(false));
    }

    #[test]
    fn an_appimage_that_cannot_go_keeps_its_entry() {
        use std::io::{Error, ErrorKind};
        let image = Path::new("/apps/App.AppImage");
        for (trashed, leaves) in [
            (Ok(()), true),
            (Err(ErrorKind::NotFound), true),
            (Err(ErrorKind::CrossesDevices), false),
            (Err(ErrorKind::PermissionDenied), false),
        ] {
            let mut left = false;
            let trash = |p: &Path| {
                assert_eq!(p, image);
                trashed.map_err(Error::from)
            };
            let ended = remove_appimage(image, trash, |_| {
                left = true;
                Ok(())
            });
            assert_eq!((left, ended.is_ok()), (leaves, leaves), "{trashed:?}");
        }
    }

    #[test]
    fn of_an_appimage_that_is_not_there_only_the_entry_goes() {
        let image = Path::new("/run/media/nobody/no-such-drive/App.AppImage");
        let mut found = Found::default();
        let plan = appimage_plan(image.into(), &mut found);
        assert_eq!((found.ready, plan), (true, Plan::AppImageEntry(image.into())));
        assert!(found.note.contains("or its drive is not connected"), "{}", found.note);
    }

    #[test]
    fn an_entry_uninstalls_the_branch_it_names_and_none_of_several_by_guess() {
        let of = |branches: &[&str], exec: &str| {
            let app = |b: &&str| flatpak::AppOf {
                id: "org.a.App".into(),
                name: "App".into(),
                reference: format!("org.a.App/x86_64/{b}"),
                size: None,
                version: String::new(),
                origin: "flathub".into(),
            };
            let text = format!("[Desktop Entry]\nName=App\nExec=flatpak run {exec} org.a.App\n");
            let mut found = Found::default();
            let listed = Ok(branches.iter().map(app).collect());
            let a = flatpak_of(listed, "org.a.App", &text, &mut found).ok_or(found.note.clone())?;
            match read_flatpak(a, Installation::User, &mut found) {
                Plan::Flatpak { args, .. } => Ok(args.join(" ")),
                plan => panic!("{plan:?}"),
            }
        };
        let goes = |branch: &str| Ok(format!("uninstall --user app/org.a.App/x86_64/{branch}"));
        assert_eq!(of(&["stable", "beta"], "--branch=beta --command=app"), goes("beta"));
        assert_eq!(of(&["stable"], ""), goes("stable"));
        assert_eq!(of(&["stable", "beta"], ""), Err(tr!("installer-note-branches")));
        assert_eq!(of(&["stable"], "--branch=beta"), Err(tr!("installer-note-not-there")));
    }

    #[test]
    fn a_list_that_cannot_be_read_does_not_say_that_a_program_is_gone() {
        let mut found = Found::default();
        let is = |n: &&str| *n == "k";
        assert_eq!(known(Ok(vec!["j", "k"]), is, &mut found), Some("k"));
        assert_eq!(found.note, "");
        assert_eq!(known(Ok(vec!["j"]), is, &mut found), None);
        assert_eq!(found.note, tr!("installer-note-not-there"));
        assert_eq!(known(Err("snapd is busy.".into()), is, &mut found), None);
        assert!(found.note.contains("could not find out") && found.note.contains("snapd is busy."));
    }

    #[test]
    fn the_sheet_closes_while_a_wine_programs_uninstaller_runs() {
        let running = || Msg::Progress { fraction: None, doing: tr!("installer-doing-wine") };
        let mut app = Installer::new(Target::Wine("/p".into(), "Notes".into()));
        app.worker_msg(running());
        let mut ctx = test_ctx(100);
        assert!(app.event(repriseapp::MAIN, Event::CloseRequest, &mut ctx).quit);
        for doing in [tr!("installer-doing-wine"), tr!("installer-doing-wine-stays")] {
            app.worker_msg(Msg::Progress { fraction: None, doing: doing.clone() });
            let cut = reprisekit::interfaces::form_overflows(|look, forms, text| {
                let px = forms.fonts.size_px;
                let form = installsheet::form(&app.sheet, text, px, forms.text);
                let whole = form.items.iter().any(|i| {
                    matches!(&i.control, reprisekit::controls::form::Control::Label { text, .. } if *text == doing)
                });
                assert!(whole, "{look:?} cuts \"{doing}\"");
                vec![("running".into(), form)]
            });
            assert!(cut.is_empty(), "{}", cut.join("\n"));
        }

        let mut app = Installer::new(Target::Package("hexyl".into()));
        app.worker_msg(running());
        assert!(!app.event(repriseapp::MAIN, Event::CloseRequest, &mut ctx).quit);
    }

    #[test]
    fn a_target_that_is_not_there_uninstalls_nothing() {
        let gone = Target::Wine("/no/such/prefix".into(), "{AB}".into());
        let (found, plan) = read_named(&gone, None);
        assert_eq!((found.ready, plan), (false, Plan::Nothing));
        let unlisted = Target::Package("no-such-package".into());
        let (found, plan) = read_named(&unlisted, None);
        assert_eq!((found.ready, plan), (false, Plan::Nothing));
    }

    #[test]
    fn a_command_that_went_is_not_called_a_part_of_the_system() {
        for (named, note, refused) in [
            (Named::Gone, tr!("installer-note-not-there"), false),
            (Named::Other, tr!("installer-note-not-listed"), true),
        ] {
            let mut found = Found::default();
            let plan = command_plan("hexyl", named, None, &mut found);
            assert_eq!((found.ready, plan), (false, Plan::Nothing));
            assert_eq!((found.note, found.refused), (note, refused));
        }
    }

    #[test]
    fn clean_up_goes_once_what_it_removes_is_gone() {
        let mut app = Installer::new(Target::Uninstall("/d/org.example.App.desktop".into()));
        app.worker_msg(Msg::Ended(Ok(())));
        app.worker_msg(Msg::CleanUp(true));
        app.worker_msg(Msg::DoneNote("Its settings are kept.".into()));
        app.worker_msg(Msg::CleanUp(false));
        let ctx = test_ctx(100);
        assert!(app.form(&ctx).item(installsheet::CLEAN_UP).is_none());
        assert_eq!(app.sheet.note, "Its settings are kept.");
    }

    #[test]
    fn an_open_snaps_question_asks_to_save_first() {
        for (snap, first) in [(None, false), (Some("app".to_string()), true)] {
            let mut app = Installer::new(Target::Uninstall("/d/app_app.desktop".into()));
            let mut programs = Programs::new("app_app", "App");
            programs.snap = snap;
            app.worker_msg(Msg::Found(Box::new(Found {
                ready: true,
                programs,
                ..Found::default()
            })));
            assert_eq!(app.sheet.save_first, first);
        }
    }

    #[test]
    fn an_uninstall_that_leaves_runtimes_offers_clean_up_which_only_opens_disk_usage() {
        let mut app = Installer::new(Target::Uninstall("/d/org.example.App.desktop".into()));
        app.worker_msg(Msg::Ended(Ok(())));
        let ctx = test_ctx(100);
        assert!(app.form(&ctx).item(installsheet::CLEAN_UP).is_none());
        app.worker_msg(Msg::CleanUp(true));
        let form = app.form(&ctx);
        assert!(form.item(installsheet::CLEAN_UP).is_some());
        assert!(!form.consent_press(Instant::now()), "a press meant for Uninstall");
        let reply = app.choose(Choice::CleanUp);
        assert_eq!(reply.spawn, [["reprise-diskusage", "--cleanup=runtimes"]]);
        assert!(!reply.quit);
    }

    #[test]
    fn the_question_says_what_else_an_uninstall_touches_and_shows_it_whole() {
        let kept = tr!("installer-note-kept-files");
        let hexyl = ["hexyl".to_string()];
        assert!(command_note(&hexyl, &[], &kept).starts_with(&kept));
        let unread = command_note(&hexyl, &["/etc/fstab".into()], &kept);
        assert!(unread.starts_with("Reprise could not check /etc/fstab, which may start it."));
        let itself = tr!("installer-note-by-itself");
        let others = ["foot-terminfo".to_string(), "foot-themes".to_string()];
        for (note, word) in [
            (unread, "kept"),
            (format!("{kept} {itself}"), "startup"),
            (snap_note("kolourpaint", true), "startup"),
            (format!("{} {itself}", also(&others, Verb::Uninstall)), "startup"),
        ] {
            let mut app = Installer::new(Target::Package("hexyl".into()));
            app.worker_msg(Msg::Found(Box::new(Found {
                note: note.clone(),
                ready: true,
                ..Found::default()
            })));
            app.form(&test_ctx(100));
            let form = app.form.as_ref().unwrap();
            assert!(installsheet::shows_whole(&app.sheet, form, word), "{note}");
        }
    }

    #[test]
    fn a_wine_programs_uninstaller_starts_with_the_sheets_activation() {
        let mut app = Installer::new(Target::Wine("/p".into(), "{AB}".into()));
        let (go, go_rx) = channel();
        app.go = Some(go);
        app.worker_msg(Msg::Found(Box::new(Found { ready: true, ..Found::default() })));
        assert_eq!(app.choose(Choice::Go).handoffs, 1);
        assert!(go_rx.try_recv().is_err(), "it waits for the token");
        let handoff = Handoff { token: Some("tok".into()), by_key: false };
        let handed = Event::Handoff(handoff.clone());
        app.event(repriseapp::MAIN, handed, &mut test_ctx(100));
        assert_eq!(go_rx.try_recv().map(|g| g.handoff), Ok(handoff));
    }

    #[test]
    fn the_question_names_an_unread_setting_but_for_crypttab() {
        for (place, told) in [("crypttab", false), ("fstab", true)] {
            let dir = root(&format!("loop-{place}"), &[("etc/profile", "")]);
            // A link to itself is one that root can't read either.
            std::os::unix::fs::symlink(place, dir.join("etc").join(place)).unwrap();
            let called = Called::read(&dir);
            std::fs::remove_dir_all(&dir).unwrap();
            let note = command_note(&["hexyl".into()], &called.unread, "Kept.");
            assert_eq!(note.contains("could not check"), told, "{note}");
        }
    }

    /// On a computer with the settings `files`, where "/usr/bin/fish" is a login shell.
    fn used(name: &str, list: &str, note: &str, files: &[(&str, &str)]) -> (Plan, Found) {
        let dir = root(name, files);
        let called = Called::read(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        let mut found = Found { note: note.into(), ready: true, ..Found::default() };
        let shells = ["fish".to_string()].into();
        let plan = Plan::Remove("x;1;;".into());
        let plan = used_plan(plan, list, &shells, &called, &mut found);
        (plan, found)
    }

    #[test]
    fn a_setting_that_calls_a_program_is_named_and_a_login_shell_is_refused() {
        let settings = [
            ("etc/profile.d/browser.sh", "BROWSER=firefox\n"),
            ("etc/profile.d/own.sh", "firefox\ngimp\n"),
        ];
        let itself = tr!("installer-note-by-itself");
        for (list, note) in [
            (
                "/usr/bin/firefox\n/etc/profile.d/own.sh",
                format!("Kept. {itself} Settings of the system use it: /etc/profile.d/browser.sh."),
            ),
            ("/usr/bin/gimp\n/etc/profile.d/own.sh", format!("Kept. {itself}")),
            ("/usr/bin/gedit", "Kept.".into()),
        ] {
            let (plan, found) = used("named", list, "Kept.", &settings);
            assert!(matches!(plan, Plan::Remove(_)) && found.ready && !found.refused);
            assert_eq!(found.note, note, "{list}");
        }
        let (plan, found) = used("shell", "/usr/bin/fish", "Kept.", &settings);
        assert_eq!(plan, Plan::Nothing);
        assert!(!found.ready && found.refused);
    }

    #[test]
    fn what_goes_with_a_program_shows_whole_before_the_settings_that_call_it() {
        let settings = [
            ("usr/share/dbus-1/services/x.service", "Exec=firefox\n"),
            ("usr/lib/systemd/user/session-restore.service", "ExecStart=/usr/bin/firefox\n"),
        ];
        let others = ["foot-terminfo".to_string(), "foot-themes".to_string()];
        let also = also(&others, Verb::Uninstall);
        let itself = tr!("installer-note-by-itself");
        for (list, goes) in [
            ("/usr/bin/firefox", also.clone()),
            ("/usr/bin/firefox\n/usr/lib/systemd/user/x.service", format!("{also} {itself}")),
        ] {
            let (_, found) = used("goes", list, &also, &settings);
            let note = found.note.clone();
            let calls = "use it: /usr/lib/systemd/user/session-restore.service and 1 more.";
            assert!(note.starts_with(&goes) && note.ends_with(calls), "{note}");
            let mut app = Installer::new(Target::Uninstall("/a/firefox.desktop".into()));
            app.worker_msg(Msg::Found(Box::new(found)));
            app.form(&test_ctx(100));
            let form = app.form.as_ref().unwrap();
            assert!(installsheet::shows_whole(&app.sheet, form, "more"), "{note}");
        }
    }

    #[test]
    fn a_question_with_much_to_say_grows_until_it_shows_it_whole() {
        let file = "etc/profile.d/a-long-name-for-the-settings-of-a-program.sh";
        let settings = [(file, "tool\n"), ("etc/profile.d/other.sh", "tool\n")];
        let list = "/usr/bin/tool\n/usr/lib/systemd/system/tool.service";
        for (n, name) in
            [(3, "tool-companion-package"), (9, "gnome-shell-extension-with-a-long-package-name")]
        {
            let others: Vec<String> = (0..n).map(|i| format!("{name}-{i}")).collect();
            let (_, found) = used("much", list, &also(&others, Verb::Uninstall), &settings);
            assert!(found.note.ends_with(&format!("{file} and 1 more.")));
            for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
                for pct in [100, 150] {
                    let mut ctx = test_ctx(pct);
                    ctx.theme = reprisekit::interfaces::theme_for(look).with_text_size(pct);
                    ctx.text = reprisekit::text::TextRenderer::load(&ctx.theme.fonts).into();
                    let mut app = Installer::new(Target::Uninstall("/a/tool.desktop".into()));
                    app.event(repriseapp::MAIN, Event::Resized, &mut ctx);
                    let before = app.initial_size(&ctx);
                    app.worker_msg(Msg::Found(Box::new(Found {
                        note: found.note.clone(),
                        ready: true,
                        ..Found::default()
                    })));
                    app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
                    app.form(&ctx);
                    let form = app.form.as_ref().unwrap();
                    let at = format!("{look:?}, {pct}%, {n} packages");
                    assert!(installsheet::shows_whole(&app.sheet, form, "more"), "{at}");
                    assert!(app.initial_size(&ctx).1 > before.1, "{at}");
                    let cancel = form.rect(form::CANCEL).unwrap();
                    assert!(cancel.bottom() <= app.initial_size(&ctx).1, "{at}");
                }
            }
        }
    }

    #[test]
    fn what_an_uninstall_left_shows_whole() {
        let kept = tr!("installer-note-kept-files");
        let command = "sudo pacman -Rs $(pacman -Qdtq)";
        for left in [
            tr!("installer-left-runtimes", size = "1023 MB"),
            tr!("installer-left-packages", count = 124, before = 124, command = command),
        ] {
            let mut app = Installer::new(Target::Uninstall("/a/x.desktop".into()));
            app.worker_msg(Msg::Ended(Ok(())));
            app.worker_msg(Msg::DoneNote(format!("{kept} {left}")));
            app.form(&test_ctx(100));
            let form = app.form.as_ref().unwrap();
            assert!(installsheet::shows_whole(&app.sheet, form, "stay"), "{left}");
        }
    }

    #[test]
    fn the_private_copy_goes_with_the_sheet_after_a_run() {
        let dir = std::env::temp_dir().join(format!("reprise-install-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("foot.pkg.tar.zst"), b"x").unwrap();
        let app = Installer::new(Target::Install("/d/foot.pkg.tar.zst".into()));
        lock(&app.stop).copy = Some(dir.clone());
        let (poster, _rx) = Poster::channel(repriseapp::waker());
        let ran = run(
            &Plan::Nothing,
            Verb::Install,
            None,
            &poster,
            &app.stop,
            &Handoff::default(),
            &mut Known::default(),
        );
        assert!(ran.is_err());
        drop(app);
        assert!(!dir.exists());
    }

    #[test]
    fn a_package_file_install_that_would_remove_reprise_offers_only_close() {
        let mut app = Installer::new(Target::Install("/home/u/Downloads/x_1_amd64.deb".into()));
        let (go, go_rx) = channel();
        app.go = Some(go);
        let touched = packagekit::Touched {
            added: vec!["libx;1-1;amd64;local".into()],
            removed: vec!["reprise;0.1.0-1;amd64;installed".into()],
        };
        let mut found = Found { name: "x".into(), ..Found::default() };
        let plan = file_plan(&touched, "amd64", "/home/u/Downloads/x_1_amd64.deb", "x", &mut found);
        assert_eq!(plan, Plan::Nothing);
        app.worker_msg(Msg::Found(Box::new(found)));
        assert_eq!(app.sheet.stage, Stage::Refused);
        assert_eq!(app.sheet.note, "Installing it would remove reprise (part of Reprise).");
        assert!(!app.choose(Choice::Go).redraw);
        assert!(go_rx.try_recv().is_err());
        let close = app.sheet.choice(&reprisekit::controls::form::Event::Default);
        assert_eq!(close, Some(Choice::Close));
    }

    #[test]
    fn an_arch_package_that_conflicts_with_an_installed_one_is_refused_up_front() {
        let path = Path::new("/home/u/Downloads/x-1-1-any.pkg.tar.zst");
        let mut found = Found::default();
        let plan = pacman_plan(path, "x", &["less".into()], &mut found);
        assert_eq!(plan, Plan::Nothing);
        assert!(found.refused && !found.ready);
        assert_eq!(found.note, "It conflicts with 1 installed package: less. Uninstall it first.");
        let mut found = Found::default();
        let plan = pacman_plan(path, "x", &["less".into(), "reprise".into()], &mut found);
        assert_eq!(plan, Plan::Nothing);
        assert!(found.refused);
        assert_eq!(found.note, "Installing it would remove reprise (part of Reprise).");
    }
}
