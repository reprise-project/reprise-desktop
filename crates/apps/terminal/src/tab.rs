//! One terminal: a `Term` and the PTY event loop feeding it on its own thread.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event as TermEvent, EventListener, Notify, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Msg, Notifier};
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Hyperlink;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{ClipboardType, Config, Term, TermMode};
use alacritty_terminal::tty::{self, ChildEvent, EventedPty, EventedReadWrite, Pty, Shell};
use alacritty_terminal::vte::ansi::{CursorShape as TermCursor, CursorStyle, NamedColor, Rgb};
use polling::{PollMode, Poller};
use repriseapp::Waker;
use reprisekit::controls::termgrid::{Scrollback, Snapshot};
use reprisekit::tr;

use crate::cwd;
use crate::find::{Marks, Search};
use crate::links;
use crate::newtab::Launch;
use crate::schemes::Scheme;
use crate::settings::{Cursor, Settings};

/// What the PTY thread hands the main loop between wakes.
#[derive(Default)]
struct Inbox {
    title: Option<Option<String>>,
    replies: Vec<Answer>,
    copied: Copied,
    bell: bool,
    status: Option<i32>,
    exited: bool,
    /// Something came since the last pump: output on the screen or one of the above.
    news: bool,
}

/// A query the program sent that the main loop answers into the PTY.
enum Answer {
    Text(String),
    Colour(usize, Arc<dyn Fn(Rgb) -> String + Send + Sync>),
    Size(Arc<dyn Fn(WindowSize) -> String + Send + Sync>),
}

/// What a pump hands the window: whether the program rang the bell (BEL) since the last one, and
/// what it stored on the clipboards.
#[derive(Default)]
pub struct Pumped {
    pub bell: bool,
    pub copied: Copied,
}

/// Text the program stored with OSC 52 since the last pump; its loads are not answered.
#[derive(Default)]
pub struct Copied {
    pub clipboard: Option<String>,
    pub primary: Option<String>,
}

/// The `Term`'s event sink: queues what needs the main loop and wakes it.
#[derive(Clone)]
pub struct Proxy {
    inbox: Arc<Mutex<Inbox>>,
    waker: Waker,
}

impl EventListener for Proxy {
    fn send_event(&self, ev: TermEvent) {
        {
            let mut inbox = self.inbox.lock().unwrap();
            match ev {
                TermEvent::Title(t) => inbox.title = Some(Some(shown_title(&t))),
                TermEvent::ResetTitle => inbox.title = Some(None),
                TermEvent::PtyWrite(s) => inbox.replies.push(Answer::Text(s)),
                TermEvent::ColorRequest(i, f) => inbox.replies.push(Answer::Colour(i, f)),
                TermEvent::TextAreaSizeRequest(f) => inbox.replies.push(Answer::Size(f)),
                TermEvent::ClipboardStore(_, text) if text.len() > STORE_MAX => return,
                TermEvent::ClipboardStore(ClipboardType::Clipboard, text) => {
                    inbox.copied.clipboard = Some(text)
                }
                TermEvent::ClipboardStore(ClipboardType::Selection, text) => {
                    inbox.copied.primary = Some(text)
                }
                TermEvent::Bell => inbox.bell = true,
                TermEvent::ChildExit(status) => inbox.status = status.code(),
                TermEvent::Exit => inbox.exited = true,
                TermEvent::Wakeup => {}
                _ => return,
            }
            inbox.news = true;
        }
        self.waker.wake();
    }
}

/// Bells closer together than this after a rung one stay quiet, so a program printing BEL in a
/// loop rings five times a second at most.
pub const BELL_GAP: Duration = Duration::from_millis(200);

/// Whether a bell at `now` rings, `last` holding the last one that did; records it if so.
pub fn rings(last: &mut Option<Instant>, now: Instant) -> bool {
    if last.is_some_and(|t| now.saturating_duration_since(t) < BELL_GAP) {
        return false;
    }
    *last = Some(now);
    true
}

/// The most text one OSC 52 store puts on a clipboard, in bytes; a larger store is dropped.
pub const STORE_MAX: usize = 1 << 20;

/// The longest title a program can set, in chars.
pub const TITLE_MAX: usize = 256;

/// `t` as the tab, the caption and the taskbar show it: its first [`TITLE_MAX`] chars without
/// control characters, bidi controls or zero-width characters.
fn shown_title(t: &str) -> String {
    let format = |c: char| matches!(c, '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    t.chars()
        .filter(|&c| !c.is_control() && !format(c))
        .take(TITLE_MAX)
        .collect()
}

/// Whether `program` is a login shell `shells` (`/etc/shells`) lists, by its file name.
fn is_shell(program: &str, shells: &str) -> bool {
    let name = |p: &str| Path::new(p).file_name().map(|n| n.to_owned());
    let Some(program) = name(program) else {
        return false;
    };
    (shells.lines())
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .any(|l| name(l).as_ref() == Some(&program))
}

/// Whether a shell given `args` runs a command (`-c`, `-lc`) and never waits at a prompt.
fn runs_command(args: &[String]) -> bool {
    (args.iter())
        .take_while(|a| a.starts_with('-'))
        .any(|a| !a.starts_with("--") && a.ends_with('c'))
}

/// Folder `dir`'s name as a tab label; `/` for the root.
fn folder_label(dir: &Path) -> String {
    dir.file_name()
        .map_or_else(|| "/".to_owned(), |n| shown_title(&n.to_string_lossy()))
}

/// How many host ticks after the PTY's last news a tab rereads its foreground, so a program
/// that starts without printing still names the tab.
const FG_CHECKS: u8 = 10;

/// The process group holding a tab's foreground while it is not the shell: the group leader's
/// command ([`cwd::command`]), and the title it set while it held the foreground.
struct Fg {
    pgrp: u32,
    name: String,
    title: Option<String>,
}

/// The shells of this process's tabs still running, read off the main thread by [`any_busy`].
static SHELLS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Whether a program other than its shell holds the foreground in any tab of this process, as
/// [`Tab::busy`] reads it.
pub fn any_busy() -> bool {
    let shells = SHELLS.lock().unwrap_or_else(|e| e.into_inner());
    shells
        .iter()
        .any(|&pid| cwd::needs_confirm(cwd::fg_pgrp(pid), pid))
}

fn forget_shell(pid: u32) {
    SHELLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|&p| p != pid);
}

pub struct Tab {
    term: Arc<FairMutex<Term<Proxy>>>,
    notifier: Notifier,
    inbox: Arc<Mutex<Inbox>>,
    /// The title the shell set, else its name.
    title: String,
    program: String,
    /// The tab runs a shell ([`is_shell`]) without a command of its own ([`runs_command`]), which
    /// [`Tab::label`] names by its folder when idle.
    shell: bool,
    fg: Option<Fg>,
    /// Host ticks left in which to reread the foreground ([`FG_CHECKS`]).
    fg_checks: u8,
    window: Cell<WindowSize>,
    /// The row resizes hold on top, from [`crate::reflow::resize`].
    reflow: Cell<Option<crate::reflow::Held>>,
    exit: Option<i32>,
    pid: u32,
    /// The directory the shell last reported with OSC 7, unchecked.
    osc7: Arc<Mutex<Option<PathBuf>>>,
    /// The OSC 8 links the PTY thread passed on since the last [`links::sweep`].
    links: Arc<AtomicUsize>,
    search: RefCell<Option<Search>>,
    /// Every write handed to the PTY, for the tests to read back.
    #[cfg(test)]
    pub written: RefCell<Vec<Vec<u8>>>,
}

impl Tab {
    /// Start `launch` in `cwd` on a PTY of `size` (cols, rows) whose cells are `cell` device px;
    /// `waker` fires whenever the PTY thread has news.
    pub fn spawn(
        launch: &Launch,
        cwd: Option<PathBuf>,
        size: (usize, usize),
        cell: (i32, i32),
        waker: Waker,
    ) -> io::Result<Tab> {
        let mut program = std::env::var("SHELL").unwrap_or_default();
        let mut command = false;
        let shell = launch.argv.clone().filter(|c| !c.is_empty()).map(|c| {
            let mut words = c.into_iter().map(|w| w.to_string_lossy().into_owned());
            program = words.next().unwrap_or_default();
            let args: Vec<String> = words.collect();
            command = runs_command(&args);
            Shell::new(program.clone(), args)
        });
        let shells = std::fs::read_to_string("/etc/shells").unwrap_or_default();
        let shell_tab = !command && is_shell(&program, &shells);
        let program = launch.name.clone().unwrap_or_else(|| {
            Path::new(&program)
                .file_name()
                .map_or_else(|| tr!("tab-name"), |n| n.to_string_lossy().into_owned())
        });
        let options = tty::Options {
            shell,
            working_directory: cwd,
            drain_on_exit: true,
            env: [
                ("TERM".into(), "xterm-256color".into()),
                ("COLORTERM".into(), "truecolor".into()),
            ]
            .into(),
        };
        let window = window_size(size, cell);
        let pty = tty::new(&options, window, 0)?;
        let pid = pty.child().id();
        let osc7 = Arc::new(Mutex::new(None));
        let reader = cwd::Reader::new(pty.file().try_clone()?, pid, cwd::hostname(), osc7.clone());
        let links = reader.opened();
        let pty = Watched { pty, reader };
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let proxy = Proxy {
            inbox: inbox.clone(),
            waker,
        };
        let term = Term::new(
            Config::default(),
            &TermSize::new(size.0, size.1),
            proxy.clone(),
        );
        let term = Arc::new(FairMutex::new(term));
        let event_loop = EventLoop::new(term.clone(), proxy, pty, true, false)?;
        let notifier = Notifier(event_loop.channel());
        event_loop.spawn();
        SHELLS.lock().unwrap_or_else(|e| e.into_inner()).push(pid);
        Ok(Tab {
            term,
            notifier,
            inbox,
            title: program.clone(),
            program,
            shell: shell_tab,
            fg: None,
            fg_checks: 0,
            window: Cell::new(window),
            reflow: Cell::new(None),
            exit: None,
            pid,
            osc7,
            links,
            #[cfg(test)]
            written: RefCell::default(),
            search: RefCell::new(None),
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// The directory a new tab opened from this one starts in ([`cwd::start_dir`]).
    pub fn cwd(&self) -> Option<PathBuf> {
        cwd::start_dir(self.osc7.lock().unwrap().clone(), self.pid)
    }

    /// Its shell's directory, read without touching the file system it is on; None once the
    /// shell has ended.
    pub fn dir(&self) -> Option<PathBuf> {
        self.exit.is_none().then(|| cwd::cwd_of(self.pid)).flatten()
    }

    /// Whether a program other than the shell holds the foreground, so closing asks first.
    pub fn busy(&self) -> bool {
        self.exit.is_none() && cwd::needs_confirm(cwd::fg_pgrp(self.pid), self.pid)
    }

    /// The grid in cells, (cols, rows).
    #[cfg(test)]
    pub fn size(&self) -> (usize, usize) {
        use alacritty_terminal::grid::Dimensions;
        let t = self.term.lock();
        (t.columns(), t.screen_lines())
    }

    /// Run `f` on the terminal, locked.
    pub fn with_term<R>(&self, f: impl FnOnce(&mut Term<Proxy>) -> R) -> R {
        f(&mut self.term.lock())
    }

    pub fn selection(&self) -> Option<String> {
        self.term.lock().selection_to_string()
    }

    pub fn program(&self) -> &str {
        &self.program
    }

    pub fn write(&self, bytes: Cow<'static, [u8]>) {
        #[cfg(test)]
        self.written.borrow_mut().push(bytes.to_vec());
        self.notifier.notify(bytes);
    }

    pub fn resize(&self, size: (usize, usize), cell: (i32, i32)) {
        let to = TermSize::new(size.0, size.1);
        let held = crate::reflow::resize(&mut self.term.lock(), to, self.reflow.get());
        self.reflow.set(held);
        let window = window_size(size, cell);
        self.window.set(window);
        let _ = self.notifier.0.send(Msg::Resize(window));
    }

    /// Scrollback and cursor style from `s`.
    pub fn configure(&self, s: &Settings) {
        let shape = match s.cursor {
            Cursor::Block => TermCursor::Block,
            Cursor::Bar => TermCursor::Beam,
            Cursor::Underline => TermCursor::Underline,
        };
        self.term.lock().set_options(Config {
            scrolling_history: s.scrollback,
            default_cursor_style: CursorStyle {
                shape,
                blinking: s.blink,
            },
            ..Config::default()
        });
    }

    /// The view into `out`, the cells of link `hover` underlined.
    pub fn snapshot(&self, scheme: &Scheme, hover: Option<&Hyperlink>, out: &mut Snapshot) {
        let term = self.term.lock();
        let marks = match self.search.borrow_mut().as_mut() {
            Some(s) => s.marks(&term),
            None => Marks::default(),
        };
        crate::snapshot::fill_marked(&term, scheme, &marks, hover, out);
    }

    /// The link of the viewport's cell (`col`, `row`).
    pub fn link_at(&self, (col, row): (usize, usize)) -> Option<Hyperlink> {
        use alacritty_terminal::grid::Dimensions;
        let term = self.term.lock();
        if col >= term.columns() || row >= term.screen_lines() {
            return None;
        }
        let line = Line(row as i32 - term.grid().display_offset() as i32);
        term.grid()[Point::new(line, Column(col))].hyperlink()
    }

    /// The text around the viewport's cell (`col`, `row`), the rows it wraps over joined, and where
    /// the cell's character is in it, counted in characters. Reaches [`links::URI_MAX`] cells and
    /// more past the cell's row either way.
    pub fn text_at(&self, (col, row): (usize, usize)) -> Option<(String, usize)> {
        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::term::cell::Flags;
        let term = self.term.lock();
        let grid = term.grid();
        let cols = grid.columns();
        if col >= cols || row >= grid.screen_lines() {
            return None;
        }
        let wraps = |line: i32| {
            let last = &grid[Line(line)][Column(cols - 1)];
            last.flags.contains(Flags::WRAPLINE)
        };
        let at = row as i32 - grid.display_offset() as i32;
        let reach = (links::URI_MAX / cols) as i32 + 1;
        let (mut first, mut last) = (at, at);
        while first > (at - reach).max(grid.topmost_line().0) && wraps(first - 1) {
            first -= 1;
        }
        while last < (at + reach).min(grid.bottommost_line().0) && wraps(last) {
            last += 1;
        }
        let (mut text, mut chars, mut found) = (String::new(), 0, 0);
        for line in first..=last {
            for (i, cell) in grid[Line(line)].into_iter().enumerate() {
                let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
                if !cell.flags.intersects(spacer) {
                    text.push(cell.c);
                    text.extend(cell.zerowidth().into_iter().flatten());
                    chars += 1 + cell.zerowidth().map_or(0, <[char]>::len);
                }
                if (line, i) == (at, col) {
                    found = chars.saturating_sub(1);
                }
            }
        }
        Some((text, found))
    }

    /// Step to the next match of `text` and scroll to it; a new query starts from the view's edge.
    /// False when nothing matches.
    pub fn find(&self, text: &str, match_case: bool, down: bool) -> bool {
        let mut search = self.search.borrow_mut();
        if !search.as_ref().is_some_and(|s| s.is_for(text, match_case)) {
            *search = Search::new(text, match_case);
        }
        match search.as_mut() {
            Some(s) => s.step(&mut self.term.lock(), down),
            None => false,
        }
    }

    #[cfg(test)]
    pub fn searching(&self) -> bool {
        self.search.borrow().is_some()
    }

    /// Select the current match while it still holds; its text.
    pub fn select_match(&self) -> Option<String> {
        let mut term = self.term.lock();
        let mut search = self.search.borrow_mut();
        search.as_mut()?.select_current(&mut term).then_some(())?;
        term.selection_to_string()
    }

    /// Stop highlighting matches.
    pub fn end_find(&self) {
        *self.search.borrow_mut() = None;
    }

    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    pub fn scroll(&self, by: Scroll) {
        self.term.lock().scroll_display(by);
    }

    pub fn scrollback(&self) -> Scrollback {
        crate::snapshot::scrollback(&self.term.lock())
    }

    /// Scroll the view to `offset` rows back from the newest.
    pub fn scroll_to(&self, offset: usize) {
        let mut term = self.term.lock();
        let by = offset as i32 - term.grid().display_offset() as i32;
        term.scroll_display(Scroll::Delta(by));
    }

    /// Carry out what the PTY thread queued: title changes, the program's queries (answered in
    /// `scheme`'s colours), and its exit. Returns its bell and clipboard stores, or None when the
    /// PTY thread had nothing since the last pump, so the screen is as last drawn.
    pub fn pump(&mut self, scheme: &Scheme) -> Option<Pumped> {
        let (title, replies, pumped, status, exited) = {
            let mut inbox = self.inbox.lock().unwrap();
            if !std::mem::take(&mut inbox.news) {
                return None;
            }
            (
                inbox.title.take(),
                std::mem::take(&mut inbox.replies),
                Pumped {
                    bell: std::mem::take(&mut inbox.bell),
                    copied: std::mem::take(&mut inbox.copied),
                },
                inbox.status,
                inbox.exited,
            )
        };
        self.fg_checks = FG_CHECKS;
        if let Some(t) = title {
            self.read_fg();
            let t = t.filter(|t| !t.is_empty());
            match &mut self.fg {
                Some(fg) => fg.title = t,
                None => self.title = t.unwrap_or(self.program.clone()),
            }
        }
        for answer in replies {
            let text = match answer {
                Answer::Text(s) => s,
                Answer::Colour(i, f) => f(self.colour(i, scheme)),
                Answer::Size(f) => f(self.window.get()),
            };
            self.write(text.into_bytes().into());
        }
        if exited {
            self.exit = Some(status.unwrap_or(0));
            forget_shell(self.pid);
        }
        if self.links.load(Ordering::Relaxed) >= links::SWEEP_AT {
            links::sweep(&mut self.term.lock(), &self.links);
        }
        Some(pumped)
    }

    fn colour(&self, i: usize, scheme: &Scheme) -> Rgb {
        if let Some(set) = self.term.lock().colors()[i] {
            return set;
        }
        let ours = match i {
            0..256 => crate::snapshot::indexed(i as u8, scheme),
            i if i == NamedColor::Background as usize => scheme.bg,
            i if i == NamedColor::Cursor as usize => scheme.accents.cursor,
            _ => scheme.fg,
        };
        Rgb {
            r: ours.r,
            g: ours.g,
            b: ours.b,
        }
    }

    #[cfg(test)]
    pub fn history(&self) -> usize {
        use alacritty_terminal::grid::Dimensions;
        self.term.lock().history_size()
    }

    /// The process's exit code once it has exited.
    pub fn exited(&self) -> Option<i32> {
        self.exit
    }

    /// The foreground program's title, else its command ([`cwd::command`]), while it is not the
    /// shell; else the shell's title.
    pub fn title(&self) -> &str {
        match &self.fg {
            Some(fg) => fg.title.as_deref().unwrap_or(&fg.name),
            None => &self.title,
        }
    }

    /// What the tab strip calls the tab: the folder's name while its shell holds the
    /// foreground, else [`Tab::title`].
    pub fn label(&self) -> String {
        let idle = self.shell && self.fg.is_none();
        match idle.then(|| self.dir()).flatten() {
            Some(dir) => folder_label(&dir),
            None => self.title().to_owned(),
        }
    }

    /// Whether a host tick should still reread the foreground ([`Tab::fg_tick`]).
    pub fn checks_fg(&self) -> bool {
        self.fg_checks > 0
    }

    /// One of the [`FG_CHECKS`] host ticks after the PTY's news: reread the foreground.
    pub fn fg_tick(&mut self) {
        self.fg_checks = self.fg_checks.saturating_sub(1);
        self.read_fg();
    }

    /// Note which process group holds the foreground and its leader's command, read each time
    /// since the leader may exec after the fork (`nice vim`). A new group keeps no title from the
    /// last; the same group keeps its command once its leader has exited, which leaves a name but
    /// no arguments until the shell reaps it.
    fn read_fg(&mut self) {
        let pgrp = (self.exit.is_none())
            .then(|| cwd::fg_pgrp(self.pid))
            .flatten()
            .filter(|&g| g != self.pid);
        let last = self.fg.take().filter(|f| Some(f.pgrp) == pgrp);
        self.fg = pgrp.and_then(|pgrp| {
            let args = cwd::args(pgrp);
            let name = cwd::comm(pgrp).map(|n| shown_title(&cwd::command(&n, &args)));
            let (name, title) = match last {
                Some(f) => (name.filter(|_| !args.is_empty()).unwrap_or(f.name), f.title),
                None => (name?, None),
            };
            Some(Fg { pgrp, name, title })
        });
    }
}

impl Drop for Tab {
    /// The event loop ends and drops the PTY, which hangs up on the program.
    fn drop(&mut self) {
        forget_shell(self.pid);
        let _ = self.notifier.0.send(Msg::Shutdown);
    }
}

/// The PTY with its reads passed through [`cwd::Reader`].
struct Watched {
    pty: Pty,
    reader: cwd::Reader,
}

impl EventedReadWrite for Watched {
    type Reader = cwd::Reader;
    type Writer = File;

    unsafe fn register(
        &mut self,
        poll: &Arc<Poller>,
        interest: polling::Event,
        mode: PollMode,
    ) -> io::Result<()> {
        // SAFETY: the caller's contract passes through unchanged to the PTY it wraps.
        unsafe { self.pty.register(poll, interest, mode) }
    }

    fn reregister(
        &mut self,
        poll: &Arc<Poller>,
        interest: polling::Event,
        mode: PollMode,
    ) -> io::Result<()> {
        self.pty.reregister(poll, interest, mode)
    }

    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        self.pty.deregister(poll)
    }

    fn reader(&mut self) -> &mut cwd::Reader {
        &mut self.reader
    }

    fn writer(&mut self) -> &mut File {
        self.pty.writer()
    }
}

impl EventedPty for Watched {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.pty.next_child_event()
    }
}

impl OnResize for Watched {
    fn on_resize(&mut self, size: WindowSize) {
        self.pty.on_resize(size);
    }
}

fn window_size(size: (usize, usize), cell: (i32, i32)) -> WindowSize {
    let clamp = |v: usize| u16::try_from(v).unwrap_or(u16::MAX);
    let px = |v: i32| u16::try_from(v.max(1)).unwrap_or(u16::MAX);
    WindowSize {
        num_cols: clamp(size.0),
        num_lines: clamp(size.1),
        cell_width: px(cell.0),
        cell_height: px(cell.1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_is_known_by_its_file_name_in_the_shells_list() {
        let shells = "# /etc/shells\n/bin/sh\n/usr/bin/bash\n/usr/bin/fish\n";
        assert!(is_shell("/bin/bash", shells));
        assert!(is_shell("fish", shells));
        assert!(!is_shell("/usr/bin/htop", shells));
        assert!(!is_shell("", shells));
    }

    #[test]
    fn a_shell_given_a_command_is_known_by_its_options() {
        let runs =
            |args: &[&str]| runs_command(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        assert!(runs(&["-c", "make"]) && runs(&["-lc", "make"]) && runs(&["-l", "-c", "make"]));
        assert!(!runs(&[]) && !runs(&["-l"]) && !runs(&["--rc"]) && !runs(&["-l", "notes -c"]));
    }

    #[test]
    fn an_idle_tab_is_labelled_by_its_folder_s_name() {
        assert_eq!(folder_label(Path::new("/srv/projects")), "projects");
        assert_eq!(folder_label(Path::new("/")), "/");
    }

    #[test]
    fn a_title_loses_its_control_characters() {
        assert_eq!(shown_title("a\nb\u{9b}c\td"), "abcd");
    }

    #[test]
    fn a_title_loses_its_bidi_and_zero_width_characters() {
        assert_eq!(
            shown_title("a\u{202e}b\u{200b}c\u{2066}d\u{feff}e\u{61c}"),
            "abcde"
        );
    }

    #[test]
    fn a_bell_inside_the_gap_of_a_rung_one_stays_quiet() {
        let (mut last, t) = (None, Instant::now());
        assert!(rings(&mut last, t), "the first bell rings");
        assert!(!rings(&mut last, t + BELL_GAP / 2), "inside the gap");
        assert!(rings(&mut last, t + BELL_GAP), "the gap has passed");
        assert!(
            !rings(&mut last, t + BELL_GAP + BELL_GAP / 2),
            "the gap runs from the last bell that rang"
        );
    }

    #[test]
    fn a_store_over_the_cap_is_dropped() {
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let proxy = Proxy {
            inbox: inbox.clone(),
            waker: Waker::noop(),
        };
        let store = |n| TermEvent::ClipboardStore(ClipboardType::Clipboard, "x".repeat(n));
        proxy.send_event(store(STORE_MAX + 1));
        assert_eq!(inbox.lock().unwrap().copied.clipboard, None);
        proxy.send_event(store(STORE_MAX));
        let kept = inbox
            .lock()
            .unwrap()
            .copied
            .clipboard
            .as_ref()
            .map(String::len);
        assert_eq!(kept, Some(STORE_MAX));
    }

    #[test]
    fn a_title_of_four_byte_chars_is_cut_to_256_chars() {
        let shown = shown_title(&"\u{1F600}".repeat(1024));
        assert_eq!(shown.chars().count(), 256);
    }
}
