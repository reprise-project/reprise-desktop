//! The progress dialogs' host half for a put, a removal and an extraction or compression: when
//! each comes up, its window and events, the task button's progress for all of them together, the
//! balloon for a job that ends unwatched, and the logout inhibitor.

use crate::Explorer;
use crate::commands::{Command, command_for_key};
use repriseapp::jobbox::box_input;
use repriseapp::{Child, Ctx, Event, Reply, WinId};
use reprisebus::mutex::lock;
use reprisefs::progress::{Asked, Meter};
use reprisefs::udisks::Volume;
use reprisekit::controls::copyprogress::{self, CopyProgress, Kind, Outcome, Phase, SHOW_AFTER};
use reprisekit::look::Paint;
use reprisekit::theme::Color;
use reprisekit::tr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const COPY: WinId = WinId::named("copy progress");
pub const REMOVE: WinId = WinId::named("remove progress");
pub const EXTRACT: WinId = WinId::named("extract progress");
/// The oldest file still coming out of a compressed folder to be opened ([`crate::Opening`]).
pub const OPEN: WinId = WinId::named("open progress");
/// The look at the files of a Properties sheet.
pub const PROPERTIES: WinId = WinId::named("properties progress");
pub const WINDOWS: [WinId; 5] = [COPY, REMOVE, EXTRACT, OPEN, PROPERTIES];
/// The desktop file a task button's progress is sent for.
pub(crate) const DESKTOP_ID: &str = "reprise-explorer";

pub(crate) struct Shown {
    pub cp: CopyProgress,
    pub focused: bool,
}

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
    /// Its files came out of an archive with nobody watching, so its balloon tells of both.
    pub follows_unwatched: bool,
    /// What a copy, a move or an extraction reads, and the folders it writes to.
    pub paths: Vec<PathBuf>,
    /// The removable drives of `paths`, as they were mounted before one was pulled out.
    pub drives: Vec<Volume>,
}

pub(crate) use repriseapp::jobbox::status;

/// The window of the look before a job of `kind`, in which the job goes on.
pub(crate) fn look_win(kind: Kind) -> WinId {
    match kind {
        Kind::Compress => EXTRACT,
        Kind::Properties => PROPERTIES,
        _ => REMOVE,
    }
}

#[cfg(test)]
thread_local! {
    /// The last [`balloon`] of this thread.
    pub(crate) static TOLD: std::cell::RefCell<Option<(String, String)>> =
        const { std::cell::RefCell::new(None) };
}

/// Shows a job's balloon, sent off the loop.
pub(crate) fn balloon(summary: String, body: String) {
    #[cfg(test)]
    TOLD.set(Some((summary, body)));
    #[cfg(not(test))]
    std::thread::spawn(move || {
        if let Err(e) = reprisebus::notify::notify(&tr!("explorer"), "folder", &summary, &body) {
            log::warn!("explorer: the job's balloon: {e}");
        }
    });
}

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
            follows_unwatched: false,
            paths: Vec::new(),
            drives: Vec::new(),
        }
    }

    #[cfg(test)]
    pub fn show_unwatched(&mut self) {
        let cp = CopyProgress::new(self.kind, &self.from, &self.to, accent());
        self.shown = Some(Shown { cp, focused: false });
    }

    pub fn unwatched(&self) -> bool {
        self.shown.as_ref().map_or(self.follows_unwatched, |s| !s.focused)
    }

    /// A job held on a failure box waits for the answer, so the dialog never maps over the box.
    fn show(&mut self) {
        if self.shown.is_some() || self.started.elapsed() < SHOW_AFTER || self.meter.asking() {
            return;
        }
        let cp = CopyProgress::new(self.kind, &self.from, &self.to, accent());
        self.shown = Some(Shown { cp, focused: false });
    }

    fn tick(&mut self, waiting: usize) -> bool {
        let ms = self.started.elapsed().as_millis() as u64;
        self.parked = self.meter.parked();
        let st = status(self.meter.snapshot(), waiting);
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

    /// The job is over: an unwatched one leaves a balloon that says `told`, else what was done to
    /// `done` items from `first` on. A cancelled one, or one that did nothing, says nothing.
    pub fn ended(&self, first: &str, done: usize, told: Option<(&str, &str)>) {
        if let Some((summary, body)) = self.end_note(first, done, told) {
            balloon(summary, body);
        }
    }

    pub(crate) fn end_note(
        &self,
        first: &str,
        done: usize,
        told: Option<(&str, &str)>,
    ) -> Option<(String, String)> {
        if !self.unwatched() || self.meter.cancelled() {
            return None;
        }
        match told {
            Some((title, text)) => Some((title.to_string(), text.to_string())),
            None => copyprogress::ended_note(self.kind, first, &self.from, &self.to, done),
        }
    }
}

impl Explorer {
    pub(crate) fn progress(&self, win: WinId) -> Option<&Progress> {
        match win {
            COPY => (self.put.as_ref().map(|p| &p.progress))
                .or_else(|| self.clashing.front().map(|c| &c.progress)),
            REMOVE => self.removing.as_ref().map(|r| &r.progress),
            EXTRACT => self.extracting.as_ref().map(|e| &e.progress),
            OPEN => self.opening.iter().find_map(|o| o.progress.as_ref()),
            _ => None,
        }
        .or_else(|| self.looks(win).next())
    }

    /// The looks before a job of the window `win`.
    fn looks(&self, win: WinId) -> impl Iterator<Item = &Progress> {
        (self.acting.iter().filter_map(|a| a.progress.as_ref()))
            .filter(move |p| look_win(p.kind) == win)
    }

    pub(crate) fn progress_mut(&mut self, win: WinId) -> Option<&mut Progress> {
        self.progress_and_forms(win).0
    }

    /// With what paints it, as it follows the look.
    fn progress_and_forms(
        &mut self,
        win: WinId,
    ) -> (Option<&mut Progress>, &reprisekit::theme::Theme) {
        let progress = match win {
            COPY => (self.put.as_mut().map(|p| &mut p.progress))
                .or_else(|| self.clashing.front_mut().map(|c| &mut c.progress)),
            REMOVE => self.removing.as_mut().map(|r| &mut r.progress),
            EXTRACT => self.extracting.as_mut().map(|e| &mut e.progress),
            OPEN => self.opening.iter_mut().find_map(|o| o.progress.as_mut()),
            _ => None,
        }
        .or_else(|| {
            (self.acting.iter_mut().filter_map(|a| a.progress.as_mut()))
                .find(|p| look_win(p.kind) == win)
        });
        (progress, &self.forms)
    }

    fn job_of(&self, asked: &Asked) -> Option<(WinId, &Progress)> {
        ([COPY, REMOVE, EXTRACT].into_iter())
            .filter_map(|win| Some((win, self.progress(win)?)))
            .find(|(_, p)| asked.is_for(&p.meter))
    }

    /// The progress window up for the job `asked` holds.
    pub(crate) fn progress_of(&self, asked: &Asked) -> Option<WinId> {
        self.job_of(asked).filter(|(_, p)| p.shown.is_some()).map(|(win, _)| win)
    }

    /// The drive of the job `asked` holds that is plugged in again and not mounted yet.
    pub(crate) fn drive_back(&self, asked: &Asked) -> Option<Volume> {
        let (_, job) = self.job_of(asked)?;
        let ours = |v: &&Volume| job.drives.iter().any(|d| v.same_plugged_in_again(d));
        self.volumes.unmounted().into_iter().find(ours).cloned()
    }

    /// The jobs behind the one `win` shows, with those still at the look before them.
    fn waiting(&self, win: WinId) -> usize {
        let behind = |runs: bool, looks: usize| (usize::from(runs) + looks).saturating_sub(1);
        let looks = self.looks(win).count();
        match win {
            COPY => self.put_queue.len() + behind(self.put.is_some(), self.clashing.len()),
            EXTRACT => self.extract_queue.len() + behind(self.extracting.is_some(), looks),
            REMOVE => self.remove_queue.len() + behind(self.removing.is_some(), looks),
            PROPERTIES => behind(false, looks),
            _ => 0,
        }
    }

    /// What Log Off waits for while a job runs: the first running job's work.
    pub(crate) fn logout_reason(&self) -> Option<String> {
        let running = [COPY, REMOVE, EXTRACT].into_iter().find_map(|w| self.progress(w));
        holds_off(running?.kind)
    }

    pub(crate) fn hold_logout(&mut self) {
        let reason = self.logout_reason();
        if reason.is_none() && self.logout_held.is_none() {
            return;
        }
        let held = self.logout_held.get_or_insert_with(|| {
            let held = Arc::<Mutex<Option<String>>>::default();
            let asked = Arc::clone(&held);
            reprisebus::inhibit::on_query_end(move || lock(&asked).clone());
            held
        });
        *lock(held) = reason;
    }

    /// One for a sheet waits while a box covers the sheet, as it would map over the box.
    pub(crate) fn show_progress_dialogs(&mut self) {
        let covered = self.box_sheet();
        for win in WINDOWS {
            if covered.is_some() && self.sheet_behind(win) == covered {
                continue;
            }
            if let Some(p) = self.progress_mut(win) {
                p.show();
            }
        }
    }

    pub(crate) fn progress_children(&self) -> Vec<Child> {
        WINDOWS
            .into_iter()
            .filter_map(|win| {
                let shown = self.progress(win)?.shown.as_ref()?;
                Some(Child::sheet(win, shown.cp.title(), self.forms.text.size(shown.cp.client())))
            })
            .collect()
    }

    /// The progress windows whose ticks stopped while their job was paused or waited on a box and
    /// whose job has moved since (Resume, an answer, a cancel, another job queued), each due one
    /// tick to read it.
    pub(crate) fn held_progress_moved(&self) -> Vec<WinId> {
        WINDOWS
            .into_iter()
            .filter(|&win| {
                let Some(p) = self.progress(win) else {
                    return false;
                };
                p.shown.as_ref().is_some_and(|s| {
                    !s.cp.wants_ticks()
                        && status(p.meter.snapshot(), self.waiting(win)) != s.cp.status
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

    /// All jobs share one app id, so their [`combined`] state is one value.
    pub(crate) fn publish_task_progress(&mut self) {
        let jobs: Vec<_> =
            WINDOWS.into_iter().filter_map(|win| self.progress(win)?.task_state()).collect();
        let now = combined(&jobs);
        let key = now.map(|(f, paused)| ((f * 100.0) as u32, paused));
        if key != self.task_progress {
            self.task_progress = key;
            reprisebus::launcher::update(DESKTOP_ID, now);
        }
    }

    pub(crate) fn progress_event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        // The window opens with the focus, so the Undo of what it shows is typed here.
        if let Event::Key(k) = &ev
            && self.undo_waits()
            && matches!(
                command_for_key(k.sym, k.mods.ctrl, k.mods.shift, k.mods.alt),
                Command::Undo | Command::Redo
            )
        {
            return self.key(k.clone(), ctx);
        }
        let (progress, forms) = self.progress_and_forms(win);
        let Some(shown) = progress.and_then(|p| p.shown.as_mut()) else {
            return Reply::none();
        };
        shown.cp.follow(&forms.paint());
        let outcome = match &ev {
            Event::Tick | Event::Resized => {
                return Reply {
                    redraw: self.progress_tick(win),
                    tick: self.progress(win).is_some_and(Progress::ticks),
                    ..Reply::none()
                };
            }
            Event::Focus(on) => {
                shown.focused = *on;
                return Reply::redraw();
            }
            _ => box_input(&mut shown.cp, &ev, ctx),
        };
        match outcome {
            Outcome::Pause(on) => {
                if let Some(p) = self.progress(win) {
                    p.meter.set_paused(on);
                }
                self.progress_tick(win);
                Reply { tick: self.progress(win).is_some_and(Progress::ticks), ..Reply::redraw() }
            }
            Outcome::Cancel => {
                let mut reply = Reply::redraw();
                self.cancel_acting(win);
                match win {
                    COPY => self.cancel_puts(),
                    EXTRACT => self.cancel_extracts(),
                    OPEN => {
                        if let Some(p) = self.progress(OPEN) {
                            p.meter.cancel();
                        }
                    }
                    REMOVE => reply = self.cancel_removals(ctx),
                    _ => {}
                }
                self.publish_task_progress();
                reply
            }
            Outcome::Redraw | Outcome::Resized => Reply::redraw(),
            Outcome::None => Reply::none(),
        }
    }

    /// Cancel: the running put stops inside its file and the pastes looked at or queued behind it
    /// never start.
    pub(crate) fn cancel_puts(&mut self) {
        self.put_queue.clear();
        self.clashing.clear();
        if let Some(put) = &self.put {
            put.progress.meter.cancel();
        }
    }

    pub(crate) fn draw_progress(&mut self, win: WinId, c: &mut reprisekit::raster::Canvas) {
        let (progress, forms) = self.progress_and_forms(win);
        if let Some(shown) = progress.and_then(|p| p.shown.as_mut()) {
            shown.cp.follow(&forms.paint());
        }
        let p = Paint { s: 1, ..self.forms.paint() };
        let px = self.forms.fonts.size_px;
        if let Some(shown) = self.progress(win).and_then(|p| p.shown.as_ref()) {
            shown.cp.draw(c, &self.dialog_text, &p, px);
        }
    }

    pub(crate) fn access_progress(&self, win: WinId, tree: &mut reprisekit::access::Tree) {
        let p = self.forms.paint();
        if let Some(shown) = self.progress(win).and_then(|p| p.shown.as_ref()) {
            shown.cp.access(tree, &self.dialog_text, &p, self.forms.fonts.size_px);
        }
    }
}

/// None for a look that changes nothing.
fn holds_off(kind: Kind) -> Option<String> {
    Some(match kind {
        Kind::Properties => return None,
        Kind::Copy => tr!("copy-holds-off-copying-files"),
        Kind::Move => tr!("copy-holds-off-moving-files"),
        Kind::Delete | Kind::Erase => tr!("copy-holds-off-deleting-files"),
        Kind::Empty => tr!("copy-holds-off-emptying-the-recycle-bin"),
        Kind::Restore => tr!("copy-holds-off-restoring-files"),
        Kind::Extract => tr!("copy-holds-off-extracting-files"),
        Kind::Compress => tr!("copy-holds-off-compressing-files"),
        Kind::Shortcut => tr!("copy-holds-off-creating-shortcuts"),
        Kind::Rotate => tr!("copy-holds-off-rotating-pictures"),
        Kind::Rename => tr!("copy-holds-off-renaming-files"),
        Kind::Rights => tr!("copy-holds-off-changing-permissions"),
        Kind::Attrs => tr!("copy-holds-off-changing-attributes"),
        Kind::Password(rekey) => tr!("copy-holds-off-password", doing = rekey.name()),
        Kind::InZip(_) => tr!("copy-holds-off-in-zip"),
    })
}

/// `(fraction, paused)` per running job: fractions averaged with equal weight (a put counts
/// bytes, a removal items), paused only when every job is.
pub(crate) fn combined(jobs: &[(f64, bool)]) -> Option<(f64, bool)> {
    if jobs.is_empty() {
        return None;
    }
    let fraction = jobs.iter().map(|j| j.0).sum::<f64>() / jobs.len() as f64;
    Some((fraction, jobs.iter().all(|j| j.1)))
}

#[cfg(test)]
mod tests {
    use super::{COPY, Progress, combined};
    use crate::commands::Command;
    use crate::tests::alt;
    use repriseapp::{Event, FileClip};
    use reprisekit::controls::copyprogress::{Kind, Status};
    use reprisekit::textedit::keysym;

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
        let (mut ctx, mut ex) = crate::tests::folder_window(&dir);
        ex.run(Command::Paste, &mut ctx);
        ex.pasted(
            FileClip { cut: false, paths: vec![reports, home.path().join("b.txt")] },
            &mut ctx,
        );
        ex.finish_puts(&mut ctx);
        assert!(ex.holds_a_job(), "the paste holds on the failure box");
        let p = &mut ex.put.as_mut().expect("the paste").progress;
        p.show_unwatched();
        while !p.meter.parked() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        (home, ctx, ex)
    }

    #[test]
    fn a_job_whose_window_was_up_and_that_dealt_with_nothing_leaves_no_balloon() {
        let meter = std::sync::Arc::new(reprisefs::progress::Meter::default());
        let mut p = Progress::new(meter, Kind::Copy, "Sub".into(), "Sub".into());
        assert_eq!(p.end_note("a.txt", 2, None), None, "its window never came up");
        p.show_unwatched();
        assert_eq!(p.end_note("", 0, None), None, "nothing was copied");
        let failed = ("Can't copy".to_string(), "Sub".to_string());
        assert_eq!(p.end_note("", 0, Some((&failed.0, &failed.1))), Some(failed.clone()));
        let note = p.end_note("a.txt", 2, None).expect("a balloon");
        assert_eq!(note, ("Copied 2 items".into(), "'a.txt' and 1 more to Sub".into()));
    }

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
        Event::Key(crate::tests::key_in(sym))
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
        assert_eq!(skipped.tick_wins, [COPY], "Skip lets the window read the job");
        tick_till_still(&mut ex, &mut ctx, true);
        assert_eq!(shown(&ex).bytes, SKIPPED, "the window counts the skipped file's bytes");
        let p = &ex.put.as_ref().expect("the paste").progress;
        assert_eq!(
            *shown(&ex),
            super::status(p.meter.snapshot(), 0),
            "the window shows the held job"
        );
        assert!(shown(&ex).paused && !shown(&ex).asking);
        (home, ctx, ex)
    }

    #[test]
    fn a_paused_jobs_window_stops_ticking_once_the_job_holds_and_resume_sets_it_going() {
        let (home, mut ctx, mut ex) = paused_past_its_box();
        let resumed = ex.event(COPY, alt('r'), &mut ctx);
        assert!(resumed.tick);
        ex.finish_puts(&mut ctx);
        assert!(home.path().join("inbox/b.txt").exists());
    }

    #[test]
    fn cancel_on_a_paused_jobs_window_sets_it_ticking_and_ends_the_job() {
        let (home, mut ctx, mut ex) = paused_past_its_box();
        let cancelled = ex.event(COPY, press(keysym::ESCAPE), &mut ctx);
        assert!(cancelled.tick || cancelled.tick_wins == [COPY]);
        ex.finish_puts(&mut ctx);
        assert!(ex.put.is_none());
        assert!(!home.path().join("inbox/b.txt").exists());
    }

    #[test]
    fn a_progress_window_stops_ticking_while_its_job_waits_on_its_failure_box() {
        let (_home, mut ctx, mut ex) = held_on_its_failure_box();
        let tick = ex.event(COPY, Event::Tick, &mut ctx);
        assert!(!tick.tick);

        let skipped = ex.event(ex.dialog_win(), press(keysym::RETURN), &mut ctx);
        assert_eq!(skipped.tick_wins, [COPY]);
        let tick = ex.event(COPY, Event::Tick, &mut ctx);
        assert!(tick.tick);
    }

    #[test]
    fn the_bar_is_the_jobs_average_and_paused_only_when_every_job_is() {
        let rows: [(&str, &[(f64, bool)], _); 6] = [
            ("two running jobs", &[(0.2, false), (0.8, false)], Some((0.5, false))),
            ("one of two paused", &[(0.2, true), (0.8, false)], Some((0.5, false))),
            ("every job paused", &[(0.2, true), (0.8, true)], Some((0.5, true))),
            ("one still preparing", &[(0.0, false), (0.6, false)], Some((0.3, false))),
            ("one job left", &[(0.4, true)], Some((0.4, true))),
            ("no job", &[], None),
        ];
        for (name, jobs, want) in rows {
            assert_eq!(combined(jobs), want, "{name}");
        }
    }
}
