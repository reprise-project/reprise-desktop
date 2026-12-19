//! Named pointer images from the `[cursor]` xcursor theme, loaded once per
//! name and scale and kept as render buffers. A name the theme lacks falls
//! back to "default", and a theme with neither to a drawn arrow. The theme's
//! folders and files under home are read on a worker for [`WAIT`]: past it the
//! theme is read from the other roots, and the whole theme is taken when its
//! read lands. A file under home past the wait is read once, and its late bytes
//! are drawn after the worker wakes the loop ([`wake_on_loop`]).

mod theme;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use reprisexdg::worker::{WAIT, Worker};
use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    reexports::calloop::ping::{Ping, make_ping},
    utils::{Logical, Point, Transform},
};
use theme::Theme;
use xcursor::parser::{Image, parse_xcursor};

/// Reads the cursor theme's roots and files under home, which may sit on a network mount that
/// stopped answering.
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
    let (ping, source) = match make_ping() {
        Ok(p) => p,
        Err(e) => return log::warn!("cursor theme: no wake for late reads: {e}"),
    };
    match (state.handle).insert_source(source, |_, _, state| state.redraw_cursor()) {
        Ok(_) => *lock(&WAKE) = Some(ping),
        Err(e) => log::warn!("cursor theme: no wake for late reads: {}", e.error),
    }
}

#[derive(Clone)]
pub struct CursorImage {
    pub buffer: MemoryRenderBuffer,
    pub hotspot: Point<i32, Logical>,
}

pub struct Cursors {
    theme: Theme,
    /// Where the read of the whole theme leaves it, when it went past its wait.
    landing: Option<Arc<Mutex<Option<Theme>>>>,
    size: u32,
    /// Each image, and None when every file it looked at answered, else [`Late::landed`] then.
    loaded: HashMap<(String, i32), (CursorImage, Option<u64>)>,
    late: Arc<Mutex<Late>>,
    reads: &'static Worker,
    wait: Duration,
    under_home: fn(&Path) -> bool,
    /// The image a running drag shows in place of the named cursor
    /// (`dnd`): drag cursors have xcursor names no `CursorIcon` has.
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
    pub fn new(theme_size: (String, u32)) -> Cursors {
        let roots = theme::roots();
        Cursors::load_at(
            theme_size,
            &roots,
            &HOME_READS,
            WAIT,
            reprisexdg::under_home,
        )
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
            let pixel_size = self.size * scale.max(1) as u32;
            let mut whole = true;
            let image = [name, "default", "left_ptr"]
                .into_iter()
                .find_map(|n| {
                    let (image, answered) = self.load(n, pixel_size);
                    whole &= answered;
                    image
                })
                .unwrap_or_else(|| {
                    log::warn!("cursor: no {name:?} or default in the theme; drawing an arrow");
                    arrow(pixel_size)
                });
            let at = (!whole).then_some(landed);
            self.loaded
                .insert(key.clone(), (to_cursor(&image, self.size), at));
        }
        &self.loaded[&key].0
    }

    /// `name`'s image nearest `size` from the first of its files that reads, and whether no file
    /// under home before it was left out for not answering.
    fn load(&self, name: &str, size: u32) -> (Option<Image>, bool) {
        let mut answered = true;
        for path in self.theme.files(name) {
            match self.read(path) {
                Ok(Some(image)) => return (nearest(&image, size).cloned(), answered),
                Ok(None) => {}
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

    /// `path`'s images; a file under home is read on the worker, and is [`Away`] past the wait.
    fn read(&self, path: &Path) -> Result<Option<Vec<Image>>, Away> {
        let data = if (self.under_home)(path) {
            self.read_home(path)?
        } else {
            std::fs::read(path).ok()
        };
        Ok(data.and_then(|d| parse_xcursor(&d)))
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
            move || std::fs::read(file).ok(),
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

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn nearest(images: &[Image], size: u32) -> Option<&Image> {
    images
        .iter()
        .min_by_key(|i| (i64::from(i.size) - i64::from(size)).abs())
}

/// `image`'s pixels as DRM `Argb8888` bytes. An xcursor file holds little-endian premultiplied ARGB words, which in memory are exactly that: use `pixels_rgba` as read (the parser's name). `pixels_argb` moves alpha to the front, which would read blue for black and take alpha from red.
fn drm_bytes(image: &Image) -> &[u8] {
    &image.pixels_rgba
}

/// `image` as a buffer drawn `base` logical px tall: its buffer scale is the image's nominal
/// size over `base`, so a theme without a size for the output's scale draws its nearest one at
/// the cursor's size, not at that image's.
fn to_cursor(image: &Image, base: u32) -> CursorImage {
    let scale = buffer_scale(image.size, base);
    let buffer = MemoryRenderBuffer::from_slice(
        drm_bytes(image),
        Fourcc::Argb8888,
        (image.width as i32, image.height as i32),
        scale,
        Transform::Normal,
        None,
    );
    CursorImage {
        buffer,
        hotspot: (image.xhot as i32 / scale, image.yhot as i32 / scale).into(),
    }
}

fn buffer_scale(image_size: u32, base: u32) -> i32 {
    (f64::from(image_size) / f64::from(base.max(1)))
        .round()
        .max(1.0) as i32
}

fn arrow(size: u32) -> Image {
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
    Image {
        size: h,
        width: w,
        height: h,
        xhot: 0,
        yhot: 0,
        delay: 0,
        pixels_rgba: argb,
        pixels_argb: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(size: u32) -> Image {
        Image {
            size,
            width: size,
            height: size,
            xhot: 0,
            yhot: 0,
            delay: 0,
            pixels_rgba: Vec::new(),
            pixels_argb: Vec::new(),
        }
    }

    fn xcursor_file(w: u32, h: u32, pixels: &[u32]) -> Vec<u8> {
        let mut f = Vec::new();
        let mut put = |v: u32| f.extend_from_slice(&v.to_le_bytes());
        f_magic(&mut put);
        for v in [16, 0x1_0000, 1] {
            put(v);
        }
        for v in [0xfffd_0002, w, 28] {
            put(v);
        }
        for v in [36, 0xfffd_0002, w, 1, w, h, 0, 0, 0] {
            put(v);
        }
        for &p in pixels {
            put(p);
        }
        f
    }

    fn f_magic(put: &mut impl FnMut(u32)) {
        put(u32::from_le_bytes(*b"Xcur"));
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

    fn put(root: &Path, cursor: &str) {
        let dir = root.join("mine/cursors");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let file = xcursor_file(1, 1, &[0xff00_0000]);
        std::fs::write(dir.join(cursor), file).expect("write");
    }

    #[test]
    fn a_home_root_past_the_wait_is_left_out_until_its_read_lands() {
        static READS: LazyLock<Worker> = LazyLock::new(|| Worker::new("cursor test"));
        let tmp = crate::harness::scratch().join("cursor-landing");
        let (home, system) = (tmp.join("cursor-home"), tmp.join("system"));
        put(&home, "text");
        put(&system, "default");
        let release = hold(&READS);
        let wait = Duration::from_millis(20);
        let roots = [home, system];
        let mut cursors = Cursors::load_at(("mine".into(), 1), &roots, &READS, wait, in_home);
        assert!(
            READS.stuck(),
            "the read of home's root waits behind the held job"
        );
        assert!(!cursors.has("text"), "home's cursor is left out");
        assert!(cursors.has("default"), "the system root's is read");
        cursors.get("text", 1);
        drop(release);
        READS.send(|| ()).recv();
        assert!(cursors.has("text"), "the landed read brings home's cursor");
        assert!(cursors.landing.is_none());
        assert!(
            cursors.loaded.is_empty(),
            "what was drawn without it is loaded again"
        );
    }

    #[test]
    fn a_cursor_file_under_home_past_the_wait_is_drawn_from_its_late_read_without_asking_again() {
        static READS: LazyLock<Worker> = LazyLock::new(|| Worker::new("cursor test"));
        let tmp = crate::harness::scratch().join("cursor-file");
        let (home, system) = (tmp.join("cursor-home"), tmp.join("system"));
        put(&home, "text");
        put(&system, "text");
        let roots = [home, system];
        let hang = crate::harness::HANG;
        let mut cursors = Cursors::load_at(("mine".into(), 1), &roots, &READS, hang, in_home);
        assert!(cursors.landing.is_none(), "home answered in time");
        cursors.wait = Duration::from_millis(20);
        let release = hold(&READS);
        cursors.get("text", 1);
        let key = ("text".to_string(), 1);
        assert!(
            cursors.loaded[&key].1.is_some(),
            "drawn from the system's copy"
        );
        cursors.get("text", 1);
        drop(release);
        READS.send(|| ()).recv();
        let release = hold(&READS);
        cursors.get("text", 1);
        assert_eq!(
            cursors.loaded[&key].1, None,
            "home's copy, from its late read"
        );
        assert!(!READS.stuck(), "nothing waited on the held worker");
        drop(release);
    }

    /// The session starts and draws a cursor with the user's icon folder on a mount that stopped
    /// answering.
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
        assert!(
            h.state.cursors.landing.is_some(),
            "home's roots are left out"
        );
        h.state.cursors.get("text", 1);
        h.state.cursors = Cursors::new(("Adwaita".into(), 24));
        h.state.cursors.get("text", 1);
        drop(stopped);
    }

    #[test]
    fn a_theme_pixel_reaches_the_buffer_as_drawn() {
        let file = xcursor_file(3, 1, &[0xff00_0000, 0xffff_ffff, 0x8000_0000]);
        let images = parse_xcursor(&file).expect("the file parses");
        assert_eq!(
            drm_bytes(&images[0]),
            &[0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0x80],
            "Argb8888 bytes are blue, green, red, alpha: black stays black and opaque"
        );
    }

    #[test]
    fn nearest_picks_the_closest_nominal_size() {
        let images = [image(24), image(32), image(48)];
        assert_eq!(nearest(&images, 30).map(|i| i.size), Some(32));
        assert_eq!(nearest(&images, 64).map(|i| i.size), Some(48));
        assert_eq!(nearest(&[], 24).map(|i| i.size), None);
    }

    #[test]
    fn a_cursor_is_scaled_by_the_size_the_theme_had_not_the_size_asked_for() {
        assert_eq!(buffer_scale(48, 24), 2);
        assert_eq!(
            buffer_scale(24, 24),
            1,
            "no 48 px image: drawn 24 px at scale 2"
        );
        assert_eq!(buffer_scale(32, 24), 1);
        assert_eq!(
            buffer_scale(96, 24),
            4,
            "only a large image: drawn 24 px at scale 1"
        );
        assert_eq!(buffer_scale(16, 24), 1);
        let mut big = image(48);
        (big.xhot, big.yhot) = (10, 20);
        big.pixels_rgba = vec![0; 48 * 48 * 4];
        let c = to_cursor(&big, 24);
        assert_eq!(c.hotspot, (5, 10).into());
    }

    #[test]
    fn the_drawn_arrow_is_opaque_at_its_tip_and_clear_beside_it() {
        let a = arrow(24);
        assert_eq!((a.width, a.height), (16, 24));
        let px = |x: u32, y: u32| {
            let i = ((y * a.width + x) * 4) as usize;
            drm_bytes(&a)[i + 3]
        };
        assert_eq!(px(0, 5), 0xff, "the left edge is drawn");
        assert_eq!(px(10, 2), 0, "right of the diagonal is clear");
    }
}
