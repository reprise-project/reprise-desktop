//! A program's answer to an event, and the spawns it asks for.

use crate::{Accept, DragAction, DragOut, FileClip, WinId};
use reprisebus::instance::Handoff;
use reprisefs::apps::AppId;
use reprisefs::deadline::ACTION_DEADLINE;
use reprisekit::pointer::Shape;
use reprisekit::raster::{Rect, Scrolled};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

/// Runs `argv` detached with no activation token, for a start no input asked for or a process
/// without a window. A `dir` that is gone fails the start. With a `scope` the child waits until it
/// is in it ([`reprisefs::scope::hold`]), so this blocks on the session bus.
pub fn spawn_in(
    argv: &[OsString],
    dir: Option<&Path>,
    scope: Option<&AppId>,
) -> std::io::Result<()> {
    spawn_handed(argv, dir, scope, &Handoff::default())
}

pub(crate) static BY_REPRISE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Whether starts go to Reprise first ([`crate::Extended::starts_by_reprise`]). Their tokens are
/// still asked for, for a Reprise that does not take them.
pub(crate) fn by_reprise() -> bool {
    #[cfg(test)]
    if let Some(by) = TEST_BY_REPRISE.get() {
        return by;
    }
    BY_REPRISE.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
thread_local! {
    /// For this test thread, so no test start reaches the session's Reprise.
    pub(crate) static TEST_BY_REPRISE: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

/// Asks Reprise to make `start`, whose window then takes the keyboard only until the user turns
/// elsewhere. None when Reprise did not take it; the caller then starts it itself. Blocks.
pub fn start_by_reprise(start: &reprisebus::tray::Start) -> Option<std::io::Result<()>> {
    by_reprise().then(|| reprisebus::tray::launch(start)).flatten()
}

/// [`spawn_handed`] through [`start_by_reprise`] first, for a start the user made. `entry`: `scope`
/// is the desktop entry it starts, not the name of a program file. Blocks.
pub fn start_handed(
    argv: &[OsString],
    dir: Option<&Path>,
    scope: Option<&AppId>,
    entry: bool,
    handoff: &Handoff,
) -> std::io::Result<()> {
    start_through(argv, dir, scope, entry, handoff, start_by_reprise, spawn_handed)
}

/// Only `own` gets `handoff`'s token: Reprise makes its own grant.
pub(crate) fn start_through(
    argv: &[OsString],
    dir: Option<&Path>,
    scope: Option<&AppId>,
    entry: bool,
    handoff: &Handoff,
    by_reprise: impl FnOnce(&reprisebus::tray::Start) -> Option<std::io::Result<()>>,
    own: impl FnOnce(&[OsString], Option<&Path>, Option<&AppId>, &Handoff) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let start = reprisebus::tray::Start {
        argv: argv.to_vec(),
        dir: dir.map(Path::to_path_buf),
        app: scope.map(|a| a.as_str().to_string()),
        entry,
        by_key: handoff.by_key,
    };
    by_reprise(&start).unwrap_or_else(|| own(argv, dir, scope, handoff))
}

/// The app whose scope `argv` starts in: `named`, else a program looked up by its bare name as
/// itself. In its starter's scope it would ask for permissions, and end, as that program.
pub(crate) fn scope_of(argv: &[OsString], named: Option<&AppId>) -> Option<AppId> {
    let bare = || argv.first()?.to_str().filter(|program| !program.contains('/'));
    named.cloned().or_else(|| AppId::new(bare()?))
}

/// How `path` opens in its type's program, without one in its folder. Reads the lists and the file.
pub fn opening(path: &std::path::Path) -> reprisefs::props::Opening {
    let apps = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
    let globs = reprisefs::apps::mime_globs();
    let terminal = repriseconf::current().terminal.clone();
    let found = reprisefs::props::open_in(path, &globs, &apps, &terminal);
    reprisefs::props::open_command(path, found)
}

/// Off the loop; `report` gets the title and text of a failure's box, and is dropped uncalled once
/// the program runs.
pub fn spawn_opening(
    open: reprisefs::props::Opening,
    handoff: Handoff,
    report: impl FnOnce(String, String) + Send + 'static,
) {
    let app = open.app.map(|a| a.app_id());
    spawn_reported(open.argv, open.dir, app, handoff, report);
}

/// [`spawn_in`] with `handoff`'s token, for a program that starts a process itself in place of
/// [`Reply::spawn`].
pub fn spawn_handed(
    argv: &[OsString],
    dir: Option<&Path>,
    scope: Option<&AppId>,
    handoff: &Handoff,
) -> std::io::Result<()> {
    spawn_then(argv, dir, scope, handoff, |_| {})
}

/// A [`Reply::spawn`]'s process as the program quits; a failure is only logged.
pub(crate) fn spawn_handing(
    argv: &[OsString],
    dir: Option<&Path>,
    scope: Option<&AppId>,
    handoff: &Handoff,
) {
    if let Err(e) = spawn_handed(argv, dir, scope, handoff) {
        log_failed(argv, &e);
    }
}

/// The arguments stay out of the log: they may hold a password that the user typed.
fn log_failed(argv: &[OsString], e: &std::io::Error) {
    log::warn!("start {}: {e}", program_name(argv));
}

/// [`spawn_handed`] for a tray program, whose loop must not wait for the session bus. A balloon
/// tells of a failure.
pub fn spawn_off_loop(argv: Vec<OsString>, scope: Option<AppId>, handoff: Handoff) {
    spawn_reported(argv, None, scope, handoff, |title, text| tell(&title, &text));
}

/// Shows a failed start's box as a balloon, for a program without a window. Blocks.
pub(crate) fn tell(title: &str, text: &str) {
    if let Err(e) = reprisebus::notify::notify(title, "dialog-error", title, text) {
        log::warn!("no balloon for the failed start of {title}: {e}");
    }
}

/// On a thread, as a dead mount's chdir never returns; `report` gets a failure's box, or a
/// time-out's past [`ACTION_DEADLINE`].
pub(crate) fn spawn_reported(
    argv: Vec<OsString>,
    dir: Option<PathBuf>,
    app: Option<AppId>,
    handoff: Handoff,
    report: impl FnOnce(String, String) + Send + 'static,
) {
    let name = program_name(&argv);
    let hung = match dir {
        Some(_) => reprisefs::deadline::not_responding(false, false),
        None => {
            let e = std::io::Error::from_raw_os_error(libc::ETIMEDOUT);
            reprisefs::program::run_failed_text(&name, &e)
        }
    };
    let hung = (name, hung);
    let start = move || {
        let e = start_handed(&argv, dir.as_deref(), app.as_ref(), app.is_some(), &handoff).err()?;
        log_failed(&argv, &e);
        let name = started_name(app, &argv);
        // After a time-out `is_dir` could hang on the same mount.
        let gone = dir.filter(|d| e.kind() != std::io::ErrorKind::TimedOut && !d.is_dir());
        let text = match gone {
            None => reprisefs::program::run_failed_text(&name, &e),
            Some(dir) => reprisefs::apps::ExecRefused {
                name: name.clone(),
                why: Box::new(reprisefs::apps::Refusal::Folder(dir)),
            }
            .to_string(),
        };
        Some((name, text))
    };
    report_within(ACTION_DEADLINE, start, hung, move |(name, text)| report(name, text));
}

/// `report` gets `work`'s failure, or `hung` once `deadline` passes first; a later failure is
/// dropped.
pub(crate) fn report_within<F: Send + 'static>(
    deadline: Duration,
    work: impl FnOnce() -> Option<F> + Send + 'static,
    hung: F,
    report: impl FnOnce(F) + Send + 'static,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    std::thread::spawn(move || match rx.recv_timeout(deadline) {
        Ok(Some(failed)) => report(failed),
        Ok(None) | Err(RecvTimeoutError::Disconnected) => {}
        Err(RecvTimeoutError::Timeout) => {
            log::warn!("a start gave up after {deadline:?}");
            report(hung)
        }
    });
}

/// By the desktop entry of `app`, else of the program `argv` runs, else that program's file name.
fn started_name(app: Option<AppId>, argv: &[OsString]) -> String {
    let named = app.or_else(|| AppId::new(&program_name(argv))).and_then(|app| {
        let entries = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
        reprisefs::apps::entry_for_app_id(&entries, &app, |_| true).map(|e| e.name.clone())
    });
    named.unwrap_or_else(|| program_name(argv))
}

pub(crate) fn program_name(argv: &[OsString]) -> String {
    let program = argv.first().map(Path::new);
    let name = program.and_then(Path::file_name).unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// Runs `then` with the child's pid on the reaper thread before the wait, so the pid cannot be
/// reused under it.
pub(crate) fn spawn_then(
    argv: &[OsString],
    dir: Option<&Path>,
    scope: Option<&AppId>,
    handoff: &Handoff,
    then: impl FnOnce(u32) + Send + 'static,
) -> std::io::Result<()> {
    let Some((program, args)) = argv.split_first() else {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "empty command line"));
    };
    let mut c = Command::new(program);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    handoff.apply(&mut c);
    if let Some(dir) = dir {
        c.current_dir(dir);
    }
    if let Some(app) = scope_of(argv, scope) {
        reprisefs::scope::hold(&mut c, &app)?;
    }
    reprisebus::coredump::restore_in(&mut c);
    let mut child = c.spawn()?;
    std::thread::spawn(move || {
        then(child.id());
        let _ = child.wait();
    });
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reply {
    pub redraw: bool,
    /// The parts of the window (logical px) this event changed, when the rest of it still shows
    /// as in its last frame: the next frame may draw them alone. A caret that moved needs both its
    /// places in them, or that frame is whole. Nothing checks the lines a selection left, nor text
    /// that scrolls in the draw: name them too. `redraw` from this reply or another one before that
    /// frame draws the whole window.
    pub changed: Vec<Rect>,
    /// This part of the window shows moved; `changed`, in px after the move, names all that a whole
    /// draw would show otherwise. Two areas in one frame draw the window whole.
    pub scrolled: Option<Scrolled>,
    /// The window shows as in its last frame, or as the replies since then named. Without it an
    /// answer that asks for nothing leaves the next frame whole, but for `deliver::quiet` events.
    pub unchanged: bool,
    pub redraw_all: bool,
    pub quit: bool,
    pub copy: Option<String>,
    /// Arrives as `Event::Pasted` on this reply's window. Input waits for it up to
    /// [`PASTE_HOLD`](crate::PASTE_HOLD); a slower paste lands after that input.
    pub paste: bool,
    /// Drops every paste out, for any window, and the input waiting on them but for releases; this
    /// reply's own pastes are asked after. For a box reused for the next request.
    pub drop_pastes: bool,
    /// The password box this reply takes down half typed, for no act of the person's: the
    /// compositor hears [`reprisebus::tagmark::WITHDRAWN`], so what is typed on goes nowhere.
    pub withdrawn: Option<WinId>,
    pub copy_primary: Option<String>,
    /// Arrives as `Event::PastedPrimary`, as `paste` does.
    pub paste_primary: bool,
    /// Runs each argument vector as its own process, with a token asked for on the last input so
    /// its window takes the focus even from a running copy.
    pub spawn: Vec<Vec<OsString>>,
    /// Tokens to ask for as `spawn` does, each arriving as `Event::Handoff`, for a program that
    /// starts the process itself ([`spawn_handed`]).
    pub handoffs: usize,
    /// Each `spawn` starts in this app's scope (`reprisefs::scope`).
    pub spawn_app: Option<AppId>,
    /// A desktop entry's `Path=`; the program's own when None.
    pub spawn_dir: Option<PathBuf>,
    /// Spawns [`Reply::and`] kept apart because they asked for different folders or apps.
    pub spawn_each: Vec<(Vec<OsString>, Option<PathBuf>, Option<AppId>)>,
    /// Those a `copy_later` waited for are offered once the program has the keyboard.
    pub copy_files: Option<FileClip>,
    /// Empties the clipboard for files that a later `copy_files` brings.
    pub copy_later: Option<crate::CopyLater>,
    /// Pastes of cuts moved these of their files ([`crate::CutMoved`]).
    pub cut_moved: Vec<crate::CutMoved>,
    /// Arrives as `Event::PastedFiles`, as `paste` does.
    pub paste_files: bool,
    /// PNG bytes, offered as `image/png`.
    pub copy_image: Option<std::sync::Arc<[u8]>>,
    /// Arrives as `Event::PastedImage`, as `paste` does.
    pub paste_image: bool,
    /// Presents the token another process handed over for this window; without a token the
    /// compositor flags its task button. Dropped while the window is not shown.
    pub activate: Option<(WinId, Handoff)>,
    /// Must answer a pointer press still held, whose serial the host uses; the compositor refuses
    /// it otherwise.
    pub start_drag: Option<Box<DragOut>>,
    /// Asks again for the running drag's image, for art that landed since it was drawn.
    pub redraw_drag: bool,
    /// `Some(None)` refuses the drag over the window, `None` leaves the last answer.
    pub drag_accept: Option<Option<Accept>>,
    /// The choice for an `Ask` drop; `Some(None)` (or `Ask`) cancels it.
    pub answer_drop: Option<Option<DragAction>>,
    /// One `Event::Tick` in `TICK_MS` for this reply's window, for something that moves while the
    /// user holds still. Ask again in the answer to the tick for the next.
    pub tick: bool,
    /// More windows to send a tick, as [`Reply::tick`] does.
    pub tick_wins: Vec<WinId>,
    /// Resizes this reply's window from its lower-right corner. Must answer a left press still
    /// held, whose serial the host uses; the compositor refuses it otherwise.
    pub resize: bool,
    /// The main window's new client size (logical px), held inside the compositor's bounds. A
    /// change sends `Event::Resized`. It stands until the compositor asks for another size; a
    /// configure that repeats the last one leaves it.
    pub size: Option<(i32, i32)>,
    /// More windows to draw again.
    pub redraw_wins: Vec<WinId>,
    /// Brings this window to the front with the keyboard, on the last input's serial.
    pub raise: Option<WinId>,
    pub fullscreen: Option<bool>,
    /// Rings `xdg_system_bell_v1`, if there is one. The caller limits how often.
    pub bell: Option<WinId>,
    /// Read from a reply to pointer motion, which must set it each time: the arrow otherwise. A
    /// frameless window's grip keeps its resize arrow.
    pub pointer: Shape,
}

impl Reply {
    pub fn redraw() -> Reply {
        Reply { redraw: true, ..Default::default() }
    }
    pub fn redraw_if(changed: bool) -> Reply {
        Reply { redraw: changed, ..Default::default() }
    }
    pub fn none() -> Reply {
        Reply::default()
    }
    pub fn changed(rects: Vec<Rect>) -> Reply {
        Reply { changed: rects, ..Default::default() }
    }
    /// What a view says of its own scroll; `None` redraws the window.
    pub fn scrolled(by: Option<(Scrolled, Vec<Rect>)>) -> Reply {
        match by {
            Some((by, rects)) => Reply { scrolled: Some(by), ..Reply::changed(rects) },
            None => Reply::redraw(),
        }
    }
    /// Whether this says all that the event changed in the window ([`Reply::changed`],
    /// [`Reply::unchanged`]).
    pub(crate) fn names(&self) -> bool {
        !self.redraw && (self.unchanged || !self.changed.is_empty())
    }
    /// All of the window or parts.
    pub fn draws(&self) -> bool {
        self.redraw || !self.changed.is_empty() || self.scrolled.is_some()
    }
    pub fn redraw_all() -> Reply {
        Reply { redraw_all: true, ..Default::default() }
    }
    pub fn open(open: reprisefs::props::Opening) -> Reply {
        let app = open.app.map(|a| a.app_id());
        Reply { spawn_each: vec![(open.argv, open.dir, app)], ..Reply::redraw_all() }
    }
    pub fn quit() -> Reply {
        Reply { quit: true, ..Default::default() }
    }
    pub fn resize() -> Reply {
        Reply { resize: true, ..Default::default() }
    }
    pub fn start_drag(out: DragOut) -> Reply {
        Reply { start_drag: Some(Box::new(out)), ..Default::default() }
    }
    pub fn drag_accept(accept: Option<Accept>) -> Reply {
        Reply { drag_accept: Some(accept), ..Default::default() }
    }
    pub fn answer_drop(action: Option<DragAction>) -> Reply {
        Reply { answer_drop: Some(action), ..Default::default() }
    }
    /// Adds what [`keys::form_clipboard`](crate::keys::form_clipboard) or a form read for the same
    /// event: `clip`'s copies go first, and either one asking to paste or redraw asks.
    pub fn with_clipboard(self, clip: Reply) -> Reply {
        Reply {
            copy: clip.copy.or(self.copy),
            paste: clip.paste || self.paste,
            copy_primary: clip.copy_primary.or(self.copy_primary),
            paste_primary: clip.paste_primary || self.paste_primary,
            redraw: clip.redraw || self.redraw,
            ..self
        }
    }

    /// Joins the answer of another job landing in the same wake. For a one-off (a copy, a drag)
    /// this reply's goes first.
    pub fn and(self, then: Reply) -> Reply {
        let Reply {
            redraw,
            changed: then_changed,
            scrolled: then_scrolled,
            unchanged,
            redraw_all,
            quit,
            copy,
            paste,
            drop_pastes,
            withdrawn,
            copy_primary,
            paste_primary,
            spawn,
            spawn_app,
            spawn_dir,
            spawn_each: then_each,
            handoffs,
            copy_files,
            copy_later,
            cut_moved,
            paste_files,
            copy_image,
            paste_image,
            activate,
            start_drag,
            redraw_drag,
            drag_accept,
            answer_drop,
            tick,
            mut tick_wins,
            resize,
            size,
            mut redraw_wins,
            raise,
            fullscreen,
            bell,
            pointer,
        } = then;
        let mut changed = self.changed;
        // What was named before a move is in px from before it.
        let mixed = then_scrolled.is_some() && (self.scrolled.is_some() || !changed.is_empty());
        changed.extend(then_changed);
        let mut spawn_each = self.spawn_each;
        spawn_each.extend(then_each);
        let (spawn, spawn_app, spawn_dir) = if spawn.is_empty() {
            (self.spawn, self.spawn_app, self.spawn_dir)
        } else if self.spawn.is_empty() {
            (spawn, spawn_app, spawn_dir)
        } else if (&self.spawn_app, &self.spawn_dir) == (&spawn_app, &spawn_dir) {
            let both = self.spawn.into_iter().chain(spawn).collect();
            (both, spawn_app, spawn_dir)
        } else {
            let (my_dir, my_app) = (self.spawn_dir, self.spawn_app.clone());
            let mine = self.spawn.into_iter();
            spawn_each.extend(mine.map(|argv| (argv, my_dir.clone(), my_app.clone())));
            let theirs = spawn.into_iter();
            spawn_each.extend(theirs.map(|argv| (argv, spawn_dir.clone(), spawn_app.clone())));
            (Vec::new(), None, None)
        };
        Reply {
            redraw: self.redraw || redraw || mixed,
            changed,
            scrolled: self.scrolled.or(then_scrolled),
            unchanged: self.unchanged && unchanged,
            redraw_all: self.redraw_all || redraw_all,
            quit: self.quit || quit,
            copy: self.copy.or(copy),
            paste: self.paste || paste,
            drop_pastes: self.drop_pastes || drop_pastes,
            withdrawn: self.withdrawn.or(withdrawn),
            copy_primary: self.copy_primary.or(copy_primary),
            paste_primary: self.paste_primary || paste_primary,
            spawn,
            spawn_app,
            spawn_dir,
            spawn_each,
            handoffs: self.handoffs + handoffs,
            copy_files: self.copy_files.or(copy_files),
            copy_later: self.copy_later.or(copy_later),
            cut_moved: [self.cut_moved, cut_moved].concat(),
            paste_files: self.paste_files || paste_files,
            copy_image: self.copy_image.or(copy_image),
            paste_image: self.paste_image || paste_image,
            activate: self.activate.or(activate),
            start_drag: self.start_drag.or(start_drag),
            redraw_drag: self.redraw_drag || redraw_drag,
            drag_accept: self.drag_accept.or(drag_accept),
            answer_drop: self.answer_drop.or(answer_drop),
            tick: self.tick || tick,
            tick_wins: {
                let mut wins = self.tick_wins;
                wins.append(&mut tick_wins);
                wins
            },
            resize: self.resize || resize,
            size: self.size.or(size),
            redraw_wins: {
                let mut wins = self.redraw_wins;
                wins.append(&mut redraw_wins);
                wins
            },
            raise: self.raise.or(raise),
            fullscreen: self.fullscreen.or(fullscreen),
            bell: self.bell.or(bell),
            pointer: self.pointer.or(pointer),
        }
    }
}
