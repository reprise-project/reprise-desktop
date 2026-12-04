//! What a session starts from under home: the state file, the kept window frames, the file
//! dialogs' kept places, the desktop widgets and the Quick Launch bar, plus the saved display
//! layouts ([`file_within`]). `State::new` reads them on a worker for [`WAIT`], as home may sit
//! on a network mount that stopped answering. Past the wait, or when a read fails, the session
//! starts with the defaults and `State::persisted` unset: saves of what the state file holds are
//! dropped (they take a `state::Read`), the session restore waits, and a crash restart starts
//! locked. [`read_late`] waits on that read, tries again on a failure from [`RETRY`] up to
//! [`RETRY_MOST`] apart, and [`landed`] takes the files as a start that read them in time would
//! have; what changed in between is dropped.
use crate::compositor::State;
use crate::config::Config;
use crate::keptframes::KeptFrames;
use crate::quicklaunch::QuickItem;
use crate::state::Persisted;
use reprisexdg::worker::{Answer, WAIT, Worker};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

static READS: LazyLock<Worker> = LazyLock::new(|| Worker::new("state file"));

/// How long after a failed read the next one starts; each failure doubles it up to [`RETRY_MOST`].
const RETRY: Duration = Duration::from_secs(5);
const RETRY_MOST: Duration = Duration::from_secs(60);

pub struct Saved {
    pub persisted: Persisted,
    pub kept: KeptFrames,
    pub file_dialog: crate::filedlggeom::Kept,
    pub widgets: crate::deskwidgets::store::Store,
    pub quicklaunch: Vec<QuickItem>,
}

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
    /// Err when a file is there and does not read; a missing one reads as its defaults.
    fn read(paths: &Paths, config: &Config) -> std::io::Result<Saved> {
        let persisted = crate::state::try_load_from(&paths.state)?;
        let kept = crate::state::text_of(&paths.kept)?;
        let file_dialog = crate::state::text_of(&paths.file_dialog)?;
        let widgets = crate::deskwidgets::store::Store::load_from(&paths.widgets)?;
        let quicklaunch = crate::taskbarview::load_quicklaunch(config, &persisted.quicklaunch)?;
        Ok(Saved {
            persisted,
            kept: KeptFrames::parse(paths.kept.clone(), &kept),
            file_dialog: crate::filedlggeom::Kept::parse(paths.file_dialog.clone(), &file_dialog),
            widgets,
            quicklaunch,
        })
    }

    /// What a start that read none of them has.
    pub fn empty(paths: &Paths) -> Saved {
        Saved {
            persisted: Persisted::default(),
            kept: KeptFrames::empty(paths.kept.clone()),
            file_dialog: crate::filedlggeom::Kept::parse(paths.file_dialog.clone(), ""),
            widgets: Default::default(),
            quicklaunch: Vec::new(),
        }
    }
}

/// Moves an older state file's `[display]` into `config.toml` (`migrate`) on the start's worker,
/// ahead of [`at_start`]; past [`WAIT`] the move goes on there, and the reads wait behind it.
pub fn migrate(config: &Path) {
    let (config, state) = (config.to_path_buf(), crate::state::path());
    if READS
        .ask(WAIT, move || crate::migrate::run(&config, &state))
        .is_none()
    {
        log::warn!("state file: home does not answer; its migration waits");
    }
}

/// The start's read of [`Saved`] that went past its wait or failed, for [`read_late`].
pub struct Owed(Option<Answer<std::io::Result<Saved>>>);

/// [`Saved`] within [`WAIT`]; else what [`read_late`] waits on.
pub fn at_start(config: &Config) -> Result<Saved, Owed> {
    let stuck = READS.stuck();
    let answer = READS.send(read(config));
    let answered = if stuck { None } else { answer.wait(WAIT) };
    match answered {
        Some(Ok(saved)) => Ok(saved),
        Some(Err(e)) => {
            log::warn!("state folder: {e}; the session starts with the defaults");
            Err(Owed(None))
        }
        None => {
            log::warn!("state file: home does not answer; the session starts with the defaults");
            Err(Owed(Some(answer)))
        }
    }
}

/// The read of [`Saved`], with the paths taken on the loop: a test's state file is its own.
fn read(config: &Config) -> impl FnOnce() -> std::io::Result<Saved> + Send + 'static {
    let (paths, config) = (Paths::now(), config.clone());
    move || Saved::read(&paths, &config)
}

/// A file beside the state file, read on the start's worker within [`WAIT`]: None past it, and at
/// once while that worker waits on home.
pub fn file_within(path: PathBuf) -> Option<String> {
    let text = READS.ask(WAIT, move || {
        std::fs::read_to_string(path).unwrap_or_default()
    });
    if text.is_none() {
        log::warn!("state folder: home does not answer; the file is left out");
    }
    text
}

/// For a start whose read went past its wait or failed, takes that read when it lands, and tries
/// again while reads fail. Runs once, after `tray::setup`.
pub fn read_late(state: &mut State) {
    match state.start_owed.take() {
        Some(Owed(Some(answer))) => wait_on(state, answer, RETRY),
        Some(Owed(None)) => retry(state, RETRY),
        None => {}
    }
}

/// Waits on `answer` on a file job; a failure tries again `after` later.
fn wait_on(state: &mut State, answer: Answer<std::io::Result<Saved>>, after: Duration) {
    state.spawn_fs_job(move || {
        let read = answer.recv();
        Box::new(move |state: &mut State| took(state, read, after))
    });
}

/// Takes a read that ended: None when its job panicked.
fn took(state: &mut State, read: Option<std::io::Result<Saved>>, after: Duration) {
    match read {
        Some(Ok(saved)) => landed(state, saved),
        Some(Err(e)) => {
            log::warn!("state folder: {e}; reading it again in {after:?}");
            retry(state, after);
        }
        None => {
            log::warn!("state folder: its read failed; reading it again in {after:?}");
            retry(state, after);
        }
    }
}

/// Reads [`Saved`] again on the start's worker `after` from now.
fn retry(state: &mut State, after: Duration) {
    let armed = state
        .handle
        .insert_source(Timer::from_duration(after), move |_, _, state| {
            let answer = READS.send(read(&state.config));
            wait_on(state, answer, (after * 2).min(RETRY_MOST));
            TimeoutAction::Drop
        });
    if let Err(e) = armed {
        log::warn!("state folder: no timer to read it again: {e}; its saves stay off");
    }
}

fn landed(state: &mut State, saved: Saved) {
    log::info!("state file: home answered; the session takes it");
    let p = saved.persisted;
    state.persisted = Some(p.clone());
    state.bar_shared.take_saved(&p);
    state.quicklaunch = saved.quicklaunch;
    state.take_kept(saved.kept);
    state.wm.file_dialog = saved.file_dialog;
    state.take_widgets(saved.widgets);
    state.launches = crate::launches::Launches::from_saved(&p.start_pins, &p.launches);
    state.jump_pins = crate::jumppins::JumpPins::from_saved(&p.jump_pins);
    state.session.take_saved(&p);
    if p.screen_locked && !state.desktop_locked() {
        crate::state::save_screen_locked(false);
    }
    crate::dialogview::take_saved(state, &p);
    crate::tray::take_saved(state, &p);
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

    fn unread() -> Harness {
        let mut h = Harness::new();
        h.state.persisted = None;
        h
    }

    /// A state file of the test's own in a fresh folder, holding `text`; a folder in its place for
    /// None, which reads as an error.
    fn own_state(name: &str, text: Option<&str>) -> PathBuf {
        let dir = crate::harness::scratch().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("state.toml");
        match text {
            Some(text) => {
                std::fs::create_dir_all(&dir).expect("mkdir");
                std::fs::write(&path, text).expect("write");
            }
            None => std::fs::create_dir_all(&path).expect("mkdir"),
        }
        crate::state::OWN_PATH.set(Some(path.clone()));
        path
    }

    #[test]
    fn a_state_file_that_does_not_read_is_an_error_not_the_defaults() {
        own_state("state-unreadable", None);
        let read = Saved::read(&Paths::now(), &crate::config::Config::default());
        assert!(read.is_err(), "a read error lands nothing");
    }

    #[test]
    fn a_read_that_fails_keeps_saves_off_and_is_tried_again_until_one_lands() {
        let path = own_state("state-fails", None);
        let mut h = unread();
        let failed = std::io::Error::other("the mount went away");
        took(&mut h.state, Some(Err(failed)), Duration::from_millis(10));
        h.run_for(60);
        assert!(h.state.state_read().is_none(), "the defaults never land");
        let queued = crate::state::QUEUED.get();
        h.state.save_taskbar_state();
        assert_eq!(crate::state::QUEUED.get(), queued, "no save goes out");
        std::fs::remove_dir(&path).expect("rmdir");
        std::fs::write(&path, "run_history = [\"calc\"]\n").expect("write");
        h.until("a later read lands", |s| s.state_read().is_some());
        assert_eq!(h.state.dialogs.run_history, ["calc"]);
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
