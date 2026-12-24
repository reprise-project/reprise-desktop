//! A program's answer to an event, and the spawns it asks for.

use crate::{Accept, DragAction, DragOut, FileClip, WinId};
use reprisebus::instance::Handoff;
use reprisefs::apps::AppId;
use reprisefs::deadline::ACTION_DEADLINE;
use reprisekit::pointer::Shape;
use reprisekit::raster::Rect;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

/// Run `argv` as a process of its own in working directory `dir` (the caller's when `None`; a
/// `dir` that is gone fails the start), no shell between, reaped in the background, with no
/// activation token: for a start no input asked for, or for a process that shows no window. With
/// a `scope` the child waits before its exec until it is in that app scope
/// ([`reprisefs::scope::hold`]), so this blocks on the session bus.
pub fn spawn_in(
    argv: &[OsString],
    dir: Option<&Path>,
    scope: Option<&AppId>,
) -> std::io::Result<()> {
    spawn_handed(argv, dir, scope, &Handoff::default())
}

pub(crate) static BY_REPRISE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Whether this program's starts go to Reprise first ([`Extended::starts_by_reprise`] under
/// Reprise). Their tokens are still asked for, for a Reprise that does not take them.
///
/// [`Extended::starts_by_reprise`]: crate::Extended::starts_by_reprise
pub(crate) fn by_reprise() -> bool {
    #[cfg(test)]
    if let Some(by) = TEST_BY_REPRISE.get() {
        return by;
    }
    BY_REPRISE.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
thread_local! {
    /// [`by_reprise`] for this test thread alone, so no test start reaches the session's Reprise.
    pub(crate) static TEST_BY_REPRISE: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

/// Asks Reprise to make `start` when this program's starts go there ([`by_reprise`]): its first
/// window then takes the keyboard only until the user turns elsewhere
/// ([`reprisebus::tray::launch`]). None when they do not, or Reprise did not take it; the caller
/// then starts it itself. Blocks on the start, so for off the loop.
pub fn start_by_reprise(start: &reprisebus::tray::Start) -> Option<std::io::Result<()>> {
    by_reprise()
        .then(|| reprisebus::tray::launch(start))
        .flatten()
}

/// [`spawn_handed`] for a start made for the user, which goes to Reprise first
/// ([`start_by_reprise`]). Blocks on the start, so for off the loop.
pub fn start_handed(
    argv: &[OsString],
    dir: Option<&Path>,
    scope: Option<&AppId>,
    handoff: &Handoff,
) -> std::io::Result<()> {
    start_through(argv, dir, scope, handoff, start_by_reprise, spawn_handed)
}

/// [`start_handed`] with Reprise's start and this program's own passed in. Only `own` gets
/// `handoff`'s token: Reprise's start carries none, as Reprise makes its own grant.
pub(crate) fn start_through(
    argv: &[OsString],
    dir: Option<&Path>,
    scope: Option<&AppId>,
    handoff: &Handoff,
    by_reprise: impl FnOnce(&reprisebus::tray::Start) -> Option<std::io::Result<()>>,
    own: impl FnOnce(&[OsString], Option<&Path>, Option<&AppId>, &Handoff) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let start = reprisebus::tray::Start {
        argv: argv.to_vec(),
        dir: dir.map(Path::to_path_buf),
        app: scope.map(|a| a.as_str().to_string()),
        entry: false,
        by_key: handoff.by_key,
    };
    by_reprise(&start).unwrap_or_else(|| own(argv, dir, scope, handoff))
}

/// Starts `open` in its program's app scope and folder, handed `handoff`; a failure is only
/// logged.
pub fn spawn_opening(open: &reprisefs::props::Opening, handoff: &Handoff) {
    let argv =
        reprisefs::scope::in_scope(&open.argv, open.app.as_ref().map(|a| a.app_id()).as_ref());
    if let Err(e) = spawn_handed(&argv, open.dir.as_deref(), None, handoff) {
        log::warn!("could not start {argv:?}: {e}");
    }
}

/// [`spawn_in`] handed `handoff` ([`Handoff::apply`]): an `Event::Handoff`'s, for a program that
/// starts a process itself in place of [`Reply::spawn`] (off the loop, or to report the exec's
/// error), or the token a request carried.
pub fn spawn_handed(
    argv: &[OsString],
    dir: Option<&Path>,
    scope: Option<&AppId>,
    handoff: &Handoff,
) -> std::io::Result<()> {
    spawn_then(argv, dir, scope, handoff, |_| {})
}

/// A [`Reply::spawn`]'s process, handed `handoff` ([`Handoff::apply`]); a failure is only logged.
pub(crate) fn spawn_handing(argv: &[OsString], dir: Option<&Path>, handoff: &Handoff) {
    if let Err(e) = spawn_then(argv, dir, None, handoff, |_| {}) {
        log::warn!("spawn {argv:?}: {e}");
    }
}

/// [`start_handed`] in `dir` and `apps[0]`'s scope on a thread, as a dead mount's chdir never
/// returns; `report` gets a failure's box, or past [`ACTION_DEADLINE`] a time-out's.
pub(crate) fn spawn_reported(
    argv: Vec<OsString>,
    dir: Option<PathBuf>,
    apps: [Option<AppId>; 2],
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
        let e = start_handed(&argv, dir.as_deref(), apps[0].as_ref(), &handoff).err()?;
        log::warn!("spawn {argv:?} in {dir:?}: {e}");
        let name = started_name(&apps, &argv);
        // A start timed out may have waited on `dir`'s mount, which `is_dir` would wait on too.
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
    report_within(ACTION_DEADLINE, start, hung, move |(name, text)| {
        report(name, text)
    });
}

/// Runs `work` on a thread and hands `report` the failure it returns, or `hung` once `deadline`
/// passes first; a failure after that is dropped.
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

/// The name of the first of `apps` there is, by its desktop entry, else of the program `argv`
/// runs: an app whose entry is gone does not go by the name of the one after it.
fn started_name(apps: &[Option<AppId>], argv: &[OsString]) -> String {
    let named = apps.iter().flatten().next().and_then(|app| {
        let entries = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
        reprisefs::apps::entry_for_app_id(&entries, app, |_| true).map(|e| e.name.clone())
    });
    named.unwrap_or_else(|| program_name(argv))
}

/// The file name of the program `argv` runs, past an app scope's `systemd-run` prefix.
pub(crate) fn program_name(argv: &[OsString]) -> String {
    let program = reprisefs::scope::program(argv).map(Path::new);
    let name = program.and_then(Path::file_name).unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// [`spawn_in`]'s spawn handed `handoff`, running `then` with the child's pid on the reaper thread
/// before the wait, so the pid cannot be reused under it.
pub(crate) fn spawn_then(
    argv: &[OsString],
    dir: Option<&Path>,
    scope: Option<&AppId>,
    handoff: &Handoff,
    then: impl FnOnce(u32) + Send + 'static,
) -> std::io::Result<()> {
    let Some((program, args)) = argv.split_first() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "empty command line",
        ));
    };
    let mut c = Command::new(program);
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    handoff.apply(&mut c);
    if let Some(dir) = dir {
        c.current_dir(dir);
    }
    if let Some(app) = scope {
        reprisefs::scope::hold(&mut c, app)?;
    }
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
    /// The window still shows as in its last frame, or as the replies since then named. Without
    /// it an answer that asks for nothing leaves the next frame whole, but one to pointer motion
    /// or a tick.
    pub unchanged: bool,
    pub redraw_all: bool,
    pub quit: bool,
    pub copy: Option<String>,
    /// Arrives as `Event::Pasted` on the window this reply is for. Keys and clicks after this
    /// reply wait for it up to [`PASTE_HOLD`](crate::PASTE_HOLD); a slower paste lands after them.
    pub paste: bool,
    /// Every paste the program has out, for any window, including one landed and not yet handed
    /// on, never arrives, and the input waiting on them is dropped but for key and button
    /// releases; this reply's own pastes are asked after. For a box reused for the next request.
    pub drop_pastes: bool,
    /// Offered as the primary selection, the text a middle click pastes.
    pub copy_primary: Option<String>,
    /// Arrives as `Event::PastedPrimary` on the window this reply is for, as `paste` does.
    pub paste_primary: bool,
    /// Run each argument vector as its own process, no shell, reaped in the background, with a
    /// token asked for on the last input so its window takes the focus even from a running copy.
    pub spawn: Vec<Vec<OsString>>,
    /// Tokens to ask for as `spawn` does, each arriving as `Event::Handoff`, for a program that
    /// starts the process itself ([`spawn_handed`]): off the loop, or to report its exec error.
    pub handoffs: usize,
    /// The app `spawn` runs as: each process starts in that app's scope (`reprisefs::scope`).
    pub spawn_app: Option<AppId>,
    /// The folder `spawn` runs in, a desktop entry's `Path=`; the program's own when None. A start
    /// in a folder runs off the loop, and one that fails arrives as `Event::StartFailed`.
    pub spawn_dir: Option<PathBuf>,
    /// Spawns [`Reply::and`] kept apart because they asked for different folders or apps: each
    /// with its own folder and the app it runs as.
    pub spawn_each: Vec<(Vec<OsString>, Option<PathBuf>, Option<AppId>)>,
    pub copy_files: Option<FileClip>,
    /// Pastes of cuts moved these of their files ([`crate::CutMoved`]).
    pub cut_moved: Vec<crate::CutMoved>,
    /// Arrives as `Event::PastedFiles` on the window this reply is for, as `paste` does.
    pub paste_files: bool,
    /// PNG bytes offered on the clipboard as `image/png`.
    pub copy_image: Option<std::sync::Arc<Vec<u8>>>,
    /// Arrives as `Event::PastedImage` on the window this reply is for, as `paste` does.
    pub paste_image: bool,
    /// What another process handed over with a request to show a window, and
    /// that window: its token is presented for it, so the compositor focuses
    /// it (without one, the compositor flags its task button), and a start by
    /// key brings out its cues. Dropped while that window is not shown.
    pub activate: Option<(WinId, Handoff)>,
    /// Start a drag of files from the window this reply is for. It must
    /// answer a pointer press still held (the host uses that press's
    /// serial); the compositor refuses it otherwise.
    pub start_drag: Option<Box<DragOut>>,
    /// Ask again for the running drag's image ([`Extended::drag_image`](crate::Extended::drag_image)) at the
    /// scale it shows at, for art that landed since it was drawn.
    pub redraw_drag: bool,
    /// The answer to a drag over the window: `Some(None)` refuses it,
    /// `Some(Some(a))` takes it as `a`, `None` leaves the last answer.
    pub drag_accept: Option<Option<Accept>>,
    /// The user's choice for an `Ask` drop: `Some(Some(Copy | Move))`
    /// finishes it with that action, `Some(None)` (or `Ask`) cancels it.
    pub answer_drop: Option<Option<DragAction>>,
    /// Send the window this reply is for one `Event::Tick` in `TICK_MS`,
    /// for something that moves while the user holds still (a drag
    /// resting at an edit's edge scrolls it). A window that wants the
    /// next asks again in its answer to the tick; asking while one is on
    /// its way adds none.
    pub tick: bool,
    /// More of this program's windows to send a tick as [`Reply::tick`] does, besides the one
    /// this reply is for.
    pub tick_wins: Vec<WinId>,
    /// Resize the window this reply is for from its lower-right corner,
    /// the way its size grip does. It must answer a left press still held
    /// (the host uses that press's serial); the compositor refuses it
    /// otherwise.
    pub resize: bool,
    /// Fit the window this reply is for to what its program asks now (its limits, its child
    /// size), after they changed in this event; one that keeps its size hears `Event::Resized`.
    pub refit: bool,
    /// Make the main window this client size (logical px), for a window that
    /// grows with what it shows, held inside the compositor's bounds. A size that
    /// changes the window's sends it `Event::Resized`. It stands until the
    /// compositor asks for another size; a configure that only repeats the last
    /// size asked for leaves it.
    pub size: Option<(i32, i32)>,
    /// More of this program's windows to draw again, besides the one this reply is for.
    pub redraw_wins: Vec<WinId>,
    /// Bring this program's window to the front with the keyboard: the host asks xdg-activation
    /// for a token on the last input's serial and presents it for that window.
    pub raise: Option<WinId>,
    /// Ask the compositor to show the main window full screen (`true`) or as before (`false`).
    pub fullscreen: Option<bool>,
    /// Ring the system bell for this program's window (`xdg_system_bell_v1`); nothing when the
    /// compositor has no bell. The caller limits how often.
    pub bell: Option<WinId>,
    /// The pointer's shape over the window, read from a reply to pointer motion: each motion
    /// shows the shape its reply asks for, the arrow when it asks none. A frameless window's
    /// grip keeps its resize arrow.
    pub pointer: Shape,
}

impl Reply {
    pub fn redraw() -> Reply {
        Reply {
            redraw: true,
            ..Default::default()
        }
    }
    pub fn none() -> Reply {
        Reply::default()
    }
    /// Draws `rects` of the window again ([`Reply::changed`]).
    pub fn changed(rects: Vec<Rect>) -> Reply {
        Reply {
            changed: rects,
            ..Default::default()
        }
    }
    /// Whether this says all that the event changed in the window ([`Reply::changed`],
    /// [`Reply::unchanged`]).
    pub(crate) fn names(&self) -> bool {
        !self.redraw && (self.unchanged || !self.changed.is_empty())
    }
    /// Whether the event's window draws again, all of it or parts.
    pub fn draws(&self) -> bool {
        self.redraw || !self.changed.is_empty()
    }
    pub fn redraw_all() -> Reply {
        Reply {
            redraw_all: true,
            ..Default::default()
        }
    }
    pub fn resize() -> Reply {
        Reply {
            resize: true,
            ..Default::default()
        }
    }
    pub fn refit() -> Reply {
        Reply {
            refit: true,
            ..Default::default()
        }
    }
    pub fn start_drag(out: DragOut) -> Reply {
        Reply {
            start_drag: Some(Box::new(out)),
            ..Default::default()
        }
    }
    pub fn drag_accept(accept: Option<Accept>) -> Reply {
        Reply {
            drag_accept: Some(accept),
            ..Default::default()
        }
    }
    pub fn answer_drop(action: Option<DragAction>) -> Reply {
        Reply {
            answer_drop: Some(action),
            ..Default::default()
        }
    }
    /// Ask for the main window at `size`, the client size it grows to with what it shows, when
    /// that isn't `asked`, the size asked for last, and draw it again. True when it asked.
    pub fn ask_size(&mut self, asked: &mut (i32, i32), size: (i32, i32)) -> bool {
        if *asked == size {
            return false;
        }
        *asked = size;
        self.size = Some(size);
        self.redraw = true;
        true
    }

    /// This reply with the clipboard half `clip` read for the same event
    /// ([`keys::form_clipboard`](crate::keys::form_clipboard)) added: `clip`'s copies go first,
    /// and either one asking to paste asks.
    pub fn with_clipboard(self, clip: Reply) -> Reply {
        Reply {
            copy: clip.copy.or(self.copy),
            paste: clip.paste || self.paste,
            copy_primary: clip.copy_primary.or(self.copy_primary),
            paste_primary: clip.paste_primary || self.paste_primary,
            ..self
        }
    }

    /// This reply and `then`, the answer of another job landing in the same wake, so neither
    /// loses its effects: flags join, each spawn keeps its own app scope, and for a one-off
    /// (a copy, a drag) this reply's goes first.
    pub fn and(self, then: Reply) -> Reply {
        let Reply {
            redraw,
            changed: then_changed,
            unchanged,
            redraw_all,
            quit,
            copy,
            paste,
            drop_pastes,
            copy_primary,
            paste_primary,
            spawn,
            spawn_app,
            spawn_dir,
            spawn_each: then_each,
            handoffs,
            copy_files,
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
            refit,
            size,
            mut redraw_wins,
            raise,
            fullscreen,
            bell,
            pointer,
        } = then;
        let mut changed = self.changed;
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
            redraw: self.redraw || redraw,
            changed,
            unchanged: self.unchanged && unchanged,
            redraw_all: self.redraw_all || redraw_all,
            quit: self.quit || quit,
            copy: self.copy.or(copy),
            paste: self.paste || paste,
            drop_pastes: self.drop_pastes || drop_pastes,
            copy_primary: self.copy_primary.or(copy_primary),
            paste_primary: self.paste_primary || paste_primary,
            spawn,
            spawn_app,
            spawn_dir,
            spawn_each,
            handoffs: self.handoffs + handoffs,
            copy_files: self.copy_files.or(copy_files),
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
            refit: self.refit || refit,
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
