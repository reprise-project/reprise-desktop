use repriseapp::{App as _, Event, MAIN};
use reprisekit::controls::form;
use reprisekit::textedit::keysym;

use crate::tests::{ctx, key, loaded, open, right_click, row_point};
use crate::users::tests::{full_name, sessions};
use crate::users::{self, Job, May, Route, Verb};
use crate::{Ask, Page, TaskMgr, pages};

thread_local! {
    static JOBS: std::cell::RefCell<Vec<Job>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// `may`: polkit lets this user act on others' sessions.
pub(crate) fn list_users(t: &mut TaskMgr, ctx: &mut repriseapp::Ctx, may: bool) {
    list(t, ctx, sessions(), may);
}

fn list(
    t: &mut TaskMgr,
    ctx: &mut repriseapp::Ctx,
    s: Vec<reprisebus::sessions::Session>,
    may: bool,
) {
    let rows = users::rows(s, full_name, None, None);
    let may = May { log_off: may, lock: may };
    t.users.post.post(users::Msg::Listed { rows, may });
    t.event(MAIN, Event::Wake, ctx);
}

/// A read of the sessions with no bus to ask.
fn unread(t: &mut TaskMgr, ctx: &mut repriseapp::Ctx) {
    let (post, rx) = repriseapp::Poster::channel(repriseapp::waker());
    users::spawn(post, None).send(()).unwrap();
    let got = rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    t.users.post.post(got);
    t.event(MAIN, Event::Wake, ctx);
}

fn users_mgr(ctx: &mut repriseapp::Ctx, may_manage: bool) -> TaskMgr {
    let mut t = loaded(ctx);
    t.users.own = Some("2".into());
    t.users.run_job = |job, _| JOBS.with_borrow_mut(|j| j.push(job));
    open(&mut t, ctx, Page::Users);
    list_users(&mut t, ctx, may_manage);
    t
}

fn select(t: &mut TaskMgr, ctx: &repriseapp::Ctx, id: &str) {
    let at = t.users.rows.iter().position(|r| r.session.id == id);
    t.users.list.view.selection.set_only(at);
    pages::follow_form(t, ctx);
}

fn enabled(t: &TaskMgr, id: &str) -> bool {
    match &t.form.item(id).unwrap().control {
        form::Control::Button { enabled, .. } => *enabled,
        c => panic!("{id} is a button, not {c:?}"),
    }
}

fn job(verb: Verb, id: &str, user: &str, route: Route) -> Job {
    Job { verb, id: id.into(), user: user.into(), route }
}

#[test]
fn the_buttons_follow_the_selected_session_and_polkit() {
    let mut ctx = ctx();
    let mut t = users_mgr(&mut ctx, true);
    assert!(!enabled(&t, pages::LOG_OFF), "no session selected");
    select(&mut t, &ctx, "2");
    assert!(enabled(&t, pages::LOG_OFF) && enabled(&t, pages::DISCONNECT));
    select(&mut t, &ctx, "5");
    assert!(enabled(&t, pages::LOG_OFF));
    assert!(!enabled(&t, pages::DISCONNECT), "emma's session is locked");
    list_users(&mut t, &mut ctx, false);
    pages::follow_form(&mut t, &ctx);
    assert_eq!(t.selected_session().unwrap().session.id, "5", "kept selected");
    assert!(!enabled(&t, pages::LOG_OFF), "a standard user");
    select(&mut t, &ctx, "2");
    assert!(enabled(&t, pages::LOG_OFF), "their own session");
}

#[test]
fn log_off_asks_first_and_disconnect_runs_at_once() {
    let mut ctx = ctx();
    let mut t = users_mgr(&mut ctx, true);
    select(&mut t, &ctx, "5");
    t.form_event(form::Event::Pressed(pages::LOG_OFF), &mut ctx);
    assert!(JOBS.take().is_empty(), "Log Off waits for the answer");
    let Some((_, Ask::LogOff(asked))) = t.asks.up() else {
        panic!("Log Off asks first");
    };
    let asked = asked.clone();
    assert_eq!(asked, job(Verb::LogOff, "5", "Emma Kid (emma)", Route::Logind));
    t.asks.close();
    t.answered(Ask::LogOff(asked.clone()), Some(1));
    assert!(JOBS.take().is_empty(), "No logs no one off");
    t.answered(Ask::LogOff(asked.clone()), Some(0));
    assert_eq!(JOBS.take(), std::slice::from_ref(&asked));
    pages::follow_form(&mut t, &ctx);
    assert!(!enabled(&t, pages::LOG_OFF), "a session a job is under way on takes no other");
    t.users.post.post(users::Msg::Done(asked, Ok(())));
    t.event(MAIN, Event::Wake, &mut ctx);
    assert!(t.users.busy.is_empty());

    select(&mut t, &ctx, "2");
    t.form_event(form::Event::Pressed(pages::DISCONNECT), &mut ctx);
    assert_eq!(
        JOBS.take(),
        [job(Verb::Disconnect, "2", "Sam User (user)", Route::Compositor)],
        "the own session goes to the login screen through the compositor"
    );
}

#[test]
fn a_right_click_on_a_session_offers_what_the_buttons_do() {
    let mut ctx = ctx();
    let mut t = users_mgr(&mut ctx, true);
    let row = |t: &TaskMgr, id| t.users.rows.iter().position(|r| r.session.id == id).unwrap();
    let at = row_point(&t, &ctx, row(&t, "5"));
    right_click(&mut t, &mut ctx, at);
    assert!(t.popup.is_some());
    t.event(MAIN, key(keysym::DOWN), &mut ctx);
    t.event(MAIN, key(keysym::RETURN), &mut ctx);
    assert!(matches!(t.asks.up(), Some((_, Ask::LogOff(j))) if j.id == "5"), "locked already");
    t.asks.close();

    select(&mut t, &ctx, "2");
    t.event(MAIN, key(keysym::MENU), &mut ctx);
    t.event(MAIN, key(keysym::RETURN), &mut ctx);
    assert_eq!(
        JOBS.take(),
        [job(Verb::Disconnect, "2", "Sam User (user)", Route::Compositor)],
        "by the keyboard, the first row"
    );
}

#[test]
fn a_failed_log_off_says_why_and_a_dismissed_prompt_says_nothing() {
    let mut ctx = ctx();
    let mut t = users_mgr(&mut ctx, true);
    let asked = job(Verb::LogOff, "5", "Emma Kid (emma)", Route::Logind);
    t.users.busy.insert("5".into());
    t.users.post.post(users::Msg::Done(asked.clone(), Err(None)));
    t.event(MAIN, Event::Wake, &mut ctx);
    assert!(!t.errors.is_shown(), "dismissed");
    let told = reprisebus::polkit::Told::NotAllowed;
    t.users.post.post(users::Msg::Done(asked, Err(Some(told))));
    t.event(MAIN, Event::Wake, &mut ctx);
    let text = t.errors.shown().map(|b| b.fields.text.clone()).unwrap();
    assert!(text.starts_with("Emma Kid (emma) could not be logged off."), "{text}");
}

fn log_off_asked(t: &mut TaskMgr, ctx: &mut repriseapp::Ctx, id: &str) -> (String, Job) {
    select(t, ctx, id);
    t.form_event(form::Event::Pressed(pages::LOG_OFF), ctx);
    let Some((b, Ask::LogOff(job))) = t.asks.up() else {
        panic!("Log Off asks first");
    };
    (b.fields.text.clone(), job.clone())
}

#[test]
fn log_off_wears_the_shield_for_a_standard_account_on_another_user_s_session_only() {
    let mut ctx = ctx();
    let mut t = users_mgr(&mut ctx, true);
    for (id, admin, want) in [
        ("5", false, [true, false, false]),
        ("5", true, [false; 3]),
        ("12", false, [false; 3]),
        ("2", false, [false; 3]),
    ] {
        t.admin = admin;
        log_off_asked(&mut t, &mut ctx, id);
        let (b, _) = t.asks.up().expect("asked");
        assert_eq!(b.fields.shield, want, "session {id}, admin: {admin}");
        t.asks.close();
    }
}

#[test]
fn another_user_s_session_shields_disconnect_and_log_off_for_a_standard_account() {
    let mut ctx = ctx();
    let mut t = users_mgr(&mut ctx, true);
    for (id, admin, want) in
        [("5", false, true), ("5", true, false), ("12", false, false), ("2", false, false)]
    {
        t.admin = admin;
        select(&mut t, &ctx, id);
        for button in [pages::DISCONNECT, pages::LOG_OFF] {
            let shield = t.form.item(button).unwrap().shield;
            assert_eq!(shield, want, "{button} on session {id}, admin: {admin}");
        }
    }
}

#[test]
fn the_user_s_other_session_logs_off_through_logind_and_is_named_as_theirs() {
    let mut ctx = ctx();
    let mut t = users_mgr(&mut ctx, false);
    let (text, asked) = log_off_asked(&mut t, &mut ctx, "12");
    assert_eq!(asked, job(Verb::LogOff, "12", "Sam User (user)", Route::Logind));
    assert!(text.starts_with("Logging off your session 12 ends its programs"), "{text}");
    t.asks.close();
    let (text, asked) = log_off_asked(&mut t, &mut ctx, "2");
    assert_eq!(asked.route, Route::Compositor, "the desktop's own session");
    assert!(text.starts_with("Your programs are asked to close first"), "{text}");
}

#[test]
fn a_log_off_question_goes_with_its_session() {
    let mut ctx = ctx();
    let mut t = users_mgr(&mut ctx, true);
    log_off_asked(&mut t, &mut ctx, "5");
    list_users(&mut t, &mut ctx, true);
    assert!(t.asks.up().is_some(), "still listed");
    unread(&mut t, &mut ctx);
    assert!(t.asks.up().is_some(), "a failed read says nothing of it");
    let left: Vec<_> = (sessions().into_iter()).filter(|s| s.id != "5").collect();
    list(&mut t, &mut ctx, left, true);
    assert!(t.asks.up().is_none(), "emma logged off meanwhile");
}
