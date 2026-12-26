//! Pointer images from the `[cursor]` theme, kept per name and scale. A name the theme lacks falls
//! back to "default", then to a drawn arrow. Folders and files under home are read on a worker for
//! [`WAIT`]; a read that lands later is drawn then ([`wake_on_loop`]).

use reprisebus::mutex::lock;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use reprisekit::cursortheme::{self, Image, Theme};
use reprisexdg::worker::{WAIT, Worker};
use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    reexports::calloop::{RegistrationToken, ping::Ping},
    utils::{Logical, Point, Transform},
};

/// Home may sit on a network mount that stopped answering.
static HOME_READS: LazyLock<Worker> = LazyLock::new(|| {
    Worker::waking("cursor theme", || {
        if let Some(ping) = lock(&WAKE).as_ref() {
            ping.ping();
        }
    })
});

static WAKE: Mutex<Option<Ping>> = Mutex::new(None);

/// Redraws the cursor after each read of home's, so one that landed late is drawn.
pub fn wake_on_loop(state: &mut crate::compositor::State) {
    crate::fsjobs::on_ping(&state.handle, "cursor theme", |ping| {
        *lock(&WAKE) = Some(ping);
        crate::compositor::State::redraw_cursor
    });
}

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
pub fn arm_next(state: &mut crate::compositor::State) {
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

pub struct Cursors {
    theme: Theme,
    /// Where the read of the whole theme leaves it, when it went past its wait.
    landing: Option<Arc<Mutex<Option<Theme>>>>,
    size: u32,
    /// Each image's pictures, and None when every file it looked at answered, else
    /// [`Late::landed`] then.
    loaded: HashMap<(String, i32), (Vec<CursorImage>, Option<u64>)>,
    /// An animated pointer keeps its first picture.
    still: bool,
    /// What the turns of every animated pointer count from.
    started: Instant,
    /// When the animated pointer last drawn has its next picture, until [`arm_next`] takes it.
    due: Option<Instant>,
    timer: Option<RegistrationToken>,
    late: Arc<Mutex<Late>>,
    reads: &'static Worker,
    wait: Duration,
    under_home: fn(&Path) -> bool,
    /// The image a running drag shows instead: drag cursors have xcursor names no `CursorIcon` has.
    pub drag: Option<&'static str>,
}

/// A file under home that did not answer in time.
struct Away;

/// The files under home read past the wait.
#[derive(Default)]
struct Late {
    files: HashMap<PathBuf, LateFile>,
    /// How many have landed: an image drawn without one is loaded again after the next.
    landed: u64,
}

enum LateFile {
    Reading,
    Read(Option<Vec<u8>>),
}

impl Cursors {
    pub fn new(config: &crate::config::Config) -> Cursors {
        let roots = cursortheme::roots();
        let theme_size = config.cursor.effective();
        let cursors =
            Cursors::load_at(theme_size, &roots, &HOME_READS, WAIT, reprisexdg::under_home);
        Cursors { still: config.effects.reduce_motion, ..cursors }
    }

    fn load_at(
        (name, size): (String, u32),
        roots: &[PathBuf],
        reads: &'static Worker,
        wait: Duration,
        under_home: fn(&Path) -> bool,
    ) -> Cursors {
        let away: Vec<PathBuf> = (roots.iter().filter(|r| !under_home(r)).cloned()).collect();
        let mut landing = None;
        let theme = if away.len() == roots.len() {
            Theme::read(&name, roots)
        } else {
            let slot = Arc::new(Mutex::new(None));
            let late = slot.clone();
            let (theme, all) = (name.clone(), roots.to_vec());
            // One theme shows at a time: a later load's read replaces one left behind.
            let whole = reads.ask_or_leave(
                "theme",
                wait,
                move || Theme::read(&theme, &all),
                move |whole| *lock(&late) = Some(whole),
            );
            whole.unwrap_or_else(|| {
                log::warn!("cursor theme {name}: home does not answer; its cursors are left out");
                landing = Some(slot);
                Theme::read(&name, &away)
            })
        };
        Cursors {
            theme,
            landing,
            size,
            loaded: HashMap::new(),
            still: false,
            started: Instant::now(),
            due: None,
            timer: None,
            late: Default::default(),
            reads,
            wait,
            under_home,
            drag: None,
        }
    }

    pub fn has(&mut self, name: &'static str) -> bool {
        self.take_landed();
        !self.theme.files(name).is_empty()
    }

    pub fn get(&mut self, name: &str, scale: i32) -> &CursorImage {
        self.take_landed();
        let key = (name.to_string(), scale);
        let landed = lock(&self.late).landed;
        let fresh = (self.loaded.get(&key)).is_some_and(|(_, at)| at.is_none_or(|at| at == landed));
        if !fresh {
            let pixel_size = self.size * scale as u32;
            let mut whole = true;
            let pictures = [name, "default"]
                .into_iter()
                .find_map(|n| {
                    let (pictures, answered) = self.load(n, pixel_size, |images| {
                        let shown = if self.still { 1 } else { images.len() };
                        images[..shown].iter().map(|i| to_cursor(i, self.size)).collect()
                    });
                    whole &= answered;
                    pictures
                })
                .unwrap_or_else(|| {
                    log::warn!("cursor: no {name:?} or default in the theme; drawing an arrow");
                    let (width, height, pixels) = arrow(pixel_size);
                    let hotspot = (0, 0);
                    let (size, delay, pixels) = (height, 0, &pixels);
                    let arrow = Image { size, width, height, hotspot, delay, pixels };
                    vec![to_cursor(&arrow, self.size)]
                });
            let at = (!whole).then_some(landed);
            self.loaded.insert(key.clone(), (pictures, at));
        }
        let pictures = &self.loaded[&key].0;
        let mut shown = 0;
        if pictures.len() > 1 {
            let delays: Vec<u32> = pictures.iter().map(|p| p.delay_ms).collect();
            let now = Instant::now();
            let (picture, left) = turn(&delays, now - self.started);
            shown = picture;
            self.due = Some(now + left);
        }
        &pictures[shown]
    }

    /// What `of` makes of the theme's arrow at scale 1.
    pub fn arrow<T>(&self, of: impl FnMut(&Image<'_>) -> T) -> Option<T> {
        let mut of = of;
        self.load("default", self.size, |images| of(&images[0])).0
    }

    /// What `of` makes of `name`'s pictures of the size nearest `size`, from the first of its files
    /// that reads, and whether no file under home before it was left out for not answering.
    fn load<T>(
        &self,
        name: &str,
        size: u32,
        mut of: impl FnMut(&[Image<'_>]) -> T,
    ) -> (Option<T>, bool) {
        let mut answered = true;
        for path in self.theme.files(name) {
            match self.read(path) {
                Ok(file) => {
                    let images =
                        file.as_deref().and_then(|f| cursortheme::images(f, |s| nearest(s, size)));
                    if let Some(images) = images {
                        return (Some(of(&images)), answered);
                    }
                }
                Err(Away) => answered = false,
            }
        }
        (None, answered)
    }

    /// Takes the whole theme once its read landed; what was drawn from the roots outside home is
    /// loaded again.
    fn take_landed(&mut self) {
        let Some(landing) = &self.landing else {
            return;
        };
        let Some(theme) = lock(landing).take() else {
            return;
        };
        log::info!("cursor theme: home answered; its cursors are loaded");
        self.theme = theme;
        self.landing = None;
        self.loaded.clear();
    }

    /// A file under home is read on the worker, and is [`Away`] past the wait.
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>, Away> {
        if (self.under_home)(path) { self.read_home(path) } else { Ok(read_file(path)) }
    }

    /// A file under home, asked of the worker once: past the wait its bytes land in [`Late`], and
    /// the file is [`Away`] until a load takes them.
    fn read_home(&self, path: &Path) -> Result<Option<Vec<u8>>, Away> {
        let mut late = lock(&self.late);
        match late.files.remove(path) {
            Some(LateFile::Read(data)) => return Ok(data),
            Some(reading) => {
                late.files.insert(path.to_path_buf(), reading);
                return Err(Away);
            }
            None => late.files.insert(path.to_path_buf(), LateFile::Reading),
        };
        drop(late);
        let (file, key, landing) = (path.to_path_buf(), path.to_path_buf(), self.late.clone());
        let data = self.reads.ask_or_leave(
            &path.to_string_lossy(),
            self.wait,
            move || read_file(&file),
            move |data| {
                let mut late = lock(&landing);
                late.files.insert(key, LateFile::Read(data));
                late.landed += 1;
            },
        );
        if data.is_some() {
            lock(&self.late).files.remove(path);
        }
        data.ok_or(Away)
    }
}

fn read_file(path: &Path) -> Option<Vec<u8>> {
    reprisefs::ops::read_regular(path, cursortheme::MAX_FILE).ok()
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

fn buffer_scale(image_size: u32, base: u32) -> i32 {
    (f64::from(image_size) / f64::from(base.max(1))).round().max(1.0) as i32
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

    /// Holds `reads` until the sender is dropped or sent to.
    fn hold(reads: &Worker) -> std::sync::mpsc::Sender<()> {
        let (release, held) = std::sync::mpsc::channel::<()>();
        drop(reads.send(move || {
            let _ = held.recv();
        }));
        release
    }

    fn in_home(path: &Path) -> bool {
        path.components().any(|c| c.as_os_str() == "cursor-home")
    }

    fn put(root: &Path, cursor: &str, delays: &[u32]) {
        let dir = root.join("mine/cursors");
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(dir.join(cursor), file(1, delays)).expect("write");
    }

    #[test]
    fn a_home_root_past_the_wait_is_left_out_until_its_read_lands() {
        static READS: LazyLock<Worker> = LazyLock::new(|| Worker::new("cursor test"));
        let tmp = crate::harness::scratch().join("cursor-landing");
        let (home, system) = (tmp.join("cursor-home"), tmp.join("system"));
        put(&home, "text", &[0]);
        put(&system, "default", &[0]);
        let release = hold(&READS);
        let wait = Duration::from_millis(20);
        let roots = [home, system];
        let mut cursors = Cursors::load_at(("mine".into(), 1), &roots, &READS, wait, in_home);
        assert!(READS.stuck(), "the read of home's root waits behind the held job");
        assert!(!cursors.has("text"), "home's cursor is left out");
        assert!(cursors.has("default"), "the system root's is read");
        cursors.get("text", 1);
        drop(release);
        READS.send(|| ()).recv();
        assert!(cursors.has("text"), "the landed read brings home's cursor");
        assert!(cursors.landing.is_none());
        assert!(cursors.loaded.is_empty(), "what was drawn without it is loaded again");
    }

    #[test]
    fn a_cursor_file_under_home_past_the_wait_is_drawn_from_its_late_read_without_asking_again() {
        static READS: LazyLock<Worker> = LazyLock::new(|| Worker::new("cursor test"));
        let tmp = crate::harness::scratch().join("cursor-file");
        let (home, system) = (tmp.join("cursor-home"), tmp.join("system"));
        put(&home, "text", &[0]);
        put(&system, "text", &[0]);
        let roots = [home, system];
        let hang = crate::harness::HANG;
        let mut cursors = Cursors::load_at(("mine".into(), 1), &roots, &READS, hang, in_home);
        assert!(cursors.landing.is_none(), "home answered in time");
        cursors.wait = Duration::from_millis(20);
        let release = hold(&READS);
        cursors.get("text", 1);
        let key = ("text".to_string(), 1);
        assert!(cursors.loaded[&key].1.is_some(), "drawn from the system's copy");
        cursors.get("text", 1);
        drop(release);
        READS.send(|| ()).recv();
        let release = hold(&READS);
        cursors.get("text", 1);
        assert_eq!(cursors.loaded[&key].1, None, "home's copy, from its late read");
        assert!(!READS.stuck(), "nothing waited on the held worker");
        drop(release);
    }

    #[test]
    fn cursors_never_wait_on_a_stopped_icon_folder() {
        use crate::compositor::Host;
        use crate::harness::{Harness, StoppedMount, in_child_with_mounts};
        if !in_child_with_mounts("cursor::tests::cursors_never_wait_on_a_stopped_icon_folder") {
            return;
        }
        let icons = reprisexdg::data_home().expect("a data home").join("icons");
        std::fs::create_dir_all(&icons).expect("mkdir");
        let stopped = StoppedMount::over(&icons);
        let mut h = Harness::with_host(crate::config::Config::default(), Host::Session);
        h.output("TEST-1", 1024, 768);
        assert!(h.state.cursors.landing.is_some(), "home's roots are left out");
        h.state.cursors.get("text", 1);
        h.state.cursors = Cursors::new(&h.state.config);
        h.state.cursors.get("text", 1);
        drop(stopped);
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
        static READS: LazyLock<Worker> = LazyLock::new(|| Worker::new("cursor test"));
        let root = crate::harness::scratch().join("cursor-animated");
        put(&root, "wait", &[1, 60_000]);
        put(&root, "text", &[0]);
        let roots = [root];
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.pointer_to(100.0, 100.0);
        h.state.zoom(crate::magnifier::ZoomStep::In);
        let mut draw = |name, still| {
            let wait = crate::harness::HANG;
            let mut cursors = Cursors::load_at(("mine".into(), 1), &roots, &READS, wait, in_home);
            cursors.still = still;
            h.state.cursors = cursors;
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
    fn the_drawn_arrow_is_opaque_at_its_tip_and_clear_beside_it() {
        let (w, h, argb) = arrow(24);
        assert_eq!((w, h), (16, 24));
        let alpha = |x: u32, y: u32| argb[((y * w + x) * 4) as usize + 3];
        assert_eq!(alpha(0, 5), 0xff, "the left edge is drawn");
        assert_eq!(alpha(10, 2), 0, "right of the diagonal is clear");
    }
}
