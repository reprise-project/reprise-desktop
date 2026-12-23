//! The viewer's side of the renderer against stand-ins that misbehave.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crate::client::{Deadlines, OpenError, PageError, Program, Session};
use crate::proto::{self, Ask, Entry, Opened, Password};
use crate::render::{Args, Limits};
use crate::turn::Turn;
use crate::worker::{Got, Job, Msg, Want, Worker};

const QUICK: Deadlines = Deadlines {
    open: Duration::from_secs(2),
    page: Duration::from_millis(500),
};

fn args() -> Args {
    Args {
        limits: Limits {
            file: 1 << 20,
            cpu_seconds: 60,
        },
        faces: Vec::new(),
    }
}

/// A renderer that writes `reply` whatever it is asked, then hangs.
fn replying(reply: &[u8], dir: &tempfile::TempDir) -> Program {
    scripted(&[reply], "exec sleep 30", dir)
}

/// A renderer that counts its starts in `dir`'s `starts`, writes the reply of its start
/// (`replies[n]`, the last one past the end), then runs `then`.
fn scripted(replies: &[&[u8]], then: &str, dir: &tempfile::TempDir) -> Program {
    let d = dir.path().display();
    for (i, r) in replies.iter().enumerate() {
        std::fs::write(dir.path().join(format!("reply{}", i + 1)), r).unwrap();
    }
    let last = replies.len();
    let script = format!(
        "echo >> '{d}/starts'; n=$(wc -l < '{d}/starts'); [ $n -gt {last} ] && n={last}; \
         cat \"{d}/reply$n\"; {then}"
    );
    Program {
        path: "/bin/sh".into(),
        arg0: "sh".into(),
        lead: vec!["-c".into(), script.into(), "sh".into()],
    }
}

/// Ends a renderer of a 4-byte file with no password once it has read its first ask: ending
/// sooner breaks the pipe the ask goes to.
fn exits_on_ask() -> String {
    let hello = proto::hello(4, &Password::default()).len();
    let read = hello + 4 + ASK.to_bytes().len();
    format!("head -c {read} >/dev/null; exit 0")
}

fn starts(dir: &tempfile::TempDir) -> usize {
    let read = std::fs::read_to_string(dir.path().join("starts"));
    read.map_or(0, |s| s.lines().count())
}

fn opened_reply() -> Vec<u8> {
    opened_of(1)
}

/// An opened reply of `n` pages, Letter size.
fn opened_of(n: usize) -> Vec<u8> {
    let doc = Opened {
        pages: vec![(612.0, 792.0); n],
        outline: vec![Entry {
            depth: 0,
            title: "One".into(),
            page: Some(0),
        }],
    };
    let mut b = Vec::new();
    proto::write_opened(&mut b, &doc).unwrap();
    b
}

const ASK: Ask = Ask {
    page: 0,
    scale: 1.0,
    rect: [0, 0, 2, 1],
    turn: Turn::UP,
};

#[test]
fn a_renderer_that_never_answers_or_never_reads_is_killed_at_the_deadline() {
    let dir = tempfile::tempdir().unwrap();
    for file in [b"%PDF".to_vec(), vec![0; 8 << 20]] {
        let started = Instant::now();
        let got = Session::open(&replying(b"", &dir), &args(), &file, QUICK);
        let Err(OpenError::Lost(why)) = got else {
            panic!("lost")
        };
        assert!(why.contains("past its time"), "{why}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}

#[test]
fn a_hostile_opened_reply_ends_the_renderer() {
    let dir = tempfile::tempdir().unwrap();
    let mut reply = opened_reply();
    reply[1..5].copy_from_slice(&(proto::MAX_PAGES + 1).to_le_bytes());
    let got = Session::open(&replying(&reply, &dir), &args(), b"%PDF", QUICK);
    let Err(OpenError::Lost(why)) = got else {
        panic!("lost")
    };
    assert!(why.contains("page count past its cap"), "{why}");
}

#[test]
fn a_picture_of_another_size_ends_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut reply = opened_reply();
    proto::write_picture(&mut reply, 1, 1, [0]).unwrap();
    let mut s = Session::open(&replying(&reply, &dir), &args(), b"%PDF", QUICK).unwrap();
    assert_eq!(s.doc.outline[0].title, "One");
    let Err(PageError::Lost(why)) = s.render(&ASK) else {
        panic!("lost")
    };
    assert!(why.contains("size past its cap"), "{why}");
    assert!(
        matches!(s.render(&ASK), Err(PageError::Lost(_))),
        "and stays over"
    );
}

#[test]
fn a_page_past_its_deadline_ends_the_session_and_a_failed_one_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let mut reply = opened_reply();
    proto::write_failed(&mut reply, "no").unwrap();
    let mut s = Session::open(&replying(&reply, &dir), &args(), b"%PDF", QUICK).unwrap();
    assert_eq!(s.render(&ASK), Err(PageError::Failed("no".into())));
    let Err(PageError::Lost(why)) = s.render(&ASK) else {
        panic!("lost")
    };
    assert!(why.contains("past its time"), "{why}");
}

#[test]
fn a_renderer_that_cannot_start_says_so() {
    let p = Program {
        path: "/nonexistent/reprise-docview".into(),
        arg0: "reprise-docview".into(),
        lead: Vec::new(),
    };
    let Err(OpenError::Lost(why)) = Session::open(&p, &args(), b"", QUICK) else {
        panic!("lost")
    };
    assert!(why.starts_with("cannot start"), "{why}");
}

/// A picture of [`ASK`]'s size.
fn picture() -> Vec<u8> {
    let mut b = Vec::new();
    proto::write_picture(&mut b, 2, 1, [7, 7]).unwrap();
    b
}

#[test]
fn print_preview_then_print_on_another_thread_draws_every_page() {
    use repriseapp::print::Doc;
    let dir = tempfile::tempdir().unwrap();
    let doc = Opened {
        pages: vec![(2.0, 1.0); 2],
        outline: Vec::new(),
    };
    let mut reply = Vec::new();
    proto::write_opened(&mut reply, &doc).unwrap();
    reply.extend(picture());
    reply.extend(picture());
    let program = replying(&reply, &dir);
    let Doc::Pages { draw, .. } = crate::print::doc(
        program,
        QUICK,
        Arc::new(vec![0; 4]),
        Password::default(),
        doc.pages,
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
    let slow = Deadlines {
        open: Duration::from_secs(30),
        ..QUICK
    };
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
    let Err(OpenError::Lost(why)) = got else {
        panic!("lost")
    };
    assert_eq!(why, "stopped");
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// A two-page print job of [`ASK`]-sized pages on `program`; whether page 1 printed.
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
    let program = scripted(&[&opened_of(2)], &exits_on_ask(), &dir);
    assert!(!prints_first_page(program));
    assert_eq!(starts(&dir), 1, "the page's own crash is not retried");

    let dir = tempfile::tempdir().unwrap();
    let mut reply = opened_of(2);
    reply.extend(picture());
    let spent = "[ $n = 1 ] && prlimit --core=1 --pid $$ && kill -XCPU $$; exec sleep 30";
    assert!(prints_first_page(scripted(
        &[&opened_of(2), &reply],
        spent,
        &dir
    )));
    assert_eq!(starts(&dir), 2);
}

/// A worker on a stand-in renderer, `doc.pdf` opened as document 1.
fn worker_on(program: Program, dir: &tempfile::TempDir) -> (Worker<u32>, Receiver<Msg<u32>>) {
    worker_within(QUICK, program, dir)
}

fn worker_within(
    deadlines: Deadlines,
    program: Program,
    dir: &tempfile::TempDir,
) -> (Worker<u32>, Receiver<Msg<u32>>) {
    let (post, rx) = repriseapp::Poster::channel(repriseapp::Waker::noop());
    let w = Worker::spawn(program, deadlines, post);
    let file = dir.path().join("doc.pdf");
    std::fs::write(&file, b"%PDF").unwrap();
    w.open(1, file);
    let Ok(Msg::Opened { doc, .. }) = rx.recv_timeout(Duration::from_secs(5)) else {
        panic!("opened")
    };
    assert!(doc.is_ok(), "{doc:?}");
    w.took(1);
    (w, rx)
}

/// The next picture the worker posts: its key and whether it drew.
fn next_drawn(rx: &Receiver<Msg<u32>>) -> (u64, u32, Result<Vec<u32>, PageError>) {
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Msg::Drawn { seq, key, got, .. }) => (
            seq,
            key,
            got.map(|g| match g {
                Got::Pixels(px) => px,
                Got::Glyphs(_) => panic!("a picture"),
            }),
        ),
        _ => panic!("drawn"),
    }
}

fn want(key: u32) -> Want<u32> {
    Want {
        key,
        job: Job::Draw(ASK),
    }
}

#[test]
fn the_worker_starts_a_lost_renderer_again_for_the_next_picture() {
    let dir = tempfile::tempdir().unwrap();
    let mut reply = opened_reply();
    reply.extend(picture());
    let (w, rx) = worker_on(scripted(&[&reply], &exits_on_ask(), &dir), &dir);
    w.want(vec![want(1), want(2), want(3)], 0);
    assert_eq!(next_drawn(&rx).2, Ok(vec![7, 7]));
    let (_, key, lost) = next_drawn(&rx);
    assert!(matches!(lost, Err(PageError::Lost(_))), "{key}: {lost:?}");
    assert_eq!(next_drawn(&rx).2, Ok(vec![7, 7]), "through a new renderer");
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
    let (w, rx) = worker_on(program, &dir);
    w.want(vec![want(1)], 0);
    assert_eq!(next_drawn(&rx), (1, 1, Ok(vec![7, 7])));
    assert_eq!(starts(&dir), 2);
}

#[test]
fn a_picture_posted_and_not_yet_seen_is_not_asked_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut reply = opened_reply();
    for _ in 0..3 {
        reply.extend(picture());
    }
    let (w, rx) = worker_on(replying(&reply, &dir), &dir);
    w.want(vec![want(1)], 0);
    let (seq, key, _) = next_drawn(&rx);
    w.want(vec![want(1), want(2)], 0);
    assert_eq!(next_drawn(&rx).1, 2, "1 is posted and not seen yet");
    w.want(vec![want(1)], seq);
    assert_eq!(
        next_drawn(&rx).1,
        key,
        "once seen, a list that wants it asks again"
    );
}

#[test]
fn a_slow_picture_no_longer_wanted_is_abandoned() {
    let dir = tempfile::tempdir().unwrap();
    let slow = Deadlines {
        open: Duration::from_secs(5),
        page: Duration::from_secs(30),
    };
    let (post, rx) = repriseapp::Poster::channel(repriseapp::Waker::noop());
    let w = Worker::spawn(replying(&opened_reply(), &dir), slow, post);
    let file = dir.path().join("doc.pdf");
    std::fs::write(&file, b"%PDF").unwrap();
    w.open(1, file.clone());
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(5)),
        Ok(Msg::Opened { .. })
    ));
    w.want(vec![want(1)], 0);
    std::thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    w.open(2, file);
    let Ok(Msg::Opened { generation, .. }) = rx.recv_timeout(Duration::from_secs(5)) else {
        panic!("the second file opens without a picture of the first posted")
    };
    assert_eq!(generation, 2);
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(starts(&dir), 2);
}

#[test]
fn a_missing_file_fails_as_not_found_and_leaves_the_document_before_it_to_draw() {
    let dir = tempfile::tempdir().unwrap();
    let mut reply = opened_reply();
    reply.extend(picture());
    let (w, rx) = worker_on(replying(&reply, &dir), &dir);
    w.open(2, dir.path().join("gone.pdf"));
    let Ok(Msg::Opened { doc, .. }) = rx.recv_timeout(Duration::from_secs(5)) else {
        panic!("opened")
    };
    assert!(matches!(doc, Err(OpenError::NotFound(_))), "{doc:?}");
    w.want(vec![want(1)], 0);
    assert_eq!(next_drawn(&rx).2, Ok(vec![7, 7]));
    assert_eq!(starts(&dir), 1, "the first file's renderer draws on");
}

#[test]
fn a_fifo_or_a_link_to_a_device_is_refused_without_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("fifo.pdf");
    let path = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: a valid C string.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    let zero = dir.path().join("zero.pdf");
    std::os::unix::fs::symlink("/dev/zero", &zero).unwrap();
    let (post, rx) = repriseapp::Poster::channel(repriseapp::Waker::noop());
    let w: Worker<u32> = Worker::spawn(replying(&opened_reply(), &dir), QUICK, post);
    for (g, path) in [(1, &fifo), (2, &zero)] {
        w.open(g, path.to_path_buf());
        let Ok(Msg::Opened { doc, bytes, .. }) = rx.recv_timeout(Duration::from_secs(5)) else {
            panic!("{}: no answer", path.display())
        };
        assert!(matches!(doc, Err(OpenError::Unreadable(_))), "{doc:?}");
        assert!(bytes.is_none());
    }
    assert_eq!(starts(&dir), 0, "no renderer started");
}

#[test]
fn an_open_given_up_ends_its_renderer_and_leaves_the_document_before_it_to_draw() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = opened_reply();
    first.extend(picture());
    let slow = Deadlines {
        open: Duration::from_secs(60),
        ..QUICK
    };
    let program = scripted(&[&first, b""], "exec sleep 60", &dir);
    let (w, rx) = worker_within(slow, program, &dir);
    w.open(2, dir.path().join("doc.pdf"));
    let started = Instant::now();
    while starts(&dir) < 2 && started.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(w.stay(3), "nothing of the second has opened");
    let Ok(Msg::Opened { doc, .. }) = rx.recv_timeout(Duration::from_secs(10)) else {
        panic!("the open ends long before its deadline")
    };
    assert!(
        matches!(&doc, Err(OpenError::Lost(why)) if why == "stopped"),
        "{doc:?}"
    );
    w.want(vec![want(1)], 0);
    assert_eq!(next_drawn(&rx).2, Ok(vec![7, 7]), "the first one's picture");
    assert_eq!(starts(&dir), 2);
}

#[test]
fn a_document_opened_past_before_it_showed_leaves_the_shown_one_to_draw() {
    for gives_up in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut first = opened_reply();
        first.extend(picture());
        let mut second = opened_of(2);
        proto::write_picture(&mut second, 2, 1, [8, 8]).unwrap();
        let (w, rx) = worker_on(scripted(&[&first, &second], "exec sleep 30", &dir), &dir);
        let opened = |generation| match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Msg::Opened {
                generation: g, doc, ..
            }) if g == generation => doc.is_ok(),
            _ => panic!("opened"),
        };
        w.open(2, dir.path().join("doc.pdf"));
        assert!(opened(2));
        w.open(3, dir.path().join("gone.pdf"));
        if gives_up {
            assert!(w.stay(4));
        } else {
            assert!(!opened(3));
        }
        w.want(vec![want(1)], 0);
        let got = std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(5)).ok()).find_map(
            |m| match m {
                Msg::Drawn { got, .. } => Some(got),
                Msg::Opened { .. } => None,
            },
        );
        let Some(Ok(Got::Pixels(px))) = got else {
            panic!("drawn")
        };
        assert_eq!(px, [7, 7], "the shown document's picture");
        assert_eq!(starts(&dir), 2, "its renderer draws on");
    }
}

#[test]
fn an_open_is_given_up_until_its_document_has_the_renderer() {
    let dir = tempfile::tempdir().unwrap();
    let mut second = opened_of(2);
    second.extend(picture());
    let program = scripted(&[&opened_reply(), &second], "exec sleep 30", &dir);
    let (w, rx) = worker_on(program, &dir);
    let next = |rx: &Receiver<Msg<u32>>| match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Msg::Opened { doc, .. }) => doc.is_ok(),
        _ => panic!("opened"),
    };
    w.open(2, dir.path().join("gone.pdf"));
    assert!(!next(&rx));
    assert!(w.stay(3), "it failed");
    w.open(4, dir.path().join("doc.pdf"));
    assert!(next(&rx));
    assert!(!w.stay(5), "it opened");
    w.want(vec![want(1)], 0);
    let Ok(Msg::Drawn {
        generation, got, ..
    }) = rx.recv_timeout(Duration::from_secs(30))
    else {
        panic!("drawn")
    };
    assert!(got.is_ok(), "{got:?}");
    assert_eq!(generation, 4, "the document that opened goes on");
}

/// A worker whose first renderer opens and then hangs on every ask, and whose later ones hold
/// three pictures; the page deadline is far off, so only a stop ends a picture.
fn worker_hanging_first(dir: &tempfile::TempDir) -> (Worker<u32>, Receiver<Msg<u32>>) {
    let slow = Deadlines {
        open: Duration::from_secs(5),
        page: Duration::from_secs(30),
    };
    let mut drawing = opened_reply();
    for _ in 0..3 {
        drawing.extend(picture());
    }
    let program = scripted(&[&opened_reply(), &drawing], "exec sleep 30", dir);
    let (post, rx) = repriseapp::Poster::channel(repriseapp::Waker::noop());
    let w = Worker::spawn(program, slow, post);
    let file = dir.path().join("doc.pdf");
    std::fs::write(&file, b"%PDF").unwrap();
    w.open(1, file);
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(5)),
        Ok(Msg::Opened { .. })
    ));
    (w, rx)
}

#[test]
fn a_key_wanted_again_during_a_stop_is_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let (w, rx) = worker_hanging_first(&dir);
    w.want(vec![want(1)], 0);
    std::thread::sleep(Duration::from_millis(200));
    w.want(vec![want(2)], 0);
    w.want(vec![want(1)], 0);
    let (_, key, px) = next_drawn(&rx);
    assert_eq!((key, px), (1, Ok(vec![7, 7])), "1 is drawn after its stop");
}
