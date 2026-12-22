//! Tests that run reprise-decode or its confinement for real. Their names start with `spawned_`
//! so a host run can skip them (`cargo test -- --skip spawned_`); they run on test machines.
//! `REPRISE_DECODE_BIN` points the tests at a reprise-decode away from the build tree.

#[path = "../src/avif_pictures.rs"]
mod avif_pictures;
#[path = "../src/pictures.rs"]
mod pictures;

use std::io::{self, Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use pictures::{Colour, Picture, encode, noise, tabled_srgb_icc};
use reprise_decode::confine;
use reprise_decode::heapcap::Capped;
use reprise_decode::jxl::first_frame;
use reprise_decode_protocol::client::NoPicture;
use reprise_decode_protocol::serve::{Drawn, FILE_MAX, SvgRequest};
use reprise_decode_protocol::svgclient::{self, SvgClient};
use reprise_decode_protocol::{Format, Limits, Reply, Request};
use repriseconfine::helper;

#[global_allocator]
static HEAP: Capped = Capped;

const LIMITS: Limits = Limits {
    file: 64 << 20,
    pixels: 96 << 20,
    deadline: Duration::from_secs(60),
};

/// The built `reprise-decode` program: cargo's run-time value, else beside the test binary's `deps`. The compile-time
/// path of a test unit reused from another checkout names that checkout.
fn bin_path() -> std::path::PathBuf {
    std::env::var_os("CARGO_BIN_EXE_reprise-decode")
        .map(Into::into)
        .or_else(|| {
            let exe = std::env::current_exe().ok()?;
            Some(exe.parent()?.parent()?.join("reprise-decode"))
        })
        .expect("the reprise-decode program path")
}

fn helper() -> Command {
    let bin = std::env::var_os("REPRISE_DECODE_BIN").unwrap_or_else(|| bin_path().into());
    let mut c = helper::command(bin.as_ref());
    c.args(LIMITS.to_args());
    c
}

fn decode(file: &[u8]) -> (Reply, helper::Ran) {
    decode_as(Format::Jxl, file)
}

fn decode_as(format: Format, file: &[u8]) -> (Reply, helper::Ran) {
    let request = Request {
        format,
        len: file.len() as u64,
    };
    let mut program = helper();
    if format == Format::Heic {
        program.arg(reprise_decode_protocol::HEVC_ARG);
    }
    let mut ran = helper::run(
        program,
        std::io::Cursor::new(request.to_bytes()).chain(file),
        LIMITS.reply_cap(),
        LIMITS.deadline,
    )
    .unwrap();
    let reply = Reply::parse(std::mem::take(&mut ran.reply), LIMITS).unwrap();
    (reply, ran)
}

#[test]
fn spawned_each_picture_decodes_through_the_confined_helper_as_in_process() {
    let px = noise(64, 48);
    let grey: Vec<u8> = (0..64 * 48).map(|i| (i % 251) as u8).collect();
    let icc = tabled_srgb_icc();
    let files = [
        ("lossless", encode(64, 48, &[&px], false)),
        ("premultiplied", encode(64, 48, &[&px], true)),
        ("animation", encode(64, 48, &[&px, &grey.repeat(4)], false)),
        (
            "lossy P3",
            Picture {
                colour: Colour::P3,
                ..Picture::new(64, 48, &[(&px, 1)])
            }
            .encode(),
        ),
        (
            "lossy ICC",
            Picture {
                colour: Colour::Icc(&icc),
                ..Picture::new(64, 48, &[(&px, 1)])
            }
            .encode(),
        ),
        (
            "grey",
            Picture {
                channels: 1,
                ..Picture::new(64, 48, &[(&grey, 1)])
            }
            .encode(),
        ),
        (
            "extra channels",
            Picture {
                extra: 2,
                ..Picture::new(64, 48, &[(&px, 1)])
            }
            .encode(),
        ),
    ];
    for (name, file) in files {
        let want = first_frame(&file, LIMITS.pixels, LIMITS.deadline).unwrap();
        let (reply, ran) = decode(&file);
        let Reply::Picture(p) = reply else {
            panic!("{name}: {reply:?}, said {}", ran.said)
        };
        assert_eq!((p.width, p.height), (want.width, want.height), "{name}");
        assert!(p.rgba() == want.px, "{name}: the pixels differ");
        assert!(ran.status.unwrap().success(), "{name}");
    }
}

#[test]
fn spawned_each_avif_decodes_through_the_confined_helper_as_in_process() {
    use avif_pictures::*;
    use rav1e::prelude::ChromaSampling;
    let (w, h) = (64, 48);
    let deep = Coding {
        bits: 10,
        sampling: ChromaSampling::Cs420,
        full_range: false,
        cicp: (9, 16, 9),
        quantizer: 60,
        grain: false,
    };
    let alpha: Vec<u8> = (0..w * h).map(|i| (i * 5 % 256) as u8).collect();
    let rgba: Vec<u8> = (0..w * h)
        .flat_map(|i| [(i % w * 4) as u8, 90, 200, alpha[i]])
        .collect();
    let picture = |c: Coding| av1_rgb(w, h, &noise_rgb(w, h, c.bits), c);
    let size = ispe(w as u32, h as u32);
    let files = [
        ("8-bit", single(picture(Coding::EXACT), vec![size.clone()])),
        (
            "10-bit PQ 4:2:0, turned",
            single(
                picture(deep),
                vec![size.clone(), nclx(9, 16, 9, false), irot(1)],
            ),
        ),
        ("ravif with alpha", ravif(w, h, &rgba, false)),
        (
            "sequence",
            sequence(
                w as u16,
                h as u16,
                &[picture(Coding::EXACT), picture(Coding::EXACT)],
            ),
        ),
    ];
    for (name, file) in files {
        let want =
            reprise_decode::avif::first_frame(&file, LIMITS.pixels, LIMITS.deadline).unwrap();
        let (reply, ran) = decode_as(Format::Avif, &file);
        let Reply::Picture(p) = reply else {
            panic!("{name}: {reply:?}, said {}", ran.said)
        };
        assert_eq!((p.width, p.height), (want.width, want.height), "{name}");
        assert!(p.rgba() == want.px, "{name}: the pixels differ");
        assert!(ran.status.unwrap().success(), "{name}");
    }
    let file = single(picture(Coding::EXACT), vec![size]);
    let (reply, _) = decode_as(Format::Avif, &file[..file.len() - 20]);
    assert!(matches!(reply, Reply::Unreadable(_)), "{reply:?}");
    let huge = single(vec![0x12, 0, 0x0a, 0x0a], vec![ispe(30_000, 30_000)]);
    assert_eq!(decode_as(Format::Avif, &huge).0, Reply::TooLarge);
}

/// A 64x48 HEIC, red on the left and blue on the right.
const HEIC: &[u8] = include_bytes!("halves.heic");

#[test]
fn spawned_a_heic_decodes_through_the_confined_helper_or_its_library_is_named_missing() {
    let (reply, ran) = decode_as(Format::Heic, HEIC);
    if let Err(e) = reprise_decode::hevc::load() {
        eprintln!("{e}");
        assert_eq!(reply, Reply::NoDecoder);
        return;
    }
    let want = reprise_decode::hevc::first_frame(HEIC, LIMITS.pixels, LIMITS.deadline).unwrap();
    let Reply::Picture(p) = reply else {
        panic!("{reply:?}, said {}", ran.said)
    };
    assert_eq!((p.width, p.height), (64, 48));
    assert!(p.rgba() == want.px, "the pixels differ");
    assert!(ran.status.unwrap().success());
}

#[test]
fn spawned_a_tiff_webp_and_gif_decode_through_the_confined_helper() {
    use image::ImageFormat::{Gif, Tiff, WebP};
    let (w, h) = (640, 480);
    let px = |x: u32, y: u32| image::Rgba([(x / 160 * 60) as u8, (y / 120 * 60) as u8, 200, 255]);
    let picture = image::RgbaImage::from_fn(w, h, px);
    for format in [Tiff, WebP, Gif] {
        let mut file = io::Cursor::new(Vec::new());
        picture.write_to(&mut file, format).unwrap();
        let file = file.into_inner();
        let (reply, ran) = decode_as(Format::Photo, &file);
        let Reply::Picture(p) = reply else {
            panic!("{format:?}: {reply:?}, said {}", ran.said)
        };
        assert_eq!((p.width, p.height), (w, h), "{format:?}");
        assert!(
            p.rgba() == picture.as_raw(),
            "{format:?}: the pixels differ"
        );
        let (cut, _) = decode_as(Format::Photo, &file[..file.len() / 2]);
        assert!(matches!(cut, Reply::Unreadable(_)), "{format:?}: {cut:?}");
    }
}

#[test]
fn spawned_a_broken_file_or_one_past_the_limits_says_so() {
    let file = encode(64, 48, &[&noise(64, 48)], false);
    assert!(matches!(
        decode(&file[..file.len() / 2]).0,
        Reply::Unreadable(_)
    ));
    let big = encode(4096, 8, &[&noise(4096, 8)], false);
    let tight = Limits {
        pixels: 4096 * 8 * 4 - 1,
        ..LIMITS
    };
    let mut c = helper::command(helper().get_program().as_ref());
    c.args(tight.to_args());
    let request = Request {
        format: Format::Jxl,
        len: big.len() as u64,
    };
    let ran = helper::run(
        c,
        std::io::Cursor::new(request.to_bytes()).chain(&big[..]),
        tight.reply_cap(),
        LIMITS.deadline,
    )
    .unwrap();
    assert_eq!(Reply::parse(ran.reply, tight), Ok(Reply::TooLarge));
}

#[test]
fn spawned_the_helper_confines_itself_before_reading_and_is_the_oom_killers_first_pick() {
    let mut c = helper();
    c.stdin(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = c.spawn().unwrap();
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
    let set = confine::limits(LIMITS, repriseconfine::child::stack_size(8 << 20));
    let limits = read("limits");
    let row = |name: &str| {
        let line = limits.lines().find(|l| l.starts_with(name)).unwrap();
        line.split_whitespace().nth(3).unwrap().to_owned()
    };
    assert_eq!(row("Max address space"), set.address_space.to_string());
    assert_eq!(row("Max cpu time"), set.cpu_seconds.to_string());
    drop(child.stdin.take());
    assert!(!child.wait().unwrap().success(), "no request is an error");
}

/// Forks a child that confines itself as reprise-decode does, being the one thread of its
/// process, then runs `attempt`; the child exits 0 when `attempt` returns true.
fn confined(attempt: impl FnOnce() -> bool) -> ExitStatus {
    confined_by(|| confine::confine(LIMITS), attempt)
}

/// [`confined`] with the confinement `confine`.
fn confined_by(
    confine: impl FnOnce() -> io::Result<repriseconfine::child::Confined>,
    attempt: impl FnOnce() -> bool,
) -> ExitStatus {
    // SAFETY: the child confines itself, runs `attempt` and leaves through _exit without
    // returning into the test harness; glibc's malloc is usable after fork.
    let pid = unsafe { libc::fork() };
    if pid == 0 {
        // SAFETY: plain system calls on this process's own descriptors.
        unsafe { libc::dup2(libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY), 2) };
        let code = match confine() {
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
fn spawned_the_confined_decoder_cannot_open_a_file() {
    let status = confined(|| {
        let refused = |r: std::io::Result<std::fs::File>| {
            r.err().and_then(|e| e.raw_os_error()) == Some(libc::EACCES)
        };
        refused(std::fs::File::open("/etc/passwd"))
            && refused(std::fs::File::create(
                std::env::temp_dir().join("reprise-decode-probe"),
            ))
    });
    assert!(status.success(), "{status}");
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn spawned_the_confined_decoder_cannot_open_a_socket_or_start_a_thread() {
    let status = confined(|| std::os::unix::net::UnixDatagram::unbound().is_ok());
    assert_eq!(status.signal(), Some(libc::SIGSYS), "{status}");
    let status = confined(|| std::thread::spawn(|| ()).join().is_ok());
    assert_eq!(status.signal(), Some(libc::SIGSYS), "{status}");
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn spawned_the_confined_decoder_dies_of_its_own_abort_and_past_its_address_space() {
    let status = confined(|| std::process::abort());
    assert_eq!(status.signal(), Some(libc::SIGABRT), "{status}");
    let all = confine::limits(LIMITS, 0).address_space as usize;
    let status = confined(|| std::hint::black_box(Vec::<u8>::with_capacity(all)).capacity() > 0);
    assert_eq!(status.signal(), Some(libc::SIGABRT), "{status}");
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn spawned_the_confined_decoder_dies_of_its_own_segfault() {
    let status = confined(|| {
        let nowhere: *mut u8 = std::hint::black_box(std::ptr::null_mut());
        // SAFETY: none; the fault is what the test is after.
        unsafe { nowhere.write_volatile(1) };
        false
    });
    assert_eq!(status.signal(), Some(libc::SIGSEGV), "{status}");
}

const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><defs><linearGradient id="g"><stop offset="0" stop-color="#36c"/><stop offset="1" stop-color="#9cf" stop-opacity="0.5"/></linearGradient></defs><circle cx="8" cy="8" r="6" fill="url(#g)" stroke="#123" stroke-width="0.5"/></svg>"##;
/// About 120 000 dashes on 61 units of path, past the decoder's work estimate at any size.
const DASHES: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><path d="M0 0L16 16L0 16L16 0" stroke="#000" stroke-dasharray="0.00025 0.00025"/></svg>"##;

/// A `reprise-decode --serve` whose replies are read on a thread of their own, so a reply that
/// does not come can be waited out to a deadline.
struct Served {
    child: Child,
    stdin: ChildStdin,
    sizes: mpsc::Sender<Vec<u32>>,
    replies: mpsc::Receiver<io::Result<Drawn>>,
}

impl Served {
    fn start() -> Served {
        let bin = std::env::var_os("REPRISE_DECODE_BIN").unwrap_or_else(|| bin_path().into());
        let mut c = helper::command(bin.as_ref());
        c.arg("--serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = c.spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (sizes, asked) = mpsc::channel::<Vec<u32>>();
        let (sent, replies) = mpsc::channel();
        std::thread::spawn(move || {
            for sizes in asked {
                for side in sizes {
                    let drawn = Drawn::read_from(&mut stdout, side);
                    let lost = drawn.is_err();
                    if sent.send(drawn).is_err() || lost {
                        return;
                    }
                }
            }
        });
        Served {
            child,
            stdin,
            sizes,
            replies,
        }
    }

    /// Writes the request for `file` at `sizes`, its embedded pictures drawn when `images`.
    fn ask(&mut self, file: &[u8], sizes: &[u32], images: bool) -> io::Result<()> {
        self.sizes.send(sizes.to_vec()).unwrap();
        let request = SvgRequest {
            len: file.len() as u64,
            images,
            sizes: sizes.to_vec(),
        };
        self.stdin.write_all(&request.to_bytes())?;
        self.stdin.write_all(file)
    }

    /// The next reply, None when none comes within `deadline`.
    fn reply(&self, deadline: Duration) -> Option<io::Result<Drawn>> {
        self.replies.recv_timeout(deadline).ok()
    }

    fn draw(&mut self, file: &[u8], sizes: &[u32]) -> Vec<Drawn> {
        self.draw_as(file, sizes, false)
    }

    fn draw_as(&mut self, file: &[u8], sizes: &[u32], images: bool) -> Vec<Drawn> {
        self.ask(file, sizes, images).unwrap();
        let reply = || {
            self.reply(Duration::from_secs(10))
                .expect("a reply")
                .unwrap()
        };
        sizes.iter().map(|_| reply()).collect()
    }

    fn pid(&self) -> i32 {
        self.child.id() as i32
    }
}

fn icon(px: u32) -> Drawn {
    drawn(ICON.as_bytes(), px, false)
}

/// `svg` drawn in this process at `px`, its embedded pictures when `images`.
fn drawn(svg: &[u8], px: u32, images: bool) -> Drawn {
    let want = reprisesvg::draw(svg, px, images).unwrap();
    Drawn::Picture {
        side: px,
        pixels: want.pixels,
    }
}

/// 300 floods merged over a region five times the icon's size: pixmaps near the decoder's cap.
fn floods() -> String {
    let floods: String = (0..300)
        .map(|i| format!(r#"<feFlood flood-color="red" result="f{i}"/>"#))
        .collect();
    let nodes: String = (0..300)
        .map(|i| format!(r#"<feMergeNode in="f{i}"/>"#))
        .collect();
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><filter id="f" filterUnits="userSpaceOnUse" x="-32" y="-32" width="80" height="80">{floods}<feMerge>{nodes}</feMerge></filter><g filter="url(#f)"><rect width="14" height="14" fill="#f00"/></g></svg>"##
    )
}

#[test]
fn spawned_a_serving_helper_draws_each_icon_at_each_size_as_in_process() {
    let mut served = Served::start();
    assert_eq!(
        served.draw(ICON.as_bytes(), &[48, 1024]),
        [icon(48), icon(1024)]
    );
    assert_eq!(served.draw(ICON.as_bytes(), &[16]), [icon(16)]);
    assert_eq!(
        served.draw(ICON.as_bytes(), &[1024; 4]),
        [(); 4].map(|_| icon(1024))
    );
    let floods = floods();
    let want = drawn(floods.as_bytes(), 48, false);
    let replies = served.draw(floods.as_bytes(), &[48; 4]);
    assert!(
        replies.iter().all(|r| *r == want),
        "drawings near the pixmap cap fit the address space"
    );
    let pid = served.pid();
    let read = |f: &str| std::fs::read_to_string(format!("/proc/{pid}/{f}")).unwrap();
    let status = read("status");
    for line in ["NoNewPrivs:\t1", "Seccomp:\t2", "Threads:\t1"] {
        assert!(status.contains(line), "{line}: {status}");
    }
    assert_eq!(read("oom_score_adj"), "1000\n");
    let set = confine::serve_limits(repriseconfine::child::stack_size(8 << 20));
    let limits = read("limits");
    let row = |name: &str| {
        let line = limits.lines().find(|l| l.starts_with(name)).unwrap();
        line.split_whitespace().nth(3).unwrap().to_owned()
    };
    assert_eq!(row("Max address space"), set.address_space.to_string());
    assert_eq!(row("Max cpu time"), set.cpu_seconds.to_string());
    let Served {
        mut child, stdin, ..
    } = served;
    drop(stdin);
    assert!(child.wait().unwrap().success(), "a closed stdin ends it");
}

/// A 2x2 blue PNG, an 8x8 red baseline JPEG and a 16x16 SVG drawing a green square, base64.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEElEQVR4nGNgYPj/H4KhDAA/0gf5tBJPzQAAAABJRU5ErkJggg==";
const JPEG: &str = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAMCAgMCAgMDAwMEAwMEBQgFBQQEBQoHBwYIDAoMDAsKCwsNDhIQDQ4RDgsLEBYQERMUFRUVDA8XGBYUGBIUFRT/2wBDAQMEBAUEBQkFBQkUDQsNFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBT/wAARCAAIAAgDAREAAhEBAxEB/8QAFAABAAAAAAAAAAAAAAAAAAAACP/EABQQAQAAAAAAAAAAAAAAAAAAAAD/xAAVAQEBAAAAAAAAAAAAAAAAAAAHCf/EABQRAQAAAAAAAAAAAAAAAAAAAAD/2gAMAwEAAhEDEQA/ADoDFU3/2Q==";
const NESTED: &str = "PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIxNiIgaGVpZ2h0PSIxNiI+PHJlY3Qgd2lkdGg9IjE2IiBoZWlnaHQ9IjE2IiBmaWxsPSIjMGYwIi8+PC9zdmc+";

#[test]
fn spawned_a_serving_helper_draws_embedded_pictures_as_in_process() {
    let picture = |mime: &str, data: &str, x: u32| {
        format!(
            r#"<image x="{x}" width="8" height="24" preserveAspectRatio="none" href="data:{mime};base64,{data}"/>"#
        )
    };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24">{}{}{}</svg>"#,
        picture("image/png", PNG, 0),
        picture("image/jpeg", JPEG, 8),
        picture("image/svg+xml", NESTED, 16),
    );
    let mut served = Served::start();
    let want = [48, 96].map(|px| drawn(svg.as_bytes(), px, true));
    assert_eq!(served.draw_as(svg.as_bytes(), &[48, 96], true), want);
    let Drawn::Picture { pixels, .. } = &want[0] else {
        unreachable!()
    };
    let [png, jpeg, nested] = [8, 24, 40].map(|x| pixels[24 * 48 + x].to_be_bytes());
    assert_eq!(png, [0xff, 0, 0, 0xff], "the PNG draws blue");
    assert!(
        jpeg[1] > 0xf0 && jpeg[2] < 0x10,
        "the JPEG draws red: {jpeg:x?}"
    );
    assert_eq!(nested, [0xff, 0, 0xff, 0], "the nested SVG draws green");
    assert_eq!(served.draw(ICON.as_bytes(), &[32]), [icon(32)]);
}

#[test]
fn spawned_a_serving_helper_refuses_an_icon_past_its_limits_and_draws_the_next() {
    let mut served = Served::start();
    let [Drawn::Refused(why)] = &served.draw(DASHES.as_bytes(), &[48])[..] else {
        panic!("refused")
    };
    assert!(why.contains("past the render budget"), "{why}");
    let big = vec![b' '; FILE_MAX as usize + 1];
    assert_eq!(
        served.draw(&big, &[16, 32]),
        [Drawn::TooLarge, Drawn::TooLarge]
    );
    assert_eq!(served.draw(ICON.as_bytes(), &[32]), [icon(32)]);
}

#[test]
fn spawned_a_crashed_serving_helper_ends_its_replies_and_a_new_one_draws() {
    let mut served = Served::start();
    assert_eq!(served.draw(ICON.as_bytes(), &[24]), [icon(24)]);
    // SAFETY: signals the child this test started and has not reaped.
    assert_eq!(unsafe { libc::kill(served.pid(), libc::SIGABRT) }, 0);
    let asked = served.ask(ICON.as_bytes(), &[24], false);
    let reply = served
        .reply(Duration::from_secs(10))
        .expect("the end of its replies");
    assert!(asked.is_err() || reply.is_err(), "{reply:?}");
    let status = served.child.wait().unwrap();
    assert_eq!(status.signal(), Some(libc::SIGABRT), "{status}");
    assert_eq!(Served::start().draw(ICON.as_bytes(), &[24]), [icon(24)]);
}

#[test]
fn spawned_a_serving_helper_past_its_deadline_is_killed_and_a_new_one_draws() {
    let mut served = Served::start();
    // SAFETY: signals the child this test started and has not reaped.
    assert_eq!(unsafe { libc::kill(served.pid(), libc::SIGSTOP) }, 0);
    served.ask(ICON.as_bytes(), &[24], false).unwrap();
    let start = Instant::now();
    assert!(
        served.reply(Duration::from_millis(500)).is_none(),
        "no reply while stopped"
    );
    served.child.kill().unwrap();
    let status = served.child.wait().unwrap();
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
    assert!(start.elapsed() < Duration::from_secs(5));
    let lost = served
        .reply(Duration::from_secs(10))
        .expect("the end of its replies");
    assert_eq!(lost.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    assert_eq!(Served::start().draw(ICON.as_bytes(), &[24]), [icon(24)]);
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn spawned_a_serving_helper_is_killed_by_a_file_call() {
    let status = confined_by(confine::confine_serve, || {
        std::fs::metadata("/etc/hostname").is_ok()
    });
    assert_eq!(status.signal(), Some(libc::SIGSYS), "{status}");
    let status = confined_by(confine::confine_serve, || {
        std::fs::remove_file(std::env::temp_dir().join("reprise-decode-probe")).is_ok()
    });
    assert_eq!(status.signal(), Some(libc::SIGSYS), "{status}");
}

fn svg_client(deadline: Duration, idle: Duration) -> SvgClient {
    let bin = std::env::var_os("REPRISE_DECODE_BIN").unwrap_or_else(|| bin_path().into());
    SvgClient::with_times(bin.into(), deadline, idle)
}

/// Waits up to ten seconds for child `pid` to be reaped.
fn reaped(pid: u32) -> bool {
    let start = Instant::now();
    // SAFETY: signal 0 only checks that the pid exists.
    while unsafe { libc::kill(pid as libc::pid_t, 0) } == 0 {
        if start.elapsed() > Duration::from_secs(10) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

#[test]
fn spawned_the_svg_client_draws_every_size_of_an_icon_from_one_helper() {
    let client = svg_client(svgclient::DEADLINE, svgclient::IDLE);
    let sizes = [16, 24, 32, 48, 64];
    assert_eq!(
        client.draw(ICON.as_bytes(), &sizes, false),
        Ok(sizes.map(icon).into())
    );
    let pid = client.pid().expect("a running helper");
    assert_eq!(
        client.draw(ICON.as_bytes(), &[96], false),
        Ok(vec![icon(96)])
    );
    assert_eq!(client.pid(), Some(pid), "one helper for every icon");
}

#[test]
fn spawned_the_svg_client_answers_a_refused_icon_and_draws_the_next_in_the_same_helper() {
    let client = svg_client(svgclient::DEADLINE, svgclient::IDLE);
    let drawn = client.draw(DASHES.as_bytes(), &[48, 16], false).unwrap();
    for refused in &drawn {
        let Drawn::Refused(why) = refused else {
            panic!("{drawn:?}")
        };
        assert!(why.contains("past the render budget"), "{why}");
    }
    let pid = client.pid().expect("the helper still runs");
    assert_eq!(
        client.draw(ICON.as_bytes(), &[32], false),
        Ok(vec![icon(32)])
    );
    assert_eq!(client.pid(), Some(pid));
}

#[test]
fn spawned_the_svg_client_replaces_a_helper_that_crashed() {
    let client = svg_client(svgclient::DEADLINE, svgclient::IDLE);
    assert_eq!(
        client.draw(ICON.as_bytes(), &[24], false),
        Ok(vec![icon(24)])
    );
    let crashed = client.pid().unwrap();
    // SAFETY: signals the helper this test's client started and has not reaped.
    assert_eq!(unsafe { libc::kill(crashed as i32, libc::SIGABRT) }, 0);
    // SAFETY: info is a live siginfo_t; WNOWAIT leaves the helper to its client to reap.
    let waited = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let flags = libc::WEXITED | libc::WNOWAIT;
        libc::waitid(libc::P_PID, crashed, &mut info, flags)
    };
    assert_eq!(waited, 0);
    assert_eq!(
        client.draw(ICON.as_bytes(), &[24], false),
        Ok(vec![icon(24)])
    );
    assert_ne!(client.pid(), Some(crashed));
    assert!(reaped(crashed));
}

#[test]
fn spawned_the_svg_client_kills_a_helper_past_its_deadline_and_starts_another() {
    let client = svg_client(Duration::from_secs(1), svgclient::IDLE);
    assert_eq!(
        client.draw(ICON.as_bytes(), &[24], false),
        Ok(vec![icon(24)])
    );
    let stuck = client.pid().unwrap();
    // SAFETY: signals the helper this test's client started and has not reaped.
    assert_eq!(unsafe { libc::kill(stuck as i32, libc::SIGSTOP) }, 0);
    let start = Instant::now();
    let Err(NoPicture::Unreadable(why)) = client.draw(ICON.as_bytes(), &[24], false) else {
        panic!("a stopped helper gives no icon")
    };
    assert!(why.contains("past its deadline"), "{why}");
    assert!(start.elapsed() < Duration::from_secs(10));
    assert!(reaped(stuck));
    assert_eq!(
        client.draw(ICON.as_bytes(), &[24], false),
        Ok(vec![icon(24)])
    );
    assert_ne!(client.pid(), Some(stuck));
}

#[test]
fn spawned_an_idle_svg_client_stops_its_helper_and_starts_one_for_the_next_icon() {
    let client = svg_client(svgclient::DEADLINE, Duration::from_secs(2));
    assert_eq!(
        client.draw(ICON.as_bytes(), &[24], false),
        Ok(vec![icon(24)])
    );
    let idle = client.pid().unwrap();
    assert!(reaped(idle));
    assert_eq!(client.pid(), None);
    assert_eq!(
        client.draw(ICON.as_bytes(), &[24], false),
        Ok(vec![icon(24)])
    );
    assert_ne!(client.pid(), Some(idle));
}
