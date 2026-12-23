//! The desktop wallpaper (`[wallpaper]`, and an output's own `[[outputs]] wallpaper`), decoded
//! (a built-in is drawn at each output's own size) off the loop and composed per output into
//! `layers.background`, and the slideshow: every `interval` minutes a thread picks the folder's
//! next picture and the new buffers fade in over the old.
//!
//! An output with a picture of its own shows it on every desktop, in place of the desktop's own
//! picture and the slideshow; the others show the current desktop's. Outputs placing the same file
//! alike share one decode, and a change carries over the pictures and buffers of the outputs whose
//! picture stays, so only the outputs that change fade. Under Span the outputs showing the same
//! file share one decode covering their layout box, and each composes its own part of it.
//!
//! Once every output shows its picture, no fade, decode or drawing runs and Alt+Tab's stills have
//! landed for every output, the decodes and drawings are let go: the scene keeps the composed
//! copies, which the lock screen and the desktop water show too. A refit to a new fit, or an
//! Alt+Tab still not kept, decodes or draws its picture again with the one shown left up until it
//! lands. A file that no longer decodes stays as its outputs show it; one that never decoded shows
//! the desktop colour until an output change or picking it again tries it again. Alt+Tab's stills,
//! and the overview's of the picture shown, are kept per output for as long as it shows the same
//! picture.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reprisekit::wallpapers::Builtin;
use reprisescene::BufferId;
use smithay::{
    backend::renderer::gles::GlesTexture,
    output::Output,
    reexports::calloop::{
        RegistrationToken, channel,
        timer::{TimeoutAction, Timer},
    },
};

use crate::{
    compositor::State,
    config::WallpaperConfig,
    dmaupload::{Staged, Uploads},
    offscreen::physical_size,
    output::upload_scaled,
    raster::{Canvas, Rect},
    theme::Color,
    wallpaper::{Cut, Drawn, Loaded, Position},
    waterview::Pane,
};

/// Which picture each output shows: its own (None for the desktop color alone), else `shared`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paths {
    pub shared: Option<PathBuf>,
    /// By connector name, as `[[outputs]]` names them.
    pub own: Vec<(String, Option<PathBuf>)>,
}

impl Paths {
    /// `path` on every output.
    pub fn one(path: Option<&Path>) -> Paths {
        Paths {
            shared: path.map(Path::to_path_buf),
            own: Vec::new(),
        }
    }

    /// `shared` on every output without a picture of its own in `config`.
    pub fn with_own(shared: Option<PathBuf>, config: &WallpaperConfig) -> Paths {
        let own = (config.own_pictures())
            .map(|(name, p)| (name.to_string(), p.map(Path::to_path_buf)))
            .collect();
        Paths { shared, own }
    }

    pub fn of(&self, output: &str) -> Option<&Path> {
        match self.own.iter().find(|(n, _)| n == output) {
            Some((_, own)) => own.as_deref(),
            None => self.shared.as_deref(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.all().next().is_none()
    }

    fn all(&self) -> impl Iterator<Item = &Path> {
        (self.shared.iter())
            .chain(self.own.iter().filter_map(|(_, p)| p.as_ref()))
            .map(PathBuf::as_path)
    }
}

/// The position a file at `path` is reduced and placed for, None for a built-in: drawn at each
/// output's size, it fills the screen whatever the position.
fn placing(path: &Path, configured: Position) -> Option<Position> {
    crate::wallpaper::builtin(path)
        .is_none()
        .then_some(configured)
}

/// How an output places `path`: Stretch for a built-in, as it is drawn at the output's size.
fn placed(path: Option<&Path>, configured: Position) -> Position {
    path.and_then(|p| placing(p, configured))
        .unwrap_or(Position::Stretch)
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
    /// Built-in pictures made ready for the scene on the drawing thread, one per size an output
    /// shows; every refit of that size shows it again until the drawings are let go.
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

    /// Whether pixels it let go ([`Wallpaper::release`]) can be decoded or drawn again.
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

    /// The picture an output of `size` device pixels is composed from: a built-in's own picture
    /// of that size, else the file's.
    fn source(&self, size: (u32, u32)) -> Option<&Canvas> {
        match &self.builtin {
            Some((_, d)) => d.get(size).map(|p| &**p),
            None => self.image.held().map(|l| &l.image),
        }
    }
}

/// A file picture's decode.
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

/// The wallpaper and its scene buffers, one per output.
pub struct Wallpaper {
    pub paths: Paths,
    /// One per picture the outputs show, kept from the wallpaper before where it shows there too.
    pictures: Vec<Picture>,
    nodes: Vec<(Output, WallpaperNode)>,
    /// The pictures this one replaces, still on screen under it until this one has faded in:
    /// their buffers, and the fade's start once it runs.
    fading: Vec<(Output, BufferId)>,
    fade: Option<Instant>,
    /// How long this picture takes to fade in over the one before.
    fade_for: Duration,
    /// Its number in [`Jobs`]; a decode or drawing for a wallpaper since replaced is skipped.
    serial: u64,
    /// An output waits for its picture at the last refit, which holds back the fade.
    unready: bool,
    /// The Alt+Tab desktop entry's last picture on each output, kept across changes while the
    /// output shows the same picture.
    stills: Vec<Still>,
    /// The overview desktops row's last still of the picture each output shows, kept as `stills`.
    desk_stills: Vec<Still>,
    /// Alt+Tab's stills were warmed since the last picture landed, so the pixels may go once
    /// every output shows its picture ([`Wallpaper::release`]).
    warmed: bool,
    /// Jobs composing Alt+Tab's stills from this wallpaper's pixels, not landed yet.
    warming: usize,
}

/// The Alt+Tab desktop entry's picture on one output.
struct Still {
    key: StillKey,
    /// The picture it was composed from ([`Picture::is`]).
    picture: PictureKey,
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

/// What a desktop entry's still depends on besides the wallpaper's own pictures.
#[derive(Clone, PartialEq)]
struct StillKey {
    out: Option<Output>,
    size: (u32, u32),
    layout: Rect,
    /// The box the picture is placed over ([`State::placed_box`]): `layout` but under Span.
    whole: Rect,
    scale: i32,
    position: Position,
    bg: Color,
}

impl StillKey {
    /// `src` composed into the still's size as the output shows it.
    fn compose(&self, src: &Canvas) -> Canvas {
        let (w, h) = self.size;
        if self.position == Position::Span && self.whole != self.layout {
            return reprisekit::wallpaper::spanned(src, w, h, self.whole, self.layout, self.bg);
        }
        let ratio = w as f32 / self.layout.width as f32;
        crate::wallpaper::compose(src, w, h, self.position, self.bg, ratio)
    }
}

/// A still of one desktop's wallpaper on one output, for the overview's desktops row: the picture
/// and how the output places it, composed into `key.size`.
#[derive(Clone, PartialEq)]
pub(crate) struct DeskStill {
    path: PathBuf,
    /// What a file is reduced for ([`placing`]), to find it among the pictures shown.
    picture: Option<Position>,
    key: StillKey,
}

/// The file a [`DeskStill`] is composed from, decoded once for every still placing it alike.
#[derive(Clone, PartialEq)]
pub(crate) struct DeskSource {
    path: PathBuf,
    picture: Option<Position>,
}

impl DeskStill {
    pub(crate) fn source(&self) -> DeskSource {
        DeskSource {
            path: self.path.clone(),
            picture: self.picture,
        }
    }

    /// Whether `other` shows the same picture placed alike on the same output, over the same
    /// colour, at any size.
    pub(crate) fn same_picture(&self, other: &DeskStill) -> bool {
        self.source() == other.source()
            && self.key.out == other.key.out
            && self.key.position == other.key.position
            && self.key.bg == other.key.bg
    }

    /// Its size in device pixels.
    pub(crate) fn size(&self) -> (u32, u32) {
        self.key.size
    }

    /// What a decode of its file must cover for this still: the box the output places the
    /// picture over, at the still's size (layout pixels for Center and Tile, shown 1:1).
    pub(crate) fn cut(&self) -> Cut {
        let k = &self.key;
        let (w, h) = k.size;
        let shrunk = |v: i32, still: u32, out: i32| {
            (i64::from(v) * i64::from(still) / i64::from(out.max(1))).max(1) as u32
        };
        match k.position {
            Position::Center | Position::Tile => Cut {
                position: k.position,
                w: k.whole.width.max(1) as u32,
                h: k.whole.height.max(1) as u32,
            },
            _ => Cut {
                position: k.position,
                w: shrunk(k.whole.width, w, k.layout.width),
                h: shrunk(k.whole.height, h, k.layout.height),
            },
        }
    }
}

/// The smallest cut covering both `a` and `b`, for the same position.
pub(crate) fn covering(a: Cut, b: Cut) -> Cut {
    Cut {
        position: a.position,
        w: a.w.max(b.w),
        h: a.h.max(b.h),
    }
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

    /// The picture output `name` shows placed at `position`.
    fn picture_at(&self, name: &str, position: Position) -> Option<&Picture> {
        let path = self.paths.of(name)?;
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

    /// Files that failed to decode, or went missing after they showed, are decoded again at the
    /// next refit, so a corrupt file is decoded again on each `retry_wallpaper`.
    fn forget_failures(&mut self) {
        for p in &mut self.pictures {
            p.missing = None;
            p.failed = false;
        }
    }

    /// The picture the still of `key` shows: its output's, or the shared one for the whole
    /// layout.
    fn still_picture(&self, key: &StillKey) -> Option<&Picture> {
        Some(&self.pictures[self.still_index(key)?])
    }

    fn still_index(&self, key: &StillKey) -> Option<usize> {
        let (path, at) = match &key.out {
            Some(o) => {
                let path = self.paths.of(&o.name())?;
                (path, placing(path, key.position))
            }
            None => {
                let path = self.paths.all().next()?;
                (path, placing(path, key.position))
            }
        };
        self.pictures.iter().position(|p| p.is(path, at))
    }

    /// The still kept for `key`, when its output still shows the picture it was composed from.
    fn kept_still(&self, key: &StillKey) -> Option<Rc<Canvas>> {
        let p = self.still_picture(key)?;
        (self.stills.iter())
            .find(|s| s.key == *key && p.is(&s.picture.0, s.picture.1))
            .map(|s| s.canvas.clone())
    }

    /// Keep `canvas`, composed from `picture`, as the still for `key` when its output still
    /// shows that picture; it replaces the output's last one.
    fn keep_still(&mut self, key: StillKey, picture: PictureKey, canvas: Rc<Canvas>) {
        if !(self.still_picture(&key)).is_some_and(|p| p.is(&picture.0, picture.1)) {
            return;
        }
        self.stills.retain(|s| s.key.out != key.out);
        self.stills.push(Still {
            key,
            picture,
            canvas,
        });
    }

    /// Whether `still`'s output shows the picture it is composed from.
    fn shows(&self, still: &DeskStill) -> bool {
        let Some(out) = &still.key.out else {
            return false;
        };
        self.paths.of(&out.name()) == Some(still.path.as_path())
            && (self.pictures.iter()).any(|p| p.is(&still.path, still.picture))
    }

    /// The overview's still kept for `still`, while its output shows the same picture.
    fn kept_desk_still(&self, still: &DeskStill) -> Option<Rc<Canvas>> {
        let picture = (still.path.clone(), still.picture);
        (self.desk_stills.iter())
            .find(|s| s.key == still.key && s.picture == picture)
            .filter(|_| self.shows(still))
            .map(|s| s.canvas.clone())
    }

    /// Keep `canvas` as the overview's still for `still` when its output shows that picture; it
    /// replaces the output's last one.
    fn keep_desk_still(&mut self, still: &DeskStill, canvas: Rc<Canvas>) {
        if !self.shows(still) {
            return;
        }
        self.desk_stills.retain(|s| s.key.out != still.key.out);
        self.desk_stills.push(Still {
            key: still.key.clone(),
            picture: (still.path.clone(), still.picture),
            canvas,
        });
    }

    /// Let go of the decoded and drawn pixels once the stills are warm and landed, every output
    /// shows its picture, no fade runs and no decode or drawing is under way. True when it let go
    /// of any.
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
            log::info!(
                "wallpaper: let go of {} KiB of pictures shown",
                bytes / 1024
            );
        }
        bytes > 0
    }

    /// Whether output `name` shows the desktop colour alone: no picture of its own or shared, none
    /// decoded or drawn yet, and none of its own fading out.
    pub(crate) fn shows_nothing_on(&self, name: &str, position: Position) -> bool {
        self.fading.iter().all(|(o, _)| o.name() != name)
            && self
                .picture_at(name, position)
                .is_none_or(|p| p.failed || !p.shows_something())
    }

    /// The picture output `name` of `size` device pixels is composed from.
    fn source(&self, name: &str, position: Position, size: (u32, u32)) -> Option<&Canvas> {
        self.picture_at(name, position)?.source(size)
    }

    /// The picture the still of `key` is composed from: a built-in's of the output's `size`
    /// (any for the whole layout, the shared picture's), else the file's. None once let go.
    fn still_source(&self, key: &StillKey, size: (u32, u32)) -> Option<Shared> {
        let p = self.still_picture(key)?;
        match &p.builtin {
            Some((_, d)) if key.out.is_none() => d.any().cloned().map(Shared::Drawn),
            Some((_, d)) => d.get(size).cloned().map(Shared::Drawn),
            None => p.image.held().cloned().map(Shared::Image),
        }
    }

    /// The decoded or drawn picture `still` can be composed from, when the outputs show it.
    fn resident(&self, still: &DeskStill) -> Option<Shared> {
        let p = (self.pictures.iter()).find(|p| p.is(&still.path, still.picture))?;
        let (w, h) = (still.key.layout.width, still.key.layout.height);
        let size = ((w * still.key.scale) as u32, (h * still.key.scale) as u32);
        match &p.builtin {
            Some((_, d)) => d.get(size).cloned().map(Shared::Drawn),
            None => p.image.held().cloned().map(Shared::Image),
        }
    }

    /// Whether the fade from the picture before is due: none runs yet, no output waits for its
    /// picture and none is still composing.
    fn fade_due(&self) -> bool {
        !self.fading.is_empty()
            && self.fade.is_none()
            && !self.unready
            && self.nodes.iter().all(|(_, n)| n.composing.is_none())
    }

    /// Where the lock screen's backdrop on `out`, at the output's current `fit`, comes from.
    fn lock_source(&self, out: &Output, fit: Fit) -> LockSource {
        let node = self.nodes.iter().find(|(o, _)| o == out).map(|(_, n)| n);
        let p = self.picture_at(&out.name(), fit.position);
        // A picture whose file went missing stays as its outputs show it, stretched.
        let stretched = p.is_some_and(|p| p.missing.is_some());
        let size = (
            (fit.rect.width * fit.scale) as u32,
            (fit.rect.height * fit.scale) as u32,
        );
        match node {
            Some(n) if n.fit == Some(fit) || (stretched && n.fit.is_some()) => match &n.texture {
                Some(t) => LockSource::Shown(t.clone()),
                None => LockSource::Buffer(n.buffer),
            },
            // A built-in drawn at the output's size composes here.
            _ if p.is_some_and(|p| p.builtin.is_some() && p.source(size).is_some()) => {
                LockSource::Here
            }
            // A refit composes it on a job, or decodes or draws it first, and its landing
            // repaints the lock screen.
            _ if p.is_some_and(Picture::coming) => LockSource::Composing,
            _ => LockSource::Here,
        }
    }

    pub(crate) fn buffers(&self) -> (Vec<(Output, BufferId)>, Vec<BufferId>) {
        let shown = self
            .nodes
            .iter()
            .map(|(o, n)| (o.clone(), n.buffer))
            .collect();
        (shown, self.fading.iter().map(|(_, b)| *b).collect())
    }
}

enum LockSource {
    Shown(GlesTexture),
    Buffer(BufferId),
    Composing,
    Here,
}

/// The lock screen's backdrop on an output.
pub enum LockWall {
    /// The staged texture the desktop shows on the output.
    Shown(GlesTexture),
    /// The desktop's buffer on the output, whose pixels are in memory: a built-in, or a picture
    /// staged in pixel memory.
    Shared(BufferId),
    /// A job is composing, decoding or drawing the picture; until it lands the lock screen keeps
    /// what it shows.
    Composing,
    /// Composed on the loop: a built-in the desktop shows at another fit.
    Composed(Canvas),
    None,
}

/// How long a slideshow picture takes to fade into the next.
const FADE: Duration = Duration::from_millis(1200);
/// A desktop switch's fade to the next desktop's picture when no switch animation is set.
const DESKTOP_FADE: Duration = Duration::from_millis(250);
/// How long after a picture lands Alt+Tab's desktop still is composed: past `FADE`.
const STILL_WARM_DELAY: Duration = Duration::from_secs(2);

/// The wallpaper's decodes and drawings, run one at a time: switching desktops through several
/// pictures holds the one showing, the one fading out and at most one in the making. A decode in
/// reprise-decode is stopped once a newer wallpaper is set, so it never holds up that one.
#[derive(Default)]
pub struct Jobs {
    /// The serial of the wallpaper set last.
    latest: AtomicU64,
    one: Mutex<()>,
}

impl Jobs {
    fn next(&self) -> u64 {
        self.latest.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Whether a wallpaper newer than `serial` was set.
    fn replaced(&self, serial: u64) -> bool {
        self.latest.load(Ordering::Acquire) != serial
    }

    /// `f`, once no other job runs, unless wallpaper `serial` was replaced by then.
    fn run<T>(&self, serial: u64, f: impl FnOnce() -> T) -> Option<T> {
        let _one = self.one.lock().unwrap_or_else(|e| e.into_inner());
        (!self.replaced(serial)).then(f)
    }
}

/// The running `[wallpaper] slideshow`: its folder, the timer for the
/// next change, and whether a pick is on its way from the thread.
pub struct Slideshow {
    folder: PathBuf,
    timer: Option<RegistrationToken>,
    picking: bool,
    /// The picture last picked, which every desktop without its own shows; the state file keeps
    /// it for Settings' preview ([`repriseconf::SLIDESHOW_PICTURE`]).
    shown: Option<PathBuf>,
    /// What `[wallpaper] shuffle` picked this round, for the pick thread.
    order: Arc<Mutex<reprisefs::pictures::Shuffle>>,
}

struct WallpaperNode {
    buffer: BufferId,
    fit: Option<Fit>,
    /// The logical box the buffer covers; None until it first holds a picture.
    placed: Option<Rect>,
    /// The fit a job is composing for this output.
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

    /// Whether a job's picture composed for `fit` is still wanted.
    fn takes(&self, fit: Fit) -> bool {
        self.composing == Some(fit)
    }
}

/// The staged picture of `size`, kept for the other outputs and later refits of that size.
fn staged_of(staged: &[Staged], size: (u32, u32)) -> Option<Staged> {
    staged.iter().find(|p| staged_size(p) == size).cloned()
}

fn staged_size(p: &Staged) -> (u32, u32) {
    (p.size().0 as u32, p.size().1 as u32)
}

/// What an output's wallpaper is composed from besides the image; the same
/// again leaves the buffer as it is.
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
    rect: Rect,
    whole: Rect,
    scale: i32,
    size: (u32, u32),
    px: (u32, u32),
    /// Its picture in [`Wallpaper::pictures`]; None for the desktop colour alone.
    picture: Option<usize>,
    position: Position,
}

impl State {
    /// Put `path` (or nothing) under the desktop icons on every output.
    pub fn set_wallpaper(&mut self, path: Option<&Path>) {
        self.set_wallpapers(Paths::one(path));
    }

    /// Show `paths`. A change to built-ins alone fades in over the pictures before (a new glass
    /// colour retints Glass's), which stay until drawn; any other cuts to the desktop colour on the
    /// outputs that change until their pictures land.
    fn set_wallpapers(&mut self, paths: Paths) {
        match &self.wallpaper {
            Some(w) if w.paths == paths => {
                self.retry_wallpaper();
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
        Wallpaper {
            serial: self.wallpaper_jobs.next(),
            ..Wallpaper::new(paths)
        }
    }

    /// Replace the wallpaper with `paths`: over `fade` the outputs whose picture changes fade
    /// from the one before, which stays under until then; with none they show the desktop colour
    /// until theirs lands, and an output left with no picture shows it at once. Outputs whose
    /// picture stays keep their buffers, and pictures still shown are carried over undecoded again.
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
            next.pictures = (old.pictures.into_iter())
                .filter(|p| !p.failed)
                .map(Picture::carried)
                .collect();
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
                let name = o.name();
                if old.paths.of(&name) == next.paths.of(&name) {
                    next.nodes.push((o, n));
                } else if fade.is_some() && !n.fades && next.paths.of(&name).is_some() {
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
                    (old.fading.into_iter()).partition(|(o, _)| next.paths.of(&o.name()).is_none());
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
            }
        }
        self.wallpaper = Some(next);
        if cut {
            crate::lockview::refit(self);
            self.redraw_all();
        }
        self.refit_wallpaper();
    }

    /// Decode wallpaper picture `path`, reduced for `position`, cut to `cut` on a thread; it lands
    /// in [`State::wallpaper_loaded`].
    fn load_wallpaper(&mut self, path: PathBuf, position: Option<Position>, cut: Cut) {
        let Some(serial) = self.wallpaper.as_ref().map(|w| w.serial) else {
            return;
        };
        let (tx, rx) = channel::channel::<Option<Loaded>>();
        let at = path.clone();
        let inserted = self.handle.insert_source(rx, move |event, _, state| {
            if let channel::Event::Msg(loaded) = event {
                state.wallpaper_loaded(serial, &at, position, cut, loaded);
            }
        });
        if let Err(e) = inserted {
            log::warn!("wallpaper: {}", e.error);
            return;
        }
        let jobs = self.wallpaper_jobs.clone();
        let spawned = std::thread::Builder::new()
            .name("wallpaper".into())
            .spawn(move || {
                // A skipped decode sends nothing: the wallpaper that wanted it is gone.
                let wanted = crate::wallpaper::Wanted {
                    deadline: reprisekit::wallpaper::DECODE_DEADLINE,
                    stop: &|| jobs.replaced(serial),
                };
                if let Some(loaded) =
                    jobs.run(serial, || crate::wallpaper::load(&path, Some(cut), wanted))
                {
                    let _ = tx.send(loaded);
                }
            });
        if let Err(e) = spawned {
            log::warn!("wallpaper: no decode thread: {e}");
        }
    }

    /// Wallpaper `serial`'s decode of `path` for `cut` lands and recomposes its outputs; a file
    /// that fails shows the desktop colour unless it showed before. Stale or stopped ones drop.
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
        match loaded {
            Some(l) => {
                if !w.land_image(path, position, l) {
                    let mine: Vec<Output> = (w.nodes.iter())
                        .filter(|(o, _)| w.paths.of(&o.name()) == Some(path))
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
            None => {
                p.failed = true;
                self.refit_wallpaper();
                crate::lockview::refit(self);
                crate::greeterview::background_failed(self);
            }
        }
    }

    /// A picture landed: compose Alt+Tab's desktop stills a moment later,
    /// away from the frames that show the new picture.
    fn warm_switcher_still_soon(&mut self) {
        let timer = Timer::from_duration(STILL_WARM_DELAY);
        let inserted = self.handle.insert_source(timer, |_, _, state| {
            state.wallpaper_warm();
            TimeoutAction::Drop
        });
        if let Err(e) = inserted {
            log::warn!("wallpaper: {}", e.error);
        }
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

    /// Decode or draw again the pixels of the still `key`'s picture, let go, for its output's
    /// `size` (device pixels); on an idle, as the caller may be drawing.
    fn recall_wallpaper(&mut self, key: &StillKey, size: (u32, u32)) {
        let Some(w) = self.wallpaper.as_mut() else {
            return;
        };
        let Some(i) = w.still_index(key) else {
            return;
        };
        let p = &mut w.pictures[i];
        // A still of the whole layout is composed from any one size of a built-in.
        let size = match &p.builtin {
            Some((_, d)) if key.out.is_none() => d.released_size(),
            _ => Some(size),
        };
        let Some(size) = size else {
            return;
        };
        if p.recalls(size) || !p.recallable() {
            return;
        }
        p.recall.push(size);
        self.handle.insert_idle(|state| state.refit_wallpaper());
    }

    /// Draw built-in `b` at each of `sizes` on a thread, one after the
    /// other. Each picture lands on the loop as it is done, and the
    /// outputs of its size compose it, unless the wallpaper changed or no
    /// output wants that size any more.
    fn draw_builtins(&mut self, path: PathBuf, b: Builtin, sizes: Vec<(u32, u32)>) {
        let (tx, rx) = channel::channel::<(Canvas, Staged)>();
        let inserted = self.handle.insert_source(rx, move |event, _, state| {
            let channel::Event::Msg((picture, staged)) = event else {
                return;
            };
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
        if let Err(e) = inserted {
            log::warn!("wallpaper: {}", e.error);
            return;
        }
        let uploads = self.uploads();
        let serial = self.wallpaper.as_ref().map_or(0, |w| w.serial);
        let jobs = self.wallpaper_jobs.clone();
        let spawned = std::thread::Builder::new()
            .name("wallpaper".into())
            .spawn(move || {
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
        if let Err(e) = spawned {
            log::warn!("wallpaper: no drawing thread: {e}");
        }
    }

    fn clear_wallpaper(&mut self) {
        if let Some(w) = self.wallpaper.take() {
            for (_, node) in w.nodes {
                self.scene.destroy(node.buffer);
            }
            self.end_fade(w.fading);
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

    fn start_fade(&mut self) {
        if let Some(w) = self.wallpaper.as_mut() {
            w.fade = Some(Instant::now());
            self.animate(crate::animclock::Anim::Wallpaper);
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
        self.end_fade(fading);
        if done {
            self.release_wallpaper();
        }
        self.redraw_all();
        !done
    }

    /// Follow `[wallpaper]`'s image and slideshow keys and the outputs' own pictures after a
    /// reload, and at startup: with a slideshow its folder's pictures take turns (a new folder
    /// picks at once), else `image` shows.
    pub fn apply_wallpaper_config(&mut self) {
        let Some(folder) = self.config.wallpaper.slideshow.clone() else {
            if let Some(t) = self.slideshow.take().and_then(|s| s.timer) {
                self.handle.remove(t);
            }
            // Also takes out a picture a crashed session left. The login screen keeps no state.
            if self.host != crate::compositor::Host::Greeter {
                crate::state::save_slideshow_picture(None);
            }
            let paper = (self.config.wallpaper)
                .for_desktop(self.desktops.current)
                .map(Path::to_path_buf);
            self.set_wallpapers(Paths::with_own(paper, &self.config.wallpaper));
            return;
        };
        if self.slideshow.as_ref().is_some_and(|s| s.folder == folder) {
            // The interval may have changed: count it from now.
            self.arm_slideshow();
            self.follow_desktop_wallpaper(FADE);
            return;
        }
        if let Some(t) = self.slideshow.take().and_then(|s| s.timer) {
            self.handle.remove(t);
        }
        crate::state::save_slideshow_picture(None);
        self.slideshow = Some(Slideshow {
            folder,
            timer: None,
            picking: false,
            shown: None,
            order: Arc::default(),
        });
        self.follow_desktop_wallpaper(FADE);
        self.next_slide();
    }

    /// Copy the configured pictures off the loop, so they show on once renamed, moved or deleted.
    /// The other copies go when the config was `reloaded`: the one read at start names none where
    /// it did not parse.
    pub fn keep_wallpaper_files(&mut self, reloaded: bool) {
        // The login screen keeps no state.
        if self.host == crate::compositor::Host::Greeter {
            return;
        }
        let jobs = self.wallpaper_copies.clone();
        let serial = jobs.next();
        let files = self.config.wallpaper.picture_files();
        let dir = crate::wallpaper::kept_dir();
        self.spawn_fs_job(move || {
            jobs.run(serial, || {
                reprisefs::keptpicture::keep(&dir, &files);
                if reloaded {
                    reprisefs::keptpicture::remove_others(&dir, &files);
                }
            });
            Box::new(|_: &mut State| {})
        });
    }

    /// What the outputs show on the current desktop ([`State::desktop_paths`]).
    fn desktop_wallpaper(&self) -> Option<Paths> {
        self.desktop_paths(self.desktops.current)
    }

    /// What the outputs show on desktop `n`: their own pictures, and on the rest the desktop's
    /// own, else the slideshow's pick, else `[wallpaper] image`. None while a slideshow has picked
    /// nothing yet.
    fn desktop_paths(&self, n: usize) -> Option<Paths> {
        let own = self.config.wallpaper.desktop(n);
        let shared = match (own, &self.slideshow) {
            (Some(p), _) => Some(p.to_path_buf()),
            (None, Some(show)) => Some(show.shown.clone()?),
            (None, None) => self.config.wallpaper.image.clone(),
        };
        Some(Paths::with_own(shared, &self.config.wallpaper))
    }

    /// Fade to the current desktop's pictures over `fade_for` where they are not the ones showing.
    fn follow_desktop_wallpaper(&mut self, fade_for: Duration) {
        if let Some(want) = self.desktop_wallpaper() {
            self.fade_wallpapers_over(want, fade_for);
        }
    }

    /// A desktop switch: the new desktop's picture fades in over the switch animation's
    /// duration, or [`DESKTOP_FADE`] without one.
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
        let name = out.name();
        let position = self.config.wallpaper.position_for(&name);
        self.wallpaper.as_ref().is_none_or(|w| {
            w.nodes.iter().any(|(o, n)| o == out && n.fit.is_some())
                || w.paths.of(&name).is_none()
                || (w.picture_at(&name, position))
                    .is_some_and(|p| p.failed || (p.missing.is_some() && p.loading.is_none()))
        })
    }

    /// Whether a slideshow runs (the desktop menu's "Next Desktop Background").
    pub fn slideshow_running(&self) -> bool {
        self.slideshow.is_some()
    }

    /// Pick the slideshow's next picture on a thread and fade to it; the
    /// interval counts again from then. No-op without a slideshow or
    /// while a pick is under way.
    pub fn next_slide(&mut self) {
        let shuffle = self.config.wallpaper.shuffle;
        let Some(show) = self.slideshow.as_mut() else {
            return;
        };
        let current = show.shown.clone();
        if show.picking {
            return;
        }
        show.picking = true;
        let folder = show.folder.clone();
        let order = show.order.clone();
        let picked_in = folder.clone();
        let (tx, rx) = channel::channel::<Option<PathBuf>>();
        let inserted = self.handle.insert_source(rx, move |event, _, state| {
            if let channel::Event::Msg(pick) = event {
                state.slide_picked(&picked_in, pick);
            }
        });
        if let Err(e) = inserted {
            log::warn!("slideshow: {}", e.error);
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("slideshow".into())
            .spawn(move || {
                let list = reprisefs::pictures::in_folder(&folder);
                let current = current.as_deref();
                let _ = tx.send(if shuffle {
                    let roll = reprisefs::pictures::roll();
                    let mut order = order.lock().unwrap_or_else(|e| e.into_inner());
                    order.next(&list, current, roll)
                } else {
                    reprisefs::pictures::next(&list, current)
                });
            });
        if let Err(e) = spawned {
            log::warn!("slideshow: no thread: {e}");
        }
    }

    /// The pick thread's answer for `folder`, shown and written to the state file (none for an
    /// empty folder); a pick for a folder the slideshow has left is dropped.
    fn slide_picked(&mut self, folder: &Path, pick: Option<PathBuf>) {
        let Some(show) = self.slideshow.as_mut().filter(|s| s.folder == folder) else {
            return;
        };
        show.picking = false;
        crate::state::save_slideshow_picture(pick.as_deref());
        match pick {
            Some(p) => {
                show.shown = Some(p);
                self.follow_desktop_wallpaper(FADE);
                self.overview_rows_changed();
            }
            None => log::info!("slideshow: no pictures in {}", folder.display()),
        }
        self.arm_slideshow();
    }

    fn arm_slideshow(&mut self) {
        let minutes = self.config.wallpaper.interval.max(1) as u64;
        let Some(show) = self.slideshow.as_mut() else {
            return;
        };
        if let Some(t) = show.timer.take() {
            self.handle.remove(t);
        }
        let timer = Timer::from_duration(Duration::from_secs(minutes * 60));
        match self.handle.insert_source(timer, |_, _, state| {
            if let Some(s) = state.slideshow.as_mut() {
                s.timer = None;
            }
            state.next_slide();
            TimeoutAction::Drop
        }) {
            Ok(t) => {
                if let Some(show) = self.slideshow.as_mut() {
                    show.timer = Some(t);
                }
            }
            Err(e) => log::warn!("slideshow: {}", e.error),
        }
    }

    /// How output `name` places its picture of `paths`.
    fn placement(&self, paths: &Paths, name: &str) -> Position {
        placed(paths.of(name), self.config.wallpaper.position_for(name))
    }

    /// The layout box `out` places its picture over: under Span the box of every output spanning
    /// the same picture, else its own.
    fn placed_box(&self, paths: &Paths, out: &Output) -> Rect {
        let own = self.layout_box(Some(out));
        let name = out.name();
        if self.placement(paths, &name) != Position::Span {
            return own;
        }
        let path = paths.of(&name);
        (self.own_outputs().iter())
            .filter(|o| {
                let n = o.name();
                paths.of(&n) == path && self.placement(paths, &n) == Position::Span
            })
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

    /// Compose the wallpaper for every output's current size and position; an output whose fit has
    /// not changed keeps its buffer. Each picture an output shows is decoded (or a built-in drawn
    /// at each of its outputs' sizes not yet drawn) once for all of them, and pictures and sizes no
    /// output shows are dropped.
    pub fn refit_wallpaper(&mut self) {
        let outputs: Vec<Output> = self.own_outputs();
        let bg = self.config.theme.colors.background;
        // Taken out for the loop so the pictures are borrowed, not cloned,
        // while the state is asked for boxes and scales; put back below.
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
        (w.stills).retain(|s| s.key.out.as_ref().is_none_or(|o| outputs.contains(o)));
        (w.desk_stills).retain(|s| s.key.out.as_ref().is_some_and(|o| outputs.contains(o)));
        let mut shown: Vec<(Shown, Option<PictureKey>)> = Vec::new();
        for out in outputs {
            let rect = self.layout_box(Some(&out));
            let scale = self.draw_scale_at(Some(&out));
            let size = ((rect.width * scale) as u32, (rect.height * scale) as u32);
            if rect.width <= 0 {
                continue;
            }
            let name = out.name();
            let configured = self.config.wallpaper.position_for(&name);
            let key = (w.paths.of(&name)).map(|p| (p.to_path_buf(), placing(p, configured)));
            let position = placed(w.paths.of(&name), configured);
            let whole = self.placed_box(&w.paths, &out);
            let px = self.shown_px(&out, rect, size);
            let s = Shown {
                out,
                rect,
                whole,
                scale,
                size,
                px,
                picture: None,
                position,
            };
            shown.push((s, key));
        }
        w.pictures.retain(|p| {
            (shown.iter()).any(|(_, k)| k.as_ref().is_some_and(|(path, at)| p.is(path, *at)))
        });
        let pictures = &w.pictures;
        let of_shown = |s: &Still| pictures.iter().any(|p| p.is(&s.picture.0, s.picture.1));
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
                let sizes: Vec<(u32, u32)> = mine.iter().map(|s| s.size).collect();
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
                        let mut want = Cut {
                            position,
                            w: 0,
                            h: 0,
                        };
                        for s in &mine {
                            let scale = if position.scales_to_screen() {
                                s.scale
                            } else {
                                1
                            };
                            want.w = want.w.max((s.whole.width * scale) as u32);
                            want.h = want.h.max((s.whole.height * scale) as u32);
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
            let Shown {
                out,
                rect: b,
                whole,
                scale,
                size,
                px,
                picture,
                position,
            } = s;
            let at = w.nodes.iter().position(|(o, _)| *o == out);
            let Some(p) = picture
                .map(|i| (i, &w.pictures[i]))
                .filter(|(_, p)| !p.failed)
            else {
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
            let fit = Fit {
                rect: b,
                whole,
                scale,
                px,
                position,
                bg,
            };
            let Some(source) = source else {
                // Pixels let go: an output showing them at this fit keeps them, and a missing
                // file's outputs stretch what they or a sibling show; any other recalls them.
                if ready[i] {
                    let shows = at.is_some_and(|at| w.nodes[at].1.fit == Some(fit));
                    if p.builtin.is_some() && !p.recalls(size) {
                        let sized = |n: &WallpaperNode| {
                            n.fit.is_some_and(|f| f.size() == size && f.px == px)
                        };
                        if let Some(at) = at.filter(|&at| sized(&w.nodes[at].1)) {
                            // Drawn opaque at the output's size: the same pixels at any place
                            // or background colour.
                            let node = &mut w.nodes[at].1;
                            changed |= node.place(&mut self.scene, b);
                            node.shown(fit, node.texture.clone());
                            continue;
                        }
                        // The desktop water takes the shared pixels only as a texture; without
                        // one the output recalls them, so the water gets their canvas.
                        if at.is_none()
                            && let Some((_, from)) = (w.nodes.iter()).find(|(o, n)| {
                                sized(n)
                                    && (!water || n.texture.is_some())
                                    && pictured.contains(&(o.clone(), Some(i)))
                            })
                        {
                            let (texture, from) = (from.texture.clone(), from.buffer);
                            let mut node = self.wallpaper_node(&w.fading);
                            self.scene.buffer_share(node.buffer, from);
                            self.scene.set_position(node.buffer, b.x, b.y);
                            let dest = Some((b.width, b.height).into());
                            self.scene.buffer_set_dest_size(node.buffer, dest);
                            node.shown(fit, texture.clone());
                            if let Some(t) = texture {
                                let t = crate::waterview::Picture::Texture(t);
                                self.water_picture(&out, Pane::Desktop, t, false);
                            }
                            w.nodes.push((out, node));
                            changed = true;
                            continue;
                        }
                    }
                    if p.missing.is_some() || (shows && !p.recalls(size)) {
                        if let Some(at) = at {
                            let node = &mut w.nodes[at].1;
                            node.composing = None;
                            changed |= node.place(&mut self.scene, b);
                        } else if let Some((_, from)) = (w.nodes.iter()).find(|(o, n)| {
                            n.fit.is_some() && pictured.contains(&(o.clone(), Some(i)))
                        }) {
                            let (fit, texture, from) =
                                (from.fit, from.texture.clone(), from.buffer);
                            let mut node = self.wallpaper_node(&w.fading);
                            self.scene.buffer_share(node.buffer, from);
                            node.fit = fit;
                            node.texture = texture;
                            self.scene.set_position(node.buffer, b.x, b.y);
                            let size = Some((b.width, b.height).into());
                            self.scene.buffer_set_dest_size(node.buffer, size);
                            node.placed = Some(b);
                            w.nodes.push((out, node));
                            changed = true;
                        }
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
                .filter(|(_, n)| n.fit.is_some_and(|f| f.size() == size && f.px == px))
                .find(|(o, n)| n.texture.is_some() && pictured.contains(&(o.clone(), Some(i))))
                .and_then(|(_, n)| n.texture.clone());
            let node = &mut w.nodes[i_node].1;
            if node.fit == Some(fit) {
                node.composing = None;
                changed |= node.place(&mut self.scene, b);
                continue;
            }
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
                    st.show(&mut self.scene, renderer, node.buffer, &canvas, scale, px)
                }
                _ => {
                    upload_scaled(&mut self.scene, node.buffer, &canvas, scale);
                    None
                }
            };
            node.shown(fit, texture.clone());
            changed = true;
            let out = w.nodes[i_node].0.clone();
            self.water_wallpaper(&out, Pane::Desktop, &canvas, texture, fading_in);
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
        let starts_fade = w.fade_due();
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
        if starts_fade {
            self.start_fade();
        }
        if changed {
            self.redraw_all();
        }
        self.water_configured();
        self.release_wallpaper();
    }

    /// [`State::refit_wallpaper`], decoding files that failed or went missing again: after an
    /// output change, or when the same pictures are picked again.
    pub fn retry_wallpaper(&mut self) {
        if let Some(w) = self.wallpaper.as_mut() {
            w.forget_failures();
        }
        self.refit_wallpaper();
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

    /// Compose `image` for `out`'s `fit` on a job; it shows unless the picture or the fit wanted
    /// changed meanwhile. The last output's picture to land starts the fade from the one before
    /// (`fading_in` holds the water's under it until then, unless that fade was dropped meanwhile).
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
                let current = (w.picture_at(&out.name(), fit.position))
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
                let fade_due = w.fade_due();
                state.water_wallpaper(&out, Pane::Desktop, &canvas, texture, fading_in);
                if fade_due {
                    state.start_fade();
                }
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
        self.wallpaper.as_ref().is_none_or(|w| {
            let name = out.name();
            w.shows_nothing_on(&name, self.placement(&w.paths, &name))
        })
    }

    /// The lock screen's backdrop on `out`: the desktop's texture once it is composed for the
    /// output's current box and scale, else composed here.
    pub fn lock_wallpaper(&self, out: &Output) -> LockWall {
        let Some(w) = self.wallpaper.as_ref() else {
            return LockWall::None;
        };
        let scale = self.draw_scale_at(Some(out));
        let rect = self.layout_box(Some(out));
        let size = ((rect.width * scale) as u32, (rect.height * scale) as u32);
        let fit = Fit {
            rect,
            whole: self.placed_box(&w.paths, out),
            scale,
            px: self.shown_px(out, rect, size),
            position: self.placement(&w.paths, &out.name()),
            bg: self.config.theme.colors.background,
        };
        match w.lock_source(out, fit) {
            LockSource::Shown(t) => LockWall::Shown(t),
            LockSource::Buffer(b) => LockWall::Shared(b),
            LockSource::Composing => LockWall::Composing,
            LockSource::Here => self
                .wallpaper_canvas(out, scale)
                .map_or(LockWall::None, LockWall::Composed),
        }
    }

    /// The wallpaper as `out` shows it, at `scale`: a copy of its buffer in memory, else composed
    /// from the decode; None once the pixels were let go and the buffer cannot stand in.
    pub fn wallpaper_canvas(&self, out: &Output, scale: i32) -> Option<Canvas> {
        let b = self.layout_box(Some(out));
        let size = ((b.width * scale) as u32, (b.height * scale) as u32);
        let w = self.wallpaper.as_ref()?;
        let name = out.name();
        let position = self.placement(&w.paths, &name);
        let fit = Fit {
            rect: b,
            whole: self.placed_box(&w.paths, out),
            scale,
            px: self.shown_px(out, b, size),
            position,
            bg: self.config.theme.colors.background,
        };
        if b.width <= 0 {
            return None;
        }
        // A missing file's outputs show what they hold, stretched.
        let stretched = (w.picture_at(&name, position)).is_some_and(|p| p.missing.is_some());
        let node = (w.nodes.iter())
            .find(|(o, n)| o == out && (n.fit == Some(fit) || (stretched && n.fit.is_some())));
        if let Some((_, n)) = node
            && let Some(held) = n.fit
            && let Some(px) = self.scene.buffer_canvas(n.buffer)
        {
            let held = (
                (held.rect.width * held.scale) as u32,
                (held.rect.height * held.scale) as u32,
            );
            if px.len() == held.0 as usize * held.1 as usize {
                let c = Canvas::from_pixels(held.0, held.1, px);
                return Some(match held == size {
                    true => c,
                    false => c.resample_box(size.0, size.1),
                });
            }
        }
        let source = w.source(&name, position, size)?;
        Some(fit.compose(source, size, None).into_owned())
    }

    /// The Alt+Tab desktop entry's picture of `out`, `w` x `h`, kept while the output shows it;
    /// the background colour while there is none or pixels let go are recalled.
    pub fn wallpaper_thumbnail(&mut self, out: Option<&Output>, w: i32, h: i32) -> Rc<Canvas> {
        let (key, size) = self.still_key(out, w, h);
        let (w, h) = key.size;
        let bg = key.bg;
        let fill = || {
            let mut c = Canvas::new(w, h);
            c.fill_rect(c.bounds(), bg);
            Rc::new(c)
        };
        let Some(wp) = self.wallpaper.as_mut() else {
            return fill();
        };
        if let Some(still) = wp.kept_still(&key) {
            return still;
        }
        let picture = wp.still_picture(&key).map(|p| (p.path.clone(), p.position));
        let (Some(picture), Some(src)) = (picture, wp.still_source(&key, size)) else {
            self.recall_wallpaper(&key, size);
            return fill();
        };
        if key.layout.width <= 0 {
            return fill();
        }
        let still = Rc::new(key.compose(src.canvas()));
        wp.keep_still(key, picture, still.clone());
        still
    }

    /// Compose on a job the still `wallpaper_thumbnail` would return, so its first call finds it.
    pub fn warm_wallpaper_thumbnail(&mut self, out: Option<&Output>, w: i32, h: i32) {
        let (key, size) = self.still_key(out, w, h);
        let Some(wp) = self.wallpaper.as_mut() else {
            return;
        };
        if key.layout.width <= 0 || wp.kept_still(&key).is_some() {
            return;
        }
        let picture = wp.still_picture(&key).map(|p| (p.path.clone(), p.position));
        let (Some(picture), Some(src)) = (picture, wp.still_source(&key, size)) else {
            return;
        };
        wp.warming += 1;
        let serial = wp.serial;
        let spawned = self.spawn_job(move || {
            // A compose that panics still answers, so `warming` drops and the pixels can go.
            let still = crate::crash::guarded(|| key.compose(src.canvas())).ok();
            Box::new(move |state: &mut State| {
                if let Some(wp) = state.wallpaper.as_mut() {
                    if wp.serial == serial {
                        wp.warming -= 1;
                    }
                    if let Some(still) = still {
                        wp.keep_still(key, picture, Rc::new(still));
                    }
                }
                state.switcher_wallpaper_landed();
                state.release_wallpaper();
            })
        });
        if !spawned && let Some(wp) = self.wallpaper.as_mut() {
            wp.warming -= 1;
        }
    }

    /// What a still of desktop `desk`'s wallpaper on `out`, `w` x `h` device pixels, shows; None
    /// when that desktop shows the desktop colour alone there.
    pub(crate) fn desk_still(
        &self,
        out: &Output,
        desk: usize,
        w: i32,
        h: i32,
    ) -> Option<DeskStill> {
        let paths = self.desktop_paths(desk)?;
        let name = out.name();
        let path = paths.of(&name)?;
        let layout = self.layout_box(Some(out));
        if layout.width <= 0 || layout.height <= 0 || w <= 0 || h <= 0 {
            return None;
        }
        let key = StillKey {
            out: Some(out.clone()),
            size: (w as u32, h as u32),
            layout,
            whole: self.placed_box(&paths, out),
            scale: self.draw_scale_at(Some(out)),
            position: self.placement(&paths, &name),
            bg: self.config.theme.colors.background,
        };
        Some(DeskStill {
            path: path.to_path_buf(),
            picture: placing(path, self.config.wallpaper.position_for(&name)),
            key,
        })
    }

    /// Make `still` when no file needs reading: the one kept from the last overview, else on a job
    /// from the picture the outputs show when it is that one, or a built-in drawn at the still's
    /// size. False when its file needs a decode ([`State::decode_desk_source`]).
    pub(crate) fn make_desk_still(
        &mut self,
        still: DeskStill,
        land: fn(&mut State, DeskStill, Option<Canvas>),
    ) -> bool {
        if let Some(kept) = self
            .wallpaper
            .as_ref()
            .and_then(|w| w.kept_desk_still(&still))
        {
            let made = Canvas::clone(&kept);
            self.handle
                .insert_idle(move |state| land(state, still, Some(made)));
            return true;
        }
        let resident = self.wallpaper.as_ref().and_then(|w| w.resident(&still));
        let builtin = crate::wallpaper::builtin(&still.path);
        if resident.is_none() && builtin.is_none() {
            return false;
        }
        self.spawn_job(move || {
            let made = match (&resident, builtin) {
                (Some(src), _) => still.key.compose(src.canvas()),
                (None, Some(b)) => {
                    let (w, h) = still.key.size;
                    reprisekit::wallpapers::render(b, w, h, reprisekit::wallpapers::SEED)
                }
                (None, None) => unreachable!("checked above"),
            };
            Box::new(move |state: &mut State| land(state, still, Some(made)))
        });
        true
    }

    /// Whether every file picture shown has let go of its decode.
    #[cfg(test)]
    pub(crate) fn wallpaper_let_go(&self) -> bool {
        (self.wallpaper.as_ref()).is_some_and(|w| {
            (w.pictures.iter())
                .all(|p| p.builtin.is_some() || matches!(p.image, Decode::Released(_)))
        })
    }

    /// Keep the overview's `made` still for the next overview while its output shows the picture.
    pub(crate) fn keep_desk_still(&mut self, still: &DeskStill, made: &Canvas) {
        if let Some(w) = self.wallpaper.as_mut() {
            w.keep_desk_still(still, Rc::new(made.clone()));
        }
    }

    /// Decode `source`'s file reduced to `cut` on the file pool, and hand it to `land` on the loop
    /// with `stop`: None when the file does not decode, or `stop` was set first.
    pub(crate) fn decode_desk_source(
        &mut self,
        source: DeskSource,
        cut: Cut,
        stop: Arc<AtomicBool>,
        land: fn(&mut State, DeskSource, &Arc<AtomicBool>, Option<Arc<Canvas>>),
    ) {
        self.spawn_fs_job(move || {
            let stopped = || stop.load(Ordering::Relaxed);
            let wanted = crate::wallpaper::Wanted {
                deadline: reprisekit::wallpaper::DECODE_DEADLINE,
                stop: &stopped,
            };
            log::info!(
                "wallpaper {}: decoding for the overview's desktops row",
                source.path.display()
            );
            let got = (!stopped())
                .then(|| crate::wallpaper::load(&source.path, Some(cut), wanted))
                .flatten()
                .map(|l| Arc::new(l.image));
            Box::new(move |state: &mut State| land(state, source, &stop, got))
        });
    }

    /// Compose `still` from its decoded file `src` on a job, and hand it to `land` on the loop.
    pub(crate) fn compose_desk_still(
        &mut self,
        still: DeskStill,
        src: Arc<Canvas>,
        land: fn(&mut State, DeskStill, Option<Canvas>),
    ) {
        self.spawn_job(move || {
            let made = still.key.compose(&src);
            Box::new(move |state: &mut State| land(state, still, Some(made)))
        });
    }

    /// The still key for `out`'s wallpaper at `w` x `h`, and the output's device size.
    fn still_key(&self, out: Option<&Output>, w: i32, h: i32) -> (StillKey, (u32, u32)) {
        let b = self.layout_box(out);
        let scale = self.draw_scale_at(out);
        let position = match (&self.wallpaper, out) {
            (Some(wp), Some(o)) => self.placement(&wp.paths, &o.name()),
            (Some(wp), None) => placed(wp.paths.all().next(), self.config.wallpaper.position),
            (None, _) => self.config.wallpaper.position,
        };
        let whole = match (&self.wallpaper, out) {
            (Some(wp), Some(o)) => self.placed_box(&wp.paths, o),
            _ => b,
        };
        let key = StillKey {
            out: out.cloned(),
            size: (w.max(1) as u32, h.max(1) as u32),
            layout: b,
            whole,
            scale,
            position,
            bg: self.config.theme.colors.background,
        };
        (key, ((b.width * scale) as u32, (b.height * scale) as u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_job_for_a_replaced_wallpaper_is_skipped() {
        let jobs = Jobs::default();
        let first = jobs.next();
        assert_eq!(jobs.run(first, || 1), Some(1));
        let second = jobs.next();
        assert_eq!(
            jobs.run(first, || 1),
            None,
            "the first wallpaper was replaced"
        );
        assert_eq!(jobs.run(second, || 2), Some(2));
    }

    #[test]
    fn a_stopped_decode_of_a_picture_set_again_since_does_not_clear_it() {
        let dir =
            std::env::temp_dir().join(format!("reprise-wallpaperview-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        for p in [&a, &b] {
            image::RgbaImage::from_pixel(4, 4, image::Rgba([9, 9, 9, 255]))
                .save(p)
                .unwrap();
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
        assert_eq!(
            shown(&h),
            Some(a.as_path()),
            "the first A's decode was stopped"
        );
        h.until("A's own decode lands", |s| {
            (s.wallpaper.as_ref()).is_some_and(|w| w.pictures.iter().any(|p| p.image.landed()))
        });
        assert_eq!(shown(&h), Some(a.as_path()));
        std::fs::remove_dir_all(&dir).unwrap();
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
        assert_eq!(shown(&h), Some(0.5), "half way, half shown");
        crate::animclock::assert_steps_until(
            &mut h.state,
            crate::animclock::Anim::Wallpaper,
            &["A-1"],
            start + DESKTOP_FADE / 2,
            start + DESKTOP_FADE,
        );
        assert_eq!(shown(&h), Some(1.0), "shown whole at its end");
        let w = h.state.wallpaper.as_ref().unwrap();
        assert!(w.fading.is_empty(), "the picture before is gone");
    }

    #[test]
    fn each_desktop_fades_to_its_own_picture_and_one_without_to_the_main_one() {
        let mut h = three_desktops();
        assert_eq!(shown(&h), Some(Path::new("reprise:tarn/blue")));
        h.state.switch_desktop(1);
        assert_eq!(shown(&h), Some(Path::new("reprise:tarn/dusk")));
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(
            w.fade_for, DESKTOP_FADE,
            "no switch animation: a short fade"
        );
        h.state.switch_desktop(0);
        assert_eq!(shown(&h), Some(Path::new("reprise:tarn/blue")));
    }

    #[test]
    fn under_reduce_motion_a_desktop_switch_cuts_to_the_next_picture() {
        let config = crate::config::Config::parse(
            "[effects]\nreduce_motion = true\n[workspaces]\ncount = 3\nanimation = \"slide\"\n\
             [wallpaper]\nimage = \"reprise:tarn/blue\"\n\
             desktops = [\"\", \"reprise:tarn/dusk\"]\n",
        )
        .unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        h.output("A-1", 320, 200);
        h.state.apply_wallpaper_config();
        h.state.switch_desktop(1);
        assert_eq!(shown(&h), Some(Path::new("reprise:tarn/dusk")));
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(w.fade_for, Duration::ZERO, "no crossfade");
    }

    #[test]
    fn switching_through_desktops_keeps_two_pictures_at_most() {
        let mut h = three_desktops();
        for _ in 0..200 {
            if h.state.wallpaper_ready(&h.state.scene.outputs()[0].clone()) {
                break;
            }
            h.run_for(10);
        }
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
        for _ in 0..200 {
            let drawn = |w: &Wallpaper| w.pictures.iter().any(|p| p.shows_something());
            if h.state
                .wallpaper
                .as_ref()
                .is_some_and(|w| w.fading.is_empty() && drawn(w))
            {
                break;
            }
            h.run_for(10);
        }
        let w = h.state.wallpaper.as_ref().unwrap();
        assert!(
            w.fading.is_empty(),
            "the fade ends and drops the picture before"
        );
        assert!(
            w.pictures.iter().any(|p| p.shows_something()),
            "the last desktop's picture is drawn though the ones before were skipped"
        );
    }

    fn settle(h: &mut crate::harness::Harness) {
        for _ in 0..200 {
            if h.state.wallpaper_ready(&h.state.scene.outputs()[0].clone()) {
                break;
            }
            h.run_for(10);
        }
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
        assert_eq!(
            w.buffers().1,
            vec![first],
            "desktop 1's picture stays under"
        );
        assert!(h.state.scene.enabled(first));
        assert_eq!(h.state.scene.opacity(first), Some(1.0));
    }

    #[test]
    fn a_switch_mid_fade_fades_from_the_incoming_picture_at_full_opacity() {
        let mut h = three_desktops();
        settle(&mut h);
        h.state.switch_desktop(1);
        for _ in 0..200 {
            if h.state.wallpaper.as_ref().unwrap().fade.is_some() {
                break;
            }
            h.run_for(5);
        }
        assert!(h.state.wallpaper.as_ref().unwrap().fade.is_some());
        let second = shown_buffer(&h);
        h.state.switch_desktop(2);
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(
            w.buffers().1,
            vec![second],
            "desktop 2's picture stays under"
        );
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
        for _ in 0..200 {
            if staged(&h).1 == 1 {
                break;
            }
            h.run_for(10);
        }
        assert_eq!(
            staged(&h),
            (vec![(320, 200)], 1),
            "the landed picture shows and stays staged"
        );
        h.state.config.theme.colors.background = Color::rgb(32, 64, 96);
        h.state.refit_wallpaper();
        let w = h.state.wallpaper.as_ref().expect("a wallpaper");
        let node = &w.nodes[0].1;
        assert!(
            node.fit.is_some_and(|f| f.bg == Color::rgb(32, 64, 96)),
            "the refit shows the new background's fit"
        );
        assert_eq!(
            staged(&h).0,
            vec![(320, 200)],
            "the staged picture is kept for the next refit"
        );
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
            for (rect, whole) in [
                (rect, rect),
                (tall, tall),
                (rect, Rect::new(0, 0, 900, 700)),
            ] {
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
        assert!(
            !node.takes(fit(1280)),
            "the job for the older fit lands stale"
        );
        assert!(node.fit == Some(fit(960)));
    }

    #[test]
    fn a_desktop_still_is_kept_while_its_output_shows_the_same_picture() {
        let key = |width| StillKey {
            out: None,
            size: (160, 90),
            layout: Rect::new(0, 0, width, 1080),
            whole: Rect::new(0, 0, width, 1080),
            scale: 1,
            position: Position::Stretch,
            bg: Color::rgb(0, 0, 0),
        };
        let a = (PathBuf::from("/srv/w/a.jpg"), Some(Position::Stretch));
        let mut w = one("/srv/w/a.jpg");
        let still = Rc::new(Canvas::new(160, 90));
        w.keep_still(key(1920), a.clone(), still.clone());
        assert!(
            (w.kept_still(&key(1920))).is_some_and(|s| Rc::ptr_eq(&s, &still)),
            "kept for its key"
        );
        assert!(w.kept_still(&key(2560)).is_none(), "a new layout misses");
        land(&mut w, Canvas::new(4, 4));
        assert!(
            w.kept_still(&key(1920)).is_some(),
            "a decode of the same picture landing keeps it"
        );
        let b = Path::new("/srv/w/b.jpg");
        w.paths = Paths::one(Some(b));
        w.pictures.push(Picture::new(b, Some(Position::Stretch)));
        assert!(
            w.kept_still(&key(1920)).is_none(),
            "the output shows another picture"
        );
        w.keep_still(key(1920), a, Rc::new(Canvas::new(160, 90)));
        assert!(
            w.kept_still(&key(1920)).is_none(),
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
        assert!(held(&w), "the stills are not warm yet");
        w.warmed = true;
        w.warming = 1;
        w.nodes[0].1.shown(fit, None);
        w.release();
        assert!(held(&w), "a still is still being composed");
        w.warming = 0;
        w.nodes[0].1.composing = Some(fit);
        w.release();
        assert!(held(&w), "the output is still composing");
        w.nodes[0].1.shown(fit, None);
        w.fading.push((output("A-1"), scene.buffer_create(root)));
        w.release();
        assert!(held(&w), "the fade has not run");
        w.fading.clear();
        w.pictures[0].loading = Some(Cut {
            position: Position::Stretch,
            w: 1920,
            h: 1080,
        });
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
        assert!(w.pictures[0].image.covers(Cut {
            position: Position::Stretch,
            w: 3840,
            h: 2160
        }));
    }

    /// A 320x200 output A-1 showing a one-colour picture file, filled, its decode landed and
    /// composed; and the folder to remove.
    fn file_shown(test: &str) -> (crate::harness::Harness, PathBuf) {
        let dir = std::env::temp_dir().join(format!("reprise-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 80, 120, 255]))
            .save(&a)
            .unwrap();
        let text = format!("[wallpaper]\nimage = \"{}\"\n", a.display());
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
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
        use smithay::output::Scale;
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
        assert!(
            picture(&h).loading.is_none(),
            "the fit shown needs no decode again"
        );
        let a = out(&h, "A-1");
        a.change_current_state(None, None, Some(Scale::Integer(2)), None);
        h.state.update_layout();
        assert!(
            picture(&h).loading.is_some(),
            "a new scale decodes the file again"
        );
        assert!(
            matches!(h.state.lock_wallpaper(&a), LockWall::Composing),
            "the lock screen keeps what it shows meanwhile"
        );
        assert_eq!(
            node_of(&h, "A-1"),
            buffer,
            "the picture shown stays up meanwhile"
        );
        h.until("the decode lands and composes at scale 2", |s| {
            settled(s)
                && (s.wallpaper.as_ref())
                    .is_some_and(|w| w.nodes[0].1.fit.is_some_and(|f| f.scale == 2))
        });
        assert_eq!(node_of(&h, "A-1"), buffer);
        let c = h
            .state
            .wallpaper_canvas(&a, 2)
            .expect("the decode held again");
        assert!(c.pixels.iter().all(|&p| p == 0xFF28_5078));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_gone_missing_after_its_decode_went_stays_as_shown() {
        use smithay::output::Scale;
        let (mut h, dir) = file_shown("missing");
        let buffer = node_of(&h, "A-1");
        h.state.wallpaper_warm();
        std::fs::remove_dir_all(&dir).unwrap();
        let a = out(&h, "A-1");
        a.change_current_state(None, None, Some(Scale::Integer(2)), None);
        h.state.update_layout();
        h.until("the decode again fails", settled);
        let w = h.state.wallpaper.as_ref().expect("the wallpaper stays");
        let p = &w.pictures[0];
        assert!(!p.failed && p.missing.is_some());
        assert_eq!(node_of(&h, "A-1"), buffer, "the picture shown stays up");
        assert!(
            matches!(
                h.state.lock_wallpaper(&a),
                LockWall::Shared(_) | LockWall::Shown(_)
            ),
            "the lock screen shows it too"
        );
        let water = (h.state.wallpaper_canvas(&a, 2)).expect("the buffer at scale 1");
        assert_eq!(
            (water.width, water.height),
            (320, 200),
            "160x100 at scale 2"
        );
        let (sw, sh) = (32, 20);
        h.state.wallpaper_thumbnail(Some(&a), sw, sh);
        h.state.refit_wallpaper();
        assert!(
            h.state.wallpaper.as_ref().unwrap().pictures[0]
                .loading
                .is_none(),
            "a still does not try the missing file again"
        );
    }

    fn unplug(h: &mut crate::harness::Harness, o: &Output) {
        h.state.scene.remove_output(o);
        h.state.output_removed(o);
    }

    fn first_picture(h: &crate::harness::Harness) -> &Picture {
        &h.state.wallpaper.as_ref().unwrap().pictures[0]
    }

    #[test]
    fn an_output_joining_while_the_file_is_missing_stretches_a_sibling_until_it_decodes() {
        let (mut h, dir) = file_shown("missing-join");
        let b = h.output("B-1", 320, 200);
        h.until("B-1 composed", settled);
        h.state.wallpaper_thumbnail(Some(&b), 32, 20);
        h.state.wallpaper_warm();
        let file = dir.join("a.png");
        let png = std::fs::read(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        let stills = &h.state.wallpaper.as_ref().unwrap().stills;
        assert!(stills.iter().any(|s| s.key.out.as_ref() == Some(&b)));
        unplug(&mut h, &b);
        let stills = &h.state.wallpaper.as_ref().unwrap().stills;
        assert!(
            stills.iter().all(|s| s.key.out.as_ref() != Some(&b)),
            "an unplugged output's still goes"
        );
        let b = h.output("B-1", 320, 200);
        assert!(first_picture(&h).missing.is_some());
        let shared = node_of(&h, "B-1");
        assert!(shared.is_some() && shared != node_of(&h, "A-1"));
        assert!(
            matches!(
                h.state.lock_wallpaper(&b),
                LockWall::Shared(_) | LockWall::Shown(_)
            ),
            "the lock screen shows what B-1 shows"
        );
        let water = h.state.wallpaper_canvas(&b, 1).expect("B-1's picture");
        assert!(water.pixels.iter().all(|&p| p == 0xFF28_5078));
        h.state.refit_wallpaper();
        assert!(first_picture(&h).loading.is_none(), "not tried again");
        std::fs::write(&file, png).unwrap();
        unplug(&mut h, &b);
        let b = h.output("B-1", 320, 200);
        h.until("B-1 composed", settled);
        assert!(first_picture(&h).missing.is_none());
        let w = h.state.wallpaper.as_ref().unwrap();
        let (_, node) = w.nodes.iter().find(|(o, _)| *o == b).unwrap();
        assert_eq!(
            node.fit.map(|f| f.rect),
            Some(h.state.layout_box(Some(&b))),
            "B-1 composed at its own box"
        );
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
        unplug(&mut h, &a);
        let a = h.output("A-1", 320, 200);
        assert!(h.state.wallpaper_shows_nothing(&a));
        assert!(matches!(h.state.lock_wallpaper(&a), LockWall::None));
        h.until("the decode fails", all_failed);
        assert!(h.state.wallpaper_shows_nothing(&a));
        std::fs::write(&file, png).unwrap();
        unplug(&mut h, &a);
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
        let dir = std::env::temp_dir().join(format!("reprise-unmounted-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        std::fs::write(&a, b"not a picture").unwrap();
        let text = format!("[wallpaper]\nimage = \"{}\"\n", a.display());
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
        h.state.apply_wallpaper_config();
        let o = h.output("A-1", 320, 200);
        h.until("the decode fails", all_failed);
        assert!(h.state.wallpaper_shows_nothing(&o));
        image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 80, 120, 255]))
            .save(&a)
            .unwrap();
        h.state.apply_wallpaper_config();
        h.until("the file decodes", |s| {
            settled(s) && s.wallpaper.as_ref().is_some_and(|w| w.nodes.len() == 1)
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_decode_failing_after_the_warm_lets_go_of_the_pictures_shown() {
        let dir = std::env::temp_dir().join(format!("reprise-late-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, bad) = (dir.join("a.png"), dir.join("bad.png"));
        image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 80, 120, 255]))
            .save(&a)
            .unwrap();
        std::fs::write(&bad, b"not a picture").unwrap();
        let text = format!(
            "[wallpaper]\nimage = \"{}\"\n[[outputs]]\nname = \"B-1\"\nwallpaper = \"{}\"\n",
            a.display(),
            bad.display()
        );
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
        h.state.apply_wallpaper_config();
        h.output("A-1", 320, 200);
        h.until("A-1 composed", settled);
        h.add_output("B-1", 320, 200, None);
        assert!(first_picture(&h).image.held().is_some());
        h.state.wallpaper_warm();
        assert!(
            first_picture(&h).image.held().is_some(),
            "B-1's decode is under way"
        );
        h.until("B-1's file fails", |s| {
            (s.wallpaper.as_ref()).is_some_and(|w| w.pictures.iter().any(|p| p.failed))
        });
        assert!(
            matches!(first_picture(&h).image, Decode::Released(_)),
            "A-1's decode goes"
        );
        std::fs::remove_dir_all(&dir).unwrap();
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
        assert!(
            !drawn_at(&h, 0, (320, 200)),
            "the drawing goes once its output shows it"
        );
        h.state.config.theme.colors.background = Color::rgb(32, 64, 96);
        h.state.refit_wallpaper();
        assert_eq!(node_of(&h, "A-1"), buffer, "the picture shown stays up");
        let w = h.state.wallpaper.as_ref().unwrap();
        assert!(
            w.nodes[0]
                .1
                .fit
                .is_some_and(|f| f.bg == Color::rgb(32, 64, 96)),
            "shown at the new background's fit"
        );
        assert!(!drawing(&h, 0), "an opaque built-in is not drawn again");
    }

    /// Whether picture `i`, a built-in, holds its drawing at `size`.
    fn drawn_at(h: &crate::harness::Harness, i: usize, size: (u32, u32)) -> bool {
        let w = h.state.wallpaper.as_ref().unwrap();
        (w.pictures[i].builtin.as_ref()).is_some_and(|(_, d)| d.get(size).is_some())
    }

    /// Whether picture `i`, a built-in, is being drawn at some size.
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
        assert!(
            node_of(&h, "C-1").is_some_and(|c| Some(c) != a),
            "C-1 shows at once"
        );
        assert!(!drawing(&h, 0), "from A-1's pixels, not drawn again");
        let b = out(&h, "B-1");
        h.state.wallpaper_thumbnail(Some(&b), 32, 20);
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(
            w.pictures[0].recall,
            [(640, 400)],
            "B-1's still recalls its size"
        );
        h.until("B-1's size drawn again", |s| {
            (s.wallpaper.as_ref()).is_some_and(|w| {
                (w.pictures[0].builtin.as_ref()).is_some_and(|(_, d)| d.get((640, 400)).is_some())
            })
        });
        assert!(!drawn_at(&h, 0, (320, 200)), "the other size stays let go");
    }

    /// Set `o`'s scale and mode, as output management does, and fit the wallpaper to them.
    fn scaled(h: &mut crate::harness::Harness, o: &Output, scale: f64, mode: (i32, i32)) {
        let mode = smithay::output::Mode {
            size: mode.into(),
            refresh: 60_000,
        };
        let scale = smithay::output::Scale::Fractional(scale);
        o.change_current_state(Some(mode), None, Some(scale), None);
        h.state.update_layout();
        h.state.refit_wallpaper();
    }

    /// Until A-1 shows its picture at `px` device pixels.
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
        for (scale, mode) in [
            (1.0, (400, 250)),
            (1.25, (400, 250)),
            (1.6, (512, 320)),
            (2.0, (400, 250)),
        ] {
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
        assert!(
            drawn_at(&h, 0, (640, 400)),
            "drawn at the next whole scale's size"
        );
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
            w.pictures
                .iter()
                .all(|p| p.builtin.as_ref().is_some_and(|(_, d)| d.any().is_none())),
            "every drawing let go"
        );
        let stills: Vec<(StillKey, Rc<Canvas>)> = (w.stills.iter())
            .map(|s| (s.key.clone(), s.canvas.clone()))
            .collect();
        let kept = |h: &mut crate::harness::Harness, but: Option<&Output>| {
            for (key, still) in stills.iter().filter(|(k, _)| k.out.as_ref() != but) {
                let (sw, sh) = (key.size.0 as i32, key.size.1 as i32);
                let got = h.state.wallpaper_thumbnail(key.out.as_ref(), sw, sh);
                let name = key.out.as_ref().map(Output::name);
                assert!(Rc::ptr_eq(&got, still), "{name:?}'s warmed still is kept");
            }
        };
        kept(&mut h, None);
        let b = out(&h, "B-1");
        h.state.wallpaper_thumbnail(Some(&b), 31, 19);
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
                        && p.builtin.as_ref().is_some_and(|(_, d)| d.any().is_some())
                })
            })
        };
        h.until("drawn again", drawn_b);
        kept(&mut h, Some(&b));
        let still = h.state.wallpaper_thumbnail(Some(&b), 31, 19);
        assert!(
            still.pixels.windows(2).any(|p| p[0] != p[1]),
            "composed from B-1's picture, not the desktop colour"
        );
        h.state.switch_desktop(1);
        h.until("the next desktop's picture drawn", settled);
        for _ in 0..200 {
            if h.state.wallpaper.as_ref().unwrap().fading.is_empty() {
                break;
            }
            h.run_for(10);
            crate::animclock::step(&mut h.state, Instant::now() + DESKTOP_FADE);
        }
        let c = out(&h, "C-1");
        let w = h.state.wallpaper.as_ref().unwrap();
        let key = |o: &Output| (w.stills.iter()).find(|s| s.key.out.as_ref() == Some(o));
        assert!(
            key(&b).is_some_and(|s| s.key.size == (31, 19)),
            "B-1 shows its own picture still, and keeps its still"
        );
        assert!(
            key(&c).is_none_or(|s| s.picture.0 == Path::new("reprise:tarn/dusk")),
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
        w.nodes = vec![
            (output("A-1"), node(&mut scene)),
            (output("B-1"), node(&mut scene)),
        ];
        assert!(!w.fade_due(), "no picture before to fade from");
        w.fading.push((output("A-1"), scene.buffer_create(root)));
        assert!(!w.fade_due(), "both outputs still composing");
        w.nodes[0].1.shown(fit, None);
        assert!(!w.fade_due(), "the second output still composing");
        w.nodes[1].1.shown(fit, None);
        assert!(w.fade_due(), "every output shows its picture");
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
        let cut = Cut {
            position: Position::Stretch,
            w: 1920,
            h: 1080,
        };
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
        assert!(
            matches!(w.lock_source(&out, fit(1920)), LockSource::Here),
            "the desktop shows another fit"
        );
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
             [[outputs]]\nname = \"B-1\"\nwallpaper = \"reprise:fold/sand\"\n",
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
        (h.state.scene.outputs().iter())
            .find(|o| o.name() == name)
            .cloned()
            .unwrap()
    }

    fn canvas(h: &crate::harness::Harness, name: &str) -> Vec<u32> {
        let o = out(h, name);
        h.state.wallpaper_canvas(&o, 1).expect("a picture").pixels
    }

    fn node_of(h: &crate::harness::Harness, name: &str) -> Option<BufferId> {
        let w = h.state.wallpaper.as_ref()?;
        (w.nodes.iter())
            .find(|(o, _)| o.name() == name)
            .map(|(_, n)| n.buffer)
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
        assert_eq!(w.paths.of("B-1"), None);
        assert_eq!(w.paths.of("A-1"), Some(Path::new("reprise:tarn/blue")));
        let b = out(&h, "B-1");
        assert!(h.state.wallpaper_ready(&b), "nothing to wait for");
        assert!(h.state.wallpaper_canvas(&b, 1).is_none());
    }

    #[test]
    fn an_output_set_to_none_before_a_fade_starts_drops_the_picture_it_showed() {
        let mut h = own_picture_on_b();
        let (a, b) = (node_of(&h, "A-1").unwrap(), node_of(&h, "B-1").unwrap());
        let set_b = |h: &mut crate::harness::Harness, image: Option<&str>| {
            let own = &mut h.state.config.wallpaper.outputs;
            let b = own.iter_mut().find(|o| o.name == "B-1").unwrap();
            (b.image, b.plain) = (image.map(PathBuf::from), image.is_none());
        };
        h.state.config.wallpaper.image = Some("reprise:tarn/dusk".into());
        set_b(&mut h, Some("reprise:fold/teal"));
        h.state.apply_wallpaper_config();
        let w = h.state.wallpaper.as_ref().unwrap();
        let under = w.buffers().1;
        assert!(w.fade.is_none() && under.contains(&a) && under.contains(&b));

        set_b(&mut h, None);
        h.state.apply_wallpaper_config();
        let under = h.state.wallpaper.as_ref().unwrap().buffers().1;
        assert!(!under.contains(&b), "B-1 shows the desktop colour");
        assert!(under.contains(&a), "A-1's picture waits for its fade");
    }

    #[test]
    fn an_output_joining_while_the_last_fading_picture_goes_is_shown() {
        let mut h = own_picture_on_b();
        let own = |h: &mut crate::harness::Harness, image: Option<&str>| {
            let own = &mut h.state.config.wallpaper.outputs;
            let b = own.iter_mut().find(|o| o.name == "B-1").unwrap();
            (b.image, b.plain) = (image.map(PathBuf::from), image.is_none());
            h.state.apply_wallpaper_config();
        };
        own(&mut h, Some("reprise:fold/teal"));
        h.add_output("D-1", 320, 200, None);
        let d = node_of(&h, "D-1").expect("D-1's picture");
        assert_eq!(h.state.scene.opacity(d), Some(0.0), "it waits for the fade");
        own(&mut h, None);
        assert!(h.state.wallpaper.as_ref().unwrap().fading.is_empty());
        assert_eq!(node_of(&h, "D-1"), Some(d));
        assert_eq!(h.state.scene.opacity(d), Some(1.0));
    }

    /// [`own_picture_on_b`] with water on.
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

    fn asks_for_frames(h: &crate::harness::Harness, name: &str) -> bool {
        h.state.water.next_step(&out(h, name)).is_some()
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
    fn water_waiting_for_a_fade_that_is_dropped_goes_still() {
        let Ok(mut renderer) = reprisefx::headless::renderer() else {
            reprisekit::pins::skipped("no renderer");
            return;
        };
        let mut h = own_picture_on_b_in_water();
        set_own_on_b(&mut h, Some("reprise:fold/teal"));
        let d = h.add_output("D-1", 320, 200, None);
        h.state.water.import_panes(&mut renderer);
        let landed = Canvas::new(320, 200);
        (h.state).water_wallpaper(&d, Pane::Desktop, &landed, None, true);
        h.state.water.import_panes(&mut renderer);
        assert!(asks_for_frames(&h, "D-1"), "its picture waits for the fade");
        set_own_on_b(&mut h, None);
        h.state.water.import_panes(&mut renderer);
        for name in ["A-1", "B-1", "D-1"] {
            assert!(!asks_for_frames(&h, name), "{name}");
        }
    }

    #[test]
    fn water_in_a_fade_another_output_cuts_short_goes_still() {
        let Ok(mut renderer) = reprisefx::headless::renderer() else {
            reprisekit::pins::skipped("no renderer");
            return;
        };
        let mut h = own_picture_on_b_in_water();
        h.state.water.import_panes(&mut renderer);
        h.state.config.wallpaper.image = Some("reprise:tarn/dusk".into());
        h.state.apply_wallpaper_config();
        h.until("the fade runs", |s| {
            s.wallpaper.as_ref().is_some_and(|w| w.fade.is_some())
        });
        h.state.water.import_panes(&mut renderer);
        assert!(asks_for_frames(&h, "A-1"), "its picture fades in");
        set_own_on_b(&mut h, None);
        h.state.water.import_panes(&mut renderer);
        for name in ["A-1", "B-1", "C-1"] {
            assert!(!asks_for_frames(&h, name), "{name}");
        }
    }

    #[test]
    fn a_picture_composed_for_a_fade_since_dropped_leaves_the_water_still() {
        let Ok(mut renderer) = reprisefx::headless::renderer() else {
            reprisekit::pins::skipped("no renderer");
            return;
        };
        let (mut h, dir) = file_shown("dropped-fade");
        h.state.config.wallpaper.water = reprisekit::water::Water::Calm;
        h.state.water_configured();
        h.state.water.import_panes(&mut renderer);
        let w = h.state.wallpaper.as_mut().unwrap();
        let image = Arc::clone(w.pictures[0].image.held().expect("the decode"));
        let node = &mut w.nodes[0].1;
        let fit = node.fit.expect("the fit shown");
        node.composing = Some(fit);
        assert!(!node.fades);
        let a = out(&h, "A-1");
        (h.state).compose_wallpaper(a, fit, fit.size(), image, true);
        h.until("the picture lands", settled);
        h.state.water.import_panes(&mut renderer);
        assert!(!asks_for_frames(&h, "A-1"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_output_with_its_own_picture_shows_it_and_the_rest_share_the_main_one() {
        let h = own_picture_on_b();
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(w.paths.of("B-1"), Some(Path::new("reprise:fold/sand")));
        assert_eq!(w.paths.of("A-1"), Some(Path::new("reprise:tarn/blue")));
        assert_eq!(
            w.pictures.len(),
            2,
            "one picture for A-1 and C-1, one for B-1"
        );
        assert_eq!(canvas(&h, "A-1"), canvas(&h, "C-1"));
        assert_ne!(canvas(&h, "A-1"), canvas(&h, "B-1"));
    }

    #[test]
    fn outputs_placing_one_file_alike_share_its_decode() {
        let dir = std::env::temp_dir().join(format!("reprise-own-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 80, 120, 255]))
            .save(&a)
            .unwrap();
        let text = format!(
            "[wallpaper]\nimage = \"{0}\"\n[[outputs]]\nname = \"C-1\"\nwallpaper_position = \"center\"\n",
            a.display()
        );
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
        h.state.apply_wallpaper_config();
        h.output("A-1", 320, 200);
        h.output("B-1", 640, 400);
        h.output("C-1", 320, 200);
        let w = h.state.wallpaper.as_ref().unwrap();
        let mut held: Vec<_> = w
            .pictures
            .iter()
            .map(|p| (p.position, p.image.landed()))
            .collect();
        held.sort_by_key(|(p, _)| format!("{p:?}"));
        assert_eq!(
            held,
            [(Some(Position::Center), true), (Some(Position::Fill), true)],
            "A-1 and B-1 fill from one decode, C-1 centres from its own"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The box output `name`'s buffer is composed (or composing) over.
    fn whole_of(h: &crate::harness::Harness, name: &str) -> Option<Rect> {
        let w = h.state.wallpaper.as_ref()?;
        let (_, n) = w.nodes.iter().find(|(o, _)| o.name() == name)?;
        n.composing.or(n.fit).map(|f| f.whole)
    }

    #[test]
    fn span_shows_each_output_its_part_of_one_picture_at_its_own_scale() {
        use smithay::output::Scale;
        let dir = std::env::temp_dir().join(format!("reprise-span-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("wide.png");
        // The shape of the two 320x200 outputs side by side, larger than B-1's scale 2 needs: red
        // left, blue right.
        image::RgbaImage::from_fn(1600, 500, |x, _| match x < 800 {
            true => image::Rgba([255, 0, 0, 255]),
            false => image::Rgba([0, 0, 255, 255]),
        })
        .save(&a)
        .unwrap();
        let text = format!(
            "[wallpaper]\nimage = \"{}\"\nposition = \"span\"\n",
            a.display()
        );
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
        h.state.apply_wallpaper_config();
        h.output("A-1", 320, 200);
        let b = h.output("B-1", 640, 400);
        b.change_current_state(None, None, Some(Scale::Integer(2)), None);
        h.state.update_layout();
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
            Some(crate::wallpaper::Cut {
                position: Position::Span,
                w: 1280,
                h: 400
            }),
            "cut to the box at B-1's scale 2"
        );
        assert_eq!((loaded.image.width, loaded.image.height), (1280, 400));
        let (red, blue) = (0xFFFF_0000, 0xFF00_00FF);
        assert!(
            canvas(&h, "A-1").iter().all(|&p| p == red),
            "A-1 shows the left half"
        );
        let right = h.state.wallpaper_canvas(&b, 2).unwrap();
        assert_eq!((right.width, right.height), (640, 400), "B-1 at scale 2");
        assert!(
            right.pixels.iter().all(|&p| p == blue),
            "B-1 shows the right half"
        );
        h.state.scene.remove_output(&b);
        h.state.output_removed(&b);
        let alone = Rect::new(0, 0, 320, 200);
        h.until("A-1 composed alone", |s| {
            s.wallpaper.as_ref().is_some_and(|w| {
                (w.nodes.iter())
                    .all(|(_, n)| n.composing.is_none() && n.fit.is_some_and(|f| f.whole == alone))
            })
        });
        assert_eq!(whole_of(&h, "A-1"), Some(alone), "A-1 alone spans itself");
        let fill = canvas(&h, "A-1");
        assert_eq!(
            fill[100 * 320],
            red,
            "fill shows the middle: red on the left"
        );
        assert_eq!(fill[100 * 320 + 319], blue, "and blue on the right");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_screen_joining_a_span_shows_every_part_of_the_new_box_before_its_decode_lands() {
        let dir = std::env::temp_dir().join(format!("reprise-span-plug-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("wide.png");
        image::RgbaImage::from_fn(1600, 500, |x, _| match x < 800 {
            true => image::Rgba([255, 0, 0, 255]),
            false => image::Rgba([0, 0, 255, 255]),
        })
        .save(&a)
        .unwrap();
        let text = format!(
            "[wallpaper]\nimage = \"{}\"\nposition = \"span\"\n",
            a.display()
        );
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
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
        let decodes = jobs.one.lock().unwrap();
        let b = h.add_output("B-1", 320, 200, None);
        let both = Rect::new(0, 0, 640, 200);
        h.until("both outputs composed over the box", |s| {
            composed_over(s, both, 2)
        });
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(
            w.pictures[0].loading,
            Some(crate::wallpaper::Cut {
                position: Position::Span,
                w: 640,
                h: 200
            }),
            "the decode for the box is still in flight"
        );
        assert!(
            Arc::ptr_eq(&image(&h), &before),
            "composed from the decode before"
        );
        let (red, blue) = (0xFFFF_0000, 0xFF00_00FF);
        assert!(
            canvas(&h, "A-1").iter().all(|&p| p == red),
            "A-1 shows the left half"
        );
        assert!(
            canvas(&h, "B-1").iter().all(|&p| p == blue),
            "B-1 shows the right half"
        );
        drop(decodes);
        h.until(
            "the decode for the box lands and both outputs compose from it",
            |s| {
                composed_over(s, both, 2)
                    && (s.wallpaper.as_ref())
                        .and_then(|w| w.pictures[0].image.held())
                        .is_some_and(|l| !Arc::ptr_eq(l, &before))
            },
        );
        assert_eq!(h.state.layout_box(Some(&b)), Rect::new(320, 0, 320, 200));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_desktop_switch_leaves_an_output_showing_its_own_picture_as_it_is() {
        let mut h = own_picture_on_b();
        let (a, b) = (node_of(&h, "A-1").unwrap(), node_of(&h, "B-1").unwrap());
        h.state.switch_desktop(1);
        let w = h.state.wallpaper.as_ref().unwrap();
        assert_eq!(w.paths.of("A-1"), Some(Path::new("reprise:tarn/dusk")));
        assert_eq!(node_of(&h, "B-1"), Some(b), "B-1 keeps its buffer");
        assert_eq!(h.state.scene.opacity(b), Some(1.0));
        assert!(w.buffers().1.contains(&a), "A-1's picture fades out");
        assert!(!w.buffers().1.contains(&b));
        for _ in 0..200 {
            if h.state.wallpaper.as_ref().unwrap().fading.is_empty() {
                break;
            }
            h.run_for(10);
            crate::animclock::step(&mut h.state, Instant::now() + DESKTOP_FADE);
        }
        assert!(h.state.wallpaper.as_ref().unwrap().fading.is_empty());
        assert_eq!(node_of(&h, "B-1"), Some(b));
        assert_eq!(canvas(&h, "A-1"), canvas(&h, "C-1"));
        assert_ne!(canvas(&h, "A-1"), canvas(&h, "B-1"));
    }

    #[test]
    fn an_output_plugged_in_again_shows_its_own_picture() {
        let mut h = own_picture_on_b();
        let own = canvas(&h, "B-1");
        let b = out(&h, "B-1");
        h.state.scene.remove_output(&b);
        h.state.output_removed(&b);
        h.dispatch();
        assert_eq!(node_of(&h, "B-1"), None);
        h.output("B-1", 320, 200);
        assert_eq!(canvas(&h, "B-1"), own);
    }

    #[test]
    fn an_own_picture_that_does_not_decode_leaves_its_output_the_colour_alone() {
        let dir = std::env::temp_dir().join(format!("reprise-own-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("bad.png");
        std::fs::write(&bad, b"not a picture").unwrap();
        let text = format!(
            "[wallpaper]\nimage = \"reprise:tarn/blue\"\n[[outputs]]\nname = \"B-1\"\nwallpaper = \"{}\"\n",
            bad.display()
        );
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
        h.state.apply_wallpaper_config();
        h.output("A-1", 320, 200);
        h.output("B-1", 320, 200);
        assert!(node_of(&h, "A-1").is_some(), "A-1 shows the main picture");
        assert_eq!(node_of(&h, "B-1"), None);
        assert!(h.state.wallpaper_shows_nothing(&out(&h, "B-1")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A folder `dir/name` of pictures `names`, with `dir` holding this test thread's state file.
    fn slides(dir: &Path, name: &str, names: &[&str]) -> (PathBuf, Vec<PathBuf>) {
        let folder = dir.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        crate::state::OWN_PATH.set(Some(dir.join("state.toml")));
        let pictures = names.iter().map(|n| folder.join(n)).collect::<Vec<_>>();
        for p in &pictures {
            image::RgbaImage::from_pixel(4, 4, image::Rgba([9, 9, 9, 255]))
                .save(p)
                .unwrap();
        }
        (folder, pictures)
    }

    #[test]
    fn a_configured_picture_still_loads_once_its_file_is_gone() {
        let dir = std::env::temp_dir().join(format!("reprise-kept-wall-{}", std::process::id()));
        let (_, p) = slides(&dir, "pictures", &["beach.png", "other.png"]);
        let text = format!("[wallpaper]\nimage = {:?}\n", p[0]);
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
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
        let load =
            |p: &Path| crate::wallpaper::load(p, None, crate::wallpaper::Wanted::WHOLE).is_some();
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
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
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
        h.until("the first picture is picked", |s| {
            slide_shown(s) == Some(&p[0])
        });
        assert_eq!(kept().as_ref(), Some(&p[0]));
        h.state.next_slide();
        h.until("the next picture is picked", |s| {
            slide_shown(s) == Some(&p[1])
        });
        assert_eq!(kept().as_ref(), Some(&p[1]));
        h.state.config.wallpaper.slideshow = None;
        h.state.apply_wallpaper_config();
        assert_eq!(kept(), None, "no slideshow runs");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_shuffled_slideshow_shows_every_picture_before_one_comes_again() {
        let dir = std::env::temp_dir().join(format!("reprise-slides-mix-{}", std::process::id()));
        let names: Vec<String> = (0..6).map(|i| format!("{i}.png")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (folder, p) = slides(&dir, "show", &names);
        let text = format!("[wallpaper]\nslideshow = {folder:?}\nshuffle = true\n");
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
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
        h.until("the old folder's picture is picked", |s| {
            slide_shown(s) == Some(&o[0])
        });

        h.state.config.wallpaper.slideshow = Some(new.clone());
        h.state.apply_wallpaper_config();
        h.state.slide_picked(&old, Some(o[1].clone()));
        assert_eq!(slide_shown(&h.state), None);
        assert!(
            h.state.slideshow.as_ref().is_some_and(|s| s.picking),
            "the new folder's pick is awaited"
        );
        assert_eq!(kept(), None, "a new folder starts with no picture kept");
        h.until("the new folder's picture is picked", |s| {
            slide_shown(s) == Some(&n[0])
        });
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
        assert_eq!(
            text.trim(),
            "screen_locked = false",
            "every other key stays"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `path` on every output, stretched, with its picture made.
    fn one(path: &str) -> Wallpaper {
        let path = Path::new(path);
        let mut w = Wallpaper::new(Paths::one(Some(path)));
        w.pictures
            .push(Picture::new(path, placing(path, Position::Stretch)));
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
