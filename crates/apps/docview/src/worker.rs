//! The thread that owns the renderer: it opens the file the viewer names, then draws the
//! pictures and reads the pages' text the viewer wants, most wanted first. A file that fails to
//! open leaves the document before it to draw. The viewer replaces the whole list as the view
//! moves, so a picture scrolled past before its turn is never drawn. A renderer that is lost
//! (crashed, killed at its deadline, broke the protocol) fails the picture it was drawing and
//! is started again from the file's bytes and password for the next one. One lost for a cause
//! that is not the page's ([`PageError::Spent`]) is started again for the same picture, once.
//!
//! A picture in flight that the viewer stops wanting (the view moved past it, or another file
//! opens) is abandoned at once: its renderer is killed and the next picture starts a fresh one,
//! rather than the viewer waiting up to the page deadline behind a slow page.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use repriseapp::Poster;

use crate::client::{Deadlines, OpenError, PageError, Program, Session};
use crate::proto::{Ask, Glyph, Opened, Password};
use crate::render::{Args, Limits};

/// The longest file opened.
pub const MAX_FILE: u64 = 1 << 30;
/// The renderer's CPU time over its life; past it, it is started again.
const CPU_SECONDS: u64 = 3600;

/// What the viewer wants of the renderer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Job {
    Draw(Ask),
    /// A page's text.
    Text(u32),
}

/// A job's answer.
#[derive(Debug)]
pub enum Got {
    Pixels(Vec<u32>),
    Glyphs(Vec<Glyph>),
}

/// A job the viewer wants, and what it calls it.
#[derive(Clone, Debug, PartialEq)]
pub struct Want<K> {
    pub key: K,
    pub job: Job,
}

pub enum Msg<K> {
    Opened {
        generation: u64,
        doc: Result<Opened, OpenError>,
        bytes: Option<Arc<Vec<u8>>>,
    },
    Drawn {
        generation: u64,
        /// Counts the pictures posted, so the viewer can say which it has taken in.
        seq: u64,
        key: K,
        got: Result<Got, PageError>,
    },
}

struct State<K> {
    open: Option<(u64, PathBuf, Password)>,
    generation: u64,
    /// The last open whose document took the renderer over from the one before.
    committed: u64,
    /// The last such open the viewer shows ([`Worker::took`]).
    taken: u64,
    /// An open is under way.
    opening: bool,
    wants: Vec<Want<K>>,
    /// The picture being drawn, and those posted since the viewer last took its pictures in:
    /// a list made before it saw them may still want them.
    drawing: Option<K>,
    /// Set to abandon the picture being drawn or the open under way.
    stop: Arc<AtomicBool>,
    posted: Vec<(u64, K)>,
    seq: u64,
    quit: bool,
}

/// The viewer's handle on the thread; dropping it ends the thread and its renderer.
pub struct Worker<K> {
    shared: Arc<(Mutex<State<K>>, Condvar)>,
}

impl<K: Clone + PartialEq + Send + 'static> Worker<K> {
    pub fn spawn(program: Program, deadlines: Deadlines, post: Poster<Msg<K>>) -> Worker<K> {
        let shared = Arc::new((
            Mutex::new(State {
                open: None,
                generation: 0,
                committed: 0,
                taken: 0,
                opening: false,
                wants: Vec::new(),
                drawing: None,
                stop: Arc::new(AtomicBool::new(false)),
                posted: Vec::new(),
                seq: 0,
                quit: false,
            }),
            Condvar::new(),
        ));
        let theirs = shared.clone();
        std::thread::Builder::new()
            .name("docview-render".into())
            .spawn(move || work(&theirs, &Renderer { program, deadlines }, &post))
            .expect("spawn the render thread");
        Worker { shared }
    }

    /// Opens `path`, which has no password, as document `generation`, dropping every want of the
    /// one before.
    pub fn open(&self, generation: u64, path: PathBuf) {
        self.open_with(generation, path, Password::default());
    }

    /// [`Worker::open`] with the document's `password`.
    pub fn open_with(&self, generation: u64, path: PathBuf, password: Password) {
        self.update(|s| {
            s.open = Some((generation, path, password));
            s.generation = generation;
            s.wants.clear();
            let busy = s.drawing.is_some() || s.opening;
            s.stop.store(busy, Ordering::Relaxed);
        });
    }

    /// The viewer shows the document open `generation` gave. Until it does, a later open that
    /// fails or is given up goes back to the document before that one.
    pub fn took(&self, generation: u64) {
        self.update(|s| s.taken = generation);
    }

    /// Gives up an open under way: the document open before it goes on as `generation`. False,
    /// with nothing given up, when the open has its document already and its [`Msg::Opened`] is
    /// on the way.
    pub fn stay(&self, generation: u64) -> bool {
        let mut stays = true;
        self.update(|s| {
            stays = s.committed != s.generation;
            if stays {
                s.open = None;
                s.generation = generation;
                if s.opening {
                    s.stop.store(true, Ordering::Relaxed);
                }
            }
        });
        stays
    }

    /// The pictures wanted now, most wanted first, in place of the last list; `seen` is the
    /// last [`Msg::Drawn`] `seq` the viewer took in.
    pub fn want(&self, mut wants: Vec<Want<K>>, seen: u64) {
        self.update(|s| {
            s.posted.retain(|(seq, _)| *seq > seen);
            if let Some(d) = &s.drawing
                && !wants.iter().any(|w| w.key == *d)
            {
                s.stop.store(true, Ordering::Relaxed);
            }
            // A stopped picture is dropped, so once a stop is set the key being drawn stays
            // wanted and is drawn again after it.
            let stopping = s.stop.load(Ordering::Relaxed);
            wants.retain(|w| {
                (stopping || s.drawing.as_ref() != Some(&w.key))
                    && !s.posted.iter().any(|(_, k)| *k == w.key)
            });
            s.wants = wants;
        });
    }

    fn update(&self, f: impl FnOnce(&mut State<K>)) {
        let (lock, wake) = &*self.shared;
        if let Ok(mut s) = lock.lock() {
            f(&mut s);
            wake.notify_one();
        }
    }
}

impl<K> Drop for Worker<K> {
    fn drop(&mut self) {
        let (lock, wake) = &*self.shared;
        if let Ok(mut s) = lock.lock() {
            s.quit = true;
            s.stop.store(true, Ordering::Relaxed);
            wake.notify_one();
        }
    }
}

enum Next<K> {
    Open(u64, PathBuf, Password, Arc<AtomicBool>),
    Draw(u64, Want<K>, Arc<AtomicBool>),
}

/// What the thread starts a renderer with.
struct Renderer {
    program: Program,
    deadlines: Deadlines,
}

/// A document the thread draws from.
#[derive(Default)]
struct Held {
    session: Option<Session>,
    bytes: Option<Arc<Vec<u8>>>,
    password: Password,
}

fn work<K: Clone + PartialEq>(
    shared: &(Mutex<State<K>>, Condvar),
    renderer: &Renderer,
    post: &Poster<Msg<K>>,
) {
    let (lock, wake) = shared;
    let mut held = Held::default();
    // The document before `held`, until the viewer shows `held` or opens past it.
    let mut before: Option<Held> = None;
    loop {
        let (next, shown, passed) = {
            let Ok(mut s) = lock.lock() else { return };
            let next = loop {
                if s.quit {
                    return;
                }
                if let Some((g, path, key)) = s.open.take() {
                    s.opening = true;
                    s.stop.store(false, Ordering::Relaxed);
                    break Next::Open(g, path, key, s.stop.clone());
                }
                if !s.wants.is_empty() {
                    let g = s.generation;
                    let want = s.wants.remove(0);
                    s.drawing = Some(want.key.clone());
                    s.stop.store(false, Ordering::Relaxed);
                    break Next::Draw(g, want, s.stop.clone());
                }
                s = match wake.wait(s) {
                    Ok(s) => s,
                    Err(_) => return,
                };
            };
            let shown = s.taken == s.committed;
            (next, shown, s.generation != s.committed)
        };
        if shown {
            before = None;
        } else if passed && let Some(b) = before.take() {
            held = b;
        }
        match next {
            Next::Open(generation, path, key, stop) => {
                // The old session lives on through the open, so a file that fails leaves it to
                // draw the document before without parsing it again.
                let (opened, read) = open(renderer, &path, &key, &stop);
                let Ok(mut s) = lock.lock() else { return };
                s.opening = false;
                let wanted = s.generation == generation;
                if wanted && opened.is_ok() {
                    s.committed = generation;
                }
                drop(s);
                let doc = opened.map(|s| {
                    let doc = s.doc.clone();
                    // An open given up leaves the document before it to draw too.
                    if wanted {
                        let new = Held {
                            session: Some(s),
                            bytes: read.clone(),
                            password: key,
                        };
                        before = Some(std::mem::replace(&mut held, new));
                    }
                    doc
                });
                post.post(Msg::Opened {
                    generation,
                    doc,
                    bytes: read,
                });
            }
            Next::Draw(generation, want, stop) => {
                let file = held.bytes.as_deref().map(|b| (b, &held.password));
                let got = draw(renderer, &mut held.session, file, want.job, &stop);
                let Ok(mut s) = lock.lock() else { return };
                s.drawing = None;
                if matches!(got, Err(PageError::Stopped)) {
                    continue;
                }
                // Kept wanted by a stop it finished before seeing.
                s.wants.retain(|w| w.key != want.key);
                s.seq += 1;
                let seq = s.seq;
                s.posted.push((seq, want.key.clone()));
                drop(s);
                post.post(Msg::Drawn {
                    generation,
                    seq,
                    key: want.key,
                    got,
                });
            }
        }
    }
}

/// The renderer's arguments for a file of `file` bytes: its limits and the system's fallback
/// faces.
pub fn args(file: u64) -> Args {
    Args {
        limits: Limits {
            file,
            cpu_seconds: CPU_SECONDS,
        },
        faces: crate::fonts::system().to_vec(),
    }
}

/// A session on `path` with its `password`, given up once `stop` is set, and its bytes when they
/// could be read.
fn open(
    r: &Renderer,
    path: &Path,
    password: &Password,
    stop: &AtomicBool,
) -> (Result<Session, OpenError>, Option<Arc<Vec<u8>>>) {
    let bytes = match read(path) {
        Ok(b) => Arc::new(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (Err(OpenError::NotFound(e.to_string())), None);
        }
        Err(e) => return (Err(OpenError::Unreadable(e.to_string())), None),
    };
    let args = args(bytes.len() as u64);
    let s = Session::open_unless(&r.program, &args, &bytes, password, r.deadlines, stop);
    (s, Some(bytes))
}

/// The regular file at `path`, at most [`MAX_FILE`] bytes; a FIFO or a device is refused
/// rather than waited on or read without end.
fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    let file = reprisefs::ops::open_regular(path)?;
    repriseapp::decode::read_capped_from(file, MAX_FILE)
}

/// `job` done by the session, started again from `file`, its bytes and password, when the last
/// one was lost, and once more when it is lost for a cause that is not the page's.
fn draw(
    r: &Renderer,
    session: &mut Option<Session>,
    file: Option<(&Vec<u8>, &Password)>,
    job: Job,
    stop: &AtomicBool,
) -> Result<Got, PageError> {
    let drawn = draw_once(r, session, file, job, stop);
    match drawn {
        Err(PageError::Spent(why)) => {
            log::info!("the renderer starts again: {why}");
            draw_once(r, session, file, job, stop)
        }
        drawn => drawn,
    }
}

fn draw_once(
    r: &Renderer,
    session: &mut Option<Session>,
    file: Option<(&Vec<u8>, &Password)>,
    job: Job,
    stop: &AtomicBool,
) -> Result<Got, PageError> {
    if session.is_none() {
        let (b, key) = file.ok_or_else(|| PageError::Lost("no document".into()))?;
        let args = args(b.len() as u64);
        let s =
            Session::open_unless(&r.program, &args, b, key, r.deadlines, stop).map_err(|e| {
                match stop.load(Ordering::Relaxed) {
                    true => PageError::Stopped,
                    false => PageError::Spent(format!("the renderer did not start again: {e:?}")),
                }
            })?;
        *session = Some(s);
    }
    let s = session.as_mut().expect("a session");
    let drawn = match job {
        Job::Draw(ask) => s.render_unless(&ask, stop).map(Got::Pixels),
        Job::Text(page) => s.text_unless(page, stop).map(Got::Glyphs),
    };
    if matches!(
        drawn,
        Err(PageError::Lost(_) | PageError::Spent(_) | PageError::Stopped)
    ) {
        *session = None;
    }
    drawn
}
