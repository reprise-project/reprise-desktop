//! The viewer's side of a renderer: the program started confined ([`helper::spawn`]) with an
//! empty environment, the password and the file written once, then one [`Ask`] at a time. Writes
//! and replies run under a wall-clock deadline; a renderer past it, or one whose reply breaks the
//! protocol, is killed, the end of its stderr logged, and the session is over. The caller starts
//! another for the next page. A renderer dies with the thread that started it.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::ops::Range;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use repriseapp::print::pdf::Copied;
use repriseconfine::helper;

use crate::proto::{self, Ask, Bad, Glyph, NotOpened, Opened, Password, Request};
use crate::render::Args;

/// How the renderer is started: the executable, the name it runs as and any arguments ahead of
/// [`Args::to_args`].
#[derive(Clone, Debug)]
pub struct Program {
    pub path: PathBuf,
    pub arg0: OsString,
    pub lead: Vec<OsString>,
}

impl Program {
    /// This program's own executable, run as `reprise-docview`.
    pub fn this() -> Program {
        Program {
            path: "/proc/self/exe".into(),
            arg0: crate::PROGRAM.into(),
            lead: Vec::new(),
        }
    }
}

/// How long a renderer may take to answer.
#[derive(Clone, Copy, Debug)]
pub struct Deadlines {
    /// To start, take the file, confine itself and open it.
    pub open: Duration,
    /// To take an ask and draw one page.
    pub page: Duration,
}

pub const DEADLINES: Deadlines = Deadlines {
    open: Duration::from_secs(30),
    page: Duration::from_secs(20),
};

/// How often a wait asks whether its page is still wanted.
const STOP_POLL: Duration = Duration::from_millis(50);

/// Why a file gave no document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// No file at the path; why is for the log.
    NotFound(String),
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

/// A running renderer with its document open.
pub struct Session {
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
    /// The end of the renderer's stderr, read until it closes.
    said: Option<JoinHandle<String>>,
    pub doc: Opened,
    page_deadline: Duration,
    lost: bool,
    /// The renderer used up the CPU time it has over its life.
    spent: bool,
}

impl Session {
    /// Starts `program` with `args`, hands it `file` and reads its answer, all within
    /// `deadlines.open`.
    pub fn open(
        program: &Program,
        args: &Args,
        file: &[u8],
        deadlines: Deadlines,
    ) -> Result<Session, OpenError> {
        let password = Password::default();
        Session::open_unless(
            program,
            args,
            file,
            &password,
            deadlines,
            &AtomicBool::new(false),
        )
    }

    /// [`Session::open`] with the document's `password`, the renderer killed and the open
    /// [`OpenError::Lost`] once `stop` is set.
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
            output,
            said,
            doc: Opened::default(),
            page_deadline: deadlines.page,
            lost: false,
            spent: false,
        };
        let hello = proto::hello(file.len() as u64, password);
        let sent = nonblocking(s.input.as_raw_fd())
            .and_then(|()| write_until(&mut s.input, &hello, end, stop))
            .and_then(|()| write_until(&mut s.input, file, end, stop));
        if let Err(e) = &sent
            && e.kind() == io::ErrorKind::TimedOut
        {
            let late = Bad::Io(io::ErrorKind::TimedOut.into());
            return Err(OpenError::Lost(s.end(&late)));
        }
        let read = proto::read_opened(&mut Timed {
            out: &mut s.output,
            end,
            stop: Some(stop),
        });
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

    /// The picture `ask` names, its premultiplied ARGB words.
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
        let request = Request::Copy {
            from: pages.start,
            to: pages.end,
            first,
        };
        self.exchange(request, &AtomicBool::new(false), |r| {
            proto::read_copied(r, n)
        })
    }

    /// `request` written and its reply read within the page deadline.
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
                let mut timed = Timed {
                    out: &mut self.output,
                    end,
                    stop: Some(stop),
                };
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

    /// Whether the renderer is gone and the session over.
    pub fn is_lost(&self) -> bool {
        self.lost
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
                ready(input.as_raw_fd(), libc::POLLOUT, end, Some(stop))?;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Waits until `fd` has `events`: `TimedOut` past `end`, an error once `stop` is set.
fn ready(fd: RawFd, events: i16, end: Instant, stop: Option<&AtomicBool>) -> io::Result<()> {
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
        let mut p = libc::pollfd {
            fd,
            events,
            revents: 0,
        };
        let ms = left.as_millis().clamp(1, i32::MAX as u128) as i32;
        // SAFETY: one live pollfd.
        match unsafe { libc::poll(&mut p, 1, ms) } {
            0 => continue,
            n if n < 0 => {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
            _ => return Ok(()),
        }
    }
}

/// The renderer's stdout, read until `end` (past it a read is `TimedOut`) or until `stop`.
struct Timed<'a> {
    out: &'a mut ChildStdout,
    end: Instant,
    stop: Option<&'a AtomicBool>,
}

impl Read for Timed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        ready(self.out.as_raw_fd(), libc::POLLIN, self.end, self.stop)?;
        self.out.read(buf)
    }
}
