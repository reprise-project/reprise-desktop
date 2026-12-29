//! Actions asked for by hand (rename, New Folder, Properties, Delete) run on a listing thread under
//! a [`Gate`]. One that has not answered within [`ACTION_DEADLINE`] gives up with an error box, and
//! its answer is dropped whenever it comes. One whose change had begun is heard whenever it
//! answers, with [`Explorer::late`] set, as the person has gone on since.
//! One that goes through a tree ([`Action::looks`]) has the deadline for each of its steps.

use crate::Explorer;
use crate::copydlg::{Progress, look_win};
use repriseapp::listjob::Job;
use repriseapp::{Ctx, Reply, WinId};
use reprisefs::deadline::{Gate, Landing};
use reprisefs::progress::Look;
use reprisefs::undo::Undoable;
use reprisekit::controls::copyprogress::Kind;

pub(crate) use reprisefs::deadline::ACTION_DEADLINE;

/// What an action does to files, which decides what its give-up says.
#[derive(Clone, Debug)]
pub(crate) struct Action {
    /// The error box's title.
    pub title: String,
    /// The work changes files after [`Gate::change`].
    pub changes: bool,
    /// The sheet that asked for it, which the error box covers ([`Explorer::message_over`]).
    pub sheet: Option<crate::dialogs::SheetId>,
    /// The work runs under its [`Look`], which its steps keep going.
    pub steps: bool,
    /// The job whose progress window is up meanwhile, and what it takes from and goes to.
    pub shows: Option<(Kind, String, String)>,
}

impl Action {
    pub(crate) fn reads(title: impl Into<String>) -> Action {
        Action { title: title.into(), changes: false, sheet: None, steps: false, shows: None }
    }

    /// One that reads as it goes through a tree, given up once its steps
    /// ([`reprisefs::progress::go_on`]) stand still.
    pub(crate) fn looks(title: impl Into<String>) -> Action {
        Action { steps: true, ..Action::reads(title) }
    }

    pub(crate) fn changes(title: impl Into<String>) -> Action {
        Action { changes: true, ..Action::reads(title) }
    }

    /// The action asked for by the sheet `sheet`.
    pub(crate) fn of(self, sheet: impl Into<Option<crate::dialogs::SheetId>>) -> Action {
        Action { sheet: sheet.into(), ..self }
    }
}

/// What an action's work changed: one undo entry for each batch, oldest first.
pub(crate) type Entries = Vec<Vec<Undoable>>;

type Take = Box<dyn FnMut(&mut Explorer, &mut Ctx) -> Option<Reply>>;

/// An action still out after the listing wait.
pub(crate) struct Acting {
    gate: Gate,
    action: Action,
    look: Look,
    pub(crate) progress: Option<Progress>,
    /// Its box said that it does not respond, and its change may still land.
    pub(crate) told: bool,
    /// Runs what follows the answer once it has come; None until then.
    take: Take,
}

impl Explorer {
    /// `then` runs with the answer of `work` now, or on the wake it lands on. Past the deadline an
    /// error box titled after the action comes up, and only the answer of a change is heard.
    pub(crate) fn act<T: Send + 'static>(
        &mut self,
        ctx: &mut Ctx,
        mut action: Action,
        work: impl FnOnce(&Gate) -> T + Send + 'static,
        then: impl FnOnce(&mut Explorer, T, &mut Ctx) -> Reply + 'static,
    ) -> Reply {
        let gate = Gate::default();
        let g = gate.clone();
        let look = Look::default();
        let work = {
            let g = gate.clone();
            move || work(&g)
        };
        let work: Box<dyn FnOnce() -> Option<T> + Send> = match (action.steps, action.changes) {
            (true, false) => Box::new(look.over(work)),
            (true, true) => Box::new(look.over_change(work)),
            (false, _) => Box::new(move || Some(work())),
        };
        let read = move || {
            if g.given_up() {
                return None;
            }
            let answer = work()?;
            (g.land() != Landing::Dropped).then_some(answer)
        };
        let job = match self.read_job(ctx, read) {
            Ok(Some(answer)) => return then(self, answer, ctx),
            Ok(None) => return Reply::none(),
            Err(job) => job,
        };
        look.give_up_after(self.action_deadline, ctx.wake.waking());
        let progress = action.shows.take().map(|(kind, from, to)| {
            crate::fileops::wake_to_show(ctx);
            Progress::new(look.meter().clone(), kind, from, to)
        });
        let take = taker(job, then);
        self.acting.push(Acting { gate, action, look, progress, told: false, take });
        Reply::none()
    }

    /// [`Explorer::act`] for `work` that also answers what Undo takes back.
    pub(crate) fn act_undoably<T: Send + 'static>(
        &mut self,
        ctx: &mut Ctx,
        action: Action,
        work: impl FnOnce(&Gate) -> (T, Entries) + Send + 'static,
        then: impl FnOnce(&mut Explorer, T, &mut Ctx) -> Reply + 'static,
    ) -> Reply {
        self.act(ctx, action, work, move |ex, (answer, entries), ctx| {
            if !entries.is_empty() {
                ex.record_undos(ctx, move |undos| {
                    entries.into_iter().for_each(|batch| undos.push_all(batch));
                });
            }
            then(ex, answer, ctx)
        })
    }

    /// The sheet that asked for what the progress window `win` shows, while it is up.
    pub(crate) fn sheet_behind(&self, win: WinId) -> Option<WinId> {
        let shown = |a: &&Acting| a.progress.as_ref().is_some_and(|p| look_win(p.kind) == win);
        let sheet = self.acting.iter().filter(shown).find_map(|a| a.action.sheet)?;
        self.sheet_up(sheet).then_some(sheet.win)
    }

    /// Something the sheet `id` asked for is still out.
    pub(crate) fn sheet_acts(&self, id: crate::dialogs::SheetId) -> bool {
        self.acting.iter().any(|a| a.action.sheet == Some(id))
    }

    /// Cancel in the progress window `win`: a look there ends unheard, and a change goes on to its
    /// next step, as its answer holds what Undo takes back.
    pub(crate) fn cancel_acting(&mut self, win: WinId) {
        self.acting.retain(|a| {
            let here = a.progress.as_ref().is_some_and(|p| look_win(p.kind) == win);
            if here {
                a.look.meter().cancel();
            }
            !here || a.action.changes
        });
    }

    /// Runs what follows each action that answered since the last wake, and gives up those past
    /// their deadline.
    pub(crate) fn take_acting(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let mut reply: Option<Reply> = None;
        let mut keep = Vec::new();
        for mut a in std::mem::take(&mut self.acting) {
            let freed = (a.progress.as_ref().map(|p| look_win(p.kind)))
                .filter(|&win| self.progress(win).is_none());
            self.late = a.told;
            let answered = (a.take)(self, ctx);
            self.late = false;
            if let Some(r) = answered {
                let job = freed.and_then(|win| self.progress_mut(win));
                if let Some((look, job)) = a.progress.zip(job)
                    && look.kind == job.kind
                {
                    job.shown = look.shown;
                }
                reply = Some(and(reply, r));
                continue;
            }
            if !a.told
                && a.look.gave_up()
                && let Some(changing) = a.gate.give_up()
            {
                log::warn!("explorer: {} gave up after {:?}", a.action.title, self.action_deadline);
                let text = reprisefs::deadline::not_responding(a.action.changes, changing);
                let r = self.message_over(a.action.sheet, &a.action.title, text, ctx);
                reply = Some(and(reply, r));
                if !changing {
                    continue;
                }
                (a.told, a.progress) = (true, None);
            }
            keep.push(a);
        }
        self.acting.extend(keep);
        reply
    }
}

fn and(reply: Option<Reply>, r: Reply) -> Reply {
    match reply {
        Some(was) => was.and(r),
        None => r,
    }
}

/// What takes `job`'s answer to `then`. A None is of an action given up, which its box ends.
fn taker<T: Send + 'static>(
    job: Job<Option<T>>,
    then: impl FnOnce(&mut Explorer, T, &mut Ctx) -> Reply + 'static,
) -> Take {
    let mut then = Some(then);
    Box::new(move |ex, ctx| {
        let answer = job.take()??;
        Some(then.take()?(ex, answer, ctx))
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::Explorer;
    use crate::acting::{Action, Entries};
    use crate::dialogs::Dialog;
    use crate::tests::{Held, folder_window, wake_until};
    use repriseapp::{Ctx, Reply};
    use reprisefs::deadline::Gate;
    use reprisefs::undo::{Label, Undoable};
    use reprisekit::textedit::TextEdit;
    use std::path::Path;
    use std::sync::{Arc, RwLock};
    use std::time::Duration;

    fn message(ex: &Explorer) -> Option<(&str, &str)> {
        match ex.dialog() {
            Some(Dialog::Message { title, text, .. }) => Some((title, text)),
            _ => None,
        }
    }

    fn rename(ex: &mut Explorer, to: &str, ctx: &mut Ctx) {
        ex.sv.selection.set_only(Some(0));
        ex.sv.edit = Some((0, TextEdit::new(to, false)));
        ex.commit_rename(ctx);
    }

    #[test]
    fn a_rename_that_answers_late_lands_on_a_later_wake() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("one.txt"), "1").expect("write");
        let (mut ctx, mut ex) = folder_window(dir.path());
        let closed = Held::reads(&mut ex);
        rename(&mut ex, "two.txt", &mut ctx);
        assert!(dir.path().join("one.txt").exists());
        assert!(ex.busy(), "a close waits for the rename");

        closed.let_go(&mut ex);
        wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
        assert!(dir.path().join("two.txt").is_file());
        assert_eq!(ex.selected_paths(), [dir.path().join("two.txt")]);
        assert!(message(&ex).is_none());
    }

    #[test]
    fn a_rename_past_its_deadline_gives_up_and_its_late_answer_renames_nothing() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("one.txt"), "1").expect("write");
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.action_deadline = Duration::from_millis(20);
        let closed = Held::reads(&mut ex);
        rename(&mut ex, "two.txt", &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| message(ex).is_some());
        assert_eq!(
            message(&ex),
            Some(("Rename", "The location is not responding. Nothing was changed."))
        );
        assert!(!ex.busy(), "a close no longer waits for it");

        closed.run_out(&mut ex);
        ex.wake(&mut ctx);
        assert!(dir.path().join("one.txt").exists());
        assert!(!dir.path().join("two.txt").exists());
    }

    /// Runs `change` for `action` past its deadline and the box that says so, until its answer
    /// raised the box `then` ends with.
    pub(crate) fn answered_late(
        ex: &mut Explorer,
        ctx: &mut Ctx,
        (action, at): (Action, &Path),
        change: impl FnOnce() -> Entries + Send + 'static,
        then: impl FnOnce(&mut Explorer, &mut Ctx) -> Reply + 'static,
    ) {
        ex.action_deadline = Duration::from_millis(20);
        ex.watch = None;
        ex.held = Some(Arc::new(RwLock::new(())));
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (changing, changed) = std::sync::mpsc::channel::<bool>();
        let at = at.to_path_buf();
        let work = move |gate: &Gate| {
            changing.send(gate.change(&at)).expect("the test waits");
            wait.recv().expect("the test lets it go");
            ((), change())
        };
        ex.act_undoably(ctx, action, work, |ex, (), ctx| {
            then(ex, ctx).and(ex.message_box("Late", "The disk is full.", ctx))
        });
        // Only a wake gives up, so the work is under way before the first wake checks the deadline.
        assert_eq!(changed.recv_timeout(crate::LIST_WAIT), Ok(true));
        wake_until(ex, ctx, |ex| message(ex).is_some());
        assert_eq!(
            message(ex).map(|m| m.1),
            Some("The location is not responding. The change may still be made once it answers.")
        );
        assert!(!ex.busy(), "a close no longer waits for it");
        ex.dismiss_up(ctx);
        ex.held = None;
        go.send(()).expect("the work waits");
        wake_until(ex, ctx, |ex| message(ex).is_some_and(|m| m.0 == "Late"));
    }

    #[test]
    fn a_change_that_answers_past_its_deadline_is_told_and_undo_takes_it_back() {
        [false, true].into_iter().for_each(late_and_undone);
    }

    fn late_and_undone(steps: bool) {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (from, to) = (dir.path().join("one.txt"), dir.path().join("two.txt"));
        std::fs::write(&from, "1").expect("write");
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.undos.push(Undoable::New(dir.path().join("older.txt"), None));
        let (was, new) = (from.clone(), to.clone());
        let change = move || {
            std::fs::rename(&was, &new).expect("rename");
            let id = reprisefs::undo::item_id(&new);
            vec![vec![Undoable::Rename { from: was, to: new, id }]]
        };
        let made = to.clone();
        let then = move |ex: &mut Explorer, ctx: &mut Ctx| {
            ex.item_made("two.txt", Ok(made), (true, Some(ex.touches)), ctx)
        };
        let action = Action { steps, ..Action::changes("Rename") };
        answered_late(&mut ex, &mut ctx, (action, dir.path()), change, then);
        wake_until(&mut ex, &mut ctx, |ex| ex.index_of(&to).is_some());
        assert!(!ex.renaming(), "no rename box takes the keys");
        assert!(ex.selected_paths().is_empty(), "the selection stays");
        ex.dismiss_up(&mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.undo == Some(Label::Rename));
        ex.run(crate::commands::Command::Undo, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.index_of(&from).is_some());
        assert!(!to.exists());
    }

    #[test]
    fn an_action_that_looks_goes_on_past_its_deadline_while_it_steps() {
        // Other tests' reads fill the listing threads, and a look that waits for one is given up.
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        let dir = tempfile::tempdir().expect("a temp dir");
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.action_deadline = Duration::from_millis(800);
        ex.held = Some(Arc::new(RwLock::new(())));
        let work = |_: &Gate| {
            for _ in 0..8 {
                std::thread::sleep(Duration::from_millis(200));
                assert!(reprisefs::progress::go_on());
            }
        };
        let action = Action::looks("Restore");
        ex.act(&mut ctx, action, work, |ex, (), ctx| ex.message_box("Restore", "done", ctx));
        assert!(ex.busy());
        wake_until(&mut ex, &mut ctx, |ex| message(ex).is_some());
        assert_eq!(message(&ex), Some(("Restore", "done")));
    }

    #[test]
    fn properties_that_answer_late_open_the_sheet_on_a_later_wake() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let file = dir.path().join("one.txt");
        std::fs::write(&file, "1").expect("write");
        let (mut ctx, mut ex) = folder_window(dir.path());
        let closed = Held::reads(&mut ex);
        ex.open_properties(&file, "one.txt", "one.txt", &mut ctx);
        assert!(ex.props.is_none());

        closed.let_go(&mut ex);
        wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
        assert_eq!(ex.props.as_ref().map(|p| p.info.path.clone()), Some(file));
    }
}
