//! Screen recordings: `reprise-record` writes an output, or an area of it, to a new MP4 under
//! Videos/Screencasts. The bind and reprise-screenrecorder record the output under the pointer and
//! stop a running recording; the picker's Record mode records an area, clipped to the output
//! holding most of it, or a window alone, wherever it goes until it closes. None starts while
//! locked. It shows as running from its first picture on; a stop before that ends the recorder at
//! once, with no file and no notice. A later stop lets it finish its file; one idle for
//! `STOP_GRACE`, past `finish_cap` or stopped again after `STOP_GRACE` is killed. A file with a
//! picture in it is kept however the recorder ended: it plays up to its last whole fragment. An
//! area recording stops when its output's scale or transform changes. A recording holds off the
//! screen saver and the lock (`idle`).

use std::ffi::OsString;
use std::io::BufRead;
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

pub(crate) use reprisebus::pidfd::signal;
use repriseconf::recording::{CLOSING, REASON, SILENT, STARTED};
use reprisekit::controls::copyprogress::SHOW_AFTER;
use reprisekit::tr;
use smithay::output::Output;
use smithay::reexports::calloop::timer::TimeoutAction;
use smithay::utils::Rectangle;

use crate::captureborder::Captured;
use crate::compositor::State;
use crate::inputproto::RecorderGrant;
use crate::notifyview::{Own, OwnAction};
use crate::raster::Rect;
use crate::window::WindowId;

const PROGRAM: &str = "reprise-record";
/// How much of a recording a drive pulled out meanwhile may lose.
const FLUSH_EVERY: Duration = Duration::from_secs(10);
/// How long a stopped recorder may go without using the CPU, reading or writing its storage
/// before it is killed, and how long another stop does nothing. One that closes its file, works on
/// it or waits on its storage is waited for, up to [`finish_cap`].
const STOP_GRACE: Duration = Duration::from_secs(5);
/// The recorder's exit status for a recording that ended by itself.
const ENDED_EARLY: i32 = 3;
/// The recorder's exit status for a recording saved whole without all of its sound.
const SAVED_WITH_NOTE: i32 = 4;
/// The dynamic loader's exit status when a library does not load.
const LIBRARY_MISSING: i32 = 127;

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// A window's is the one it was picked on.
    pub output: Output,
    pub part: Part,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Screen,
    /// In output-local logical pixels.
    Area(Rect),
    Window(WindowId),
}

pub struct Recording {
    pub target: Target,
    /// The output's scale and transform as the recording started.
    shape: Shape,
    asked: Instant,
    /// When its first picture was in the file, so the recorder said.
    began: Option<Instant>,
    /// The recorder, once its file is made and it runs.
    pub pid: Option<u32>,
    /// The recorder's pidfd, which Stop signals: its `wait` job may reap it before the loop
    /// hears, and a reaped pid can name another process.
    pidfd: Option<OwnedFd>,
    /// When a stop was asked for: the recorder finishes its file, or was not running yet.
    stopped: Option<Instant>,
    /// The recorded screen changed under an area recording, which stopped it.
    screen_changed: bool,
    /// The stopped recorder's [`work`] at the last look.
    work: Option<Work>,
    /// When a stopped recorder is killed however it works, see [`finish_cap`].
    finish_by: Option<Instant>,
    /// Set as the recorder is killed finishing its file, which is then kept unless empty.
    killed: Arc<AtomicBool>,
    /// Set as the recorder says it closes its file ([`CLOSING`]).
    closing: Arc<AtomicBool>,
}

impl Recording {
    /// Whether its first picture is still to come.
    pub fn starting(&self) -> bool {
        self.began.is_none()
    }

    /// Whether the tray shows it. An ordinary start has its first picture before [`SHOW_AFTER`].
    pub fn shown(&self) -> bool {
        !self.starting() || self.asked.elapsed() >= SHOW_AFTER
    }

    /// Whether it goes on, not asked to stop.
    pub fn runs(&self) -> bool {
        self.stopped.is_none()
    }

    /// Whether another stop kills the recorder: [`STOP_GRACE`] passed since the first.
    fn overdue(&self) -> bool {
        self.stopped.is_some_and(|t| t.elapsed() >= STOP_GRACE)
    }
}

#[cfg(test)]
impl Recording {
    /// A recording whose recorder runs, with a pid no process has.
    pub fn running(target: Target) -> Recording {
        Recording {
            shape: shape(&target.output),
            target,
            asked: Instant::now(),
            began: Some(Instant::now()),
            pid: Some(i32::MAX as u32),
            pidfd: None,
            stopped: None,
            screen_changed: false,
            work: None,
            finish_by: None,
            killed: Arc::default(),
            closing: Arc::default(),
        }
    }

    /// A recording whose recorder, with a pid no process has, finishes its file.
    pub fn stopped(target: Target) -> Recording {
        Recording { stopped: Some(Instant::now()), ..Recording::running(target) }
    }
}

type Shape = (f64, smithay::utils::Transform);

fn shape(output: &Output) -> Shape {
    (output.current_scale().fractional_scale(), output.current_transform())
}

/// A recording's file as made: its path, and its device and inode, so a name swapped in the
/// folder since is never taken for it.
#[derive(Debug)]
struct Made {
    path: PathBuf,
    id: (u64, u64),
}

impl Made {
    fn of(file: &std::fs::File, path: PathBuf) -> std::io::Result<Made> {
        let m = file.metadata()?;
        Ok(Made { path, id: (m.dev(), m.ino()) })
    }

    /// The name's metadata when it is still the file made; blocking.
    fn metadata(&self) -> Option<std::fs::Metadata> {
        (std::fs::symlink_metadata(&self.path).ok()).filter(|m| (m.dev(), m.ino()) == self.id)
    }

    /// What the file made holds; [`Held::Pictures`] when the name is another file now or the file
    /// cannot be read. Blocking.
    fn held(&self) -> Held {
        let read = reprisefs::ops::open_regular_nofollow(&self.path).and_then(|f| {
            let m = f.metadata()?;
            let bare = (m.dev(), m.ino()) == self.id && only_header(&f)?;
            Ok(match bare {
                true if m.len() == 0 => Held::Nothing,
                true => Held::Header,
                false => Held::Pictures,
            })
        });
        read.unwrap_or(Held::Pictures)
    }

    /// Unlink the name when it is still the file made; blocking.
    fn remove(&self) {
        if self.metadata().is_some() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// What is in a recording's file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    Nothing,
    /// The header, which the recorder writes at its first picture, and no picture.
    Header,
    Pictures,
}

/// Whether MP4 `file` is whole boxes of a header and nothing after them.
fn only_header(file: &std::fs::File) -> std::io::Result<bool> {
    let len = file.metadata()?.len();
    let mut at = 0;
    while at < len {
        let mut head = [0; 8];
        file.read_exact_at(&mut head, at)?;
        let [a, b, c, d, name @ ..] = head;
        let size = u64::from(u32::from_be_bytes([a, b, c, d]));
        if size < 8 || !matches!(&name, b"ftyp" | b"free" | b"moov") {
            return Ok(false);
        }
        at += size;
    }
    Ok(at == len)
}

/// How a recorder run ended: its file and exit, or why it never started.
enum Ended {
    Exited {
        made: Made,
        ok: bool,
        status: Option<i32>,
        /// The recorder's own words for the person.
        reason: Option<String>,
        /// The recorder said that its file has no sound ([`SILENT`]).
        silent: bool,
        /// Killed while it finished the file.
        killed: bool,
        held: Held,
    },
    NotStarted(String),
}

impl State {
    /// The bind: record the output under the pointer, or stop the recording running.
    pub fn toggle_screen_recording(&mut self) {
        if self.recording.is_some() {
            return self.stop_recording();
        }
        if let Some(target) = self.pointed_target() {
            self.start_recording(target);
        }
    }

    /// The screen under the pointer, else the desktop's first one.
    fn pointed_target(&self) -> Option<Target> {
        let output = self
            .pointer_output()
            .filter(|o| crate::console::on_desk(self, o))
            .or_else(|| crate::console::desk_outputs(self).next().cloned())?;
        Some(Target { output, part: Part::Screen })
    }

    /// The region picker's Record mode picked `area` (layout coordinates): record it.
    pub fn record_area(&mut self, area: Rect) {
        self.record_picked(self.area_target(area), &tr!("recording-off-screen"));
    }

    /// The region picker's Record mode picked window `w`: record it.
    pub fn record_window(&mut self, w: WindowId) {
        self.record_picked(self.window_target(w), &tr!("recording-window-closed"));
    }

    /// `gone` tells why there is no `target`.
    fn record_picked(&mut self, target: Option<Target>, gone: &str) {
        if let Some(r) = &self.recording {
            let why = match r.runs() {
                true => tr!("recording-already-runs"),
                false => tr!("recording-still-saving"),
            };
            let title = tr!("recording-refused");
            return crate::notifyview::notice(self, Own::Refused, &title, &why);
        }
        match target {
            Some(target) => self.start_recording(target),
            None => self.not_recorded(gone),
        }
    }

    /// Tell why the recording picked on the overlay did not start; nothing under the lock.
    fn not_recorded(&mut self, why: &str) {
        log::info!("screen recording not started: {why}");
        if !self.desktop_locked() {
            crate::notifyview::notice(self, Own::Refused, &tr!("recording-failed"), why);
        }
    }

    /// `area` (layout coordinates) clipped to the desktop's screen holding most of it. A whole
    /// output's area is that output.
    pub(crate) fn area_target(&self, area: Rect) -> Option<Target> {
        let outputs: Vec<&Output> = crate::console::desk_outputs(self).collect();
        let boxes: Vec<Rect> = outputs.iter().map(|o| self.layout_box(Some(o))).collect();
        let (i, local) = pick_output(area, &boxes)?;
        let whole = local == Rect::new(0, 0, boxes[i].width, boxes[i].height);
        let part = if whole { Part::Screen } else { Part::Area(local) };
        Some(Target { output: outputs[i].clone(), part })
    }

    /// None once `w` closed. An X11 menu or splash, which is no listed window, is recorded as the
    /// area it covers.
    pub(crate) fn window_target(&self, w: WindowId) -> Option<Target> {
        let win = self.win(w).filter(|w| w.mapped)?;
        if self.toplevels.identifier(w).is_none() {
            return self.area_target(win.frame_rect());
        }
        let output = crate::capture::window_output(self, w)
            .or_else(|| crate::console::desk_outputs(self).next().cloned())?;
        Some(Target { output, part: Part::Window(w) })
    }

    fn start_recording(&mut self, target: Target) {
        if self.recording.is_some() || self.desktop_locked() {
            return;
        }
        self.recording = Some(Recording {
            shape: shape(&target.output),
            target,
            asked: Instant::now(),
            began: None,
            pid: None,
            pidfd: None,
            stopped: None,
            screen_changed: false,
            work: None,
            finish_by: None,
            killed: Arc::default(),
            closing: Arc::default(),
        });
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        self.spawn_fs_job(move || {
            let made = make_file(now);
            Box::new(move |state: &mut State| state.recording_file_made(made))
        });
        crate::timers::once(&self.handle, SHOW_AFTER, State::recording_changed);
        self.recording_changed();
    }

    /// The recorder finishes its file, or is killed: at once before its first picture, as it may
    /// hang, else once it idles for [`STOP_GRACE`] or at another stop after that.
    pub fn stop_recording(&mut self) {
        let Some(r) = self.recording.as_mut() else {
            return;
        };
        if r.stopped.is_some() {
            if let Some(pid) = r.pid.filter(|_| r.overdue()) {
                log::info!("{PROGRAM} (pid {pid}) stopped while finishing; killing it");
                self.kill_recorder();
            }
            return;
        }
        r.stopped = Some(Instant::now());
        let ends = if r.starting() { libc::SIGKILL } else { libc::SIGINT };
        if let Some(fd) = &r.pidfd
            && let Err(e) = signal(fd, ends)
        {
            log::debug!("stopping {PROGRAM}: {e}");
        }
        let Some(pid) = r.pid else {
            return;
        };
        r.work = work(pid);
        let written = r.work.map_or(0, |w| w.written);
        r.finish_by = Some(Instant::now() + finish_cap(written));
        crate::timers::every(&self.handle, STOP_GRACE, move |state| {
            match state.stop_overdue(pid) {
                true => TimeoutAction::ToDuration(STOP_GRACE),
                false => TimeoutAction::Drop,
            }
        });
        self.recording_changed();
    }

    /// The recorder `pid` was asked to stop and [`STOP_GRACE`] passed: true while it is waited
    /// for, else it is killed when it still runs and a new recording may start.
    fn stop_overdue(&mut self, pid: u32) -> bool {
        let Some(r) =
            (self.recording.as_mut()).filter(|r| r.stopped.is_some() && r.pid == Some(pid))
        else {
            return false;
        };
        let now = work(pid);
        let late = r.finish_by.is_some_and(|t| Instant::now() >= t);
        if !late && still_finishing(r.work, now, r.closing.load(Ordering::SeqCst)) {
            log::info!("{PROGRAM} (pid {pid}) is still finishing the recording");
            r.work = now;
            // The tip offers the kill from here on.
            self.recording_changed();
            return true;
        }
        match late {
            true => log::warn!("{PROGRAM} (pid {pid}) took too long to finish; killing it"),
            false => log::warn!("{PROGRAM} (pid {pid}) did not stop; killing it"),
        }
        self.kill_recorder();
        false
    }

    /// Kill the stopped recorder and forget it, so a new recording may start; its file is kept
    /// unless empty.
    fn kill_recorder(&mut self) {
        let Some(r) = self.recording.take() else {
            return;
        };
        r.killed.store(true, Ordering::SeqCst);
        if let Some(fd) = &r.pidfd
            && let Err(e) = signal(fd, libc::SIGKILL)
        {
            log::debug!("killing {PROGRAM}: {e}");
        }
        self.recording_changed();
    }

    fn recording_file_made(&mut self, made: Result<(std::fs::File, Made), String>) {
        let (file, made) = match made {
            Ok(m) => m,
            Err(e) => return self.recording_ended(None, Ended::NotStarted(e)),
        };
        let Some(r) = self.recording.as_ref() else {
            return remove_later(self, made);
        };
        if r.stopped.is_some() {
            self.recording = None;
            self.recording_changed();
            return remove_later(self, made);
        }
        let (source, window) = match r.target.part {
            Part::Screen => (Source::Screen(None), None),
            Part::Area(a) => (Source::Screen(Some(a)), None),
            Part::Window(w) => {
                let size = crate::capture::window_size(self, w, true);
                let Some((id, size)) = self.toplevels.identifier(w).zip(size) else {
                    remove_later(self, made);
                    let why = tr!("recording-window-closed");
                    return self.recording_ended(None, Ended::NotStarted(why));
                };
                (Source::Window((size.w, size.h)), Some(id))
            }
        };
        let argv = recorder_argv(
            file.as_raw_fd(),
            &r.target.output.name(),
            reprisescene::mode(&r.target.output).refresh,
            source,
            Heard::of(&self.config.screenshot),
        );
        let spawned = crate::spawn::spawn_waited(&argv, &self.env, file.as_fd());
        drop(file);
        let child = match spawned {
            Ok(Some(c)) => c,
            Ok(None) => {
                remove_later(self, made);
                return self.recording_ended(None, Ended::NotStarted(String::new()));
            }
            Err(e) => {
                remove_later(self, made);
                let why = reprisekit::ioerr::start_why(&e);
                let why = tr!("recording-not-started", program = PROGRAM, error = why);
                return self.recording_ended(None, Ended::NotStarted(why));
            }
        };
        log::info!("screen recording into {} (pid {})", made.path.display(), child.id());
        self.grant_recorder(RecorderGrant { pid: child.id(), window });
        let pidfd = reprisebus::pidfd::open(child.id())
            .inspect_err(|e| log::warn!("no pidfd for {PROGRAM}: {e}"))
            .ok();
        let (killed, closing) = (Arc::<AtomicBool>::default(), Arc::<AtomicBool>::default());
        if let Some(r) = self.recording.as_mut() {
            r.pid = Some(child.id());
            r.pidfd = pidfd;
            r.killed = killed.clone();
            r.closing = closing.clone();
        }
        self.recording_changed();
        let pid = child.id();
        let to_loop = self.fsjobs.sender();
        self.spawn_job(move || {
            let began = || {
                if let Some(tx) = &to_loop {
                    let _ = tx.send(Box::new(move |state: &mut State| state.recording_began(pid)));
                }
            };
            let ended = wait(child, made, began, &killed, &closing);
            Box::new(move |state: &mut State| state.recording_ended(Some(pid), ended))
        });
    }

    fn recording_began(&mut self, pid: u32) {
        if let Some(r) = self.recording.as_mut().filter(|r| r.pid == Some(pid) && r.runs()) {
            r.began = Some(Instant::now());
            self.recording_changed();
        }
    }

    /// The recorder `pid` (None: none ran) ended; a recording started since `stop_overdue`
    /// forgot it runs on.
    fn recording_ended(&mut self, pid: Option<u32>, ended: Ended) {
        let (mut screen_changed, mut window_stays, mut cancelled) = (false, false, false);
        if let Some(r) = self.recording.take_if(|r| r.pid == pid) {
            screen_changed = r.screen_changed;
            cancelled = r.starting() && !r.runs();
            window_stays = r.runs()
                && matches!(r.target.part, Part::Window(w) if self.win(w).is_some_and(|w| w.mapped));
            self.recording_changed();
        }
        match ended {
            Ended::Exited { made, ok: true, .. } if screen_changed => {
                stopped_early_notice(self, &made.path, &tr!("recording-screen-changed"))
            }
            Ended::Exited { made, status: Some(0 | SAVED_WITH_NOTE), .. } if window_stays => {
                stopped_early_notice(self, &made.path, &tr!("recording-window-lost"))
            }
            Ended::Exited { made, ok: true, silent, .. } => {
                saved_notice(self, &saved_title(silent), &made.path, None)
            }
            Ended::Exited { made, held: Held::Nothing | Held::Header, .. } if cancelled => {
                log::info!("screen recording stopped before a picture was written");
                remove_later(self, made);
            }
            Ended::Exited { made, status: None, killed: true, held: Held::Pictures, .. } => {
                log::warn!("screen recording killed while finishing; its file is kept");
                saved_notice(
                    self,
                    &tr!("recording-not-finished"),
                    &made.path,
                    Some(&tr!("recording-cut-short")),
                );
            }
            Ended::Exited {
                made,
                status: Some(SAVED_WITH_NOTE),
                reason: Some(note),
                silent,
                ..
            } => {
                log::warn!("screen recording saved without all of its sound: {note}");
                saved_notice(self, &saved_title(silent), &made.path, Some(&note));
            }
            Ended::Exited { made, status, reason, held: Held::Pictures, .. } => {
                let why = failed_why(status, reason);
                log::warn!("screen recording ended early: {why}");
                stopped_early_notice(self, &made.path, &why);
            }
            Ended::Exited { made, status, reason, held: Held::Nothing | Held::Header, .. } => {
                remove_later(self, made);
                let why = failed_why(status, reason);
                log::warn!("screen recording failed: {why}");
                crate::notifyview::notice(self, Own::Recording, &tr!("recording-failed"), &why);
            }
            Ended::NotStarted(why) if why.is_empty() => {}
            Ended::NotStarted(why) => {
                log::warn!("screen recording not started: {why}");
                crate::notifyview::notice(self, Own::Refused, &tr!("recording-failed"), &why);
            }
        }
    }

    /// The tray cell, the border, the access trees and the idle timer follow a start, a stop or
    /// an end.
    fn recording_changed(&mut self) {
        self.redraw_taskbars();
        crate::captureborder::refresh(self);
        crate::access::touch(self);
        crate::idle::inhibition_changed(self);
    }
}

/// An area recording stops once its output's scale or transform changes: the recorder cuts the
/// area out of each frame at the pixels it took at the start.
pub fn outputs_changed(state: &mut State) {
    let moved = (state.recording.as_ref()).is_some_and(|r| {
        r.runs() && matches!(r.target.part, Part::Area(_)) && shape(&r.target.output) != r.shape
    });
    if moved {
        log::info!("the recorded area's screen changed scale or turned; stopping the recording");
        if let Some(r) = state.recording.as_mut() {
            r.screen_changed = true;
        }
        state.stop_recording();
    }
}

/// What the capture border outlines, while the recording runs.
pub fn border_target(state: &State) -> Option<Captured<Output, WindowId>> {
    let r = (state.recording.as_ref()).filter(|r| !r.starting() && r.runs())?;
    let output = r.target.output.clone();
    Some(match r.target.part {
        Part::Screen => Captured::Output(output),
        Part::Area(a) => {
            let area = Rectangle::new((a.x, a.y).into(), (a.width, a.height).into());
            Captured::Region(output, area)
        }
        Part::Window(w) => Captured::Window(w),
    })
}

/// Whether a stopped recorder is finishing its file.
pub fn finishing(state: &State) -> bool {
    (state.recording.as_ref()).is_some_and(|r| r.stopped.is_some() && r.pid.is_some())
}

/// The tray cell's tooltip, also its name for a screen reader.
pub fn tip(r: &Recording) -> String {
    match (r.runs(), r.began, r.overdue()) {
        (true, Some(t), _) => running_tip(t.elapsed()),
        (true, None, _) => tr!("recording-tip-starting"),
        (false, _, false) => tr!("recording-tip-finishing"),
        (false, _, true) => tr!("recording-tip-overdue"),
    }
}

fn running_tip(elapsed: Duration) -> String {
    let s = elapsed.as_secs();
    let time = match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    };
    tr!("recording-tip-running", time = time)
}

/// The output whose layout box (one of `outputs`) holds most of `area`, and `area` clipped to it
/// in that output's coordinates. None when `area` misses every output.
pub fn pick_output(area: Rect, outputs: &[Rect]) -> Option<(usize, Rect)> {
    let (i, clip) = (outputs.iter().enumerate())
        .map(|(i, b)| (i, area.intersect(b)))
        .filter(|(_, c)| !c.is_empty())
        .max_by_key(|(_, c)| i64::from(c.width) * i64::from(c.height))?;
    let b = outputs[i];
    Some((i, Rect::new(clip.x - b.x, clip.y - b.y, clip.width, clip.height)))
}

/// What the recorder is told to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The output, or an area of it.
    Screen(Option<Rect>),
    /// The one window its session shows, of this size in pixels as it starts.
    Window((i32, i32)),
}

/// What a recording hears besides the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    Nothing,
    Played,
    /// What plays with the default source mixed in.
    PlayedAndMicrophone,
}

impl Heard {
    /// `record_microphone` mixes into the sound `record_sound` records, so alone it records none.
    pub fn of(shot: &repriseconf::config::ScreenshotConfig) -> Heard {
        match (shot.record_sound, shot.record_microphone) {
            (false, _) => Heard::Nothing,
            (true, false) => Heard::Played,
            (true, true) => Heard::PlayedAndMicrophone,
        }
    }
}

/// The recorder's command line; it writes only into descriptor `fd`, which it inherits. Only
/// [`Heard::PlayedAndMicrophone`] lets it open the microphone. `refresh` is in mHz.
pub fn recorder_argv(
    fd: RawFd,
    output: &str,
    refresh: i32,
    source: Source,
    heard: Heard,
) -> Vec<OsString> {
    let mut argv: Vec<OsString> = vec![
        PROGRAM.into(),
        "--fd".into(),
        fd.to_string().into(),
        "--output".into(),
        output.into(),
    ];
    let hz = (refresh + 500) / 1000;
    if hz > 0 {
        argv.extend(["--refresh".into(), hz.to_string().into()]);
    }
    match source {
        Source::Screen(None) => {}
        Source::Screen(Some(a)) => {
            argv.push("--area".into());
            argv.push(format!("{},{},{},{}", a.x, a.y, a.width, a.height).into());
        }
        Source::Window((w, h)) => argv.extend(["--window".into(), format!("{w},{h}").into()]),
    }
    match heard {
        Heard::Nothing => {}
        Heard::Played => argv.push("--sound".into()),
        Heard::PlayedAndMicrophone => argv.extend(["--sound".into(), "--microphone".into()]),
    }
    argv
}

/// What `/proc` shows of a recorder at a look.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Work {
    /// CPU time in ticks.
    cpu: u64,
    /// Bytes read from storage.
    read: u64,
    /// Bytes written towards storage.
    written: u64,
    /// In uninterruptible sleep (state D), as on a network folder whose server is gone.
    blocked: bool,
}

/// Process `pid`'s [`Work`]; None once it is gone. Without `/proc/PID/io` (another user's
/// process) the bytes read 0.
fn work(pid: u32) -> Option<Work> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // State, utime and stime, fields 3, 14 and 15, after the name in parentheses, which may hold
    // spaces.
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    let tick = |i: usize| fields.get(i)?.parse::<u64>().ok();
    let io = std::fs::read_to_string(format!("/proc/{pid}/io")).unwrap_or_default();
    let bytes = |key: &str| {
        (io.lines()).find_map(|l| l.strip_prefix(key)?.trim().parse::<u64>().ok()).unwrap_or(0)
    };
    Some(Work {
        cpu: tick(11)? + tick(12)?,
        read: bytes("read_bytes:"),
        written: bytes("write_bytes:"),
        blocked: fields.first() == Some(&"D"),
    })
}

/// Whether a stopped recorder seen as `now` (None: gone), and as `before` a look earlier, is
/// finishing its file: it said it closes it (`closing`), used the CPU or its storage since, or waits
/// on its storage.
fn still_finishing(before: Option<Work>, now: Option<Work>, closing: bool) -> bool {
    let Some(now) = now else {
        return false;
    };
    let moved = |b: Work| (b.cpu, b.read, b.written) != (now.cpu, now.read, now.written);
    closing || now.blocked || before.is_none_or(moved)
}

/// The longest a recorder that has written `written` bytes is waited for after a stop: 2 min,
/// and 1 min more for each GiB.
fn finish_cap(written: u64) -> Duration {
    Duration::from_secs(120 + 60 * (written >> 30))
}

/// Forward the recorder's stderr to the log until it exits, keeping its [`REASON`] and whether it
/// said [`SILENT`], calling `began` at [`STARTED`] and setting `closing` at [`CLOSING`]. Blocking.
fn wait(
    mut child: std::process::Child,
    made: Made,
    began: impl Fn(),
    killed: &AtomicBool,
    closing: &AtomicBool,
) -> Ended {
    let (recording, ended) = mpsc::channel();
    let path = made.path.clone();
    let (tell, flushed) = mpsc::channel();
    reprisebus::thread::start("recording-flush", move || tell.send(flush_until(&ended, &path)));
    let (mut reason, mut silent) = (None, false);
    if let Some(err) = child.stderr.take() {
        for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
            let line = line.trim();
            if line == STARTED {
                began();
            } else if line == CLOSING {
                closing.store(true, Ordering::SeqCst);
            } else if line == SILENT {
                silent = true;
            } else if !line.is_empty() {
                log::info!("{PROGRAM}: {line}");
                reason = line.strip_prefix(REASON).map(str::to_string).or(reason);
            }
        }
    }
    let exited = child.wait();
    drop(recording);
    let flushed = flushed.recv().unwrap_or((true, Ok(())));
    match exited {
        Ok(s) => {
            let away = || reprisefs::places::drive_away(made.path.parent()?);
            let (status, reason, held) = settled((s.code(), reason), flushed, away, made.held());
            Ended::Exited {
                held,
                made,
                ok: status == Some(0),
                status,
                reason,
                silent,
                killed: killed.load(Ordering::SeqCst),
            }
        }
        Err(e) => Ended::NotStarted(tr!(
            "recording-wait-failed",
            program = PROGRAM,
            error = reprisekit::ioerr::why(&e)
        )),
    }
}

/// The status, the reason and what the file holds, from how the recorder and [`flush_until`] ended.
/// A drive that is `away` holds only what was flushed while it was there.
fn settled(
    (status, reason): (Option<i32>, Option<String>),
    (kept, flushed): (bool, std::io::Result<()>),
    away: impl FnOnce() -> Option<std::io::Error>,
    held: Held,
) -> (Option<i32>, Option<String>, Held) {
    let saved = status == Some(0);
    if saved && flushed.is_ok() {
        return (status, reason, held);
    }
    let away = away();
    let held = if away.is_some() && !kept { Held::Nothing } else { held };
    match away.or(flushed.err().filter(|_| saved)) {
        Some(e) => {
            let error = reprisekit::ioerr::why_ended(&e);
            (Some(ENDED_EARLY), Some(tr!("recording-not-written", error = error)), held)
        }
        None => (status, reason, held),
    }
}

/// Flushes the recording where there is no journal, now and then until the recorder `ended`, then
/// once more: whether one before the last worked, and the last. A later fsync sees no error.
fn flush_until(ended: &mpsc::Receiver<()>, path: &Path) -> (bool, std::io::Result<()>) {
    let mut kept = false;
    loop {
        let runs = ended.recv_timeout(FLUSH_EVERY) == Err(mpsc::RecvTimeoutError::Timeout);
        let flushed = reprisefs::ops::sync_renamed(path, path);
        if !runs || flushed.is_err() {
            return (kept, flushed);
        }
        kept = true;
    }
}

/// `reason`, or what `status` (None: killed) tells of a recorder that gave none.
fn failed_why(status: Option<i32>, reason: Option<String>) -> String {
    reason.unwrap_or_else(|| match status {
        Some(LIBRARY_MISSING) => tr!("recording-library-missing"),
        Some(code) => tr!("recording-status", code = code.to_string()),
        None => tr!("recording-killed"),
    })
}

/// Remove a recording's file with no picture in it on a file job.
fn remove_later(state: &mut State, made: Made) {
    state.spawn_fs_job(move || {
        made.remove();
        Box::new(|_: &mut State| {})
    });
}

fn saved_title(silent: bool) -> String {
    match silent {
        true => tr!("recording-saved-silent"),
        false => tr!("recording-saved"),
    }
}

/// [`file_notice`] under `summary`, with a `note` below the file's name.
fn saved_notice(state: &mut State, summary: &str, path: &Path, note: Option<&str>) {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let body = match note {
        Some(note) => format!("{name}\n{note}"),
        None => name.into_owned(),
    };
    file_notice(state, summary, &body, path);
}

/// [`file_notice`] for a recording nobody stopped, which ended for `reason`.
fn stopped_early_notice(state: &mut State, path: &Path, reason: &str) {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let body = tr!("recording-stopped-early-body", reason = reason, name = name);
    file_notice(state, &tr!("recording-stopped-early"), &body, path);
}

/// The notice for a recording kept at `path`, which goes in the recent files.
fn file_notice(state: &mut State, summary: &str, body: &str, path: &Path) {
    log::info!("screen recording saved to {}", path.display());
    let open = OwnAction::Open(path.to_path_buf());
    let folder = OwnAction::Run(reprisefs::apps::open_location_argv(path));
    let actions = vec![
        (crate::tray::notify::DEFAULT_ACTION.to_string(), String::new(), open.clone()),
        ("open".to_string(), tr!("recording-action-open"), open),
        ("folder".to_string(), tr!("screenshot-action-folder"), folder),
    ];
    crate::notifyview::notice_with_actions(state, Own::Recording, summary, body, actions);
    state.record_recent(vec![path.to_path_buf()], None);
}

/// Make a new empty file named for `secs` in the Screencasts folder, made if missing, for the
/// recorder to write through the open file. Blocking.
fn make_file(secs: i64) -> Result<(std::fs::File, Made), String> {
    let videos = reprisefs::places::user_dir("VIDEOS", "Videos").filter(|p| p.is_dir());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let dir = folder(videos, home).ok_or_else(|| tr!("screenshot-no-home"))?;
    std::fs::create_dir_all(&dir).map_err(|e| {
        tr!(
            "screenshot-cannot-make",
            path = dir.display().to_string(),
            error = reprisekit::ioerr::why(&e)
        )
    })?;
    let name = file_name(&reprisefs::locale::localtime(secs));
    let cannot = |e: std::io::Error| {
        tr!(
            "capture-cannot-write",
            path = dir.display().to_string(),
            error = reprisekit::ioerr::why(&e)
        )
    };
    let (file, path) = reprisefs::ops::create_new_numbered(&dir, &name).map_err(cannot)?;
    let made = Made::of(&file, path).map_err(cannot)?;
    Ok((file, made))
}

/// `Screencasts` in the Videos folder when there is one, else in home.
fn folder(videos: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    videos.or(home).map(|d| d.join("Screencasts"))
}

fn file_name(tm: &libc::tm) -> String {
    format!("Screencast {}.mp4", reprisefs::locale::strftime(tm, c"%Y-%m-%d %H-%M-%S"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn the_record_key_takes_the_screen_under_the_pointer_and_in_lock_mode_a_remote_one() {
        let named = |h: &crate::harness::Harness| {
            let t = h.state.pointed_target().expect("a screen");
            assert_eq!(t.part, Part::Screen);
            t.output.name()
        };
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        h.pointer_to(1500.0, 300.0);
        assert_eq!(named(&h), "TEST-2");

        let (h, _portal, _lock) = crate::console::tests::in_lock_mode();
        let remote = crate::virtualout::remote_outputs(&h.state)[0].name();
        for at in [(2000.0, 300.0), (500.0, 500.0), (-10.0, -10.0)] {
            let pointer = h.state.pointer();
            pointer.set_location(at.into());
            assert_eq!(named(&h), remote, "{at:?}");
        }
    }

    #[test]
    fn a_recorder_started_with_no_portal_is_granted_to_the_next_one_once_while_it_records() {
        let pid = i32::MAX as u32;
        let window = Some("w1".to_string());
        for (records, window, granted) in [
            (true, None, vec![(pid, None)]),
            (true, window.clone(), vec![(pid, window)]),
            (false, None, vec![]),
        ] {
            let mut h = crate::harness::Harness::new();
            let output = h.output("TEST-1", 1024, 768);
            h.state.recording =
                records.then(|| Recording::running(Target { output, part: Part::Screen }));
            h.state.grant_recorder(RecorderGrant { pid, window });
            let mut portal = h.connect_portal_capture((1024, 768));
            portal.bind_link(&mut h);
            assert_eq!(portal.recorder_grants(), granted);
            let mut next = h.connect_portal_capture((1024, 768));
            next.bind_link(&mut h);
            assert!(next.recorder_grants().is_empty());
        }
    }

    #[test]
    fn an_area_off_every_screen_starts_no_recording_and_says_so_unless_locked() {
        let mut h = crate::harness::Harness::new();
        let output = h.output("TEST-1", 1024, 768);
        let off = Rect::new(2000, 0, 300, 200);
        crate::lockview::lock(&mut h.state);
        let before = crate::notifyview::last_own(&h.state);
        h.state.record_area(off);
        assert_eq!(crate::notifyview::last_own(&h.state), before, "locked");
        crate::lockview::unlock(&mut h.state);
        h.state.record_area(off);
        assert!(h.state.recording.is_none());
        assert_eq!(
            crate::notifyview::last_own_text(&h.state),
            Some((
                "Screen recording failed".into(),
                "What you picked is not on any screen.".into()
            ))
        );
        let target = Target { output, part: Part::Screen };
        crate::captureborder::set_shared(&mut h.state, true);
        for (other, why) in [
            (Recording::running(target.clone()), "already running. Stop it first."),
            (Recording::stopped(target), "still being saved. Try again when that is done."),
        ] {
            let runs = other.runs();
            h.state.recording = Some(other);
            h.state.record_area(Rect::new(0, 0, 300, 200));
            assert_eq!(h.state.recording.as_ref().map(Recording::runs), Some(runs));
            let (title, text) = crate::notifyview::last_own_text(&h.state).expect("a notice");
            assert_eq!(title, "Recording not started");
            assert!(text.ends_with(why), "{text}");
            assert_eq!(crate::notifyview::balloon_origins(&h.state).len(), 1, "{why}");
        }
    }

    #[test]
    fn a_window_recording_that_nobody_stopped_ended_early_unless_its_window_closed() {
        let (mut h, mut c, t) =
            crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
        let path =
            crate::harness::scratch_dir("record-window-closed").file("Screencast.mp4", "pictures");
        let ends = |h: &mut crate::harness::Harness, stopped: bool, status| {
            let target = h.state.window_target(t.id);
            let part = target.map(|t| t.part);
            assert!(part.is_none_or(|p| p == Part::Window(t.id)), "{part:?}");
            let output = h.state.scene.outputs()[0].clone();
            let target = Target { output, part: Part::Window(t.id) };
            h.state.recording = Some(match stopped {
                true => Recording::stopped(target),
                false => Recording::running(target),
            });
            let file = std::fs::File::open(&path).unwrap();
            let ended = Ended::Exited {
                made: Made::of(&file, path.clone()).unwrap(),
                ok: status == 0,
                status: Some(status),
                reason: (status == SAVED_WITH_NOTE).then(|| "No microphone was found.".into()),
                silent: false,
                killed: false,
                held: Held::Pictures,
            };
            h.state.recording_ended(Some(i32::MAX as u32), ended);
            crate::notifyview::last_own_text(&h.state).expect("a notice").0
        };
        let (early, saved) = ("Screen recording stopped early", "Screen recording saved");
        assert_eq!(ends(&mut h, false, 0), early);
        assert_eq!(ends(&mut h, false, SAVED_WITH_NOTE), early);
        assert_eq!(ends(&mut h, true, 0), saved);
        c.destroy(t);
        h.roundtrip(&mut c);
        assert_eq!(ends(&mut h, false, 0), saved);
    }

    #[test]
    fn a_saved_recording_goes_in_the_recent_files_unless_they_are_off() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let dir = crate::harness::scratch_dir("recording-recent");
        let xbel = dir.join("recently-used.xbel");
        h.state.recent = crate::recentdocs::RecentDocs::reading(xbel.clone());
        let listed = |name: &str| std::fs::read_to_string(&xbel).is_ok_and(|t| t.contains(name));

        for name in ["Off.mp4", "Screencast On.mp4"] {
            std::fs::write(dir.join(name), "").unwrap();
        }

        h.state.config.recent_files = false;
        saved_notice(&mut h.state, &tr!("recording-saved"), &dir.join("Off.mp4"), None);
        h.state.config.recent_files = true;
        saved_notice(&mut h.state, &tr!("recording-saved"), &dir.join("Screencast On.mp4"), None);
        h.until("the recording is in the recent files", |_| listed("Screencast%20On.mp4"));
        assert!(!listed("Off.mp4"), "nothing recorded while recent files are off");
    }

    /// Waits until process `pid` ignores SIGINT.
    fn ignoring_int(pid: u32) {
        let ignores = || {
            let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
            let mask = status.lines().find_map(|l| l.strip_prefix("SigIgn:")).unwrap();
            u64::from_str_radix(mask.trim(), 16).unwrap() & (1 << (libc::SIGINT - 1)) != 0
        };
        reprisebus::testbus::until("the child ignores SIGINT", ignores);
    }

    /// Waits until shell `pid` sleeps past starting its `sleep`, so it uses no CPU from then on.
    fn waiting_on_sleep(pid: u32) {
        let read = |name: &str| std::fs::read_to_string(format!("/proc/{pid}/{name}"));
        let waiting = || {
            let stat = read("stat").unwrap_or_default();
            let asleep = crate::harness::proc_state(&stat) == Some('S');
            let children = read(&format!("task/{pid}/children")).unwrap_or_default();
            let exec = read("comm").unwrap_or_default().trim() == "sleep";
            asleep && (!children.trim().is_empty() || exec)
        };
        reprisebus::testbus::until("the shell waits on its sleep", waiting);
    }

    #[test]
    fn a_recorder_deaf_to_stop_is_killed_and_forgotten_after_the_grace() {
        let mut h = crate::harness::Harness::new();
        let output = h.output("TEST-1", 1024, 768);
        let mut deaf =
            std::process::Command::new("sh").args(["-c", "trap '' INT; sleep 30"]).spawn().unwrap();
        let pid = deaf.id();
        let mut r = Recording::running(Target { output, part: Part::Screen });
        r.pid = Some(pid);
        r.pidfd = Some(reprisebus::pidfd::open(pid).unwrap());
        let killed = r.killed.clone();
        h.state.recording = Some(r);
        ignoring_int(pid);
        waiting_on_sleep(pid);
        h.state.stop_recording();
        assert!(h.state.recording.is_some(), "it has time to finish");
        h.state.stop_overdue(pid);
        assert!(h.state.recording.is_none());
        assert!(killed.load(Ordering::SeqCst), "its file is kept");
        assert_eq!(deaf.wait().unwrap().signal(), Some(libc::SIGKILL));
    }

    /// A recorder spinning on the CPU and deaf to SIGINT, as recording `h`'s first output.
    fn busy_recorder(h: &mut crate::harness::Harness) -> std::process::Child {
        let output = h.output("TEST-1", 1024, 768);
        let busy = std::process::Command::new("sh")
            .args(["-c", "trap '' INT; while :; do :; done"])
            .spawn()
            .unwrap();
        let pid = busy.id();
        ignoring_int(pid);
        let mut r = Recording::running(Target { output, part: Part::Screen });
        r.pid = Some(pid);
        r.pidfd = Some(reprisebus::pidfd::open(pid).unwrap());
        h.state.recording = Some(r);
        busy
    }

    #[test]
    fn a_stopped_recorder_still_working_is_waited_for_until_its_cap() {
        let mut h = crate::harness::Harness::new();
        let mut busy = busy_recorder(&mut h);
        let pid = busy.id();
        h.state.stop_recording();
        let r = h.state.recording.as_ref().unwrap();
        let cap = r.finish_by.unwrap() - Instant::now();
        assert!(cap > Duration::from_secs(119), "{cap:?}");
        let before = work(pid);
        reprisebus::testbus::until("the recorder uses the CPU", || work(pid) != before);
        assert!(h.state.stop_overdue(pid), "it used the CPU since the stop");
        assert!(h.state.recording.is_some());
        h.state.recording.as_mut().unwrap().finish_by = Some(Instant::now());
        assert!(!h.state.stop_overdue(pid), "past its cap");
        assert!(h.state.recording.is_none());
        assert_eq!(busy.wait().unwrap().signal(), Some(libc::SIGKILL));
    }

    #[test]
    fn a_double_click_on_the_recording_cell_stops_it_once_and_leaves_the_recorder_alive() {
        let mut h = crate::harness::Harness::new();
        let mut busy = busy_recorder(&mut h);
        h.state.redraw_taskbars();
        let killed = h.state.recording.as_ref().unwrap().killed.clone();
        let output = h.state.recording.as_ref().unwrap().target.output.clone();
        let cell = crate::tray::recording_cell(&h.state, &output).expect("the Recording cell");
        h.pointer_to(f64::from(cell.x + cell.width / 2), f64::from(cell.y + cell.height / 2));
        for _ in 0..2 {
            h.button(crate::input::BTN_LEFT, true);
            h.button(crate::input::BTN_LEFT, false);
        }
        assert!(finishing(&h.state), "stopped once");
        h.state.toggle_screen_recording();
        assert!(finishing(&h.state), "the key pressed again");
        assert!(!killed.load(Ordering::SeqCst));
        assert!(busy.try_wait().unwrap().is_none(), "alive");
        busy.kill().unwrap();
        busy.wait().unwrap();
    }

    #[test]
    fn a_second_stop_after_the_grace_kills_a_finishing_recorder_and_keeps_its_file() {
        let mut h = crate::harness::Harness::new();
        let mut busy = busy_recorder(&mut h);
        let killed = h.state.recording.as_ref().unwrap().killed.clone();
        h.state.stop_recording();
        assert!(finishing(&h.state));
        h.state.recording.as_mut().unwrap().stopped = Instant::now().checked_sub(STOP_GRACE);
        h.state.stop_recording();
        assert!(h.state.recording.is_none());
        assert!(killed.load(Ordering::SeqCst));
        assert_eq!(busy.wait().unwrap().signal(), Some(libc::SIGKILL));
    }

    #[test]
    fn a_recorder_blocked_on_its_storage_is_waited_for_and_an_idle_one_is_not() {
        let idle = Work { cpu: 7, read: 0, written: 1 << 20, blocked: false };
        let blocked = Work { blocked: true, ..idle };
        let writing = Work { written: 2 << 20, ..idle };
        let waits = |now, closing| still_finishing(Some(idle), now, closing);
        assert!(!waits(Some(idle), false));
        assert!(waits(Some(idle), true), "it closes its file");
        assert!(waits(Some(blocked), false), "state D");
        assert!(waits(Some(writing), false));
        assert!(!waits(None, true), "gone");
        assert_eq!(finish_cap(0), Duration::from_secs(120));
        assert_eq!(finish_cap(3 << 30), Duration::from_secs(300), "1 min a GiB");
    }

    #[test]
    fn a_recorder_that_says_it_closes_its_file_has_what_it_marked_and_no_line_of_its_log() {
        let dir = crate::harness::scratch_dir("record-says");
        let file = std::fs::File::create(dir.join("a.mp4")).unwrap();
        let log = "[2026-12-26T15:28:07Z INFO  reprisevideo::encode::probe] H.264: 3 encoders";
        for (said, why, without_sound, pictures) in [
            (format!("{log}\n{REASON}why\n{CLOSING}\n{log}"), Some("why"), false, false),
            (format!("{STARTED}\n{CLOSING}\n{SILENT}\n{log}"), None, true, true),
        ] {
            let child = std::process::Command::new("sh")
                .args(["-c", "printf '%s\\n' \"$0\" >&2", &said])
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let (killed, closing) = (AtomicBool::new(false), AtomicBool::new(false));
            let made = Made::of(&file, dir.join("a.mp4")).unwrap();
            let began = std::cell::Cell::new(false);
            let ended = wait(child, made, || began.set(true), &killed, &closing);
            let Ended::Exited { reason, silent, .. } = ended else {
                panic!("it ran");
            };
            assert_eq!((reason.as_deref(), silent, began.get()), (why, without_sound, pictures));
            assert!(closing.load(Ordering::SeqCst));
        }
    }

    #[test]
    fn a_recording_whose_drive_went_names_it_and_counts_as_saved_only_when_some_of_it_was_flushed()
    {
        let error = std::io::Error::from_raw_os_error;
        let own = Some("Cannot finish the recording: Input/output error");
        let gone = Some("Cannot finish the recording: the drive STICK is not connected.");
        let bad = Some("Cannot finish the recording: The drive cannot be read or written.");
        for (status, reason, kept, flushed, away, told) in [
            (Some(3), own, false, Ok(()), true, (Some(3), gone, Held::Nothing)),
            (Some(3), own, true, Err(error(libc::EIO)), true, (Some(3), gone, Held::Pictures)),
            (Some(0), None, false, Err(error(libc::ENOENT)), true, (Some(3), gone, Held::Nothing)),
            (Some(0), None, false, Err(error(libc::EIO)), false, (Some(3), bad, Held::Pictures)),
            (Some(3), own, false, Err(error(libc::EIO)), false, (Some(3), own, Held::Pictures)),
            (Some(0), None, false, Ok(()), true, (Some(0), None, Held::Pictures)),
        ] {
            let away = || away.then(|| std::io::Error::other("the drive STICK is not connected"));
            let reason = reason.map(str::to_string);
            let got = settled((status, reason), (kept, flushed), away, Held::Pictures);
            assert_eq!((got.0, got.1.as_deref(), got.2), told);
        }
    }

    #[test]
    fn a_recorder_killed_while_finishing_keeps_its_file_and_says_so() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let dir = crate::harness::scratch_dir("record-cut");
        let path = dir.join("Screencast.mp4");
        std::fs::write(&path, "ftyp").unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let ended = Ended::Exited {
            made: Made::of(&file, path.clone()).unwrap(),
            ok: false,
            status: None,
            reason: None,
            silent: false,
            killed: true,
            held: Held::Pictures,
        };
        h.state.recording_ended(None, ended);
        assert!(path.exists(), "kept");
        let n = &h.state.notify.log.get(crate::notifyview::last_own(&h.state)).unwrap().n;
        assert_eq!(n.summary, "Screen recording not finished");
        assert_eq!(
            n.body,
            "Screencast.mp4\nIt was stopped while it closed the file and may be incomplete."
        );
    }

    #[test]
    fn a_recording_shows_from_its_first_picture_and_a_stop_before_it_leaves_no_file_and_no_notice()
    {
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        let output = h.output("TEST-1", 1024, 768);
        let dir = crate::harness::scratch_dir("record-start");
        let (path, go) = (dir.join("Screencast.mp4"), dir.join("go"));
        let body = format!(
            "trap '' INT\nuntil [ -e '{}' ]; do sleep 0.01; done\necho '{STARTED}' >&2\nexec sleep 30",
            go.display()
        );
        reprisebus::testbus::script(&dir, PROGRAM, &body);
        let path_var = std::env::var("PATH").unwrap_or_default();
        (h.state.env.login).push(("PATH", format!("{}:{path_var}", dir.display())));
        for comes in [false, true] {
            let target = Target { output: output.clone(), part: Part::Screen };
            h.state.recording =
                Some(Recording { pid: None, began: None, ..Recording::running(target) });
            let file = std::fs::File::create(&path).unwrap();
            let made = Made::of(&file, path.clone()).unwrap();
            h.state.recording_file_made(Ok((file, made)));
            ignoring_int(h.state.recording.as_ref().and_then(|r| r.pid).expect("a recorder"));
            let cell = |h: &crate::harness::Harness| {
                crate::tray::recording_cell(&h.state, &output).is_some()
            };
            assert!(!cell(&h), "nothing flickers");
            let r = h.state.recording.as_mut().unwrap();
            r.asked = r.asked.checked_sub(SHOW_AFTER).unwrap();
            h.state.recording_changed();
            assert!(cell(&h), "a slow start shows");
            let r = h.state.recording.as_ref().unwrap();
            assert_eq!(tip(r), "Starting the recording...\nClick to cancel.");
            assert!(border_target(&h.state).is_none());
            if comes {
                std::fs::write(&go, "").unwrap();
                h.until("the first picture", |s| border_target(s).is_some());
                assert!(cell(&h));
                h.state.stop_recording();
                assert!(finishing(&h.state), "it may finish its file");
                h.state.kill_recorder();
            } else {
                h.state.stop_recording();
                h.until("the recorder ended", |s| s.recording.is_none());
                h.until("the file removed", |_| !path.exists());
                assert!(crate::notifyview::last_own_text(&h.state).is_none());
            }
        }
    }

    #[test]
    fn the_border_leaves_an_area_whose_recording_is_finishing() {
        let mut h = crate::harness::Harness::new();
        let output = h.output("TEST-1", 1024, 768);
        h.state.recording = Some(Recording::running(Target {
            output,
            part: Part::Area(Rect::new(10, 10, 200, 100)),
        }));
        assert!(border_target(&h.state).is_some());
        h.state.recording.as_mut().unwrap().stopped = Some(Instant::now());
        assert!(border_target(&h.state).is_none());
    }

    #[test]
    fn a_recorder_that_failed_or_died_leaves_a_file_with_pictures_and_removes_an_empty_one() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let dir = crate::harness::scratch_dir("record-early");
        let path = dir.join("Screencast.mp4");
        let changed = "The screen changed size or format.";
        let killed = "The recorder was killed.";
        for (status, reason, by_us, why) in [
            (Some(3), Some(changed), false, changed),
            (Some(134), None, false, "The recorder stopped with status 134."),
            (Some(127), None, false, "A library the recorder needs did not load."),
            (None, None, false, killed),
            (None, None, true, killed),
        ] {
            for held in [Held::Pictures, Held::Nothing, Held::Header] {
                let empty = held != Held::Pictures;
                if by_us && !empty {
                    continue;
                }
                let file = std::fs::File::create(&path).unwrap();
                let ended = Ended::Exited {
                    made: Made::of(&file, path.clone()).unwrap(),
                    ok: false,
                    status,
                    reason: reason.map(str::to_string),
                    silent: false,
                    killed: by_us,
                    held,
                };
                h.state.recording_ended(None, ended);
                let last = crate::notifyview::last_own(&h.state);
                let n = h.state.notify.log.get(last).unwrap().n.clone();
                let opens = n.actions.iter().any(|(key, _)| key == "folder");
                if empty {
                    h.until("the empty file removed", |_| !path.exists());
                    assert_eq!(n.summary, "Screen recording failed", "{status:?}");
                    assert_eq!((n.body.as_str(), opens), (why, false));
                } else {
                    assert_eq!(n.summary, "Screen recording stopped early", "{status:?}");
                    assert_eq!(n.body, format!("{why}\nSaved as Screencast.mp4."));
                    assert!(opens && path.exists(), "kept");
                }
            }
        }
    }

    #[test]
    fn a_saved_recording_says_whether_it_has_sound_and_why_its_sound_or_microphone_stopped() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let dir = crate::harness::scratch_dir("record-sound");
        let path = dir.join("Screencast.mp4");
        let (saved, without) = ("Screen recording saved", "Screen recording saved, without sound");
        for (note, silent, title) in [
            (None, false, saved),
            (None, true, without),
            (Some("The sound stopped: No sound output was found."), true, without),
            (Some("The sound stopped: The sink went away."), false, saved),
            (
                Some(
                    "The microphone was disconnected; the rest of the recording has only what \
                     played.",
                ),
                false,
                saved,
            ),
            (Some("No microphone was found."), false, saved),
        ] {
            let file = std::fs::File::create(&path).unwrap();
            let made = Made::of(&file, path.clone()).unwrap();
            let ended = Ended::Exited {
                made,
                ok: note.is_none(),
                status: Some(note.map_or(0, |_| SAVED_WITH_NOTE)),
                reason: note.map(str::to_string),
                silent,
                killed: false,
                held: Held::Pictures,
            };
            h.state.recording_ended(None, ended);
            assert!(path.exists(), "kept");
            let n = &h.state.notify.log.get(crate::notifyview::last_own(&h.state)).unwrap().n;
            assert_eq!(n.summary, title);
            let body = note.map_or(String::new(), |note| format!("\n{note}"));
            assert_eq!(n.body, format!("Screencast.mp4{body}"));
            assert!(n.actions.iter().any(|(key, _)| key == "folder"));
        }
    }

    #[test]
    fn an_area_recording_stops_when_its_screen_changes_scale() {
        let mut h = crate::harness::Harness::new();
        let output = h.output("TEST-1", 1024, 768);
        let whole = Target { output: output.clone(), part: Part::Screen };
        h.state.recording = Some(Recording::running(whole.clone()));
        h.rescale(&output, 2.0);
        assert!(h.state.recording.as_ref().unwrap().runs());
        h.state.recording = Some(Recording::running(Target {
            part: Part::Area(Rect::new(10, 10, 200, 100)),
            ..whole
        }));
        h.rescale(&output, 1.5);
        assert!(!h.state.recording.as_ref().unwrap().runs());
        h.rescale(&output, 1.0);
        assert!(h.state.recording.is_some(), "a finishing one is left alone");
    }

    #[test]
    fn a_recording_is_named_for_its_start_in_screencasts_under_videos() {
        // SAFETY: all-zero is a valid libc::tm.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        (tm.tm_year, tm.tm_mon, tm.tm_mday) = (126, 10, 3);
        (tm.tm_hour, tm.tm_min, tm.tm_sec) = (9, 5, 7);
        assert_eq!(file_name(&tm), "Screencast 2026-11-03 09-05-07.mp4");
        let (videos, home) = (PathBuf::from("/h/Videos"), PathBuf::from("/h"));
        assert_eq!(
            folder(Some(videos), Some(home.clone())),
            Some(PathBuf::from("/h/Videos/Screencasts"))
        );
        assert_eq!(folder(None, Some(home)), Some(PathBuf::from("/h/Screencasts")));
    }

    #[test]
    fn an_area_records_on_the_output_holding_most_of_it() {
        let outputs = [Rect::new(0, 0, 1920, 1080), Rect::new(1920, 0, 1280, 1024)];
        assert_eq!(
            pick_output(Rect::new(1800, 100, 400, 300), &outputs),
            Some((1, Rect::new(0, 100, 280, 300))),
            "280 px on the right one beat 120 on the left"
        );
        assert_eq!(
            pick_output(Rect::new(100, 100, 50, 50), &outputs),
            Some((0, Rect::new(100, 100, 50, 50)))
        );
        assert_eq!(pick_output(Rect::new(0, 2000, 10, 10), &outputs), None);
    }

    #[test]
    fn the_recorder_hears_the_descriptor_the_output_the_area_and_the_sound() {
        let words = |a: Vec<OsString>| -> Vec<String> {
            a.iter().map(|s| s.to_string_lossy().into_owned()).collect()
        };
        assert_eq!(
            words(recorder_argv(7, "DP-1", 0, Source::Screen(None), Heard::Nothing)),
            [PROGRAM, "--fd", "7", "--output", "DP-1"]
        );
        assert_eq!(
            words(recorder_argv(
                7,
                "DP-1",
                143_856,
                Source::Screen(Some(Rect::new(10, 20, 300, 200))),
                Heard::Played
            ))[5..],
            ["--refresh", "144", "--area", "10,20,300,200", "--sound"]
        );
        assert_eq!(
            words(recorder_argv(
                7,
                "DP-1",
                0,
                Source::Window((640, 480)),
                Heard::PlayedAndMicrophone
            ))[5..],
            ["--window", "640,480", "--sound", "--microphone"]
        );
    }

    #[test]
    fn the_microphone_is_heard_only_with_both_keys_on() {
        let shot = |record_sound, record_microphone| repriseconf::config::ScreenshotConfig {
            record_sound,
            record_microphone,
            ..Default::default()
        };
        assert_eq!(Heard::of(&shot(false, false)), Heard::Nothing);
        assert_eq!(Heard::of(&shot(false, true)), Heard::Nothing);
        assert_eq!(Heard::of(&shot(true, false)), Heard::Played);
        assert_eq!(Heard::of(&shot(true, true)), Heard::PlayedAndMicrophone);
        assert_eq!(Heard::of(&Default::default()), Heard::Nothing, "off by default");
    }

    #[test]
    fn a_file_holds_no_picture_with_a_header_alone_and_only_while_it_is_the_one_made() {
        let dir = crate::harness::scratch_dir("record-blank");
        let path = dir.join("a.mp4");
        let boxes = |names: &[&[u8; 4]]| -> Vec<u8> {
            (names.iter()).flat_map(|n| [&[0, 0, 0, 12][..], *n, &[7; 4]].concat()).collect()
        };
        let header = boxes(&[b"ftyp", b"free", b"free", b"moov"]);
        let with = |more: &[u8]| [&header[..], more].concat();
        use Held::{Header, Nothing, Pictures};
        for (what, bytes, held) in [
            ("empty", Vec::new(), Nothing),
            ("a header", header.clone(), Header),
            ("a fragment", with(&boxes(&[b"moof", b"mdat"])), Pictures),
            ("a fragment begun", with(&boxes(&[b"moof"])), Pictures),
            ("a torn box", with(&[0, 0, 0]), Pictures),
            ("a box past the end", with(&boxes(&[b"free"])[..10]), Pictures),
            ("a box of no size", with(&[0; 8]), Pictures),
            ("no movie", b"some other text".to_vec(), Pictures),
        ] {
            std::fs::write(&path, bytes).unwrap();
            let made = Made::of(&std::fs::File::open(&path).unwrap(), path.clone()).unwrap();
            assert_eq!(made.held(), held, "{what}");
        }
        std::fs::write(&path, "").unwrap();
        let made = Made::of(&std::fs::File::open(&path).unwrap(), path.clone()).unwrap();
        std::fs::rename(&path, dir.join("b.mp4")).unwrap();
        std::os::unix::fs::symlink(dir.join("b.mp4"), &path).unwrap();
        assert_eq!(made.held(), Pictures, "a link swapped in");
    }

    #[test]
    fn a_failed_recording_removes_its_own_file_but_not_a_name_swapped_in() {
        let dir = crate::harness::scratch_dir("record-made");
        let (name, victim) = (dir.join("a.mp4"), dir.join("victim"));
        std::fs::write(&victim, "keep").unwrap();
        let (file, made) = reprisefs::ops::create_new_numbered(&dir, "a.mp4").unwrap();
        let made = Made::of(&file, made).unwrap();
        std::fs::remove_file(&name).unwrap();
        std::os::unix::fs::symlink(&victim, &name).unwrap();
        made.remove();
        assert!(name.symlink_metadata().unwrap().is_symlink(), "the planted link stays");
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        std::fs::remove_file(&name).unwrap();
        let (file, made) = reprisefs::ops::create_new_numbered(&dir, "a.mp4").unwrap();
        Made::of(&file, made).unwrap().remove();
        assert!(!name.exists());
    }

    #[test]
    fn the_tip_reads_the_elapsed_time_and_finishing_once_stopped() {
        assert_eq!(
            running_tip(Duration::from_secs(42)),
            "Recording the screen, 0:42\nClick to stop recording."
        );
        let long = running_tip(Duration::from_secs(3725));
        assert!(long.starts_with("Recording the screen, 1:02:05\n"));
        let mut h = crate::harness::Harness::new();
        let output = h.output("TEST-1", 1024, 768);
        let mut r = Recording::running(Target { output, part: Part::Screen });
        r.stopped = Some(Instant::now());
        assert_eq!(tip(&r), "Finishing the recording...");
        r.stopped = Instant::now().checked_sub(STOP_GRACE);
        assert_eq!(
            tip(&r),
            "Finishing the recording...\nClick to stop it now. The recording may then be incomplete."
        );
    }
}
