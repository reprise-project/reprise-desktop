//! The viewer's side of a renderer, a confined process with an empty environment that takes one
//! [`Ask`] at a time. One past its deadline or breaking the protocol is killed and the session is
//! over: the caller starts another for the next page. It dies with the thread that started it.

use std::ffi::OsString;
use std::io::{self, BufReader, Read, Write};
use std::ops::Range;
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use repriseapp::print::pdf::Copied;
use repriseconfine::helper;

use crate::proto::{self, Ask, Bad, Glyph, NotOpened, Opened, Password, Request};
use crate::render::Args;

/// The executable, the name it runs as and any arguments ahead of [`Args::to_args`].
#[derive(Clone, Debug)]
pub struct Program {
    pub path: PathBuf,
    pub arg0: OsString,
    pub lead: Vec<OsString>,
}

impl Program {
    pub fn this() -> Program {
        Program { path: "/proc/self/exe".into(), arg0: crate::PROGRAM.into(), lead: Vec::new() }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Deadlines {
    /// To start, take the file, confine itself and open it.
    pub open: Duration,
    /// To take an ask and draw one page.
    pub page: Duration,
}

pub const DEADLINES: Deadlines =
    Deadlines { open: Duration::from_secs(30), page: Duration::from_secs(20) };

/// A pipe's own capacity.
const OUTPUT_BUFFER: usize = 64 << 10;
/// How often a wait asks whether its page is still wanted.
const STOP_POLL: Duration = Duration::from_millis(50);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// No file at the path; why is for the log.
    NotFound(String),
    /// A folder or a device.
    NotAFile,
    /// Past [`crate::worker::MAX_FILE`].
    TooLarge,
    /// Its bytes could not be read; why is in words.
    Unread(String),
    /// It needs a password, or another one than was given.
    Encrypted,
    /// It is encrypted in a way the renderer does not read.
    Unsupported,
    /// Not a PDF the renderer reads; why is for the log.
    Unreadable(String),
    /// The renderer could not start, broke the protocol, crashed or ran out of time.
    Lost(String),
}

/// Why a page gave no picture; why is for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageError {
    /// The renderer could not draw it and is still running.
    Failed(String),
    /// The renderer is gone while drawing it; the session is over.
    Lost(String),
    /// The renderer is gone for a cause that is not the page's: its CPU time over its life ran
    /// out, or it would not start again. A fresh renderer may draw the page.
    Spent(String),
    /// The caller stopped waiting and the renderer was killed.
    Stopped,
}

pub struct Session {
    child: Child,
    input: ChildStdin,
    /// Kept over the session: a reply may come together with the start of the next.
    output: BufReader<ChildStdout>,
    /// The end of the renderer's stderr, read until it closes.
    said: Option<JoinHandle<String>>,
    pub doc: Opened,
    page_deadline: Duration,
    lost: bool,
    /// The renderer used up the CPU time it has over its life.
    spent: bool,
}

impl Session {
    /// All within `deadlines.open`.
    pub fn open(
        program: &Program,
        args: &Args,
        file: &[u8],
        deadlines: Deadlines,
    ) -> Result<Session, OpenError> {
        let password = Password::default();
        Session::open_unless(program, args, file, &password, deadlines, &AtomicBool::new(false))
    }

    /// Once `stop` is set the renderer is killed and this is [`OpenError::Lost`].
    pub fn open_unless(
        program: &Program,
        args: &Args,
        file: &[u8],
        password: &Password,
        deadlines: Deadlines,
        stop: &AtomicBool,
    ) -> Result<Session, OpenError> {
        let end = Instant::now() + deadlines.open;
        let mut c = helper::command(&program.path);
        c.arg0(&program.arg0)
            .args(&program.lead)
            .args(args.to_args())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = helper::spawn(c).map_err(|e| {
            OpenError::Lost(format!("cannot start {}: {e}", program.path.display()))
        })?;
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (Some(input), Some(output), Some(err)) = pipes else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(OpenError::Lost("no pipes to the renderer".into()));
        };
        let said = std::thread::Builder::new()
            .name("docview-stderr".into())
            .spawn(move || helper::tail_of(err, helper::TEXT_MAX))
            .ok();
        let mut s = Session {
            child,
            input,
            output: BufReader::with_capacity(OUTPUT_BUFFER, output),
            said,
            doc: Opened::default(),
            page_deadline: deadlines.page,
            lost: false,
            spent: false,
        };
        let hello = proto::hello(password);
        let sent = nonblocking(s.input.as_raw_fd())
            .and_then(|()| write_until(&mut s.input, &hello, end, stop))
            .and_then(|()| write_until(&mut s.input, file, end, stop));
        if let Err(e) = &sent
            && e.kind() == io::ErrorKind::TimedOut
        {
            let late = Bad::Io(io::ErrorKind::TimedOut.into());
            return Err(OpenError::Lost(s.end(&late)));
        }
        let read = proto::read_opened(&mut Timed { out: &mut s.output, end, stop: Some(stop) });
        if stop.load(Ordering::Relaxed) && !matches!(read, Ok(Ok(_))) {
            s.stopped();
            return Err(OpenError::Lost("stopped".into()));
        }
        match (sent, read) {
            (_, Ok(Ok(doc))) => {
                s.doc = doc;
                Ok(s)
            }
            (_, Ok(Err(NotOpened::Encrypted))) => Err(OpenError::Encrypted),
            (_, Ok(Err(NotOpened::Unsupported))) => Err(OpenError::Unsupported),
            (_, Ok(Err(NotOpened::Unreadable(why)))) => Err(OpenError::Unreadable(why)),
            (Err(e), Err(_)) => Err(OpenError::Lost(s.end(&Bad::Io(e)))),
            (Ok(()), Err(bad)) => Err(OpenError::Lost(s.end(&bad))),
        }
    }

    /// Premultiplied ARGB words.
    pub fn render(&mut self, ask: &Ask) -> Result<Vec<u32>, PageError> {
        self.render_unless(ask, &AtomicBool::new(false))
    }

    /// [`Session::render`], the renderer killed and [`PageError::Stopped`] once `stop` is set.
    pub fn render_unless(&mut self, ask: &Ask, stop: &AtomicBool) -> Result<Vec<u32>, PageError> {
        self.exchange(Request::Draw(*ask), stop, |r| proto::read_picture(r, ask))
    }

    /// Page `page`'s glyphs, the renderer killed and [`PageError::Stopped`] once `stop` is set.
    pub fn text_unless(&mut self, page: u32, stop: &AtomicBool) -> Result<Vec<Glyph>, PageError> {
        let Some(&size) = self.doc.pages.get(page as usize) else {
            return Err(PageError::Failed("no such page".into()));
        };
        self.exchange(Request::Text(page), stop, |r| proto::read_glyphs(r, size))
    }

    /// Pages `pages` copied into a print job, their objects numbered from `first`.
    pub fn copy(&mut self, pages: Range<u32>, first: u32) -> Result<Copied, PageError> {
        let n = pages.len();
        let request = Request::Copy { from: pages.start, to: pages.end, first };
        self.exchange(request, &AtomicBool::new(false), |r| proto::read_copied(r, n))
    }

    fn exchange<T>(
        &mut self,
        request: Request,
        stop: &AtomicBool,
        reply: impl FnOnce(&mut Timed<'_>) -> Result<Result<T, String>, Bad>,
    ) -> Result<T, PageError> {
        if self.lost {
            return Err(PageError::Lost("the renderer is gone".into()));
        }
        let end = Instant::now() + self.page_deadline;
        let read = write_until(&mut self.input, &request.to_bytes(), end, stop)
            .map_err(Bad::Io)
            .and_then(|()| {
                let mut timed = Timed { out: &mut self.output, end, stop: Some(stop) };
                reply(&mut timed)
            });
        match read {
            Ok(Ok(px)) => Ok(px),
            Ok(Err(why)) => Err(PageError::Failed(why)),
            Err(_) if stop.load(Ordering::Relaxed) => {
                self.stopped();
                Err(PageError::Stopped)
            }
            Err(bad) => {
                let why = self.end(&bad);
                match self.spent {
                    true => Err(PageError::Spent(why)),
                    false => Err(PageError::Lost(why)),
                }
            }
        }
    }

    /// Kills the renderer on a stop, and logs how it ended when a signal of its own came first.
    fn stopped(&mut self) {
        let why = self.end(&Bad::Io(io::Error::other("stopped")));
        if !why.starts_with(BAD_REPLY) {
            log::warn!("stopped, but {why}");
        }
    }

    /// Kills the renderer after `bad`, logs the end of its stderr, and says how it ended.
    fn end(&mut self, bad: &Bad) -> String {
        self.lost = true;
        let late = matches!(bad, Bad::Io(e) if e.kind() == io::ErrorKind::TimedOut);
        let _ = self.child.kill();
        let status = self.child.wait();
        let said = self.said.take().and_then(|h| h.join().ok());
        if let Some(said) = said.filter(|s| !s.is_empty()) {
            log::warn!("the renderer said: {said}");
        }
        if late {
            return "the renderer ran past its time and was killed".into();
        }
        let ended = match status.as_ref().ok().and_then(|s| s.signal()) {
            // A late kill is ours; any other signal came first.
            Some(libc::SIGKILL) => None,
            Some(libc::SIGSYS) => Some("killed by SIGSYS: a system call outside its filter".into()),
            Some(libc::SIGABRT) => Some("aborted, most likely refused memory".into()),
            Some(libc::SIGXCPU) => {
                self.spent = true;
                Some("out of the CPU time it has over its life".into())
            }
            Some(s) => Some(format!("killed by {}", helper::signal_name(s))),
            None => None,
        };
        match ended {
            Some(how) => format!("the renderer was {how}"),
            None => format!("{BAD_REPLY}{bad}"),
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A document's renderer, started when an ask needs one and again after it is lost.
pub struct Renderer {
    pub program: Program,
    pub deadlines: Deadlines,
    pub bytes: Arc<Vec<u8>>,
    pub password: Password,
    pub session: Option<Session>,
}

impl Renderer {
    pub fn started(&mut self, stop: &AtomicBool) -> Result<&mut Session, OpenError> {
        match &mut self.session {
            Some(s) => Ok(s),
            none => {
                let args = crate::worker::args(self.bytes.len() as u64);
                let (program, end) = (&self.program, self.deadlines);
                let s =
                    Session::open_unless(program, &args, &self.bytes, &self.password, end, stop)?;
                Ok(none.insert(s))
            }
        }
    }

    /// Asks once more when the renderer is lost for a cause that is not the page's.
    pub fn ask<T>(
        &mut self,
        stop: &AtomicBool,
        ask: impl Fn(&mut Session) -> Result<T, PageError>,
    ) -> Result<T, PageError> {
        match self.ask_once(stop, &ask) {
            Err(PageError::Spent(why)) => {
                log::info!("the renderer starts again: {why}");
                self.ask_once(stop, &ask)
            }
            got => got,
        }
    }

    fn ask_once<T>(
        &mut self,
        stop: &AtomicBool,
        ask: impl Fn(&mut Session) -> Result<T, PageError>,
    ) -> Result<T, PageError> {
        let s = self.started(stop).map_err(|e| match stop.load(Ordering::Relaxed) {
            true => PageError::Stopped,
            false => PageError::Spent(format!("the renderer did not start: {e:?}")),
        })?;
        let got = ask(s);
        if s.lost {
            self.session = None;
        }
        got
    }
}

fn nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: fcntl on a descriptor this process owns.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    // SAFETY: as above.
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

const BAD_REPLY: &str = "the renderer's reply was bad: ";

/// Writes all of `bytes` to the renderer's non-blocking stdin before `end`, unless `stop`.
fn write_until(
    input: &mut ChildStdin,
    mut bytes: &[u8],
    end: Instant,
    stop: &AtomicBool,
) -> io::Result<()> {
    while !bytes.is_empty() {
        match input.write(bytes) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => bytes = &bytes[n..],
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                ready(&*input, libc::POLLOUT, end, Some(stop))?;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Waits until `fd` has `events`: `TimedOut` past `end`, an error once `stop` is set.
fn ready(fd: impl AsFd, events: i16, end: Instant, stop: Option<&AtomicBool>) -> io::Result<()> {
    loop {
        if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
            return Err(io::Error::other("stopped"));
        }
        let mut left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if stop.is_some() {
            left = left.min(STOP_POLL);
        }
        if reprisebus::ready(&fd, events, Some(left))? != 0 {
            return Ok(());
        }
    }
}

/// The renderer's stdout, read until `end` (past it a read is `TimedOut`) or until `stop`.
struct Timed<'a> {
    out: &'a mut BufReader<ChildStdout>,
    end: Instant,
    stop: Option<&'a AtomicBool>,
}

impl Read for Timed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.out.buffer().is_empty() {
            ready(self.out.get_ref(), libc::POLLIN, self.end, self.stop)?;
        }
        self.out.read(buf)
    }
}
