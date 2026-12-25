//! The thread that owns a document's renderer: it opens the file the viewer names, then draws the
//! pictures and reads the text the viewer wants, most wanted first. The viewer replaces the whole
//! list as the view moves, so a picture scrolled past is never drawn; one in flight that it stops
//! wanting is abandoned at once by killing its renderer, rather than waiting up to the page
//! deadline.
//!
//! A lost renderer fails the picture it was drawing and is started again from the file's bytes
//! and password. One lost for a cause that is not the page's ([`PageError::Spent`]) draws the
//! same picture again, once.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex};

use repriseapp::{Poster, Waker};

use crate::client::{Deadlines, OpenError, PageError, Program, Renderer};
use crate::proto::{Ask, Glyph, Opened, Password};
use crate::render::{Args, Limits};

pub const MAX_FILE: u64 = 1 << 30;
/// The renderer's CPU time over its life; past it, it is started again.
const CPU_SECONDS: u64 = 3600;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Job {
    Draw(Ask),
    /// A page's text.
    Text(u32),
}

#[derive(Debug)]
pub enum Got {
    Pixels(Vec<u32>),
    Glyphs(Vec<Glyph>),
}

pub enum Msg {
    /// The document and its file's bytes; always the first.
    Opened(Result<(Opened, Arc<Vec<u8>>), OpenError>),
    Drawn {
        /// Counts the pictures posted, so the viewer can say which it has taken in.
        seq: u64,
        job: Job,
        got: Result<Got, PageError>,
    },
}

#[derive(Default)]
struct State {
    wants: Vec<Job>,
    /// The picture being drawn, and those posted since the viewer last took its pictures in:
    /// a list made before it saw them may still want them.
    drawing: Option<Job>,
    posted: Vec<(u64, Job)>,
    seq: u64,
    quit: bool,
}

/// Dropping it ends the thread and its renderer, also while the file opens.
pub struct Worker {
    shared: Arc<(Mutex<State>, Condvar)>,
    /// Set to abandon the picture being drawn or the open.
    stop: Arc<AtomicBool>,
    pub msgs: Receiver<Msg>,
}

impl Worker {
    pub fn open(
        program: Program,
        deadlines: Deadlines,
        path: PathBuf,
        password: Password,
        waker: Waker,
    ) -> Worker {
        let (post, msgs) = Poster::channel(waker);
        let w = Worker { shared: Arc::default(), stop: Arc::default(), msgs };
        let (shared, stop) = (w.shared.clone(), w.stop.clone());
        std::thread::Builder::new()
            .name("docview-render".into())
            .spawn(move || match read(&path) {
                Ok(bytes) => {
                    let bytes = Arc::new(bytes);
                    let r = Renderer { program, deadlines, bytes, password, session: None };
                    work(&shared, &stop, r, &post);
                }
                Err(e) => post.post(Msg::Opened(Err(e))),
            })
            .expect("spawn the render thread");
        w
    }

    /// One with no thread, whose answers a test sends.
    #[cfg(test)]
    pub fn answering(msgs: Receiver<Msg>) -> Worker {
        Worker { shared: Arc::default(), stop: Arc::default(), msgs }
    }

    /// The pictures wanted now, most wanted first, in place of the last list; `seen` is the
    /// last [`Msg::Drawn`] `seq` the viewer took in.
    pub fn want(&self, mut wants: Vec<Job>, seen: u64) {
        let (lock, wake) = &*self.shared;
        let Ok(mut s) = lock.lock() else { return };
        s.posted.retain(|(seq, _)| *seq > seen);
        if s.drawing.is_some_and(|d| !wants.contains(&d)) {
            self.stop.store(true, Ordering::Relaxed);
        }
        // A stopped picture is dropped, so once a stop is set the job being drawn stays
        // wanted and is drawn again after it.
        let stopping = self.stop.load(Ordering::Relaxed);
        wants.retain(|w| {
            (stopping || s.drawing != Some(*w)) && !s.posted.iter().any(|(_, j)| j == w)
        });
        s.wants = wants;
        wake.notify_one();
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let (lock, wake) = &*self.shared;
        if let Ok(mut s) = lock.lock() {
            s.quit = true;
            self.stop.store(true, Ordering::Relaxed);
            wake.notify_one();
        }
    }
}

fn work(
    (lock, wake): &(Mutex<State>, Condvar),
    stop: &AtomicBool,
    mut r: Renderer,
    post: &Poster<Msg>,
) {
    let doc = r.started(stop).map(|s| s.doc.clone());
    post.post(Msg::Opened(doc.map(|doc| (doc, r.bytes.clone()))));
    loop {
        let job = {
            let Ok(s) = lock.lock() else { return };
            let waited = wake.wait_while(s, |s| !s.quit && s.wants.is_empty());
            let Ok(mut s) = waited else { return };
            if s.quit {
                return;
            }
            stop.store(false, Ordering::Relaxed);
            let job = s.wants.remove(0);
            s.drawing = Some(job);
            job
        };
        let got = r.ask(stop, |s| match job {
            Job::Draw(ask) => s.render_unless(&ask, stop).map(Got::Pixels),
            Job::Text(page) => s.text_unless(page, stop).map(Got::Glyphs),
        });
        let Ok(mut s) = lock.lock() else { return };
        s.drawing = None;
        if matches!(got, Err(PageError::Stopped)) {
            continue;
        }
        // Kept wanted by a stop it finished before seeing.
        s.wants.retain(|w| *w != job);
        s.seq += 1;
        let seq = s.seq;
        s.posted.push((seq, job));
        drop(s);
        post.post(Msg::Drawn { seq, job, got });
    }
}

/// `file` is the file's length in bytes.
pub fn args(file: u64) -> Args {
    Args {
        limits: Limits { file, cpu_seconds: CPU_SECONDS },
        faces: crate::fonts::system().to_vec(),
    }
}

/// The regular file at `path`, at most [`MAX_FILE`] bytes; a FIFO or a device is refused
/// rather than waited on or read without end.
fn read(path: &Path) -> Result<Vec<u8>, OpenError> {
    reprisefs::ops::open_regular(path)
        .and_then(|file| repriseapp::decode::read_capped_from(file, MAX_FILE))
        .map_err(|e| match e.kind() {
            ErrorKind::NotFound => OpenError::NotFound(e.to_string()),
            ErrorKind::InvalidInput => OpenError::NotAFile,
            ErrorKind::FileTooLarge => OpenError::TooLarge,
            _ => OpenError::Unread(reprisekit::ioerr::why(&e)),
        })
}
