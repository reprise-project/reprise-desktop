//! What Space's preview window and the preview pane read with: a thread of its own taking one file at
//! a time, so a read that hangs never holds the listing threads the window navigates with.
//!
//! Every route opens the file (`open_regular`, which refuses anything but a regular file) and reads
//! up to its byte cap in one call, inside [`repriseapp::thumbs::named_read`]'s deadline; a
//! compressed folder's entry does so on its archive ([`reprisefs::archive::read_head`]). A PNG past
//! the cap decodes as it is read, inside a deadline of its own. Everything after works from those
//! bytes: a font's sampler and a picture helper never get the path on the mount.

use crate::preview::{self, Loaded};
use repriseapp::Waker;
use repriseapp::decode::{Budget, png_fitted};
use reprisekit::controls::filepreview::{self, Route, SNIFF_BYTES, TEXT_BYTES};
use reprisekit::raster::Canvas;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// A file as a preview tells it apart: its path, size, time and
/// [`changed`](reprisefs::listing::Item::changed), so a changed file is read again.
pub(crate) type Key = (PathBuf, u64, Option<i64>, Option<(i64, i64)>);

const THUMBNAIL: Budget = Budget::THUMBNAIL;

/// A font file larger than this has no preview.
const FONT_BYTES: u64 = 128 << 20;

/// What a reader is asked: a file, how to read it, and the device px and scale a picture fits.
pub(crate) struct Request {
    pub key: Key,
    pub route: Route,
    pub max: (u32, u32),
    pub scale: i32,
    pub entry: Option<Held>,
}

#[derive(Clone)]
pub(crate) struct Held {
    pub archive: PathBuf,
    pub entry: PathBuf,
    /// The window's, for the password of an encrypted zip.
    pub archives: reprisefs::archive::Listings,
}

pub(crate) type Fetched = (std::fs::Metadata, Vec<u8>);
/// The file at a path opened and read up to a cap.
pub(crate) type Fetch = Arc<dyn Fn(&Path, u64) -> io::Result<Fetched> + Send + Sync>;
/// An entry's bytes up to a cap, given up at the deadline.
pub(crate) type FetchHeld = Arc<dyn Fn(&Held, u64, Instant) -> io::Result<Vec<u8>> + Send + Sync>;
/// What a call under the guard reads: a file's metadata (none for an entry) and its bytes.
pub(crate) type Got = (Option<std::fs::Metadata>, Vec<u8>);
pub(crate) type Call = Box<dyn FnOnce() -> io::Result<Got> + Send>;
pub(crate) type Guard = Arc<dyn Fn(&Path, Call) -> io::Result<Got> + Send + Sync>;
/// A font file's sample, or a picture a helper decodes, from the file's bytes, fitted inside device
/// px at a scale.
pub(crate) type FromBytes = Arc<dyn Fn(&[u8], (u32, u32), i32) -> Option<Canvas> + Send + Sync>;

#[derive(Clone)]
pub(crate) struct Parts {
    pub fetch: Fetch,
    pub fetch_held: FetchHeld,
    pub guard: Guard,
    pub sample: FromBytes,
    pub helper_picture: FromBytes,
    /// Whether a file with no preview of its own falls back to the thumbnail cache.
    pub cache: bool,
}

impl Parts {
    pub(crate) fn installed() -> Parts {
        Parts {
            fetch: Arc::new(|path, cap| {
                let f = reprisefs::ops::open_regular(path)?;
                let meta = f.metadata()?;
                let mut bytes = Vec::new();
                f.take(cap).read_to_end(&mut bytes)?;
                Ok((meta, bytes))
            }),
            fetch_held: Arc::new(|held, cap, end| {
                let key = held.archives.key(&held.archive);
                let archive = (held.archive.as_path(), key.as_ref());
                reprisefs::archive::read_head(archive, &held.entry, cap, end)
                    .map_err(io::Error::other)
            }),
            guard: Arc::new(repriseapp::thumbs::named_read),
            sample: Arc::new(|bytes, max, scale| {
                preview::Jailed::installed().sample_of(bytes, max, scale)
            }),
            helper_picture: Arc::new(|bytes, max, scale| {
                let j = preview::Jailed::installed();
                repriseapp::thumbs::picture_of(j.runner.as_ref(), &j.exe, bytes, max)
                    .map(|c| c.at_scale(scale))
            }),
            cache: true,
        }
    }

    /// A test reading a small file has no deadline a loaded run could make it miss.
    #[cfg(test)]
    pub(crate) fn unhurried() -> Parts {
        Parts { guard: Arc::new(|_, call| call()), ..Parts::installed() }
    }

    /// Every fetch waits until `gate`'s write lock drops.
    #[cfg(test)]
    pub(crate) fn held_by(self, gate: &Arc<std::sync::RwLock<()>>) -> Parts {
        let (real, gate) = (self.fetch.clone(), gate.clone());
        let fetch: Fetch = Arc::new(move |p, cap| {
            drop(gate.read());
            real(p, cap)
        });
        Parts { fetch, ..self }
    }
}

pub(crate) struct Reader {
    ask: Sender<Request>,
    answers: Receiver<(Key, Loaded)>,
}

impl Reader {
    /// The thread wakes the window with each answer and ends with the reader. A route that panics
    /// answers with no preview.
    pub(crate) fn spawn(parts: Parts, wake: Waker) -> Reader {
        let (ask, asked) = channel::<Request>();
        let (tell, answers) = channel();
        reprisebus::thread::start("preview-pane", move || {
            for req in asked {
                let read =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(&parts, &req)));
                let loaded = read.unwrap_or(Loaded::Nothing);
                if tell.send((req.key, loaded)).is_err() {
                    break;
                }
                wake.wake();
            }
        });
        Reader { ask, answers }
    }

    /// False when the thread is gone.
    pub(crate) fn ask(&self, req: Request) -> bool {
        self.ask.send(req).is_ok()
    }
}

/// A preview's reader with the one read it has out. A file wanted meanwhile only takes the place of
/// the one wanted before, and its read starts once the one out answers.
pub(crate) struct Reads {
    reader: Reader,
    out: Option<Key>,
    next: Option<Request>,
    /// The file it shows, or is waiting to show.
    shown: Option<Key>,
    #[cfg(test)]
    pub started: usize,
}

impl Reads {
    pub(crate) fn new(wake: Waker) -> Reads {
        #[cfg(test)]
        let parts = Parts::unhurried();
        #[cfg(not(test))]
        let parts = Parts::installed();
        Reads::with_parts(parts, wake)
    }

    pub(crate) fn with_parts(parts: Parts, wake: Waker) -> Reads {
        Reads {
            reader: Reader::spawn(parts, wake),
            out: None,
            next: None,
            shown: None,
            #[cfg(test)]
            started: 0,
        }
    }

    pub(crate) fn shows(&self, key: &Key) -> bool {
        self.shown.as_ref() == Some(key)
    }

    pub(crate) fn busy(&self) -> bool {
        self.out.is_some()
    }

    pub(crate) fn want(&mut self, req: Request) {
        self.shown = Some(req.key.clone());
        match &self.out {
            Some(out) => self.next = (*out != req.key).then_some(req),
            None => self.ask(req),
        }
    }

    /// The answer of a read out is dropped.
    pub(crate) fn want_none(&mut self) {
        (self.shown, self.next) = (None, None);
    }

    fn ask(&mut self, req: Request) {
        let key = req.key.clone();
        #[cfg(test)]
        {
            self.started += 1;
        }
        self.out = self.reader.ask(req).then_some(key);
    }

    /// What the wanted file's read made of it, once it answered.
    pub(crate) fn take(&mut self) -> Option<Loaded> {
        let answer = self.reader.answers.try_recv().ok()?;
        self.answered(answer)
    }

    /// [`Reads::take`], waiting up to `wait` for a read of the wanted file.
    pub(crate) fn wait(&mut self, wait: Duration) -> Option<Loaded> {
        if self.out != self.shown {
            return None;
        }
        let answer = self.reader.answers.recv_timeout(wait).ok()?;
        self.answered(answer)
    }

    fn answered(&mut self, (key, loaded): (Key, Loaded)) -> Option<Loaded> {
        self.out = None;
        if let Some(next) = self.next.take() {
            self.ask(next);
        }
        self.shows(&key).then_some(loaded)
    }
}

pub(crate) fn read(parts: &Parts, req: &Request) -> Loaded {
    let path = &req.key.0;
    let opens = req.entry.as_ref().map_or(path, |h| &h.archive);
    let large = req.entry.is_none() && req.key.1 > THUMBNAIL.file;
    let cap = match req.route {
        Route::Text | Route::Svg | Route::Other => TEXT_BYTES as u64,
        Route::Picture if large => 0,
        Route::Picture => THUMBNAIL.file,
        Route::Font => FONT_BYTES,
    };
    let call: Call = match &req.entry {
        None => {
            let (fetch, p) = (parts.fetch.clone(), path.clone());
            Box::new(move || fetch(&p, cap).map(|(meta, bytes)| (Some(meta), bytes)))
        }
        Some(held) => {
            let (fetch, held) = (parts.fetch_held.clone(), held.clone());
            // The guard's own deadline starts now, so bsdtar stops when the guard gives up.
            let end = Instant::now() + repriseapp::thumbs::WITHIN;
            Box::new(move || fetch(&held, cap, end).map(|bytes| (None, bytes)))
        }
    };
    let Ok((meta, bytes)) = (parts.guard)(opens, call) else {
        return Loaded::Nothing;
    };
    let whole = meta.as_ref().map_or(req.key.1, |m| m.len()) <= cap;
    let found = match req.route {
        Route::Text | Route::Other => text(&bytes, req.route).map(Loaded::Text),
        Route::Picture if large => large_png(parts, req).map(Loaded::Picture),
        Route::Picture if whole => picture(parts, &bytes, req).map(Loaded::Picture),
        Route::Font if whole => (parts.sample)(&bytes, req.max, req.scale).map(Loaded::Picture),
        Route::Picture | Route::Font | Route::Svg => None,
    };
    found
        .or_else(|| {
            let cache = repriseapp::thumbs::cache_for(repriseconf::current().thumbnail_cache);
            let (cache, meta) = (cache.filter(|_| parts.cache)?, meta.as_ref()?);
            preview::cached(path, meta, &cache, req.max, req.scale).map(Loaded::Picture)
        })
        .or_else(|| text(&bytes, req.route).filter(|_| req.route == Route::Svg).map(Loaded::Text))
        .unwrap_or(Loaded::Nothing)
}

fn text(bytes: &[u8], route: Route) -> Option<String> {
    let head = &bytes[..bytes.len().min(SNIFF_BYTES)];
    let shows = filepreview::looks_text(head) && !(route == Route::Other && head.is_empty());
    shows.then(|| filepreview::text_of(bytes))
}

/// Read as it decodes, under the guard too.
fn large_png(parts: &Parts, req: &Request) -> Option<Canvas> {
    let (path, max) = (req.key.0.clone(), req.max);
    let (tell, told) = channel();
    let call: Call = Box::new(move || {
        let file = io::BufReader::new(reprisefs::ops::open_regular(&path)?);
        let _ = tell.send(png_fitted(file, max, THUMBNAIL.pixels));
        Ok((None, Vec::new()))
    });
    (parts.guard)(&req.key.0, call).ok()?;
    Some(told.recv().ok()??.canvas.at_scale(req.scale))
}

/// A picture decoded here, or by the helper for a format of its own.
fn picture(parts: &Parts, bytes: &[u8], req: &Request) -> Option<Canvas> {
    if repriseapp::decode::helper_format(bytes).is_none() {
        let d = repriseapp::decode::Decoders::built_in().decode(bytes, req.max, THUMBNAIL);
        return d.ok().map(|d| d.canvas.at_scale(req.scale));
    }
    (parts.helper_picture)(bytes, req.max, req.scale)
}

#[cfg(test)]
#[path = "panereader_tests.rs"]
mod tests;
