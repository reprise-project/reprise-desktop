//! The keys of the message and question boxes.

use super::*;
use reprisefs::netshare::mount::{self, Step};
use reprisekit::controls::msgbox;
use reprisekit::textedit::keysym;

fn tab(back: bool) -> repriseapp::Event {
    repriseapp::Event::Key(repriseapp::KeyInput::pressed(
        if back { keysym::ISO_LEFT_TAB } else { keysym::TAB },
        None,
        repriseapp::Mods { shift: back, ..repriseapp::Mods::default() },
    ))
}

pub(super) fn space() -> repriseapp::Event {
    repriseapp::Event::Key(repriseapp::KeyInput::pressed(
        keysym::SPACE,
        Some(" "),
        repriseapp::Mods::default(),
    ))
}

fn left() -> repriseapp::Event {
    key_event(keysym::LEFT)
}

fn win(ex: &Explorer) -> repriseapp::WinId {
    (ex.children().into_iter())
        .map(|c| c.id)
        .find(|&id| crate::dialogs::is_dialog(id))
        .expect("a box is up")
}

/// The button the box up has the focus on, as it is drawn.
fn focused(ex: &Explorer) -> Option<&'static str> {
    let f = ex.box_form(test_ctx().size).expect("a message or question box is up");
    f.focus().map(|i| f.items[i].id)
}

fn key(ex: &mut Explorer, ev: repriseapp::Event, ctx: &mut repriseapp::Ctx) {
    let w = win(ex);
    ex.event(w, ev, ctx);
}

fn host_key_question(choices: &[&str]) -> Step {
    Step::Question(mount::Question {
        message: "The identity of box is unknown.".into(),
        choices: choices.iter().map(|c| c.to_string()).collect(),
    })
}

#[test]
fn tab_to_log_in_anyway_and_space_or_enter_presses_it() {
    for press in [space(), enter()] {
        let mut ctx = test_ctx();
        let (mut ex, tx) = crate::shares::tests::connecting("sftp://box/", &mut ctx);
        tx.send(host_key_question(&["Log In Anyway", "Cancel Login"])).expect("the step");
        ex.poll_connection(&mut ctx);
        assert_eq!(focused(&ex), Some(msgbox::button_id(1)), "opens on Cancel Login");
        key(&mut ex, tab(false), &mut ctx);
        assert_eq!(focused(&ex), Some(msgbox::button_id(0)), "Tab moves to Log In Anyway");
        key(&mut ex, press, &mut ctx);
        assert!(
            ex.connecting_up(),
            "the question is answered and Connect to Server is back, connecting"
        );
    }
}

#[test]
fn a_three_button_question_keeps_the_focus_its_keys_move_and_escape_cancels() {
    let mut ctx = test_ctx();
    let (mut ex, tx) = crate::shares::tests::connecting("sftp://box/", &mut ctx);
    tx.send(host_key_question(&["Yes", "No", "Cancel"])).expect("the step");
    ex.poll_connection(&mut ctx);
    assert_eq!(focused(&ex), Some(msgbox::button_id(2)), "opens on Cancel");
    key(&mut ex, tab(true), &mut ctx);
    assert_eq!(focused(&ex), Some(msgbox::button_id(1)), "Shift+Tab: No");
    key(&mut ex, left(), &mut ctx);
    assert_eq!(focused(&ex), Some(msgbox::button_id(0)), "Left: Yes");
    key(&mut ex, right(), &mut ctx);
    assert_eq!(focused(&ex), Some(msgbox::button_id(1)), "Right: No");
    key(&mut ex, key_event_escape(), &mut ctx);
    assert!(ex.dialog().is_none() && ex.connection.is_none());
}

#[test]
fn a_new_question_opens_on_its_default_whatever_the_last_was_left_on() {
    let mut ctx = test_ctx();
    let (mut ex, tx) = crate::shares::tests::connecting("sftp://box/", &mut ctx);
    let two = ["Log In Anyway", "Cancel Login"];
    tx.send(host_key_question(&two)).expect("the step");
    ex.poll_connection(&mut ctx);
    key(&mut ex, tab(false), &mut ctx);
    assert_eq!(focused(&ex), Some(msgbox::button_id(0)));

    tx.send(host_key_question(&two)).expect("the step");
    ex.poll_connection(&mut ctx);
    assert_eq!(
        focused(&ex),
        Some(msgbox::button_id(1)),
        "a question in place of an unanswered one opens on Cancel Login"
    );

    key(&mut ex, tab(false), &mut ctx);
    key(&mut ex, enter(), &mut ctx);
    assert!(ex.connecting_up(), "answered");
    tx.send(host_key_question(&two)).expect("the step");
    ex.poll_connection(&mut ctx);
    assert_eq!(focused(&ex), Some(msgbox::button_id(1)), "the next question opens on Cancel Login");
}

#[test]
fn a_message_box_keeps_its_one_button_through_tab_and_space_closes_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.message_box("Explorer", "first", &mut ctx);
    ex.message_box("Explorer", "second", &mut ctx);
    key(&mut ex, tab(false), &mut ctx);
    assert_eq!(focused(&ex), Some(msgbox::OK));
    key(&mut ex, space(), &mut ctx);
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { text, .. }) if text == "second"),
        "Space closes the first box and the second comes up"
    );
    assert_eq!(focused(&ex), Some(msgbox::OK));
}

#[test]
fn the_replace_prompt_keeps_the_focus_and_the_next_clash_opens_on_yes() {
    use reprisekit::controls::replacebox;
    let mut ctx = test_ctx();
    let (_t, dest, mut ex) = super::replace::paste_onto_taken_names(&mut ctx);
    let yes = focused(&ex);
    for _ in 0..2 {
        key(&mut ex, tab(false), &mut ctx);
    }
    assert_eq!(focused(&ex), Some(replacebox::NO), "Tab twice: Skip");
    key(&mut ex, space(), &mut ctx);
    assert_eq!(asked(&ex), Some(("Confirm File Replace".to_string(), "b.txt".to_string())));
    assert_eq!(focused(&ex), yes);
    for _ in 0..2 {
        key(&mut ex, right(), &mut ctx);
    }
    key(&mut ex, enter(), &mut ctx);
    assert!(
        matches!(asked(&ex), Some((_, name)) if name == "Reports"),
        "Skip on b.txt asks about Reports"
    );
    ex.event(win(&ex), alt('s'), &mut ctx);
    ex.finish_puts(&mut ctx);
    for name in ["a.txt", "b.txt"] {
        assert_eq!(
            std::fs::read_to_string(dest.join(name)).expect("read"),
            "old",
            "Skip keeps {name}"
        );
    }
}

#[test]
fn a_replace_prompt_takes_no_key_or_press_until_the_typing_stopped_for_its_wait() {
    use reprisekit::controls::form::CONSENT_ARM;
    let mut ctx = test_ctx();
    let (_t, _dest, mut ex) = super::replace::paste_onto_taken_names(&mut ctx);
    let (w, up) = (win(&ex), std::time::Instant::now());
    let typed = |c: &str| {
        let sym = c.chars().next().expect("a letter") as u32;
        repriseapp::Event::Key(repriseapp::KeyInput::pressed(sym, Some(c), Default::default()))
    };
    ex.box_holds_back(w, &repriseapp::Event::Focus(true), up);
    let mut now = up;
    for ev in [typed("m"), typed("y"), space(), enter()] {
        now += CONSENT_ARM * 2 / 3;
        assert!(ex.box_holds_back(w, &ev, now), "{ev:?}");
        assert!(!ex.box_holds_back(crate::MAIN, &ev, now), "the folder window's keys");
    }
    assert!(ex.box_holds_back(w, &pointer_press((5, 5)), now + CONSENT_ARM / 2));
    assert!(ex.box_holds_back(w, &enter(), now + CONSENT_ARM), "a repeat of the held key");
    assert!(!ex.box_holds_back(w, &typed("y"), now + CONSENT_ARM * 2));

    ex.event(w, alt('s'), &mut ctx);
    let next = win(&ex);
    ex.box_holds_back(next, &repriseapp::Event::Focus(true), now);
    assert!(ex.box_holds_back(next, &typed("y"), now), "the next clash waits too");

    let dir = tempfile::tempdir().expect("a temp dir");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.message_box("Explorer", "a command's", &mut ctx);
    let w = win(&ex);
    ex.box_holds_back(w, &repriseapp::Event::Focus(true), up);
    assert!(!ex.box_holds_back(w, &enter(), up), "a command's box answers at once");
}

#[test]
fn a_failed_items_box_keeps_the_focus_its_arrows_move() {
    use reprisekit::controls::dlgtemplate::BUTTON_IDS;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let meter = std::sync::Arc::new(reprisefs::progress::Meter::default());
    let job = reprisefs::progress::Asked::new(meter);
    ex.ask_failed(job, "Error Copying File or Folder", "x".into(), &mut ctx);
    assert_eq!(focused(&ex), Some(BUTTON_IDS[0]), "opens on Skip");
    for _ in 0..3 {
        key(&mut ex, right(), &mut ctx);
    }
    assert_eq!(focused(&ex), Some(BUTTON_IDS[3]), "Right three times: Cancel");
    key(&mut ex, space(), &mut ctx);
    assert!(!ex.holds_a_job(), "Cancel answers the box");
}

#[test]
fn a_button_held_in_a_box_that_closes_does_not_answer_the_next() {
    let (mut ctx, mut ex) = crate::tests::window_at(test_ctx(), Place::Computer);
    ex.message_box("First", "first", &mut ctx);
    ex.message_box("Second", "second", &mut ctx);
    let f = ex.box_form(ctx.size).expect("the first box's form");
    let r = f.item(msgbox::OK).expect("OK").rect;
    let ok = (r.x + r.width / 2, r.y + r.height / 2);

    let first = win(&ex);
    ex.event(first, pointer_press(ok), &mut ctx);
    ex.event(first, key_event_escape(), &mut ctx);
    let title = |ex: &Explorer| match ex.dialog() {
        Some(Dialog::Message { title, .. }) => Some(title.clone()),
        _ => None,
    };
    assert_eq!(title(&ex).as_deref(), Some("Second"), "Escape closes the first box");
    let second = win(&ex);
    ex.event(second, pointer_release(ok), &mut ctx);
    assert_eq!(title(&ex).as_deref(), Some("Second"));
}

#[test]
fn the_question_about_a_long_path_keeps_its_buttons_in_the_room_its_window_hears() {
    const ROOM: i32 = 200;
    let t = tempfile::tempdir().unwrap();
    let (mut ctx, mut ex) = folder_window(t.path());
    let asked = reprisefs::progress::Asked::new(Default::default());
    let text = format!("Cannot copy {}: it is gone.", "a long name/".repeat(200));
    let _ = ex.ask_failed(asked, "Error Copying File or Folder", text, &mut ctx);
    let height = |ex: &Explorer| ex.children().last().expect("the box").size.1;
    assert!(height(&ex) > ROOM);
    repriseapp::set_dialog_room(Some((0, ROOM)));
    assert!(height(&ex) <= ROOM, "{}", height(&ex));
    let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the question");
    };
    let lay = c.layout(&ctx.text, ex.forms.fonts.size_px, ex.forms.text, 0);
    assert_eq!(lay.buttons.len(), 4);
    assert!(lay.buttons.iter().all(|b| b.bottom() <= ROOM), "{lay:?}");
    repriseapp::set_dialog_room(None);
    let last = lay.lines.last().unwrap();
    assert!(last.1.ends_with("it is gone."), "{last:?}");
}

#[test]
fn the_box_at_a_jobs_end_fits_the_room_with_every_reason_and_ctrl_c_copies_every_name() {
    const ROOM: i32 = 500;
    let t = tempfile::tempdir().unwrap();
    let (mut ctx, mut ex) = folder_window(t.path());
    let mut told = reprisefs::ops::Told::default();
    let why = |n| ["Access is denied.", "It is gone."][usize::from(n >= 90)];
    for n in 0..100 {
        let (op, name) = (reprisefs::ops::DropOp::Copy, format!("file {n}"));
        let reason = reprisefs::ops::Reason::Put(op, why(n).into());
        told.failed(op.failure(&name, &std::io::Error::other(why(n)).into()), &name, reason);
    }
    let (title, text) = told.into_box().expect("a box");
    ex.warning_over(None, &title, text, &mut ctx);
    let height = |ex: &Explorer| ex.children().last().expect("the box").size.1;
    assert!(height(&ex) > ROOM, "64 lines and a count");
    repriseapp::set_dialog_room(Some((0, ROOM)));
    assert!(height(&ex) <= ROOM, "{}", height(&ex));
    let f = ex.box_form(ctx.size).expect("the box");
    let ok = f.rect(msgbox::OK).expect("OK");
    assert!(ok.bottom() <= height(&ex), "{ok:?}");
    let lines = f.lines("text").unwrap();
    let at = |line: &str| lines.iter().position(|l| l == line).expect(line);
    let (denied, gone) =
        (at("Cannot copy 90 items: Access is denied."), at("Cannot copy 10 items: It is gone."));
    let (count, names) = lines[denied + 1..gone - 1].split_last().unwrap();
    assert!(names.iter().all(|n| n.starts_with("file ")), "{lines:?}");
    assert_eq!(count, &format!("and {} more items", 90 - names.len()));
    assert_eq!(lines.len(), gone + 11, "the shorter list is whole");
    repriseapp::set_dialog_room(None);

    let ctrl_c = repriseapp::Event::Key(repriseapp::KeyInput::pressed(
        u32::from(b'c'),
        None,
        repriseapp::Mods::CTRL,
    ));
    let reply = ex.event(ex.dialog_win(), ctrl_c, &mut ctx);
    let copied = reply.copy.expect("the list");
    for n in 0..100 {
        let name = format!("file {n}");
        assert!(copied.lines().any(|l| l == name), "{name} in {copied}");
    }
    assert!(ex.dialog().is_some());
}
