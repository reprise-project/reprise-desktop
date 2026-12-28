use super::*;
use crate::pending::{Pending, PendingAction};
use crate::tests::{ready_box, test_ctx};
use repriseapp::filedlg::Driven;
use repriseapp::{App, Event, Extended, KeyInput, MAIN};
use reprisekit::controls::multiedit::MultiEdit;
use std::sync::mpsc::{Receiver, Sender};

const LONG: Duration = Duration::from_secs(30);

thread_local! {
    /// What another program does to the file of the next save once that looked at it.
    pub(super) static BEFORE_WRITE: std::cell::Cell<Option<fn(&Path)>> =
        const { std::cell::Cell::new(None) };
}

fn letter(c: &str) -> Event {
    Event::Key(KeyInput {
        sym: u32::from(c.as_bytes()[0]),
        utf8: Some(c.into()),
        mods: repriseapp::Mods::default(),
        edit: Some(reprisekit::textedit::EditKey::Insert(c.into())),
    })
}

/// "new", unsaved, over `path`, which holds "old". The next save waits on the returned sender; the
/// save worker signals the receiver after each job.
fn held_save(path: &Path) -> (Notepad, Sender<()>, Receiver<()>) {
    std::fs::write(path, "old").expect("write");
    let mut np = Notepad::new(None);
    np.path = Some(path.to_path_buf());
    np.stamp = Stamp::of(path);
    np.edit = MultiEdit::new("old");
    np.edit.mark_saved();
    np.edit.select_all();
    np.edit.paste("new");
    assert!(np.dirty());
    let (tx, woke) = std::sync::mpsc::channel();
    np.saves = Some(Worker::waking("notepad-save", move || {
        let _ = tx.send(());
    }));
    let (go, gate) = std::sync::mpsc::channel();
    np.save_gate = Some(gate);
    (np, go, woke)
}

fn landed(np: &mut Notepad, woke: &Receiver<()>) -> repriseapp::Reply {
    woke.recv_timeout(LONG).expect("the save never ended");
    np.take_saving().expect("the save landed")
}

fn box_text(np: &Notepad) -> Option<(String, Vec<String>)> {
    match np.asks.up() {
        Some((b, Ask::Saving)) => Some((b.fields.text.clone(), b.fields.buttons.clone())),
        _ => None,
    }
}

#[test]
fn a_save_past_the_wait_shows_its_box_holds_input_and_lands_on_a_wake() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    let (mut np, go, woke) = held_save(&path);
    assert!(!np.save(), "still out");
    assert_eq!(box_text(&np), Some(("Saving a.txt...".into(), vec!["Cancel".into()])));
    let mut ctx = test_ctx();
    np.event(MAIN, letter("x"), &mut ctx);
    assert_eq!(np.edit.text(), "new");
    assert!(np.dirty(), "unsaved until the write lands");
    assert!(np.take_saving().is_none());

    go.send(()).expect("release");
    landed(&mut np, &woke);
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "new");
    assert!(!np.dirty());
    assert_eq!(seen(np.stamp), seen(Stamp::of(&path)), "stamped on the job");
    assert!(np.asks.is_empty());
}

#[test]
fn a_key_as_the_wait_box_turns_into_the_overwrite_question_writes_over_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    let (mut np, go, woke) = held_save(&path);
    std::fs::write(&path, "theirs, newer").expect("write");
    np.save();
    assert!(np.saving());
    go.send(()).expect("release");
    landed(&mut np, &woke);
    let win = np.asks.win().expect("the question is up");
    let mut ctx = test_ctx();
    np.event(win, Event::Focus(true), &mut ctx);
    np.event(win, letter("y"), &mut ctx);
    assert!(matches!(np.asks.up(), Some((_, Ask::Changed(_)))));
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "theirs, newer");

    let Event::Key(y) = letter("y") else { unreachable!() };
    np.event(win, Event::KeyUp(y), &mut ctx);
    let win = ready_box(&mut np);
    np.event(win, letter("y"), &mut ctx);
    assert!(np.asks.is_empty());
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "new");
}

#[test]
fn a_write_failing_past_the_wait_keeps_the_text_unsaved_and_says_why() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    let (mut np, go, woke) = held_save(&path);
    std::fs::remove_file(&path).expect("remove");
    std::fs::create_dir(&path).expect("a folder where the file was");
    np.stamp = Stamp::of(&path);
    np.pending = Pending::waiting(PendingAction::Quit);
    np.savechanges_yes();
    go.send(()).expect("release");
    let reply = landed(&mut np, &woke);
    assert!(!reply.quit, "the action is dropped");
    assert!(np.dirty());
    let (b, ask) = np.asks.up().expect("a box is up");
    assert!(matches!(ask, Ask::Error));
    assert!(b.fields.text.contains("a.txt"), "{}", b.fields.text);
}

#[test]
fn a_save_whose_job_dies_says_why_and_lets_input_go() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    let (mut np, go, woke) = held_save(&path);
    np.save();
    assert!(np.saving());
    drop(go);
    landed(&mut np, &woke);
    assert!(!np.saving());
    assert!(matches!(np.asks.up(), Some((_, Ask::Error))));
    assert!(np.dirty());
}

#[test]
fn a_save_landing_past_the_wait_runs_the_action_waiting_on_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    let (mut np, go, woke) = held_save(&path);
    np.pending = Pending::waiting(PendingAction::Quit);
    np.savechanges_yes();
    assert!(np.pending.is_waiting());
    go.send(()).expect("release");
    assert!(landed(&mut np, &woke).quit);
}

#[test]
fn cancel_stops_a_save_that_has_not_written_and_the_next_save_writes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    let (mut np, go, woke) = held_save(&path);
    np.pending = Pending::waiting(PendingAction::Quit);
    np.savechanges_yes();
    np.answer_box(Some(0));
    assert!(!np.saving());
    assert!(!np.pending.is_waiting());
    go.send(()).expect("release");
    woke.recv_timeout(LONG).expect("the job never ended");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "old");
    let mut ctx = test_ctx();
    np.event(MAIN, Event::Wake, &mut ctx);
    assert!(np.dirty());
    np.event(MAIN, letter("x"), &mut ctx);
    assert!(np.save());
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "newx");
}

#[test]
fn save_cancel_then_dont_save_keeps_the_old_version_on_disk() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    let (mut np, go, woke) = held_save(&path);
    np.save();
    np.answer_box(Some(0));
    np.confirm_then(PendingAction::Quit);
    assert!(np.answer_box(Some(1)).quit, "Don't Save quits at once");
    go.send(()).expect("release");
    woke.recv_timeout(LONG).expect("the job never ended");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "old");
}

#[test]
fn save_as_over_another_file_then_yes_then_cancel_leaves_it_untouched() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    let (mut np, go, woke) = held_save(&path);
    let theirs = tmp.path().join("b.txt");
    std::fs::write(&theirs, "theirs").expect("write");
    let gate = np.save_gate.take();
    np.saveas_dialog();
    np.saveas_driven(Driven::Picked(theirs.clone()));
    assert!(matches!(np.asks.up(), Some((_, Ask::Overwrite(..)))));
    np.save_gate = gate;
    np.answer_box(Some(0));
    assert!(box_text(&np).is_some(), "Yes starts the write");
    np.answer_box(Some(0));
    go.send(()).expect("release");
    while !np.saves.as_ref().expect("a save worker").idle() {
        woke.recv_timeout(LONG).expect("the job never ended");
    }
    assert_eq!(std::fs::read_to_string(&theirs).expect("read"), "theirs");
    assert_eq!(np.path, Some(path));
    assert!(np.saveas.is_some());
}

#[test]
fn save_as_over_the_own_name_asks_about_each_file_that_another_program_puts_there() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    std::fs::write(&path, "old").expect("write");
    let mut np = Notepad::new(Some(path.clone()));
    np.event(MAIN, letter("x"), &mut test_ctx());
    np.saveas_dialog();
    std::fs::write(&path, "theirs").expect("write");
    np.saveas_driven(Driven::Picked(path.clone()));
    for (put, holds) in [(Some("newer"), "newer"), (None, "xold")] {
        assert!(matches!(np.asks.up(), Some((_, Ask::Overwrite(..)))));
        if let Some(text) = put {
            std::fs::write(&path, text).expect("write");
        }
        np.answer_box(Some(0));
        assert_eq!(std::fs::read_to_string(&path).expect("read"), holds);
    }
    assert!(np.saveas.is_none() && !np.dirty());
}

#[test]
fn a_quit_after_cancel_waits_hidden_for_a_write_cancel_could_not_stop() {
    // The held job stands for one already writing.
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    let (mut np, go, woke) = held_save(&path);
    np.save();
    let step = np.saving.as_ref().expect("a save out").step.clone();
    step.store(WRITING, Ordering::Release);
    np.answer_box(Some(0));
    assert!(np.still_writing());
    np.confirm_then(PendingAction::Quit);
    assert!(!np.answer_box(Some(1)).quit, "the write is still under way");
    assert!(np.hidden());
    go.send(()).expect("release");
    woke.recv_timeout(LONG).expect("the job never ended");
    let mut ctx = test_ctx();
    assert!(np.event(MAIN, Event::Wake, &mut ctx).quit);
}

#[test]
fn save_as_past_the_wait_adopts_the_name_once_it_lands() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    let (mut np, go, woke) = held_save(&path);
    let copy = tmp.path().join("b.txt");
    np.saveas_dialog();
    np.saveas_write(copy.clone(), None);
    assert!(np.saveas.is_some());
    assert_eq!(np.asks.win().and_then(|w| np.parent(w)), Some(crate::SAVEAS));
    go.send(()).expect("release");
    landed(&mut np, &woke);
    assert_eq!(std::fs::read_to_string(&copy).expect("read"), "new");
    assert_eq!(np.path, Some(copy));
    assert!(np.saveas.is_none());
    assert!(!np.dirty());
}

#[test]
fn a_file_that_another_program_saves_while_this_one_is_written_is_asked_about() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    let written = |path: &Path| std::fs::write(path, "theirs").expect("write");
    let removed = |path: &Path| std::fs::remove_file(path).expect("remove");
    type Row = (fn(&Path), Option<&'static str>);
    let rows: [Row; 2] = [(written, Some("theirs")), (removed, None)];
    for (meanwhile, left) in rows {
        std::fs::write(&path, "old").expect("write");
        let look_at = Look {
            path: path.clone(),
            unchanged: Some(Stamp::of(&path)),
            beside: None,
            rescued: None,
            into_zip: false,
            taken: false,
            bytes: Some(b"new".to_vec()),
        };
        BEFORE_WRITE.set(Some(meanwhile));
        let found = look(look_at, &Wrote::default(), &Step::default());
        assert!(matches!(found, Found::Changed(now) if now.is_some() == left.is_some()));
        assert_eq!(std::fs::read_to_string(&path).ok().as_deref(), left);
    }
}

#[test]
fn a_save_after_one_that_failed_with_its_drive_asks_only_about_another_text() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("stick/a.txt");
    let folder = path.parent().expect("the stick");
    for (left, asks) in [("new", false), ("theirs", true)] {
        std::fs::create_dir_all(folder).expect("mount");
        std::fs::write(&path, "old").expect("write");
        let (unchanged, wrote) = (Some(Stamp::of(&path)), Wrote::default());
        let save = |text: &str| {
            let look_at = Look {
                path: path.clone(),
                unchanged,
                beside: None,
                rescued: None,
                into_zip: false,
                taken: false,
                bytes: Some(text.into()),
            };
            look(look_at, &wrote, &Step::default())
        };
        BEFORE_WRITE.set(Some(|path| {
            std::fs::remove_dir_all(path.parent().expect("the stick")).expect("unplug")
        }));
        assert!(matches!(save("new"), Found::Failed(_)));
        std::fs::create_dir(folder).expect("mount");
        std::fs::write(&path, left).expect("write");
        assert_eq!(matches!(save("newer"), Found::Changed(_)), asks, "{left}");
        let holds = if asks { left } else { "newer" };
        assert_eq!(std::fs::read_to_string(&path).expect("read"), holds);
    }
}

fn seen(stamp: Option<Stamp>) -> Option<crate::Seen> {
    stamp.map(|s| s.file)
}
