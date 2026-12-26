//! Pinned image hashes in `tests/pins/<name>.txt`, drawn with [`fonts`]. CONTRIBUTING.md covers
//! blessing them, `scripts/pin-env` and `REPRISE_TEST_STRICT`.
use crate::glass::{Mode, Settings};
use crate::theme::Theme;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static STRAYS: RefCell<Vec<Box<str>>> = const { RefCell::new(Vec::new()) };
    static CUTS: RefCell<Option<Vec<Cut>>> = const { RefCell::new(None) };
    static SHORTENED: RefCell<Option<Vec<Shortened>>> = const { RefCell::new(None) };
    static FILLED: Cell<u64> = const { Cell::new(0) };
    static UNFIT: RefCell<Option<Unfit>> = const { RefCell::new(None) };
}

/// FNV-1a over `c`'s device px.
pub fn hash(c: &crate::raster::Canvas) -> u64 {
    c.pixels.iter().fold(0xcbf2_9ce4_8422_2325, |h, &px| {
        px.to_le_bytes().iter().fold(h, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
    })
}

/// By surface, how and text: the count, and where the first was.
type Unfit = BTreeMap<String, (u32, String)>;

/// Text cut to an ellipsis, from [`shortened_text`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortened {
    pub text: String,
    /// What it was cut to, px at scale 1.
    pub width: i32,
    pub px: u32,
}

/// Runs `f`; also returns every text this thread cut to an ellipsis in it
/// ([`crate::text::TextRenderer::ellipsize`]), drawn or only measured.
pub fn shortened_text<T>(f: impl FnOnce() -> T) -> (T, Vec<Shortened>) {
    let outer = SHORTENED.replace(Some(Vec::new()));
    let r = f();
    let cut = SHORTENED.replace(outer).unwrap_or_default();
    (r, cut)
}

/// Takes what [`shortened_text`] has noted so far in the `f` it is running.
pub fn take_shortened() -> Vec<Shortened> {
    SHORTENED.with_borrow_mut(|c| c.as_mut().map(std::mem::take).unwrap_or_default())
}

pub(crate) fn shortened(text: &str, width: i32, px: u32) {
    SHORTENED.with_borrow_mut(|c| {
        if let Some(c) = c {
            c.push(Shortened { text: text.into(), width, px });
        }
    });
}

/// Runs `f` on a thread whose fonts are those of a machine without Tahoma, as Debian and Ubuntu
/// install it: UI text falls back to DejaVu Sans Book, the widest face CI has.
pub fn without_tahoma<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|s| {
        s.spawn(|| {
            crate::text::hide_tahoma();
            f()
        })
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
    })
}

/// Text whose ink its rect cut, from [`clipped_ink`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    pub text: String,
    /// Logical px.
    pub rect: crate::raster::Rect,
    /// The font size, logical px.
    pub px: u32,
    /// Device px of ink cut above or below `rect`.
    pub rows: u32,
    /// Device px of ink cut beside `rect`, within its rows.
    pub cols: u32,
}

/// Runs `f`; also returns every line of text drawn in it whose ink its rect cut. A line clipped
/// only by a scrolled view, or shortened with an ellipsis, does not count.
pub fn clipped_ink<T>(f: impl FnOnce() -> T) -> (T, Vec<Cut>) {
    let outer = CUTS.replace(Some(Vec::new()));
    let r = f();
    let cuts = CUTS.replace(outer).unwrap_or_default();
    (r, cuts)
}

/// Runs `f`; also returns how many device px its plain fills wrote, a px filled twice counted
/// twice. 0 without debug assertions.
pub fn filled_px<T>(f: impl FnOnce() -> T) -> (T, u64) {
    let was = FILLED.get();
    let r = f();
    (r, FILLED.get() - was)
}

/// `r` is in device px.
#[inline]
pub(crate) fn filled(r: crate::raster::Rect) {
    if cfg!(debug_assertions) {
        FILLED.set(FILLED.get() + r.width as u64 * r.height as u64);
    }
}

/// Draws each look at 100-200% text and scale 1 and 2 (`draw` scales the theme) and fails on a line
/// whose ink its rect cut above or below. Returns the hashes at 100%, named "<look> <scale>".
pub fn keeps_tall_ink(
    looks: &[(crate::interface::Interface, crate::theme::Theme)],
    draw: impl Fn(&crate::theme::Theme, i32) -> crate::raster::Canvas,
) -> Vec<(String, u64)> {
    fonts();
    let (mut cut, mut hashes) = (Vec::new(), Vec::new());
    for (i, base) in looks {
        for pct in [100, 125, 150, 175, 200] {
            let theme = base.with_text_size(pct);
            for s in [1, 2] {
                let (c, cuts) = clipped_ink(|| draw(&theme, s));
                let cuts = cuts.into_iter().filter(|c| c.rows > 0);
                cut.extend(cuts.map(|c| (*i, pct, s, c.text, c.rows)));
                if pct == 100 {
                    hashes.push((format!("{i:?} {s}"), fnv(&c)));
                }
            }
        }
    }
    assert_eq!(cut, Vec::new(), "(look, text size, scale, line, rows cut)");
    hashes
}

/// Takes what [`clipped_ink`] has noted so far, so a caller can tell which part of `f` cut it.
pub fn take_clipped() -> Vec<Cut> {
    CUTS.with_borrow_mut(|c| c.as_mut().map(std::mem::take).unwrap_or_default())
}

pub(crate) fn watching_clips() -> bool {
    CUTS.with_borrow(Option::is_some)
}

pub(crate) fn clipped(cut: Cut) {
    CUTS.with_borrow_mut(|c| {
        if let Some(c) = c {
            c.push(cut);
        }
    });
}

/// Books what [`unfit_without_tahoma`]'s `draw` cut since the last call to the surface `name`;
/// nothing outside it.
pub fn surface_drawn(name: &str) {
    let cuts = take_clipped();
    let short = take_shortened();
    UNFIT.with_borrow_mut(|found| {
        let Some(found) = found else { return };
        for c in cuts {
            let r = c.rect;
            let at = format!(
                "{} px in {}x{} at ({}, {}): {} px cut above or below, {} beside",
                c.px, r.width, r.height, r.x, r.y, c.rows, c.cols
            );
            let key = format!("{name} cut {:?}", c.text);
            found.entry(key).or_insert((0, at)).0 += 1;
        }
        for s in short {
            let at = format!("{} px into {} px", s.px, s.width);
            let key = format!("{name} ellipsized {:?}", s.text);
            found.entry(key).or_insert((0, at)).0 += 1;
        }
    });
}

fn unfit(draw: &(impl Fn() + Sync)) -> Unfit {
    fonts();
    let outer = UNFIT.replace(Some(Unfit::new()));
    clipped_ink(|| shortened_text(draw));
    UNFIT.replace(outer).unwrap_or_default()
}

/// Runs `draw` with the test fonts' Tahoma and [`without_tahoma`], and lists each line DejaVu Sans
/// cuts more often: `(key, where)`, the key naming the surface ([`surface_drawn`]), how, the text
/// and the extra count.
pub fn unfit_without_tahoma(draw: impl Fn() + Sync) -> Vec<(String, String)> {
    let (tahoma, dejavu) = std::thread::scope(|s| {
        let tahoma = s.spawn(|| unfit(&draw));
        let dejavu = without_tahoma(|| unfit(&draw));
        let tahoma = tahoma.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
        (tahoma, dejavu)
    });
    dejavu
        .into_iter()
        .filter_map(|(key, (n, at))| {
            let had = tahoma.get(&key).map_or(0, |t| t.0);
            (n > had).then(|| (format!("{key} x{}", n - had), at))
        })
        .collect()
}

/// Fails on keys of `found` missing from the list at `path` and on listed ones no longer found, or
/// rewrites it under `REPRISE_BLESS`. A listed line may end in `  # why`, which a rewrite keeps.
#[track_caller]
pub fn check_list(path: &Path, found: &[(String, String)], what: &str) {
    use std::fmt::Write as _;
    let listed = std::fs::read_to_string(path).unwrap_or_default();
    let key_of = |l: &str| l.split_once("  #").map_or(l, |(k, _)| k).trim_end().to_string();
    let listed: Vec<(String, &str)> =
        listed.lines().filter(|l| !l.trim().is_empty()).map(|l| (key_of(l), l)).collect();
    if std::env::var_os("REPRISE_BLESS").is_some_and(|v| v != "0") {
        let mut text = String::new();
        for (key, _) in found {
            let kept = listed.iter().find(|(k, _)| k == key).map(|(_, l)| *l);
            writeln!(text, "{}", kept.unwrap_or(key)).unwrap();
        }
        let had = std::fs::read_to_string(path).ok();
        if had.as_deref() != Some(text.as_str()) && (had.is_some() || !text.is_empty()) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        return;
    }
    let mut msg = String::new();
    for (key, at) in found {
        if !listed.iter().any(|(k, _)| k == key) {
            writeln!(msg, "  not listed: {key}, {at}").unwrap();
        }
    }
    for (key, _) in &listed {
        if !found.iter().any(|(k, _)| k == key) {
            writeln!(msg, "  listed, no longer found: {key}").unwrap();
        }
    }
    assert!(
        msg.is_empty(),
        "{what} differ from {}:\n{msg}REPRISE_BLESS=1 under `scripts/pin-env` rewrites it",
        path.display()
    );
}

/// Glass at its defaults in `mode`.
pub fn glass(mode: Mode) -> Settings {
    Settings { mode, ..Settings::default() }
}

pub fn glass_theme(mode: Mode) -> Theme {
    crate::interfaces::glass(&glass(mode))
}

const STRAYS_KEPT: usize = 16;

/// The `scripts/test-fonts.sh` directory. Panics without it, and on any glyph this thread draws,
/// before or after the call, from a font outside the set.
#[track_caller]
pub fn fonts() -> PathBuf {
    arm(crate::text::test_fonts())
}

#[track_caller]
fn arm(test_fonts: Result<PathBuf, Option<PathBuf>>) -> PathBuf {
    let dir = match test_fonts {
        Ok(dir) => dir,
        Err(None) => panic!(
            "pixel pins draw only with the test fonts: run under `scripts/pin-env`, or set \
             REPRISE_TEST_FONTS=$(scripts/test-fonts.sh)"
        ),
        Err(Some(dir)) => panic!(
            "REPRISE_TEST_FONTS={} lacks the test fonts (no Tahoma): point it at \
             $(scripts/test-fonts.sh), or run under `scripts/pin-env`",
            dir.display()
        ),
    };
    let strays = STRAYS.take();
    assert!(
        strays.is_empty(),
        "a pin drew with fonts outside the test set (run it under `scripts/pin-env`):\n  {}",
        strays.join("\n  ")
    );
    ARMED.set(true);
    dir
}

/// Notes a glyph from a font outside the test set: a panic once [`fonts`] ran on this thread, else
/// kept for it.
pub(crate) fn stray(face: &str) {
    assert!(
        !ARMED.get(),
        "a pin drew with a font outside the test set (run it under `scripts/pin-env`): {face}"
    );
    STRAYS.with_borrow_mut(|s| {
        if s.len() < STRAYS_KEPT && !s.iter().any(|f| **f == *face) {
            s.push(face.into());
        }
    });
}

/// Whether `px` is text in `ink`: within a quarter of the range per channel, so a stem's core
/// counts and its blended edge does not.
pub fn inks(px: u32, ink: crate::theme::Color) -> bool {
    let want = ink.argb();
    [16, 8, 0].into_iter().all(|sh| ((px >> sh) & 0xFF).abs_diff((want >> sh) & 0xFF) <= 0x40)
}

/// For a test that cannot run on this machine: panics under `REPRISE_TEST_STRICT`, else prints
/// `reason`. `reprisebus::testbus::skipped` is its twin.
#[track_caller]
pub fn skipped(reason: &str) {
    let strict = std::env::var_os("REPRISE_TEST_STRICT").is_some_and(|v| v != "0");
    assert!(!strict, "REPRISE_TEST_STRICT is set, so this test may not skip: {reason}");
    eprintln!("skipped: {reason}");
}

/// [`skipped`], then returns from the calling test. `skip!(face "Segoe UI")` is for a font CI does
/// not install: it returns even under `REPRISE_TEST_STRICT`.
#[cfg(test)]
macro_rules! skip {
    (face $face:expr) => {{
        eprintln!("skipped: no {} installed", $face);
        return;
    }};
    ($reason:expr) => {{
        $crate::pins::skipped($reason);
        return;
    }};
}
#[cfg(test)]
pub(crate) use skip;

/// A pin's value: FNV-1a over scale, device size and every device px.
pub fn fnv(c: &crate::raster::Canvas) -> u64 {
    let (w, h) = c.device_size();
    fnv_words([c.scale() as u32, w, h].into_iter().chain(c.pixels.iter().copied()))
}

/// [`fnv`] of the device px under logical rect `r`, 0 for those outside `c`.
pub fn fnv_in(c: &crate::raster::Canvas, r: crate::raster::Rect) -> u64 {
    let s = c.scale();
    let r = r.scaled(s);
    let (dw, dh) = c.device_size();
    let px = move |x: i32, y: i32| {
        if (0..dw as i32).contains(&x) && (0..dh as i32).contains(&y) {
            c.pixels[y as usize * dw as usize + x as usize]
        } else {
            0
        }
    };
    let words = (r.y..r.bottom()).flat_map(move |y| (r.x..r.right()).map(move |x| px(x, y)));
    fnv_words([s as u32, r.width as u32, r.height as u32].into_iter().chain(words))
}

fn fnv_words(words: impl Iterator<Item = u32>) -> u64 {
    words
        .flat_map(u32::to_le_bytes)
        .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The calling crate's directory, for its pin files and fixtures.
#[macro_export]
macro_rules! crate_dir {
    () => {
        $crate::pins::crate_dir(env!("CARGO_MANIFEST_DIR"))
    };
}

/// [`crate_dir!`](crate::crate_dir) with the caller's compile-time directory as `compiled`.
#[doc(hidden)]
pub fn crate_dir(compiled: &str) -> PathBuf {
    // At run time: a unit reused from a copied target/ has another checkout's CARGO_MANIFEST_DIR
    // compiled in, and would read and write there.
    std::env::var_os("CARGO_MANIFEST_DIR").map_or_else(|| compiled.into(), PathBuf::from)
}

/// [`check_file`](crate::pins::check_file) on `tests/pins/NAME.txt` of the calling crate.
#[macro_export]
macro_rules! check_pins {
    ($name:expr, $got:expr) => {
        $crate::pins::check_file(
            &$crate::crate_dir!().join(format!("tests/pins/{}.txt", $name)),
            $got,
        )
    };
}

#[cfg(test)]
#[track_caller]
pub(crate) fn check(name: &str, got: &[(String, u64)]) {
    crate::check_pins!(name, got);
}

/// [`check`] without each `Onyx` row that is the picture of the `Glass` row with the same rest.
#[cfg(test)]
#[track_caller]
pub(crate) fn check_onyx_apart(name: &str, got: &[(String, u64)]) {
    let as_glass = |(key, hash): &(String, u64)| {
        key.strip_prefix("Onyx").is_some_and(|rest| {
            got.iter().any(|(k, h)| h == hash && k.strip_prefix("Glass") == Some(rest))
        })
    };
    let own: Vec<_> = got.iter().filter(|row| !as_glass(row)).cloned().collect();
    check(name, &own);
}

/// Where `key` has its scale: at the last `@1`, `x1` or `s1`, else at the last 1 or 2 in a word of
/// its own.
fn scale_at(key: &str) -> Option<usize> {
    let key = format!(" {key} ");
    let last = |marks: &[&str]| {
        let marks = marks.iter().flat_map(|m| [1, 2].map(|n| format!("{m}{n} ")));
        marks.filter_map(|m| Some(key.rfind(&m)? + m.len() - 3)).max()
    };
    last(&["@", " x", "-x", " s"]).or_else(|| last(&[" "]))
}

/// A pin file: `KEY HASH`, or `KEY HASH HASH` for scale 1 and 2 of two keys that differ only there.
fn lines_of(name: &str, got: &[(String, u64)]) -> String {
    use std::fmt::Write as _;
    let drawn: HashMap<&str, u64> = got.iter().map(|(k, h)| (k.as_str(), *h)).collect();
    let mut keys = HashSet::new();
    let mut once = |key: &str| {
        assert!(keys.insert(key.to_string()), "{name}: key {key:?} is drawn twice");
    };
    let mut text = String::new();
    for (key, hash) in got {
        once(key);
        let pair = scale_at(key).and_then(|i| {
            let (before, after) = (&key[..i], &key[i + 1..]);
            let at = |n: u8| drawn.get(format!("{before}{n}{after}").as_str());
            let before = before.strip_suffix(['@', 'x', 's']).unwrap_or(before);
            let line = format!("{}{after}", before.trim_end_matches([' ', '-']));
            Some((&key[i..=i], line.trim_start().to_string(), at(1)?, at(2)?))
        });
        match pair {
            None => writeln!(text, "{key} {hash:016x}").unwrap(),
            Some(("1", line, one, two)) => {
                once(&line);
                writeln!(text, "{line} {one:016x} {two:016x}").unwrap();
            }
            Some(_) => {}
        }
    }
    text
}

/// Each hash in a pin file's text, with the name of its picture.
fn pictures(text: &str) -> Vec<(String, u64)> {
    let split = |l: &str| {
        let (key, hash) = l.rsplit_once(' ')?;
        let hash = (hash.len() == 16).then(|| u64::from_str_radix(hash, 16).ok())??;
        Some((key.to_string(), hash))
    };
    let mut out = Vec::new();
    for (key, hash) in text.lines().filter_map(split) {
        if let Some((key, one)) = split(&key) {
            out.extend([(format!("{key} at scale 1"), one), (format!("{key} at scale 2"), hash)]);
        } else {
            out.push((key, hash));
        }
    }
    out
}

/// Fails on every picture whose hash differs from the pin file at `path`, or rewrites it with `got`
/// under `REPRISE_BLESS`.
#[track_caller]
pub fn check_file(path: &Path, got: &[(String, u64)]) {
    use std::fmt::Write as _;
    fonts();
    let text = lines_of(&path.file_stem().unwrap_or_default().to_string_lossy(), got);
    let file = std::fs::read_to_string(path).unwrap_or_default();
    if file == text {
        return;
    }
    if std::env::var_os("REPRISE_BLESS").is_some_and(|v| v != "0") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        return;
    }
    let (pinned, got) = (pictures(&file), pictures(&text));
    let pinned_of = |key: &str| pinned.iter().find(|(k, _)| k == key).map(|p| p.1);
    let mut msg = String::new();
    for (key, hash) in &got {
        match pinned_of(key) {
            Some(want) if want == *hash => {}
            Some(want) => writeln!(msg, "  {key}: pinned {want:016x}, drawn {hash:016x}").unwrap(),
            None => writeln!(msg, "  {key}: not pinned, drawn {hash:016x}").unwrap(),
        }
    }
    for (key, _) in &pinned {
        if !got.iter().any(|(k, _)| k == key) {
            writeln!(msg, "  {key}: pinned, no longer drawn").unwrap();
        }
    }
    assert!(
        msg.is_empty(),
        "{} differs:\n{msg}REPRISE_BLESS=1 under `scripts/pin-env` rewrites it",
        path.display()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "REPRISE_TEST_FONTS=$(scripts/test-fonts.sh)")]
    fn a_pin_without_the_test_fonts_refuses() {
        arm(Err(None));
    }

    #[test]
    #[should_panic(expected = "REPRISE_TEST_FONTS=/nowhere lacks the test fonts")]
    fn a_pin_with_a_test_fonts_dir_lacking_tahoma_refuses() {
        arm(Err(Some(PathBuf::from("/nowhere"))));
    }

    #[test]
    #[should_panic(expected = "a pin drew with fonts outside the test set")]
    fn a_stray_glyph_before_the_pin_fails_it() {
        stray("Trebuchet MS (/usr/share/fonts/trebuc.ttf) for [\"Trebuchet MS\"]");
        check("never_written", &[]);
    }

    #[test]
    fn scale_2_canvases_differing_in_one_odd_device_pixel_hash_apart() {
        let a = crate::raster::Canvas::with_scale(4, 3, 2);
        let mut b = a.clone();
        let dw = a.device_size().0 as usize;
        b.pixels[3 * dw + 5] = 0xff00_0000;
        assert_ne!(fnv(&a), fnv(&b), "device pixel (5, 3) is in the hash");
    }

    #[test]
    fn two_pictures_that_differ_only_in_the_scale_are_one_line_with_a_name_each() {
        for (keys, line) in [
            ("High Contrast #2 Caption @N", "High Contrast #2 Caption"),
            ("Onyx@N 2 rows 1", "Onyx 2 rows 1"),
            ("255 chars 100% xN open", "255 chars 100% open"),
            ("classic-100-xN", "classic-100"),
            ("Bottom sN Hot", "Bottom Hot"),
            ("Blue 2 unit N", "Blue 2 unit"),
            ("N dark=false", "dark=false"),
        ] {
            let got = [("1", 10), ("2", 11)].map(|(n, hash)| (keys.replace('N', n), hash));
            let text = lines_of("", &got);
            assert_eq!(text, format!("{line} 000000000000000a 000000000000000b\n"));
            let named = [(format!("{line} at scale 1"), 10), (format!("{line} at scale 2"), 11)];
            assert_eq!(pictures(&text), named);
        }
        let schemes = [("High Contrast #1".into(), 10), ("High Contrast #2".into(), 11)];
        assert_eq!(pictures(&lines_of("", &schemes)), schemes);
    }
}
