//! Thumbnails made by one worker thread through the freedesktop thumbnail cache: pictures by the
//! built-in decoders, JPEG XL, AVIF and other types in [`reprisefs::thumbnailers`]' jail.
//!
//! A file that does not answer within [`WITHIN`] keeps its icon and the worker moves on; past
//! [`MAX_STUCK_PER_MOUNT`] such reads on one mount, files there are not tried until one returns,
//! which wakes the window to ask for them again.

use crate::Waker;
use crate::ctx::WakeOnDrop;
use crate::decode::{Decoders, png_fitted};
use reprisebus::mutex::lock;
use reprisefs::apps::MimeGlobs;
use reprisefs::thumbnailers::{RunError, Runner, Thumbnailer, Thumbnailers};
use reprisefs::thumbnails::{Cleared, Rgba, Thumbnails, edge_for};
use reprisefs::thumbpipe;
use reprisekit::controls::shellview;
use reprisekit::raster::Canvas;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Well past a large photo's read on a slow network mount, short enough that a dead mount holds the
/// rest of the folder back only briefly.
pub const WITHIN: Duration = Duration::from_secs(3);

/// Blocked calls on one mount past which files there keep their icons.
const MAX_STUCK_PER_MOUNT: usize = 4;

/// Over every mount: each call holds a thread, so four dead mounts' worth.
const MAX_STUCK: usize = 16;

/// The calls running in this process.
static STUCK: std::sync::LazyLock<Arc<Stuck>> = std::sync::LazyLock::new(Arc::default);

/// For [`picture_in`], whose file may be on a mount that never answers.
static NAMED_READS: std::sync::LazyLock<Deadlines> =
    std::sync::LazyLock::new(|| Deadlines::new(WITHIN));

/// In bytes, for a picture inside a compressed folder.
pub const HELD_MAX: u64 = 32 << 20;

/// A picture inside a compressed folder. The window's listings hold an encrypted zip's key.
#[derive(Clone)]
pub struct Held {
    pub archive: PathBuf,
    pub entry: PathBuf,
    pub listings: reprisefs::archive::Listings,
    pub size: u64,
}

struct Request {
    path: PathBuf,
    /// Where the picture is when `path` is no file.
    held: Option<Held>,
    generation: u64,
    scale: i32,
    side: u32,
}

pub struct Done {
    pub path: PathBuf,
    pub thumb: Canvas,
    /// The size `thumb`'s frame fits: the picture's own when `sized`, else the thumbnail's.
    pub dims: (u32, u32),
    /// The Tiles line shows `dims`.
    pub sized: bool,
    pub generation: u64,
    /// As asked for.
    pub scale: i32,
}

type Asked = (PathBuf, i32, u32);

/// What [`Thumbs`] and its worker both hold.
struct Shared {
    wake: Waker,
    /// The requests out. The worker skips a queued one no longer in it.
    pending: Mutex<HashSet<Asked>>,
    /// The window can ask again for a request let go.
    let_go: AtomicBool,
    /// Files whose read has ended too late.
    slow: Mutex<HashSet<PathBuf>>,
    /// Locked while a picture out of a compressed folder lies unpacked for its jail; true once
    /// [`Thumbs`] is gone, when none is unpacked any more.
    closed: Mutex<bool>,
}

impl Shared {
    fn new(wake: Waker) -> Arc<Shared> {
        Arc::new(Shared {
            wake,
            pending: Mutex::default(),
            let_go: AtomicBool::new(false),
            slow: Mutex::default(),
            closed: Mutex::default(),
        })
    }
}

pub struct Thumbs {
    tx: Option<Sender<Request>>,
    rx: Receiver<(u32, Done)>,
    shared: Arc<Shared>,
    side: u32,
    generation: u64,
    done_tx: Sender<(u32, Done)>,
    /// For [`Thumbs::follow_thumbnailers`].
    thumbnailers: Option<reprisefs::thumbnailers::HomeReadWait>,
}

impl Thumbs {
    pub fn with_setting(setting: repriseconf::ThumbnailCache, wake: Waker) -> Thumbs {
        let decoders = Arc::new(Decoders::default_set());
        Thumbs::new(decoders, cache_for(setting), setting.external_thumbnailers, wake)
    }

    /// With `external`, types the decoders do not take go to the installed thumbnailers.
    pub fn new(
        decoders: Arc<Decoders>,
        cache: Option<Thumbnails>,
        external: bool,
        wake: Waker,
    ) -> Thumbs {
        Thumbs::over(decoders, cache, external, wake, Deadlines::new(WITHIN))
    }

    fn over(
        decoders: Arc<Decoders>,
        cache: Option<Thumbnails>,
        external: bool,
        wake: Waker,
        fs: Deadlines,
    ) -> Thumbs {
        let (tx, req_rx) = channel::<Request>();
        let (done_tx, rx) = channel();
        let test_tx = done_tx.clone();
        let shared = Shared::new(wake);
        let ours = shared.clone();
        let worker = std::thread::Builder::new()
            .name("thumbs".to_string())
            .spawn(move || work(decoders, external, cache, req_rx, done_tx, ours, fs))
            .inspect_err(|e| log::warn!("no thumbnail worker: {e}"));
        Thumbs {
            tx: worker.is_ok().then_some(tx),
            rx,
            shared,
            side: shellview::THUMB_INNER,
            generation: 0,
            done_tx: test_tx,
            thumbnailers: None,
        }
    }

    /// Wakes the loop once the [`reprisefs::thumbnailers::home_read`] out now ends; called after
    /// each pass of requests.
    pub fn follow_thumbnailers(&mut self) {
        if self.thumbnailers.is_some() {
            return;
        }
        let Some(read) = reprisefs::thumbnailers::home_read() else {
            return;
        };
        read.on_end(WakeOnDrop(self.shared.wake.clone()));
        self.thumbnailers = Some(read);
    }

    /// Whether requests were forgotten for the host to ask again: a drive answers now, or the read
    /// of [`Thumbs::follow_thumbnailers`] landed.
    pub fn take_let_go(&mut self) -> bool {
        let let_go = self.shared.let_go.swap(false, Ordering::AcqRel);
        if !self.thumbnailers.as_ref().is_some_and(|r| r.ended()) {
            return let_go;
        }
        self.thumbnailers = None;
        lock(&self.shared.pending).clear();
        true
    }

    #[cfg(test)]
    pub(crate) fn let_go(&self) {
        lock(&self.shared.pending).clear();
        self.shared.let_go.store(true, Ordering::Release);
    }

    /// For tests: hands in a thumbnail without decoding.
    pub fn deliver(&self, done: Done) {
        self.done_tx.send((self.side, done)).expect("the receiver is ours");
    }

    /// In logical px ([`shellview::Mode::thumb_px`]). Requests for another side are forgotten and
    /// their answers dropped.
    pub fn set_side(&mut self, side: u32) {
        if std::mem::replace(&mut self.side, side) != side {
            lock(&self.shared.pending).retain(|asked| asked.2 == side);
        }
    }

    /// A path already asked for at another scale is asked for again.
    pub fn request(&mut self, path: PathBuf, generation: u64, scale: i32) {
        self.ask(path, None, generation, scale);
    }

    /// `path` names `held` in the listing.
    pub fn request_held(&mut self, path: PathBuf, held: Held, generation: u64, scale: i32) {
        self.ask(path, Some(held), generation, scale);
    }

    fn ask(&mut self, path: PathBuf, held: Option<Held>, generation: u64, scale: i32) {
        self.generation = generation;
        let side = self.side;
        if !lock(&self.shared.pending).insert((path.clone(), scale, side)) {
            return;
        }
        let Some(tx) = &self.tx else {
            return;
        };
        let req = Request { path, held, generation, scale, side };
        if tx.send(req).is_err() {
            log::warn!("the thumbnail worker went away");
            self.tx = None;
        }
    }

    /// Whether the thumbnail is asked for and has not arrived.
    pub fn asked(&self, path: &std::path::Path, scale: i32) -> bool {
        lock(&self.shared.pending).contains(&(path.to_path_buf(), scale, self.side))
    }

    /// The worker skips forgotten requests still queued; one asked for again is queued afresh.
    pub fn retain(&mut self, keep: impl Fn(&std::path::Path, i32) -> bool) {
        lock(&self.shared.pending).retain(|(path, scale, _)| keep(path, *scale));
    }

    /// Asks for `wanted` at `scale` and forgets every other request.
    pub fn ask_only(&mut self, wanted: Vec<PathBuf>, scale: i32) {
        self.retain(|p, s| s == scale && wanted.iter().any(|w| w == p));
        for p in wanted {
            self.request(p, 0, scale);
        }
        self.follow_thumbnailers();
    }

    /// Only answers asked for at `generation` or later pass [`Thumbs::drain`].
    pub fn cancel_all(&mut self, generation: u64) {
        self.generation = generation;
        lock(&self.shared.pending).clear();
    }

    pub fn drain(&mut self) -> Vec<Done> {
        let mut out = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok((side, done)) => {
                    lock(&self.shared.pending).remove(&(done.path.clone(), done.scale, side));
                    if done.generation == self.generation && side == self.side {
                        out.push(done);
                    }
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => return out,
            }
        }
    }
}

/// The worker ends by itself after the picture in hand; only an unpacked one is waited for, as a
/// program that exits would leave it behind.
impl Drop for Thumbs {
    fn drop(&mut self) {
        *lock(&self.shared.closed) = true;
    }
}

fn work(
    decoders: Arc<Decoders>,
    external: bool,
    mut cache: Option<Thumbnails>,
    rx: Receiver<Request>,
    tx: Sender<(u32, Done)>,
    shared: Arc<Shared>,
    fs: Deadlines,
) {
    let mut queue: VecDeque<Request> = VecDeque::new();
    let mut newest = 0u64;
    let mut make = Make::new(&decoders, external);
    loop {
        let Ok(req) = rx.recv() else {
            return;
        };
        newest = newest.max(req.generation);
        queue.push_back(req);
        while let Some(req) = queue.pop_front() {
            // A fresh listing may have landed while the last decode ran, or the window gone.
            if !take_queued(&rx, &mut queue, &mut newest) {
                return;
            }
            let wanted = || {
                let pending = lock(&shared.pending);
                pending.contains(&(req.path.clone(), req.scale, req.side))
            };
            if req.generation < newest || !wanted() {
                continue;
            }
            // A file no decoder claims answers nothing: its path stays pending, so it is not read
            // again until the listing or the view lets it go.
            let fs = Deadlines { again: Some(again(&shared, &req)), ..fs.clone() };
            let edge = edge_for(req.side * req.scale as u32);
            let made = match req.held {
                Some(held) => held_thumbnail(&make, edge, held, &fs, &shared.closed),
                None => thumbnail(&mut make, edge, cache.as_mut(), &req.path, &fs),
            };
            let Some(made) = made else {
                continue;
            };
            let done = Done {
                path: req.path,
                thumb: made.thumb,
                dims: made.dims,
                sized: made.sized,
                generation: req.generation,
                scale: req.scale,
            };
            if tx.send((req.side, done)).is_err() {
                return;
            }
            shared.wake.wake();
        }
    }
}

/// Lets `req` go for the window to ask again, but a file that was too slow only once, so that one
/// that always is does not keep the drive busy.
fn again(shared: &Arc<Shared>, req: &Request) -> Again {
    let (shared, asked) = (shared.clone(), (req.path.clone(), req.scale, req.side));
    Arc::new(move |why| {
        if why == GaveUp::Slow && !lock(&shared.slow).insert(asked.0.clone()) {
            return;
        }
        lock(&shared.pending).remove(&asked);
        shared.let_go.store(true, Ordering::Release);
        shared.wake.wake();
    })
}

/// The thumbnail helper of [`reprisefs::thumbpipe`]: answers the paths on stdin until it closes.
pub fn serve_stdio() -> std::io::Result<()> {
    let setting = repriseconf::current().thumbnail_cache;
    let mut cache = cache_for(setting);
    let decoders = Decoders::default_set();
    serve(
        &mut Make::new(&decoders, setting.external_thumbnailers),
        cache.as_mut(),
        std::io::stdin().lock(),
        std::io::stdout().lock(),
    )
}

fn serve(
    make: &mut Make,
    mut cache: Option<&mut Thumbnails>,
    mut input: impl std::io::BufRead,
    mut output: impl std::io::Write,
) -> std::io::Result<()> {
    let fs = Deadlines::new(WITHIN);
    while let Some((path, edge)) = thumbpipe::read_request(&mut input)? {
        let edge = edge_for(edge);
        let thumb = thumbnail(make, edge, cache.as_deref_mut(), &path, &fs).map(|m| {
            let (width, height) = m.thumb.device_size();
            thumbpipe::Thumb {
                width,
                height,
                pixels: m.thumb.pixels,
                dims: m.sized.then_some(m.dims),
            }
        });
        thumbpipe::write_reply(&mut output, thumb.as_ref())?;
    }
    Ok(())
}

/// `$XDG_CACHE_HOME/thumbnails`.
pub fn open_cache(max_bytes: u64) -> Option<Thumbnails> {
    Some(Thumbnails::at(Thumbnails::default_dir()?, PROGRAM, max_bytes))
}

/// The cap when `[thumbnail_cache] max_mb` is unset.
pub const CACHE_BYTES: u64 = repriseconf::ThumbnailCache::DEFAULT.max_bytes();

/// None when `setting` has it off.
pub fn cache_for(setting: repriseconf::ThumbnailCache) -> Option<Thumbnails> {
    setting.enabled.then(|| open_cache(setting.max_bytes())).flatten()
}

/// Leaves other programs' thumbnails in place. Blocks on the file system.
pub fn clear_cache() -> Cleared {
    Thumbnails::default_dir().map_or(Cleared::default(), |root| {
        reprisefs::thumbnails::clear_written_by(&root, PROGRAM_PREFIX)
    })
}

const PROGRAM_PREFIX: &str = "reprise-";
/// Its last number goes up when files that the decoders here failed at can now be read, so that
/// their marks no longer count.
const PROGRAM: &str = concat!("reprise-", env!("CARGO_PKG_VERSION"), "-3");

struct Make<'a> {
    decoders: &'a Decoders,
    globs: MimeGlobs,
    /// None without bubblewrap: then only the built-in decoders make thumbnails.
    runner: Option<Runner>,
    /// The program run with [`DECODE_FLAG`].
    helper: PathBuf,
    installed: Option<Box<dyn Fn() -> Arc<Thumbnailers> + Send>>,
    /// Whether a thumbnail of the file at the path may lie in the cache folder.
    may_keep: fn(&std::path::Path, &std::fs::Metadata, &std::path::Path) -> bool,
}

impl<'a> Make<'a> {
    fn new(decoders: &'a Decoders, external: bool) -> Make<'a> {
        Make {
            decoders,
            globs: MimeGlobs::new(),
            runner: Runner::jailed(),
            helper: thumbpipe::PROGRAM.into(),
            installed: external
                .then(|| Box::new(reprisefs::thumbnailers::installed) as Box<dyn Fn() -> _ + Send>),
            may_keep: reprisefs::thumbnails::may_keep,
        }
    }

    fn decoder(&self) -> Option<Thumbnailer> {
        decode_helper(&self.helper)
    }
}

/// `helper` run as a thumbnailer with [`DECODE_FLAG`], this program's reprise-decode bound into the
/// jail.
fn decode_helper(helper: &std::path::Path) -> Option<Thumbnailer> {
    use reprise_decode_protocol::PROGRAM;
    let decoder = repriseconfine::helper::find(PROGRAM).unwrap_or_else(|why| {
        log::debug!("JPEG XL and AVIF thumbnails: {why}");
        std::path::Path::new("/usr/bin").join(PROGRAM)
    });
    let exe = reprisefs::apps::exec_quote(helper.to_str()?);
    let dec = reprisefs::apps::exec_quote(decoder.to_str()?);
    let t = Thumbnailer::command("decode", format!("{exe} {DECODE_FLAG} {dec} %s %i %o"));
    Some(t.with_helper(decoder))
}

/// The picture file at `path` an app named, fitted inside `max`. JPEG XL and AVIF decode in the
/// thumbnailers' jail (none without one). None past [`WITHIN`].
pub fn picture(path: &std::path::Path, max: (u32, u32)) -> Option<Canvas> {
    picture_in(Runner::jailed().as_ref(), thumbpipe::PROGRAM.as_ref(), path, max)
}

/// Runs `call` on its own thread and gives up on it with `TimedOut` after [`WITHIN`], or at once
/// while earlier calls on `path`'s mount have not returned.
pub fn named_read<T: Send + 'static>(
    path: &std::path::Path,
    call: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    NAMED_READS.run(path, call)
}

/// [`named_read`] with a deadline of its own, which while the window's other reads hold all of the
/// mount's places tries for one until `wait` has passed or `stop` is set.
pub fn named_read_in_turn<T: Send + 'static>(
    path: &std::path::Path,
    within: Duration,
    wait: Duration,
    stop: &AtomicBool,
    call: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    Deadlines::new(within).run_in_turn(path, wait, stop, call)
}

/// A call refused untried because earlier calls have not returned: a `TimedOut` that says nothing
/// about its file ([`budget_full`]).
#[derive(Debug)]
pub struct BudgetFull(pub PathBuf);

impl std::fmt::Display for BudgetFull {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "file reads on {} have not returned", self.0.display())
    }
}

impl std::error::Error for BudgetFull {}

/// Whether `e` is [`named_read`] refusing a call untried, not the call itself timing out.
pub fn budget_full(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<BudgetFull>())
}

pub fn picture_in(
    runner: Option<&Runner>,
    helper: &std::path::Path,
    path: &std::path::Path,
    max: (u32, u32),
) -> Option<Canvas> {
    let budget = crate::decode::Budget::THUMBNAIL;
    let p = path.to_path_buf();
    let bytes = (NAMED_READS.run(path, move || {
        reprisefs::ops::open_regular(&p)
            .and_then(|f| crate::decode::read_capped_from(f, budget.file))
    }))
    .map_err(|e| log::debug!("picture {}: {e}", path.display()))
    .ok()?;
    picture_of(runner, helper, &bytes, max)
}

/// A picture held in memory, in a format of `helper`'s too, fitted inside `max`.
pub fn picture_of(
    runner: Option<&Runner>,
    helper: &std::path::Path,
    bytes: &[u8],
    max: (u32, u32),
) -> Option<Canvas> {
    if crate::decode::helper_format(bytes).is_none() {
        let budget = crate::decode::Budget::THUMBNAIL;
        return Some(Decoders::built_in().decode(bytes, max, budget).ok()?.canvas);
    }
    let png = (runner?.run_bytes(&decode_helper(helper)?, bytes, max.0.max(max.1)))
        .map_err(|e| log::debug!("decoding a picture: {e:?}"))
        .ok()?;
    Some(made_from(&png, max)?.thumb)
}

/// `--decode-thumbnail DECODER EDGE INPUT OUTPUT`: INPUT, a JPEG XL or AVIF, decoded by
/// reprise-decode at DECODER into a PNG that fits an EDGE square and carries the picture's size.
pub const DECODE_FLAG: &str = "--decode-thumbnail";

/// [`DECODE_FLAG`] with the arguments after the flag.
pub fn serve_decode(args: &[std::ffi::OsString]) -> Result<(), String> {
    let [decoder, edge, input, output] = args else {
        return Err(format!("usage: {DECODE_FLAG} DECODER EDGE INPUT OUTPUT"));
    };
    let edge = (edge.to_str().and_then(|e| e.parse::<u32>().ok()))
        .ok_or("EDGE is a number")?
        .clamp(1, reprisefs::thumbnailers::MAX_SIDE);
    let budget = crate::decode::Budget::THUMBNAIL;
    let mut file = std::fs::File::open(input).map_err(|e| e.to_string())?;
    let head = crate::decode::head_of(&mut file).map_err(|e| e.to_string())?;
    let format = crate::decode::helper_format(&head).ok_or("not a JPEG XL or AVIF")?;
    let decoder = crate::decode::HelperDecoder::at(format, decoder.into());
    let img = (decoder.decode_file(file, (edge, edge), budget)).map_err(|e| format!("{e:?}"))?;
    let (width, height) = img.canvas.device_size();
    let pixels = straight_rgba(&img.canvas);
    let thumb = Rgba { width, height, pixels: &pixels };
    let text = [
        ("Thumb::Image::Width", img.width.to_string()),
        ("Thumb::Image::Height", img.height.to_string()),
    ];
    let png = reprisefs::thumbnails::encode(&thumb, &text).map_err(|e| e.to_string())?;
    std::fs::write(output, png).map_err(|e| e.to_string())
}

struct Made {
    thumb: Canvas,
    dims: (u32, u32),
    sized: bool,
}

/// None also for a file that could not be read or that waited out every thumbnailer slot: it is not
/// marked failed, so the next ask tries it again.
fn thumbnail(
    make: &mut Make,
    edge: u32,
    mut cache: Option<&mut Thumbnails>,
    path: &std::path::Path,
    fs: &Deadlines,
) -> Option<Made> {
    let p = path.to_path_buf();
    let (mut file, meta) = fs
        .run(path, move || {
            // An open or a read of a named pipe or a device may never return.
            let f = reprisefs::ops::open_regular(&p)?;
            let meta = f.metadata()?;
            Ok((f, meta))
        })
        .map_err(|e| log::debug!("thumbnail {}: {e}", path.display()))
        .ok()?;
    let name = path.file_name().map(|n| n.to_string_lossy());
    let mime = name.and_then(|n| make.globs.current().mime_of_name(&n));
    let picture = mime.as_deref().is_none_or(|m| m.starts_with("image/"));
    let thumbnailer = (make.installed.as_ref().filter(|_| make.runner.is_some()))
        .and_then(|installed| mime.as_deref().and_then(|m| installed().for_mime(m).cloned()));
    if !picture && thumbnailer.is_none() {
        return None;
    }
    if let Some(cache) = cache.as_deref_mut() {
        // The Tiles line needs a picture's size, so an entry without one is made again, unless
        // Reprise wrote it from a thumbnailer that gave none.
        if let Some(hit) = cache.get(path, &meta, edge)
            && (hit.dims.is_some()
                || !picture
                || (hit.software.as_deref()).is_some_and(|s| s.starts_with(PROGRAM_PREFIX)))
            && let Ok(thumb) = reprisekit::icontheme::png_to_canvas(&hit.png, edge)
        {
            return Some(Made {
                dims: hit.dims.unwrap_or_else(|| thumb.device_size()),
                sized: hit.dims.is_some(),
                thumb,
            });
        }
        if cache.failed(path, &meta, thumbnailer.is_some()) {
            return None;
        }
    }
    let may_keep = make.may_keep;
    // Not of a file changed since its stat: its old date may come back with other pixels, as when a
    // turn is taken back.
    let kept_in = |cache: &&mut Thumbnails| {
        let (p, meta, root) = (path.to_path_buf(), meta.clone(), cache.root().to_path_buf());
        let stamp = |m: &std::fs::Metadata| (m.dev(), m.ino(), m.ctime(), m.ctime_nsec());
        fs.run(path, move || {
            let now = std::fs::metadata(&p)?;
            Ok(stamp(&now) == stamp(&meta) && may_keep(&p, &now, &root))
        })
        .is_ok_and(|kept| kept)
    };
    let mut helper = None;
    let mut image = None;
    if picture {
        let budget = crate::decode::Budget::THUMBNAIL;
        let unread = |e: &io::Error| log::debug!("thumbnail {}: {e}", path.display());
        let head = fs.run(path, move || Ok((crate::decode::head_of(&mut file)?, file)));
        let (head, file) = head.inspect_err(unread).ok()?;
        if crate::decode::helper_format(&head).is_some() {
            // JPEG XL and AVIF decode only in the jail; no jail, no thumbnail.
            helper = Some(make.runner.as_ref().and_then(|_| make.decoder())?);
        } else if make.decoders.claim(&head) && meta.len() > budget.file {
            // Past the wait, as on a slow drive, a thumbnailer may still read it.
            let fit =
                move || Ok(png_fitted(std::io::BufReader::new(file), (edge, edge), budget.pixels));
            image = fs.run(path, fit).inspect_err(unread).ok().flatten();
        } else if make.decoders.claim(&head) {
            match fs.run(path, move || crate::decode::read_capped_from(file, budget.file)) {
                // A decoder that panics counts as one that failed, so the file is marked failed.
                Ok(b) => image = decoded(make.decoders, &b, edge, path),
                Err(e) => {
                    unread(&e);
                    return None;
                }
            }
        }
    }
    if let Some(img) = image {
        let made = Made { dims: (img.width, img.height), thumb: img.canvas, sized: true };
        // A picture that fits the square stands in for its own thumbnail.
        let larger = made.dims.0 > edge || made.dims.1 > edge;
        if let Some(cache) = cache.filter(|c| larger && kept_in(c)) {
            keep(cache, path, &meta, edge, &made);
        }
        return Some(made);
    }
    let external = helper.as_ref().or(thumbnailer.as_ref());
    let made = match (&make.runner, external) {
        (Some(runner), Some(t)) => match runner.run(t, path, edge) {
            Err(RunError::Busy) => return None,
            Err(RunError::TimedOut) => {
                log::debug!("thumbnail {}: none within the deadline", path.display());
                return None;
            }
            Err(RunError::NoJail(why)) => {
                no_jail(&why);
                return None;
            }
            Err(RunError::NotRun(why)) => {
                log::debug!("thumbnail {}: {why}", path.display());
                return None;
            }
            Err(RunError::Failed(why)) => {
                log::debug!("thumbnail {}: {why}", path.display());
                None
            }
            Ok(png) => made_from(&png, (edge, edge)),
        },
        _ => None,
    };
    if let Some(cache) = cache.filter(kept_in) {
        match &made {
            Some(m) => keep(cache, path, &meta, edge, m),
            None => cache.put_failed(path, &meta, external.is_some()),
        }
    }
    made
}

fn keep(
    cache: &mut Thumbnails,
    path: &std::path::Path,
    meta: &std::fs::Metadata,
    edge: u32,
    m: &Made,
) {
    let (width, height) = m.thumb.device_size();
    let pixels = straight_rgba(&m.thumb);
    let thumb = Rgba { width, height, pixels: &pixels };
    cache.put(path, meta, edge, thumb, m.sized.then_some(m.dims));
}

/// None when it does not decode or the decoder panics.
fn decoded(
    decoders: &Decoders,
    bytes: &[u8],
    edge: u32,
    path: &std::path::Path,
) -> Option<crate::decode::Decoded> {
    let budget = crate::decode::Budget::THUMBNAIL;
    let decode = || decoders.decode(bytes, (edge, edge), budget).ok();
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(decode)).unwrap_or_else(|_| {
        log::error!("thumbnail {}: the decoder panicked", path.display());
        None
    })
}

/// Reads the picture out of the archive with bsdtar. None past [`HELD_MAX`] or when the size is not
/// the one the archive lists. Nothing goes into the cache.
fn held_thumbnail(
    make: &Make,
    edge: u32,
    held: Held,
    fs: &Deadlines,
    closed: &Mutex<bool>,
) -> Option<Made> {
    if held.size == 0 || held.size > HELD_MAX {
        return None;
    }
    let end = Instant::now() + fs.within;
    let h = held.clone();
    let bytes = fs
        .run(&held.archive, move || {
            drop(reprisefs::ops::open_regular(&h.archive)?);
            let key = h.listings.key(&h.archive);
            let archive = (h.archive.as_path(), key.as_ref());
            // One byte more than listed, so an entry that holds more is told apart.
            reprisefs::archive::read_head(archive, &h.entry, h.size + 1, end)
                .map_err(io::Error::other)
        })
        .map_err(|e| log::debug!("thumbnail {}: {e}", held.entry.display()))
        .ok()?;
    if bytes.len() as u64 != held.size {
        return None;
    }
    if crate::decode::helper_format(&bytes).is_none() {
        let img = decoded(make.decoders, &bytes, edge, &held.entry)?;
        return Some(Made { dims: (img.width, img.height), thumb: img.canvas, sized: true });
    }
    let (runner, decoder) = (make.runner.as_ref()?, make.decoder()?);
    let closed = lock(closed);
    if *closed {
        return None;
    }
    match runner.run_bytes(&decoder, &bytes, edge) {
        Ok(png) => made_from(&png, (edge, edge)),
        Err(e) => {
            log::debug!("thumbnail {}: {e:?}", held.entry.display());
            None
        }
    }
}

/// Logged once per process.
fn no_jail(why: &str) {
    static LOGGED: std::sync::Once = std::sync::Once::new();
    LOGGED.call_once(|| {
        log::warn!("thumbnailers: bubblewrap does not start here ({why}); no JPEG XL or thumbnailer thumbnails");
    });
}

/// A thumbnailer's PNG, with the picture size it reported.
fn made_from(png: &[u8], max: (u32, u32)) -> Option<Made> {
    let full = reprisekit::icontheme::png_to_canvas(png, reprisefs::thumbnailers::MAX_SIDE)
        .map_err(|e| log::debug!("thumbnailer PNG: {e}"))
        .ok()?;
    let (sw, sh) = full.device_size();
    let (w, h) = reprisekit::raster::fit_size(sw, sh, max);
    let thumb = full.resample_box(w, h);
    let reported = reprisefs::thumbnails::image_dims(png);
    Some(Made { dims: reported.unwrap_or((w, h)), sized: reported.is_some(), thumb })
}

/// Runs file-system calls on their own threads and gives up on each after `within`.
#[derive(Clone)]
struct Deadlines {
    within: Duration,
    stuck: Arc<Stuck>,
    /// Must not touch the path.
    mount_of: fn(&std::path::Path) -> PathBuf,
    /// Told when a call given up on can be made again.
    again: Option<Again>,
}

type Again = Arc<dyn Fn(GaveUp) + Send + Sync>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum GaveUp {
    /// The call returned after its deadline.
    Slow,
    /// It was refused untried, and its mount takes calls again.
    Refused,
}

impl Deadlines {
    fn new(within: Duration) -> Deadlines {
        Deadlines { within, stuck: STUCK.clone(), mount_of, again: None }
    }

    /// `TimedOut` past `within`, or at once while [`MAX_STUCK_PER_MOUNT`] earlier calls on `path`'s
    /// mount, or [`MAX_STUCK`] in all, are blocked.
    fn run<T: Send + 'static>(
        &self,
        path: &std::path::Path,
        call: impl FnOnce() -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        self.run_in_turn(path, Duration::ZERO, &AtomicBool::new(false), call)
    }

    fn run_in_turn<T: Send + 'static>(
        &self,
        path: &std::path::Path,
        wait: Duration,
        stop: &AtomicBool,
        call: impl FnOnce() -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        let mount = (self.mount_of)(path);
        let end = Instant::now() + wait;
        let slot = loop {
            if let Some(slot) = Stuck::take(&self.stuck, &mount, self.again.as_ref()) {
                break slot;
            }
            if stop.load(Ordering::Relaxed) || Instant::now() >= end {
                return Err(io::Error::new(io::ErrorKind::TimedOut, BudgetFull(mount)));
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let (due, again) = (Instant::now() + self.within, self.again.clone());
        std::thread::Builder::new().name("thumbs-read".into()).spawn(move || {
            let out = call();
            drop(slot);
            let _ = tx.send(out);
            // The wait below starts after `due` was set, so an answer sent before it was taken.
            if let Some(again) = again.filter(|_| Instant::now() >= due) {
                again(GaveUp::Slow);
            }
        })?;
        rx.recv_timeout(self.within).unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
    }
}

fn mount_of(path: &std::path::Path) -> PathBuf {
    reprisefs::places::mount_point_of(&reprisefs::ops::mount_points(), path)
}

/// The calls started and not yet returned.
#[derive(Default)]
struct Stuck(Mutex<Calls>);

#[derive(Default)]
struct Calls {
    /// By mount point.
    out: HashMap<PathBuf, usize>,
    /// The mount points of the calls refused.
    refused: Vec<(PathBuf, Again)>,
}

fn full(out: &HashMap<PathBuf, usize>, mount: &std::path::Path) -> bool {
    out.get(mount).is_some_and(|&n| n >= MAX_STUCK_PER_MOUNT)
        || out.values().sum::<usize>() >= MAX_STUCK
}

impl Stuck {
    /// `None` when the mount or the process is full; `again` is then told once it no longer is.
    fn take(stuck: &Arc<Stuck>, mount: &std::path::Path, again: Option<&Again>) -> Option<Slot> {
        let mut calls = lock(&stuck.0);
        if full(&calls.out, mount) {
            calls.refused.extend(again.map(|a| (mount.to_path_buf(), a.clone())));
            return None;
        }
        *calls.out.entry(mount.to_path_buf()).or_default() += 1;
        Some(Slot { stuck: stuck.clone(), mount: mount.to_path_buf() })
    }
}

/// One call's place in [`Stuck`], given back on drop.
struct Slot {
    stuck: Arc<Stuck>,
    mount: PathBuf,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut calls = lock(&self.stuck.0);
        let Calls { out, refused } = &mut *calls;
        if let Some(n) = out.get_mut(&self.mount) {
            *n -= 1;
            if *n == 0 {
                out.remove(&self.mount);
            }
        }
        let free: Vec<_> = refused.extract_if(.., |(mount, _)| !full(out, mount)).collect();
        drop(calls);
        for (_, again) in free {
            again(GaveUp::Refused);
        }
    }
}

fn straight_rgba(canvas: &Canvas) -> Vec<u8> {
    canvas.to_argb_be().as_chunks::<4>().0.iter().flat_map(|&[a, r, g, b]| [r, g, b, a]).collect()
}

/// False once [`Thumbs`] dropped its sender.
fn take_queued(rx: &Receiver<Request>, queue: &mut VecDeque<Request>, newest: &mut u64) -> bool {
    loop {
        match rx.try_recv() {
            Ok(req) => {
                *newest = (*newest).max(req.generation);
                queue.push_back(req);
            }
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus::until;

    fn stub() -> (Sender<(u32, Done)>, Thumbs) {
        let (done_tx, rx) = channel();
        let keep = done_tx.clone();
        (
            done_tx,
            Thumbs {
                tx: None,
                rx,
                shared: Shared::new(crate::waker()),
                side: shellview::THUMB_INNER,
                generation: 0,
                done_tx: keep,
                thumbnailers: None,
            },
        )
    }

    /// Counts only its own calls, with each folder a mount.
    fn fs_within(within: Duration) -> Deadlines {
        Deadlines {
            within,
            stuck: Arc::default(),
            mount_of: |p| p.parent().unwrap_or(p).to_path_buf(),
            again: None,
        }
    }

    fn fs() -> Deadlines {
        fs_within(WITHIN)
    }

    #[test]
    fn a_read_waits_for_a_place_while_others_hold_all_of_the_mounts_until_it_is_stopped() {
        let (fs, mount) = (fs(), std::path::Path::new("/mnt"));
        let take = |_| Stuck::take(&fs.stuck, mount, None).expect("a place");
        let held: Vec<Slot> = (0..MAX_STUCK_PER_MOUNT).map(take).collect();
        let read = |stop| {
            let (long, stop) = (Duration::from_secs(600), AtomicBool::new(stop));
            fs.run_in_turn(&mount.join("a"), long, &stop, || Ok(7))
        };
        assert!(budget_full(&read(true).unwrap_err()));
        let later = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(held);
        });
        assert_eq!(read(false).unwrap(), 7);
        later.join().unwrap();
    }

    fn done(path: &str, generation: u64) -> Done {
        Done {
            path: PathBuf::from(path),
            thumb: Canvas::new(1, 1),
            dims: (800, 600),
            sized: true,
            generation,
            scale: 1,
        }
    }

    #[test]
    fn a_cache_turned_off_is_not_opened() {
        let off =
            repriseconf::ThumbnailCache { enabled: false, ..repriseconf::ThumbnailCache::DEFAULT };
        assert!(cache_for(off).is_none());
        assert_eq!(
            cache_for(repriseconf::ThumbnailCache::DEFAULT).is_some(),
            Thumbnails::default_dir().is_some()
        );
    }

    #[test]
    fn drain_drops_a_thumbnail_from_a_folder_we_have_left() {
        let (tx, mut thumbs) = stub();
        thumbs.request(PathBuf::from("/pics/a.png"), 1, 1);
        thumbs.request(PathBuf::from("/pics/b.png"), 1, 1);
        thumbs.cancel_all(2);
        thumbs.request(PathBuf::from("/other/c.png"), 2, 1);
        tx.send((shellview::THUMB_INNER, done("/pics/b.png", 1))).expect("send");
        tx.send((shellview::THUMB_INNER, done("/other/c.png", 2))).expect("send");
        let out = thumbs.drain();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].path, PathBuf::from("/other/c.png"));
    }

    #[test]
    fn another_side_asks_again_and_drops_the_answers_for_the_old_one() {
        let (tx, mut thumbs) = stub();
        let path = std::path::Path::new("/pics/a.png");
        let (small, large) = (shellview::THUMB_INNER, 190);
        thumbs.request(path.into(), 1, 1);
        thumbs.set_side(large);
        assert!(!thumbs.asked(path, 1));
        thumbs.request(path.into(), 1, 1);
        tx.send((small, done("/pics/a.png", 1))).expect("send");
        assert!(thumbs.drain().is_empty(), "made for the old side");
        assert!(thumbs.asked(path, 1), "the new one is still to come");
        tx.send((large, done("/pics/a.png", 1))).expect("send");
        assert_eq!(thumbs.drain().len(), 1);
        assert!(!thumbs.asked(path, 1));
    }

    #[test]
    fn the_same_path_is_only_asked_for_once() {
        let (tx, mut thumbs) = stub();
        thumbs.request(PathBuf::from("/pics/a.png"), 1, 1);
        assert!(thumbs.asked(std::path::Path::new("/pics/a.png"), 1));
        thumbs.request(PathBuf::from("/pics/a.png"), 1, 1);
        assert_eq!(lock(&thumbs.shared.pending).len(), 1);
        tx.send((shellview::THUMB_INNER, done("/pics/a.png", 1))).expect("send");
        assert_eq!(thumbs.drain().len(), 1);
        assert!(lock(&thumbs.shared.pending).is_empty());
    }

    struct Counting(Arc<std::sync::atomic::AtomicUsize>);

    impl crate::decode::ImageDecoder for Counting {
        fn probe(&self, bytes: &[u8]) -> bool {
            bytes.starts_with(b"FAKE")
        }
        fn decode(
            &self,
            bytes: &[u8],
            _: (u32, u32),
            _: crate::decode::Budget,
        ) -> Result<crate::decode::Decoded, crate::decode::Unread> {
            self.0.fetch_add(1, Ordering::SeqCst);
            assert!(!bytes.starts_with(b"FAKE PANIC"), "a decoder bug");
            (!bytes.starts_with(b"FAKE BAD"))
                .then(|| crate::decode::Decoded {
                    canvas: Canvas::from_pixels(2, 1, vec![0xff00_00ff, 0xff00_ff00]),
                    width: 640,
                    height: 320,
                    profile: Default::default(),
                })
                .ok_or(crate::decode::Unread::Unreadable)
        }
    }

    fn counted(
        bytes: &[u8],
    ) -> (tempfile::TempDir, PathBuf, Decoders, Arc<std::sync::atomic::AtomicUsize>, Thumbnails)
    {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.fake");
        std::fs::write(&src, bytes).unwrap();
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut decoders = Decoders::default_set();
        decoders.register(Box::new(Counting(count.clone())));
        let cache = Thumbnails::at(dir.path().join("cache"), PROGRAM, 1 << 20);
        (dir, src, decoders, count, cache)
    }

    #[test]
    fn a_cached_thumbnail_is_read_back_rather_than_decoded() {
        let (_dir, src, decoders, count, mut cache) = counted(b"FAKE picture");
        let first = thumbnail(&mut Make::new(&decoders, false), 128, Some(&mut cache), &src, &fs())
            .expect("decoded");
        let again = thumbnail(&mut Make::new(&decoders, false), 128, Some(&mut cache), &src, &fs())
            .expect("cached");
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(first.thumb, again.thumb);
        assert_eq!((again.dims, again.sized), ((640, 320), true));
        thumbnail(&mut Make::new(&decoders, false), 128, None, &src, &fs()).expect("decoded");
        assert_eq!(count.load(Ordering::SeqCst), 2);
        for _ in 0..2 {
            let mut make = Make::new(&decoders, false);
            thumbnail(&mut make, 1024, Some(&mut cache), &src, &fs()).expect("decoded");
        }
        let decoded = count.load(Ordering::SeqCst);
        assert_eq!(decoded, 4, "one that fits its square is not kept");
    }

    #[test]
    fn the_helper_answers_each_path_in_order() {
        let (dir, src, decoders, count, mut cache) = counted(b"FAKE picture");
        let bad = dir.path().join("b.fake");
        std::fs::write(&bad, b"FAKE BAD picture").unwrap();
        let mut asked = Vec::new();
        for p in [&src, &bad, &src] {
            thumbpipe::write_request(&mut asked, p, 128).unwrap();
        }
        let mut answers = Vec::new();
        serve(&mut Make::new(&decoders, false), Some(&mut cache), &asked[..], &mut answers)
            .unwrap();
        let mut r = std::io::Cursor::new(answers);
        let first = thumbpipe::read_reply(&mut r, 128).unwrap().expect("a thumbnail");
        assert_eq!((first.width, first.height, first.dims), (2, 1, Some((640, 320))));
        assert_eq!(first.pixels, [0xff00_00ff, 0xff00_ff00]);
        assert_eq!(thumbpipe::read_reply(&mut r, 128).unwrap(), None);
        assert_eq!(thumbpipe::read_reply(&mut r, 128).unwrap(), Some(first));
        assert_eq!(count.load(Ordering::SeqCst), 2, "the second ask is a cache hit");
    }

    #[test]
    fn a_named_pipe_is_not_opened() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("pipe.png");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(made.success());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(
                thumbnail(&mut Make::new(&Decoders::default_set(), false), 128, None, &fifo, &fs())
                    .is_none(),
            );
        });
        let answer = rx.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(answer, Ok(true), "no thumbnail, without waiting for a writer");
    }

    #[test]
    fn a_frame_past_128_device_px_reads_and_writes_the_large_entries() {
        let edge = |scale| edge_for(shellview::THUMB_INNER * scale);
        assert_eq!([edge(1), edge(2), edge(3)], [128, 256, 512]);
        let (dir, src, decoders, count, mut cache) = counted(b"FAKE picture");
        let held = |size: &str| {
            std::fs::read_dir(dir.path().join("cache").join(size)).map_or(0, |d| d.count())
        };
        let mut asked = Vec::new();
        thumbpipe::write_request(&mut asked, &src, 2 * shellview::THUMB_INNER).unwrap();
        let mut answers = Vec::new();
        serve(&mut Make::new(&decoders, false), Some(&mut cache), &asked[..], &mut answers)
            .unwrap();
        assert!(thumbpipe::read_reply(&mut &answers[..], 256).unwrap().is_some());
        assert_eq!((held("normal"), held("large")), (0, 1));
        thumbnail(&mut Make::new(&decoders, false), edge(2), Some(&mut cache), &src, &fs())
            .expect("cached");
        assert_eq!(count.load(Ordering::SeqCst), 1);
        thumbnail(&mut Make::new(&decoders, false), edge(1), Some(&mut cache), &src, &fs())
            .expect("decoded");
        assert_eq!(count.load(Ordering::SeqCst), 2);
        assert_eq!((held("normal"), held("large")), (1, 1));
    }

    /// A 1024x512 picture whose red climbs by one every four columns.
    struct Ramp;

    impl crate::decode::ImageDecoder for Ramp {
        fn probe(&self, bytes: &[u8]) -> bool {
            bytes.starts_with(b"RAMP")
        }
        fn decode(
            &self,
            _: &[u8],
            max: (u32, u32),
            _: crate::decode::Budget,
        ) -> Result<crate::decode::Decoded, crate::decode::Unread> {
            let (w, h) = reprisekit::raster::fit_size(1024, 512, max);
            let row = (0..w).map(|x| 0xff00_4080 | (x * 256 / w) << 16);
            let pixels = std::iter::repeat_n(row, h as usize).flatten().collect();
            Ok(crate::decode::Decoded {
                canvas: Canvas::from_pixels(w, h, pixels),
                width: 1024,
                height: 512,
                profile: Default::default(),
            })
        }
    }

    /// From a thumbnail fetched at `edge`, with the frame's device pixels.
    fn cell_at_scale_2(edge: u32) -> (Canvas, reprisekit::raster::Rect) {
        use reprisekit::controls::shellview::{Entry, Mode, ShellView};
        let dir = tempfile::tempdir().unwrap();
        let pic = dir.path().join("ramp.fake");
        std::fs::write(&pic, b"RAMP").unwrap();
        let mut decoders = Decoders::default_set();
        decoders.register(Box::new(Ramp));
        let Made { thumb, dims, .. } =
            thumbnail(&mut Make::new(&decoders, false), edge, None, &pic, &fs()).expect("decoded");
        let sv = ShellView {
            mode: Mode::Thumbnails,
            entries: vec![Entry {
                thumb: Some(shellview::fit_thumb(thumb, dims, shellview::THUMB_INNER, 2).into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let theme = reprisekit::theme::Theme::default();
        let text = reprisekit::text::TextRenderer::load(&theme.fonts);
        let r = reprisekit::raster::Rect::new(0, 0, 140, 150);
        let cm = reprisekit::metrics::ControlMetrics::CLASSIC;
        let lay = shellview::layout(&sv, r, &cm);
        let mut c = Canvas::with_scale(r.width as u32, r.height as u32, 2);
        let px = theme.fonts.size_px;
        shellview::draw(&mut c, &text, &theme.paint(), &sv, &lay, None, px);
        let ramp: Vec<(i32, i32)> = (0..c.pixels.len() as i32)
            .filter(|&i| c.pixels[i as usize] & 0xff00_ffff == 0xff00_4080)
            .map(|i| (i % 280, i / 280))
            .collect();
        let (x0, y0) =
            ramp.iter().fold((i32::MAX, i32::MAX), |m, &(x, y)| (m.0.min(x), m.1.min(y)));
        let (x1, y1) = ramp.iter().fold((0, 0), |m, &(x, y)| (m.0.max(x), m.1.max(y)));
        assert_eq!((x1 - x0 + 1, y1 - y0 + 1), (188, 94), "fitted inside the frame");
        let frame = reprisekit::raster::Rect::new(x0 - 2, y0 - 48, 192, 192);
        let at = |x: i32, y: i32| c.pixels[(y * 280 + x) as usize];
        let (border, inside) = (theme.colors.button_face.argb(), theme.colors.window.argb());
        for (x, y) in [(frame.x, frame.y), (frame.right() - 1, frame.bottom() - 1)] {
            assert_eq!(at(x, y), border, "the frame's 2 px border at {x},{y}");
        }
        assert_eq!(at(frame.x + 2, frame.y + 2), inside);
        assert_eq!(at(frame.x + 1, frame.y + 1), border);
        (c, frame)
    }

    #[test]
    fn a_thumbnail_cell_at_scale_2_draws_every_device_column_of_the_picture() {
        let shades = |edge| {
            let (c, frame) = cell_at_scale_2(edge);
            let y = frame.y + frame.height / 2;
            let row = &c.pixels[(y * 280 + frame.x + 2) as usize..][..188];
            let shades = 1 + row.windows(2).filter(|p| p[0] != p[1]).count();
            let hash = (frame.y..frame.bottom())
                .flat_map(|y| (frame.x..frame.right()).map(move |x| (x, y)))
                .fold(0xcbf2_9ce4_8422_2325u64, |h, (x, y)| {
                    (h ^ u64::from(c.pixels[(y * 280 + x) as usize])).wrapping_mul(0x0100_0000_01b3)
                });
            (shades, hash)
        };
        let (large, hash) = shades(edge_for(2 * shellview::THUMB_INNER));
        assert_eq!(large, 188, "one shade per device column");
        let file = reprisekit::crate_dir!().join("tests/pins/thumbnail_cell.txt");
        reprisekit::pins::check_file(&file, &[("scale 2".into(), hash)]);
        let (normal, _) = shades(128);
        assert_eq!(normal, 128, "a 128 px thumbnail stretched over 188 columns");
    }

    #[test]
    fn a_decoder_that_panics_marks_the_picture_failed() {
        let (_dir, src, decoders, count, mut cache) = counted(b"FAKE PANIC picture");
        for _ in 0..2 {
            let made =
                thumbnail(&mut Make::new(&decoders, false), 128, Some(&mut cache), &src, &fs());
            assert!(made.is_none());
        }
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_worker_decodes_nothing_once_its_sender_is_dropped() {
        let (_dir, src, decoders, count, _) = counted(b"FAKE picture");
        let (tx, rx) = channel();
        for scale in 1..=3 {
            tx.send(Request {
                path: src.clone(),
                held: None,
                generation: 0,
                scale,
                side: shellview::THUMB_INNER,
            })
            .unwrap();
        }
        drop(tx);
        let (done_tx, done) = channel();
        let shared = Shared::new(crate::waker());
        lock(&shared.pending).extend((1..=3).map(|s| (src.clone(), s, shellview::THUMB_INNER)));
        work(Arc::new(decoders), false, None, rx, done_tx, shared, fs());
        assert_eq!(count.load(Ordering::SeqCst), 0);
        assert!(done.try_recv().is_err());
    }

    #[test]
    fn a_closed_window_does_not_wait_for_the_picture_being_made() {
        struct Blocks(Sender<()>, Mutex<Receiver<()>>);
        impl crate::decode::ImageDecoder for Blocks {
            fn probe(&self, bytes: &[u8]) -> bool {
                bytes.starts_with(b"FAKE")
            }
            fn decode(
                &self,
                _: &[u8],
                _: (u32, u32),
                _: crate::decode::Budget,
            ) -> Result<crate::decode::Decoded, crate::decode::Unread> {
                self.0.send(()).unwrap();
                let _ = lock(&self.1).recv();
                Err(crate::decode::Unread::Unreadable)
            }
        }
        let minute = Duration::from_secs(60);
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.fake");
        std::fs::write(&src, b"FAKE picture").unwrap();
        let ((has, decoding), (end, ends)) = (channel(), channel());
        let mut decoders = Decoders::default_set();
        decoders.register(Box::new(Blocks(has, Mutex::new(ends))));
        let mut thumbs = Thumbs::new(Arc::new(decoders), None, false, crate::waker());
        thumbs.request(src, 0, 1);
        decoding.recv_timeout(minute).expect("the decoder has it");
        let (gone, dropped) = channel();
        std::thread::spawn(move || {
            drop(thumbs);
            gone.send(())
        });
        dropped.recv_timeout(minute).expect("gone while the decoder still blocks");
        drop(end);
    }

    #[test]
    fn the_worker_skips_a_queued_request_the_window_let_go() {
        let (dir, src, decoders, count, _) = counted(b"FAKE picture");
        let kept = dir.path().join("b.fake");
        std::fs::write(&kept, b"FAKE picture").unwrap();
        let shared = Shared::new(crate::waker());
        lock(&shared.pending).insert((kept.clone(), 1, shellview::THUMB_INNER));
        let (tx, rx) = channel();
        let (done_tx, done) = channel();
        let ours = shared.clone();
        let worker = std::thread::spawn(move || {
            work(Arc::new(decoders), false, None, rx, done_tx, ours, fs())
        });
        for path in [&src, &kept] {
            let req = Request {
                path: path.clone(),
                held: None,
                generation: 0,
                scale: 1,
                side: shellview::THUMB_INNER,
            };
            tx.send(req).unwrap();
        }
        let (_, made) = done.recv_timeout(Duration::from_secs(10)).expect("b answers");
        drop(tx);
        worker.join().unwrap();
        assert_eq!(made.path, kept);
        assert!(done.try_recv().is_err(), "a.fake is not made");
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_picture_that_failed_is_not_decoded_again_until_it_changes() {
        let (_dir, src, decoders, count, mut cache) = counted(b"FAKE BAD picture");
        assert!(
            thumbnail(&mut Make::new(&decoders, false), 128, Some(&mut cache), &src, &fs())
                .is_none()
        );
        assert!(
            thumbnail(&mut Make::new(&decoders, false), 128, Some(&mut cache), &src, &fs())
                .is_none()
        );
        assert_eq!(count.load(Ordering::SeqCst), 1);
        std::fs::write(&src, b"FAKE picture, saved again").unwrap();
        assert!(
            thumbnail(&mut Make::new(&decoders, false), 128, Some(&mut cache), &src, &fs())
                .is_some()
        );
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    /// A named pipe without a writer stands for a dead mount.
    #[test]
    fn a_read_that_hangs_is_given_up_and_bounded_per_mount() {
        const SHORT: Duration = Duration::from_millis(50);
        let dir = tempfile::tempdir().unwrap();
        let mounts: Vec<PathBuf> = (0..4).map(|i| dir.path().join(format!("dead{i}"))).collect();
        let live = dir.path().join("live/dunes.png");
        std::fs::create_dir(live.parent().unwrap()).unwrap();
        std::fs::write(&live, b"a picture").unwrap();
        for m in &mounts {
            std::fs::create_dir(m).unwrap();
            let fifo = m.join("hang.png");
            assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
            std::fs::write(m.join("there.png"), b"a picture").unwrap();
        }
        let fs = fs_within(SHORT);
        let free = Deadlines { stuck: fs.stuck.clone(), ..fs_within(WITHIN) };
        let read_on = |fs: &Deadlines, p: &std::path::Path| {
            let q = p.to_path_buf();
            fs.run(p, move || std::fs::read(q))
        };
        let read = |p: &std::path::Path| read_on(&fs, p);
        let read_free = |p: &std::path::Path| read_on(&free, p);
        let refused_at_once = |p: &std::path::Path, why: &str| {
            let asked = Instant::now();
            let refused = read(p).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::TimedOut, "{why}");
            assert!(budget_full(&refused), "{why}: refused untried");
            assert!(asked.elapsed() < SHORT, "{why}: refused at once");
        };
        let hang_all_of = |m: &PathBuf| {
            for _ in 0..MAX_STUCK_PER_MOUNT {
                let asked = Instant::now();
                let hung = read(&m.join("hang.png")).unwrap_err();
                assert_eq!(hung.kind(), io::ErrorKind::TimedOut);
                assert!(!budget_full(&hung), "a call that ran out of time");
                assert!(asked.elapsed() < SHORT * 20, "gave up after {:?}", asked.elapsed());
            }
        };
        hang_all_of(&mounts[0]);
        refused_at_once(&mounts[0].join("there.png"), "the dead mount");
        assert_eq!(read_free(&live).unwrap(), b"a picture", "another mount reads");
        assert_eq!(MAX_STUCK, MAX_STUCK_PER_MOUNT * mounts.len());
        for m in &mounts[1..] {
            hang_all_of(m);
        }
        refused_at_once(&live, "every mount once the process is full");

        until("the blocked reads return", || {
            for m in &mounts {
                // A read-write open of a pipe never blocks, and wakes the readers waiting on it.
                let _ = std::fs::OpenOptions::new().read(true).write(true).open(m.join("hang.png"));
            }
            lock(&fs.stuck.0).out.is_empty()
        });
        assert_eq!(read_free(&live).unwrap(), b"a picture", "reads run again");
        assert_eq!(read_free(&mounts[0].join("there.png")).unwrap(), b"a picture");
    }

    #[test]
    fn a_picture_given_up_on_keeps_its_icon_and_is_tried_again() {
        let (_dir, src, decoders, count, mut cache) = counted(b"FAKE picture");
        let fs = fs();
        let mount = src.parent().unwrap().to_path_buf();
        lock(&fs.stuck.0).out.insert(mount.clone(), MAX_STUCK_PER_MOUNT);
        assert!(
            thumbnail(&mut Make::new(&decoders, false), 128, Some(&mut cache), &src, &fs).is_none()
        );
        assert_eq!(count.load(Ordering::SeqCst), 0, "nothing decoded");
        lock(&fs.stuck.0).out.remove(&mount);
        assert!(
            thumbnail(&mut Make::new(&decoders, false), 128, Some(&mut cache), &src, &fs).is_some(),
            "not marked failed in the cache"
        );
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_picture_skipped_while_its_drive_hangs_comes_once_it_answers() {
        let (_dir, src, decoders, _, _) = counted(b"FAKE picture");
        let (fs, mount) = (fs(), src.parent().unwrap().to_path_buf());
        lock(&fs.stuck.0).out.insert(mount.clone(), MAX_STUCK_PER_MOUNT);
        let mut thumbs = Thumbs::over(Arc::new(decoders), None, false, crate::waker(), fs.clone());
        thumbs.request(src.clone(), 0, 1);
        until("the picture is skipped", || !lock(&fs.stuck.0).refused.is_empty());
        assert!(thumbs.asked(&src, 1) && !thumbs.take_let_go(), "not asked for meanwhile");
        drop(Slot { stuck: fs.stuck.clone(), mount });
        assert!(thumbs.take_let_go() && !thumbs.asked(&src, 1), "the window asks again");
        thumbs.request(src.clone(), 0, 1);
        until("the picture comes", || !thumbs.drain().is_empty());
    }

    #[test]
    fn a_file_read_too_late_is_let_go_once() {
        let shared = Shared::new(crate::waker());
        let path = PathBuf::from("/pics/a.png");
        let req = Request { path: path.clone(), held: None, generation: 0, scale: 1, side: 94 };
        let ((ended, ends), inner) = (channel(), again(&shared, &req));
        let told: Again = Arc::new(move |why| {
            inner(why);
            ended.send(()).unwrap();
        });
        let fs = Deadlines { again: Some(told), ..fs_within(Duration::from_millis(50)) };
        for (asked, why) in [(false, "the first time"), (true, "always slow")] {
            lock(&shared.pending).insert((path.clone(), 1, 94));
            let (end, held) = channel::<()>();
            let read = fs.run(&path, move || held.recv().map_err(io::Error::other));
            assert_eq!(read.unwrap_err().kind(), io::ErrorKind::TimedOut);
            assert!(!lock(&shared.pending).is_empty(), "{why}: kept while its read is out");
            end.send(()).unwrap();
            ends.recv_timeout(Duration::from_secs(60)).expect("the read's end is told");
            assert_eq!(!lock(&shared.pending).is_empty(), asked, "{why}");
        }
    }

    /// Its only thumbnailer is a script running `body` for `*.pdf` and `*.heic`; it logs to
    /// `dir/runs`.
    fn with_thumbnailer<'a>(decoders: &'a Decoders, dir: &std::path::Path, body: &str) -> Make<'a> {
        use std::os::unix::fs::PermissionsExt;
        let globs = "50:application/pdf:*.pdf\n50:image/heif:*.heic\n";
        std::fs::write(dir.join("globs2"), globs).unwrap();
        let script = dir.join("fake-thumbnailer");
        let runs = dir.join("runs");
        let text = format!("#!/bin/sh\necho >> '{}'\n{body}\n", runs.display());
        std::fs::write(&script, text).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let folder = dir.join("thumbnailers");
        std::fs::create_dir_all(&folder).unwrap();
        let entry = format!(
            "[Thumbnailer Entry]\nExec={} %i %o %s\nMimeType=application/pdf;image/heif;\n",
            script.display()
        );
        std::fs::write(folder.join("fake.thumbnailer"), entry).unwrap();
        let list = Arc::new(Thumbnailers::load(&[folder]));
        Make {
            decoders,
            globs: MimeGlobs::at(vec![dir.join("globs2")]),
            runner: Some(Runner::new(
                dir,
                Duration::from_secs(60),
                reprisefs::thumbnailers::Jail::Bare,
            )),
            helper: dir.join("no-helper"),
            installed: Some(Box::new(move || list.clone())),
            may_keep: reprisefs::thumbnails::may_keep,
        }
    }

    fn runs(dir: &std::path::Path) -> usize {
        std::fs::read_to_string(dir.join("runs")).map_or(0, |r| r.lines().count())
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        let mut wr = enc.write_header().unwrap();
        wr.write_image_data(&vec![0xff; (w * h * 4) as usize]).unwrap();
        wr.finish().unwrap();
        out
    }

    #[test]
    fn a_document_gets_its_thumbnailers_picture_fitted_and_cached() {
        let dir = tempfile::tempdir().unwrap();
        let page = dir.path().join("page.png");
        std::fs::write(&page, png(300, 150)).unwrap();
        let decoders = Decoders::default_set();
        let body = format!("cp '{}' \"$2\"", page.display());
        let mut make = with_thumbnailer(&decoders, dir.path(), &body);
        let doc = dir.path().join("report.pdf");
        std::fs::write(&doc, b"%PDF-1.7").unwrap();
        let mut cache = Thumbnails::at(dir.path().join("cache"), PROGRAM, 1 << 20);
        let made = thumbnail(&mut make, 128, Some(&mut cache), &doc, &fs()).expect("made");
        assert_eq!(made.thumb.device_size(), (128, 64));
        assert_eq!((made.dims, made.sized), ((128, 64), false));
        let meta = std::fs::metadata(&doc).unwrap();
        assert!(cache.get(&doc, &meta, 128).is_some(), "kept in the cache");
        let again = thumbnail(&mut make, 128, Some(&mut cache), &doc, &fs()).expect("cached");
        assert_eq!(again.thumb, made.thumb);
        assert_eq!(runs(dir.path()), 1, "the second ask is a cache hit");
    }

    #[test]
    fn the_helper_answers_a_document_without_a_picture_size() {
        let dir = tempfile::tempdir().unwrap();
        let page = dir.path().join("page.png");
        std::fs::write(&page, png(300, 150)).unwrap();
        let decoders = Decoders::default_set();
        let body = format!("cp '{}' \"$2\"", page.display());
        let mut make = with_thumbnailer(&decoders, dir.path(), &body);
        let doc = dir.path().join("report.pdf");
        std::fs::write(&doc, b"%PDF-1.7").unwrap();
        let mut asked = Vec::new();
        thumbpipe::write_request(&mut asked, &doc, 128).unwrap();
        let mut answers = Vec::new();
        serve(&mut make, None, &asked[..], &mut answers).unwrap();
        let t = thumbpipe::read_reply(&mut &answers[..], 128).unwrap().expect("a thumbnail");
        assert_eq!((t.width, t.height, t.dims), (128, 64, None));
    }

    /// The folder `trip` in `dir`, zipped.
    fn zip_trip(dir: &std::path::Path, name: &str, lock: &[&str]) -> PathBuf {
        let archive = dir.join(name);
        let made = std::process::Command::new("bsdtar")
            .arg("--format=zip")
            .args(lock)
            .arg("-cf")
            .arg(&archive)
            .arg("trip")
            .current_dir(dir)
            .status()
            .unwrap();
        assert!(made.success());
        archive
    }

    #[test]
    fn a_picture_in_a_zip_gets_its_thumbnail_and_one_too_large_or_misstated_none() {
        use reprisefs::archive::{Key, Listings};
        let locked = ["--options", "zip:encryption=zipcrypt", "--passphrase", "pw"];
        let dir = tempfile::tempdir().unwrap();
        let bytes = png(300, 150);
        std::fs::create_dir(dir.path().join("trip")).unwrap();
        std::fs::write(dir.path().join("trip/a.png"), &bytes).unwrap();
        let decoders = Decoders::default_set();
        let make = Make::new(&decoders, false);
        let listings = Listings::default();
        let of = |archive: &PathBuf, size| {
            let held = Held {
                archive: archive.clone(),
                entry: "trip/a.png".into(),
                listings: listings.clone(),
                size,
            };
            held_thumbnail(&make, 128, held, &fs(), &Mutex::default())
        };
        let size = bytes.len() as u64;
        let album = zip_trip(dir.path(), "album.zip", &[]);
        let made = of(&album, size).expect("made");
        assert_eq!(made.thumb.device_size(), (128, 64));
        assert_eq!((made.dims, made.sized), ((300, 150), true));
        for wrong in [0, size - 1, size + 1, HELD_MAX + 1] {
            assert!(of(&album, wrong).is_none(), "{wrong}");
        }
        let private = zip_trip(dir.path(), "private.zip", &locked);
        assert!(of(&private, size).is_none(), "no password typed yet");
        let key = Key::new(zeroize::Zeroizing::new("pw".into())).unwrap();
        listings.keep(listings.check_key(&private, key).unwrap().expect("opens"));
        assert!(of(&private, size).is_some());
    }

    #[test]
    fn a_file_that_may_not_be_kept_leaves_nothing_in_the_cache_folder() {
        let (dir, src, decoders, _, mut cache) = counted(b"FAKE picture");
        let doc = dir.path().join("report.pdf");
        std::fs::write(&doc, b"%PDF").unwrap();
        let broken = dir.path().join("broken.pdf");
        std::fs::write(&broken, b"%PDF").unwrap();
        let png_of = dir.path().join("page.png");
        std::fs::write(&png_of, png(300, 150)).unwrap();
        let body =
            format!("case \"$1\" in *broken*) exit 1;; esac\ncp '{}' \"$2\"", png_of.display());
        let mut make = with_thumbnailer(&decoders, dir.path(), &body);
        make.may_keep = |_, _, _| false;
        let ask = |make: &mut Make, cache: &mut Thumbnails, path: &PathBuf| {
            thumbnail(make, 128, Some(cache), path, &fs()).is_some()
        };
        assert!(ask(&mut make, &mut cache, &src), "a picture shows");
        assert!(ask(&mut make, &mut cache, &doc), "a document shows");
        assert!(!ask(&mut make, &mut cache, &broken));
        assert!(!dir.path().join("cache").exists());
        make.may_keep = |_, _, _| true;
        assert!(ask(&mut make, &mut cache, &src));
        assert!(dir.path().join("cache").exists());
    }

    #[test]
    fn a_failing_thumbnailer_is_not_run_again_until_the_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let decoders = Decoders::default_set();
        let mut make = with_thumbnailer(&decoders, dir.path(), "exit 1");
        let doc = dir.path().join("broken.pdf");
        std::fs::write(&doc, b"%PDF").unwrap();
        let mut cache = Thumbnails::at(dir.path().join("cache"), PROGRAM, 1 << 20);
        assert!(thumbnail(&mut make, 128, Some(&mut cache), &doc, &fs()).is_none());
        assert!(thumbnail(&mut make, 128, Some(&mut cache), &doc, &fs()).is_none());
        assert_eq!(runs(dir.path()), 1);
        std::fs::write(&doc, b"%PDF, saved again").unwrap();
        assert!(thumbnail(&mut make, 128, Some(&mut cache), &doc, &fs()).is_none());
        assert_eq!(runs(dir.path()), 2);
    }

    #[test]
    fn a_picture_nothing_could_read_is_tried_again_once_a_thumbnailer_takes_it() {
        let dir = tempfile::tempdir().unwrap();
        let page = dir.path().join("page.png");
        std::fs::write(&page, png(300, 150)).unwrap();
        let decoders = Decoders::default_set();
        let body = format!("cp '{}' \"$2\"", page.display());
        let mut make = with_thumbnailer(&decoders, dir.path(), &body);
        let installed = make.installed.take();
        let photo = dir.path().join("a.heic");
        std::fs::write(&photo, b"a picture of a kind no decoder here reads").unwrap();
        let mut cache = Thumbnails::at(dir.path().join("cache"), PROGRAM, 1 << 20);
        assert!(thumbnail(&mut make, 128, Some(&mut cache), &photo, &fs()).is_none());
        let meta = std::fs::metadata(&photo).unwrap();
        assert!(cache.failed(&photo, &meta, false), "not read again meanwhile");
        make.installed = installed;
        let made = thumbnail(&mut make, 128, Some(&mut cache), &photo, &fs()).expect("made");
        assert_eq!(made.thumb.device_size(), (128, 64));
    }

    #[test]
    fn a_file_whose_read_fails_is_not_marked_failed() {
        let dir = tempfile::tempdir().unwrap();
        let decoders = Decoders::default_set();
        let mut make = Make::new(&decoders, false);
        make.may_keep = |_, _, _| true;
        // Opens as a regular file, and its first page reads as EIO.
        let mem = std::path::Path::new("/proc/self/mem");
        let mut cache = Thumbnails::at(dir.path().join("cache"), PROGRAM, 1 << 20);
        assert!(thumbnail(&mut make, 128, Some(&mut cache), mem, &fs()).is_none());
        assert!(!cache.failed(mem, &std::fs::metadata(mem).unwrap(), false));
    }

    #[test]
    fn a_thumbnailer_stopped_at_the_deadline_is_tried_again_on_the_next_ask() {
        let dir = tempfile::tempdir().unwrap();
        let decoders = Decoders::default_set();
        let mut make = with_thumbnailer(&decoders, dir.path(), "exec sleep 5");
        make.runner.as_mut().unwrap().deadline = Duration::from_millis(300);
        let doc = dir.path().join("film.pdf");
        std::fs::write(&doc, b"%PDF").unwrap();
        let mut cache = Thumbnails::at(dir.path().join("cache"), PROGRAM, 1 << 20);
        let ask = |make: &mut Make, cache: &mut Thumbnails| {
            // The runs file is written once the script starts, which idle priority can delay.
            let before = runs(dir.path());
            let end = Instant::now() + Duration::from_secs(20);
            while runs(dir.path()) == before && Instant::now() < end {
                assert!(thumbnail(make, 128, Some(cache), &doc, &fs()).is_none());
            }
        };
        ask(&mut make, &mut cache);
        assert!(!cache.failed(&doc, &std::fs::metadata(&doc).unwrap(), false));
        ask(&mut make, &mut cache);
        assert!(runs(dir.path()) >= 2, "asked again, it runs again");
    }

    #[test]
    fn with_thumbnailers_off_a_document_is_neither_run_nor_read_nor_marked_failed() {
        let dir = tempfile::tempdir().unwrap();
        let decoders = Decoders::default_set();
        let mut make = with_thumbnailer(&decoders, dir.path(), "exit 1");
        make.installed = None;
        let doc = dir.path().join("report.pdf");
        std::fs::write(&doc, b"%PDF").unwrap();
        let mut cache = Thumbnails::at(dir.path().join("cache"), PROGRAM, 1 << 20);
        assert!(thumbnail(&mut make, 128, Some(&mut cache), &doc, &fs()).is_none());
        assert_eq!(runs(dir.path()), 0);
        assert!(!cache.failed(&doc, &std::fs::metadata(&doc).unwrap(), false));
    }

    /// [`with_thumbnailer`] whose [`DECODE_FLAG`] helper is a script counting its runs in
    /// `dir/jxl-runs`, beside a decoder that counts every in-process JPEG XL decode.
    fn with_jxl_helper<'a>(
        decoders: &'a mut Decoders,
        dir: &std::path::Path,
        body: &str,
    ) -> (Make<'a>, Arc<std::sync::atomic::AtomicUsize>) {
        use std::os::unix::fs::PermissionsExt;
        struct InProcess(Arc<std::sync::atomic::AtomicUsize>);
        impl crate::decode::ImageDecoder for InProcess {
            fn probe(&self, bytes: &[u8]) -> bool {
                crate::decode::is_jxl(bytes)
            }
            fn decode(
                &self,
                _: &[u8],
                _: (u32, u32),
                _: crate::decode::Budget,
            ) -> Result<crate::decode::Decoded, crate::decode::Unread> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Err(crate::decode::Unread::Unreadable)
            }
        }
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        decoders.register(Box::new(InProcess(count.clone())));
        let helper = dir.join("fake-helper");
        let runs = dir.join("jxl-runs");
        let text = format!("#!/bin/sh\necho \"$@\" >> '{}'\n{body}\n", runs.display());
        std::fs::write(&helper, text).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut make = with_thumbnailer(decoders, dir, "exit 1");
        make.helper = helper;
        (make, count)
    }

    fn jxl_runs(dir: &std::path::Path) -> Vec<String> {
        let runs = std::fs::read_to_string(dir.join("jxl-runs")).unwrap_or_default();
        runs.lines().map(str::to_string).collect()
    }

    #[test]
    fn a_closed_window_leaves_no_picture_out_of_a_zip_unpacked() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("trip")).unwrap();
        std::fs::write(dir.path().join("trip/a.jxl"), JXL_BYTES).unwrap();
        let held = Held {
            archive: zip_trip(dir.path(), "album.zip", &[]),
            entry: "trip/a.jxl".into(),
            listings: Default::default(),
            size: JXL_BYTES.len() as u64,
        };
        let go = dir.path().join("go");
        let mut decoders = Decoders::default_set();
        let body = format!("while [ ! -e '{}' ]; do sleep 0.01; done; exit 1", go.display());
        let (make, _) = with_jxl_helper(&mut decoders, dir.path(), &body);
        let (_tx, thumbs) = stub();
        let shared = thumbs.shared.clone();
        std::thread::scope(|s| {
            let (h, shared) = (held.clone(), &shared);
            let worker = s.spawn(move || {
                held_thumbnail(&make, 128, h, &fs(), &shared.closed);
                make
            });
            until("the helper runs", || !jxl_runs(dir.path()).is_empty());
            std::fs::write(&go, b"").unwrap();
            drop(thumbs);
            let left = std::fs::read_dir(dir.path()).unwrap().flatten();
            let left: Vec<_> = (left.map(|e| e.file_name().into_string().unwrap()))
                .filter(|n| n.starts_with("reprise-thumbnailer-") && !n.ends_with(".lock"))
                .collect();
            assert!(left.is_empty(), "{left:?}");
            let make = worker.join().unwrap();
            assert!(held_thumbnail(&make, 128, held, &fs(), &shared.closed).is_none());
        });
        assert_eq!(jxl_runs(dir.path()).len(), 1, "none is unpacked once the window is gone");
    }

    /// Signatures and nothing a decoder could read.
    const JXL_BYTES: &[u8] = &[0xff, 0x0a, 0, 0];
    const AVIF_BYTES: &[u8] = b"\0\0\0\x14ftypavif\0\0\0\0avif\0\0\0\x08mdat";

    #[test]
    fn a_png_past_the_file_limit_is_read_as_it_decodes() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big.png");
        image::RgbImage::new(300, 200).save(&big).unwrap();
        let file = std::fs::File::options().write(true).open(&big).unwrap();
        file.set_len(crate::decode::Budget::THUMBNAIL.file + 1).unwrap();
        let decoders = Decoders::default_set();
        let mut make = Make { runner: None, ..Make::new(&decoders, false) };
        let made = thumbnail(&mut make, 96, None, &big, &fs()).expect("made");
        assert_eq!((made.thumb.device_size(), made.dims), ((96, 64), (300, 200)));
        assert!(decoders.decode_file(&big, (96, 96)).is_some());
    }

    #[test]
    fn a_jpeg_xl_is_decoded_by_the_jailed_helper_and_cached_with_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let sized = dir.path().join("sized.png");
        let px = vec![0xff; 64 * 48 * 4];
        let thumb = Rgba { width: 64, height: 48, pixels: &px };
        let text = [
            ("Thumb::Image::Width", "800".to_string()),
            ("Thumb::Image::Height", "600".to_string()),
        ];
        std::fs::write(&sized, reprisefs::thumbnails::encode(&thumb, &text).unwrap()).unwrap();
        let mut decoders = Decoders::default_set();
        let body = format!("cp '{}' \"$5\"", sized.display());
        let (mut make, in_process) = with_jxl_helper(&mut decoders, dir.path(), &body);
        make.installed = None;
        // A JPEG XL is told by its first bytes, whatever its name and size.
        let photo = dir.path().join("photo.png");
        std::fs::write(&photo, JXL_BYTES).unwrap();
        let file = std::fs::File::options().write(true).open(&photo).unwrap();
        file.set_len(crate::decode::Budget::THUMBNAIL.file + 1).unwrap();
        let mut cache = Thumbnails::at(dir.path().join("cache"), PROGRAM, 1 << 20);
        let made = thumbnail(&mut make, 128, Some(&mut cache), &photo, &fs()).expect("made");
        assert_eq!(made.thumb.device_size(), (64, 48));
        assert_eq!((made.dims, made.sized), ((800, 600), true));
        let again = thumbnail(&mut make, 128, Some(&mut cache), &photo, &fs()).expect("cached");
        assert_eq!(again.dims, (800, 600));
        let want = format!(" 128 {} ", photo.display());
        let runs = jxl_runs(dir.path());
        assert_eq!(runs.len(), 1, "the second ask is a cache hit");
        assert!(runs[0].starts_with(DECODE_FLAG), "{runs:?}");
        assert!(runs[0].contains(&want), "{runs:?} runs {want}OUTPUT");
        assert_eq!(in_process.load(Ordering::SeqCst), 0, "no in-process decode");
    }

    #[test]
    fn a_jpeg_xl_the_helper_cannot_read_is_marked_failed_unless_the_helper_did_not_start() {
        for (helper, failed) in [("exit 1", true), ("exit 127", false)] {
            let dir = tempfile::tempdir().unwrap();
            let mut decoders = Decoders::default_set();
            let (mut make, in_process) = with_jxl_helper(&mut decoders, dir.path(), helper);
            let photo = dir.path().join("photo.jxl");
            std::fs::write(&photo, JXL_BYTES).unwrap();
            let mut cache = Thumbnails::at(dir.path().join("cache"), PROGRAM, 1 << 20);
            assert!(thumbnail(&mut make, 128, Some(&mut cache), &photo, &fs()).is_none());
            let meta = std::fs::metadata(&photo).unwrap();
            assert_eq!(cache.failed(&photo, &meta, false), failed, "{helper}");
            assert_eq!((jxl_runs(dir.path()).len(), in_process.load(Ordering::SeqCst)), (1, 0));
        }
    }

    #[test]
    fn without_a_jail_a_jpeg_xl_keeps_its_icon_and_is_not_marked_failed() {
        let dir = tempfile::tempdir().unwrap();
        let mut decoders = Decoders::default_set();
        let (mut make, in_process) = with_jxl_helper(&mut decoders, dir.path(), "exit 1");
        let photo = dir.path().join("photo.jxl");
        std::fs::write(&photo, JXL_BYTES).unwrap();
        let meta = std::fs::metadata(&photo).unwrap();
        let mut cache = Thumbnails::at(dir.path().join("cache"), PROGRAM, 1 << 20);
        let refused = PathBuf::from("/bin/false");
        let jails = [
            None,
            Some(reprisefs::thumbnailers::Jail::Bwrap {
                bwrap: refused.clone(),
                systemd_run: refused,
            }),
        ];
        for jail in jails {
            make.runner = jail.map(|j| Runner::new(dir.path(), Duration::from_secs(60), j));
            assert!(thumbnail(&mut make, 128, Some(&mut cache), &photo, &fs()).is_none());
            assert!(!cache.failed(&photo, &meta, false), "not marked failed");
        }
        assert_eq!((jxl_runs(dir.path()).len(), in_process.load(Ordering::SeqCst)), (0, 0));
    }

    #[test]
    fn the_jpeg_xl_helper_writes_the_fitted_picture_with_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.jxl");
        std::fs::write(&src, JXL_BYTES).unwrap();
        let picture = r"printf '\000\050\000\000\000\036\000\000\000'; head -c 4800 /dev/zero";
        let decoder = crate::decode::helper::tests::fake_at(dir.path(), picture);
        let out = dir.path().join("out.png");
        let args = [
            decoder.into_os_string(),
            "20".into(),
            src.clone().into_os_string(),
            out.clone().into_os_string(),
        ];
        serve_decode(&args).expect("a thumbnail");
        let png = std::fs::read(&out).unwrap();
        let c = reprisekit::icontheme::png_to_canvas(&png, 4096).unwrap();
        assert_eq!(c.device_size(), (20, 15));
        assert_eq!(reprisefs::thumbnails::image_dims(&png), Some((40, 30)));
        let broken = crate::decode::helper::tests::fake_at(dir.path(), r"printf '\002cut short'");
        let args =
            [broken.into_os_string(), "20".into(), src.into_os_string(), out.into_os_string()];
        assert!(serve_decode(&args).is_err());
    }

    #[test]
    fn an_apps_jpeg_xl_or_avif_decodes_only_by_the_jailed_helper_and_none_without_a_jail() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let wide = dir.path().join("wide.png");
        std::fs::write(&wide, png(300, 150)).unwrap();
        let helper = dir.path().join("fake-helper");
        let runs = dir.path().join("jxl-runs");
        let script = format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\ncp '{}' \"$5\"\n",
            runs.display(),
            wide.display()
        );
        std::fs::write(&helper, script).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let runner =
            Runner::new(dir.path(), Duration::from_secs(60), reprisefs::thumbnailers::Jail::Bare);
        for (n, bytes) in [JXL_BYTES, AVIF_BYTES].into_iter().enumerate() {
            let photo = dir.path().join(format!("photo{n}"));
            std::fs::write(&photo, bytes).unwrap();
            let c = picture_in(Some(&runner), &helper, &photo, (60, 60)).expect("the helper's");
            assert_eq!((c.width, c.height), (60, 30));
            let asked = std::fs::read_to_string(&runs).unwrap();
            let asked = asked.lines().last().unwrap();
            assert!(asked.starts_with(DECODE_FLAG), "{asked}");
            assert!(asked.contains(" 60 "), "{asked}");
            assert!(picture_in(None, &helper, &photo, (60, 60)).is_none());
        }
        let c = picture_in(None, &helper, &wide, (60, 60)).expect("decoded here");
        assert_eq!((c.width, c.height), (60, 30));
        assert_eq!(std::fs::read_to_string(&runs).unwrap().lines().count(), 2);
    }
}
