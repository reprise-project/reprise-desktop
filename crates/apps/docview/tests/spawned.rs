//! Tests that run the renderer or its confinement for real. Their names start with `spawned_`
//! so a host run can skip them (`cargo test -- --skip spawned_`).

#[allow(dead_code)]
#[path = "../src/fixture.rs"]
mod fixture;

use std::os::unix::process::ExitStatusExt;
use std::process::{ExitStatus, Stdio};
use std::time::{Duration, Instant};

use reprise_docview::client::{DEADLINES, OpenError, PageError, Program, Session};
use reprise_docview::proto::{Ask, Password};
#[cfg(debug_assertions)]
use reprise_docview::render::trip;
use reprise_docview::render::{Args, Limits, confine};
use reprise_docview::turn::Turn;
use repriseconfine::helper;

const LIMITS: Limits = Limits {
    file: 1 << 20,
    cpu_seconds: 60,
};

/// The built `reprise-docview-render` program: cargo's run-time value, else beside the test binary's `deps`. The compile-time
/// path of a test unit reused from another checkout names that checkout.
fn bin_path() -> std::path::PathBuf {
    std::env::var_os("CARGO_BIN_EXE_reprise-docview-render")
        .map(Into::into)
        .or_else(|| {
            let exe = std::env::current_exe().ok()?;
            Some(exe.parent()?.parent()?.join("reprise-docview-render"))
        })
        .expect("the reprise-docview-render program path")
}

fn program() -> Program {
    Program {
        path: bin_path(),
        arg0: "reprise-docview".into(),
        lead: Vec::new(),
    }
}

fn args() -> Args {
    Args {
        limits: LIMITS,
        faces: Vec::new(),
    }
}

/// A renderer with a 200 x 100 point page open; its blue box spans x 20..120 and y 20..70 up
/// from the bottom edge.
fn session() -> Session {
    let file = fixture::pages(&[(200, 100)]);
    Session::open(&program(), &args(), &file, DEADLINES).unwrap()
}

const WHOLE: Ask = Ask {
    page: 0,
    scale: 1.0,
    rect: [0, 0, 200, 100],
    turn: Turn::UP,
};

/// An ask the renderer's `trip` answers instead of drawing.
#[cfg(debug_assertions)]
fn tripping(scale: f32) -> Ask {
    Ask {
        page: 0,
        scale,
        rect: [0, 0, 1, 1],
        turn: Turn::UP,
    }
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
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "no wait for the deadline"
    );
}

#[test]
fn spawned_the_renderer_confines_itself_before_reading_and_is_the_oom_killers_first_pick() {
    let mut c = helper::command(program().path.as_ref());
    c.args(args().to_args())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = helper::spawn(c).unwrap();
    let pid = child.id();
    let read = |f: &str| std::fs::read_to_string(format!("/proc/{pid}/{f}")).unwrap();
    let reading = |status: &str| status.contains("NoNewPrivs:\t1") && status.contains("State:\tS");
    let start = Instant::now();
    while !reading(&read("status")) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{}",
            read("status")
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let status = read("status");
    assert!(status.contains("Seccomp:\t2"), "{status}");
    assert!(status.contains("Threads:\t1"), "{status}");
    assert_eq!(read("oom_score_adj"), "1000\n");
    let limits = read("limits");
    let row = |name: &str| {
        let line = limits.lines().find(|l| l.starts_with(name)).unwrap();
        line.split_whitespace().nth(3).unwrap().to_owned()
    };
    assert_eq!(row("Max cpu time"), LIMITS.cpu_seconds.to_string());
    let exe = std::fs::metadata(program().path).unwrap().len();
    let set = confine::limits(LIMITS, exe, 0, repriseconfine::child::stack_size(8 << 20));
    assert_eq!(row("Max address space"), set.address_space.to_string());
    drop(child.stdin.take());
    assert!(!child.wait().unwrap().success(), "no file is an error");
}

/// Forks a child that confines itself as the renderer does, being the one thread of its
/// process, then runs `attempt`; the child exits 0 when `attempt` returns true.
fn confined(attempt: impl FnOnce() -> bool) -> ExitStatus {
    // SAFETY: the child confines itself, runs `attempt` and leaves through _exit without
    // returning into the test harness; glibc's malloc is usable after fork.
    let pid = unsafe { libc::fork() };
    if pid == 0 {
        // SAFETY: plain system calls on this process's own descriptors.
        unsafe { libc::dup2(libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY), 2) };
        let code = match confine::confine(LIMITS, 0) {
            Ok(c) if c.seccomp => {
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(attempt)) {
                    Ok(true) => 0,
                    Ok(false) => 1,
                    Err(_) => 2,
                }
            }
            Ok(_) => 3,
            Err(_) => 4,
        };
        // SAFETY: ends the child without running the parent's exit handlers.
        unsafe { libc::_exit(code) };
    }
    assert!(pid > 0, "fork: {}", std::io::Error::last_os_error());
    let mut status = 0;
    // SAFETY: status is a live int; pid is the child forked above.
    assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
    ExitStatus::from_raw(status)
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn spawned_the_confined_renderer_cannot_open_a_file() {
    let status = confined(|| {
        let refused = |r: std::io::Result<std::fs::File>| {
            r.err().and_then(|e| e.raw_os_error()) == Some(libc::EACCES)
        };
        refused(std::fs::File::open("/etc/passwd"))
            && refused(std::fs::File::create(
                std::env::temp_dir().join("reprise-docview-probe"),
            ))
    });
    assert!(status.success(), "{status}");
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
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
    let c = reprise_docview::thumbnail::first_page(&program(), &args(), &file, 64).unwrap();
    assert_eq!(
        (c.width, c.height),
        (64, 32),
        "the first page, 200 x 100 points"
    );
    assert_eq!(c.pixels[(32 - 10) * 64 + 16], 0xFF00_00FF, "inside the box");
    assert_eq!(c.pixels[3 * 64 + 48], 0xFFFF_FFFF, "the page's white");
}

#[test]
fn spawned_a_protected_file_opens_confined_with_its_password() {
    let file = fixture::protected();
    let open = |typed: &str| {
        let password = Password::new(typed.to_string().into());
        let stop = std::sync::atomic::AtomicBool::new(false);
        Session::open_unless(&program(), &args(), &file, &password, DEADLINES, &stop)
    };
    assert_eq!(open("olive").err(), Some(OpenError::Encrypted));
    assert_eq!(open(fixture::PASSWORD).unwrap().doc.pages.len(), 1);
}
