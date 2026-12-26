//! Tests that run the renderer or its confinement for real. Their names start with `spawned_`
//! so a host run can skip them (`cargo test -- --skip spawned_`).

#[allow(dead_code)]
#[path = "../src/fixture.rs"]
mod fixture;

use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

use reprise_docview::client::{DEADLINES, OpenError, PageError, Program, Session};
use reprise_docview::proto::{Ask, Password};
#[cfg(debug_assertions)]
use reprise_docview::render::trip;
use reprise_docview::render::{Args, Limits, confine};
use reprise_docview::turn::Turn;
use repriseconfine::{helper, testing};

const LIMITS: Limits = Limits { file: 1 << 20, cpu_seconds: 60 };

fn program() -> Program {
    Program {
        path: testing::bin_path("reprise-docview-render"),
        arg0: "reprise-docview".into(),
        lead: Vec::new(),
    }
}

fn args(file: &[u8]) -> Args {
    Args { limits: Limits { file: file.len() as u64, ..LIMITS }, faces: Vec::new() }
}

/// A renderer with a 200 x 100 point page open; its blue box spans x 20..120 and y 20..70 up
/// from the bottom edge.
fn session() -> Session {
    let file = fixture::pages(&[(200, 100)]);
    Session::open(&program(), &args(&file), &file, DEADLINES).unwrap()
}

const WHOLE: Ask = Ask { page: 0, scale: 1.0, rect: [0, 0, 200, 100], turn: Turn::UP };

#[cfg(debug_assertions)]
fn tripping(scale: f32) -> Ask {
    Ask { page: 0, scale, rect: [0, 0, 1, 1], turn: Turn::UP }
}

#[test]
fn spawned_a_page_draws_in_the_confined_renderer() {
    let mut s = session();
    assert_eq!(s.doc.pages, vec![(200.0, 100.0)]);
    let px = s.render(&WHOLE).unwrap();
    assert_eq!(px[(100 - 30) * 200 + 50], 0xFF00_00FF, "inside the box");
    assert_eq!(px[10 * 200 + 150], 0xFFFF_FFFF, "the page's white");
}

#[cfg(debug_assertions)]
#[test]
fn spawned_a_page_that_panics_fails_alone_and_the_next_draws() {
    let mut s = session();
    let Err(PageError::Failed(why)) = s.render(&tripping(trip::PANIC)) else {
        panic!("the page fails")
    };
    assert!(why.contains("panicked"), "{why}");
    assert!(s.render(&WHOLE).is_ok(), "the renderer still draws");
}

#[cfg(debug_assertions)]
#[test]
fn spawned_an_allocation_past_the_address_space_ends_the_renderer_at_once() {
    let mut s = session();
    let started = Instant::now();
    let Err(PageError::Lost(why)) = s.render(&tripping(trip::HOG)) else {
        panic!("the renderer is lost")
    };
    assert!(why.contains("aborted"), "{why}");
    assert!(started.elapsed() < Duration::from_secs(5), "no wait for the deadline");
}

#[test]
fn spawned_the_renderer_confines_itself_before_reading_and_is_the_oom_killers_first_pick() {
    let mut c = helper::command(program().path.as_ref());
    c.args(Args { limits: LIMITS, faces: Vec::new() }.to_args());
    let exe = std::fs::metadata(program().path).unwrap().len();
    let set = confine::limits(LIMITS, exe, 0, repriseconfine::child::stack_size(8 << 20));
    let mut child = testing::confined_before_reading(c, set.address_space, set.cpu_seconds);
    drop(child.stdin.take());
    assert!(!child.wait().unwrap().success(), "no file is an error");
}

fn confined(attempt: impl FnOnce() -> bool) -> ExitStatus {
    testing::confined(|| confine::confine(LIMITS, 0), attempt)
}

#[test]
fn spawned_the_confined_renderer_cannot_open_a_file() {
    testing::opens_no_file(|| confine::confine(LIMITS, 0));
}

#[test]
fn spawned_the_confined_renderer_cannot_open_a_socket_or_start_a_thread() {
    let status = confined(|| std::os::unix::net::UnixDatagram::unbound().is_ok());
    assert_eq!(status.signal(), Some(libc::SIGSYS), "{status}");
    let status = confined(|| std::thread::spawn(|| ()).join().is_ok());
    assert_eq!(status.signal(), Some(libc::SIGSYS), "{status}");
}

#[test]
fn spawned_a_thumbnail_is_the_first_page_fitted_in_its_square() {
    let file = fixture::pages(&[(200, 100), (100, 400)]);
    let c = reprise_docview::thumbnail::first_page(&program(), &args(&file), &file, 64).unwrap();
    assert_eq!((c.width, c.height), (64, 32), "the first page, 200 x 100 points");
    assert_eq!(c.pixels[(32 - 10) * 64 + 16], 0xFF00_00FF, "inside the box");
    assert_eq!(c.pixels[3 * 64 + 48], 0xFFFF_FFFF, "the page's white");
}

#[test]
fn spawned_a_protected_file_opens_confined_with_its_password() {
    let file = fixture::protected();
    let open = |typed: &str| {
        let password = Password::new(typed.to_string().into());
        let stop = std::sync::atomic::AtomicBool::new(false);
        Session::open_unless(&program(), &args(&file), &file, &password, DEADLINES, &stop)
    };
    assert_eq!(open("olive").err(), Some(OpenError::Encrypted));
    assert_eq!(open(fixture::PASSWORD).unwrap().doc.pages.len(), 1);
}
