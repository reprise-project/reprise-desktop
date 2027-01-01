//! Pointer images from the `[cursor]` theme, kept per name and scale and read on file jobs: until a
//! read lands the pointer keeps its last picture. A name the theme lacks falls back to "default",
//! then to a drawn arrow.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use reprisekit::cursortheme::{self, Image, Theme};
use reprisekit::icon::IconSource;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{Id, memory::MemoryRenderBuffer},
            utils::CommitCounter,
        },
    },
    reexports::calloop::RegistrationToken,
    utils::{Logical, Point, Transform},
};

use crate::compositor::State;

/// The shortest a picture of an animated pointer stays, for a file that says less.
const MIN_DELAY_MS: u32 = 10;

#[derive(Clone)]
pub struct CursorImage {
    pub buffer: MemoryRenderBuffer,
    pub hotspot: Point<i32, Logical>,
    delay_ms: u32,
}

/// Has the pointer's next picture drawn when it is due, after a frame that drew an animated one.
/// A pointer that no screen shows is not drawn, so no timer runs for it.
pub fn arm_next(state: &mut State) {
    let Some(due) = state.cursors.due.take() else {
        return;
    };
    if let Some(armed) = state.cursors.timer.take() {
        state.handle.remove(armed);
    }
    let wait = due.saturating_duration_since(Instant::now());
    let timer = crate::timers::once(&state.handle, wait, |state| {
        state.cursors.timer = None;
        state.redraw_cursor();
    });
    state.cursors.timer = Some(timer);
}

/// Reads the theme the config names. The pointer keeps its picture until then.
pub fn load(state: &mut State) {
    let picked = state.config.cursor.effective();
    state.spawn_fs_job(move || {
        let theme = Theme::read(&picked.0, &cursortheme::roots());
        Box::new(move |state| {
            // Another may have been picked meanwhile.
            if state.config.cursor.effective() == picked {
                state.cursors.take(theme, picked.1);
                state.redraw_cursor();
                state.sync_x11_cursor();
            }
        })
    });
}

/// Reads what the last frames had no picture of, one job at a time: a disk that does not answer
/// holds one thread.
pub fn read_wanted(state: &mut State) {
    let c = &mut state.cursors;
    if c.reading || c.wanted.is_empty() {
        return;
    }
    c.reading = true;
    let wanted = std::mem::take(&mut c.wanted);
    let read = move |theme: &Theme, size| -> Vec<_> {
        let of = |(name, scale): Key| {
            let pictures = pictures(theme, &name, scale, size);
            ((name, scale), Some(pictures))
        };
        wanted.into_iter().map(of).collect()
    };
    with_theme(state, read, |state, pictures| {
        state.cursors.reading = false;
        state.cursors.loaded.extend(pictures);
        state.redraw_cursor();
    });
}

/// `read` runs on a file job with the theme shown and the pointer's size, then `land` on the loop
/// unless another theme landed meanwhile.
pub fn with_theme<T: Send + 'static>(
    state: &mut State,
    read: impl FnOnce(&Theme, u32) -> T + Send + 'static,
    land: impl FnOnce(&mut State, T) + Send + 'static,
) {
    let (theme, size) = (state.cursors.theme.clone(), state.cursors.size);
    state.spawn_fs_job(move || {
        let got = read(&theme, size);
        Box::new(move |state| {
            if Arc::ptr_eq(&theme, &state.cursors.theme) {
                land(state, got);
            }
        })
    });
}

type Key = (String, i32);

pub struct Cursors {
    theme: Arc<Theme>,
    size: u32,
    /// None while its pictures are read.
    loaded: HashMap<Key, Option<Vec<CursorImage>>>,
    wanted: Vec<Key>,
    /// Also until the first theme lands.
    reading: bool,
    last: Option<CursorImage>,
    /// An animated pointer keeps its first picture.
    pub still: bool,
    /// What the turns of every animated pointer count from.
    started: Instant,
    /// When the animated pointer last drawn has its next picture, until [`arm_next`] takes it.
    due: Option<Instant>,
    resized: VecDeque<Resized>,
    timer: Option<RegistrationToken>,
    /// The image a running drag shows instead: drag cursors have xcursor names no `CursorIcon` has.
    pub drag: Option<&'static str>,
}

/// How many are kept: more than the screens that mirror one another at scales of their own.
const RESIZED: usize = 4;

struct Resized {
    of: (Id, CommitCounter),
    size: (i32, i32),
    buffer: MemoryRenderBuffer,
}

impl Cursors {
    pub fn new(config: &crate::config::Config) -> Cursors {
        Cursors {
            theme: Arc::default(),
            size: config.cursor.effective().1,
            loaded: HashMap::new(),
            wanted: Vec::new(),
            reading: true,
            last: None,
            still: config.effects.reduce_motion,
            started: Instant::now(),
            due: None,
            resized: VecDeque::new(),
            timer: None,
            drag: None,
        }
    }

    fn take(&mut self, theme: Theme, size: u32) {
        (self.theme, self.size) = (Arc::new(theme), size);
        self.loaded.clear();
        self.wanted.clear();
        self.reading = false;
    }

    pub fn has(&self, name: &str) -> bool {
        !self.theme.files(name).is_empty()
    }

    pub fn get(&mut self, name: &str, scale: i32) -> CursorImage {
        let key = (name.to_string(), scale);
        let Some(Some(pictures)) = self.loaded.get(&key) else {
            if !self.loaded.contains_key(&key) {
                self.loaded.insert(key.clone(), None);
                self.wanted.push(key);
            }
            return self.last.get_or_insert_with(|| drawn_arrow(self.size, scale)).clone();
        };
        let mut shown = 0;
        if pictures.len() > 1 && !self.still {
            let delays: Vec<u32> = pictures.iter().map(|p| p.delay_ms).collect();
            let now = Instant::now();
            let (picture, left) = turn(&delays, now - self.started);
            shown = picture;
            self.due = Some(now + left);
        }
        self.last.insert(pictures[shown].clone()).clone()
    }

    /// The pointer image `of`, which `read` gives, at `size` in device pixels. The same buffer
    /// again while neither changes, so its plane only moves.
    pub fn resized(
        &mut self,
        of: (Id, CommitCounter),
        size: (i32, i32),
        read: impl FnOnce() -> Option<IconSource>,
    ) -> Option<MemoryRenderBuffer> {
        if let Some(kept) = self.resized.iter().find(|r| r.of == of && r.size == size) {
            return Some(kept.buffer.clone());
        }
        let pixels = stretched(&read()?, size);
        let argb = Fourcc::Argb8888;
        let buffer =
            MemoryRenderBuffer::from_slice(&pixels, argb, size, 1, Transform::Normal, None);
        self.resized.truncate(RESIZED - 1);
        self.resized.push_front(Resized { of, size, buffer: buffer.clone() });
        Some(buffer)
    }
}

/// `name`'s pictures at `scale`, for a pointer of `size`.
fn pictures(theme: &Theme, name: &str, scale: i32, size: u32) -> Vec<CursorImage> {
    let of = |images: &[Image<'_>]| images.iter().map(|i| to_cursor(i, size)).collect();
    [name, "default"].iter().find_map(|n| first(theme, n, size * scale as u32, of)).unwrap_or_else(
        || {
            log::warn!("no {name:?} or default in the theme; drawing an arrow");
            vec![drawn_arrow(size, scale)]
        },
    )
}

/// What `of` makes of `name`'s pictures of the size nearest `size`, from the first of its files
/// that reads.
pub fn first<T>(theme: &Theme, name: &str, size: u32, of: impl Fn(&[Image<'_>]) -> T) -> Option<T> {
    theme.files(name).into_iter().find_map(|path| {
        let file = reprisefs::ops::read_regular(path, cursortheme::MAX_FILE).ok()?;
        cursortheme::images(&file, |s| nearest(s, size)).map(|images| of(&images))
    })
}

fn nearest(sizes: &[u32], size: u32) -> Option<u32> {
    sizes.iter().copied().min_by_key(|s| s.abs_diff(size))
}

/// Which of the pictures with these delays shows `since` the first of them came, and for how long
/// it still does.
fn turn(delays_ms: &[u32], since: Duration) -> (usize, Duration) {
    let round: u64 = delays_ms.iter().copied().map(u64::from).sum();
    let mut into = since.as_millis() as u64 % round;
    for (i, delay) in delays_ms.iter().copied().map(u64::from).enumerate() {
        if into < delay {
            return (i, Duration::from_millis(delay - into));
        }
        into -= delay;
    }
    unreachable!("less than a whole round is left");
}

/// The buffer scale is the image's nominal size over `base`: a theme without a size for the
/// output's scale draws its nearest one at the cursor's size, not at that image's.
fn to_cursor(image: &Image<'_>, base: u32) -> CursorImage {
    let scale = buffer_scale(image.size, base);
    let buffer = MemoryRenderBuffer::from_slice(
        image.pixels,
        Fourcc::Argb8888,
        (image.width as i32, image.height as i32),
        scale,
        Transform::Normal,
        None,
    );
    let (x, y) = image.hotspot;
    let hotspot = (x as i32 / scale, y as i32 / scale).into();
    CursorImage { buffer, hotspot, delay_ms: image.delay.max(MIN_DELAY_MS) }
}

/// `Argb8888` of `size`, each pixel mixed from the four nearest, as the GPU draws it.
fn stretched(image: &IconSource, size: (i32, i32)) -> Vec<u8> {
    let place = |i: i32, from: u32, to: i32| {
        let at = (f64::from(i) + 0.5) * f64::from(from) / f64::from(to) - 0.5;
        let inside = |v: f64| v.clamp(0.0, f64::from(from - 1)) as usize;
        (inside(at.floor()), inside(at.floor() + 1.0), at - at.floor())
    };
    let mut out = Vec::with_capacity(size.0 as usize * size.1 as usize * 4);
    for y in 0..size.1 {
        let (top, bottom, down) = place(y, image.height, size.1);
        for x in 0..size.0 {
            let (left, right, along) = place(x, image.width, size.0);
            for shift in [0, 8, 16, 24] {
                let of = |x: usize, y: usize| {
                    f64::from(image.pixels[y * image.width as usize + x] >> shift & 0xff)
                };
                let row = |y| of(left, y) * (1.0 - along) + of(right, y) * along;
                out.push((row(top) * (1.0 - down) + row(bottom) * down).round() as u8);
            }
        }
    }
    out
}

fn buffer_scale(image_size: u32, base: u32) -> i32 {
    (f64::from(image_size) / f64::from(base.max(1))).round().max(1.0) as i32
}

fn drawn_arrow(size: u32, scale: i32) -> CursorImage {
    let (width, height, pixels) = arrow(size * scale as u32);
    let image = Image { size: height, width, height, hotspot: (0, 0), delay: 0, pixels: &pixels };
    to_cursor(&image, size)
}

/// Its width, height and pixels.
fn arrow(size: u32) -> (u32, u32, Vec<u8>) {
    let h = size.max(8);
    let w = h * 2 / 3;
    let mut argb = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let row_w = if y < h * 2 / 3 { y.min(w) } else { 0 };
        for x in 0..row_w {
            let edge = x == 0 || x + 1 == row_w || y + 1 == h * 2 / 3;
            let v = if edge { 0xff } else { 0x00 };
            let i = ((y * w + x) * 4) as usize;
            argb[i..i + 4].copy_from_slice(&[v, v, v, 0xff]);
        }
    }
    (w, h, argb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;
    use std::path::Path;

    fn file(size: u32, delays: &[u32]) -> Vec<u8> {
        let pixels = vec![0xff; (size * size * 4) as usize];
        let image = |&delay| Image {
            size,
            width: size,
            height: size,
            hotspot: (0, 0),
            delay,
            pixels: &pixels,
        };
        cursortheme::file_of(&delays.iter().map(image).collect::<Vec<_>>())
    }

    fn put(root: &Path, cursor: &str, file: Vec<u8>) {
        root.file(format!("mine/cursors/{cursor}"), file);
    }

    fn mine(root: &Path, size: u32) -> Cursors {
        let mut cursors = Cursors::new(&Default::default());
        cursors.take(Theme::read("mine", &[root.into()]), size);
        cursors
    }

    #[test]
    fn a_pointer_whose_file_does_not_answer_keeps_the_last_picture() {
        use crate::fsjobs::Queue;
        use reprisebus::testsession::{StoppedMount, alone_with_mounts, dir};
        if !alone_with_mounts() {
            return;
        }
        let icons = dir().join("share/icons");
        for (cursor, hotspot) in [("default", (2, 1)), ("text", (1, 2))] {
            let (size, pixels) = (24, &[0xff; 36]);
            let image = Image { size, width: 3, height: 3, hotspot, delay: 0, pixels };
            put(&icons, cursor, cursortheme::file_of(&[image]));
        }
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        let mut mine = h.state.config.clone();
        mine.cursor.theme = "mine".into();
        let mut other = mine.clone();
        other.cursor.theme = "other".into();
        let spot = |s: &mut crate::compositor::State, name| s.cursors.get(name, 1).hotspot;
        crate::configwatch::reload(&mut h.state, mine.clone());
        let drawn = |h: &mut crate::harness::Harness, name, at: (i32, i32)| {
            reprisebus::testbus::until("the pointer's picture", || {
                h.dispatch();
                spot(&mut h.state, name) == at.into()
            });
        };
        drawn(&mut h, "default", (2, 1));
        let stopped = StoppedMount::over(&icons);
        for config in [None, Some(other.clone())] {
            if let Some(config) = config {
                crate::configwatch::reload(&mut h.state, config);
            }
            assert_eq!(spot(&mut h.state, "text"), (2, 1).into());
            h.dispatch();
        }
        assert_eq!(spot(&mut h.state, "wait"), (2, 1).into());
        h.dispatch();
        assert_eq!(h.state.cursors.wanted.len(), 1, "behind the read that hangs");
        drop(stopped);
        crate::configwatch::reload(&mut h.state, mine.clone());
        drawn(&mut h, "text", (1, 2));

        let read = |h: &crate::harness::Harness| {
            reprisebus::testbus::until("the read ends", || h.state.fsjobs.idle(Queue::Files));
        };
        crate::configwatch::reload(&mut h.state, other);
        read(&h);
        h.state.config = mine;
        h.state.cursors.get("help", 1);
        h.dispatch();
        assert!(h.state.cursors.has("text"), "an older pick never lands");
        read(&h);
        h.state.cursors.take(Theme::default(), 24);
        h.dispatch();
        assert!(h.state.cursors.loaded.is_empty());
    }

    #[test]
    fn the_pictures_of_an_animated_pointer_come_in_turn_and_wrap() {
        let ms = Duration::from_millis;
        for (since, shown) in [
            (ms(0), (0, ms(30))),
            (Duration::from_micros(29_900), (0, ms(1))),
            (ms(30), (1, ms(50))),
            (ms(99), (2, ms(1))),
            (ms(100), (0, ms(30))),
            (ms(100_035), (1, ms(45))),
        ] {
            assert_eq!(turn(&[30, 50, 20], since), shown, "{since:?}");
        }
    }

    #[test]
    fn only_an_animated_pointer_that_was_drawn_asks_for_its_next_picture() {
        let root = crate::harness::scratch().join("cursor-animated");
        put(&root, "wait", file(1, &[1, 60_000]));
        put(&root, "text", file(1, &[0]));
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.pointer_to(100.0, 100.0);
        h.state.zoom(crate::magnifier::ZoomStep::In);
        let mut draw = |name, still| {
            h.state.cursors = Cursors { still, ..mine(&root, 1) };
            h.state.cursors.get(name, 1);
            h.dispatch();
            h.state.cursors.get(name, 1);
            h.dispatch();
            h.state.cursors.timer.is_some()
        };
        assert!(!draw("text", false), "one picture");
        assert!(!draw("wait", true), "reduced motion");
        assert!(draw("wait", false));
        crate::backend::take_asks();
        h.until("the next picture is asked for", |s| s.cursors.timer.is_none());
        let asked = ("TEST-1".to_string(), crate::backend::Ask::Cursor);
        assert!(crate::backend::take_asks().contains(&asked));
    }

    #[test]
    fn nearest_picks_the_closest_nominal_size() {
        assert_eq!(nearest(&[24, 32, 48], 30), Some(32));
        assert_eq!(nearest(&[24, 32, 48], 64), Some(48));
        assert_eq!(nearest(&[], 24), None);
    }

    #[test]
    fn a_cursor_is_scaled_by_the_size_the_theme_had_not_the_size_asked_for() {
        assert_eq!(buffer_scale(48, 24), 2);
        assert_eq!(buffer_scale(24, 24), 1, "no 48 px image: drawn 24 px at scale 2");
        assert_eq!(buffer_scale(32, 24), 1);
        assert_eq!(buffer_scale(96, 24), 4, "only a large image: drawn 24 px at scale 1");
        assert_eq!(buffer_scale(16, 24), 1);
        let pixels = vec![0; 48 * 48 * 4];
        let hotspot = (10, 20);
        let big = Image { size: 48, width: 48, height: 48, hotspot, delay: 0, pixels: &pixels };
        assert_eq!(to_cursor(&big, 24).hotspot, (5, 10).into());
    }

    #[test]
    fn gl_a_pointer_is_no_scaled_element_and_looks_as_the_gpu_scales_its_image() {
        use crate::offscreen::Target;
        use crate::render::OutputElement;
        use smithay::backend::renderer::element::{
            Element as _, Kind, memory::MemoryRenderBufferRenderElement,
        };
        let root = crate::harness::scratch().join("cursor-drawn");
        let mut renderer = reprisefx::headless::renderer();
        let mut h = crate::harness::Harness::new();
        for (size, scale) in [(24, 1.0), (24, 1.5), (48, 1.25), (48, 1.5), (48, 1.75), (48, 2.0)] {
            let pixels: Vec<u8> = (0..size * size)
                .flat_map(|i| {
                    let (x, y) = (i % size, i / size);
                    let alpha = if x > y { 0 } else { 255 - 3 * x };
                    [alpha * (x % 3) / 2, alpha * (y % 2), alpha / 2, alpha].map(|c| c as u8)
                })
                .collect();
            let hotspot = (size / 3, size / 6);
            let image =
                Image { size, width: size, height: size, hotspot, delay: 0, pixels: &pixels };
            put(&root, "default", cursortheme::file_of(&[image]));
            h.state.cursors = mine(&root, 24);
            h.state.cursors.get("default", f64::ceil(scale) as i32);
            read_wanted(&mut h.state);
            let s = &mut h.state;
            let parts = crate::render::Parts {
                scene: &s.scene,
                cursor: &s.cursor,
                cursors: &mut s.cursors,
                pointer: Default::default(),
                scanout: false,
                marks: &[],
            };
            let (elements, spot) = crate::render::cursor_image(&mut renderer, parts, scale.into());
            let [drawn] = <[_; 1]>::try_from(elements).ok().expect("one element");
            let side = (24.0 * scale) as i32;
            assert_eq!(drawn.geometry(scale.into()).size, (side, side).into(), "{size} at {scale}");
            assert_eq!(drawn.src().size, (f64::from(side), f64::from(side)).into());
            assert_eq!(spot, Point::from((8.0, 4.0)).to_physical(scale).to_i32_round());

            let side = size as i32;
            let of = (Fourcc::Argb8888, (side, side), side / 24, Transform::Normal);
            let buffer = MemoryRenderBuffer::from_slice(&pixels, of.0, of.1, of.2, of.3, None);
            let at = Point::from((0.0, 0.0));
            let scaled = MemoryRenderBufferRenderElement::from_buffer(
                &mut renderer,
                at,
                &buffer,
                None,
                None,
                None,
                Kind::Cursor,
            );
            let [drawn, scaled] =
                [drawn, OutputElement::Memory(scaled.expect("upload"))].map(|e| {
                    let mut target = Target::new(&mut renderer, (48, 48).into(), scale).unwrap();
                    target.render(&mut renderer, &[e]).unwrap();
                    target.read(&mut renderer).unwrap().pixels
                });
            let far = (drawn.iter().zip(scaled.iter())).position(|(a, b)| {
                (a.to_le_bytes().iter().zip(b.to_le_bytes())).any(|(a, b)| a.abs_diff(b) > 3)
            });
            assert_eq!(far, None, "a pixel of {size} at {scale} differs");
        }
    }

    #[test]
    fn the_drawn_arrow_is_opaque_at_its_tip_and_clear_beside_it() {
        let (w, h, argb) = arrow(24);
        assert_eq!((w, h), (16, 24));
        let alpha = |x: u32, y: u32| argb[((y * w + x) * 4) as usize + 3];
        assert_eq!(alpha(0, 5), 0xff, "the left edge is drawn");
        assert_eq!(alpha(10, 2), 0, "right of the diagonal is clear");
    }
}
