//! The progress dialogs' host half, for a put (copy, move), a removal (delete, Empty, Restore) and an
//! extraction or compression:
//! when each comes up, its window and events, Pause and Cancel on its job, the task button's
//! progress for all of them together, the balloon for a job that ends while its dialog is not looked at, and
//! the logout inhibitor the process holds while one runs.

use crate::Explorer;
use repriseapp::{Child, Ctx, Event, PointerInput, Reply, WinId};
use reprisefs::progress::Meter;
use reprisekit::controls::copyprogress::{self, CopyProgress, Kind, Outcome, Phase, SHOW_AFTER};
use reprisekit::look::Paint;
use reprisekit::theme::Color;
use reprisekit::tr;
use std::sync::Arc;
use std::time::Instant;

pub const COPY: WinId = WinId::named("copy progress");
pub const REMOVE: WinId = WinId::named("remove progress");
pub const EXTRACT: WinId = WinId::named("extract progress");
/// The desktop file a task button's progress is sent for.
pub(crate) const DESKTOP_ID: &str = "reprise-explorer";

/// The dialog of a running job, once it is up.
pub(crate) struct Shown {
    pub cp: CopyProgress,
    pub focused: bool,
}

/// A job a progress dialog shows: its counts, what it does from where to where, and what its
/// dialog and task button show.
pub(crate) struct Progress {
    pub meter: Arc<Meter>,
    pub kind: Kind,
    pub from: String,
    pub to: String,
    pub started: Instant,
    pub shown: Option<Shown>,
    /// The job's thread was parked when its counts were last read, so they stand until this
    /// process pauses, answers or cancels it ([`Meter::parked`]).
    parked: bool,
}

pub(crate) use repriseapp::jobbox::status;

/// The glass colour `[glass] color` names, or the High Contrast scheme's highlight, for the graph.
fn accent() -> Color {
    repriseconf::current().glass.accent()
}

impl Progress {
    pub fn new(meter: Arc<Meter>, kind: Kind, from: String, to: String) -> Progress {
        Progress {
            meter,
            kind,
            from,
            to,
            started: Instant::now(),
            shown: None,
            parked: false,
        }
    }

    /// Bring the dialog up for a job still running [`SHOW_AFTER`] after it started. A job held on
    /// a failure box waits for the answer, so the dialog never maps over the box.
    fn show(&mut self) -> bool {
        if self.shown.is_some() || self.started.elapsed() < SHOW_AFTER || self.meter.asking() {
            return false;
        }
        let cp = CopyProgress::new(self.kind, &self.from, &self.to, accent());
        self.shown = Some(Shown { cp, focused: false });
        true
    }

    /// Take the job's counts in.
    fn tick(&mut self, waiting: usize) -> bool {
        let ms = self.started.elapsed().as_millis() as u64;
        self.parked = self.meter.parked();
        let st = status(self.meter.snapshot(), waiting, self.started);
        self.shown.as_mut().is_some_and(|s| s.cp.update(st, ms))
    }

    /// Whether its window ticks: not while its job is paused or waits on a box, which holds the
    /// dialog still, once a tick has read the job parked. A paused job may still finish its chunk.
    fn ticks(&self) -> bool {
        (self.shown.as_ref()).is_some_and(|s| s.cp.wants_ticks() || !self.parked)
    }

    /// The job's share of the task button, once its dialog is up: its fraction done (0 while it
    /// counts what it has to do) and whether it is paused.
    fn task_state(&self) -> Option<(f64, bool)> {
        let cp = &self.shown.as_ref()?.cp;
        let fraction = match cp.status.phase {
            Phase::Preparing | Phase::Waiting => 0.0,
            _ => cp.fraction(),
        };
        Some((fraction, cp.status.paused))
    }

    /// The job is over, having dealt with `done` items, `first` the first of them: a job whose
    /// dialog was up but not focused leaves a balloon with what was done or why it stopped. A
    /// cancelled job, or one that did nothing after its failure box, says nothing.
    pub fn ended(&self, first: &str, done: usize, failed: Option<(&str, &str)>) {
        let Some((summary, body)) = self.end_note(first, done, failed) else {
            return;
        };
        std::thread::spawn(move || {
            if let Err(e) =
                reprisebus::notify::notify(&tr!("copy-ended-explorer"), "folder", &summary, &body)
            {
                log::warn!("explorer: the job's balloon: {e}");
            }
        });
    }

    /// The balloon [`Progress::ended`] leaves, if any.
    fn end_note(
        &self,
        first: &str,
        done: usize,
        failed: Option<(&str, &str)>,
    ) -> Option<(String, String)> {
        self.shown.as_ref().filter(|s| !s.focused)?;
        if self.meter.cancelled() {
            return None;
        }
        match failed {
            Some((title, text)) => Some((title.to_string(), text.to_string())),
            None => copyprogress::ended_note(self.kind, first, &self.from, &self.to, done),
        }
    }
}

impl Explorer {
    fn progress(&self, win: WinId) -> Option<&Progress> {
        match win {
            COPY => self.put.as_ref().map(|p| &p.progress),
            REMOVE => self.removing.as_ref().map(|r| &r.progress),
            EXTRACT => self.extracting.as_ref().map(|e| &e.progress),
            _ => None,
        }
    }

    fn progress_mut(&mut self, win: WinId) -> Option<&mut Progress> {
        match win {
            COPY => self.put.as_mut().map(|p| &mut p.progress),
            REMOVE => self.removing.as_mut().map(|r| &mut r.progress),
            EXTRACT => self.extracting.as_mut().map(|e| &mut e.progress),
            _ => None,
        }
    }

    fn waiting(&self, win: WinId) -> usize {
        match win {
            COPY => self.put_queue.len(),
            EXTRACT => self.extract_queue.len(),
            _ => self.remove_queue.len(),
        }
    }

    /// What Log Off waits for while a job runs: the first running job's work.
    pub(crate) fn logout_reason(&self) -> Option<String> {
        let running = [COPY, REMOVE, EXTRACT]
            .into_iter()
            .find_map(|w| self.progress(w));
        running.map(|p| holds_off(p.kind))
    }

    /// Hold off log off while [`Explorer::logout_reason`] says why, in a folder window and a
    /// process of one job alike, and let go once the last job ends.
    pub(crate) fn hold_logout(&mut self) {
        let reason = self.logout_reason();
        if reason != self.logout_held {
            reprisebus::inhibit::hold_logout(reason.as_deref());
            self.logout_held = reason;
        }
    }

    /// Bring up the dialog of each job running past [`SHOW_AFTER`].
    pub(crate) fn show_progress_dialogs(&mut self) -> bool {
        let mut shown = false;
        for win in [COPY, REMOVE, EXTRACT] {
            shown |= self.progress_mut(win).is_some_and(Progress::show);
        }
        shown
    }

    pub(crate) fn progress_children(&self) -> Vec<Child> {
        [COPY, REMOVE, EXTRACT]
            .into_iter()
            .filter_map(|win| {
                let shown = self.progress(win)?.shown.as_ref()?;
                Some(Child {
                    id: win,
                    title: shown.cp.title(),
                    size: self.forms.text.size(shown.cp.client()),
                    fixed: true,
                    modal: false,
                })
            })
            .collect()
    }

    /// The progress windows whose ticks stopped while their job was paused or waited on a box and
    /// whose job has moved since (Resume, an answer, a cancel, another job queued), each due one
    /// tick to read it.
    pub(crate) fn held_progress_moved(&self) -> Vec<WinId> {
        [COPY, REMOVE, EXTRACT]
            .into_iter()
            .filter(|&win| {
                let Some(p) = self.progress(win) else {
                    return false;
                };
                p.shown.as_ref().is_some_and(|s| {
                    !s.cp.wants_ticks()
                        && status(p.meter.snapshot(), self.waiting(win), p.started) != s.cp.status
                })
            })
            .collect()
    }

    fn progress_tick(&mut self, win: WinId) -> bool {
        let waiting = self.waiting(win);
        let redraw = self.progress_mut(win).is_some_and(|p| p.tick(waiting));
        self.publish_task_progress();
        redraw
    }

    /// Put the jobs' [`combined`] progress on the task button when its whole percent or paused
    /// state changes. Both jobs share one app id, so one value covers them.
    pub(crate) fn publish_task_progress(&mut self) {
        let jobs: Vec<_> = [COPY, REMOVE, EXTRACT]
            .into_iter()
            .filter_map(|win| self.progress(win)?.task_state())
            .collect();
        let now = combined(&jobs);
        let key = now.map(|(f, paused)| ((f * 100.0) as u32, paused));
        if key != self.task_progress {
            self.task_progress = key;
            reprisebus::launcher::update(DESKTOP_ID, now);
        }
    }

    pub(crate) fn progress_event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        let text = self.forms.text;
        let shown = match win {
            COPY => self.put.as_mut().and_then(|p| p.progress.shown.as_mut()),
            EXTRACT => (self.extracting.as_mut()).and_then(|e| e.progress.shown.as_mut()),
            _ => self
                .removing
                .as_mut()
                .and_then(|r| r.progress.shown.as_mut()),
        };
        let Some(shown) = shown else {
            return Reply::none();
        };
        shown.cp.follow(&self.forms.paint());
        let outcome = match &ev {
            Event::Tick | Event::Resized => {
                let redraw = self.progress_tick(win);
                return Reply {
                    redraw: redraw || ev == Event::Resized,
                    tick: self.progress(win).is_some_and(Progress::ticks),
                    ..Reply::none()
                };
            }
            Event::Focus(on) => {
                shown.focused = *on;
                return Reply::redraw();
            }
            Event::CloseRequest => Outcome::Cancel,
            Event::Key(k)
                if k.mods.alt
                    && k.utf8
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case("d")) =>
            {
                shown.cp.toggle_details()
            }
            _ => {
                let toggled = match &ev {
                    Event::Pointer(PointerInput::Press { x, y, .. }) => {
                        shown.cp.press(*x, *y, text)
                    }
                    _ => None,
                };
                match toggled {
                    Some(o) => o,
                    None => match repriseapp::keys::form_input(&mut shown.cp.form, &ev, ctx) {
                        Some(e) => shown.cp.event(e),
                        None => Outcome::None,
                    },
                }
            }
        };
        match outcome {
            Outcome::Pause(on) => {
                if let Some(p) = self.progress(win) {
                    p.meter.set_paused(on);
                }
                self.progress_tick(win);
                Reply {
                    tick: self.progress(win).is_some_and(Progress::ticks),
                    ..Reply::redraw()
                }
            }
            Outcome::Cancel => {
                match win {
                    COPY => self.cancel_puts(),
                    EXTRACT => self.cancel_extracts(),
                    _ => self.cancel_removals(),
                }
                Reply::redraw()
            }
            Outcome::Redraw | Outcome::Resized => Reply::redraw(),
            Outcome::None => Reply::none(),
        }
    }

    /// Cancel: the running put stops inside its file and the pastes queued behind it never start.
    pub(crate) fn cancel_puts(&mut self) {
        self.put_queue.clear();
        if let Some(put) = &self.put {
            put.progress.meter.cancel();
        }
    }

    /// Cancel: the running removal stops at its next file, and the ones queued behind it and an
    /// Undo or Redo waiting for a Rotate never start.
    pub(crate) fn cancel_removals(&mut self) {
        self.remove_queue.clear();
        self.after_rotate = None;
        if let Some(r) = &self.removing {
            r.progress.meter.cancel();
        }
    }

    pub(crate) fn draw_progress(&mut self, win: WinId, c: &mut reprisekit::raster::Canvas) {
        let p = Paint {
            s: 1,
            ..self.forms.paint()
        };
        let px = self.forms.fonts.size_px;
        let text = &self.dialog_text;
        let shown = match win {
            COPY => self.put.as_mut().and_then(|p| p.progress.shown.as_mut()),
            EXTRACT => (self.extracting.as_mut()).and_then(|e| e.progress.shown.as_mut()),
            _ => self
                .removing
                .as_mut()
                .and_then(|r| r.progress.shown.as_mut()),
        };
        if let Some(shown) = shown {
            shown.cp.follow(&p);
            shown.cp.draw(c, text, &p, px);
        }
    }

    pub(crate) fn access_progress(&self, win: WinId, tree: &mut reprisekit::access::Tree) {
        let p = self.forms.paint();
        if let Some(shown) = self.progress(win).and_then(|p| p.shown.as_ref()) {
            shown
                .cp
                .access(tree, &self.dialog_text, &p, self.forms.fonts.size_px);
        }
    }
}

/// The reason a job of `kind` gives for holding off log off.
fn holds_off(kind: Kind) -> String {
    match kind {
        Kind::Copy => tr!("copy-holds-off-copying-files"),
        Kind::Move => tr!("copy-holds-off-moving-files"),
        Kind::Delete | Kind::Erase => tr!("copy-holds-off-deleting-files"),
        Kind::Empty => tr!("copy-holds-off-emptying-the-recycle-bin"),
        Kind::Restore => tr!("copy-holds-off-restoring-files"),
        Kind::Extract => tr!("copy-holds-off-extracting-files"),
        Kind::Compress => tr!("copy-holds-off-compressing-files"),
        Kind::Shortcut => tr!("copy-holds-off-creating-shortcuts"),
        Kind::Rotate => tr!("copy-holds-off-rotating-pictures"),
        Kind::Rights => tr!("copy-holds-off-changing-permissions"),
        Kind::Password(lock) => tr!("copy-holds-off-password", doing = lock.word()),
    }
}

/// One task button state for running jobs given as `(fraction, paused)`: their fractions averaged
/// with equal weight (a put counts bytes, a removal items), paused only when every job is, and
/// `None` once none runs.
pub(crate) fn combined(jobs: &[(f64, bool)]) -> Option<(f64, bool)> {
    if jobs.is_empty() {
        return None;
    }
    let fraction = jobs.iter().map(|j| j.0).sum::<f64>() / jobs.len() as f64;
    Some((fraction, jobs.iter().all(|j| j.1)))
}

#[cfg(test)]
mod tests {
    use super::{COPY, Color, Progress, Shown, combined};
    use crate::commands::Command;
    use crate::place::Place;
    use repriseapp::{Event, FileClip, KeyInput, Mods};
    use reprisekit::controls::copyprogress::{CopyProgress, Kind, Status};
    use reprisekit::textedit::{EditKey, keysym};

    /// The bytes in the file [`held_on_its_failure_box`] fails on.
    const SKIPPED: u64 = 4096;

    /// A paste of Reports, a folder holding one unreadable file of [`SKIPPED`] bytes, into inbox,
    /// then of b.txt, held on that file's failure box with its progress window up.
    fn held_on_its_failure_box() -> (tempfile::TempDir, repriseapp::Ctx, crate::Explorer) {
        let home = tempfile::tempdir().expect("a temp dir");
        use std::os::unix::fs::PermissionsExt;
        let (reports, dir) = (home.path().join("Reports"), home.path().join("inbox"));
        std::fs::create_dir_all(&reports).expect("mkdir");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let locked = reports.join("x.bin");
        std::fs::write(&locked, vec![0; SKIPPED as usize]).expect("write");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        std::fs::write(home.path().join("b.txt"), "b").expect("write");
        let mut ctx = crate::tests::test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
        ex.run(Command::Paste, &mut ctx);
        ex.pasted(
            FileClip {
                cut: false,
                paths: vec![reports, home.path().join("b.txt")],
            },
            &mut ctx,
        );
        ex.finish_puts(&mut ctx);
        assert!(ex.holds_a_job(), "the paste holds on the failure box");
        let p = &mut ex.put.as_mut().expect("the paste").progress;
        let cp = CopyProgress::new(p.kind, &p.from, &p.to, Color::rgb(0, 0, 128));
        p.shown = Some(Shown { cp, focused: false });
        while !p.meter.parked() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        (home, ctx, ex)
    }

    #[test]
    fn a_job_whose_window_was_up_and_that_dealt_with_nothing_leaves_no_balloon() {
        let meter = std::sync::Arc::new(reprisefs::progress::Meter::default());
        let mut p = Progress::new(meter, Kind::Copy, "Sub".into(), "Sub".into());
        let cp = CopyProgress::new(p.kind, &p.from, &p.to, Color::rgb(0, 0, 128));
        p.shown = Some(Shown { cp, focused: false });
        assert_eq!(p.end_note("", 0, None), None, "nothing was copied");
        let failed = ("Can't copy".to_string(), "Sub".to_string());
        assert_eq!(
            p.end_note("", 0, Some((&failed.0, &failed.1))),
            Some(failed.clone())
        );
        let note = p.end_note("a.txt", 2, None).expect("a balloon");
        assert_eq!(
            note,
            ("Copied 2 items".into(), "'a.txt' and 1 more to Sub".into())
        );
    }

    /// What the paste's window shows.
    fn shown(ex: &crate::Explorer) -> &Status {
        let p = &ex.put.as_ref().expect("the paste").progress;
        &p.shown.as_ref().expect("the window").cp.status
    }

    /// Ticks the paste's window while it asks for ticks, `ticking` being the reply that started it.
    fn tick_till_still(ex: &mut crate::Explorer, ctx: &mut repriseapp::Ctx, mut ticking: bool) {
        let mut ticks = 0;
        while ticking {
            ticking = ex.event(COPY, Event::Tick, ctx).tick;
            ticks += 1;
            assert!(ticks < 1000, "a held job's window stops ticking");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn press(sym: u32) -> Event {
        Event::Key(KeyInput {
            sym,
            utf8: None,
            mods: Mods::default(),
            edit: None,
        })
    }

    /// Alt with `c`: the access key of the button whose label underlines it.
    fn alt(c: char) -> Event {
        Event::Key(KeyInput {
            sym: c as u32,
            utf8: Some(c.into()),
            mods: Mods {
                alt: true,
                ..Mods::default()
            },
            edit: Some(EditKey::Insert(c.into())),
        })
    }

    /// The paste of [`held_on_its_failure_box`], paused and then let past the box with Skip:
    /// it holds on its pause before b.txt, and its window ticks until it reads the held job with
    /// the skipped bytes counted. Either hold may let the window tick a while before it stops.
    fn paused_past_its_box() -> (tempfile::TempDir, repriseapp::Ctx, crate::Explorer) {
        let (home, mut ctx, mut ex) = held_on_its_failure_box();
        let paused = ex.event(COPY, alt('p'), &mut ctx).tick;
        tick_till_still(&mut ex, &mut ctx, paused);
        assert!(
            shown(&ex).paused && shown(&ex).asking,
            "a job held on its box stays on it when paused"
        );
        let skipped = ex.event(ex.dialog_win(), press(keysym::RETURN), &mut ctx);
        assert_eq!(
            skipped.tick_wins,
            [COPY],
            "Skip lets the window read the job"
        );
        tick_till_still(&mut ex, &mut ctx, true);
        assert_eq!(
            shown(&ex).bytes,
            SKIPPED,
            "the window counts the skipped file's bytes"
        );
        let p = &ex.put.as_ref().expect("the paste").progress;
        assert_eq!(
            *shown(&ex),
            super::status(p.meter.snapshot(), 0, p.started),
            "the window shows the held job"
        );
        assert!(shown(&ex).paused && !shown(&ex).asking);
        (home, ctx, ex)
    }

    #[test]
    fn a_paused_jobs_window_stops_ticking_once_the_job_holds_and_resume_sets_it_going() {
        let (home, mut ctx, mut ex) = paused_past_its_box();
        let resumed = ex.event(COPY, alt('r'), &mut ctx);
        assert!(resumed.tick, "Resume sets the window ticking");
        ex.finish_puts(&mut ctx);
        assert!(
            home.path().join("inbox/b.txt").exists(),
            "the paste went on"
        );
    }

    #[test]
    fn cancel_on_a_paused_jobs_window_sets_it_ticking_and_ends_the_job() {
        let (home, mut ctx, mut ex) = paused_past_its_box();
        let cancelled = ex.event(COPY, press(keysym::ESCAPE), &mut ctx);
        assert!(
            cancelled.tick || cancelled.tick_wins == [COPY],
            "Cancel sets the window ticking"
        );
        ex.finish_puts(&mut ctx);
        assert!(ex.put.is_none(), "the paste ended");
        assert!(
            !home.path().join("inbox/b.txt").exists(),
            "nothing more was pasted"
        );
    }

    #[test]
    fn a_progress_window_stops_ticking_while_its_job_waits_on_its_failure_box() {
        let (_home, mut ctx, mut ex) = held_on_its_failure_box();
        let tick = ex.event(COPY, Event::Tick, &mut ctx);
        assert!(!tick.tick, "no tick while the box waits");

        let skipped = ex.event(ex.dialog_win(), press(keysym::RETURN), &mut ctx);
        assert_eq!(skipped.tick_wins, [COPY], "Skip sets the window ticking");
        let tick = ex.event(COPY, Event::Tick, &mut ctx);
        assert!(tick.tick, "ticking again once the job goes on");
    }

    #[test]
    fn two_running_jobs_average_their_fractions() {
        assert_eq!(combined(&[(0.2, false), (0.8, false)]), Some((0.5, false)));
    }

    #[test]
    fn one_paused_job_leaves_the_bar_running() {
        assert_eq!(combined(&[(0.2, true), (0.8, false)]), Some((0.5, false)));
    }

    #[test]
    fn the_bar_is_paused_only_when_every_job_is() {
        assert_eq!(combined(&[(0.2, true), (0.8, true)]), Some((0.5, true)));
    }

    #[test]
    fn a_preparing_job_counts_as_zero_and_keeps_the_bar() {
        assert_eq!(combined(&[(0.0, false)]), Some((0.0, false)));
        assert_eq!(combined(&[(0.0, false), (0.6, false)]), Some((0.3, false)));
    }

    #[test]
    fn one_job_finishing_leaves_the_other_alone_on_the_bar() {
        assert_eq!(combined(&[(0.4, true)]), Some((0.4, true)));
        assert_eq!(combined(&[]), None);
    }
}
