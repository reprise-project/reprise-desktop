use super::*;
use crate::tests::png;
use reprisebus::testsession::TestDir as _;
use std::sync::RwLock;
use std::sync::atomic::{AtomicUsize, Ordering};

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

#[test]
fn every_route_gives_up_at_the_one_deadline() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for (name, route) in [
        ("a.txt", Route::Text),
        ("a.png", Route::Picture),
        ("a.ttf", Route::Font),
        ("a.dat", Route::Other),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, "bytes").expect("write");
        let gate = Arc::new(RwLock::new(()));
        let closed = gate.write().expect("lock");
        let [fetches, guards, samples] = [(); 3].map(|()| Arc::new(AtomicUsize::new(0)));
        let count = |of: &Arc<AtomicUsize>| of.load(Ordering::SeqCst);
        let mut parts = Parts { cache: false, ..Parts::installed().held_by(&gate) };
        // Text waits out the installed guard's own deadline.
        if route != Route::Text {
            parts.guard = short_guard();
        }
        let (fetch, guard) = (parts.fetch.clone(), parts.guard.clone());
        let (fetched, guarded, sampled) = (fetches.clone(), guards.clone(), samples.clone());
        parts.fetch = Arc::new(move |p, cap| {
            fetched.fetch_add(1, Ordering::SeqCst);
            fetch(p, cap)
        });
        parts.guard = Arc::new(move |p, call| {
            guarded.fetch_add(1, Ordering::SeqCst);
            guard(p, call)
        });
        parts.sample = Arc::new(move |_, _, _| {
            sampled.fetch_add(1, Ordering::SeqCst);
            None
        });
        let started = Instant::now();
        let got = read(&parts, &request(&path, route));
        assert!(matches!(got, Loaded::Nothing), "{route:?}: no preview");
        assert!(
            route != Route::Text || started.elapsed() >= Duration::from_millis(2500),
            "the installed guard waits for its own deadline"
        );
        assert_eq!((count(&guards), count(&fetches), count(&samples)), (1, 1, 0), "{route:?}");
        drop(closed);
    }
}

#[test]
fn a_picture_decodes_fitted_text_reads_its_head_and_the_rest_is_nothing() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let d = dir.path();
    std::fs::write(d.join("a.png"), png(800, 200)).expect("write");
    std::fs::write(d.join("notes.txt"), "one\ntwo\n").expect("write");
    std::fs::write(d.join("README"), "plain words").expect("write");
    std::fs::write(d.join("blob.bin"), [0u8, 1, 2, 3]).expect("write");
    std::fs::write(d.join("empty"), "").expect("write");
    let long = "x".repeat(TEXT_BYTES + 1000);
    std::fs::write(d.join("big.txt"), &long).expect("write");
    std::fs::write(d.join("broken.png"), "not a picture").expect("write");
    let pipe = d.join("pipe");
    reprisebus::testbus::mkfifo(&pipe);
    let parts = Parts { cache: false, ..Parts::unhurried() };
    let read_at = |name: &str, route| {
        read(&parts, &Request { max: (400, 300), ..request(&d.join(name), route) })
    };

    match read_at("a.png", Route::Picture) {
        Loaded::Picture(c) => assert_eq!((c.width, c.height), (400, 100), "fitted to the max"),
        _ => panic!("a.png is a picture"),
    }
    for (name, route, text) in [
        ("notes.txt", Route::Text, "one\ntwo\n"),
        ("README", Route::Other, "plain words"),
        ("big.txt", Route::Text, &long[..TEXT_BYTES]),
    ] {
        assert!(text_of(&read_at(name, route)) == Some(text), "{name}");
    }
    for (name, route) in [
        ("blob.bin", Route::Other),
        ("empty", Route::Other),
        ("broken.png", Route::Picture),
        ("missing", Route::Text),
        ("", Route::Other),
        ("pipe", Route::Text),
    ] {
        assert!(matches!(read_at(name, route), Loaded::Nothing), "{name:?}");
    }
}

#[test]
fn an_svg_shows_its_thumbnail_and_without_one_its_source() {
    crate::tests::test_env();
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.file("a.svg", "<svg/>");
    let read = || read(&Parts::unhurried(), &request(&path, Route::Svg));
    assert_eq!(text_of(&read()), Some("<svg/>"));
    let mut cache = repriseapp::thumbs::open_cache(1 << 20).expect("the session's");
    let pixels = [255; 4 * 8 * 4];
    let thumb = reprisefs::thumbnails::Rgba { width: 8, height: 4, pixels: &pixels };
    cache.put(&path, &std::fs::metadata(&path).expect("stat"), 128, thumb, None);
    match read() {
        Loaded::Picture(c) => assert_eq!((c.width, c.height), (8, 4)),
        _ => panic!("the thumbnail"),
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
