use reprisekit::icontheme::{png_to_canvas, png_to_canvas_resampled};
use reprisekit::raster::{Canvas, to_png};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "../src/icontheme/interlaced_png.rs"]
mod interlaced_png;

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grew(by: usize) {
    let now = LIVE.fetch_add(by, Ordering::Relaxed) + by;
    PEAK.fetch_max(now, Ordering::Relaxed);
}

// SAFETY: every call goes to `System` unchanged; only the byte counts are kept.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        // SAFETY: the caller's contract for `alloc`, passed through.
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            grew(l.size());
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        // SAFETY: the caller's contract for `dealloc`, passed through.
        unsafe { System.dealloc(p, l) }
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller's contract for `realloc`, passed through.
        let q = unsafe { System.realloc(p, l, size) };
        if !q.is_null() {
            LIVE.fetch_sub(l.size(), Ordering::Relaxed);
            grew(size);
        }
        q
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// Taken by each test, so one test's bytes never count in another's peak.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// The peak bytes `f` holds live above what was live before it.
fn peak_of<T>(f: impl FnOnce() -> T) -> (usize, T) {
    let base = LIVE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let out = f();
    (PEAK.load(Ordering::Relaxed) - base, out)
}

#[test]
fn a_4096_px_png_shrunk_to_48_holds_a_few_rows_and_not_the_whole_picture() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let png = {
        let mut c = Canvas::new(4096, 4096);
        c.pixels.fill(0xFF33_6699);
        to_png(&c)
    };
    let (whole, a) = peak_of(|| png_to_canvas(&png, 4096).unwrap().resample_box(48, 48));
    let (rows, b) = peak_of(|| png_to_canvas_resampled(&png, 4096, |_, _| (48, 48)).unwrap());
    eprintln!("peak live bytes: whole decode {whole}, row decode {rows}");
    assert!(a.pixels == b.pixels, "both give the same picture");
    assert!(
        whole > 64 << 20,
        "a whole decode holds over 64 MiB, got {whole}"
    );
    assert!(rows < 4 << 20, "a row decode holds under 4 MiB, got {rows}");
}

#[test]
fn an_interlaced_4096_px_png_shrunk_to_32_holds_only_its_first_pass() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let side = 4096u32;
    let grey: Vec<u8> = (0..side * side)
        .map(|i| (i % side * 255 / side) as u8)
        .collect();
    let png = interlaced_png::interlaced_png(side, side, 1, &grey);
    drop(grey);
    let (held, got) = peak_of(|| png_to_canvas_resampled(&png, 8192, |_, _| (32, 32)).unwrap());
    eprintln!("peak live bytes: interlaced decode {held}");
    assert_eq!((got.width, got.height), (32, 32));
    assert_eq!(got.get(0, 0) >> 24, 0xFF, "an opaque picture");
    assert!(
        held < 4 << 20,
        "an interlaced decode holds under 4 MiB, got {held}"
    );
}
