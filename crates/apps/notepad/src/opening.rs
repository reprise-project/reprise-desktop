//! Opening a file: a job on a thread of its own reads it whole, or a page at a time when it is
//! over the open limit, and takes its stamp, so a file on a mount that stopped answering never
//! holds the window. An open still out after [`OPEN_WAIT`] shows a box whose Cancel drops it;
//! the windows take no input until it lands or is dropped.

use crate::document::{Encoding, Format, MAX_OPEN_BYTES, read_text_as};
use crate::paged::{PAGE_BYTES, Page, Paged};
use crate::pending::Discard;
use crate::{Ask, Notepad, WinId, ok_box};
use repriseapp::stamp::Stamp;
use reprisekit::controls::copyprogress::SHOW_AFTER;
use reprisekit::tr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

/// How long the loop waits for an open before its box comes up. Tests wait as long as it takes.
const OPEN_WAIT: Duration = if cfg!(test) {
    Duration::from_secs(60)
} else {
    SHOW_AFTER
};

/// What an open of a file that is not there does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Missing {
    /// Says so.
    Fails,
    /// Shows an empty document saved as that file, as for a name given on the command line or
    /// dropped. Any other failure must not adopt the name, or a save would write over the file.
    New,
}

/// What an open read.
pub(crate) enum Read {
    Whole(String, Format),
    /// A file over the open limit, opened a page at a time, with its first page read.
    Paged(Box<Paged>, io::Result<Page>),
}

/// What an open's job found: the read, and the file's stamp once it read.
pub(crate) type Landed = (io::Result<Read>, Option<Stamp>);

/// An open whose job has not landed.
pub(crate) struct Opening {
    path: PathBuf,
    /// The window the open's boxes cover.
    over: WinId,
    /// The No that discarded the document shown for it ([`Notepad::land`]).
    discarding: Option<Discard>,
    ended: Receiver<Landed>,
}

/// Reads `path` as `read_as` (`None` detects it) the way an open does.
pub(crate) fn read(path: &Path, read_as: Option<Encoding>, missing: Missing) -> Landed {
    let text = read_text_as(path, read_as).map_err(|e| reprisefs::netshare::met(path, e));
    let read = match text {
        Ok((text, format, stamp)) => return (Ok(Read::Whole(text, format)), stamp),
        Err(e) if e.kind() == io::ErrorKind::NotFound && missing == Missing::New => {
            return (Ok(Read::Whole(String::new(), Format::default())), None);
        }
        Err(e) if e.kind() == io::ErrorKind::FileTooLarge => page(path, read_as),
        Err(e) => Err(e),
    };
    let stamp = read.as_ref().ok().and_then(|_| Stamp::of(path));
    (read, stamp)
}

/// Opens `path`, a file over the open limit, a page at a time and reads its first page. A file
/// whose size says it is within the limit, though it read past it, has no pages to show.
pub(crate) fn page(path: &Path, read_as: Option<Encoding>) -> io::Result<Read> {
    let mut p = Paged::open(path, read_as, PAGE_BYTES)?;
    if p.len() <= MAX_OPEN_BYTES {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let first = p.read(0);
    Ok(Read::Paged(Box::new(p), first))
}

impl Notepad {
    /// Opens `path` as `read_as` on a job of its own and shows it once read, waiting up to
    /// [`OPEN_WAIT`]; past it a box with Cancel comes up and the open lands on the wake its job
    /// ends on ([`Notepad::take_opening`]).
    pub(crate) fn open_file(&mut self, path: PathBuf, read_as: Option<Encoding>, missing: Missing) {
        self.open_within(path, read_as, missing, OPEN_WAIT);
    }

    /// [`Notepad::open_file`] waiting up to `wait`.
    pub(crate) fn open_within(
        &mut self,
        path: PathBuf,
        read_as: Option<Encoding>,
        missing: Missing,
        wait: Duration,
    ) {
        let discarding = self.discarding.take();
        let (tx, ended) = std::sync::mpsc::channel();
        let (at, wake) = (path.clone(), self.home_wake.clone());
        #[cfg(test)]
        let gate = self.open_gate.take();
        // A held open is past the wait at once; the job drops its gate only once it ended.
        #[cfg(test)]
        let wait = if gate.is_some() { Duration::ZERO } else { wait };
        let job = move || {
            #[cfg(test)]
            if let Some(gate) = &gate {
                let _ = gate.recv();
            }
            let _ = tx.send(read(&at, read_as, missing));
            if let Some(w) = wake.get() {
                w.wake();
            }
        };
        let spawned = std::thread::Builder::new()
            .name("notepad-open".into())
            .spawn(job);
        if let Err(e) = spawned {
            self.land(path, (Err(e), None), discarding);
            return;
        }
        match ended.recv_timeout(wait) {
            Ok(landed) => self.land(path, landed, discarding),
            Err(RecvTimeoutError::Disconnected) => self.land(path, lost(), discarding),
            Err(RecvTimeoutError::Timeout) => {
                let name = (path.file_name()).map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                let mut b = ok_box(tr!("opening", name = name), self.info_icon.clone());
                b.fields.buttons = vec![reprisekit::kit_tr!("cancel")];
                self.ask(b, Ask::Opening);
                self.opening = Some(Opening {
                    path,
                    over: self.event_win,
                    discarding,
                    ended,
                });
            }
        }
    }

    /// On a wake: shows the open that landed, its box gone. None while it is still out.
    pub(crate) fn take_opening(&mut self) -> Option<repriseapp::Reply> {
        let landed = match self.opening.as_ref()?.ended.try_recv() {
            Ok(landed) => landed,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => lost(),
        };
        let o = self.opening.take()?;
        self.asks.withdraw(|ask| matches!(ask, Ask::Opening));
        let event_win = std::mem::replace(&mut self.event_win, o.over);
        self.land(o.path, landed, o.discarding);
        self.event_win = event_win;
        Some(repriseapp::Reply::redraw_all())
    }

    /// The open's box closed: Cancel, Escape or its close box. Its job's read is never shown,
    /// and a document discarded for it stays as it was.
    pub(crate) fn opening_cancelled(&mut self) {
        if let Some(o) = self.opening.take() {
            self.keep_discarding(o.discarding);
        }
    }

    /// An open after `no` ended without a file shown: the Open dialog, while up, keeps the No
    /// for its next pick.
    pub(crate) fn keep_discarding(&mut self, no: Option<Discard>) {
        if no.is_some() && self.open.is_some() {
            self.discarding = no;
        }
    }

    /// Whether an open is out: its box holds the windows' input back.
    pub(crate) fn opening(&self) -> bool {
        self.opening.is_some()
    }

    /// Shows what the open of `path` read, or says why it could not; with `discarding` the
    /// document shown before goes once the file shows, its recovery file with it unless that is
    /// the file shown.
    pub(crate) fn land(
        &mut self,
        path: PathBuf,
        (read, stamp): Landed,
        discarding: Option<Discard>,
    ) {
        let shown = match read {
            Ok(Read::Whole(text, format)) => {
                self.show_document(&text, format, Some(path.clone()), stamp);
                true
            }
            Ok(Read::Paged(p, first)) => self.show_paged_from(*p, first, Some(&path), stamp),
            Err(e) => return self.open_failed(&path, &e, discarding),
        };
        if !shown {
            self.keep_discarding(discarding);
        } else if discarding.is_some() && self.rescued_is(&path) {
            self.rescued = None;
            self.keeping = Default::default();
        } else if discarding.is_some() {
            self.forget_rescued();
        }
    }
}

fn lost() -> Landed {
    (Err(io::Error::other("the open stopped")), None)
}

#[cfg(test)]
mod tests;
