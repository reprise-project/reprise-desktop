//! The desktop wallpaper (`[wallpaper]`, and an output's own `[[outputs]] wallpaper`): decoded or
//! drawn off the loop, composed per output into `layers.background`, and the slideshow, whose next
//! picture a thread picks every `interval` minutes.
//!
//! An output with a picture of its own shows it on every desktop. Outputs placing the same file
//! alike share one decode; under Span they share one covering their layout box. A change carries
//! over the pictures and buffers of the outputs whose picture stays, so only the others fade.
//!
//! Once every output shows its picture, no fade, decode or drawing runs and Alt+Tab's stills have
//! landed, the pixels are let go: the scene keeps the composed copies, and a new fit or still gets
//! its picture again. A file that no longer decodes stays as shown. One that never did shows the
//! desktop colour until an output changes or it is picked again; a slideshow passes over it.

use reprisebus::mutex::lock;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use reprisekit::wallpapers::Builtin;
use reprisescene::BufferId;
use smithay::{
    backend::renderer::gles::GlesTexture, output::Output, reexports::calloop::RegistrationToken,
};

use crate::{
    compositor::State,
    config::{DesktopWallpaper, OutputWallpaper, WallpaperConfig, wallpaper_entry},
    dmaupload::{Staged, Uploads},
    fsjobs::on_loop,
    offscreen::physical_size,
    output::upload_scaled,
    outputlayouts::plug,
    raster::{Canvas, Rect},
    theme::Color,
    wallpaper::{Cut, Drawn, Loaded, Position},
    waterview::Pane,
};

/// Which picture each output shows: its own (None for the desktop color alone), else `shared`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paths {
    pub shared: Option<PathBuf>,
    pub own: Vec<OutputWallpaper>,
}

impl Paths {
    pub fn one(path: Option<&Path>) -> Paths {
        Paths { shared: path.map(Path::to_path_buf), own: Vec::new() }
    }

    /// `shared` on every output without a picture of its own in `config`.
    pub fn with_own(shared: Option<PathBuf>, config: &WallpaperConfig) -> Paths {
        Paths { shared, own: config.own_pictures().cloned().collect() }
    }

    pub fn of(&self, output: &Output) -> Option<&Path> {
        let (id, connector) = plug(output);
        match wallpaper_entry(&self.own, &connector, &id) {
            Some(own) => own.image.as_deref(),
            None => self.shared.as_deref(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.all().next().is_none()
    }

    fn all(&self) -> impl Iterator<Item = &Path> {
        (self.shared.iter())
            .chain(self.own.iter().filter_map(|o| o.image.as_ref()))
            .map(PathBuf::as_path)
    }
}

/// The position a file at `path` is reduced and placed for, None for a built-in: drawn at each
/// output's size, it fills the screen whatever the position.
fn placing(path: &Path, configured: Position) -> Option<Position> {
    crate::wallpaper::builtin(path).is_none().then_some(configured)
}

/// How an output places `path`: Stretch for a built-in, as it is drawn at the output's size.
fn placed(path: Option<&Path>, configured: Position) -> Position {
    path.and_then(|p| placing(p, configured)).unwrap_or(Position::Stretch)
}

/// One picture the outputs show: a file decoded once for every output placing it alike, or a
/// built-in and its drawings, one per output device size.
struct Picture {
    path: PathBuf,
    /// What a file is reduced for; None for a built-in.
    position: Option<Position>,
    /// A file's picture; none until the first decode lands, and for a built-in.
    image: Decode,
    /// The cut a decode in flight is making; a finished decode for any other is stale and dropped.
    loading: Option<Cut>,
    builtin: Option<(Builtin, Drawn)>,
    /// Built-in pictures made ready on the drawing thread, one per size an output shows.
    staged: Vec<Staged>,
    /// The file did not decode: its outputs show the desktop colour.
    failed: bool,
    /// The cut a decode again of a picture already shown failed for (the file was removed or
    /// unmounted): its outputs keep what they show, stretched, until another cut decodes.
    missing: Option<Cut>,
    /// The output device sizes whose stills found the pixels let go: the next refit decodes a
    /// file again, or draws a built-in again at those sizes.
    recall: Vec<(u32, u32)>,
}

impl Picture {
    fn new(path: &Path, position: Option<Position>) -> Picture {
        Picture {
            path: path.to_path_buf(),
            position,
            image: Decode::None,
            loading: None,
            builtin: crate::wallpaper::builtin(path).map(|b| (b, Drawn::default())),
            staged: Vec::new(),
            failed: false,
            missing: None,
            recall: Vec::new(),
        }
    }

    fn is(&self, path: &Path, position: Option<Position>) -> bool {
        self.path == path && self.position == position
    }

    /// What it holds, for a wallpaper whose jobs start over: nothing in flight.
    fn carried(mut self) -> Picture {
        self.loading = None;
        if let Some((_, d)) = &mut self.builtin {
            d.forget_drawing();
        }
        self
    }

    fn shows_something(&self) -> bool {
        self.image.landed() || self.builtin.as_ref().is_some_and(|(_, d)| d.drew_any())
    }

    /// Whether a still at `size` asked for its pixels again: any size for a file, as one decode
    /// serves every output.
    fn recalls(&self, size: (u32, u32)) -> bool {
        match &self.builtin {
            Some(_) => self.recall.contains(&size),
            None => !self.recall.is_empty(),
        }
    }

    fn recallable(&self) -> bool {
        match &self.builtin {
            Some((_, d)) => d.any_released(),
            None => {
                matches!(self.image, Decode::Released(_))
                    && self.loading.is_none()
                    && self.missing.is_none()
            }
        }
    }

    /// Whether its outputs show it, or will once a decode or drawing under way lands. A missing
    /// file's comes to none without a buffer to stretch.
    fn coming(&self) -> bool {
        !self.failed
            && (self.loading.is_some()
                || (self.missing.is_none()
                    && (self.shows_something()
                        || self.builtin.as_ref().is_some_and(|(_, d)| d.busy()))))
    }

    /// A built-in's own picture of `size` device pixels, else the file's.
    fn source(&self, size: (u32, u32)) -> Option<&Canvas> {
        match &self.builtin {
            Some((_, d)) => d.get(size).map(|p| &**p),
            None => self.image.held().map(|l| &l.image),
        }
    }
}

enum Decode {
    None,
    /// Shared with the jobs composing it.
    Held(Arc<Loaded>),
    /// Let go once its outputs showed it ([`Wallpaper::release`]); the cut it covered stays, so a
    /// refit knows whether a decode again would be larger.
    Released(Option<Cut>),
}

impl Decode {
    fn held(&self) -> Option<&Arc<Loaded>> {
        match self {
            Decode::Held(l) => Some(l),
            _ => None,
        }
    }

    fn landed(&self) -> bool {
        !matches!(self, Decode::None)
    }

    fn covers(&self, want: Cut) -> bool {
        match self {
            Decode::None => false,
            Decode::Held(l) => Cut::covers(l.cut, want),
            Decode::Released(cut) => Cut::covers(*cut, want),
        }
    }
}

pub struct Wallpaper {
    pub paths: Paths,
    /// One per picture the outputs show, kept from the wallpaper before where it shows there too.
    pictures: Vec<Picture>,
    nodes: Vec<(Output, WallpaperNode)>,
    /// The buffers this one replaces, on screen under it until it has faded in, and the fade's
    /// start.
    fading: Vec<(Output, BufferId)>,
    fade: Option<Instant>,
    fade_for: Duration,
    /// Its number in [`Jobs`]; a decode or drawing for a wallpaper since replaced is skipped.
    serial: u64,
    /// An output waits for its picture at the last refit, which holds back the fade.
    unready: bool,
    /// Alt+Tab's last still on each output, kept while the output shows the same picture.
    stills: Vec<Still>,
    /// The overview desktops row's last still of the picture each output shows, kept as `stills`.
    desk_stills: Vec<Still>,
    /// Alt+Tab's stills were warmed since the last picture landed, so the pixels may go.
    warmed: bool,
    /// Jobs composing Alt+Tab's stills from this wallpaper's pixels, not landed yet.
    warming: usize,
}

/// One output's still, for Alt+Tab or the overview.
struct Still {
    of: DeskStill,
    canvas: Rc<Canvas>,
}

/// A wallpaper picture shared with a job composing from it.
#[derive(Clone)]
enum Shared {
    Drawn(Arc<Canvas>),
    Image(Arc<Loaded>),
}

impl Shared {
    fn canvas(&self) -> &Canvas {
        match self {
            Shared::Drawn(c) => c,
            Shared::Image(l) => &l.image,
        }
    }
}

/// A still of a picture as one output places it, for Alt+Tab or the overview's desktops row.
#[derive(Clone, PartialEq)]
pub(crate) struct DeskStill {
    pub(crate) picture: PictureKey,
    out: Output,
    size: (u32, u32),
    /// At 0, 0: a still outlasts its output's move.
    layout: Rect,
    /// The box the picture is placed over ([`State::placed_box`]) from there: `layout` but under
    /// Span.
    whole: Rect,
    scale: i32,
    position: Position,
    bg: Color,
}

impl DeskStill {
    fn compose(&self, src: &Canvas) -> Canvas {
        let (w, h) = self.size;
        if self.position == Position::Span && self.whole != self.layout {
            return reprisekit::wallpaper::spanned(src, w, h, self.whole, self.layout, self.bg);
        }
        let ratio = w as f32 / self.layout.width as f32;
        crate::wallpaper::compose(src, w, h, self.position, self.bg, ratio)
    }

    /// The device pixels its output shows, the size a built-in is drawn at.
    fn output_size(&self) -> (u32, u32) {
        ((self.layout.width * self.scale) as u32, (self.layout.height * self.scale) as u32)
    }

    /// Whether `other` is the same but for its size.
    pub(crate) fn same_picture(&self, other: &DeskStill) -> bool {
        self.picture == other.picture
            && self.out == other.out
            && self.position == other.position
            && self.bg == other.bg
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        self.size
    }

    /// What a decode of its file must cover for this still: the box the output places the
    /// picture over, at the still's size (layout pixels for Center and Tile, shown 1:1).
    fn cut(&self) -> Cut {
        let (w, h) = self.size;
        let shrunk = |v: i32, still: u32, out: i32| {
            (i64::from(v) * i64::from(still) / i64::from(out.max(1))).max(1) as u32
        };
        match self.position {
            Position::Center | Position::Tile => Cut {
                position: self.position,
                w: self.whole.width.max(1) as u32,
                h: self.whole.height.max(1) as u32,
            },
            _ => Cut {
                position: self.position,
                w: shrunk(self.whole.width, w, self.layout.width),
                h: shrunk(self.whole.height, h, self.layout.height),
            },
        }
    }
}

/// The smallest cut that covers every one of `stills`, all of one file and position.
pub(crate) fn covering(stills: &[DeskStill]) -> Option<Cut> {
    (stills.iter().map(DeskStill::cut)).reduce(|a, b| Cut { w: a.w.max(b.w), h: a.h.max(b.h), ..a })
}

impl Wallpaper {
    pub fn new(paths: Paths) -> Wallpaper {
        Wallpaper {
            paths,
            pictures: Vec::new(),
            nodes: Vec::new(),
            fading: Vec::new(),
            fade: None,
            fade_for: FADE,
            serial: 0,
            unready: false,
            stills: Vec::new(),
            desk_stills: Vec::new(),
            warmed: false,
            warming: 0,
        }
    }

    fn picture_at(&self, output: &Output, position: Position) -> Option<&Picture> {
        let path = self.paths.of(output)?;
        let key = placing(path, position);
        self.pictures.iter().find(|p| p.is(path, key))
    }

    fn picture_mut(&mut self, path: &Path, position: Option<Position>) -> Option<&mut Picture> {
        self.pictures.iter_mut().find(|p| p.is(path, position))
    }

    /// A decode of `path` lands; whether it replaces one let go, which its outputs still show.
    fn land_image(&mut self, path: &Path, position: Option<Position>, loaded: Loaded) -> bool {
        let Some(p) = self.picture_mut(path, position) else {
            return false;
        };
        let recalled = matches!(p.image, Decode::Released(_));
        p.image = Decode::Held(Arc::new(loaded));
        p.missing = None;
        self.warmed = false;
        recalled
    }

    /// Built-in `path`'s picture lands; false (and dropped) when no output wants its size any more.
    fn land_drawn(&mut self, path: &Path, picture: Canvas) -> bool {
        let landed = (self.picture_mut(path, None))
            .and_then(|p| p.builtin.as_mut())
            .is_some_and(|(_, d)| d.land(picture));
        if landed {
            self.warmed = false;
        }
        landed
    }

    /// Files that failed or went missing are decoded again at the next refit.
    fn forget_failures(&mut self) {
        for p in &mut self.pictures {
            p.missing = None;
            p.failed = false;
        }
    }

    fn shows(&self, still: &DeskStill) -> bool {
        let (path, position) = &still.picture;
        self.paths.of(&still.out) == Some(path.as_path())
            && (self.pictures.iter()).any(|p| p.is(path, *position))
    }

    /// From one of its two lists.
    fn kept(&self, list: &[Still], still: &DeskStill) -> Option<Rc<Canvas>> {
        (list.iter()).find(|s| s.of == *still && self.shows(still)).map(|s| s.canvas.clone())
    }

    /// Only when its output still shows that picture; it replaces the output's last still in
    /// `list`.
    fn keep(
        &mut self,
        list: fn(&mut Wallpaper) -> &mut Vec<Still>,
        of: DeskStill,
        canvas: Rc<Canvas>,
    ) {
        if self.shows(&of) {
            let list = list(self);
            list.retain(|s| s.of.out != of.out);
            list.push(Still { of, canvas });
        }
    }

    /// Lets the pixels go once the module header's conditions hold. True when it let go of any.
    fn release(&mut self) -> bool {
        let settled = self.warmed
            && self.warming == 0
            && self.fading.is_empty()
            && self.fade.is_none()
            && !self.unready
            && (self.nodes.iter()).all(|(_, n)| n.fit.is_some() && n.composing.is_none())
            && (self.pictures.iter())
                .all(|p| p.loading.is_none() && p.builtin.as_ref().is_none_or(|(_, d)| !d.busy()));
        if !settled {
            return false;
        }
        let mut bytes = 0;
        for p in &mut self.pictures {
            if let Decode::Held(l) = &p.image {
                bytes += l.image.pixels.len() * 4;
                p.image = Decode::Released(l.cut);
            }
            if let Some((_, d)) = &mut p.builtin {
                bytes += d.release();
                // Of no more use: a picture drawn again is staged again.
                p.staged.clear();
            }
        }
        if bytes > 0 {
            log::info!("wallpaper: let go of {} KiB of pictures shown", bytes / 1024);
        }
        bytes > 0
    }

    /// No picture of its own or shared, none decoded or drawn yet, and none of its own fading out.
    pub(crate) fn shows_nothing_on(&self, output: &Output, position: Position) -> bool {
        self.fading.iter().all(|(o, _)| o != output)
            && self.picture_at(output, position).is_none_or(|p| p.failed || !p.shows_something())
    }

    fn source(&self, output: &Output, position: Position, size: (u32, u32)) -> Option<&Canvas> {
        self.picture_at(output, position)?.source(size)
    }

    /// The decoded or drawn picture `still` is composed from; None once let go, and when no output
    /// shows it.
    fn pixels(&self, still: &DeskStill) -> Option<Shared> {
        let p = (self.pictures.iter()).find(|p| p.is(&still.picture.0, still.picture.1))?;
        match &p.builtin {
            Some((_, d)) => d.get(still.output_size()).cloned().map(Shared::Drawn),
            None => p.image.held().cloned().map(Shared::Image),
        }
    }

    fn fade_due(&self) -> bool {
        !self.fading.is_empty() && self.fade.is_none() && !self.coming()
    }

    /// An output waits for its picture.
    fn coming(&self) -> bool {
        self.unready || self.nodes.iter().any(|(_, n)| n.composing.is_some())
    }

    /// Where the lock screen's backdrop on `out`, at the output's current `fit`, comes from.
    fn lock_source(&self, out: &Output, fit: Fit) -> LockSource {
        let node = self.nodes.iter().find(|(o, _)| o == out).map(|(_, n)| n);
        let p = self.picture_at(out, fit.position);
        // A picture whose file went missing stays as its outputs show it, stretched.
        let stretched = p.is_some_and(|p| p.missing.is_some());
        match node {
            Some(n) if n.fit == Some(fit) || (stretched && n.fit.is_some()) => match &n.texture {
                Some(t) => LockSource::Shown(t.clone()),
                None => LockSource::Buffer(n.buffer),
            },
            // A built-in drawn at the output's size composes here.
            _ if p.is_some_and(|p| p.builtin.is_some() && p.source(fit.size()).is_some()) => {
                LockSource::Here
            }
            // A refit composes it on a job, or decodes or draws it first, and its landing
            // repaints the lock screen.
            _ if p.is_some_and(Picture::coming) => LockSource::Composing,
            _ => LockSource::Here,
        }
    }

    pub(crate) fn buffers(&self) -> (Vec<(Output, BufferId)>, Vec<BufferId>) {
        let shown = self.nodes.iter().map(|(o, n)| (o.clone(), n.buffer)).collect();
        (shown, self.fading.iter().map(|(_, b)| *b).collect())
    }
}

enum LockSource {
    Shown(GlesTexture),
    Buffer(BufferId),
    Composing,
    Here,
}

pub enum LockWall {
    /// The staged texture the desktop shows.
    Shown(GlesTexture),
    /// The desktop's buffer on the output, whose pixels are in memory: a built-in, or a picture
    /// staged in pixel memory.
    Shared(BufferId),
    /// A job is composing, decoding or drawing it; the lock screen keeps what it shows until then.
    Composing,
    /// Composed on the loop: a built-in the desktop shows at another fit.
    Composed(Canvas),
    None,
}

const FADE: Duration = Duration::from_millis(1200);
/// A desktop switch's fade to the next desktop's picture when no switch animation is set.
const DESKTOP_FADE: Duration = Duration::from_millis(250);
/// Until a slideshow looks again for pictures in an empty folder, whose drive may come later, and
/// for somebody who can see the desktop.
const SLIDE_RETRY: Duration = Duration::from_secs(60);
/// Pictures of a slideshow tried one after another before it waits for its interval: a cloud folder
/// that is offline lists thousands and reads none.
const BROKEN_AT_ONCE: usize = 20;
/// How long after a picture lands Alt+Tab's desktop still is composed: past `FADE`.
const STILL_WARM_DELAY: Duration = Duration::from_secs(2);

/// The wallpaper's decodes and drawings, run one at a time: switching desktops through several
/// pictures holds the one showing, the one fading out and at most one in the making. A decode in
/// reprise-decode is stopped once a newer wallpaper is set, so it never holds up that one.
#[derive(Default)]
pub struct Jobs {
    latest: AtomicU64,
    /// The wallpaper whose job runs.
    running: Mutex<Option<u64>>,
    ended: Condvar,
}

/// A job that takes longer hangs on its drive or reads a slow one: the next runs beside it.
const LONG_JOB: Duration = Duration::from_secs(2);

impl Jobs {
    fn next(&self) -> u64 {
        self.latest.fetch_add(1, Ordering::AcqRel) + 1
    }

    fn replaced(&self, serial: u64) -> bool {
        self.latest.load(Ordering::Acquire) != serial
    }

    /// `f`, once no other job runs, unless wallpaper `serial` was replaced by then.
    fn run<T>(&self, serial: u64, f: impl FnOnce() -> T) -> Option<T> {
        let waits = |running: &mut Option<u64>| running.is_some() && !self.replaced(serial);
        let (mut running, _) = (self.ended)
            .wait_timeout_while(lock(&self.running), LONG_JOB, waits)
            .unwrap_or_else(PoisonError::into_inner);
        if self.replaced(serial) {
            return None;
        }
        *running = Some(serial);
        drop(running);
        let done = f();
        // Not the turn of one that went ahead meanwhile.
        lock(&self.running).take_if(|s| *s == serial);
        self.ended.notify_all();
        Some(done)
    }
}

/// The copying of the configured pictures, one job at a time: a mount that no longer answers holds
/// one of the file threads, not one more at each change.
#[derive(Default)]
pub struct Copies {
    running: bool,
    /// Asked for meanwhile, with the `whole` of [`State::keep_wallpaper_files`].
    again: Option<bool>,
}

pub struct Slideshow {
    folder: PathBuf,
    timer: Option<RegistrationToken>,
    picking: bool,
    /// Every desktop without its own shows it; the state file keeps it for Settings' preview and
    /// for the next log on ([`repriseconf::SLIDESHOW_PICTURE`]).
    shown: Option<PathBuf>,
    /// The next pick goes on after it: `shown`, or an earlier one while the folder is empty.
    last: Option<PathBuf>,
    /// Picked since a picture last landed and not decoded: passed over.
    broken: Vec<PathBuf>,
    /// The last one that landed.
    good: Option<PathBuf>,
    /// What `[wallpaper] shuffle` picked this round, for the pick thread.
    order: Arc<Mutex<reprisefs::pictures::Shuffle>>,
}

struct WallpaperNode {
    buffer: BufferId,
    fit: Option<Fit>,
    /// The logical box the buffer covers; None until it first holds a picture.
    placed: Option<Rect>,
    composing: Option<Fit>,
    /// The staged dma-buf's texture the buffer shows, which the desktop water samples too.
    texture: Option<GlesTexture>,
    /// Made over a picture fading out: it waits unseen for the fade, which raises it.
    fades: bool,
}

impl WallpaperNode {
    /// Stretch the buffer over `b`; true when it moved.
    fn place(&mut self, scene: &mut crate::compositor::DeskScene, b: Rect) -> bool {
        if self.placed.is_none_or(|p| p == b) {
            return false;
        }
        scene.set_position(self.buffer, b.x, b.y);
        scene.buffer_set_dest_size(self.buffer, Some((b.width, b.height).into()));
        self.placed = Some(b);
        true
    }

    /// The buffer holds the picture composed for `fit`; a job composing another fit lands stale.
    fn shown(&mut self, fit: Fit, texture: Option<GlesTexture>) {
        self.fit = Some(fit);
        self.texture = texture;
        self.placed = Some(fit.rect);
        self.composing = None;
    }

    fn takes(&self, fit: Fit) -> bool {
        self.composing == Some(fit)
    }
}

/// `r` with the corner of `origin` at 0, 0.
fn seen_from(r: Rect, origin: Rect) -> Rect {
    Rect::new(r.x - origin.x, r.y - origin.y, r.width, r.height)
}

fn staged_of(staged: &[Staged], size: (u32, u32)) -> Option<Staged> {
    staged.iter().find(|p| staged_size(p) == size).cloned()
}

fn staged_size(p: &Staged) -> (u32, u32) {
    (p.size().0 as u32, p.size().1 as u32)
}

/// What an output's wallpaper depends on besides the image; an equal one keeps the buffer.
#[derive(Clone, Copy, PartialEq)]
struct Fit {
    rect: Rect,
    /// The box the picture is placed over ([`State::placed_box`]): `rect` but under Span.
    whole: Rect,
    scale: i32,
    /// The device pixels the output shows it at ([`State::shown_px`]).
    px: (u32, u32),
    position: Position,
    bg: Color,
}

impl Fit {
    /// The size it is composed at: the output's at the next whole scale.
    fn size(&self) -> (u32, u32) {
        let (w, h) = (self.rect.width * self.scale, self.rect.height * self.scale);
        (w as u32, h as u32)
    }

    /// Whether a picture composed for `other` shows the same at any place in the layout.
    fn same_pixels(self, other: Fit) -> bool {
        let placeless = |f: Fit| Fit {
            rect: seen_from(f.rect, f.rect),
            whole: seen_from(f.whole, f.rect),
            ..f
        };
        placeless(self) == placeless(other)
    }

    /// `img` composed for the output's `size` device pixels; `opaque` as in `composed_known`.
    fn compose<'a>(
        &self,
        img: &'a Canvas,
        size: (u32, u32),
        opaque: Option<bool>,
    ) -> Cow<'a, Canvas> {
        if self.position == Position::Span && self.whole != self.rect {
            let (w, h) = size;
            let c = reprisekit::wallpaper::spanned(img, w, h, self.whole, self.rect, self.bg);
            return Cow::Owned(c);
        }
        let (w, h, scale) = (size.0, size.1, self.scale as f32);
        crate::wallpaper::composed_known(img, w, h, self.position, self.bg, scale, opaque)
    }
}

/// A picture's path and what a file is reduced for ([`placing`]).
type PictureKey = (PathBuf, Option<Position>);

/// One output's part in a refit.
struct Shown {
    out: Output,
    fit: Fit,
    /// Its picture in [`Wallpaper::pictures`]; None for the desktop colour alone.
    picture: Option<usize>,
}

impl State {
    /// Put `path` (or nothing) under the desktop icons on every output.
    pub fn set_wallpaper(&mut self, path: Option<&Path>) {
        self.set_wallpapers(Paths::one(path));
    }

    /// A change to built-ins alone fades in over the pictures before (a new glass colour retints
    /// Glass's); any other shows the desktop colour on the outputs that change until their pictures
    /// land.
    fn set_wallpapers(&mut self, paths: Paths) {
        match &mut self.wallpaper {
            // Picked again: a file may hold another picture by now, and the old one stays up until
            // that is decoded.
            Some(w) if w.paths == paths => {
                w.pictures.retain(|p| p.builtin.is_some());
                self.change_wallpaper(paths, None);
            }
            Some(w) => {
                let drawn = (paths.all())
                    .filter(|p| !w.paths.all().any(|q| q == *p))
                    .all(|p| crate::wallpaper::builtin(p).is_some());
                self.change_wallpaper(paths, drawn.then_some(FADE));
            }
            None => self.change_wallpaper(paths, None),
        }
    }

    fn new_wallpaper(&self, paths: Paths) -> Wallpaper {
        Wallpaper { serial: self.wallpaper_jobs.next(), ..Wallpaper::new(paths) }
    }

    /// Over `fade` the outputs whose picture changes fade from the one before, which stays up until
    /// then; with none they show the desktop colour until theirs lands. Outputs whose picture stays
    /// keep their buffers, and pictures still shown are not decoded again.
    fn change_wallpaper(&mut self, paths: Paths, fade: Option<Duration>) {
        if paths.is_empty() {
            self.clear_wallpaper();
            return;
        }
        let mut next = self.new_wallpaper(paths);
        if let Some(d) = fade {
            next.fade_for = match self.config.effects.reduce_motion {
                true => Duration::ZERO,
                false => d,
            };
        }
        let mut cut = false;
        if let Some(old) = self.wallpaper.take() {
            next.pictures =
                (old.pictures.into_iter()).filter(|p| !p.failed).map(Picture::carried).collect();
            next.stills = old.stills;
            next.desk_stills = old.desk_stills;
            // A fade cut short leaves its pictures whole; a picture waiting unseen over the one
            // before for its fade to start is dropped, and the one before stays.
            let running = old.fade.is_some() || fade.is_none();
            for (o, mut n) in old.nodes {
                if running && n.fades {
                    self.scene.set_opacity(n.buffer, 1.0);
                    n.fades = false;
                }
                if old.paths.of(&o) == next.paths.of(&o) {
                    next.nodes.push((o, n));
                } else if fade.is_some() && !n.fades && next.paths.of(&o).is_some() {
                    self.scene.set_opacity(n.buffer, 1.0);
                    next.fading.push((o, n.buffer));
                } else {
                    self.scene.destroy(n.buffer);
                    cut = true;
                }
            }
            if running {
                cut |= !old.fading.is_empty();
                self.end_fade(old.fading);
            } else {
                // An output with no picture now shows the desktop colour at once.
                let (gone, kept): (Vec<_>, Vec<_>) =
                    (old.fading.into_iter()).partition(|(o, _)| next.paths.of(o).is_none());
                cut |= !gone.is_empty();
                self.end_fade(gone);
                next.fading.extend(kept);
                if next.fading.is_empty() {
                    for (_, n) in next.nodes.iter_mut().filter(|(_, n)| n.fades) {
                        self.scene.set_opacity(n.buffer, 1.0);
                        n.fades = false;
                    }
                }
            }
            if running || next.fading.is_empty() {
                self.water_fade(1.0);
                self.glass.fade(1.0);
            }
        }
        self.wallpaper = Some(next);
        if cut {
            crate::lockview::refit(self);
            self.redraw_all();
        }
        self.refit_wallpaper();
    }

    /// On a thread; the decode lands in [`State::wallpaper_loaded`].
    fn load_wallpaper(&mut self, path: PathBuf, position: Option<Position>, cut: Cut) {
        let Some(serial) = self.wallpaper.as_ref().map(|w| w.serial) else {
            return;
        };
        let at = path.clone();
        let tx = on_loop(&self.handle, "wallpaper", move |state, loaded| {
            state.wallpaper_loaded(serial, &at, position, cut, loaded)
        });
        let jobs = self.wallpaper_jobs.clone();
        reprisebus::thread::start("wallpaper", move || {
            // A skipped decode sends nothing: the wallpaper that wanted it is gone.
            let wanted = crate::wallpaper::Wanted {
                deadline: reprisekit::wallpaper::DECODE_DEADLINE,
                stop: &|| jobs.replaced(serial),
            };
            if let Some(loaded) = jobs.run(serial, || crate::wallpaper::load(&path, cut, wanted)) {
                let _ = tx.send(loaded);
            }
        });
    }

    /// A file that fails shows the desktop colour unless it showed before; a stale decode is
    /// dropped.
    fn wallpaper_loaded(
        &mut self,
        serial: u64,
        path: &Path,
        position: Option<Position>,
        cut: Cut,
        loaded: Option<Loaded>,
    ) {
        let Some(w) = self.wallpaper.as_mut() else {
            return;
        };
        if w.serial != serial {
            return;
        }
        let Some(p) = w.picture_mut(path, position) else {
            return;
        };
        if p.loading != Some(cut) {
            return;
        }
        p.loading = None;
        let slide = self.slideshow.as_mut().filter(|s| s.shown.as_deref() == Some(path));
        match loaded {
            Some(l) => {
                if let Some(show) = slide {
                    show.broken.clear();
                    show.good = Some(path.to_path_buf());
                }
                if !w.land_image(path, position, l) {
                    let mine: Vec<Output> = (w.nodes.iter())
                        .filter(|(o, _)| w.paths.of(o) == Some(path))
                        .map(|(o, _)| o.clone())
                        .collect();
                    for (o, node) in &mut w.nodes {
                        if mine.contains(o) {
                            node.fit = None;
                            node.composing = None;
                        }
                    }
                }
                self.refit_wallpaper();
                crate::lockview::refit(self);
                self.switcher_wallpaper_landed();
                self.warm_switcher_still_soon();
            }
            None if p.image.landed() => {
                log::warn!(
                    "wallpaper {}: no longer decodes, its outputs keep it as shown",
                    path.display()
                );
                p.missing = Some(cut);
                self.refit_wallpaper();
                crate::lockview::refit(self);
            }
            None if let Some(show) = slide => {
                // The picture before stays up until the next one lands.
                show.broken.push(path.to_path_buf());
                if show.broken.len() < BROKEN_AT_ONCE {
                    self.next_slide();
                } else {
                    let (folder, last) = (show.folder.clone(), show.last.clone());
                    self.slide_picked(&folder, last, None);
                }
            }
            None => {
                p.failed = true;
                self.refit_wallpaper();
                crate::lockview::refit(self);
                crate::greeterview::background_failed(self);
            }
        }
    }

    /// A moment after a picture landed, away from the frames that show it.
    fn warm_switcher_still_soon(&mut self) {
        crate::timers::once(&self.handle, STILL_WARM_DELAY, State::wallpaper_warm);
    }

    /// Start Alt+Tab's desktop stills, then let go of the pixels once they land; a compose, fade,
    /// decode or drawing under way lets go of them when it ends.
    pub(crate) fn wallpaper_warm(&mut self) {
        self.warm_switcher_still();
        if let Some(w) = self.wallpaper.as_mut() {
            w.warmed = true;
        }
        self.release_wallpaper();
    }

    fn release_wallpaper(&mut self) {
        let Some(w) = self.wallpaper.as_mut() else {
            return;
        };
        // The renderer's own import of a staged picture holds it until a later draw.
        if w.release() {
            self.free_textures();
        }
    }

    /// Decode or draw again the pixels of `still`'s picture, let go; on an idle, as the caller may
    /// be drawing.
    fn recall_wallpaper(&mut self, still: &DeskStill) {
        let size = still.output_size();
        let picture = (self.wallpaper.as_mut())
            .and_then(|w| w.picture_mut(&still.picture.0, still.picture.1))
            .filter(|p| !p.recalls(size) && p.recallable());
        if let Some(p) = picture {
            p.recall.push(size);
            self.handle.insert_idle(|state| state.refit_wallpaper());
        }
    }

    /// On a thread, one size after the other. Each picture lands as it is done, unless the
    /// wallpaper changed or no output wants that size any more.
    fn draw_builtins(&mut self, path: PathBuf, b: Builtin, sizes: Vec<(u32, u32)>) {
        let tx = on_loop(&self.handle, "wallpaper", move |state, (picture, staged)| {
            let Some(w) = state.wallpaper.as_mut() else {
                return;
            };
            if w.land_drawn(&path, picture) {
                if let Some(p) = w.picture_mut(&path, None) {
                    // A size drawn again replaces its staging.
                    p.staged.retain(|s| staged_size(s) != staged_size(&staged));
                    p.staged.push(staged);
                }
                state.refit_wallpaper();
                crate::lockview::refit(state);
                state.switcher_wallpaper_landed();
                state.warm_switcher_still_soon();
            }
        });
        let uploads = self.uploads();
        let serial = self.wallpaper.as_ref().map_or(0, |w| w.serial);
        let jobs = self.wallpaper_jobs.clone();
        reprisebus::thread::start("wallpaper", move || {
            for (w, h) in sizes {
                let Some(picture) = jobs.run(serial, || crate::wallpaper::draw(b, w, h)) else {
                    return;
                };
                let staged = Staged::new(uploads.as_ref(), &picture);
                if tx.send((picture, staged)).is_err() {
                    return;
                }
            }
        });
    }

    fn clear_wallpaper(&mut self) {
        if let Some(w) = self.wallpaper.take() {
            for (_, node) in w.nodes {
                self.scene.destroy(node.buffer);
            }
            self.end_fade(w.fading);
            self.glass.fade(1.0);
            self.water_configured();
            crate::lockview::refit(self);
            self.redraw_all();
        }
    }

    fn end_fade(&mut self, fading: Vec<(Output, BufferId)>) {
        for (_, b) in fading {
            self.scene.destroy(b);
        }
    }

    fn fade_wallpapers_over(&mut self, paths: Paths, fade_for: Duration) {
        match &self.wallpaper {
            Some(w) if w.paths == paths => {}
            Some(_) => self.change_wallpaper(paths, Some(fade_for)),
            None => self.set_wallpapers(paths),
        }
    }

    pub(crate) fn wallpaper_coming(&self) -> bool {
        self.wallpaper.as_ref().is_some_and(Wallpaper::coming)
    }

    /// Once every output has its picture; one that a slide to another desktop is about to show is
    /// there whole at once.
    fn start_fade(&mut self) {
        let (slides, water) = (self.slide_ahead(), self.water_on());
        if let Some(w) = self.wallpaper.as_mut().filter(|w| w.fade_due()) {
            let now = Instant::now();
            w.fade = Some(now);
            let coming = || w.nodes.iter().filter(|(_, n)| n.fades);
            for (_, n) in coming() {
                self.scene.set_whole_under_glass(n.buffer);
            }
            // Water draws its own fade, and moves under the glass anyway.
            if !slides && !water {
                let mut outputs: Vec<Output> = coming().map(|(o, _)| o.clone()).collect();
                let copies = self.copies.iter().filter(|(_, of)| outputs.contains(of));
                let copies: Vec<Output> = copies.map(|(copy, _)| copy.clone()).collect();
                outputs.extend(copies);
                self.glass.start_fade(&outputs);
            }
            if slides {
                self.finish_fade();
            } else {
                self.animate(crate::animclock::Anim::Wallpaper);
            }
        }
        if !self.wallpaper_coming() {
            self.slide_waited();
        }
    }

    /// The new pictures stand whole at once, and the glass over them.
    pub(crate) fn finish_fade(&mut self) {
        let end = self.wallpaper.as_ref().and_then(|w| Some(w.fade? + w.fade_for));
        if let Some(end) = end {
            self.wallpaper_fade_step(end);
        }
    }

    /// One frame of the fade from the picture before; whether it still runs.
    pub(crate) fn wallpaper_fade_step(&mut self, now: Instant) -> bool {
        let Some(w) = self.wallpaper.as_mut() else {
            return false;
        };
        let Some(at) = w.fade else {
            return false;
        };
        let since = now.saturating_duration_since(at);
        let t = (since.as_secs_f32() / w.fade_for.as_secs_f32().max(0.001)).min(1.0);
        let done = t >= 1.0;
        for (_, n) in &mut w.nodes {
            if n.fades {
                self.scene.set_opacity(n.buffer, t);
                n.fades = !done;
            }
        }
        let fading = if done {
            w.fade = None;
            std::mem::take(&mut w.fading)
        } else {
            Vec::new()
        };
        self.water_fade(t);
        self.glass.fade(t);
        self.end_fade(fading);
        if done {
            self.release_wallpaper();
        }
        self.redraw_all();
        !done
    }

    /// Follows `[wallpaper]` and the outputs' own pictures, at startup and after a reload. A new
    /// slideshow folder picks at once.
    pub fn apply_wallpaper_config(&mut self) {
        let Some(folder) = self.config.wallpaper.slideshow.clone() else {
            if let Some(t) = self.slideshow.take().and_then(|s| s.timer) {
                self.handle.remove(t);
            }
            // Also takes out a picture a crashed session left. The login screen keeps no state.
            if self.host != crate::compositor::Host::Greeter {
                crate::state::save_slideshow_picture(None);
            }
            let paper =
                (self.config.wallpaper).for_desktop(self.desktops.current).map(Path::to_path_buf);
            self.set_wallpapers(Paths::with_own(paper, &self.config.wallpaper));
            return;
        };
        if self.slideshow.as_ref().is_some_and(|s| s.folder == folder) {
            // The interval may have changed: count it from now.
            self.arm_slideshow(self.slide_interval());
            self.follow_desktop_wallpaper(FADE);
            return;
        }
        if let Some(t) = self.slideshow.take().and_then(|s| s.timer) {
            self.handle.remove(t);
        }
        self.slideshow = Some(Slideshow {
            folder,
            timer: None,
            picking: false,
            shown: None,
            last: None,
            broken: Vec::new(),
            good: None,
            order: Arc::default(),
        });
        self.next_slide();
        self.follow_desktop_wallpaper(FADE);
    }

    /// Copy the configured pictures off the loop, so they show on once renamed, moved or deleted.
    /// The other copies go when the config was read `whole` ([`Config::read_whole`](crate::config::Config::read_whole)).
    pub fn keep_wallpaper_files(&mut self, whole: bool) {
        // The login screen keeps no state.
        if self.host == crate::compositor::Host::Greeter {
            return;
        }
        if self.wallpaper_copies.running {
            self.wallpaper_copies.again = Some(whole);
            return;
        }
        self.wallpaper_copies.running = true;
        let files = self.config.wallpaper.picture_files();
        let dir = crate::wallpaper::kept_dir();
        self.spawn_fs_job(move || {
            reprisefs::keptpicture::keep(&dir, &files);
            if whole {
                reprisefs::keptpicture::remove_others(&dir, &files);
            }
            Box::new(|state: &mut State| {
                state.wallpaper_copies.running = false;
                if let Some(whole) = state.wallpaper_copies.again.take() {
                    state.keep_wallpaper_files(whole);
                }
            })
        });
    }

    /// None while the first pick of a slideshow that desktop `n` shows is under way.
    fn desktop_paths(&self, n: usize) -> Option<Paths> {
        let config = &self.config.wallpaper;
        let slide = match (&self.slideshow, config.desktop(n)) {
            (Some(s), DesktopWallpaper::Shared) if s.shown.is_none() && s.picking => return None,
            (Some(s), DesktopWallpaper::Shared) => s.shown.as_deref(),
            _ => None,
        };
        let paper = slide.or(config.for_desktop(n)).map(Path::to_path_buf);
        Some(Paths::with_own(paper, config))
    }

    fn follow_desktop_wallpaper(&mut self, fade_for: Duration) {
        if let Some(want) = self.desktop_paths(self.desktops.current) {
            self.fade_wallpapers_over(want, fade_for);
        }
    }

    /// Over the switch animation's duration, or [`DESKTOP_FADE`] without one.
    pub fn desktop_wallpaper_switched(&mut self) {
        let a = self.config.workspace_animation;
        let fade_for = match a.enabled() {
            true => Duration::from_millis(a.ms.into()),
            false => DESKTOP_FADE,
        };
        self.follow_desktop_wallpaper(fade_for);
    }

    /// Whether `out` shows its wallpaper, or has none to wait for.
    pub fn wallpaper_ready(&self, out: &Output) -> bool {
        if self.slideshow.as_ref().is_some_and(|s| s.picking) {
            return false;
        }
        let out = self.copy_source(out).unwrap_or(out);
        let position = self.position_on(out);
        self.wallpaper.as_ref().is_none_or(|w| {
            w.nodes.iter().any(|(o, n)| o == out && n.fit.is_some())
                || w.paths.of(out).is_none()
                || (w.picture_at(out, position))
                    .is_some_and(|p| p.failed || (p.missing.is_some() && p.loading.is_none()))
        })
    }

    pub fn slideshow_running(&self) -> bool {
        self.slideshow.is_some()
    }

    /// Picks on a thread and fades to it; the interval counts again from then. No-op without a
    /// slideshow or while a pick is under way.
    pub fn next_slide(&mut self) {
        let shuffle = self.config.wallpaper.shuffle;
        let Some(show) = self.slideshow.as_mut().filter(|s| !s.picking) else {
            return;
        };
        show.picking = true;
        let folder = show.folder.clone();
        let order = show.order.clone();
        let (last, broken) = (show.last.clone(), show.broken.clone());
        let state_file = crate::state::path();
        let picked_in = folder.clone();
        let tx = on_loop(&self.handle, "slideshow", move |state, (last, pick)| {
            state.slide_picked(&picked_in, last, pick)
        });
        reprisebus::thread::start("slideshow", move || {
            let last = last.or_else(|| repriseconf::slideshow_picture(&state_file));
            let mut list = reprisefs::pictures::in_folder(&folder);
            // The last one marks the place, broken or not.
            list.retain(|p| last.as_ref() == Some(p) || !broken.contains(p));
            let pick = if shuffle {
                let roll = reprisefs::pictures::roll();
                let mut order = lock(&order);
                order.next(&list, last.as_deref(), roll)
            } else {
                reprisefs::pictures::next(&list, last.as_deref())
            };
            let _ = tx.send((last, pick));
        });
    }

    /// `last` is what the pick went on after. `pick` is None for an empty folder; one for a folder
    /// the slideshow has left is dropped.
    fn slide_picked(&mut self, folder: &Path, last: Option<PathBuf>, pick: Option<PathBuf>) {
        let interval = self.slide_interval();
        let Some(show) = self.slideshow.as_mut().filter(|s| s.folder == folder) else {
            return;
        };
        show.picking = false;
        let pick = pick.filter(|p| !show.broken.contains(p));
        crate::state::save_slideshow_picture(pick.as_deref());
        let wait = match pick.is_none() && show.broken.is_empty() {
            true => SLIDE_RETRY,
            false => interval,
        };
        show.last = pick.clone().or(last);
        if pick.is_some() {
            show.shown = pick;
        } else {
            log::debug!("slideshow: no picture to show in {}", folder.display());
            let broken = std::mem::take(&mut show.broken);
            if show.shown.as_ref().is_some_and(|p| broken.contains(p)) {
                show.shown = show.good.clone().filter(|p| !broken.contains(p));
            }
        }
        self.follow_desktop_wallpaper(FADE);
        self.overview_rows_changed();
        self.arm_slideshow(wait);
    }

    fn slide_interval(&self) -> Duration {
        Duration::from_secs(u64::from(self.config.wallpaper.interval) * 60)
    }

    fn arm_slideshow(&mut self, wait: Duration) {
        let Some(show) = self.slideshow.as_mut() else {
            return;
        };
        if let Some(t) = show.timer.take() {
            self.handle.remove(t);
        }
        show.timer = Some(crate::timers::once(&self.handle, wait, |state| {
            if let Some(s) = state.slideshow.as_mut() {
                s.timer = None;
            }
            match state.idle.unseen {
                true => state.arm_slideshow(SLIDE_RETRY),
                false => state.next_slide(),
            }
        }));
    }

    fn position_on(&self, out: &Output) -> Position {
        let (id, connector) = plug(out);
        self.config.wallpaper.position_for(&connector, &id)
    }

    fn placement(&self, paths: &Paths, out: &Output) -> Position {
        placed(paths.of(out), self.position_on(out))
    }

    /// Under Span the box of every output spanning the same picture, else `out`'s own.
    fn placed_box(&self, paths: &Paths, out: &Output) -> Rect {
        let own = self.layout_box(Some(out));
        if self.placement(paths, out) != Position::Span {
            return own;
        }
        let path = paths.of(out);
        (self.own_outputs().iter())
            .filter(|o| paths.of(o) == path && self.placement(paths, o) == Position::Span)
            .map(|o| self.layout_box(Some(o)))
            .filter(|r| r.width > 0)
            .fold(own, |a, b| a.union(&b))
    }

    /// The device pixels `out` shows a picture over its box `rect` at, composed at `size`: `size`
    /// itself while a copy of `out` draws the picture at a scale of its own.
    fn shown_px(&self, out: &Output, rect: Rect, size: (u32, u32)) -> (u32, u32) {
        let scale = |o: &Output| o.current_scale().fractional_scale();
        let copied = (self.scene.outputs().iter())
            .any(|o| self.copy_source(o) == Some(out) && scale(o) != scale(out));
        if copied {
            return size;
        }
        let px = physical_size((rect.width, rect.height).into(), scale(out));
        (px.w as u32, px.h as u32)
    }

    /// None for an output without a place in the layout.
    fn fit(&self, paths: &Paths, out: &Output) -> Option<Fit> {
        let rect = self.layout_box(Some(out));
        if rect.width <= 0 {
            return None;
        }
        let mut fit = Fit {
            rect,
            whole: self.placed_box(paths, out),
            scale: self.draw_scale_at(Some(out)),
            px: (0, 0),
            position: self.placement(paths, out),
            bg: self.config.theme.colors.background,
        };
        fit.px = self.shown_px(out, rect, fit.size());
        Some(fit)
    }

    /// An output whose picture only moved keeps its buffer. A picture is decoded once for all its
    /// outputs (a built-in drawn once per size); pictures and sizes no output shows are dropped.
    pub fn refit_wallpaper(&mut self) {
        let outputs: Vec<Output> = self.own_outputs();
        // Taken out so the pictures are borrowed, not cloned; put back below.
        let Some(mut w) = self.wallpaper.take() else {
            self.water_configured();
            return;
        };
        w.nodes.retain(|(o, node)| {
            let alive = outputs.contains(o);
            if !alive {
                self.scene.destroy(node.buffer);
            }
            alive
        });
        (w.stills).retain(|s| outputs.contains(&s.of.out));
        (w.desk_stills).retain(|s| outputs.contains(&s.of.out));
        let mut shown: Vec<(Shown, Option<PictureKey>)> = Vec::new();
        for out in outputs {
            let Some(fit) = self.fit(&w.paths, &out) else {
                continue;
            };
            let configured = self.position_on(&out);
            let key = (w.paths.of(&out)).map(|p| (p.to_path_buf(), placing(p, configured)));
            let s = Shown { out, fit, picture: None };
            shown.push((s, key));
        }
        w.pictures.retain(|p| {
            (shown.iter()).any(|(_, k)| k.as_ref().is_some_and(|(path, at)| p.is(path, *at)))
        });
        let pictures = &w.pictures;
        let of_shown = |s: &Still| pictures.iter().any(|p| p.is(&s.of.picture.0, s.of.picture.1));
        w.stills.retain(of_shown);
        w.desk_stills.retain(of_shown);
        let shown: Vec<Shown> = (shown.into_iter())
            .map(|(mut s, key)| {
                s.picture = key.map(|(path, at)| {
                    (w.pictures.iter().position(|p| p.is(&path, at))).unwrap_or_else(|| {
                        w.pictures.push(Picture::new(&path, at));
                        w.pictures.len() - 1
                    })
                });
                s
            })
            .collect();
        let fading = !w.fading.is_empty();
        let mut loads = Vec::new();
        let mut draws = Vec::new();
        // Whether each picture can be shown, and the cut a file's outputs want.
        let (ready, wants): (Vec<bool>, Vec<Option<Cut>>) = (w.pictures.iter_mut().enumerate())
            .map(|(i, p)| {
                let mine: Vec<&Shown> = shown.iter().filter(|s| s.picture == Some(i)).collect();
                let sizes: Vec<(u32, u32)> = mine.iter().map(|s| s.fit.size()).collect();
                p.staged.retain(|s| sizes.contains(&staged_size(s)));
                if p.failed {
                    return (false, None);
                }
                match p.builtin.as_mut() {
                    // Each output shows its own size's picture once it is drawn;
                    // one faded to waits until every output's is.
                    Some((b, drawn)) => {
                        let new = drawn.want(&sizes);
                        if !new.is_empty() {
                            draws.push((p.path.clone(), *b, new));
                        }
                        (!fading || sizes.iter().all(|&s| drawn.has(s)), None)
                    }
                    None => {
                        let position = p.position.unwrap_or_default();
                        let mut want = Cut { position, w: 0, h: 0 };
                        for s in &mine {
                            let scale = if position.scales_to_screen() { s.fit.scale } else { 1 };
                            want.w = want.w.max((s.fit.whole.width * scale) as u32);
                            want.h = want.h.max((s.fit.whole.height * scale) as u32);
                        }
                        // A cut whose decode failed after the picture showed is not tried again.
                        let covered = p.image.covers(want) || p.missing == Some(want);
                        if !covered && want.w > 0 && p.loading != Some(want) {
                            p.loading = Some(want);
                            loads.push((p.path.clone(), p.position, want));
                        }
                        // A Span decode holds the whole picture, so when the box grows every part
                        // is composed from it at once and again once the larger decode lands.
                        let ready = covered || (position == Position::Span && p.image.landed());
                        (ready, (want.w > 0).then_some(want))
                    }
                }
            })
            .unzip();
        let mut changed = false;
        let mut unready = false;
        let mut compose = Vec::new();
        // Pictures whose pixels were let go and an output needs again, with its size.
        let mut recalled = Vec::new();
        let pictured: Vec<(Output, Option<usize>)> =
            shown.iter().map(|s| (s.out.clone(), s.picture)).collect();
        let water = self.water_on();
        for s in shown {
            let Shown { out, fit, picture } = s;
            let (b, size) = (fit.rect, fit.size());
            let at = w.nodes.iter().position(|(o, _)| *o == out);
            let Some(p) = picture.map(|i| (i, &w.pictures[i])).filter(|(_, p)| !p.failed) else {
                // The desktop colour alone: no picture here, or one that did not decode.
                if let Some(at) = at {
                    let (_, node) = w.nodes.remove(at);
                    self.scene.destroy(node.buffer);
                    changed = true;
                }
                continue;
            };
            let (i, p) = p;
            let (source, opaque) = match &p.builtin {
                _ if !ready[i] => (None, None),
                // Every built-in is opaque (`wallpapers` pins it): no scan.
                Some((_, drawn)) => (drawn.get(size).map(|p| &**p), Some(true)),
                None => (p.image.held().map(|l| &l.image), None),
            };
            // A built-in, opaque at the output's size, is the same over any background colour.
            let same = |n: &WallpaperNode| {
                n.fit.is_some_and(|f| match p.builtin {
                    Some(_) => f.size() == size && f.px == fit.px,
                    None => f.same_pixels(fit),
                })
            };
            let recalls = source.is_none() && p.recalls(size);
            if let Some(at) = at.filter(|&at| ready[i] && !recalls && same(&w.nodes[at].1)) {
                let node = &mut w.nodes[at].1;
                changed |= node.place(&mut self.scene, b);
                node.shown(fit, node.texture.clone());
                continue;
            }
            let Some(source) = source else {
                // Pixels let go: a missing file's outputs stretch what they or a sibling show, and
                // one beside an output that shows the same shares its buffer. Others recall them.
                if ready[i] {
                    let missing = p.missing.is_some();
                    if missing && let Some(at) = at {
                        let node = &mut w.nodes[at].1;
                        node.composing = None;
                        changed |= node.place(&mut self.scene, b);
                        continue;
                    }
                    // The desktop water takes the shared pixels only as a texture; without one
                    // the output recalls them, so the water gets their canvas.
                    let from = (w.nodes.iter()).find(|(o, n)| {
                        pictured.contains(&(o.clone(), Some(i)))
                            && match missing {
                                true => n.fit.is_some(),
                                false => !recalls && same(n) && (!water || n.texture.is_some()),
                            }
                    });
                    if at.is_none()
                        && let Some((_, from)) = from
                    {
                        let mut node = self.share_node(&w.fading, &out, from, b);
                        if !missing {
                            node.fit = Some(fit);
                        }
                        w.nodes.push((out, node));
                        changed = true;
                        continue;
                    }
                    if missing {
                        continue;
                    }
                    recalled.push((i, size));
                }
                unready = true;
                // Until its own picture is ready an output shows the one before, stretched.
                if let Some(at) = at {
                    changed |= w.nodes[at].1.place(&mut self.scene, b);
                }
                continue;
            };
            let i_node = match at {
                Some(at) => at,
                None => {
                    let node = self.wallpaper_node(&w.fading);
                    w.nodes.push((out, node));
                    w.nodes.len() - 1
                }
            };
            // A built-in's texture another output of the same sizes shows holds the same pixels.
            let twin = (w.nodes.iter())
                .filter(|_| p.builtin.is_some())
                .filter(|(_, n)| same(n))
                .find(|(o, n)| n.texture.is_some() && pictured.contains(&(o.clone(), Some(i))))
                .and_then(|(_, n)| n.texture.clone());
            let node = &mut w.nodes[i_node].1;
            let fading_in = node.fit.is_none() && node.fades;
            // A file's picture is composed and staged on a job, so the desktop water samples
            // the texture it shows.
            if let Some(image) = p.image.held() {
                changed |= node.place(&mut self.scene, b);
                if node.composing != Some(fit) {
                    node.composing = Some(fit);
                    compose.push((i_node, fit, size, Arc::clone(image), fading_in));
                }
                continue;
            }
            self.scene.set_position(node.buffer, b.x, b.y);
            let canvas = fit.compose(source, size, opaque);
            // Borrowed: the picture is shown as drawn, so what was staged is the canvas.
            let drawn = matches!(canvas, Cow::Borrowed(_));
            let renderer = self.backend.as_mut().map(|b| &mut b.renderer);
            let texture = match (twin, renderer, staged_of(&p.staged, size)) {
                (Some(t), Some(r), _) if drawn => {
                    self.scene.buffer_set_texture(node.buffer, r, t.clone());
                    let dest = Some((b.width, b.height).into());
                    self.scene.buffer_set_dest_size(node.buffer, dest);
                    Some(t)
                }
                (_, renderer, Some(st)) if drawn => {
                    st.show(&mut self.scene, renderer, node.buffer, &canvas, fit.scale, fit.px)
                }
                _ => {
                    upload_scaled(&mut self.scene, node.buffer, &canvas, fit.scale);
                    None
                }
            };
            node.shown(fit, texture.clone());
            changed = true;
            let out = w.nodes[i_node].0.clone();
            self.water_wallpaper(&out, &canvas, texture, fading_in);
        }
        for (i, size) in recalled {
            let p = &mut w.pictures[i];
            match p.builtin.as_mut() {
                Some((b, drawn)) => {
                    if drawn.redraw(size) {
                        draws.push((p.path.clone(), *b, vec![size]));
                    }
                }
                None => {
                    if let (Decode::Released(_), None, Some(want)) = (&p.image, p.loading, wants[i])
                    {
                        p.loading = Some(want);
                        loads.push((p.path.clone(), p.position, want));
                    }
                }
            }
        }
        for p in &mut w.pictures {
            p.recall.clear();
        }
        w.unready = unready;
        let compose: Vec<_> = (compose.into_iter())
            .map(|(i, fit, size, image, fading_in)| {
                (w.nodes[i].0.clone(), fit, size, image, fading_in)
            })
            .collect();
        self.wallpaper = Some(w);
        for (path, position, cut) in loads {
            self.load_wallpaper(path, position, cut);
        }
        for (path, b, sizes) in draws {
            self.draw_builtins(path, b, sizes);
        }
        for (out, fit, size, image, fading_in) in compose {
            self.compose_wallpaper(out, fit, size, image, fading_in);
        }
        self.start_fade();
        if changed {
            self.redraw_all();
        }
        self.water_configured();
        self.release_wallpaper();
    }

    /// [`State::refit_wallpaper`], decoding files that failed or went missing again: after an
    /// output change.
    pub fn retry_wallpaper(&mut self) {
        if let Some(w) = self.wallpaper.as_mut() {
            w.forget_failures();
        }
        self.refit_wallpaper();
    }

    /// The drive of a picture may be there now: its copy may have to go, and a file that failed or
    /// went missing is tried again. One whose decode hangs gets no second.
    pub(crate) fn wallpaper_mounts_changed(&mut self) {
        self.keep_wallpaper_files(false);
        let gone = |p: &Picture| p.failed || p.missing.is_some();
        if self.wallpaper.as_ref().is_some_and(|w| w.pictures.iter().any(gone)) {
            self.retry_wallpaper();
        }
    }

    /// An empty wallpaper buffer under the desktop icons; over `fading`, unseen until the fade.
    fn wallpaper_node(&mut self, fading: &[(Output, BufferId)]) -> WallpaperNode {
        let n = self.scene.buffer_create(self.layers.background);
        self.scene.buffer_set_opaque(n);
        // Desktop water draws the picture in its place.
        self.scene.set_enabled(n, !self.water_on());
        self.scene.lower_to_bottom(n);
        for &(_, old) in fading {
            self.scene.lower_to_bottom(old);
        }
        if !fading.is_empty() {
            self.scene.set_opacity(n, 0.0);
        }
        WallpaperNode {
            buffer: n,
            fit: None,
            placed: None,
            composing: None,
            texture: None,
            fades: !fading.is_empty(),
        }
    }

    /// A node for `out` with the buffer that `from` shows on another output, stretched over `b`.
    fn share_node(
        &mut self,
        fading: &[(Output, BufferId)],
        out: &Output,
        from: &WallpaperNode,
        b: Rect,
    ) -> WallpaperNode {
        let mut node = self.wallpaper_node(fading);
        self.scene.buffer_share(node.buffer, from.buffer);
        self.scene.set_position(node.buffer, b.x, b.y);
        self.scene.buffer_set_dest_size(node.buffer, Some((b.width, b.height).into()));
        node.fit = from.fit;
        node.texture = from.texture.clone();
        node.placed = Some(b);
        if let Some(t) = &from.texture {
            let t = crate::waterview::Picture::Texture(t.clone());
            self.water_picture(out, Pane::Desktop, t, false);
        }
        node
    }

    /// Dropped when the picture or the fit wanted changed meanwhile. The last output's to land
    /// starts the fade; until then `fading_in` holds the water's old picture under it.
    fn compose_wallpaper(
        &mut self,
        out: Output,
        fit: Fit,
        size: (u32, u32),
        image: Arc<Loaded>,
        fading_in: bool,
    ) {
        let uploads = self.uploads();
        self.spawn_job(move || {
            let canvas = fit.compose(&image.image, size, None).into_owned();
            let staged = Staged::new(uploads.as_ref(), &canvas);
            Box::new(move |state: &mut State| {
                let Some(w) = state.wallpaper.as_mut() else {
                    return;
                };
                let current = (w.picture_at(&out, fit.position))
                    .and_then(|p| p.image.held())
                    .is_some_and(|l| Arc::ptr_eq(l, &image));
                if !current {
                    return;
                }
                let Some((_, node)) = w.nodes.iter_mut().find(|(o, _)| *o == out) else {
                    return;
                };
                if !node.takes(fit) {
                    return;
                }
                let fading_in = fading_in && node.fades;
                let b = fit.rect;
                state.scene.set_position(node.buffer, b.x, b.y);
                let renderer = state.backend.as_mut().map(|b| &mut b.renderer);
                let texture = staged.show(
                    &mut state.scene,
                    renderer,
                    node.buffer,
                    &canvas,
                    fit.scale,
                    fit.px,
                );
                node.shown(fit, texture.clone());
                state.water_wallpaper(&out, &canvas, texture, fading_in);
                state.start_fade();
                state.release_wallpaper();
                crate::lockview::repaint_wall(state, &out);
                crate::securityview::repaint_wall(state, &out);
                state.redraw_all();
            })
        });
    }

    fn uploads(&self) -> Option<Uploads> {
        self.backend.as_ref().map(|b| b.uploads.clone())
    }

    /// The staged texture `out`'s wallpaper buffer shows, unless a job is composing another.
    pub fn wallpaper_texture(&self, out: &Output) -> Option<GlesTexture> {
        let w = self.wallpaper.as_ref()?;
        let (_, node) = w.nodes.iter().find(|(o, _)| o == out)?;
        (node.composing.is_none() && node.fit.is_some()).then(|| node.texture.clone())?
    }

    /// Whether `out` shows the desktop colour alone, with no picture to fade from.
    pub(crate) fn wallpaper_shows_nothing(&self, out: &Output) -> bool {
        (self.wallpaper.as_ref())
            .is_none_or(|w| w.shows_nothing_on(out, self.placement(&w.paths, out)))
    }

    /// The desktop's picture when it is composed for the output's current box and scale.
    pub fn lock_wallpaper(&self, out: &Output) -> LockWall {
        let Some(w) = self.wallpaper.as_ref() else {
            return LockWall::None;
        };
        let Some(fit) = self.fit(&w.paths, out) else {
            return LockWall::None;
        };
        match w.lock_source(out, fit) {
            LockSource::Shown(t) => LockWall::Shown(t),
            LockSource::Buffer(b) => LockWall::Shared(b),
            LockSource::Composing => LockWall::Composing,
            LockSource::Here => {
                self.wallpaper_canvas(out).map_or(LockWall::None, LockWall::Composed)
            }
        }
    }

    /// The wallpaper as `out` shows it: a copy of its buffer in memory, else composed
    /// from the decode; None once the pixels were let go and the buffer cannot stand in.
    pub fn wallpaper_canvas(&self, out: &Output) -> Option<Canvas> {
        let w = self.wallpaper.as_ref()?;
        let fit = self.fit(&w.paths, out)?;
        let size = fit.size();
        // A missing file's outputs show what they hold, stretched.
        let stretched = (w.picture_at(out, fit.position)).is_some_and(|p| p.missing.is_some());
        let node = (w.nodes.iter())
            .find(|(o, n)| o == out && (n.fit == Some(fit) || (stretched && n.fit.is_some())));
        if let Some((_, n)) = node
            && let Some(held) = n.fit
            && let Some(px) = self.scene.buffer_canvas(n.buffer)
        {
            let held = held.size();
            if px.len() == held.0 as usize * held.1 as usize {
                let c = Canvas::from_pixels(held.0, held.1, px);
                return Some(match held == size {
                    true => c,
                    false => c.resample_box(size.0, size.1),
                });
            }
        }
        let source = w.source(out, fit.position, size)?;
        Some(fit.compose(source, size, None).into_owned())
    }

    /// `w` x `h`, kept while `out` shows its picture; the background colour while that is not at
    /// hand.
    pub fn wallpaper_thumbnail(&mut self, out: &Output, w: i32, h: i32) -> Rc<Canvas> {
        self.shown_still(out, w, h).unwrap_or_else(|| {
            let fill = Canvas::new(w.max(1) as u32, h.max(1) as u32);
            Rc::new(fill.filled(self.config.theme.colors.background))
        })
    }

    fn shown_still(&mut self, out: &Output, w: i32, h: i32) -> Option<Rc<Canvas>> {
        let still = self.placed_still(&self.wallpaper.as_ref()?.paths, out, w, h)?;
        let wp = self.wallpaper.as_mut()?;
        if let Some(kept) = wp.kept(&wp.stills, &still) {
            return Some(kept);
        }
        let Some(src) = wp.pixels(&still) else {
            self.recall_wallpaper(&still);
            return None;
        };
        let made = Rc::new(still.compose(src.canvas()));
        wp.keep(|w| &mut w.stills, still, made.clone());
        Some(made)
    }

    /// Compose on a job the still `wallpaper_thumbnail` would return, so its first call finds it.
    pub fn warm_wallpaper_thumbnail(&mut self, out: &Output, w: i32, h: i32) {
        let shown = self.wallpaper.as_ref().map(|wp| &wp.paths);
        let still = shown.and_then(|paths| self.placed_still(paths, out, w, h));
        let (Some(still), Some(wp)) = (still, self.wallpaper.as_mut()) else {
            return;
        };
        if wp.kept(&wp.stills, &still).is_some() {
            return;
        }
        let Some(src) = wp.pixels(&still) else {
            // Once they land, `warm_switcher_still_soon` comes here again.
            self.recall_wallpaper(&still);
            return;
        };
        wp.warming += 1;
        let serial = wp.serial;
        self.spawn_job(move || {
            // A compose that panics still answers, so `warming` drops and the pixels can go.
            let made = crate::crash::guarded(|| still.compose(src.canvas())).ok();
            Box::new(move |state: &mut State| {
                if let Some(wp) = state.wallpaper.as_mut() {
                    if wp.serial == serial {
                        wp.warming -= 1;
                    }
                    if let Some(made) = made {
                        wp.keep(|w| &mut w.stills, still, Rc::new(made));
                    }
                }
                state.switcher_wallpaper_landed();
                state.release_wallpaper();
            })
        });
    }

    /// `w` x `h` in device pixels. None when desktop `desk` shows the desktop colour alone on
    /// `out`.
    pub(crate) fn desk_still(
        &self,
        out: &Output,
        desk: usize,
        w: i32,
        h: i32,
    ) -> Option<DeskStill> {
        self.placed_still(&self.desktop_paths(desk)?, out, w, h)
    }

    /// `out`'s part of `paths`.
    fn placed_still(&self, paths: &Paths, out: &Output, w: i32, h: i32) -> Option<DeskStill> {
        let path = paths.of(out)?;
        let layout = self.layout_box(Some(out));
        if layout.width <= 0 || layout.height <= 0 || w <= 0 || h <= 0 {
            return None;
        }
        Some(DeskStill {
            picture: (path.to_path_buf(), placing(path, self.position_on(out))),
            out: out.clone(),
            size: (w as u32, h as u32),
            layout: seen_from(layout, layout),
            whole: seen_from(self.placed_box(paths, out), layout),
            scale: self.draw_scale_at(Some(out)),
            position: self.placement(paths, out),
            bg: self.config.theme.colors.background,
        })
    }

    /// Of one file. Each lands in [`State::overview_wall_made`]; those that need the file share one
    /// decode, which ends once `stop` is set.
    pub(crate) fn make_desk_stills(&mut self, mut stills: Vec<DeskStill>, stop: Arc<AtomicBool>) {
        stills.retain(|s| !self.make_desk_still(s));
        let Some(cut) = covering(&stills) else {
            return;
        };
        self.spawn_fs_job(move || {
            let stopped = || stop.load(Ordering::Relaxed);
            let wanted = crate::wallpaper::Wanted {
                deadline: reprisekit::wallpaper::DECODE_DEADLINE,
                stop: &stopped,
            };
            let src = (!stopped())
                .then(|| crate::wallpaper::load(&stills[0].picture.0, cut, wanted))
                .flatten();
            let made: Vec<Option<Canvas>> =
                stills.iter().map(|s| Some(s.compose(&src.as_ref()?.image))).collect();
            Box::new(move |state: &mut State| {
                if !stop.load(Ordering::Relaxed) {
                    for (still, made) in stills.into_iter().zip(made) {
                        state.overview_wall_made(still, made);
                    }
                }
            })
        });
    }

    /// From the last overview's still, else on a job from the picture the outputs show or a
    /// built-in drawn at its size. False when its file needs a decode.
    fn make_desk_still(&mut self, still: &DeskStill) -> bool {
        let still = still.clone();
        if let Some(kept) = self.wallpaper.as_ref().and_then(|w| w.kept(&w.desk_stills, &still)) {
            let made = Canvas::clone(&kept);
            self.handle.insert_idle(move |state| state.overview_wall_made(still, Some(made)));
            return true;
        }
        let resident = self.wallpaper.as_ref().and_then(|w| w.pixels(&still));
        let builtin = crate::wallpaper::builtin(&still.picture.0);
        if resident.is_none() && builtin.is_none() {
            return false;
        }
        self.spawn_job(move || {
            let made = match (&resident, builtin) {
                (Some(src), _) => still.compose(src.canvas()),
                (None, Some(b)) => {
                    let (w, h) = still.size;
                    reprisekit::wallpapers::render(b, w, h)
                }
                (None, None) => unreachable!("checked above"),
            };
            Box::new(move |state: &mut State| state.overview_wall_made(still, Some(made)))
        });
        true
    }

    #[cfg(test)]
    pub(crate) fn wallpaper_let_go(&self) -> bool {
        (self.wallpaper.as_ref()).is_some_and(|w| {
            (w.pictures.iter())
                .all(|p| p.builtin.is_some() || matches!(p.image, Decode::Released(_)))
        })
    }

    pub(crate) fn keep_desk_still(&mut self, still: &DeskStill, made: &Canvas) {
        if let Some(w) = self.wallpaper.as_mut() {
            w.keep(|w| &mut w.desk_stills, still.clone(), Rc::new(made.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testsession::StoppedMount;

    #[test]
    fn every_output_of_a_staged_pictures_size_takes_it() {
        let staged = vec![Staged::new(None, &Canvas::new(1920, 1080))];
        for out in ["first", "second"] {
            let p = staged_of(&staged, (1920, 1080));
            assert_eq!(
                p.map(|p| p.size()),
                Some((1920, 1080)),
                "the {out} 1920x1080 output takes the staged picture"
            );
        }
        assert!(staged_of(&staged, (1280, 1024)).is_none());
    }

    #[test]
    fn a_job_for_a_replaced_wallpaper_is_skipped_and_one_that_hangs_holds_up_no_other() {
        let jobs = Jobs::default();
        let first = jobs.next();
        assert_eq!(jobs.run(first, || 1), Some(1));
        let (hangs, stuck) = std::sync::mpsc::channel::<()>();
        let (began, begun) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            s.spawn(|| {
                jobs.run(first, move || {
                    began.send(()).unwrap();
                    let _ = stuck.recv();
                })
            });
            begun.recv().unwrap();
            let second = jobs.next();
            assert_eq!(jobs.run(first, || 1), None);
            assert_eq!(jobs.run(second, || 2), Some(2));
            drop(hangs);
        });
    }

    #[test]
    fn a_stopped_decode_of_a_picture_set_again_since_does_not_clear_it() {
        let dir = crate::harness::scratch_dir("wallpaperview");
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        for p in [&a, &b] {
            image::RgbaImage::from_pixel(4, 4, image::Rgba([9, 9, 9, 255])).save(p).unwrap();
        }
        let mut h = crate::harness::Harness::with_config(crate::config::Config::default());
        h.output("A-1", 320, 200);
        h.state.set_wallpaper(Some(&a));
        let w = h.state.wallpaper.as_ref().unwrap();
        let p = &w.pictures[0];
        let (first, at, cut) = (w.serial, p.position, p.loading.expect("a decode for A"));
        h.state.set_wallpaper(Some(&b));
        h.state.set_wallpaper(Some(&a));
        h.state.wallpaper_loaded(first, &a, at, cut, None);
        assert_eq!(shown(&h), Some(a.as_path()));
        h.until("A's own decode lands", |s| {
            (s.wallpaper.as_ref()).is_some_and(|w| w.pictures.iter().any(|p| p.image.landed()))
        });
        assert_eq!(shown(&h), Some(a.as_path()));
    }

    /// Desktops 2 and 3 have their own built-ins, desktop 1 the main one.
    fn three_desktops() -> crate::harness::Harness {
        let mut config = crate::config::Config::parse(
            "[workspaces]\ncount = 3\n[wallpaper]\nimage = \"reprise:tarn/blue\"\n\
             desktops = [\"\", \"reprise:tarn/dusk\", \"reprise:fold/sand\"]\n",
        )
        .unwrap();
        config.workspace_animation.ms = 0;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("A-1", 320, 200);
        h.state.apply_wallpaper_config();
        h
    }

    fn shown(h: &crate::harness::Harness) -> Option<&Path> {
        h.state.wallpaper.as_ref()?.paths.shared.as_deref()
    }

    #[test]
    fn a_desktop_switchs_fade_steps_on_the_outputs_frames_over_its_time() {
        let mut h = three_desktops();
        h.state.switch_desktop(1);
        h.until("the fade to the next picture runs", |s| {
            s.wallpaper.as_ref().is_some_and(|w| w.fade.is_some())
        });
        let start = h.state.wallpaper.as_ref().unwrap().fade.unwrap();
        let shown = |h: &crate::harness::Harness| {
            let w = h.state.wallpaper.as_ref().unwrap();
            h.state.scene.opacity(w.nodes[0].1.buffer)
        };
        crate::animclock::step(&mut h.state, start + DESKTOP_FADE / 2);
        assert_eq!(shown(&h), Some(0.5));
        crate::animclock::assert_steps_until(
            &mut h.state,
            crate::animclock::Anim::Wallpaper,
            &["A-1"],
            start + DESKTOP_FADE / 2,
            start + DESKTOP_FADE,
        );
        assert_eq!(shown(&h), Some(1.0), "shown whole at its end");
        let w = h.state.wallpaper.as_ref().unwrap();
        assert!(w.fading.is_empty());
    }

    #[test]
    fn gl_glass_blurs_the_coming_picture_once_and_lets_go_of_the_one_before_at_the_end() {
        use crate::glass::{Backdrop, Hold, sheet_pane};
        let mut renderer = reprisefx::headless::renderer();
        let mut h = three_desktops();
        settle(&mut h);
        let copy = h.output("B-1", 320, 200);
        let own = h.state.scene.outputs()[0].clone();
        copy.change_current_state(None, None, None, Some(own.current_location()));
        h.state.sync_copies();
        h.state.retry_wallpaper();
        assert_eq!(h.state.copy_source(&copy), Some(&own));
        assert_eq!(h.state.wallpaper.as_ref().unwrap().nodes.len(), 1);
        let mut pane = Backdrop::new();
        let s = &mut h.state;
        let tree = s.scene.tree_create(s.layers.windows);
        pane.set(&mut s.scene, &s.glass, tree, Some(sheet_pane((200, 100), &[])));
        let mut blurs = |s: &State| {
            [&own, &copy].map(|output| {
                let (settings, clear) =
                    (Default::default(), smithay::backend::renderer::Color32F::BLACK);
                s.glass.begin(output, settings, reprisefx::Quality::Full, Hold::No);
                s.glass.update_backdrop(&mut renderer, &s.scene, output, clear, true);
                s.glass.blur().expect("the pane's blur")
            })
        };
        let first = blurs(&h.state);
        h.state.switch_desktop(1);
        h.until("the fade", |s| s.wallpaper.as_ref().is_some_and(|w| w.fade.is_some()));
        let start = h.state.wallpaper.as_ref().unwrap().fade.unwrap();
        let mut at = |n: u32| {
            crate::animclock::step(&mut h.state, start + DESKTOP_FADE * n / 4);
            blurs(&h.state)
        };
        let coming = at(1);
        for (coming, first) in coming.iter().zip(first) {
            assert!(coming.0 != first.0 && coming.1);
        }
        assert_eq!(at(3), coming, "nothing blurred again");
        assert_eq!(at(4), coming.map(|(blur, _)| (blur, false)));

        h.state.switch_desktop(2);
        h.until("the second fade", |s| s.wallpaper.as_ref().is_some_and(|w| w.fade.is_some()));
        assert!(blurs(&h.state).iter().all(|b| b.1));
        h.state.config.wallpaper.water = reprisekit::water::Water::Calm;
        h.state.water_configured();
        assert!(h.state.wallpaper.as_ref().unwrap().fade.is_none());
        assert!(!blurs(&h.state).iter().any(|b| b.1));
    }

    #[test]
    fn each_desktop_fades_to_its_own_picture_and_one_without_to_the_main_one() {
        let mut h = three_desktops();
        assert_eq!(shown(&h), Some(Path::new("reprise:tarn/blue")));
        h.state.switch_desktop(1);
        assert_eq!(shown(&h), Some(Path::new("reprise:tarn/dusk")));
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(w.fade_for, DESKTOP_FADE, "no switch animation: a short fade");
        h.state.switch_desktop(0);
        assert_eq!(shown(&h), Some(Path::new("reprise:tarn/blue")));
    }

    #[test]
    fn under_reduce_motion_a_desktop_switch_cuts_to_the_next_picture() {
        let mut h = crate::harness::Harness::with_toml(
            "[effects]\nreduce_motion = true\n[workspaces]\ncount = 3\nanimation = \"slide\"\n\
             [wallpaper]\nimage = \"reprise:tarn/blue\"\n\
             desktops = [\"\", \"reprise:tarn/dusk\"]\n",
        );
        h.output("A-1", 320, 200);
        h.state.apply_wallpaper_config();
        h.state.switch_desktop(1);
        assert_eq!(shown(&h), Some(Path::new("reprise:tarn/dusk")));
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(w.fade_for, Duration::ZERO);
    }

    #[test]
    fn switching_through_desktops_keeps_two_pictures_at_most() {
        let mut h = three_desktops();
        settle(&mut h);
        for n in [1, 2, 0, 2, 1] {
            h.state.switch_desktop(n);
            let w = h.state.wallpaper.as_ref().unwrap();
            assert!(
                w.fading.len() <= 1,
                "one output: the picture fading out is one buffer, got {}",
                w.fading.len()
            );
        }
        assert_eq!(shown(&h), Some(Path::new("reprise:tarn/dusk")));
        end_fade(&mut h);
        let w = h.state.wallpaper.as_ref().unwrap();
        assert!(
            w.pictures.iter().any(|p| p.shows_something()),
            "the last desktop's picture is drawn though the ones before were skipped"
        );
    }

    fn settle(h: &mut crate::harness::Harness) {
        let output = h.state.scene.outputs()[0].clone();
        h.until("the wallpaper", |s| s.wallpaper_ready(&output));
    }

    fn end_fade(h: &mut crate::harness::Harness) {
        h.until("the fade", |s| s.wallpaper.as_ref().is_some_and(|w| w.fade.is_some()));
        crate::animclock::step(&mut h.state, Instant::now() + DESKTOP_FADE);
        h.until("the picture before gone", |s| {
            s.wallpaper.as_ref().is_some_and(|w| w.fading.is_empty())
        });
    }

    fn shown_buffer(h: &crate::harness::Harness) -> BufferId {
        h.state.wallpaper.as_ref().unwrap().nodes[0].1.buffer
    }

    #[test]
    fn a_second_switch_before_the_next_picture_is_ready_keeps_the_one_on_screen() {
        let mut h = three_desktops();
        settle(&mut h);
        let first = shown_buffer(&h);
        h.state.switch_desktop(1);
        h.state.switch_desktop(2);
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(w.buffers().1, vec![first], "desktop 1's picture stays under");
        assert!(h.state.scene.enabled(first));
        assert_eq!(h.state.scene.opacity(first), Some(1.0));
    }

    #[test]
    fn a_switch_mid_fade_fades_from_the_incoming_picture_at_full_opacity() {
        let mut h = three_desktops();
        settle(&mut h);
        h.state.switch_desktop(1);
        h.until("the fade", |s| s.wallpaper.as_ref().is_some_and(|w| w.fade.is_some()));
        let second = shown_buffer(&h);
        h.state.switch_desktop(2);
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(w.buffers().1, vec![second], "desktop 2's picture stays under");
        assert_eq!(h.state.scene.opacity(second), Some(1.0));
    }

    #[test]
    fn a_built_in_refit_at_a_new_background_shows_its_staged_picture_again() {
        let mut h = crate::harness::Harness::new();
        h.output("A-1", 320, 200);
        h.state.set_wallpaper(Some(Path::new("reprise:tarn/blue")));
        let staged = |h: &crate::harness::Harness| {
            let w = h.state.wallpaper.as_ref().expect("a wallpaper");
            (
                (w.pictures.iter())
                    .flat_map(|p| p.staged.iter().map(staged_size))
                    .collect::<Vec<_>>(),
                w.nodes.len(),
            )
        };
        h.until("the picture", |s| s.wallpaper.as_ref().is_some_and(|w| w.nodes.len() == 1));
        assert_eq!(staged(&h), (vec![(320, 200)], 1), "the landed picture shows and stays staged");
        h.state.config.theme.colors.background = Color::rgb(32, 64, 96);
        h.state.refit_wallpaper();
        let w = h.state.wallpaper.as_ref().expect("a wallpaper");
        let node = &w.nodes[0].1;
        assert!(node.fit.is_some_and(|f| f.bg == Color::rgb(32, 64, 96)));
        assert_eq!(staged(&h).0, vec![(320, 200)], "the staged picture is kept for the next refit");
    }

    #[test]
    fn every_position_composes_a_see_through_picture_opaque() {
        // Every alpha with every premultiplied grey it allows.
        let mut img = Canvas::new(256, 256);
        for a in 0..256u32 {
            for v in 0..256u32 {
                img.pixels[(a * 256 + v) as usize] = (a << 24) | (v.min(a) * 0x01_01_01);
            }
        }
        let rect = Rect::new(0, 0, 256, 256);
        let tall = Rect::new(0, 0, 300, 700);
        let positions = ["center", "tile", "stretch", "fill", "fit", "span"];
        for position in positions.map(|p| Position::parse(p).unwrap()) {
            for (rect, whole) in [(rect, rect), (tall, tall), (rect, Rect::new(0, 0, 900, 700))] {
                for scale in [1, 2] {
                    let fit = Fit {
                        rect,
                        whole,
                        scale,
                        px: ((rect.width * scale) as u32, (rect.height * scale) as u32),
                        position,
                        bg: Color::rgb(3, 130, 255),
                    };
                    let c = fit.compose(&img, fit.size(), None);
                    assert!(
                        c.pixels.iter().all(|p| p >> 24 == 0xFF),
                        "{position:?} at {rect:?} of {whole:?}, scale {scale}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_picture_hides_what_lies_beneath_it() {
        let (mut h, dir) = file_shown("beneath");
        let grey = [0.5, 0.5, 0.5, 1.0];
        let below = (h.state.scene).rect_create(h.state.layers.background, (320, 200), grey);
        h.state.scene.lower_to_bottom(below);
        assert!(h.state.scene.outputs_drawing(&[below.into()]).is_empty());
        let shown = node_of(&h, "A-1").unwrap();
        h.state.scene.set_opacity(shown, 0.5);
        assert_eq!(
            h.state.scene.outputs_drawing(&[below.into()]).len(),
            1,
            "a picture fading in shows it"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_fit_shown_at_once_turns_away_the_job_composing_an_older_one() {
        let mut scene = crate::compositor::DeskScene::new();
        let root = scene.root();
        let fit = |width| Fit {
            rect: Rect::new(0, 0, width, 540),
            whole: Rect::new(0, 0, width, 540),
            scale: 2,
            px: (width as u32 * 2, 1080),
            position: Position::Stretch,
            bg: Color::rgb(0, 0, 0),
        };
        let mut node = WallpaperNode {
            buffer: scene.buffer_create(root),
            fit: Some(fit(1920)),
            placed: Some(fit(1920).rect),
            composing: Some(fit(1280)),
            texture: None,
            fades: false,
        };
        assert!(node.takes(fit(1280)));
        node.shown(fit(960), None);
        assert!(!node.takes(fit(1280)));
        assert!(node.fit == Some(fit(960)));
    }

    #[test]
    fn a_desktop_still_is_kept_while_its_output_shows_the_same_picture() {
        let a = (PathBuf::from("/srv/w/a.jpg"), Some(Position::Stretch));
        let o = output("A-1");
        let key = |width| DeskStill {
            picture: a.clone(),
            out: o.clone(),
            size: (160, 90),
            layout: Rect::new(0, 0, width, 1080),
            whole: Rect::new(0, 0, width, 1080),
            scale: 1,
            position: Position::Stretch,
            bg: Color::rgb(0, 0, 0),
        };
        let mut w = one("/srv/w/a.jpg");
        let still = Rc::new(Canvas::new(160, 90));
        w.keep(|w| &mut w.stills, key(1920), still.clone());
        assert!((w.kept(&w.stills, &key(1920))).is_some_and(|s| Rc::ptr_eq(&s, &still)));
        assert!(w.kept(&w.stills, &key(2560)).is_none(), "a new layout misses");
        land(&mut w, Canvas::new(4, 4));
        assert!(
            w.kept(&w.stills, &key(1920)).is_some(),
            "a decode of the same picture landing keeps it"
        );
        let b = Path::new("/srv/w/b.jpg");
        w.paths = Paths::one(Some(b));
        w.pictures.push(Picture::new(b, Some(Position::Stretch)));
        assert!(w.kept(&w.stills, &key(1920)).is_none());
        w.keep(|w| &mut w.stills, key(1920), Rc::new(Canvas::new(160, 90)));
        assert!(
            w.kept(&w.stills, &key(1920)).is_none(),
            "a job's still of the picture before is dropped"
        );
    }

    #[test]
    fn the_pixels_go_only_once_the_stills_are_warm_and_every_output_shows_its_picture() {
        let mut scene = crate::compositor::DeskScene::new();
        let root = scene.root();
        let fit = Fit {
            rect: Rect::new(0, 0, 1920, 1080),
            whole: Rect::new(0, 0, 1920, 1080),
            scale: 1,
            px: (1920, 1080),
            position: Position::Stretch,
            bg: Color::rgb(0, 0, 0),
        };
        let mut w = one("/srv/w/a.jpg");
        land(&mut w, Canvas::new(4, 4));
        w.nodes = vec![(
            output("A-1"),
            WallpaperNode {
                buffer: scene.buffer_create(root),
                fit: None,
                placed: None,
                composing: Some(fit),
                texture: None,
                fades: false,
            },
        )];
        let held = |w: &Wallpaper| w.pictures[0].image.held().is_some();
        w.release();
        assert!(held(&w));
        w.warmed = true;
        w.warming = 1;
        w.nodes[0].1.shown(fit, None);
        w.release();
        assert!(held(&w), "a still is still being composed");
        w.warming = 0;
        w.nodes[0].1.composing = Some(fit);
        w.release();
        assert!(held(&w));
        w.nodes[0].1.shown(fit, None);
        w.fading.push((output("A-1"), scene.buffer_create(root)));
        w.release();
        assert!(held(&w), "the fade has not run");
        w.fading.clear();
        w.pictures[0].loading = Some(Cut { position: Position::Stretch, w: 1920, h: 1080 });
        w.release();
        assert!(held(&w), "a decode is under way");
        w.pictures[0].loading = None;
        let mut drawing = Picture::new(Path::new("reprise:tarn/blue"), None);
        (drawing.builtin.as_mut().unwrap().1).want(&[(1920, 1080)]);
        w.pictures.push(drawing);
        w.release();
        assert!(held(&w), "a built-in is being drawn");
        w.pictures.pop();
        w.release();
        assert!(
            matches!(w.pictures[0].image, Decode::Released(None)),
            "let go, with the cut it covered"
        );
        assert!(w.pictures[0].image.covers(Cut { position: Position::Stretch, w: 3840, h: 2160 }));
    }

    /// A 320x200 output A-1 showing a one-colour picture file, filled, its decode landed and
    /// composed; and the folder to remove.
    fn file_shown(test: &str) -> (crate::harness::Harness, PathBuf) {
        let dir = crate::harness::scratch_dir(test);
        let a = dir.join("a.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 80, 120, 255])).save(&a).unwrap();
        let text = format!("[wallpaper]\nimage = \"{}\"\n", a.display());
        let mut h = crate::harness::Harness::with_toml(&text);
        h.state.apply_wallpaper_config();
        h.output("A-1", 320, 200);
        h.until("A-1 composed", settled);
        (h, dir)
    }

    fn settled(s: &State) -> bool {
        (s.wallpaper.as_ref()).is_some_and(|w| {
            w.pictures.iter().all(|p| p.loading.is_none())
                && (w.nodes.iter()).all(|(_, n)| n.composing.is_none() && n.fit.is_some())
        })
    }

    #[test]
    fn a_shown_file_lets_go_of_its_decode_and_decodes_again_for_a_new_scale() {
        let (mut h, dir) = file_shown("release");
        let buffer = node_of(&h, "A-1");
        h.state.wallpaper_warm();
        fn picture(h: &crate::harness::Harness) -> &Picture {
            &h.state.wallpaper.as_ref().unwrap().pictures[0]
        }
        assert!(
            matches!(picture(&h).image, Decode::Released(_)),
            "the decode goes once its output shows it"
        );
        h.state.refit_wallpaper();
        assert!(picture(&h).loading.is_none(), "the fit shown needs no decode again");
        let a = out(&h, "A-1");
        h.rescale(&a, 2.0);
        assert!(picture(&h).loading.is_some());
        assert!(
            matches!(h.state.lock_wallpaper(&a), LockWall::Composing),
            "the lock screen keeps what it shows meanwhile"
        );
        assert_eq!(node_of(&h, "A-1"), buffer, "the picture shown stays up meanwhile");
        h.until("the decode lands and composes at scale 2", |s| {
            settled(s)
                && (s.wallpaper.as_ref())
                    .is_some_and(|w| w.nodes[0].1.fit.is_some_and(|f| f.scale == 2))
        });
        assert_eq!(node_of(&h, "A-1"), buffer);
        let c = h.state.wallpaper_canvas(&a).expect("the decode held again");
        assert!(c.pixels.iter().all(|&p| p == 0xFF28_5078));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_look_that_shows_the_desktop_in_alt_tab_gets_its_still_before_the_first_one() {
        let (mut h, dir) = file_shown("look");
        h.state.wallpaper_warm();
        let a = dir.join("a.png");
        let glass = format!(
            "[appearance]\ninterface = \"glass\"\n[wallpaper]\nimage = \"{}\"\n",
            a.display()
        );
        crate::configwatch::reload(&mut h.state, crate::config::Config::parse(&glass).unwrap());
        assert!(!first_picture(&h).recall.is_empty(), "the look asks for the pixels let go");
        h.until("decoded again", |s| {
            settled(s) && s.wallpaper.as_ref().is_some_and(|w| w.pictures[0].image.held().is_some())
        });
        h.state.wallpaper_warm();
        h.until("the still", |s| s.wallpaper.as_ref().is_some_and(|w| !w.stills.is_empty()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_output_that_only_moves_keeps_its_picture_and_still_and_a_like_one_shares_them() {
        let (mut h, dir) = file_shown("moved");
        let a = out(&h, "A-1");
        let still = h.state.wallpaper_thumbnail(&a, 32, 20);
        h.state.wallpaper_warm();
        let buffer = node_of(&h, "A-1");
        let b = h.add_output("B-1", 320, 200, Some((0, 0)));
        crate::output::set_placement(&a, Some((320, 0).into()));
        h.state.update_layout();
        assert_eq!(h.state.layout_box(Some(&a)).x, 320);
        let w = h.state.wallpaper.as_ref().unwrap();
        assert!(w.pictures[0].loading.is_none());
        assert_eq!(node_of(&h, "A-1"), buffer);
        let placed = |o: &Output| w.nodes.iter().find(|(n, _)| n == o).and_then(|(_, n)| n.placed);
        assert_eq!(placed(&a), Some(Rect::new(320, 0, 320, 200)));
        assert_eq!(placed(&b), Some(Rect::new(0, 0, 320, 200)));
        assert_eq!(canvas(&h, "B-1"), canvas(&h, "A-1"));
        assert!(Rc::ptr_eq(&h.state.wallpaper_thumbnail(&a, 32, 20), &still));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_gone_missing_after_its_decode_went_stays_as_shown() {
        let (mut h, dir) = file_shown("missing");
        let buffer = node_of(&h, "A-1");
        h.state.wallpaper_warm();
        std::fs::remove_dir_all(&dir).unwrap();
        let a = out(&h, "A-1");
        h.rescale(&a, 2.0);
        h.until("the decode again fails", settled);
        let w = h.state.wallpaper.as_ref().expect("the wallpaper stays");
        let p = &w.pictures[0];
        assert!(!p.failed && p.missing.is_some());
        assert_eq!(node_of(&h, "A-1"), buffer);
        assert!(
            matches!(h.state.lock_wallpaper(&a), LockWall::Shared(_) | LockWall::Shown(_)),
            "the lock screen shows it too"
        );
        let water = (h.state.wallpaper_canvas(&a)).expect("the buffer at scale 1");
        assert_eq!((water.width, water.height), (320, 200), "160x100 at scale 2");
        let (sw, sh) = (32, 20);
        h.state.wallpaper_thumbnail(&a, sw, sh);
        h.state.refit_wallpaper();
        assert!(
            h.state.wallpaper.as_ref().unwrap().pictures[0].loading.is_none(),
            "a still does not try the missing file again"
        );
    }

    fn first_picture(h: &crate::harness::Harness) -> &Picture {
        &h.state.wallpaper.as_ref().unwrap().pictures[0]
    }

    #[test]
    fn an_output_joining_while_the_file_is_missing_stretches_a_sibling_until_it_decodes() {
        let (mut h, dir) = file_shown("missing-join");
        let b = h.output("B-1", 320, 200);
        h.until("B-1 composed", settled);
        h.state.wallpaper_thumbnail(&b, 32, 20);
        h.state.wallpaper_warm();
        let file = dir.join("a.png");
        let png = std::fs::read(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        let stills = &h.state.wallpaper.as_ref().unwrap().stills;
        assert!(stills.iter().any(|s| s.of.out == b));
        h.unplug(&b);
        let stills = &h.state.wallpaper.as_ref().unwrap().stills;
        assert!(stills.iter().all(|s| s.of.out != b));
        let b = h.output("B-1", 240, 200);
        assert!(first_picture(&h).missing.is_some());
        let shared = node_of(&h, "B-1");
        assert!(shared.is_some() && shared != node_of(&h, "A-1"));
        assert!(
            matches!(h.state.lock_wallpaper(&b), LockWall::Shared(_) | LockWall::Shown(_)),
            "the lock screen shows what B-1 shows"
        );
        let water = h.state.wallpaper_canvas(&b).expect("B-1's picture");
        assert!(water.pixels.iter().all(|&p| p == 0xFF28_5078));
        h.state.refit_wallpaper();
        assert!(first_picture(&h).loading.is_none());
        std::fs::write(&file, png).unwrap();
        h.unplug(&b);
        let b = h.output("B-1", 240, 200);
        h.until("B-1 composed", settled);
        assert!(first_picture(&h).missing.is_none());
        let w = h.state.wallpaper.as_ref().unwrap();
        let (_, node) = w.nodes.iter().find(|(o, _)| *o == b).unwrap();
        assert_eq!(node.fit.map(|f| f.rect), Some(h.state.layout_box(Some(&b))));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_output_back_alone_while_the_file_is_missing_shows_the_colour_until_an_output_change() {
        let (mut h, dir) = file_shown("missing-alone");
        h.state.wallpaper_warm();
        let file = dir.join("a.png");
        let png = std::fs::read(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        let a = out(&h, "A-1");
        h.unplug(&a);
        let a = h.output("A-1", 320, 200);
        assert!(h.state.wallpaper_shows_nothing(&a));
        assert!(matches!(h.state.lock_wallpaper(&a), LockWall::None));
        h.until("the decode fails", all_failed);
        assert!(h.state.wallpaper_shows_nothing(&a));
        std::fs::write(&file, png).unwrap();
        h.unplug(&a);
        h.output("A-1", 320, 200);
        h.until("the file decodes again", |s| {
            settled(s) && s.wallpaper.as_ref().is_some_and(|w| w.nodes.len() == 1)
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn all_failed(s: &State) -> bool {
        (s.wallpaper.as_ref()).is_some_and(|w| w.pictures.iter().all(|p| p.failed))
    }

    #[test]
    fn a_file_that_never_decoded_is_tried_again_when_picked_again() {
        let dir = crate::harness::scratch_dir("unmounted");
        let a = dir.join("a.png");
        std::fs::write(&a, b"not a picture").unwrap();
        let text = format!("[wallpaper]\nimage = \"{}\"\n", a.display());
        let mut h = crate::harness::Harness::with_toml(&text);
        h.state.apply_wallpaper_config();
        let o = h.output("A-1", 320, 200);
        h.until("the decode fails", all_failed);
        assert!(h.state.wallpaper_shows_nothing(&o));
        image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 80, 120, 255])).save(&a).unwrap();
        h.state.apply_wallpaper_config();
        h.until("the file decodes", |s| {
            settled(s) && s.wallpaper.as_ref().is_some_and(|w| w.nodes.len() == 1)
        });
    }

    #[test]
    fn a_background_set_again_shows_what_its_file_holds_now() {
        use repriseconf::wallpaper::{Screens, Seen, set_background};
        let (mut h, dir) = file_shown("again");
        crate::fsjobs::setup(&mut h.state);
        let (a, config) = (dir.join("a.png"), dir.join("config.toml"));
        let text = format!("[wallpaper]\nimage = \"{}\"\n", a.display());
        std::fs::write(&config, &text).unwrap();
        h.state.config_file = text.parse().unwrap();
        h.state.config_path = config.clone();
        crate::configwatch::setup(&mut h.state, crate::configwatch::stamp(&config));
        h.until("the config is watched", |s| !s.config_watch.syncing());
        let (o, buffer) = (out(&h, "A-1"), node_of(&h, "A-1"));
        image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 40, 0, 255])).save(&a).unwrap();
        set_background(&config, &a, &Screens::Desktop, &Seen::default(), &Default::default())
            .unwrap();
        h.until("the new picture shows", |s| {
            settled(s) && s.wallpaper_canvas(&o).is_some_and(|c| c.pixels[0] == 0xFFC8_2800)
        });
        assert_eq!(node_of(&h, "A-1"), buffer, "the old one stays up meanwhile");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_decode_failing_after_the_warm_lets_go_of_the_pictures_shown() {
        let dir = crate::harness::scratch_dir("late");
        let (a, bad) = (dir.join("a.png"), dir.join("bad.png"));
        image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 80, 120, 255])).save(&a).unwrap();
        std::fs::write(&bad, b"not a picture").unwrap();
        let text = format!(
            "[wallpaper]\nimage = \"{}\"\n[[outputs]]\nname = \"B-1\"\nwallpaper = \"{}\"\n",
            a.display(),
            bad.display()
        );
        let mut h = crate::harness::Harness::with_toml(&text);
        h.state.apply_wallpaper_config();
        h.output("A-1", 320, 200);
        h.until("A-1 composed", settled);
        h.add_output("B-1", 320, 200, None);
        assert!(first_picture(&h).image.held().is_some());
        h.state.wallpaper_warm();
        assert!(first_picture(&h).image.held().is_some(), "B-1's decode is under way");
        h.until("B-1's file fails", |s| {
            (s.wallpaper.as_ref()).is_some_and(|w| w.pictures.iter().any(|p| p.failed))
        });
        assert!(matches!(first_picture(&h).image, Decode::Released(_)));
    }

    #[test]
    fn a_built_in_let_go_keeps_its_pixels_over_a_new_background() {
        let mut h = crate::harness::Harness::new();
        h.output("A-1", 320, 200);
        h.state.set_wallpaper(Some(Path::new("reprise:tarn/blue")));
        h.until("A-1 shows the built-in", |s| {
            settled(s) && s.wallpaper.as_ref().is_some_and(|w| w.nodes.len() == 1)
        });
        let buffer = node_of(&h, "A-1");
        h.state.wallpaper_warm();
        assert!(!drawn_at(&h, 0, (320, 200)), "the drawing goes once its output shows it");
        h.state.config.theme.colors.background = Color::rgb(32, 64, 96);
        h.state.refit_wallpaper();
        assert_eq!(node_of(&h, "A-1"), buffer, "the picture shown stays up");
        let w = h.state.wallpaper.as_ref().unwrap();
        assert!(w.nodes[0].1.fit.is_some_and(|f| f.bg == Color::rgb(32, 64, 96)));
        assert!(!drawing(&h, 0), "an opaque built-in is not drawn again");
    }

    fn drawn_at(h: &crate::harness::Harness, i: usize, size: (u32, u32)) -> bool {
        let w = h.state.wallpaper.as_ref().unwrap();
        (w.pictures[i].builtin.as_ref()).is_some_and(|(_, d)| d.get(size).is_some())
    }

    fn drawing(h: &crate::harness::Harness, i: usize) -> bool {
        let w = h.state.wallpaper.as_ref().unwrap();
        (w.pictures[i].builtin.as_ref()).is_some_and(|(_, d)| d.busy())
    }

    #[test]
    fn a_built_in_let_go_shows_on_a_new_output_of_a_size_shown_and_recalls_one_size() {
        let mut h = crate::harness::Harness::new();
        h.output("A-1", 320, 200);
        h.output("B-1", 640, 400);
        h.state.set_wallpaper(Some(Path::new("reprise:tarn/blue")));
        h.until("both show the built-in", |s| {
            settled(s) && s.wallpaper.as_ref().is_some_and(|w| w.nodes.len() == 2)
        });
        h.state.wallpaper_warm();
        assert!(!drawn_at(&h, 0, (320, 200)) && !drawn_at(&h, 0, (640, 400)));
        h.add_output("C-1", 320, 200, None);
        let a = node_of(&h, "A-1");
        assert!(node_of(&h, "C-1").is_some_and(|c| Some(c) != a));
        assert!(!drawing(&h, 0), "from A-1's pixels, not drawn again");
        let b = out(&h, "B-1");
        h.state.wallpaper_thumbnail(&b, 32, 20);
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(w.pictures[0].recall, [(640, 400)], "B-1's still recalls its size");
        h.until("B-1's size drawn again", |s| {
            (s.wallpaper.as_ref()).is_some_and(|w| {
                (w.pictures[0].builtin.as_ref()).is_some_and(|(_, d)| d.get((640, 400)).is_some())
            })
        });
        assert!(!drawn_at(&h, 0, (320, 200)));
    }

    /// Set `o`'s scale and mode, as output management does, and fit the wallpaper to them.
    fn scaled(h: &mut crate::harness::Harness, o: &Output, scale: f64, mode: (i32, i32)) {
        let mode = smithay::output::Mode { size: mode.into(), refresh: 60_000 };
        let scale = smithay::output::Scale::Fractional(scale);
        o.change_current_state(Some(mode), None, Some(scale), None);
        h.state.update_layout();
        h.state.refit_wallpaper();
    }

    fn until_shown_at(h: &mut crate::harness::Harness, px: (u32, u32)) {
        h.until(&format!("A-1 shows its picture at {px:?}"), |s| {
            let shown = |n: &WallpaperNode| n.fit.is_some_and(|f| f.px == px);
            settled(s)
                && (s.wallpaper.as_ref())
                    .and_then(|w| w.nodes.iter().find(|(o, _)| o.name() == "A-1"))
                    .is_some_and(|(_, n)| shown(n))
        });
    }

    #[test]
    fn a_picture_is_kept_at_the_outputs_device_size_at_a_fractional_scale() {
        let mut h = crate::harness::Harness::new();
        let a = h.output("A-1", 400, 250);
        h.state.set_wallpaper(Some(Path::new("reprise:tarn/blue")));
        for (scale, mode) in
            [(1.0, (400, 250)), (1.25, (400, 250)), (1.6, (512, 320)), (2.0, (400, 250))]
        {
            scaled(&mut h, &a, scale, mode);
            until_shown_at(&mut h, (mode.0 as u32, mode.1 as u32));
        }
    }

    #[test]
    fn a_built_in_let_go_is_drawn_again_for_an_output_with_more_device_pixels() {
        let mut h = crate::harness::Harness::new();
        let a = h.output("A-1", 400, 250);
        h.state.set_wallpaper(Some(Path::new("reprise:tarn/blue")));
        scaled(&mut h, &a, 1.25, (400, 250));
        until_shown_at(&mut h, (400, 250));
        assert!(drawn_at(&h, 0, (640, 400)), "drawn at the next whole scale's size");
        h.state.wallpaper_warm();
        assert!(!drawn_at(&h, 0, (640, 400)), "let go once shown");
        let staged = &h.state.wallpaper.as_ref().unwrap().pictures[0].staged;
        assert!(staged.is_empty(), "its staging too");
        // Drawn at 640x400 too, and shown at all of it.
        scaled(&mut h, &a, 2.0, (640, 400));
        assert!(drawing(&h, 0), "the smaller picture shown does not do");
        until_shown_at(&mut h, (640, 400));
    }

    #[test]
    fn a_picture_a_copy_draws_at_another_scale_keeps_the_size_it_is_composed_at() {
        let mut h = crate::harness::Harness::new();
        let a = h.output("A-1", 400, 250);
        let b = h.output("B-1", 800, 500);
        h.state.set_wallpaper(Some(Path::new("reprise:tarn/blue")));
        for o in [&a, &b] {
            crate::output::set_placement(o, Some((0, 0).into()));
        }
        scaled(&mut h, &b, 2.5, (800, 500));
        scaled(&mut h, &a, 1.25, (400, 250));
        assert_eq!(h.state.copy_source(&b), Some(&a));
        until_shown_at(&mut h, (640, 400));
        assert!(h.state.wallpaper_ready(&b));
    }

    #[test]
    fn with_water_on_a_new_output_draws_a_built_in_again_unless_a_texture_is_staged() {
        let mut h = crate::harness::Harness::new();
        h.state.config.wallpaper.water = reprisekit::water::Water::Calm;
        h.output("A-1", 320, 200);
        h.state.set_wallpaper(Some(Path::new("reprise:tarn/blue")));
        h.until("A-1 shows the built-in", |s| {
            settled(s) && s.wallpaper.as_ref().is_some_and(|w| w.nodes.len() == 1)
        });
        h.state.wallpaper_warm();
        assert!(!drawn_at(&h, 0, (320, 200)));
        h.add_output("C-1", 320, 200, None);
        assert!(
            drawing(&h, 0) || drawn_at(&h, 0, (320, 200)),
            "no staged texture to share, so C-1's water gets a drawn canvas"
        );
    }

    #[test]
    fn alt_tabs_stills_on_every_output_outlast_the_pixels_and_a_new_one_brings_them_back() {
        let mut h = own_picture_on_b();
        h.state.config.switcher.desktop = true;
        h.state.config.switcher.style = crate::config::SwitcherStyle::Thumbnails;
        h.until("every output shows its built-in", |s| {
            settled(s) && s.wallpaper.as_ref().is_some_and(|w| w.nodes.len() == 3)
        });
        h.state.wallpaper_warm();
        h.until("a still for each output", |s| {
            s.wallpaper.as_ref().is_some_and(|w| w.stills.len() == 3)
        });
        let w = h.state.wallpaper.as_ref().unwrap();
        assert!(
            w.pictures.iter().all(|p| p.builtin.as_ref().is_some_and(|(_, d)| d.any_released()))
        );
        let stills: Vec<(DeskStill, Rc<Canvas>)> =
            (w.stills.iter()).map(|s| (s.of.clone(), s.canvas.clone())).collect();
        let kept = |h: &mut crate::harness::Harness, but: Option<&Output>| {
            for (key, still) in stills.iter().filter(|(k, _)| Some(&k.out) != but) {
                let (sw, sh) = (key.size.0 as i32, key.size.1 as i32);
                let got = h.state.wallpaper_thumbnail(&key.out, sw, sh);
                assert!(Rc::ptr_eq(&got, still), "{}'s warmed still is kept", key.out.name());
            }
        };
        kept(&mut h, None);
        let b = out(&h, "B-1");
        h.state.wallpaper_thumbnail(&b, 31, 19);
        let w = h.state.wallpaper.as_ref().unwrap();
        let recalled: Vec<&Path> = (w.pictures.iter())
            .filter(|p| !p.recall.is_empty())
            .map(|p| p.path.as_path())
            .collect();
        assert_eq!(
            recalled,
            [Path::new("reprise:fold/sand")],
            "a still not warmed brings back its own picture's pixels"
        );
        let drawn_b = |s: &State| {
            (s.wallpaper.as_ref()).is_some_and(|w| {
                (w.pictures.iter()).any(|p| {
                    p.path == Path::new("reprise:fold/sand")
                        && p.builtin.as_ref().is_some_and(|(_, d)| !d.busy() && !d.any_released())
                })
            })
        };
        h.until("drawn again", drawn_b);
        kept(&mut h, Some(&b));
        let still = h.state.wallpaper_thumbnail(&b, 31, 19);
        assert!(
            still.pixels.windows(2).any(|p| p[0] != p[1]),
            "composed from B-1's picture, not the desktop colour"
        );
        h.state.switch_desktop(1);
        h.until("the next desktop's picture drawn", settled);
        end_fade(&mut h);
        let c = out(&h, "C-1");
        let w = h.state.wallpaper.as_ref().unwrap();
        let key = |o: &Output| (w.stills.iter()).find(|s| s.of.out == *o);
        assert!(
            key(&b).is_some_and(|s| s.of.size == (31, 19)),
            "B-1 shows its own picture still, and keeps its still"
        );
        assert!(
            key(&c).is_none_or(|s| s.of.picture.0 == Path::new("reprise:tarn/dusk")),
            "C-1's still of the picture before is dropped"
        );
    }

    #[test]
    fn the_fade_from_the_picture_before_waits_for_every_output_composing() {
        let mut scene = crate::compositor::DeskScene::new();
        let root = scene.root();
        let fit = Fit {
            rect: Rect::new(0, 0, 1920, 1080),
            whole: Rect::new(0, 0, 1920, 1080),
            scale: 1,
            px: (1920, 1080),
            position: Position::Stretch,
            bg: Color::rgb(0, 0, 0),
        };
        let node = |scene: &mut crate::compositor::DeskScene| WallpaperNode {
            buffer: scene.buffer_create(root),
            fit: None,
            placed: None,
            composing: Some(fit),
            texture: None,
            fades: false,
        };
        let mut w = one("/srv/w/a.jpg");
        w.nodes = vec![(output("A-1"), node(&mut scene)), (output("B-1"), node(&mut scene))];
        assert!(!w.fade_due(), "no picture before to fade from");
        w.fading.push((output("A-1"), scene.buffer_create(root)));
        assert!(!w.fade_due(), "both outputs still composing");
        w.nodes[0].1.shown(fit, None);
        assert!(!w.fade_due(), "the second output still composing");
        w.nodes[1].1.shown(fit, None);
        assert!(w.fade_due());
    }

    #[test]
    fn the_lock_screen_waits_for_the_file_picture_composing_for_its_output() {
        let mut scene = crate::compositor::DeskScene::new();
        let root = scene.root();
        let fit = |width| Fit {
            rect: Rect::new(0, 0, width, 1080),
            whole: Rect::new(0, 0, width, 1080),
            scale: 1,
            px: (width as u32, 1080),
            position: Position::Stretch,
            bg: Color::rgb(0, 0, 0),
        };
        let out = output("A-1");
        let mut w = one("/srv/w/a.jpg");
        assert!(
            matches!(w.lock_source(&out, fit(1920)), LockSource::Here),
            "before the decode lands the lock screen has nothing to wait for"
        );
        land(&mut w, Canvas::new(4, 4));
        assert!(
            matches!(w.lock_source(&out, fit(1920)), LockSource::Composing),
            "an output the refit has not reached waits for its job"
        );
        let cut = Cut { position: Position::Stretch, w: 1920, h: 1080 };
        w.pictures[0].missing = Some(cut);
        assert!(
            matches!(w.lock_source(&out, fit(1920)), LockSource::Here),
            "a missing file with no buffer to stretch has nothing to wait for"
        );
        w.pictures[0].missing = None;
        w.nodes = vec![(
            out.clone(),
            WallpaperNode {
                buffer: scene.buffer_create(root),
                fit: Some(fit(1280)),
                placed: Some(fit(1280).rect),
                composing: Some(fit(1920)),
                texture: None,
                fades: false,
            },
        )];
        assert!(
            matches!(w.lock_source(&out, fit(1920)), LockSource::Composing),
            "an output showing an older fit waits for its job"
        );
        w.nodes[0].1.shown(fit(1920), None);
        let desktop = w.nodes[0].1.buffer;
        assert!(
            matches!(w.lock_source(&out, fit(1920)), LockSource::Buffer(b) if b == desktop),
            "a picture staged in pixel memory shares the desktop's buffer"
        );
    }

    #[test]
    fn the_lock_screen_shares_the_buffer_of_a_built_in_shown_at_its_fit() {
        let mut scene = crate::compositor::DeskScene::new();
        let root = scene.root();
        let fit = |width| Fit {
            rect: Rect::new(0, 0, width, 1080),
            whole: Rect::new(0, 0, width, 1080),
            scale: 1,
            px: (width as u32, 1080),
            position: Position::Stretch,
            bg: Color::rgb(0, 0, 0),
        };
        let out = output("A-1");
        let mut w = one("reprise:tarn/blue");
        assert!(matches!(w.lock_source(&out, fit(1920)), LockSource::Here));
        let desktop = scene.buffer_create(root);
        w.nodes = vec![(
            out.clone(),
            WallpaperNode {
                buffer: desktop,
                fit: Some(fit(1280)),
                placed: Some(fit(1280).rect),
                composing: None,
                texture: None,
                fades: false,
            },
        )];
        assert!(matches!(w.lock_source(&out, fit(1920)), LockSource::Here));
        w.nodes[0].1.shown(fit(1920), None);
        assert!(
            matches!(w.lock_source(&out, fit(1920)), LockSource::Buffer(b) if b == desktop),
            "a built-in with no staged texture shares the desktop's buffer"
        );
    }

    /// A-1 and C-1 show the main built-in on every desktop, B-1 its own; desktop 2 has its own.
    fn own_picture_on_b() -> crate::harness::Harness {
        let mut config = crate::config::Config::parse(
            "[workspaces]\ncount = 2\n[wallpaper]\nimage = \"reprise:tarn/blue\"\n\
             desktops = [\"\", \"reprise:tarn/dusk\"]\n\
             [[outputs]]\nname = \"B-1\"\nwallpaper = \"reprise:fold/sand\"\n\
             [[outputs]]\nname = \"A-1\"\nmonitor = \"Not|here|\"\nwallpaper = \"none\"\n",
        )
        .unwrap();
        config.workspace_animation.ms = 0;
        let mut h = crate::harness::Harness::with_config(config);
        h.state.apply_wallpaper_config();
        h.output("A-1", 320, 200);
        h.output("B-1", 320, 200);
        h.output("C-1", 320, 200);
        h
    }

    fn out(h: &crate::harness::Harness, name: &str) -> Output {
        (h.state.scene.outputs().iter()).find(|o| o.name() == name).cloned().unwrap()
    }

    fn canvas(h: &crate::harness::Harness, name: &str) -> Vec<u32> {
        let o = out(h, name);
        h.state.wallpaper_canvas(&o).expect("a picture").pixels
    }

    fn node_of(h: &crate::harness::Harness, name: &str) -> Option<BufferId> {
        let w = h.state.wallpaper.as_ref()?;
        (w.nodes.iter()).find(|(o, _)| o.name() == name).map(|(_, n)| n.buffer)
    }

    #[test]
    fn an_output_set_to_none_shows_the_desktop_colour_and_the_rest_the_shared_picture() {
        let mut h = own_picture_on_b();
        let own = &mut h.state.config.wallpaper.outputs;
        let b = own.iter_mut().find(|o| o.name == "B-1").unwrap();
        (b.image, b.plain) = (None, true);
        let shown = node_of(&h, "B-1").expect("B-1's picture");
        h.state.apply_wallpaper_config();
        let w = h.state.wallpaper.as_ref().unwrap();
        assert!(node_of(&h, "B-1").is_none() && !w.buffers().1.contains(&shown));
        assert_eq!(w.paths.of(&out(&h, "B-1")), None);
        assert_eq!(w.paths.of(&out(&h, "A-1")), Some(Path::new("reprise:tarn/blue")));
        let b = out(&h, "B-1");
        assert!(h.state.wallpaper_ready(&b), "nothing to wait for");
        assert!(h.state.wallpaper_canvas(&b).is_none());
    }

    #[test]
    fn an_output_set_to_none_before_a_fade_starts_drops_the_picture_it_showed() {
        let mut h = own_picture_on_b();
        let (a, b) = (node_of(&h, "A-1").unwrap(), node_of(&h, "B-1").unwrap());
        h.state.config.wallpaper.image = Some("reprise:tarn/dusk".into());
        set_own_on_b(&mut h, Some("reprise:fold/teal"));
        let w = h.state.wallpaper.as_ref().unwrap();
        let under = w.buffers().1;
        assert!(w.fade.is_none() && under.contains(&a) && under.contains(&b));

        set_own_on_b(&mut h, None);
        let under = h.state.wallpaper.as_ref().unwrap().buffers().1;
        assert!(!under.contains(&b), "B-1 shows the desktop colour");
        assert!(under.contains(&a), "A-1's picture waits for its fade");
    }

    #[test]
    fn an_output_joining_while_the_last_fading_picture_goes_is_shown() {
        let mut h = own_picture_on_b();
        set_own_on_b(&mut h, Some("reprise:fold/teal"));
        h.add_output("D-1", 320, 200, None);
        let d = node_of(&h, "D-1").expect("D-1's picture");
        assert_eq!(h.state.scene.opacity(d), Some(0.0), "it waits for the fade");
        set_own_on_b(&mut h, None);
        assert!(h.state.wallpaper.as_ref().unwrap().fading.is_empty());
        assert_eq!(node_of(&h, "D-1"), Some(d));
        assert_eq!(h.state.scene.opacity(d), Some(1.0));
    }

    fn own_picture_on_b_in_water() -> crate::harness::Harness {
        let mut h = own_picture_on_b();
        h.state.config.wallpaper.water = reprisekit::water::Water::Calm;
        h.state.water_configured();
        h
    }

    fn set_own_on_b(h: &mut crate::harness::Harness, image: Option<&str>) {
        let own = &mut h.state.config.wallpaper.outputs;
        let b = own.iter_mut().find(|o| o.name == "B-1").unwrap();
        (b.image, b.plain) = (image.map(PathBuf::from), image.is_none());
        h.state.apply_wallpaper_config();
    }

    #[test]
    fn water_on_an_output_set_to_none_shows_the_colour_while_another_fades() {
        let mut h = own_picture_on_b_in_water();
        h.state.config.wallpaper.image = Some("reprise:tarn/dusk".into());
        set_own_on_b(&mut h, None);
        let under = h.state.wallpaper.as_ref().unwrap().buffers().1;
        assert!(!under.is_empty(), "A-1's picture waits for its fade");
        let bg = h.state.config.theme.colors.background;
        assert_eq!(h.state.water.solid_on("B-1"), Some(bg));
        assert_eq!(h.state.water.solid_on("A-1"), None);
    }

    #[test]
    fn gl_water_waiting_for_a_fade_asks_for_no_frames_and_lets_its_old_picture_go_with_it() {
        let mut renderer = reprisefx::headless::renderer();
        let mut h = own_picture_on_b_in_water();
        set_own_on_b(&mut h, Some("reprise:fold/teal"));
        let d = h.add_output("D-1", 320, 200, None);
        h.state.water.import_panes(&mut renderer);
        let landed = Canvas::new(320, 200);
        (h.state).water_wallpaper(&d, &landed, None, true);
        h.state.water.import_panes(&mut renderer);
        assert!(h.state.water.fades_on("D-1"));
        assert!(h.state.water.next_step(&d).is_none(), "the fade's own clock draws it");
        set_own_on_b(&mut h, None);
        for name in ["A-1", "B-1", "D-1"] {
            assert!(!h.state.water.fades_on(name), "{name}");
        }
    }

    #[test]
    fn an_output_with_its_own_picture_shows_it_and_the_rest_share_the_main_one() {
        let h = own_picture_on_b();
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(w.paths.of(&out(&h, "B-1")), Some(Path::new("reprise:fold/sand")));
        assert_eq!(w.paths.of(&out(&h, "A-1")), Some(Path::new("reprise:tarn/blue")));
        assert_eq!(w.pictures.len(), 2, "one picture for A-1 and C-1, one for B-1");
        assert_eq!(canvas(&h, "A-1"), canvas(&h, "C-1"));
        assert_ne!(canvas(&h, "A-1"), canvas(&h, "B-1"));
    }

    #[test]
    fn outputs_placing_one_file_alike_share_its_decode() {
        let dir = crate::harness::scratch_dir("own");
        let a = dir.join("a.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 80, 120, 255])).save(&a).unwrap();
        let text = format!(
            "[wallpaper]\nimage = \"{0}\"\n[[outputs]]\nname = \"C-1\"\nwallpaper_position = \"center\"\n",
            a.display()
        );
        let mut h = crate::harness::Harness::with_toml(&text);
        h.state.apply_wallpaper_config();
        h.output("A-1", 320, 200);
        h.output("B-1", 640, 400);
        h.output("C-1", 320, 200);
        let w = h.state.wallpaper.as_ref().unwrap();
        let mut held: Vec<_> = w.pictures.iter().map(|p| (p.position, p.image.landed())).collect();
        held.sort_by_key(|(p, _)| format!("{p:?}"));
        assert_eq!(
            held,
            [(Some(Position::Center), true), (Some(Position::Fill), true)],
            "A-1 and B-1 fill from one decode, C-1 centres from its own"
        );
    }

    /// The box output `name`'s buffer is composed (or composing) over.
    fn whole_of(h: &crate::harness::Harness, name: &str) -> Option<Rect> {
        let w = h.state.wallpaper.as_ref()?;
        let (_, n) = w.nodes.iter().find(|(o, _)| o.name() == name)?;
        n.composing.or(n.fit).map(|f| f.whole)
    }

    #[test]
    fn span_shows_each_output_its_part_of_one_picture_at_its_own_scale() {
        let dir = crate::harness::scratch_dir("span");
        let a = dir.join("wide.png");
        // The shape of the two 320x200 outputs side by side, larger than B-1's scale 2 needs: red
        // left, blue right.
        image::RgbaImage::from_fn(1600, 500, |x, _| match x < 800 {
            true => image::Rgba([255, 0, 0, 255]),
            false => image::Rgba([0, 0, 255, 255]),
        })
        .save(&a)
        .unwrap();
        let text = format!("[wallpaper]\nimage = \"{}\"\nposition = \"span\"\n", a.display());
        let mut h = crate::harness::Harness::with_toml(&text);
        h.state.apply_wallpaper_config();
        h.output("A-1", 320, 200);
        let b = h.output("B-1", 640, 400);
        h.rescale(&b, 2.0);
        let both = Rect::new(0, 0, 640, 200);
        h.until("both outputs composed over the box from its decode", |s| {
            s.wallpaper.as_ref().is_some_and(|w| {
                w.nodes.len() == 2
                    && w.pictures.iter().all(|p| p.loading.is_none())
                    && (w.nodes.iter()).all(|(_, n)| {
                        n.composing.is_none() && n.fit.is_some_and(|f| f.whole == both)
                    })
            })
        });
        assert_eq!(h.state.layout_box(Some(&b)), Rect::new(320, 0, 320, 200));
        assert_eq!(whole_of(&h, "A-1"), Some(both));
        assert_eq!(whole_of(&h, "B-1"), Some(both));
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(w.pictures.len(), 1, "one decode for both outputs");
        let loaded = w.pictures[0].image.held().expect("the decode landed");
        assert_eq!(
            loaded.cut,
            Some(crate::wallpaper::Cut { position: Position::Span, w: 1280, h: 400 }),
            "cut to the box at B-1's scale 2"
        );
        assert_eq!((loaded.image.width, loaded.image.height), (1280, 400));
        let (red, blue) = (0xFFFF_0000, 0xFF00_00FF);
        assert!(canvas(&h, "A-1").iter().all(|&p| p == red), "A-1 shows the left half");
        let right = h.state.wallpaper_canvas(&b).unwrap();
        assert_eq!((right.width, right.height), (640, 400), "B-1 at scale 2");
        assert!(right.pixels.iter().all(|&p| p == blue), "B-1 shows the right half");
        h.unplug(&b);
        let alone = Rect::new(0, 0, 320, 200);
        h.until("A-1 composed alone", |s| {
            s.wallpaper.as_ref().is_some_and(|w| {
                (w.nodes.iter())
                    .all(|(_, n)| n.composing.is_none() && n.fit.is_some_and(|f| f.whole == alone))
            })
        });
        assert_eq!(whole_of(&h, "A-1"), Some(alone), "A-1 alone spans itself");
        let fill = canvas(&h, "A-1");
        assert_eq!(fill[100 * 320], red, "fill shows the middle: red on the left");
        assert_eq!(fill[100 * 320 + 319], blue, "and blue on the right");
    }

    #[test]
    fn a_screen_joining_a_span_shows_every_part_of_the_new_box_before_its_decode_lands() {
        let dir = crate::harness::scratch_dir("span-plug");
        let a = dir.join("wide.png");
        image::RgbaImage::from_fn(1600, 500, |x, _| match x < 800 {
            true => image::Rgba([255, 0, 0, 255]),
            false => image::Rgba([0, 0, 255, 255]),
        })
        .save(&a)
        .unwrap();
        let text = format!("[wallpaper]\nimage = \"{}\"\nposition = \"span\"\n", a.display());
        let mut h = crate::harness::Harness::with_toml(&text);
        h.state.apply_wallpaper_config();
        h.output("A-1", 320, 200);
        let composed_over = |s: &State, whole: Rect, count: usize| {
            s.wallpaper.as_ref().is_some_and(|w| {
                w.nodes.len() == count
                    && (w.nodes.iter()).all(|(_, n)| {
                        n.composing.is_none() && n.fit.is_some_and(|f| f.whole == whole)
                    })
            })
        };
        let alone = Rect::new(0, 0, 320, 200);
        h.until("A-1 composed alone", |s| composed_over(s, alone, 1));
        let image = |h: &crate::harness::Harness| {
            let w = h.state.wallpaper.as_ref().unwrap();
            w.pictures[0].image.held().cloned().expect("a decode")
        };
        let before = image(&h);
        let jobs = h.state.wallpaper_jobs.clone();
        let decodes = jobs.running.lock().unwrap();
        let b = h.add_output("B-1", 320, 200, None);
        let both = Rect::new(0, 0, 640, 200);
        h.until("both outputs composed over the box", |s| composed_over(s, both, 2));
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(
            w.pictures[0].loading,
            Some(crate::wallpaper::Cut { position: Position::Span, w: 640, h: 200 }),
            "the decode for the box is still in flight"
        );
        assert!(Arc::ptr_eq(&image(&h), &before), "composed from the decode before");
        let (red, blue) = (0xFFFF_0000, 0xFF00_00FF);
        assert!(canvas(&h, "A-1").iter().all(|&p| p == red), "A-1 shows the left half");
        assert!(canvas(&h, "B-1").iter().all(|&p| p == blue), "B-1 shows the right half");
        drop(decodes);
        h.until("the decode for the box lands and both outputs compose from it", |s| {
            composed_over(s, both, 2)
                && (s.wallpaper.as_ref())
                    .and_then(|w| w.pictures[0].image.held())
                    .is_some_and(|l| !Arc::ptr_eq(l, &before))
        });
        assert_eq!(h.state.layout_box(Some(&b)), Rect::new(320, 0, 320, 200));
    }

    #[test]
    fn a_desktop_switch_leaves_an_output_showing_its_own_picture_as_it_is() {
        let mut h = own_picture_on_b();
        let (a, b) = (node_of(&h, "A-1").unwrap(), node_of(&h, "B-1").unwrap());
        h.state.switch_desktop(1);
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(w.paths.of(&out(&h, "A-1")), Some(Path::new("reprise:tarn/dusk")));
        assert_eq!(node_of(&h, "B-1"), Some(b));
        assert_eq!(h.state.scene.opacity(b), Some(1.0));
        assert!(w.buffers().1.contains(&a), "A-1's picture fades out");
        assert!(!w.buffers().1.contains(&b));
        end_fade(&mut h);
        assert_eq!(node_of(&h, "B-1"), Some(b));
        assert_eq!(canvas(&h, "A-1"), canvas(&h, "C-1"));
        assert_ne!(canvas(&h, "A-1"), canvas(&h, "B-1"));
    }

    #[test]
    fn an_output_plugged_in_again_shows_its_own_picture() {
        let mut h = own_picture_on_b();
        let own = canvas(&h, "B-1");
        let b = out(&h, "B-1");
        h.unplug(&b);
        assert_eq!(node_of(&h, "B-1"), None);
        h.output("B-1", 320, 200);
        assert_eq!(canvas(&h, "B-1"), own);
    }

    #[test]
    fn an_own_picture_that_does_not_decode_leaves_its_output_the_colour_alone() {
        let dir = crate::harness::scratch_dir("own-bad");
        let bad = dir.join("bad.png");
        std::fs::write(&bad, b"not a picture").unwrap();
        let text = format!(
            "[wallpaper]\nimage = \"reprise:tarn/blue\"\n[[outputs]]\nname = \"B-1\"\nwallpaper = \"{}\"\n",
            bad.display()
        );
        let mut h = crate::harness::Harness::with_toml(&text);
        h.state.apply_wallpaper_config();
        h.output("A-1", 320, 200);
        h.output("B-1", 320, 200);
        assert!(node_of(&h, "A-1").is_some(), "A-1 shows the main picture");
        assert_eq!(node_of(&h, "B-1"), None);
        assert!(h.state.wallpaper_shows_nothing(&out(&h, "B-1")));
    }

    /// A folder `dir/name` of pictures `names`, with `dir` holding this test thread's state file.
    fn slides(dir: &Path, name: &str, names: &[&str]) -> (PathBuf, Vec<PathBuf>) {
        let folder = dir.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        crate::state::OWN_PATH.set(Some(dir.join("state.toml")));
        let pictures = names.iter().map(|n| folder.join(n)).collect::<Vec<_>>();
        for p in &pictures {
            image::RgbaImage::from_pixel(4, 4, image::Rgba([9, 9, 9, 255])).save(p).unwrap();
        }
        (folder, pictures)
    }

    #[test]
    fn a_background_on_a_drive_that_stopped_answering_holds_up_neither_the_next_nor_file_jobs() {
        use crate::harness::{Harness, scratch};
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let (drive, _) = slides(&scratch(), "stopped-drive", &[]);
        let (_, p) = slides(&scratch(), "pictures", &["beach.png"]);
        let stopped = StoppedMount::over(&drive);
        let mut h = Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.state.config.wallpaper.image = Some(drive.join("a.png"));
        h.state.apply_wallpaper_config();
        h.add_output("A-1", 320, 200, None);
        h.until("the first decode hangs on the drive", |_| {
            (std::fs::read_dir("/proc/self/task").unwrap().flatten())
                .filter_map(|t| std::fs::read_to_string(t.path().join("stat")).ok())
                .any(|s| s.contains("(wallpaper)") && crate::harness::proc_state(&s) != Some('R'))
        });
        h.state.keep_wallpaper_files(true);
        h.state.config.wallpaper.image = Some(p[0].clone());
        h.state.apply_wallpaper_config();
        h.until("the picture picked next is composed", |s| {
            settled(s) && s.wallpaper.as_ref().is_some_and(|w| !w.nodes.is_empty())
        });
        for _ in 0..crate::fsjobs::MAX_THREADS {
            h.state.keep_wallpaper_files(true);
        }
        let (ran, done) = std::sync::mpsc::channel();
        h.state.spawn_fs_job(move || {
            let _ = ran.send(());
            Box::new(|_| {})
        });
        h.until("another file job", |_| done.try_recv().is_ok());
        let copies = crate::wallpaper::kept_dir();
        assert!(!copies.exists(), "no second copy job beside the one that hangs");
        drop(stopped);
        h.until("the picture's copy", |_| std::fs::read_dir(&copies).is_ok_and(|d| d.count() == 1));
    }

    #[test]
    fn a_background_on_a_drive_mounted_later_shows_as_soon_as_it_is_there() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let (drive, p) = slides(&crate::harness::scratch(), "late-drive", &["a.png"]);
        let mut locked = StoppedMount::over(&drive);
        locked.die();
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        crate::desktopview::setup(&mut h.state);
        h.state.config.wallpaper.image = Some(p[0].clone());
        h.state.apply_wallpaper_config();
        h.add_output("A-1", 320, 200, None);
        h.until("the desktop without its background", |s| s.desktop.is_some() && all_failed(s));
        drop(locked);
        h.until("the background", |s| {
            settled(s) && s.wallpaper.as_ref().is_some_and(|w| w.nodes.len() == 1)
        });
        let copies = crate::wallpaper::kept_dir();
        h.until("its copy is seen to", |_| {
            std::fs::read_dir(&copies).is_ok_and(|d| d.count() == 1)
        });
    }

    #[test]
    fn a_configured_picture_still_loads_once_its_file_is_gone() {
        let dir = std::env::temp_dir().join(format!("reprise-kept-wall-{}", std::process::id()));
        let (_, p) = slides(&dir, "pictures", &["beach.png", "other.png"]);
        let text = format!("[wallpaper]\nimage = {:?}\n", p[0]);
        let mut h = crate::harness::Harness::with_toml(&text);
        h.output("A-1", 320, 200);
        h.state.keep_wallpaper_files(false);
        let dir_of_copies = crate::wallpaper::kept_dir();
        let copies = || {
            (std::fs::read_dir(&dir_of_copies).into_iter().flatten())
                .flatten()
                .filter(|f| f.path().extension().is_none())
                .count()
        };
        h.until("the picture is copied", |_| copies() == 1);
        let cut = Cut { position: Position::Center, w: 320, h: 200 };
        let load =
            |p: &Path| crate::wallpaper::load(p, cut, crate::wallpaper::Wanted::WHOLE).is_some();
        for picture in &p {
            std::fs::remove_file(picture).unwrap();
        }
        assert!(load(&p[0]));
        assert!(!load(&p[1]), "never the background");
        // A broken config.toml at log on reads as the defaults.
        h.state.config.wallpaper = Default::default();
        h.state.keep_wallpaper_files(false);
        h.run_for(50);
        assert!(load(&p[0]), "the copy waits for the config's repair");
        h.state.keep_wallpaper_files(true);
        h.until("the copy goes", |_| copies() == 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn slideshow_of(folder: &Path) -> crate::harness::Harness {
        let text = format!("[wallpaper]\nslideshow = {folder:?}\n");
        let mut h = crate::harness::Harness::with_toml(&text);
        h.output("A-1", 320, 200);
        h.state.apply_wallpaper_config();
        h
    }

    fn kept() -> Option<PathBuf> {
        crate::state::flush();
        repriseconf::slideshow_picture(&crate::state::path())
    }

    fn slide_shown(s: &State) -> Option<&PathBuf> {
        s.slideshow.as_ref().and_then(|s| s.shown.as_ref())
    }

    #[test]
    fn the_state_file_names_the_slideshows_picture_while_it_runs() {
        let dir = std::env::temp_dir().join(format!("reprise-slides-{}", std::process::id()));
        let (folder, p) = slides(&dir, "show", &["a.png", "b.png"]);
        let mut h = slideshow_of(&folder);
        h.until("the first picture is picked", |s| slide_shown(s) == Some(&p[0]));
        assert_eq!(kept().as_ref(), Some(&p[0]));
        h.state.next_slide();
        h.until("the next picture is picked", |s| slide_shown(s) == Some(&p[1]));
        assert_eq!(kept().as_ref(), Some(&p[1]));
        h.state.config.wallpaper.slideshow = None;
        h.state.apply_wallpaper_config();
        assert_eq!(kept(), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_slideshow_passes_over_a_picture_that_does_not_decode_with_the_one_before_left_up() {
        let (folder, p) =
            slides(&crate::harness::scratch().join("gap"), "show", &["a.png", "b.png", "c.png"]);
        std::fs::write(&p[1], b"a download cut short").unwrap();
        let mut h = slideshow_of(&folder);
        let shows = |s: &State, slide: &PathBuf| {
            slide_shown(s) == Some(slide)
                && settled(s)
                && s.wallpaper.as_ref().is_some_and(|w| !w.nodes.is_empty())
        };
        h.until("the first picture", |s| shows(s, &p[0]));
        h.state.next_slide();
        h.until("the third picture", |s| {
            let w = s.wallpaper.as_ref().unwrap();
            assert!(!w.fading.is_empty() || w.nodes.iter().any(|(_, n)| n.fit.is_some()), "plain");
            shows(s, &p[2])
        });
        assert_eq!(kept().as_ref(), Some(&p[2]));

        std::fs::write(&p[0], b"cut short too").unwrap();
        std::fs::write(&p[2], b"cut short too").unwrap();
        h.state.config.wallpaper.image = Some("reprise:tarn/blue".into());
        h.state.next_slide();
        h.until("the configured picture once none decodes", |s| {
            slide_shown(s).is_none() && settled(s)
        });
        assert_eq!(shown(&h), Some(Path::new("reprise:tarn/blue")));
    }

    #[test]
    fn a_slideshow_of_many_broken_pictures_rests_and_goes_on_after_the_ones_it_tried() {
        let (folder, p) = slides(&crate::harness::scratch().join("many"), "show", &["z.png"]);
        for i in 0..BROKEN_AT_ONCE + 5 {
            std::fs::write(folder.join(format!("{i:02}.png")), b"not here yet").unwrap();
        }
        let mut h = slideshow_of(&folder);
        h.state.config.wallpaper.image = Some("reprise:tarn/blue".into());
        h.until("the configured picture", |s| {
            let show = s.slideshow.as_ref().unwrap();
            show.last.is_some() && !show.picking && slide_shown(s).is_none() && settled(s)
        });
        assert_eq!(shown(&h), Some(Path::new("reprise:tarn/blue")));
        h.state.next_slide();
        h.until("the good one behind them", |s| slide_shown(s) == Some(&p[0]) && settled(s));
        h.state.next_slide();
        let tried = |s: &State| {
            let show = s.slideshow.as_ref().unwrap();
            show.last.as_ref() != Some(&p[0]) && !show.picking && show.broken.is_empty()
        };
        h.until("twenty broken ones", |s| tried(s) && settled(s));
        assert_eq!(shown(&h), Some(&*p[0]), "the good one stays up");
    }

    #[test]
    fn an_empty_slideshow_folder_leaves_the_configured_pictures_until_one_comes() {
        let (folder, _) = slides(&crate::harness::scratch().join("to-come"), "show", &[]);
        let text = format!(
            "[workspaces]\ncount = 3\n[wallpaper]\nimage = \"reprise:tarn/blue\"\n\
             slideshow = {folder:?}\ndesktops = [\"\", \"reprise:tarn/dusk\", \"none\"]\n\
             [[outputs]]\nname = \"B-1\"\nwallpaper = \"reprise:fold/sand\"\n"
        );
        let mut h = crate::harness::Harness::with_toml(&text);
        h.state.apply_wallpaper_config();
        h.output("A-1", 320, 200);
        h.output("B-1", 320, 200);
        assert_eq!(shown(&h), Some(Path::new("reprise:tarn/blue")));
        assert!(node_of(&h, "B-1").is_some());
        h.state.switch_desktop(1);
        assert_eq!(shown(&h), Some(Path::new("reprise:tarn/dusk")));
        h.state.switch_desktop(0);
        assert_eq!(shown(&h), Some(Path::new("reprise:tarn/blue")));
        let (_, p) = slides(&crate::harness::scratch().join("to-come"), "show", &["a.png"]);
        h.run_for(SLIDE_RETRY.as_millis() as u64);
        h.until("the picture that came", |s| slide_shown(s) == Some(&p[0]));
        h.state.switch_desktop(2);
        assert_eq!(shown(&h), None, "the colour alone");
        assert!(node_of(&h, "B-1").is_some());
    }

    #[test]
    fn a_slideshow_goes_on_after_the_last_log_ons_picture_and_rests_while_the_screens_are_dark() {
        let (folder, p) =
            slides(&crate::harness::scratch().join("days"), "show", &["a.png", "b.png", "c.png"]);
        crate::state::save_slideshow_picture(Some(&p[1]));
        crate::state::flush();
        let text = format!("[wallpaper]\nslideshow = {folder:?}\ninterval = 1\n");
        let mut h = crate::harness::Harness::with_toml(&text);
        h.output("A-1", 320, 200);
        h.state.apply_wallpaper_config();
        let picked =
            |s: &State, p| slide_shown(s) == Some(p) && !s.slideshow.as_ref().unwrap().picking;
        h.until("the picture after the last", |s| picked(s, &p[2]));
        h.state.test_power.push((out(&h, "A-1"), false));
        h.run_for(130_000);
        assert!(picked(&h.state, &p[2]), "no pick while nobody sees it");
        h.state.test_power.clear();
        h.run_for(SLIDE_RETRY.as_millis() as u64);
        h.until("the next picture", |s| picked(s, &p[0]));
    }

    #[test]
    fn a_shuffled_slideshow_shows_every_picture_before_one_comes_again() {
        let dir = std::env::temp_dir().join(format!("reprise-slides-mix-{}", std::process::id()));
        let names: Vec<String> = (0..6).map(|i| format!("{i}.png")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (folder, p) = slides(&dir, "show", &names);
        let text = format!("[wallpaper]\nslideshow = {folder:?}\nshuffle = true\n");
        let mut h = crate::harness::Harness::with_toml(&text);
        h.output("A-1", 320, 200);
        h.state.apply_wallpaper_config();
        let mut last = None;
        for round in 0..3 {
            let mut seen = Vec::new();
            while seen.len() < p.len() {
                h.until("a picture is picked", |s| {
                    s.slideshow.as_ref().is_some_and(|s| !s.picking)
                });
                let shown = slide_shown(&h.state).cloned();
                assert_ne!(shown, last, "round {round}: never twice in a row");
                seen.extend(shown.clone());
                last = shown;
                h.state.next_slide();
            }
            seen.sort();
            assert_eq!(seen, p, "round {round} shows each once");
        }
        crate::state::flush();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_pick_for_the_folder_left_changes_neither_the_desktop_nor_the_state_file() {
        let dir = std::env::temp_dir().join(format!("reprise-slides-left-{}", std::process::id()));
        let (old, o) = slides(&dir, "old", &["a.png", "b.png"]);
        let (new, n) = slides(&dir, "new", &["n.png"]);
        let mut h = slideshow_of(&old);
        h.until("the old folder's picture is picked", |s| slide_shown(s) == Some(&o[0]));

        h.state.config.wallpaper.slideshow = Some(new.clone());
        h.state.apply_wallpaper_config();
        h.state.slide_picked(&old, None, Some(o[1].clone()));
        assert_eq!(slide_shown(&h.state), None);
        assert!(
            h.state.slideshow.as_ref().is_some_and(|s| s.picking),
            "the new folder's pick is awaited"
        );
        h.until("the new folder's picture is picked", |s| slide_shown(s) == Some(&n[0]));
        assert_eq!(kept().as_ref(), Some(&n[0]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_picture_left_in_the_state_file_goes_when_no_slideshow_runs() {
        let dir = std::env::temp_dir().join(format!("reprise-slides-crash-{}", std::process::id()));
        let (_, p) = slides(&dir, "show", &["a.png"]);
        let file = crate::state::path();
        let text = format!("screen_locked = false\nslideshow_picture = {:?}\n", p[0]);
        std::fs::write(&file, text).unwrap();
        let mut h = crate::harness::Harness::new();
        h.state.apply_wallpaper_config();
        assert_eq!(kept(), None);
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text.trim(), "screen_locked = false", "every other key stays");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `path` on every output, stretched, with its picture made.
    fn one(path: &str) -> Wallpaper {
        let path = Path::new(path);
        let mut w = Wallpaper::new(Paths::one(Some(path)));
        w.pictures.push(Picture::new(path, placing(path, Position::Stretch)));
        w
    }

    fn land(w: &mut Wallpaper, image: Canvas) {
        let p = &w.pictures[0];
        let (path, at) = (p.path.clone(), p.position);
        w.land_image(&path, at, Loaded { image, cut: None });
    }

    fn output(name: &str) -> Output {
        let props = smithay::output::PhysicalProperties {
            size: (0, 0).into(),
            subpixel: smithay::output::Subpixel::Unknown,
            make: "Reprise".into(),
            model: "Test".into(),
            serial_number: "0".into(),
        };
        Output::new(name.into(), props)
    }
}
