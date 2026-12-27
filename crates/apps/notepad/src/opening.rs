//! Opening a file on a job of its own, so a mount that stopped answering never holds the window.
//! The windows take no input until the open lands or its box's Cancel drops it.

use crate::document::{Encoding, Format, MAX_OPEN_BYTES, read_text_as};
use crate::paged::{PAGE_BYTES, Page, Paged};
use crate::{Ask, Notepad, Reply, WinId};
use repriseapp::stamp::Stamp;
use reprisekit::controls::copyprogress::SHOW_AFTER;
use reprisekit::tr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

/// Before the open's box comes up. Tests wait as long as it takes.
const OPEN_WAIT: Duration = if cfg!(test) { Duration::from_secs(60) } else { SHOW_AFTER };

/// What an open of a file that is not there does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Missing {
    /// Its Yes opens again as `New`: the file may be there by then, on a drive unlocked meanwhile.
    Asks,
    /// Shows an empty document saved as that file, in a folder that is there: on a locked drive the
    /// file may well be. Any other failure must not adopt the name, or a save would write over it.
    New,
}

pub(crate) enum Read {
    Whole(String, Format),
    /// Over the open limit; the page is the first.
    Paged(Box<Paged>, io::Result<Page>),
}

/// The file's stamp once it read.
pub(crate) type Landed = (io::Result<Read>, Option<Stamp>);

/// With what [`reprisefs::recovery::beside`] says of the file.
type Placed = (Landed, Option<PathBuf>);

pub(crate) struct Opening {
    path: PathBuf,
    /// The window the open's boxes cover.
    over: WinId,
    /// The No that discarded the document shown.
    discarding: Option<u64>,
    ended: Receiver<Placed>,
}

/// `read_as` None detects the encoding.
pub(crate) fn read(path: &Path, read_as: Option<Encoding>, missing: Missing) -> Landed {
    let text = read_text_as(path, read_as).map_err(|e| reprisefs::netshare::met(path, e));
    let read = match text {
        Ok((text, format, stamp)) => return (Ok(Read::Whole(text, format)), stamp),
        Err(e) if e.kind() == io::ErrorKind::NotFound && !folder_there(path) => {
            Err(io::Error::other(tr!("open-folder-away")))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && missing == Missing::New => {
            return (Ok(Read::Whole(String::new(), Format::default())), None);
        }
        Err(e) if e.kind() == io::ErrorKind::FileTooLarge => page(path, read_as),
        Err(e) => Err(e),
    };
    let stamp = read.as_ref().ok().and_then(|_| Stamp::of(path));
    (read, stamp)
}

fn folder_there(path: &Path) -> bool {
    let at = std::path::absolute(path).and_then(|p| reprisefs::ops::real_path(&p));
    at.is_ok_and(|at| at.parent().is_some_and(Path::is_dir))
}

/// A file whose size says it is within the limit, though it read past it, has no pages to show.
pub(crate) fn page(path: &Path, read_as: Option<Encoding>) -> io::Result<Read> {
    let mut p = Paged::open(path, read_as, PAGE_BYTES)?;
    if p.len() <= MAX_OPEN_BYTES {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let first = p.read(0);
    Ok(Read::Paged(Box::new(p), first))
}

impl Notepad {
    /// Past [`OPEN_WAIT`] a box with Cancel comes up, and the open lands on the wake its job ends
    /// on ([`Notepad::take_opening`]).
    pub(crate) fn open_file(&mut self, path: PathBuf, read_as: Option<Encoding>, missing: Missing) {
        self.open_within(path, read_as, missing, OPEN_WAIT);
    }

    pub(crate) fn open_within(
        &mut self,
        path: PathBuf,
        read_as: Option<Encoding>,
        missing: Missing,
        wait: Duration,
    ) {
        let discarding = self.discarding.take();
        let at = path.clone();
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
            (read(&at, read_as, missing), reprisefs::recovery::beside(&at))
        };
        let ended = repriseapp::listjob::thread("notepad-open", Some(&repriseapp::waker()), job);
        match ended.recv_timeout(wait) {
            Ok(landed) => self.land(path, landed, discarding),
            Err(RecvTimeoutError::Disconnected) => self.land(path, (lost(), None), discarding),
            Err(RecvTimeoutError::Timeout) => {
                let name = (path.file_name()).map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                let b = self
                    .info_box(tr!("opening", name = name))
                    .buttons(vec![reprisekit::kit_tr!("cancel")], 0);
                self.ask(b, Ask::Opening);
                self.opening = Some(Opening { path, over: self.event_win, discarding, ended });
            }
        }
    }

    /// None while the open is still out.
    pub(crate) fn take_opening(&mut self) -> Option<repriseapp::Reply> {
        let landed = match self.opening.as_ref()?.ended.try_recv() {
            Ok(landed) => landed,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => (lost(), None),
        };
        let o = self.opening.take()?;
        self.asks.withdraw(|ask| matches!(ask, Ask::Opening));
        let event_win = std::mem::replace(&mut self.event_win, o.over);
        self.land(o.path, landed, o.discarding);
        self.event_win = event_win;
        Some(repriseapp::Reply::redraw_all())
    }

    /// What the job reads is never shown, and a document discarded for it stays as it was.
    pub(crate) fn opening_cancelled(&mut self) -> Reply {
        if let Some(o) = self.opening.take() {
            self.keep_discarding(o.discarding);
        }
        Reply::redraw_all()
    }

    /// The Open dialog, while up, keeps the No for its next pick.
    pub(crate) fn keep_discarding(&mut self, no: Option<u64>) {
        if no.is_some() && self.open.is_some() {
            self.discarding = no;
        }
    }

    /// Its box holds the windows' input back.
    pub(crate) fn opening(&self) -> bool {
        self.opening.is_some()
    }

    /// With `discarding` the document shown goes once the file shows, and its recovery file unless
    /// that is the file shown.
    pub(crate) fn land(
        &mut self,
        path: PathBuf,
        ((read, stamp), beside): Placed,
        discarding: Option<u64>,
    ) {
        let shown = match read {
            Ok(Read::Whole(text, format)) => {
                self.show_document(&text, format, Some(path.clone()), stamp);
                self.beside = beside;
                true
            }
            Ok(Read::Paged(p, first)) => self.show_paged_from(*p, first, &path, stamp),
            Err(e) => return self.open_failed(&path, &e, beside, discarding),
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
    (Err(io::Error::other(tr!("read-stopped"))), None)
}

#[cfg(test)]
mod tests;
