//! What a session starts from under home: the state file, the kept window frames, the file
//! dialogs' kept places and the desktop widgets ([`Saved`]), the saved display layouts beside them
//! ([`file_within`]), and the Quick Launch bar. `State::new` reads the state folder and the Quick
//! Launch folder each on its own worker for [`WAIT`], as home may sit on a network mount that
//! stopped answering, and one folder that does not answer holds back only its own read.
//!
//! Past the wait, or when a read fails with an error that can clear, the session starts with the
//! defaults: while the state folder is unread `State::persisted` is unset, saves of what it holds
//! are dropped (they take a `state::Read`), the session restore waits and a crash restart starts
//! locked; while the Quick Launch folder is unread the bar's order is not saved. [`read_late`]
//! waits on each read, tries again from [`RETRY`] up to [`RETRY_MOST`] apart, and lands it as a
//! start that read it in time would have; what changed in between is dropped. An error that lasts
//! (a folder in a file's place, a file in a folder's, a file this user cannot read) gives the
//! defaults at once ([`or_lasting`]). A file whose mode keeps this user out is set aside to a
//! `.bad` name; when its folder refuses that too, it is held (`state::hold`) and no save goes over
//! it until it reads. Any other error, a refusal the mode does not explain included, may clear.
use crate::compositor::State;
use crate::config::Config;
use crate::keptframes::KeptFrames;
use crate::quicklaunch::Scan;
use crate::state::Persisted;
use reprisexdg::worker::{Answer, WAIT, Worker};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// The state folder's reads, in order behind its migration.
static READS: LazyLock<Worker> = LazyLock::new(|| Worker::new("state file"));
static QUICK: LazyLock<Worker> = LazyLock::new(|| Worker::new("quick launch"));

/// How long after a failed read the next one starts; each failure doubles it up to [`RETRY_MOST`].
const RETRY: Duration = Duration::from_secs(5);
const RETRY_MOST: Duration = Duration::from_secs(60);

/// What the state folder holds.
pub struct Saved {
    pub persisted: Persisted,
    pub kept: KeptFrames,
    pub file_dialog: crate::filedlggeom::Kept,
    pub widgets: crate::deskwidgets::store::Store,
}

/// The Quick Launch buttons; None when the folder's error lasts, which leaves the bar empty and
/// its order unsaved.
pub struct Quick(Option<Scan>);

/// The Quick Launch folder read again after it changed ([`reread_quick`]); None when its error
/// lasts.
struct QuickChanged(Option<crate::quicklaunch::Reread>);

/// The files beside the state file, taken on the loop: a test's state file is its own.
pub struct Paths {
    state: PathBuf,
    kept: PathBuf,
    file_dialog: PathBuf,
    widgets: PathBuf,
}

impl Paths {
    pub fn now() -> Paths {
        let state = crate::state::path();
        Paths {
            kept: crate::keptframes::path(),
            file_dialog: state.with_file_name("filedialog.toml"),
            widgets: crate::deskwidgets::store::path(),
            state,
        }
    }
}

impl Saved {
    /// Err when a file is there and does not read, with an error that can clear; a missing one
    /// reads as its defaults.
    fn read(paths: &Paths) -> io::Result<Saved> {
        let persisted = or_lasting(&paths.state, crate::state::try_load_from(&paths.state))?;
        let kept = or_lasting(&paths.kept, crate::state::text_of(&paths.kept))?;
        let file_dialog = or_lasting(
            &paths.file_dialog,
            crate::state::text_of(&paths.file_dialog),
        )?;
        let widgets = crate::deskwidgets::store::Store::load_from(&paths.widgets);
        let widgets = or_lasting(&paths.widgets, widgets)?;
        Ok(Saved {
            persisted,
            kept: KeptFrames::parse(paths.kept.clone(), &kept),
            file_dialog: crate::filedlggeom::Kept::parse(paths.file_dialog.clone(), &file_dialog),
            widgets,
        })
    }

    /// What a start that read none of them has.
    pub fn empty(paths: &Paths) -> Saved {
        Saved {
            persisted: Persisted::default(),
            kept: KeptFrames::empty(paths.kept.clone()),
            file_dialog: crate::filedlggeom::Kept::parse(paths.file_dialog.clone(), ""),
            widgets: Default::default(),
        }
    }
}

/// `read` of the file at `path`, or its defaults when its error lasts (see the module header).
fn or_lasting<T: Default>(path: &Path, read: io::Result<T>) -> io::Result<T> {
    let e = match read {
        Ok(read) => {
            crate::state::unhold(path);
            return Ok(read);
        }
        Err(e) => e,
    };
    if !lasts(&e) {
        return Err(e);
    }
    let shown = path.display();
    if e.kind() == io::ErrorKind::PermissionDenied {
        match reprisefs::ops::locked_with(path, || set_aside(path)).and_then(|set| set) {
            Ok(Some(bad)) => log::warn!(
                "{shown}: {e}; moved to {} and the session starts with its defaults",
                bad.display()
            ),
            Ok(None) => return Err(e),
            Err(set) if !refuses(&set) => return Err(e),
            Err(set) => {
                crate::state::hold(path);
                log::warn!(
                    "{shown}: {e}, and it cannot be moved aside: {set}; the session starts with \
                     its defaults and saves nothing over it"
                );
            }
        }
    } else {
        log::warn!("{shown}: {e}; the session starts with its defaults");
    }
    Ok(T::default())
}

fn refuses(e: &io::Error) -> bool {
    use io::ErrorKind::{PermissionDenied, ReadOnlyFilesystem};
    matches!(e.kind(), PermissionDenied | ReadOnlyFilesystem)
}

/// Moves `path` to the first free `.bad` name beside it (`.bad`, `.bad.1`, ...) when its mode and
/// owner keep this user from reading it; None when they do not, or when it is gone. Err when the
/// file or its folder refuses the move. Runs under the file's editing lock, so it never moves a
/// file a save just wrote.
fn set_aside(path: &Path) -> io::Result<Option<PathBuf>> {
    use std::os::unix::fs::MetadataExt;
    let meta = match std::fs::metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        meta => meta?,
    };
    // SAFETY: geteuid has no preconditions and cannot fail.
    let mine = meta.uid() == unsafe { libc::geteuid() };
    let read_bit = if mine { 0o400 } else { 0o004 };
    if meta.mode() & read_bit != 0 {
        return Ok(None);
    }
    let bad = (0..100)
        .map(|n| match n {
            0 => path.with_extension("toml.bad"),
            n => path.with_extension(format!("toml.bad.{n}")),
        })
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .ok_or_else(|| io::Error::other("no free .bad name"))?;
    std::fs::rename(path, &bad)?;
    Ok(Some(bad))
}

/// A read under home that the start waits on for [`WAIT`] and [`read_late`] lands later.
trait Late: Sized + Send + 'static {
    /// What the log calls it.
    const WHAT: &'static str;
    fn worker() -> &'static Worker;
    /// The read, with the paths taken on the loop: a test's state file is its own.
    fn read(config: &Config) -> impl FnOnce() -> io::Result<Self> + Send + 'static;
    fn land(self, state: &mut State);
}

impl Late for Saved {
    const WHAT: &'static str = "state folder";

    fn worker() -> &'static Worker {
        &READS
    }

    fn read(_: &Config) -> impl FnOnce() -> io::Result<Saved> + Send + 'static {
        let paths = Paths::now();
        move || Saved::read(&paths)
    }

    fn land(self, state: &mut State) {
        landed(state, self);
    }
}

impl Late for Quick {
    const WHAT: &'static str = "quick launch";

    fn worker() -> &'static Worker {
        &QUICK
    }

    fn read(config: &Config) -> impl FnOnce() -> io::Result<Quick> + Send + 'static {
        let (state, config) = (crate::state::path(), config.clone());
        move || {
            let legacy = || legacy_order(&state);
            match crate::taskbarview::load_quicklaunch(&config, legacy) {
                Ok(scan) => Ok(Quick(Some(scan))),
                Err(e) if lasts(&e) => {
                    log::warn!("quick launch: {e}; the bar stays empty");
                    Ok(Quick(None))
                }
                Err(e) => Err(e),
            }
        }
    }

    fn land(self, state: &mut State) {
        let Quick(Some(scan)) = self else {
            return;
        };
        log::info!("quick launch: home answered; the bar takes it");
        state.quicklaunch = scan.items;
        state.quick_read = true;
        state.redraw_taskbars();
        if scan.unkeyed {
            quick_unkeyed(state);
        }
    }
}

impl Late for QuickChanged {
    const WHAT: &'static str = "quick launch";

    fn worker() -> &'static Worker {
        &QUICK
    }

    fn read(config: &Config) -> impl FnOnce() -> io::Result<QuickChanged> + Send + 'static {
        let (dir, terminal) = (reprisefs::quicklaunch::dir(), config.terminal.clone());
        move || {
            let Some(dir) = dir else {
                return Ok(QuickChanged(None));
            };
            match crate::quicklaunch::reread(&dir, &terminal) {
                Ok(reread) => Ok(QuickChanged(Some(reread))),
                Err(e) if lasts(&e) => {
                    log::warn!("quick launch: {e}; the bar stays as it is");
                    Ok(QuickChanged(None))
                }
                Err(e) => Err(e),
            }
        }
    }

    fn land(self, state: &mut State) {
        if let QuickChanged(Some(reread)) = self {
            state.quick_reread(reread);
        }
    }
}

/// Reads the Quick Launch folder again on its worker, behind the start's read, and lands it on
/// the bar (`State::quick_reread`), which opens the order's saves.
pub fn reread_quick(state: &mut State) {
    let answer = QUICK.send(QuickChanged::read(&state.config));
    wait_on(state, answer, RETRY);
}

/// After a Quick Launch scan that read a button before the trust key ([`Scan::unkeyed`]): reads
/// the key on the state folder's worker, as it lives there, then the folder again.
pub fn quick_unkeyed(state: &mut State) {
    if reprisefs::apps::key_cached() {
        return reread_quick(state);
    }
    if std::mem::replace(&mut state.quick_key_asked, true) {
        return;
    }
    let answer = READS.send(reprisefs::apps::warm_key);
    state.spawn_fs_job(move || {
        let warmed = answer.recv() == Some(true);
        Box::new(move |state: &mut State| {
            state.quick_key_asked = false;
            match warmed {
                true => reread_quick(state),
                false => {
                    log::warn!("quick launch: the trust key does not read; launchers stay refused")
                }
            }
        })
    });
}

/// The state file's older Quick Launch order; None unless the file was read and holds one.
fn legacy_order(state: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(state).ok()?;
    let table: toml::Table = toml::from_str(&text).ok()?;
    let order = table.get("quicklaunch")?.as_array()?;
    Some(
        order
            .iter()
            .filter_map(|v| Some(v.as_str()?.to_string()))
            .collect(),
    )
}

/// An error a file or folder gives until someone fixes it.
fn lasts(e: &io::Error) -> bool {
    use io::ErrorKind::{IsADirectory, NotADirectory, PermissionDenied};
    matches!(e.kind(), IsADirectory | NotADirectory | PermissionDenied)
}

/// Moves an older state file's `[display]` into `config.toml` (`migrate`) and, on a `first_login`
/// start, marks one when neither file has anything (`welcome::mark_first_login`), on the start's
/// worker ahead of [`at_start`]; past [`WAIT`] they go on there, and the reads wait behind them.
/// Whether this start marked a first login within the wait.
pub fn migrate(config: &Path, first_login: bool) -> bool {
    let (config, state) = (config.to_path_buf(), crate::state::path());
    let job = move || {
        crate::migrate::run(&config, &state);
        first_login && repriseconf::welcome::mark_first_login(&config, &state)
    };
    let marked = READS.ask(WAIT, job);
    if marked.is_none() {
        log::warn!("state file: home does not answer; its migration waits");
    }
    marked == Some(true)
}

/// Whether `path` is known not to exist, asked on the start's worker within [`WAIT`].
pub fn absent_within(path: PathBuf) -> bool {
    let absent = READS.ask(WAIT, move || {
        matches!(std::fs::symlink_metadata(&path), Err(e) if e.kind() == io::ErrorKind::NotFound)
    });
    absent == Some(true)
}

/// A read the start went on without, for [`read_late`]: its answer, None when it failed.
pub struct Due<T>(Option<Answer<io::Result<T>>>);

/// The reads the start went on without.
#[derive(Default)]
pub struct Owed {
    pub saved: Option<Due<Saved>>,
    pub quick: Option<Due<Quick>>,
    /// The start's Quick Launch scan read a button before the trust key.
    pub quick_key: bool,
}

/// What the session starts from: each read that answered within [`WAIT`], else its defaults and
/// the read in `owed`.
pub struct Start {
    pub saved: Saved,
    /// None while the Quick Launch folder is unread.
    pub quicklaunch: Option<Vec<crate::quicklaunch::QuickItem>>,
    pub owed: Owed,
}

impl Start {
    /// A start that read nothing and owes nothing.
    pub fn empty(paths: &Paths) -> Start {
        Start {
            saved: Saved::empty(paths),
            quicklaunch: Some(Vec::new()),
            owed: Owed::default(),
        }
    }
}

/// Reads both folders at once, waiting on them for [`WAIT`] in all. The trust key is read first on
/// the state folder's worker; the Quick Launch scan waits on it up to half that, and past it shows
/// its launchers refused until the key is read ([`quick_unkeyed`]).
pub fn at_start(config: &Config) -> Start {
    let until = Instant::now() + WAIT;
    let (key_stuck, key) = (READS.stuck(), READS.send(reprisefs::apps::warm_key));
    let saved = send::<Saved>(config);
    let scan = Quick::read(config);
    let quick = (
        QUICK.stuck(),
        QUICK.send(move || {
            if !key_stuck {
                let _ = key.wait(WAIT / 2);
            }
            scan()
        }),
    );
    let paths = Paths::now();
    let (saved, saved_owed) = match settle(saved, until) {
        Ok(saved) => (saved, None),
        Err(due) => (Saved::empty(&paths), Some(due)),
    };
    let (quick, quick_owed) = match settle(quick, until) {
        Ok(Quick(scan)) => (scan, None),
        Err(due) => (None, Some(due)),
    };
    let quick_key = quick.as_ref().is_some_and(|q| q.unkeyed);
    Start {
        saved,
        quicklaunch: quick.map(|q| q.items),
        owed: Owed {
            saved: saved_owed,
            quick: quick_owed,
            quick_key,
        },
    }
}

/// Queues `T`'s read, with whether its worker was stuck: a start waits on no stuck worker.
fn send<T: Late>(config: &Config) -> (bool, Answer<io::Result<T>>) {
    let worker = T::worker();
    (worker.stuck(), worker.send(T::read(config)))
}

fn settle<T: Late>(
    (stuck, answer): (bool, Answer<io::Result<T>>),
    until: Instant,
) -> Result<T, Due<T>> {
    let wait = until.saturating_duration_since(Instant::now());
    let answered = if stuck { None } else { answer.wait(wait) };
    match answered {
        Some(Ok(read)) => Ok(read),
        Some(Err(e)) => {
            log::warn!("{}: {e}; the session starts with the defaults", T::WHAT);
            Err(Due(None))
        }
        None => {
            log::warn!(
                "{}: home does not answer; the session starts with the defaults",
                T::WHAT
            );
            Err(Due(Some(answer)))
        }
    }
}

/// A file beside the state file, read on the start's worker within [`WAIT`]: None past it, at
/// once while that worker waits on home, and when the file is there and does not read.
pub fn file_within(path: PathBuf) -> Option<String> {
    use io::ErrorKind::{InvalidData, NotFound};
    let text = READS.ask(WAIT, move || match std::fs::read_to_string(&path) {
        Ok(text) => Ok(text),
        Err(e) if matches!(e.kind(), NotFound | InvalidData) => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    });
    match text {
        Some(Ok(text)) => return Some(text),
        Some(Err(e)) => log::warn!("state folder: {e}; the file is left out"),
        None => log::warn!("state folder: home does not answer; the file is left out"),
    }
    None
}

/// For a start whose reads went past their wait or failed, takes each read when it lands, and
/// tries again while one fails. Runs once, after `tray::setup`.
pub fn read_late(state: &mut State) {
    let Some(owed) = state.start_owed.take() else {
        return;
    };
    if let Some(due) = owed.saved {
        owe(state, due);
    }
    if let Some(due) = owed.quick {
        owe(state, due);
    }
    if owed.quick_key {
        quick_unkeyed(state);
    }
}

fn owe<T: Late>(state: &mut State, Due(answer): Due<T>) {
    match answer {
        Some(answer) => wait_on(state, answer, RETRY),
        None => retry::<T>(state, RETRY),
    }
}

/// Waits on `answer` on a file job; a failure tries again `after` later.
fn wait_on<T: Late>(state: &mut State, answer: Answer<io::Result<T>>, after: Duration) {
    state.spawn_fs_job(move || {
        let read = answer.recv();
        Box::new(move |state: &mut State| took(state, read, after))
    });
}

/// Takes a read that ended: None when its job panicked.
fn took<T: Late>(state: &mut State, read: Option<io::Result<T>>, after: Duration) {
    match read {
        Some(Ok(read)) => read.land(state),
        Some(Err(e)) => {
            log::warn!("{}: {e}; reading it again in {after:?}", T::WHAT);
            retry::<T>(state, after);
        }
        None => {
            log::warn!(
                "{}: its read failed; reading it again in {after:?}",
                T::WHAT
            );
            retry::<T>(state, after);
        }
    }
}

/// Reads `T` again on its worker `after` from now.
fn retry<T: Late>(state: &mut State, after: Duration) {
    let armed = state
        .handle
        .insert_source(Timer::from_duration(after), move |_, _, state| {
            let answer = T::worker().send(T::read(&state.config));
            wait_on(state, answer, (after * 2).min(RETRY_MOST));
            TimeoutAction::Drop
        });
    if let Err(e) = armed {
        log::warn!(
            "{}: no timer to read it again: {e}; its saves stay off",
            T::WHAT
        );
    }
}

fn landed(state: &mut State, saved: Saved) {
    log::info!("state file: home answered; the session takes it");
    let p = saved.persisted;
    state.persisted = Some(p.clone());
    state.bar_shared.take_saved(&p);
    state.take_kept(saved.kept);
    state.wm.file_dialog = saved.file_dialog;
    state.take_widgets(saved.widgets);
    state.launches =
        crate::launches::Launches::from_saved(&p.start_pins, &p.launches, p.start_browser_unpinned);
    state.jump_pins = crate::jumppins::JumpPins::from_saved(&p.jump_pins);
    state.session.take_saved(&p);
    if p.screen_locked && !state.desktop_locked() {
        crate::state::save_screen_locked(false);
    }
    crate::dialogview::take_saved(state, &p);
    crate::tray::take_saved(state, &p);
    state.layouts_landed();
    state.redraw_taskbars();
    state.relayout_desktop();
    crate::session::wait_ended(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::Host;
    use crate::harness::{Harness, StoppedMount, in_child_with_mounts};

    /// The session starts with its state folder and its Quick Launch folder on mounts that stopped
    /// answering: the bar is empty, nothing the state file holds is saved, the saved display
    /// layouts are left out, and the restore waits.
    #[test]
    fn a_session_starts_with_its_state_and_quick_launch_folders_on_stopped_mounts() {
        if !in_child_with_mounts(
            "startread::tests::a_session_starts_with_its_state_and_quick_launch_folders_on_stopped_mounts",
        ) {
            return;
        }
        let dir = crate::harness::scratch().join("state-stopped");
        let quick = reprisefs::quicklaunch::dir().expect("a Quick Launch folder");
        for d in [&dir, &quick] {
            std::fs::create_dir_all(d).expect("mkdir");
        }
        crate::state::OWN_PATH.set(Some(dir.join("state.toml")));
        let stopped = [StoppedMount::over(&dir), StoppedMount::over(&quick)];
        let mut h = Harness::with_host(crate::config::Config::default(), Host::Session);
        h.output("TEST-1", 1024, 768);
        assert!(h.state.state_read().is_none(), "the state file is owed");
        assert!(h.state.quicklaunch.is_empty());
        assert!(!h.state.quick_read, "the Quick Launch folder is owed");
        h.state.saved_layouts.path = dir.join("displays.toml");
        h.state.display_homes(&[]);
        let queued = crate::state::QUEUED.get();
        h.state.save_taskbar_state();
        assert_eq!(crate::state::QUEUED.get(), queued, "no save goes out");
        crate::session::restore(&mut h.state, &[]);
        assert!(
            h.state.session.held.is_some(),
            "the restore waits for the state file"
        );
        drop(stopped);
    }

    /// Only the Quick Launch folder stops answering: the state file and the saved display layouts
    /// beside it are read at start, and the bar's order is not saved.
    #[test]
    fn a_quick_launch_folder_that_does_not_answer_holds_back_only_the_bar() {
        if !in_child_with_mounts(
            "startread::tests::a_quick_launch_folder_that_does_not_answer_holds_back_only_the_bar",
        ) {
            return;
        }
        own_state("quick-stopped", Some("run_history = [\"calc\"]\n"));
        let quick = reprisefs::quicklaunch::dir().expect("a Quick Launch folder");
        std::fs::create_dir_all(&quick).expect("mkdir");
        let stopped = StoppedMount::over(&quick);
        let mut h = Harness::with_host(crate::config::Config::default(), Host::Session);
        let persisted = h.state.persisted.as_ref().expect("the state file is read");
        assert_eq!(persisted.run_history, ["calc"]);
        assert!(!h.state.quick_read, "the Quick Launch folder is owed");
        assert!(
            crate::startread::file_within(h.state.saved_layouts.path.clone()).is_some(),
            "the saved display layouts are read"
        );
        let queued = crate::state::QUEUED.get();
        h.state.quick_order_changed();
        assert_eq!(crate::state::QUEUED.get(), queued, "the order is not saved");
        drop(stopped);
    }

    /// Fills the child's Quick Launch folder with a plain button and one whose execute bit says a
    /// launcher was allowed.
    fn fill_quick_launch() {
        use std::os::unix::fs::PermissionsExt;
        let quick = reprisefs::quicklaunch::dir().expect("a Quick Launch folder");
        std::fs::create_dir_all(&quick).expect("mkdir");
        for (name, mode) in [("a", 0o644), ("b", 0o755)] {
            let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={name}\n");
            let path = quick.join(format!("{name}.desktop"));
            std::fs::write(&path, text).expect("write");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("chmod");
        }
    }

    fn files(state: &State) -> Vec<&str> {
        state.quicklaunch.iter().map(|q| q.file.as_str()).collect()
    }

    /// The trust key lives in the state folder: with that folder stopped, the bar still fills at
    /// the start, the launcher refused as not checked yet until the key is read.
    #[test]
    fn a_state_folder_that_does_not_answer_leaves_the_quick_launch_bar_filled() {
        if !in_child_with_mounts(
            "startread::tests::a_state_folder_that_does_not_answer_leaves_the_quick_launch_bar_filled",
        ) {
            return;
        }
        fill_quick_launch();
        let folder = reprisexdg::state_home()
            .expect("a state home")
            .join("reprise");
        std::fs::create_dir_all(&folder).expect("mkdir");
        let stopped = StoppedMount::over(&folder);
        let h = Harness::with_host(crate::config::Config::default(), Host::Session);
        assert!(h.state.quick_read, "the Quick Launch folder is read");
        assert_eq!(files(&h.state), ["a.desktop", "b.desktop"]);
        let owed = h.state.start_owed.as_ref().expect("the start's reads");
        assert!(owed.quick_key, "the bar is read again once the key is");
        let crate::config::Action::Exec {
            argv: Err(refused), ..
        } = &h.state.quicklaunch[1].entry.action
        else {
            panic!("the launcher is refused until the key is read");
        };
        assert_eq!(
            *refused.why,
            reprisefs::apps::Refusal::Unchecked,
            "it is not called moved or changed"
        );
        drop(stopped);
    }

    /// A scan that read a launcher before the trust key reads the folder again once the key is
    /// there, and the launcher's button launches it.
    #[test]
    fn a_quick_launch_scan_without_the_trust_key_is_read_again_with_it() {
        if !crate::harness::in_child(
            "startread::tests::a_quick_launch_scan_without_the_trust_key_is_read_again_with_it",
        ) {
            return;
        }
        fill_quick_launch();
        let quick = reprisefs::quicklaunch::dir().expect("a Quick Launch folder");
        crate::harness::trust_launcher(&quick.join("b.desktop"));
        if reprisefs::apps::read_trusted(&quick.join("b.desktop")).is_none() {
            eprintln!("SKIPPED: {} takes no user xattrs", quick.display());
            return;
        }
        let mut h = Harness::new();
        crate::fsjobs::setup(&mut h.state);
        let unkeyed = crate::quicklaunch::Scan {
            items: Vec::new(),
            unkeyed: true,
        };
        h.state.quick_scanned(unkeyed);
        h.until("the folder is read again", |s| s.quicklaunch.len() == 2);
        assert!(matches!(
            h.state.quicklaunch[1].entry.action,
            crate::config::Action::LaunchFile(_)
        ));
    }

    /// A start whose Quick Launch folder did not read keeps the order unsaved until the folder
    /// watch reads it again; a move then is saved.
    #[test]
    fn a_quick_launch_folder_read_again_after_the_start_saves_its_order() {
        if !crate::harness::in_child(
            "startread::tests::a_quick_launch_folder_read_again_after_the_start_saves_its_order",
        ) {
            return;
        }
        fill_quick_launch();
        let quick = reprisefs::quicklaunch::dir().expect("a Quick Launch folder");
        let mut h = Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.state.quick_read = false;
        reread_quick(&mut h.state);
        h.until("the folder is read again", |s| s.quick_read);
        assert_eq!(files(&h.state), ["a.desktop", "b.desktop"]);
        h.state.quicklaunch.swap(0, 1);
        h.state.quick_order_changed();
        crate::state::flush();
        assert_eq!(
            reprisefs::quicklaunch::read_order(&quick),
            Some(vec!["b.desktop".to_string(), "a.desktop".to_string()])
        );
    }

    fn unread() -> Harness {
        let mut h = Harness::new();
        h.state.persisted = None;
        h
    }

    /// A state file of the test's own in a fresh folder, holding `text`; for None a link to
    /// itself, whose error (a loop) is not one that lasts.
    fn own_state(name: &str, text: Option<&str>) -> PathBuf {
        let dir = crate::harness::scratch().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("state.toml");
        match text {
            Some(text) => std::fs::write(&path, text).expect("write"),
            None => std::os::unix::fs::symlink("state.toml", &path).expect("symlink"),
        }
        crate::state::OWN_PATH.set(Some(path.clone()));
        path
    }

    #[test]
    fn a_state_file_that_does_not_read_is_an_error_not_the_defaults() {
        own_state("state-unreadable", None);
        assert!(
            Saved::read(&Paths::now()).is_err(),
            "a read error lands nothing"
        );
    }

    #[test]
    fn a_folder_in_place_of_a_saved_file_or_of_the_state_folder_reads_as_the_defaults() {
        let path = own_state("state-folder", None);
        std::fs::remove_file(&path).expect("unlink");
        std::fs::create_dir(&path).expect("mkdir");
        let saved = Saved::read(&Paths::now()).expect("the defaults");
        assert!(saved.persisted.run_history.is_empty());
        let file = own_state("state-under-file", Some(""));
        crate::state::OWN_PATH.set(Some(file.join("state.toml")));
        assert!(
            Saved::read(&Paths::now()).is_ok(),
            "a file in the folder's place"
        );
    }

    #[test]
    fn a_state_file_this_user_cannot_read_is_moved_to_bad_and_reads_as_the_defaults() {
        use std::os::unix::fs::PermissionsExt;
        let text = "run_history = [\"calc\"]\n";
        let path = own_state("state-root-owned", Some(text));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        if std::fs::read(&path).is_ok() {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "skipped: a file of mode 000 reads (root)"
            );
            return;
        }
        let older = path.with_extension("toml.bad");
        std::fs::write(&older, "older").expect("write");
        let saved = Saved::read(&Paths::now()).expect("the defaults");
        assert!(saved.persisted.run_history.is_empty());
        assert!(!path.exists(), "the file is out of the saves' way");
        assert_eq!(
            std::fs::read_to_string(&older).expect("the older .bad"),
            "older"
        );
        let bad = path.with_extension("toml.bad.1");
        std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        assert_eq!(std::fs::read_to_string(&bad).expect("the .bad copy"), text);
    }

    #[test]
    fn a_state_file_in_a_folder_this_user_cannot_write_is_held_until_it_reads() {
        use std::os::unix::fs::PermissionsExt;
        let path = own_state("state-root-folder", Some("run_history = [\"calc\"]\n"));
        let dir = path.parent().expect("its folder").to_path_buf();
        let mode = |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m));
        mode(&path, 0o000).expect("chmod");
        mode(&dir, 0o500).expect("chmod");
        if std::fs::read(&path).is_ok() {
            mode(&dir, 0o700).expect("chmod");
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "skipped: a file of mode 000 reads (root)"
            );
            return;
        }
        let saved = Saved::read(&Paths::now());
        mode(&dir, 0o700).expect("chmod");
        mode(&path, 0o600).expect("chmod");
        let saved = saved.expect("the defaults");
        assert!(saved.persisted.run_history.is_empty());
        assert!(crate::state::held(&path), "no save goes over the file");
        assert!(!path.with_extension("toml.bad").exists());
        let again = Saved::read(&Paths::now()).expect("the file once it reads");
        assert_eq!(again.persisted.run_history, ["calc"]);
        assert!(
            !crate::state::held(&path),
            "saves go to the file once it reads"
        );
    }

    #[test]
    fn no_save_goes_over_a_held_state_file() {
        let text = "run_history = [\"calc\"]\n";
        let path = own_state("state-held", Some(text));
        crate::state::hold(&path);
        crate::state::save_screen_locked(true);
        crate::state::drop_key("run_history");
        crate::state::flush();
        assert_eq!(std::fs::read_to_string(&path).expect("the file"), text);
    }

    #[test]
    fn a_refusal_the_files_mode_does_not_explain_moves_nothing_and_is_tried_again() {
        let path = own_state("state-refused", Some("run_history = [\"calc\"]\n"));
        let refused = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert!(or_lasting::<Persisted>(&path, Err(refused)).is_err());
        assert!(path.exists(), "the file stays");
        assert!(!path.with_extension("toml.bad").exists());
    }

    #[test]
    fn the_older_quick_launch_order_comes_only_from_a_state_file_read() {
        let path = own_state(
            "state-legacy",
            Some("quicklaunch = [\"b.desktop\", \"a.desktop\"]\n"),
        );
        assert_eq!(
            legacy_order(&path).expect("the order"),
            ["b.desktop", "a.desktop"]
        );
        std::fs::write(&path, "run_history = []\n").expect("write");
        assert_eq!(legacy_order(&path), None, "a file without the key");
        let missing = own_state("state-legacy-unread", None);
        assert_eq!(legacy_order(&missing), None, "a file that does not read");
    }

    #[test]
    fn a_saved_file_that_does_not_read_is_left_out_as_unread() {
        let dir = crate::harness::scratch().join("within-folder");
        std::fs::create_dir_all(&dir).expect("mkdir");
        assert_eq!(
            file_within(dir.clone()),
            None,
            "a folder in the file's place"
        );
        assert_eq!(file_within(dir.join("absent")).as_deref(), Some(""));
    }

    #[test]
    fn a_read_that_fails_keeps_saves_off_and_is_tried_again_until_one_lands() {
        let path = own_state("state-fails", None);
        let mut h = unread();
        let failed = std::io::Error::other("the mount went away");
        took::<Saved>(&mut h.state, Some(Err(failed)), Duration::from_millis(10));
        h.wait_out(60);
        assert!(h.state.state_read().is_none(), "the defaults never land");
        let queued = crate::state::QUEUED.get();
        h.state.save_taskbar_state();
        assert_eq!(crate::state::QUEUED.get(), queued, "no save goes out");
        std::fs::remove_file(&path).expect("unlink");
        std::fs::write(&path, "run_history = [\"calc\"]\n").expect("write");
        h.until("a later read lands", |s| s.state_read().is_some());
        assert_eq!(h.state.dialogs.run_history, ["calc"]);
    }

    #[test]
    fn a_password_in_the_saved_run_history_leaves_the_session_and_the_file() {
        let text = "run_history = [\"smb://bob:pw@nas/a\", \"calc\"]\n";
        let path = own_state("state-password", Some(text));
        let mut h = Harness::with_host(crate::config::Config::default(), Host::Session);
        h.state.persisted = Some(crate::state::load_from(&path));
        crate::dialogview::setup(&mut h.state);
        assert_eq!(h.state.dialogs.run_history, ["smb://bob@nas/a", "calc"]);
        crate::state::flush();
        let kept = crate::state::load_from(&path).run_history;
        assert_eq!(kept, ["smb://bob@nas/a", "calc"]);
    }

    /// Every save of what the state file holds, driven while it is unread.
    #[test]
    fn nothing_the_state_file_holds_is_saved_while_it_is_unread() {
        let mut h = unread();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        let queued = crate::state::QUEUED.get();
        type Save = fn(&mut State);
        h.state.quick_read = false;
        let saves: [(&str, Save); 6] = [
            ("the taskbar", |s| s.save_taskbar_state()),
            ("the kept frames", |s| s.remember_open_windows()),
            ("the forgotten frames", |s| s.forget_window_frames()),
            ("the Quick Launch order", |s| s.quick_order_changed()),
            ("the session", crate::session::save),
            ("the session's end", crate::session::end),
        ];
        for (what, save) in saves {
            save(&mut h.state);
            assert_eq!(crate::state::QUEUED.get(), queued, "{what} is not saved");
        }
        h.run_for(20);
        assert_eq!(crate::state::QUEUED.get(), queued, "no save was armed");
    }

    #[test]
    fn a_forget_while_unread_drops_the_frames_that_land() {
        own_state("state-forget", Some(""));
        let mut h = unread();
        h.state.forget_window_frames();
        let mut kept = KeptFrames::empty(h.state.wm.kept.path.clone());
        let frame = crate::windowrules::Remembered {
            output: "DP-1".into(),
            x: 10,
            y: 20,
            width: 640,
            height: 480,
            maximized: false,
            text_size: 100,
            client: false,
            picked: false,
            asked: None,
        };
        kept.store("DP-1", "org.example.A", frame);
        let queued = crate::state::QUEUED.get();
        landed(
            &mut h.state,
            Saved {
                kept,
                ..Saved::empty(&Paths::now())
            },
        );
        assert_eq!(h.state.wm.kept.get("DP-1", "org.example.A"), None);
        assert!(
            crate::state::QUEUED.get() > queued,
            "the empty file is written"
        );
    }

    #[test]
    fn a_restore_hold_that_ran_out_clears_the_restore_mark_the_late_file_holds() {
        let path = own_state("state-restoring", Some("session_restoring = true\n"));
        let mut h = unread();
        crate::session::restore(&mut h.state, &[]);
        crate::session::hold_ran_out(&mut h.state);
        let persisted = crate::state::load_from(&path);
        assert!(persisted.session_restoring);
        let saved = Saved {
            persisted,
            ..Saved::empty(&Paths::now())
        };
        landed(&mut h.state, saved);
        assert!(!h.state.session.restore_unfinished);
        crate::state::flush();
        assert!(!crate::state::load_from(&path).session_restoring);
    }

    #[test]
    fn a_state_file_landing_late_is_taken_and_runs_the_held_restore() {
        let mut h = Harness::with_host(crate::config::Config::default(), Host::Session);
        h.state.persisted = None;
        crate::session::restore(&mut h.state, &[]);
        assert!(h.state.session.held.is_some());
        let persisted = Persisted {
            taskbar_locked: Some(false),
            run_history: vec!["calc".into()],
            ..Persisted::default()
        };
        let saved = Saved {
            persisted,
            ..Saved::empty(&Paths::now())
        };
        landed(&mut h.state, saved);
        assert!(h.state.state_read().is_some());
        assert!(!h.state.bar_shared.locked, "the bar takes the saved lock");
        assert_eq!(h.state.dialogs.run_history, ["calc"]);
        assert!(h.state.session.held.is_none(), "the held restore ran");
        assert!(h.state.session.started);
    }
}
