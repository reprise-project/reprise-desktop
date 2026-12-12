//! A process with an SVG decoder set draws every SVG icon through it, never itself.

use reprisekit::icontheme::{
    IconCache, IconTheme, SvgDrawn, decode, decode_bytes, decode_bytes_at, load_icon,
    set_svg_decoder,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

const GREEN: u32 = 0xFF00_FF00;
const BLUE: u32 = 0xFF00_00FF;

const RED: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="red"/></svg>"#;

/// The sizes and `images` flag of each call to [`green`], but for `later`, `never`, `blue` and
/// the `held-once` files.
static ASKED: Mutex<Vec<(Vec<u32>, bool)>> = Mutex::new(Vec::new());
static LATER_ASKED: AtomicU32 = AtomicU32::new(0);
static NEVER_ASKED: AtomicU32 = AtomicU32::new(0);
static HELD_ONCE: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());
/// Held by each test whose decoder holds an icon: a hold has every cache forget its misses.
static HOLDS: Mutex<()> = Mutex::new(());

fn hold_alone() -> MutexGuard<'static, ()> {
    HOLDS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Paints every size green, and `blue` blue; refuses `refuse` and answers `short` with too few
/// pixels. Draws nothing for `never`, and nothing yet the first time it is asked for `later` or
/// a file starting `held-once`.
fn green(file: &[u8], sizes: &[u32], images: bool) -> SvgDrawn {
    match file {
        b"never" => {
            NEVER_ASKED.fetch_add(1, Ordering::SeqCst);
            return Err(None);
        }
        b"later" if LATER_ASKED.fetch_add(1, Ordering::SeqCst) == 0 => {
            return Err(Some(Duration::ZERO));
        }
        b"later" | b"blue" => {}
        _ if file.starts_with(b"held-once") => {
            let mut held = HELD_ONCE.lock().unwrap();
            if !held.iter().any(|f| f == file) {
                held.push(file.to_vec());
                return Err(Some(Duration::ZERO));
            }
        }
        _ => ASKED.lock().unwrap().push((sizes.to_vec(), images)),
    }
    let draw = |px: u32| match file {
        b"refuse" => Err("refused".into()),
        b"short" => Ok(vec![GREEN; 1]),
        b"blue" => Ok(vec![BLUE; (px * px) as usize]),
        _ => Ok(vec![GREEN; (px * px) as usize]),
    };
    Ok(sizes.iter().map(|&px| draw(px)).collect())
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("reprisekit-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn centre(file: &[u8], px: u32) -> Option<u32> {
    let half = px as i32 / 2;
    decode_bytes(Path::new("a.svg"), file, px, true).map(|c| c.get(half, half))
}

#[test]
fn a_process_with_an_svg_decoder_draws_every_svg_icon_through_it() {
    set_svg_decoder(green);
    let p = Path::new("red.svg");
    assert_eq!(
        decode_bytes(p, RED, 16, false).map(|c| c.get(8, 8)),
        Some(GREEN),
        "a red SVG comes back as the decoder drew it"
    );
    assert_eq!(
        centre(b"<not an svg", 16),
        Some(GREEN),
        "a file the process could not draw is the decoder's to refuse"
    );
    assert_eq!(centre(b"refuse", 16), None, "the decoder's refusal holds");
    assert_eq!(centre(b"short", 16), None, "too few pixels are refused");
    let drawn = decode_bytes_at(p, RED, &[16, 0, 32, 2000], true);
    let sides: Vec<_> = drawn.iter().map(|c| c.as_ref().map(|c| c.width)).collect();
    assert_eq!(sides, [Some(16), None, Some(32), None]);
    let dir = temp_dir("svg-decoder");
    let file = dir.join("red.svg");
    std::fs::write(&file, RED).unwrap();
    assert_eq!(decode(&file, 24).map(|c| c.get(12, 12)), Some(GREEN));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        *ASKED.lock().unwrap(),
        [
            (vec![16], false),
            (vec![16], true),
            (vec![16], true),
            (vec![16], true),
            (vec![16, 32], true),
            (vec![24], true),
        ],
        "one call per icon, every size that fits in it"
    );
}

#[test]
fn an_icon_the_decoder_could_not_draw_yet_is_asked_for_again_once_it_can() {
    let _alone = hold_alone();
    set_svg_decoder(green);
    let dir = temp_dir("svg-later");
    let mut cache = IconCache::new(IconTheme::load("none", std::slice::from_ref(&dir)));
    let path = |name: &str| {
        let file = dir.join(name);
        std::fs::write(&file, name.trim_end_matches(".svg")).unwrap();
        file.to_str().unwrap().to_owned()
    };
    let (later, never) = (path("later.svg"), path("never.svg"));
    assert_eq!(cache.get(&later, 16), None, "not drawn yet");
    assert_eq!(cache.get(&later, 16).map(|c| c.get(8, 8)), Some(GREEN));
    assert_eq!(cache.get(&never, 16), None);
    assert_eq!(cache.get(&never, 16), None);
    assert_eq!(
        NEVER_ASKED.load(Ordering::SeqCst),
        1,
        "a decoder that never draws is asked once per icon"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_theme_icon_the_decoder_could_not_draw_yet_takes_no_other_file_meanwhile() {
    let _alone = hold_alone();
    set_svg_decoder(green);
    let (first, second) = (temp_dir("svg-held-first"), temp_dir("svg-held-second"));
    std::fs::write(first.join("app.svg"), "held-once-app").unwrap();
    std::fs::write(second.join("app.svg"), "blue").unwrap();
    let roots = [first.clone(), second.clone()];
    let mut cache = IconCache::new(IconTheme::load("none", &roots));
    assert_eq!(
        cache.get("app", 16),
        None,
        "the second root's file does not stand in"
    );
    assert_eq!(
        cache.get("app", 16).map(|c| c.get(8, 8)),
        Some(GREEN),
        "the first root's file is drawn once the decoder can"
    );
    std::fs::remove_dir_all(&first).unwrap();
    std::fs::remove_dir_all(&second).unwrap();
}

#[test]
fn a_guessed_name_the_decoder_could_not_draw_yet_is_not_refused() {
    let _alone = hold_alone();
    set_svg_decoder(green);
    let dir = temp_dir("svg-held-guess");
    std::fs::write(dir.join("guess.svg"), "held-once-guess").unwrap();
    let mut cache = IconCache::new(IconTheme::load("none", std::slice::from_ref(&dir)));
    assert!(cache.has_unread("guess"));
    let theme = cache.theme();
    let loaded: Vec<_> = (cache.take_wanted().into_iter())
        .map(|(name, px)| {
            let icon = load_icon(&theme, &name, px, cache.scale());
            (name, px, icon)
        })
        .collect();
    assert_eq!(loaded.len(), 1);
    assert!(loaded[0].2.is_none(), "not drawn yet");
    cache.put_icons(&theme, loaded);
    assert!(cache.take_refused().is_empty(), "the guess stands");
    assert!(cache.has_unread("guess"));
    std::fs::remove_dir_all(&dir).unwrap();
}
