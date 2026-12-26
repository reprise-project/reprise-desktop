//! The viewer's side of the renderer against stand-ins that misbehave.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::client::{Deadlines, OpenError, PageError, Program, Session};
use crate::proto::{self, Ask, Entry, Opened, Password, Reply, Request};
use crate::render::{Args, Limits};
use crate::turn::Turn;
use crate::worker::{Got, Job, Msg, Worker};

const QUICK: Deadlines =
    Deadlines { open: Duration::from_secs(2), page: Duration::from_millis(500) };

fn args() -> Args {
    Args { limits: Limits { file: 1 << 20, cpu_seconds: 60 }, faces: Vec::new() }
}

fn replying(reply: &[u8], dir: &tempfile::TempDir) -> Program {
    scripted(&[reply], "exec sleep 30", dir)
}

/// A renderer that adds its pid to `dir`'s `starts`, writes the reply of its start
/// (`replies[n]`, the last one past the end), then runs `then`.
fn scripted(replies: &[&[u8]], then: &str, dir: &tempfile::TempDir) -> Program {
    let d = dir.path().display();
    for (i, r) in replies.iter().enumerate() {
        std::fs::write(dir.path().join(format!("reply{}", i + 1)), r).unwrap();
    }
    let last = replies.len();
    let script = format!(
        "echo $$ >> '{d}/starts'; n=$(wc -l < '{d}/starts'); [ $n -gt {last} ] && n={last}; \
         cat \"{d}/reply$n\"; {then}"
    );
    Program {
        path: "/bin/sh".into(),
        arg0: "sh".into(),
        lead: vec!["-c".into(), script.into(), "sh".into()],
    }
}

/// `then` once the renderer of a 4-byte file with no password has read its first ask: ending
/// sooner breaks the pipe the ask goes to.
fn on_ask(then: &str) -> String {
    let hello = proto::hello(&Password::default()).len();
    let read = hello + 4 + proto::frame(&Request::Draw(ASK)).len();
    format!("head -c {read} >/dev/null; {then}")
}

fn starts(dir: &tempfile::TempDir) -> usize {
    let read = std::fs::read_to_string(dir.path().join("starts"));
    read.map_or(0, |s| s.lines().count())
}

fn opened_reply() -> Vec<u8> {
    opened_of(1)
}

fn opened_of(n: usize) -> Vec<u8> {
    let doc = Opened {
        pages: vec![(612.0, 792.0); n],
        outline: vec![Entry { depth: 0, title: "One".into(), page: Some(0) }],
    };
    proto::frame(&Reply::Opened(doc))
}

const ASK: Ask = Ask { page: 0, scale: 1.0, rect: [0, 0, 2, 1], turn: Turn::UP };

#[test]
fn a_renderer_that_never_answers_or_never_reads_is_killed_at_the_deadline() {
    let dir = tempfile::tempdir().unwrap();
    for file in [b"%PDF".to_vec(), vec![0; 8 << 20]] {
        let started = Instant::now();
        let got = Session::open(&replying(b"", &dir), &args(), &file, QUICK);
        let Err(OpenError::Lost(why)) = got else { panic!("lost") };
        assert!(why.contains("past its time"), "{why}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}

#[test]
fn a_hostile_opened_reply_ends_the_renderer() {
    let dir = tempfile::tempdir().unwrap();
    let reply = opened_of(proto::MAX_PAGES as usize + 1);
    let got = Session::open(&replying(&reply, &dir), &args(), b"%PDF", QUICK);
    let Err(OpenError::Lost(why)) = got else { panic!("lost") };
    assert!(why.contains("page count past its cap"), "{why}");
}

#[test]
fn a_picture_of_another_size_ends_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut reply = opened_reply();
    proto::write_picture(&mut reply, 1, 1, [0]).unwrap();
    let mut s = Session::open(&replying(&reply, &dir), &args(), b"%PDF", QUICK).unwrap();
    assert_eq!(s.doc.outline[0].title, "One");
    let Err(PageError::Lost(why)) = s.render(&ASK) else { panic!("lost") };
    assert!(why.contains("size past its cap"), "{why}");
    assert!(matches!(s.render(&ASK), Err(PageError::Lost(_))), "and stays over");
}

#[test]
fn a_page_past_its_deadline_ends_the_session_and_a_failed_one_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let mut reply = opened_reply();
    proto::write_failed(&mut reply, "no").unwrap();
    let mut s = Session::open(&replying(&reply, &dir), &args(), b"%PDF", QUICK).unwrap();
    assert_eq!(s.render(&ASK), Err(PageError::Failed("no".into())));
    let Err(PageError::Lost(why)) = s.render(&ASK) else { panic!("lost") };
    assert!(why.contains("past its time"), "{why}");
}

#[test]
fn a_renderer_that_cannot_start_says_so() {
    let p = Program {
        path: "/nonexistent/reprise-docview".into(),
        arg0: "reprise-docview".into(),
        lead: Vec::new(),
    };
    let Err(OpenError::Lost(why)) = Session::open(&p, &args(), b"", QUICK) else { panic!("lost") };
    assert!(why.starts_with("cannot start"), "{why}");
}

fn picture() -> Vec<u8> {
    let mut b = Vec::new();
    proto::write_picture(&mut b, 2, 1, [7, 7]).unwrap();
    b
}

#[test]
fn print_preview_then_print_on_another_thread_draws_every_page() {
    use repriseapp::print::Doc;
    let dir = tempfile::tempdir().unwrap();
    let mut reply = opened_of(2);
    reply.extend(picture());
    reply.extend(picture());
    let program = replying(&reply, &dir);
    let Doc::Pages { draw, .. } = crate::print::doc(
        program,
        QUICK,
        Arc::new(vec![0; 4]),
        Password::default(),
        vec![(2.0, 1.0); 2],
    ) else {
        panic!("pages")
    };
    let preview = draw.clone();
    let shown = std::thread::spawn(move || preview(0, (2, 1)).is_some());
    assert!(shown.join().unwrap(), "the preview's page");
    let printed = std::thread::spawn(move || [0, 1].map(|i| draw(i, (2, 1)).is_some()));
    assert_eq!(printed.join().unwrap(), [true, true], "the printed pages");
    assert_eq!(starts(&dir), 2, "a renderer for each thread");
}

#[test]
fn a_stop_ends_an_open_under_way() {
    let dir = tempfile::tempdir().unwrap();
    let slow = Deadlines { open: Duration::from_secs(30), ..QUICK };
    let stop = Arc::new(AtomicBool::new(false));
    let later = stop.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        later.store(true, Ordering::Relaxed);
    });
    let started = Instant::now();
    let got = Session::open_unless(
        &replying(b"", &dir),
        &args(),
        b"%PDF",
        &Password::default(),
        slow,
        &stop,
    );
    let Err(OpenError::Lost(why)) = got else { panic!("lost") };
    assert_eq!(why, "stopped");
    assert!(started.elapsed() < Duration::from_secs(5));
}

fn prints_first_page(program: Program) -> bool {
    use repriseapp::print::Doc;
    let Doc::Pages { draw, .. } = crate::print::doc(
        program,
        QUICK,
        Arc::new(vec![0; 4]),
        Password::default(),
        vec![(2.0, 1.0); 2],
    ) else {
        panic!("pages")
    };
    draw(0, (2, 1)).is_some()
}

#[test]
fn print_starts_a_spent_renderer_again_and_not_one_its_page_brought_down() {
    let dir = tempfile::tempdir().unwrap();
    let program = scripted(&[&opened_of(2)], &on_ask("exit 0"), &dir);
    assert!(!prints_first_page(program));
    assert_eq!(starts(&dir), 1, "the page's own crash is not retried");

    let dir = tempfile::tempdir().unwrap();
    let mut reply = opened_of(2);
    reply.extend(picture());
    let spent = "[ $n = 1 ] && prlimit --core=1 --pid $$ && kill -XCPU $$; exec sleep 30";
    assert!(prints_first_page(scripted(&[&opened_of(2), &reply], spent, &dir)));
    assert_eq!(starts(&dir), 2);
}

fn opening(program: Program, deadlines: Deadlines, path: PathBuf) -> Worker {
    Worker::open(program, deadlines, path, Password::default(), repriseapp::waker())
}

fn opened(w: &Worker) -> Result<Opened, OpenError> {
    match w.msgs.recv_timeout(Duration::from_secs(5)) {
        Ok(Msg::Opened(doc)) => doc.map(|(doc, _)| doc),
        _ => panic!("opened"),
    }
}

/// A 4-byte file, opened.
fn worker_on(program: Program, deadlines: Deadlines, dir: &tempfile::TempDir) -> Worker {
    let file = dir.path().join("doc.pdf");
    std::fs::write(&file, b"%PDF").unwrap();
    let w = opening(program, deadlines, file);
    opened(&w).unwrap();
    w
}

fn next_drawn(w: &Worker) -> (u64, Job, Result<Vec<u32>, PageError>) {
    match w.msgs.recv_timeout(Duration::from_secs(5)) {
        Ok(Msg::Drawn { seq, job, got }) => (
            seq,
            job,
            got.map(|g| match g {
                Got::Pixels(px) => px,
                Got::Glyphs(_) => panic!("a picture"),
            }),
        ),
        _ => panic!("drawn"),
    }
}

fn want(page: u32) -> Job {
    Job::Draw(Ask { page, ..ASK })
}

#[test]
fn the_worker_starts_a_lost_renderer_again_for_the_next_picture() {
    let dir = tempfile::tempdir().unwrap();
    let mut reply = opened_reply();
    reply.extend(picture());
    let w = worker_on(scripted(&[&reply], &on_ask("exit 0"), &dir), QUICK, &dir);
    w.want(vec![want(1), want(2), want(3)], 0);
    assert_eq!(next_drawn(&w).2, Ok(vec![7, 7]));
    let (_, job, lost) = next_drawn(&w);
    assert!(matches!(lost, Err(PageError::Lost(_))), "{job:?}: {lost:?}");
    assert_eq!(next_drawn(&w).2, Ok(vec![7, 7]), "through a new renderer");
    assert_eq!(starts(&dir), 2);
}

#[test]
fn a_renderer_out_of_cpu_time_is_started_again_for_the_same_picture() {
    let dir = tempfile::tempdir().unwrap();
    let mut both = opened_reply();
    both.extend(picture());
    // RLIMIT_CORE 1 skips the core dump, as the renderer's PR_SET_DUMPABLE 0 does: a dump to a
    // core_pattern pipe holds stdout open, past the page deadline under load.
    let program = scripted(
        &[&opened_reply(), &both],
        "[ $n = 1 ] && prlimit --core=1 --pid $$ && kill -XCPU $$; exec sleep 30",
        &dir,
    );
    let w = worker_on(program, QUICK, &dir);
    w.want(vec![want(1)], 0);
    assert_eq!(next_drawn(&w), (1, want(1), Ok(vec![7, 7])));
    assert_eq!(starts(&dir), 2);
}

#[test]
fn a_picture_posted_and_not_yet_seen_is_not_asked_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut reply = opened_reply();
    for _ in 0..3 {
        reply.extend(picture());
    }
    let w = worker_on(replying(&reply, &dir), QUICK, &dir);
    w.want(vec![want(1)], 0);
    let (seq, job, _) = next_drawn(&w);
    w.want(vec![want(1), want(2)], 0);
    assert_eq!(next_drawn(&w).1, want(2), "1 is posted and not seen yet");
    w.want(vec![want(1)], seq);
    assert_eq!(next_drawn(&w).1, job, "once seen, a list that wants it asks again");
}

#[test]
fn a_dropped_worker_ends_its_renderer_during_an_open_and_a_picture() {
    use reprisebus::testbus::until;
    let hour = Duration::from_secs(3600);
    let far = Deadlines { open: hour, page: hour };
    for (reply, begun) in [(Vec::new(), "starts"), (opened_reply(), "asked")] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("doc.pdf");
        std::fs::write(&file, b"%PDF").unwrap();
        let asked = format!("echo > '{}/asked'; exec sleep 3600", dir.path().display());
        let w = opening(scripted(&[&reply], &on_ask(&asked), &dir), far, file);
        if begun == "asked" {
            opened(&w).unwrap();
            w.want(vec![want(1)], 0);
        }
        let read = |file: &str| std::fs::read_to_string(dir.path().join(file)).unwrap_or_default();
        until(begun, || read(begun).ends_with('\n'));
        let renderer = format!("/proc/{}", read("starts").trim());
        drop(w);
        until("the renderer ends", || !std::path::Path::new(&renderer).exists());
    }
}

#[test]
fn a_file_that_cannot_be_read_says_why_without_a_renderer() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("fifo.pdf");
    let path = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: a valid C string.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    let zero = dir.path().join("zero.pdf");
    std::os::unix::fs::symlink("/dev/zero", &zero).unwrap();
    use std::os::unix::fs::PermissionsExt;
    let locked = dir.path().join("locked.pdf");
    let huge = dir.path().join("huge.pdf");
    std::fs::File::create(&huge).unwrap().set_len(crate::worker::MAX_FILE + 1).unwrap();
    std::fs::write(&locked, "%PDF").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let gone = std::io::Error::from_raw_os_error(libc::ENOENT).to_string();
    for (path, why) in [
        (dir.path().join("gone.pdf"), OpenError::NotFound(gone)),
        (fifo, OpenError::NotAFile),
        (zero, OpenError::NotAFile),
        (dir.path().to_path_buf(), OpenError::NotAFile),
        (huge, OpenError::TooLarge),
        (locked, OpenError::Unread("Access is denied".into())),
    ] {
        let w = opening(replying(&opened_reply(), &dir), QUICK, path.clone());
        assert_eq!(opened(&w), Err(why), "{}", path.display());
    }
    assert_eq!(starts(&dir), 0, "no renderer started");
}

#[test]
fn a_picture_wanted_again_during_a_stop_is_drawn() {
    let dir = tempfile::tempdir().unwrap();
    // The first renderer hangs on every ask, and only a stop ends a picture.
    let slow = Deadlines { open: Duration::from_secs(5), page: Duration::from_secs(30) };
    let mut drawing = opened_reply();
    for _ in 0..3 {
        drawing.extend(picture());
    }
    let asked = dir.path().join("asked");
    let then = on_ask(&format!("touch '{}'; exec sleep 30", asked.display()));
    let program = scripted(&[&opened_reply(), &drawing], &then, &dir);
    let w = worker_on(program, slow, &dir);
    w.want(vec![want(1)], 0);
    reprisebus::testbus::until("the renderer reads its first ask", || asked.exists());
    w.want(vec![want(2)], 0);
    w.want(vec![want(1)], 0);
    let (_, job, px) = next_drawn(&w);
    assert_eq!((job, px), (want(1), Ok(vec![7, 7])), "1 is drawn after its stop");
}
