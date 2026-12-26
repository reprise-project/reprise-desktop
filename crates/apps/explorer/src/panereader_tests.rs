use super::*;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// [`Parts::installed`] with every fetch held until `gate`'s write lock drops, no thumbnail cache,
/// and `sampled` set when the font sampler runs.
fn held(gate: &Arc<RwLock<()>>, sampled: &Arc<AtomicBool>) -> Parts {
    let installed = Parts::installed();
    let (real, gate, flag) = (installed.fetch.clone(), gate.clone(), sampled.clone());
    Parts {
        fetch: Arc::new(move |p, cap| {
            drop(gate.read());
            real(p, cap)
        }),
        sample: Arc::new(move |_, _, _| {
            flag.store(true, Ordering::SeqCst);
            None
        }),
        cache: false,
        ..installed
    }
}

/// A guard giving up after 300 ms, counting nothing against other calls.
fn short_guard() -> Guard {
    Arc::new(|_, call| {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let _ = tx.send(call());
        });
        rx.recv_timeout(Duration::from_millis(300))
            .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
    })
}

fn request(path: &Path, route: Route) -> Request {
    Request {
        key: (path.to_path_buf(), 0, None, None),
        route,
        max: (64, 64),
        scale: 1,
        entry: None,
    }
}

fn text_of(l: &Loaded) -> Option<&str> {
    match l {
        Loaded::Text(t) => Some(t),
        _ => None,
    }
}

/// Text waits out the installed guard's own deadline. The other routes take a 300 ms guard, which
/// a route with a deadline of its own would outlast.
#[test]
fn every_route_gives_up_at_the_one_deadline() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let installed = Duration::from_millis(2500)..Duration::from_secs(6);
    let short = Duration::from_millis(250)..Duration::from_secs(2);
    for (name, route, within) in [
        ("a.txt", Route::Text, installed),
        ("a.png", Route::Picture, short.clone()),
        ("a.ttf", Route::Font, short.clone()),
        ("a.dat", Route::Other, short),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, "bytes").expect("write");
        let gate = Arc::new(RwLock::new(()));
        let sampled = Arc::new(AtomicBool::new(false));
        let closed = gate.write().expect("lock");
        let mut parts = held(&gate, &sampled);
        if !matches!(route, Route::Text) {
            parts.guard = short_guard();
        }
        let started = Instant::now();
        let got = read(&parts, &request(&path, route));
        let took = started.elapsed();
        assert!(matches!(got, Loaded::Nothing), "{route:?}: no preview");
        assert!(within.contains(&took), "{route:?}: gave up after {took:?}");
        assert!(!sampled.load(Ordering::SeqCst), "{route:?}: the sampler never ran");
        drop(closed);
    }
}

#[test]
fn a_route_that_panics_answers_no_preview_and_the_reader_goes_on() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (font, text) = (dir.path().join("a.ttf"), dir.path().join("a.txt"));
    std::fs::write(&font, "face").expect("write");
    std::fs::write(&text, "after\n").expect("write");
    let parts = Parts {
        sample: Arc::new(|_, _, _| panic!("a sampler bug")),
        cache: false,
        ..Parts::unhurried()
    };
    let r = Reader::spawn(parts, repriseapp::waker());
    let answer = |r: &Reader| r.answers.recv_timeout(Duration::from_secs(60)).expect("answered").1;
    assert!(r.ask(request(&font, Route::Font)));
    assert!(matches!(answer(&r), Loaded::Nothing));
    assert!(r.ask(request(&text, Route::Text)));
    assert_eq!(text_of(&answer(&r)), Some("after\n"));
}

#[test]
fn a_png_past_the_cap_is_shown_from_its_file() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("big.png");
    let pixels = &[9; 320 * 160 * 4];
    let picture = reprisefs::thumbnails::Rgba { width: 320, height: 160, pixels };
    std::fs::write(&path, reprisefs::thumbnails::encode(&picture, &[]).expect("a PNG"))
        .expect("write");
    let file = std::fs::File::options().write(true).open(&path).expect("open");
    file.set_len(THUMBNAIL.file + 1).expect("grow");
    let mut req = request(&path, Route::Picture);
    req.key.1 = THUMBNAIL.file + 1;
    match read(&Parts { cache: false, ..Parts::unhurried() }, &req) {
        Loaded::Picture(c) => assert_eq!(c.device_size(), (64, 32)),
        _ => panic!("a picture"),
    }
}

#[test]
fn a_font_is_sampled_from_the_bytes_read() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("face.ttf");
    std::fs::write(&path, "not really a font").expect("write");
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let saw = seen.clone();
    let parts = Parts {
        sample: Arc::new(move |bytes, _, _| {
            *saw.lock().unwrap() = bytes.to_vec();
            None
        }),
        cache: false,
        ..Parts::installed()
    };
    read(&parts, &request(&path, Route::Font));
    assert_eq!(*seen.lock().unwrap(), b"not really a font");
}
