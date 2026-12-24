//! Terminal: `reprise-terminal [--working-directory=DIR] [-e prog args...]`, a tabbed terminal
//! window in DIR, else the inherited cwd. Session restore starts it again with its open tab's
//! folder.
//! With the tabs in the caption each tab is a window of its own; the program ends with its last
//! window.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("terminal");

mod chrome;
mod cwd;
mod drop;
mod escapes;
mod find;
mod home;
mod keys;
mod links;
mod newtab;
mod options;
mod pointer;
mod reflow;
mod schemes;
mod settings;
mod snapshot;
mod sshhosts;
mod tab;
mod tabs;
mod urls;

use std::ffi::OsString;
use std::path::PathBuf;
use std::rc::Rc;

use alacritty_terminal::grid::Scroll;
use alacritty_terminal::term::TermMode;
use repriseapp::asks::{Answer, Asks};
use repriseapp::keys::{form_clipboard, form_input, sheet_input};
use repriseapp::oneshot::{self, MsgBox, NoticeBox};
use repriseapp::{App, Child, Ctx, Event, KeyInput, MAIN, Reply, WinId};
use reprisekit::access::{ROOT, Tree};
use reprisekit::classic::widgets::ScrollHit;
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::msgbox::{Fields, Message};
use reprisekit::controls::scrollbar::RowBar;
use reprisekit::controls::termgrid::{
    self, CursorShape, Metrics, Scrollback, Snapshot, Transcript,
};
use reprisekit::controls::{finddlg, fontdlg, form, propsheet, tabstrip, toolbar};
use reprisekit::interfaces::interface_of;
use reprisekit::look::Paint;
use reprisekit::pointer::Lit;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::textedit::TextSpot;
use reprisekit::theme::{Color, FontConfig, Theme, text_px};
use reprisekit::tr;

use crate::chrome::Chrome;
use crate::keys::Shortcut;
use crate::newtab::{Choice, Launch, Runs};
use crate::options::{Options, Outcome};
use crate::schemes::Scheme;
use crate::settings::{Change, Settings, State, TabPosition};
use crate::tab::Tab;
use crate::tabs::Tabs;

/// The monospace faces tried after `[font]`, in order.
pub const FONTS: [&str; 3] = ["Lucida Console", "Liberation Mono", "DejaVu Sans Mono"];
/// The grid a new window opens at, in cells.
const OPEN_CELLS: (i32, i32) = (80, 24);
/// The text sizes zoom stays between, px.
const ZOOM: (u32, u32) = (6, 72);
/// The sizes the settings hold, in points: those inside [`ZOOM`].
const SIZE_PT: (u32, u32) = (5, 54);
const OPTIONS: WinId = WinId::named("options");
const PROFILE: WinId = WinId::named("profile");
const FONT: WinId = WinId::named("font");
const FIND: WinId = WinId::named("find");

/// What a box over a window is asking about or telling.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Asking {
    /// Closing the tab whose program has this pid.
    Tab(u32),
    Window(WinId),
    /// A multi-line paste into the tab whose program has this pid.
    Paste {
        pid: u32,
        text: String,
    },
    /// Find's search found nothing.
    NotFound,
    /// What failed, with OK alone.
    Told,
}

impl Asking {
    fn pid(&self) -> Option<u32> {
        match *self {
            Asking::Tab(pid) | Asking::Paste { pid, .. } => Some(pid),
            Asking::Window(_) | Asking::NotFound | Asking::Told => None,
        }
    }
}

/// How many of a paste's lines its question shows, and how many chars of each.
const PASTE_SHOWN: (usize, usize) = (5, 60);

/// One window's own state: its tabs, its chrome and what it last drew.
struct Pane {
    tabs: Tabs,
    scale: i32,
    /// The grid (cols, rows) and cell (device px) last handed to the tabs.
    fitted: Option<((usize, usize), (i32, i32))>,
    snap: Snapshot,
    transcript: Transcript,
    /// The canvas size and scale last drawn into; another one comes cleared.
    drawn: (u32, u32, i32),
    /// The cursor as last drawn.
    shown: (usize, usize, CursorShape),
    focused: bool,
    chrome: Chrome,
    mouse: pointer::Mouse,
    bar: RowBar,
    /// The scrollback bar as last drawn.
    bar_drawn: Option<(Scrollback, Lit<ScrollHit>)>,
    /// The next frame draws everything and damages the whole canvas.
    full: bool,
    /// Its tabs are windows of one caption tab group, one tab each, rather than a strip under
    /// the toolbar. Fixed when the window opens.
    caption: bool,
    /// The window whose caption tab group this one joins as it opens.
    leader: Option<WinId>,
    /// The client size last drawn at, logical px: what a window opened from this one takes.
    size: (i32, i32),
    /// The boxes over this window.
    asks: Asks<Asking>,
}

impl Pane {
    /// The pane of window `id`.
    fn new(id: WinId, caption: bool, leader: Option<WinId>) -> Pane {
        let black = Color::rgb(0, 0, 0);
        Pane {
            tabs: Tabs::new(),
            scale: 1,
            fitted: None,
            snap: Snapshot::new(0, 0, black, black),
            transcript: Transcript::default(),
            drawn: (0, 0, 0),
            shown: (0, 0, CursorShape::Hidden),
            focused: false,
            chrome: Chrome::new(),
            mouse: pointer::Mouse::default(),
            bar: RowBar::default(),
            bar_drawn: None,
            full: true,
            caption,
            leader,
            size: (0, 0),
            asks: Asks::new(id.named_in("confirm")).over(id),
        }
    }
}

struct Terminal {
    settings: Settings,
    cmd: Option<Vec<OsString>>,
    /// The folder the first tab starts in.
    dir: Option<PathBuf>,
    waker: Option<repriseapp::Waker>,
    font: TextRenderer,
    /// The font size at 100% text, zoomed, px.
    px: u32,
    /// `[accessibility] text_size` in percent as last fitted: the cells grow by it.
    text_size: u32,
    /// Cell metrics and the scale and size they were taken at.
    metrics: ((i32, u32), Metrics),
    /// The window the event or draw at hand is for (`enter`); the others wait in `parked`.
    w: Pane,
    cur: WinId,
    parked: Vec<(WinId, Pane)>,
    /// The open windows, in tab order as they opened.
    order: Vec<WinId>,
    /// The compositor joins windows into caption tab groups (`repriseapp::tab_groups`).
    tab_groups: bool,
    /// The last event's text and form theme, which the boxes are sized with.
    forms: Option<(Rc<TextRenderer>, Theme)>,
    options: Option<Options>,
    options_on: WinId,
    find: Option<form::Form>,
    /// The window Find searches and sits over.
    find_on: WinId,
    last_find: find::Query,
    config: PathBuf,
    /// The settings file's mtime when last loaded or written.
    loaded: Option<std::time::SystemTime>,
    /// Reads and writes the settings and state files off the loop.
    home: home::Home,
    /// While the start's settings read has not landed: what Apply changed since, written onto
    /// the file's settings once it does.
    unread: Option<Change>,
    /// What could not be written: it stays in force and is written with the next change.
    unsaved: Change,
    state_path: PathBuf,
    /// The state file did not answer at start, so quit leaves it as it is.
    state_unread: bool,
    /// Quit came while `home` still held a write: the windows are hidden and the program ends
    /// on the wake that finds it written.
    closing: bool,
    /// The client size of the window as the user last sized it.
    window: Option<(i32, i32)>,
    /// When the bell last rang ([`tab::rings`]).
    last_bell: Option<std::time::Instant>,
    /// The text of a sweep a cover ended, offered as the primary selection with the next reply.
    primary: Option<String>,
    /// The look in its dark mode, which a dark console's scrollbar draws in; tests put their own in.
    dark_theme: fn() -> Option<Theme>,
    /// File links clicked open, each waiting for the token its reply asked for.
    files: std::collections::VecDeque<PathBuf>,
    /// What failed where no box can go up, told after the next event.
    tells: Vec<String>,
}

/// The arguments after `-e`, the program to run instead of the login shell.
fn command(args: impl Iterator<Item = OsString>) -> Option<Vec<OsString>> {
    let mut args = args.skip_while(|a| a != "-e");
    args.next()?;
    Some(args.collect()).filter(|c: &Vec<OsString>| !c.is_empty())
}

const WORKING_DIRECTORY: &str = "--working-directory=";

/// The folder `--working-directory=` names before any `-e`.
fn working_directory(args: &[OsString]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let dir = (args.iter().take_while(|a| *a != "-e"))
        .find_map(|a| a.as_bytes().strip_prefix(WORKING_DIRECTORY.as_bytes()))?;
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(dir))).filter(|d| !d.as_os_str().is_empty())
}

fn load_font(s: &Settings) -> TextRenderer {
    let family: Vec<String> = std::iter::once(s.font.as_str())
        .filter(|f| !f.is_empty())
        .chain(FONTS)
        .map(str::to_owned)
        .collect();
    let cfg = |antialias| FontConfig {
        family: family.clone(),
        size_px: s.size_px(),
        antialias,
        italic: false,
        full_hinting: false,
        shell_dlg: None,
        face_scale: Vec::new(),
    };
    // Lucida Console draws hinted monochrome; any other face blotches that way at 13 px, so it is
    // antialiased.
    if s.font.is_empty() {
        let mono = TextRenderer::load(&cfg(false));
        if mono.has_face(FONTS[0]) {
            return mono;
        }
    }
    TextRenderer::load(&cfg(true))
}

/// The face an empty `font` setting draws in: the first of [`FONTS`] installed.
fn default_face() -> String {
    let families = reprisekit::text::families();
    let installed = FONTS.into_iter().find(|f| families.iter().any(|i| i == f));
    installed.unwrap_or(FONTS[0]).to_owned()
}

/// The question a multi-line paste asks, with its first lines as they would arrive.
fn paste_question(text: &str) -> Message {
    let clean = keys::pasteable(text)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let lines: Vec<&str> = clean.lines().collect();
    let (rows, width) = PASTE_SHOWN;
    let shown: Vec<String> = lines
        .iter()
        .take(rows)
        .map(|l| match l.char_indices().nth(width) {
            Some((i, _)) => format!("{}...", &l[..i]),
            None => (*l).to_owned(),
        })
        .collect();
    Message::list_counted(&shown, lines.len().saturating_sub(rows), "...")
        .within(|lines| tr!("paste-question", lines = lines))
}

/// `s` with its text size inside [`SIZE_PT`].
fn in_range(s: Settings) -> Settings {
    Settings {
        size: s.size.clamp(SIZE_PT.0, SIZE_PT.1),
        ..s
    }
}

impl Terminal {
    /// The terminal at start, on the settings file as read within [`home::WAIT`]; past it on the
    /// defaults, taking the file's once the read lands.
    fn new(cmd: Option<Vec<OsString>>, dir: Option<PathBuf>) -> Terminal {
        let state = settings::state_path();
        Terminal::open(home::Home::new(), settings::path(), state, cmd, dir)
    }

    /// [`Terminal::new`] on the settings file `config` and the state file `state`, read on `home`.
    fn open(
        home: home::Home,
        config: PathBuf,
        state: PathBuf,
        cmd: Option<Vec<OsString>>,
        dir: Option<PathBuf>,
    ) -> Terminal {
        let read = home.read_settings(&config, None);
        let loaded = read.as_ref().and_then(|r| r.mtime);
        if read.is_none() {
            log::warn!(
                "{} does not answer; running on the defaults until it does",
                config.display()
            );
        }
        let file = read.as_ref().and_then(|r| r.settings.clone());
        let told = file.as_ref().and_then(|f| settings::told(&config, f));
        let settings = file.and_then(Result::ok).unwrap_or_default().settings;
        let text_size = repriseapp::start_text_size();
        let mut t = Terminal::with_home(home, settings, cmd, state, text_size);
        t.tells.extend(told);
        t.dir = dir;
        t.config = config;
        t.loaded = loaded;
        if read.is_none() {
            t.unread = Some(Change::default());
        }
        t
    }

    #[cfg(test)]
    fn with_state(
        settings: Settings,
        cmd: Option<Vec<OsString>>,
        state_path: PathBuf,
        text_size: u32,
    ) -> Terminal {
        Terminal::with_home(home::Home::new(), settings, cmd, state_path, text_size)
    }

    fn with_home(
        home: home::Home,
        settings: Settings,
        cmd: Option<Vec<OsString>>,
        state_path: PathBuf,
        text_size: u32,
    ) -> Terminal {
        let settings = in_range(settings);
        let font = load_font(&settings);
        let px = settings.size_px();
        let font_px = text_px(px, text_size);
        let metrics = termgrid::metrics(&font, font_px, 1);
        let kept = home.state(&state_path);
        Terminal {
            settings,
            cmd,
            dir: None,
            waker: None,
            font,
            px,
            text_size,
            metrics: ((1, font_px), metrics),
            w: Pane::new(MAIN, false, None),
            cur: MAIN,
            parked: Vec::new(),
            order: vec![MAIN],
            tab_groups: false,
            forms: None,
            options: None,
            options_on: MAIN,
            find: None,
            find_on: MAIN,
            last_find: find::Query::default(),
            config: settings::path(),
            loaded: None,
            window: kept.as_ref().and_then(|s| s.window),
            home,
            unread: None,
            unsaved: Change::default(),
            state_path,
            state_unread: kept.is_none(),
            closing: false,
            last_bell: None,
            primary: None,
            dark_theme: repriseapp::dark_theme,
            files: Default::default(),
            tells: Vec::new(),
        }
    }

    /// Leave the program, keeping the window's size for the next run. While `home` holds a
    /// write the windows are hidden, and the program ends on the wake that finds it written.
    fn quit(&mut self) -> Reply {
        if self.window.is_some() && !self.state_unread && !self.closing {
            let state = State {
                window: self.window,
            };
            self.home.save_state(&self.state_path, state);
        }
        if self.home.idle() {
            self.take_failed();
            if self.tells.is_empty() {
                return Reply {
                    quit: true,
                    ..Default::default()
                };
            }
            // The window stays, or comes back, under the box that tells.
            self.closing = false;
            self.order = vec![self.cur];
            (self.find, self.options) = (None, None);
            self.w.tabs.list.clear();
            return Reply::redraw_all();
        }
        if !std::mem::replace(&mut self.closing, true) {
            log::warn!("home does not answer; Terminal ends once its files are written");
            // Hangs up on the programs, as the exit would.
            self.w.tabs.list.clear();
        }
        Reply::redraw_all()
    }

    /// The opacity of the grid's background: see-through only where the frame is glass.
    fn background_alpha(&self, theme: &Theme) -> u8 {
        let glass = reprisekit::look::client_glass(theme, true).is_some();
        if glass && self.settings.see_through {
            (u32::from(self.settings.opacity.min(100)) * 255 / 100) as u8
        } else {
            255
        }
    }

    /// Whether the Options sheet's shell field names no program, which leaves the sheet open on it
    /// under a box that says so.
    fn refuses_shell(&mut self, ctx: &mut Ctx) -> bool {
        let Some(o) = self.options.as_mut().filter(|o| o.dirty()) else {
            return false;
        };
        let shell = o.settings().shell;
        if shell.is_empty() || self.home.has_program(&shell) {
            return false;
        }
        let text = tr!("shell-refused", program = newtab::shown(&shell));
        o.refuse_shell(text, ctx.box_icon(repriseapp::ERROR_ICON));
        true
    }

    /// Open the Options sheet on the settings in force; an open one, or the box open over it,
    /// is brought forward with the keyboard.
    fn open_options(&mut self) -> Reply {
        self.options_on = self.cur;
        let raise = match &self.options {
            Some(o) if o.told.is_shown() => o.told.win(),
            None => {
                self.options = Some(Options::new(&self.settings, &default_face()));
                None
            }
            Some(o) => Some(o.front()),
        };
        Reply {
            raise,
            ..Reply::redraw_all()
        }
    }

    /// Take `change` for every open tab and the window, and keep it in the settings file. Before
    /// the start's read lands it is held back, and written once it does.
    fn apply(&mut self, change: Change) {
        let live = change.onto(&self.settings);
        match &mut self.unread {
            Some(held) => {
                held.add(change);
                self.take(live);
            }
            None => self.write(change, live),
        }
    }

    /// Puts `live` in force and writes `change`. A file that came to hold other settings
    /// meanwhile has them taken with it.
    fn write(&mut self, change: Change, live: Settings) {
        self.take_failed();
        let mut all = std::mem::take(&mut self.unsaved);
        all.add(change);
        match (self.home).write_settings(self.config.clone(), all, live.clone()) {
            home::Write::Done(settings, mtime) => {
                self.loaded = mtime;
                self.take(settings);
            }
            home::Write::Failed => self.take(live),
            home::Write::Late => {
                self.loaded = None;
                self.take(live);
            }
        }
    }

    /// Whether there was anything to tell.
    fn tell_all(&mut self, ctx: &mut Ctx) -> bool {
        let tells = std::mem::take(&mut self.tells);
        let told = !tells.is_empty();
        for text in tells {
            self.tell(tr!("title"), text, ctx);
        }
        told
    }

    /// Tells why settings were not written, and keeps them for the next write.
    fn take_failed(&mut self) {
        for (mut change, why) in self.home.failed() {
            // A later change of the same key may have been written meanwhile.
            change.want = self.settings.clone();
            self.unsaved.add(change);
            let file = settings::shown(&self.config);
            (self.tells).push(tr!("settings-not-saved", file = file, why = why));
        }
    }

    /// Another process may have saved the settings: take the file's when its mtime moved and it
    /// parses. True when settings were taken. Past [`home::WAIT`] the read is taken on a wake.
    fn reload(&mut self) -> bool {
        match self.home.read_settings(&self.config, self.loaded) {
            Some(read) => self.reloaded(read),
            None => false,
        }
    }

    /// Takes the settings `read` found; true when settings were taken.
    fn reloaded(&mut self, read: home::Read) -> bool {
        self.take_failed();
        if let Some(held) = self.unread.take() {
            return self.first_read(read, held);
        }
        let Some(settings) = read.settings else {
            return false;
        };
        if read.mtime == self.loaded {
            return false;
        }
        self.loaded = read.mtime;
        match settings {
            Ok(l) if l.dropped.is_empty() => {
                self.unsaved.yield_to(&l.settings);
                self.take(self.unsaved.onto(&l.settings));
                true
            }
            unread => {
                log::warn!(
                    "{}: not read whole: {:?}; keeping the settings in force",
                    self.config.display(),
                    unread.map(|l| l.dropped)
                );
                false
            }
        }
    }

    /// The start's settings read landed: the file's settings, with what Apply changed since
    /// written onto them.
    fn first_read(&mut self, read: home::Read, held: Change) -> bool {
        self.loaded = read.mtime;
        let told = (read.settings.as_ref()).and_then(|r| settings::told(&self.config, r));
        self.tells.extend(told);
        let file = read.settings.and_then(Result::ok).map(|l| l.settings);
        match file {
            file if !held.is_empty() => {
                let live = held.onto(&file.unwrap_or_default());
                self.write(held, live);
            }
            Some(s) => self.take(s),
            None => return false,
        }
        true
    }

    fn take(&mut self, s: Settings) {
        let s = in_range(s);
        let font = (s.font.as_str(), s.size) != (self.settings.font.as_str(), self.settings.size);
        self.settings = s;
        if font {
            self.font = load_font(&self.settings);
            self.px = self.settings.size_px();
            self.metrics.0 = (0, 0);
        }
        for p in panes_mut(&mut self.w, &mut self.parked) {
            for t in &p.tabs.list {
                t.configure(&self.settings);
            }
            p.full = true;
        }
    }

    /// Whether a window opened now keeps its tabs in the caption: the setting asks for it and
    /// the compositor can; the strip under the toolbar otherwise.
    fn caption_mode(&self) -> bool {
        self.settings.tab_position == TabPosition::Caption && self.tab_groups
    }

    fn scheme(&self, theme: &Theme) -> Scheme {
        schemes::scheme(&self.settings.scheme, interface_of(theme))
    }

    /// The cells' font size: the zoomed size at the text size, px.
    fn font_px(&self) -> u32 {
        text_px(self.px, self.text_size)
    }

    /// Loads the cell font again and draws every window whole: the chrome takes the host's new
    /// UI font.
    fn reload_font(&mut self) {
        self.font = load_font(&self.settings);
        self.metrics.0 = (0, 0);
        for p in panes_mut(&mut self.w, &mut self.parked) {
            p.full = true;
        }
    }

    fn metrics(&mut self, scale: i32) -> Metrics {
        let px = self.font_px();
        if self.metrics.0 != (scale, px) {
            self.metrics = ((scale, px), termgrid::metrics(&self.font, px, scale));
        }
        self.metrics.1
    }

    /// Hand every tab the grid the client holds under the chrome, when it changed.
    fn fit(&mut self, ctx: &Ctx) {
        self.text_size = ctx.text_size;
        let m = self.metrics(self.w.scale);
        let (cols, rows) =
            termgrid::grid_size(&m, chrome::grid_rect(ctx, self.w.caption), self.w.scale);
        let want = ((cols.max(2), rows.max(1)), (m.cell_w, m.cell_h));
        if self.w.fitted != Some(want) {
            self.w.fitted = Some(want);
            for t in &self.w.tabs.list {
                t.resize(want.0, want.1);
            }
        }
    }

    fn spawn_tab(&mut self, launch: &Launch, cwd: Option<PathBuf>) -> std::io::Result<()> {
        let waker = self.waker.clone().ok_or(std::io::ErrorKind::NotConnected)?;
        let m = self.metrics.1;
        let open = (OPEN_CELLS.0 as usize, OPEN_CELLS.1 as usize);
        let (size, cell) = self.w.fitted.unwrap_or((open, (m.cell_w, m.cell_h)));
        let tab = Tab::spawn(launch, cwd, size, cell, waker)?;
        tab.configure(&self.settings);
        let label = tab.label();
        self.w.tabs.open(tab, label);
        Ok(())
    }

    /// A new tab running `choice`, in the open tab's directory.
    fn new_tab(&mut self, choice: &Choice, ctx: &mut Ctx) -> Reply {
        let launch = newtab::launch(choice, &self.settings);
        let cwd = self.w.tabs.current().and_then(Tab::cwd);
        let opened = match self.w.caption {
            true => self.new_pane(&launch, cwd),
            false => self.spawn_tab(&launch, cwd).map(|()| self.switched()),
        };
        opened.unwrap_or_else(|e| {
            let mut said = vec![launch.failed(&e)];
            if *choice == Choice::Shell && launch.argv.is_some() {
                said.push(tr!("start-shell-setting"));
            }
            self.tell(tr!("title"), said.join("\n\n"), ctx)
        })
    }

    /// A window of its own running `launch`, joining this window's caption tab group right
    /// after it.
    fn new_pane(&mut self, launch: &Launch, cwd: Option<PathBuf>) -> std::io::Result<Reply> {
        let leader = self.cur;
        let id = (1..)
            .map(repriseapp::window_id)
            .find(|id| !self.order.contains(id))
            .expect("a free window id");
        let mut pane = Pane::new(id, true, Some(leader));
        (pane.size, pane.fitted) = (self.w.size, self.w.fitted);
        self.parked.push((id, pane));
        let at = self
            .order
            .iter()
            .position(|&w| w == leader)
            .map_or(0, |i| i + 1);
        self.order.insert(at, id);
        self.enter(id);
        if let Err(e) = self.spawn_tab(launch, cwd) {
            self.drop_pane();
            self.enter(leader);
            return Err(e);
        }
        Ok(Reply::redraw_all())
    }

    /// Make `win`'s pane the one at hand; false when `win` is no terminal window.
    fn enter(&mut self, win: WinId) -> bool {
        if win == self.cur {
            return self.order.contains(&win);
        }
        let Some(i) = self.parked.iter().position(|(id, _)| *id == win) else {
            return false;
        };
        let (id, pane) = self.parked.swap_remove(i);
        let was = std::mem::replace(&mut self.w, pane);
        if self.order.contains(&self.cur) {
            self.parked.push((self.cur, was));
        }
        self.cur = id;
        true
    }

    fn pane_mut(&mut self, win: WinId) -> Option<&mut Pane> {
        match win == self.cur {
            true => self.order.contains(&win).then_some(&mut self.w),
            false => self
                .parked
                .iter_mut()
                .find(|(id, _)| *id == win)
                .map(|(_, p)| p),
        }
    }

    fn pane(&self, win: WinId) -> Option<&Pane> {
        match win == self.cur {
            true => self.order.contains(&win).then_some(&self.w),
            false => self
                .parked
                .iter()
                .find(|(id, _)| *id == win)
                .map(|(_, p)| p),
        }
    }

    /// The window whose tabs include the one running `pid`.
    fn pane_of_pid(&self, pid: u32) -> Option<WinId> {
        self.order.iter().copied().find(|&id| {
            self.pane(id)
                .is_some_and(|p| p.tabs.list.iter().any(|t| t.pid() == pid))
        })
    }

    /// Close the window at hand, and the boxes over it: another one comes to hand and takes over
    /// its Find and Options. True when it was the last.
    fn drop_pane(&mut self) -> bool {
        let gone = self.cur;
        self.order.retain(|&w| w != gone);
        let Some(&next) = self.order.first() else {
            return true;
        };
        let (_, pane) = self
            .parked
            .iter()
            .position(|(id, _)| *id == next)
            .map(|i| self.parked.swap_remove(i))
            .expect("every open window but the one at hand is parked");
        self.w = pane;
        self.cur = next;
        if self.options_on == gone {
            self.options_on = next;
        }
        if self.find_on == gone {
            (self.find, self.find_on) = (None, next);
        }
        false
    }

    /// Whether the window at hand has nothing left to show: no tab, and no box that says what
    /// failed.
    fn ended(&self) -> bool {
        let told = |(_, k): (&MsgBox, &Asking)| *k == Asking::Told;
        self.w.tabs.list.is_empty() && self.tells.is_empty() && !self.w.asks.iter().any(told)
    }

    /// Close the window at hand, the program with its last.
    fn close_pane(&mut self) -> Reply {
        match self.drop_pane() {
            true => self.quit(),
            false => Reply::redraw_all(),
        }
    }

    /// Another tab is open (or the open one moved): its cells and the strip are drawn again.
    fn switched(&mut self) -> Reply {
        for t in &self.w.tabs.list {
            t.end_find();
        }
        self.w.snap.dirty.fill(true);
        self.chrome_changed()
    }

    /// The command line of another window in the open tab's directory.
    fn new_window(&self) -> (Vec<OsString>, Option<PathBuf>) {
        let cwd = self.w.tabs.current().and_then(Tab::cwd);
        (vec!["reprise-terminal".into()], cwd)
    }

    fn copy(&self) -> Reply {
        Reply {
            copy: self.w.tabs.current().and_then(Tab::selection),
            ..Default::default()
        }
    }

    fn paste(&self) -> Reply {
        Reply {
            paste: true,
            ..Default::default()
        }
    }

    fn zoom(&mut self, px: u32, ctx: &Ctx) -> Reply {
        self.px = px.clamp(ZOOM.0, ZOOM.1);
        self.fit(ctx);
        for p in panes_mut(&mut self.w, &mut self.parked) {
            p.full = true;
        }
        Reply::redraw_all()
    }

    /// Close tab `i`, asking first while a program other than its shell runs there.
    fn ask_close(&mut self, i: usize, ctx: &mut Ctx) -> Reply {
        let Some(t) = self.w.tabs.list.get(i) else {
            return Reply::none();
        };
        if t.busy() {
            let text = tr!("close-tab-text");
            self.ask(Asking::Tab(t.pid()), text.into(), &tr!("close"), ctx);
            return Reply::redraw();
        }
        self.close_tab(i)
    }

    fn close_tab(&mut self, i: usize) -> Reply {
        self.drop_press();
        if self.w.tabs.close(i) {
            return self.close_pane();
        }
        self.withdraw_gone();
        self.switched()
    }

    /// A close of the window at hand from outside it. A caption tab is a window of its own, so
    /// the compositor's close box, Alt+F4 and task button all close that one tab.
    fn close_window(&mut self, ctx: &mut Ctx) -> Reply {
        if self.w.caption {
            return self.ask_close(self.w.tabs.strip.open, ctx);
        }
        let busy = self.w.tabs.list.iter().filter(|t| t.busy()).count();
        if busy > 0 {
            let text = tr!("close-window-text", count = busy as i64);
            self.ask(Asking::Window(self.cur), text.into(), &tr!("close"), ctx);
            return Reply::redraw();
        }
        self.close_pane()
    }

    /// A press on the strip names tabs by index, which a closed tab shifts; a toolbar button's
    /// index stays.
    fn drop_press(&mut self) {
        if !matches!(self.w.chrome.press, Some(chrome::Press::Button(_))) {
            self.w.chrome.press = None;
        }
        self.w.tabs.strip.held = None;
        self.w.tabs.strip.hot_adder = None;
    }

    /// Ask about `what` with `yes` beside Cancel, over the window at hand. A question equal to
    /// one up or waiting there is asked once.
    fn ask(&mut self, what: Asking, text: Message, yes: &str, ctx: &mut Ctx) {
        if self.w.asks.iter().any(|(_, k)| *k == what) {
            return;
        }
        let pastes = matches!(what, Asking::Paste { .. });
        let fields = Fields {
            text: text.text,
            lists: text.lists,
            icon: Some(ctx.box_icon(repriseapp::WARNING_ICON)),
            buttons: vec![yes.into(), reprisekit::kit_tr!("cancel")],
            default: 0,
            max_w: repriseapp::dialog_max_w(),
            ..Default::default()
        };
        let b = MsgBox::new(tr!("title"), fields).sounding(repriseapp::sound::Event::Warning);
        // Enter often follows a paste at once, and must not answer for it unread.
        let b = if pastes { b.armed() } else { b };
        self.w.asks.ask(b, what);
    }

    /// The error box `text`, over the window at hand.
    fn tell(&mut self, title: String, text: String, ctx: &mut Ctx) -> Reply {
        let fields = Fields {
            text,
            icon: Some(ctx.box_icon(repriseapp::ERROR_ICON)),
            buttons: vec![reprisekit::kit_tr!("ok")],
            default: 0,
            max_w: repriseapp::dialog_max_w(),
            ..Default::default()
        };
        let shown = MsgBox::new(title, fields).sounding(repriseapp::sound::Event::Error);
        let sheet = self
            .options
            .as_ref()
            .filter(|_| self.options_on == self.cur);
        match sheet.map(Options::front) {
            Some(front) => (self.w.asks).ask_over(front, shown, Asking::Told),
            None => (self.w.asks).ask(shown, Asking::Told),
        }
        Reply::redraw()
    }

    /// The window whose boxes include box window `win`.
    fn asker(&self, win: WinId) -> Option<WinId> {
        let mut roots = self.order.iter().copied();
        roots.find(|&id| self.pane(id).is_some_and(|p| p.asks.owns(win)))
    }

    /// The boxes over window `root`.
    fn asks(&self, root: WinId) -> Option<&Asks<Asking>> {
        self.pane(root).map(|p| &p.asks)
    }

    /// An event for box window `win` over window `root`.
    fn confirm_event(&mut self, root: WinId, win: WinId, ev: Event) -> Reply {
        if !self.enter(root) {
            return Reply::none();
        }
        let Some((text, forms)) = &self.forms else {
            return Reply::none();
        };
        match self.w.asks.event(win, &ev, text, forms) {
            Answer::None => Reply::none(),
            Answer::Redraw => Reply::redraw(),
            Answer::Closed(what, button) => {
                let reply = match (button, what) {
                    (Some(0), Asking::Window(w)) if self.enter(w) => self.close_pane(),
                    (Some(0), Asking::Paste { pid, text }) => {
                        let w = self.pane_of_pid(pid).filter(|&w| self.enter(w));
                        if let Some(tab) =
                            w.and_then(|_| self.w.tabs.list.iter().find(|t| t.pid() == pid))
                        {
                            tab.scroll(Scroll::Bottom);
                            tab.write(keys::bracket_paste(&text, tab.mode()).into());
                        }
                        Reply::none()
                    }
                    (Some(0), Asking::Tab(pid)) => {
                        let w = self.pane_of_pid(pid).filter(|&w| self.enter(w));
                        match w.and_then(|_| self.w.tabs.list.iter().position(|t| t.pid() == pid)) {
                            Some(i) => self.close_tab(i),
                            None => Reply::none(),
                        }
                    }
                    (_, Asking::Told) if self.ended() => self.close_pane(),
                    _ => Reply::none(),
                };
                reply.and(Reply::redraw_all())
            }
        }
    }

    /// Carry out what each window's tabs queued; a window whose last tab closed closes. Only the
    /// windows whose shown tab, strip or chrome changed draw again. A program's clipboard store
    /// counts only from the open tab of a focused window; a bell from any tab rings its window.
    fn wake(&mut self, ctx: &Ctx) -> Reply {
        let scheme = self.scheme(&ctx.theme);
        let mut reply = Reply::none();
        for id in self.order.clone() {
            if !self.enter(id) {
                continue;
            }
            let (open, focused) = (self.w.tabs.strip.open, self.w.focused);
            let mut shown = false;
            for (i, t) in self.w.tabs.list.iter_mut().enumerate() {
                let Some(pumped) = t.pump(&scheme) else {
                    continue;
                };
                shown |= i == open;
                if pumped.bell && tab::rings(&mut self.last_bell, std::time::Instant::now()) {
                    reply.bell = Some(id);
                }
                let copied = pumped.copied;
                if i == open && focused {
                    reply.copy = copied.clipboard.or(reply.copy);
                    reply.copy_primary = copied.primary.or(reply.copy_primary);
                }
            }
            let reaped = self.reap();
            for (program, code) in &reaped {
                if *code != 0 {
                    log::warn!("{program} exited with status {code}");
                }
            }
            if self.ended() {
                if self.drop_pane() {
                    return self.quit();
                }
                reply.redraw_all = true;
                continue;
            }
            self.sync_labels();
            if self.w.tabs.list.iter().any(Tab::checks_fg) {
                reply.tick_wins.push(id);
            }
            if shown || !reaped.is_empty() || self.w.chrome.dirty {
                reply.redraw_wins.push(id);
            }
        }
        reply
    }

    /// Bring the strip's labels up to the tabs' titles.
    fn sync_labels(&mut self) {
        for (label, t) in self.w.tabs.strip.labels.iter_mut().zip(&self.w.tabs.list) {
            let now = t.label();
            if *label != now {
                *label = now;
                self.w.chrome.dirty = true;
            }
        }
    }

    /// A host tick for the foreground checks: the tabs that still check reread theirs.
    fn fg_tick(&mut self) -> Reply {
        let mut again = false;
        for t in self.w.tabs.list.iter_mut().filter(|t| t.checks_fg()) {
            t.fg_tick();
            again |= t.checks_fg();
        }
        self.sync_labels();
        Reply {
            redraw: self.w.chrome.dirty,
            tick: again,
            ..Reply::none()
        }
    }

    /// Close the tabs whose program exited; their programs and exit codes.
    fn reap(&mut self) -> Vec<(String, i32)> {
        let mut out = Vec::new();
        let mut i = self.w.tabs.list.len();
        while i > 0 {
            i -= 1;
            if let Some(code) = self.w.tabs.list[i].exited() {
                out.push((self.w.tabs.list[i].program().to_owned(), code));
                self.w.tabs.close(i);
                self.drop_press();
                self.w.snap.dirty.fill(true);
                self.w.chrome.dirty = true;
            }
        }
        self.withdraw_gone();
        out
    }

    /// Takes down the questions about tabs of the window at hand that are gone.
    fn withdraw_gone(&mut self) {
        let tabs = &self.w.tabs.list;
        let gone = |p: u32| !tabs.iter().any(|t| t.pid() == p);
        self.w.asks.withdraw(|what| what.pid().is_some_and(gone));
    }

    /// Paste `text` into the open tab; one holding a line end asks first while the program has
    /// bracketed paste off, since each line would run as it arrives.
    fn paste_text(&mut self, text: String, ctx: &mut Ctx) -> Reply {
        let Some(tab) = self.w.tabs.current() else {
            return Reply::none();
        };
        let bracketed = tab.mode().contains(TermMode::BRACKETED_PASTE);
        if self.settings.confirm_multiline_paste && !bracketed && text.contains(['\n', '\r']) {
            let (pid, question) = (tab.pid(), paste_question(&text));
            self.ask(
                Asking::Paste { pid, text },
                question,
                &tr!("paste-yes"),
                ctx,
            );
            return Reply::redraw();
        }
        tab.scroll(Scroll::Bottom);
        tab.write(keys::bracket_paste(&text, tab.mode()).into());
        Reply::redraw()
    }

    fn key(&mut self, k: &KeyInput, ctx: &mut Ctx) -> Reply {
        self.drop_tip();
        if self.w.chrome.menu.is_some() {
            return self.menu_key(k, ctx);
        }
        let Some(tab) = self.w.tabs.current() else {
            return Reply::none();
        };
        let mode = tab.mode();
        if let Some(s) = keys::shortcut(k, mode) {
            return self.shortcut(s, ctx);
        }
        match keys::encode(k, mode) {
            Some(bytes) => {
                tab.scroll(Scroll::Bottom);
                tab.write(bytes.into());
                Reply::redraw()
            }
            None => Reply::none(),
        }
    }

    fn shortcut(&mut self, s: Shortcut, ctx: &mut Ctx) -> Reply {
        match s {
            Shortcut::NewTab => self.new_tab(&Choice::Shell, ctx),
            Shortcut::CloseTab => self.ask_close(self.w.tabs.strip.open, ctx),
            Shortcut::NextTab | Shortcut::PrevTab if self.w.caption => Reply {
                raise: self.sibling(s == Shortcut::PrevTab),
                ..Default::default()
            },
            Shortcut::NextTab | Shortcut::PrevTab => {
                match self.w.tabs.strip.cycle(s == Shortcut::PrevTab) {
                    true => self.switched(),
                    false => Reply::none(),
                }
            }
            Shortcut::NewWindow => {
                let (argv, cwd) = self.new_window();
                Reply {
                    spawn: vec![argv],
                    spawn_dir: cwd,
                    ..Reply::none()
                }
            }
            Shortcut::Copy => self.copy(),
            Shortcut::Paste => self.paste(),
            Shortcut::SelectAll => self.select_all(),
            Shortcut::Find => self.open_find(),
            Shortcut::ContextMenu => self.open_grid_menu_by_key(ctx),
            Shortcut::Settings => self.open_options(),
            Shortcut::NewTabMenu => self.open_menu_by_key(ctx),
            Shortcut::ZoomIn => self.zoom(self.px + 1, ctx),
            Shortcut::ZoomOut => self.zoom(self.px.saturating_sub(1), ctx),
            Shortcut::ZoomReset => self.zoom(self.settings.size_px(), ctx),
            Shortcut::PageUp | Shortcut::PageDown => {
                if let Some(t) = self.w.tabs.current() {
                    t.scroll(match s {
                        Shortcut::PageUp => Scroll::PageUp,
                        _ => Scroll::PageDown,
                    });
                }
                Reply::redraw()
            }
        }
    }

    /// The caption-mode window after this one in opening order, or before it, going round.
    fn sibling(&self, backwards: bool) -> Option<WinId> {
        let ring: Vec<WinId> = self
            .order
            .iter()
            .copied()
            .filter(|&w| self.pane(w).is_some_and(|p| p.caption))
            .collect();
        let i = ring.iter().position(|&w| w == self.cur)?;
        let n = ring.len();
        let j = match backwards {
            true => (i + n - 1) % n,
            false => (i + 1) % n,
        };
        Some(ring[j]).filter(|&w| w != self.cur)
    }

    /// The cursor to draw: hollow while the window is not focused, gone in the blink's off half
    /// and while an input method composes.
    fn cursor(&self, ctx: &Ctx, preedit: bool) -> (usize, usize, CursorShape) {
        let (r, c, shape) = self.w.snap.cursor;
        let shape = match shape {
            CursorShape::Hidden => CursorShape::Hidden,
            _ if preedit => CursorShape::Hidden,
            _ if !self.w.focused => CursorShape::HollowBlock,
            _ if self.settings.blink && !ctx.caret_on => CursorShape::Hidden,
            s => s,
        };
        (r, c, shape)
    }

    fn draw_main(&mut self, c: &mut Canvas, ctx: &Ctx) {
        let scale = c.scale();
        self.w.scale = scale;
        self.w.size = ctx.size;
        self.fit(ctx);
        let m = self.metrics(scale);
        let lay = self.chrome_layout(ctx);
        let canvas = (c.width, c.height, scale);
        if self.w.drawn != canvas {
            self.w.drawn = canvas;
            self.w.full = true;
        }
        let theme = &ctx.theme;
        if !self
            .w
            .chrome
            .drawn
            .as_ref()
            .is_some_and(|(t, a, m)| t == theme && *a == theme.active && *m == theme.maximized)
        {
            self.w.chrome.drawn = Some((theme.clone(), theme.active, theme.maximized));
            self.w.full = true;
        }
        let full = std::mem::take(&mut self.w.full);
        // The deeper report wins: the chrome's band, or the whole client when see-through.
        if chrome::on_glass(ctx) {
            c.report_glass_top(lay.band);
        }
        if self.background_alpha(theme) < 255 {
            c.report_glass_top(c.height as i32);
        }
        let chrome = std::mem::take(&mut self.w.chrome.dirty) || full;
        if chrome {
            self.draw_chrome(c, ctx, &lay);
        }
        let scheme = self.scheme(theme);
        match self.w.tabs.current() {
            Some(tab) => tab.snapshot(&scheme, self.w.mouse.link.as_ref(), &mut self.w.snap),
            None => self.w.snap = snapshot::blank(self.w.fitted.unwrap_or_default().0, &scheme),
        }
        if full {
            self.w.snap.dirty.fill(true);
        }
        let alpha = self.background_alpha(theme);
        if alpha != self.w.snap.alpha {
            self.w.snap.alpha = alpha;
            self.w.snap.dirty.fill(true);
        }
        let preedit = c.preedit().map(|p| p.text.clone());
        if let Some(text) = &preedit {
            snapshot::overlay_preedit(&mut self.w.snap, text);
        }
        let cursor = self.cursor(ctx, preedit.is_some());
        snapshot::move_cursor(&mut self.w.snap, self.w.shown, cursor);
        self.w.shown = cursor;
        let px = self.font_px();
        let mut rects = termgrid::draw(c, &self.font, &m, lay.grid, &self.w.snap, px);
        // The gap is drawn again with the first row, so it follows every alpha or scheme change.
        if full || self.w.snap.dirty.first().copied().unwrap_or(false) {
            rects.push(termgrid::draw_background(c, lay.gap, &self.w.snap));
        }
        self.w.snap.dirty.fill(false);
        let bar = (self.w.snap.scrollback, self.w.bar.lit());
        if full || self.w.bar_drawn != Some(bar) {
            self.w.bar_drawn = Some(bar);
            let light_look = theme.look.style().is_some() && !theme.colors.is_dark();
            let dark = (light_look && scheme.bg.luminance() < 0.5)
                .then(self.dark_theme)
                .flatten();
            let bar_theme = dark.as_ref().unwrap_or(theme);
            let paint = Paint {
                s: 1,
                cs: &bar_theme.colors,
                look: &bar_theme.look,
                ..theme.paint()
            };
            termgrid::draw_bar(c, &paint, lay.bar, bar.0, bar.1);
            rects.push(lay.bar);
        }
        if let Some(r) = self.draw_tip(c, ctx) {
            rects.push(r);
        }
        self.draw_menu(c, ctx);
        // No report damages the whole canvas, so an unchanged frame reports an empty rect.
        if !full {
            if chrome {
                c.report_damage(Rect::new(0, 0, lay.toolbar.width, lay.band));
            }
            if rects.is_empty() && !chrome {
                c.report_damage(Rect::default());
            }
            for r in rects {
                c.report_damage(r);
            }
        }
        let caret = Rect::new(
            lay.grid.x + cursor.1 as i32 * m.cell_w / scale,
            lay.grid.y + cursor.0 as i32 * m.cell_h / scale,
            (m.cell_w / scale).max(1),
            (m.cell_h / scale).max(1),
        );
        c.report_spot(TextSpot {
            field: lay.grid,
            home: lay.grid,
            caret,
            surrounding: None,
            secret: false,
            multiline: true,
            can_undo: false,
            can_redo: false,
            selected: false,
            read_only: false,
            digits: false,
        });
    }
}

impl Terminal {
    /// Draw the tip under the pointer, again each frame since the rows under it may have drawn
    /// over it; its rect, logical px.
    fn draw_tip(&self, c: &mut Canvas, ctx: &Ctx) -> Option<Rect> {
        let (text, at) = self.tip()?;
        let s = c.scale();
        let tip = reprisekit::controls::tooltip::draw_tip_at(&ctx.theme, &ctx.text, &text, s);
        let size = (tip.width as i32 / s, tip.height as i32 / s);
        let client = Rect::new(0, 0, ctx.size.0, ctx.size.1);
        let (x, y) = reprisekit::controls::tooltip::place(at, size, client, true);
        c.blit_over(x * s, y * s, &tip);
        Some(Rect::new(x, y, size.0, size.1))
    }
}

impl App for Terminal {
    fn title(&self) -> String {
        pane_title(self.pane(MAIN))
    }

    fn app_id(&self) -> String {
        "reprise.terminal".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        self.window.unwrap_or_else(|| {
            let m = termgrid::metrics(&self.font, self.font_px(), 1);
            let theme = repriseapp::start_theme().with_text_size(self.text_size);
            let top = chrome::grid_top(&theme, self.w.caption);
            let bar = theme.controls().scroll;
            (OPEN_CELLS.0 * m.cell_w + bar, OPEN_CELLS.1 * m.cell_h + top)
        })
    }

    fn children(&self) -> Vec<Child> {
        let Some((text, forms)) = self.forms.as_ref().filter(|_| !self.closing) else {
            return Vec::new();
        };
        let u = &forms.text;
        let mut out: Vec<Child> = self
            .order
            .iter()
            .filter(|&&id| id != MAIN)
            .filter_map(|&id| self.pane(id).map(|p| (id, p)))
            .map(|(id, p)| Child {
                id,
                title: pane_title(Some(p)),
                size: match p.size {
                    (0, 0) => self.initial_size(),
                    size => size,
                },
                fixed: false,
                modal: false,
            })
            .collect();
        if let Some(o) = &self.options {
            out.push(Child {
                id: OPTIONS,
                title: tr!("options-title"),
                size: u.size(options::CLIENT),
                fixed: true,
                modal: false,
            });
            if o.editing.is_some() {
                out.push(Child {
                    id: PROFILE,
                    title: tr!("profile-title"),
                    size: u.size(options::PROFILE_CLIENT),
                    fixed: true,
                    modal: true,
                });
            }
            if o.font_box.is_some() {
                out.push(repriseapp::fontdlg::child(FONT, *u));
            }
            out.extend(o.told.child(text, forms));
        }
        if self.find.is_some() {
            out.push(Child {
                id: FIND,
                title: reprisekit::kit_tr!("find-title"),
                size: u.size(finddlg::FIND_CLIENT),
                fixed: true,
                modal: false,
            });
        }
        let roots = self.order.iter().filter_map(|&id| self.asks(id));
        out.extend(roots.filter_map(|a| a.child(text, forms)));
        out
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        self.home.start(&waker);
        self.waker = Some(waker);
        self.tab_groups = repriseapp::tab_groups();
        self.w.caption = self.caption_mode();
        let cmd = self.cmd.take();
        let from_settings = cmd.is_none() && !self.settings.shell.is_empty();
        let launch = match cmd {
            Some(_) => Launch {
                argv: cmd,
                runs: Runs::Command,
                ..Launch::default()
            },
            None => newtab::launch(&Choice::Shell, &self.settings),
        };
        let dir = self.dir.take().and_then(cwd::folder);
        if let Err(e) = self.spawn_tab(&launch, dir.clone()) {
            let mut said = vec![launch.failed(&e)];
            if from_settings && self.spawn_tab(&Launch::default(), dir).is_ok() {
                said.extend([tr!("start-login-shell"), tr!("start-shell-setting")]);
            }
            self.tells.push(said.join("\n\n"));
        }
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if self.closing {
            let reply = match ev {
                Event::Wake => self.quit(),
                _ => Reply::none(),
            };
            self.tell_all(ctx);
            return reply;
        }
        let reloaded = match ev {
            Event::Focus(true) => self.reload(),
            Event::Wake => (self.home.take_late()).is_some_and(|read| self.reloaded(read)),
            _ => false,
        };
        let mut reply = self.route(win, ev, ctx);
        reply.copy_primary = reply.copy_primary.or(self.primary.take());
        self.take_failed();
        let told = self.tell_all(ctx);
        match reloaded || told {
            true => reply.and(Reply::redraw_all()),
            false => reply,
        }
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        if matches!(win, OPTIONS | PROFILE | FONT) {
            self.draw_options(win, c, ctx);
            return;
        }
        if let Some(told) = self.options_told(win) {
            told.draw(c, &ctx.forms(), &ctx.text);
            return;
        }
        if let Some(a) = self.asker(win).and_then(|root| self.asks(root)) {
            a.draw(c, &ctx.forms(), &ctx.text);
            return;
        }
        if win == FIND {
            self.draw_find(c, ctx);
            return;
        }
        if self.enter(win) {
            self.draw_main(c, ctx);
        }
    }
}

impl repriseapp::Extended for Terminal {
    fn fonts_landed(&mut self, _ctx: &mut Ctx) {
        self.reload_font();
        if let Some(b) = self.options.as_mut().and_then(|o| o.font_box.as_mut()) {
            b.sample.reload();
        }
    }

    fn hidden(&self) -> bool {
        !self.order.contains(&MAIN)
    }

    fn parent(&self, win: WinId) -> Option<WinId> {
        match win {
            FIND => Some(self.find_on),
            OPTIONS => Some(self.options_on),
            PROFILE | FONT => Some(OPTIONS),
            _ if let Some(told) = self.options_told(win) => told.parent(win),
            _ if let Some(a) = self.asker(win).and_then(|root| self.asks(root)) => a.parent(win),
            _ if self.order.contains(&win) => None,
            _ => Some(MAIN),
        }
    }

    fn cancel_pointer(&mut self, win: WinId) {
        match self.enter(win) {
            true => self.let_go(),
            false => repriseapp::reader_cancel_pointer(self, win),
        }
    }

    fn reader(&mut self, win: WinId, act: repriseapp::Reader, ctx: &Ctx) -> bool {
        if let repriseapp::Reader::Reveal {
            at: (x, y), row, ..
        } = act
            && self.enter(win)
            && self.reveal_tab(x, y, row, ctx)
        {
            return true;
        }
        repriseapp::reader_forms(self, win, act, ctx)
    }

    fn tab_with(&self, win: WinId) -> Option<WinId> {
        self.pane(win).and_then(|p| p.leader)
    }

    /// The folder the window's open tab is in.
    fn reopen(&self, win: WinId) -> Option<String> {
        let dir = self.pane(win)?.tabs.current()?.dir()?;
        Some(format!("{WORKING_DIRECTORY}{}", dir.to_str()?))
    }

    fn min_size(&self, win: WinId) -> Option<(i32, i32)> {
        self.pane(win).map(|_| repriseapp::MIN_SIZE)
    }

    fn follow_scale(&mut self, win: WinId, scale: i32, ctx: &mut Ctx) {
        if !self.enter(win) {
            return;
        }
        let px = reprisekit::controls::toolbar::big_icon(ctx.theme.text);
        let regrown = std::mem::replace(&mut self.w.chrome.icon_px, px) != px;
        if scale != self.w.scale || regrown || self.w.chrome.bar.items.is_empty() {
            self.w.chrome.bar.items = chrome::toolbar_items(ctx, self.w.caption);
            self.w.chrome.dirty = true;
        }
        self.w.scale = scale;
        self.fit(ctx);
    }

    fn popup(&mut self, win: WinId, _: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        match win {
            OPTIONS => Some(Box::new(&mut self.options.as_mut()?.sheet)),
            PROFILE => Some(Box::new(&mut self.options.as_mut()?.editing.as_mut()?.form)),
            FONT => Some(Box::new(
                &mut self.options.as_mut()?.font_box.as_mut()?.form,
            )),
            _ => Some(Box::new(&mut self.pane_mut(win)?.chrome.menu)),
        }
    }

    fn keeps_canvas(&self, win: WinId) -> bool {
        self.order.contains(&win)
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        if matches!(win, OPTIONS | PROFILE | FONT) {
            self.access_options(win, tree, ctx);
            return;
        }
        if let Some(told) = self.options_told(win) {
            told.access(tree, &ctx.text, &ctx.forms());
            return;
        }
        if let Some(a) = self.asker(win).and_then(|root| self.asks(root)) {
            a.access(tree, &ctx.text, &ctx.forms());
            return;
        }
        if win == FIND {
            self.access_find(tree, ctx);
            return;
        }
        if !self.enter(win) {
            return;
        }
        let lay = self.chrome_layout(ctx);
        let bar = &self.w.chrome.bar;
        toolbar::access_fit(bar, lay.toolbar, &lay.fit, &[], tree, ROOT, "toolbar");
        if !self.w.caption {
            tabstrip::doc_access(&self.w.tabs.strip, &lay.strip, tree, ROOT, "tabs");
        }
        let (scale, cell) = (self.w.scale.max(1), self.metrics(self.w.scale));
        let tab = self.w.tabs.current();
        let rows = tab.map(|t| t.with_term(|t| snapshot::text_rows(t)));
        let rows = self.w.transcript.follow(rows.unwrap_or_default());
        let grid = termgrid::access(
            &self.w.snap,
            &rows,
            &tr!("output"),
            (&cell, scale),
            (lay.grid, lay.bar),
            tree,
            ROOT,
            "grid",
        );
        let menu = self.w.chrome.menu.as_ref();
        let focus = menu.map_or(grid, |m| m.access(tree, ROOT));
        tree.set_focus(focus);
    }
}

impl Terminal {
    /// The event for window `win`, after any settings reload.
    fn route(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if let Event::Handoff(handoff) = ev {
            return self.open_file(handoff);
        }
        if !matches!(ev, Event::Wake) || self.forms.is_none() {
            self.forms = Some((ctx.text.clone(), ctx.forms()));
        }
        if let Some(root) = self.asker(win) {
            return self.confirm_event(root, win, ev);
        }
        if matches!(win, OPTIONS | PROFILE | FONT) {
            return self.options_event(win, ev, ctx);
        }
        if let Some(o) = self.options.as_mut().filter(|o| o.told.owns(win)) {
            return o.told.event(win, &ev, &ctx.text, &ctx.forms());
        }
        if win == FIND {
            self.enter(self.find_on);
            return self.find_event(ev, ctx);
        }
        if ev == Event::Wake {
            return self.wake(ctx);
        }
        if !self.enter(win) {
            return Reply::none();
        }
        if self.ended() || self.w.tabs.list.is_empty() && ev == Event::CloseRequest {
            return self.close_pane();
        }
        match ev {
            Event::Key(k) => self.key(&k, ctx),
            Event::Pointer(p) => self.pointer(p, ctx),
            Event::Pasted(text) | Event::PastedPrimary(text) => self.paste_text(text, ctx),
            Event::DragEnter { .. } => Reply::drag_accept(drop::enter(&ev)),
            Event::DragDrop { data, action, .. } => {
                let reply = Reply {
                    raise: Some(win),
                    ..self.paste_text(drop::typed(&data), ctx)
                };
                drop::answered(reply, action)
            }
            Event::Focus(f) => {
                self.w.focused = f;
                self.chrome_changed()
            }
            Event::Blink if self.w.focused && self.settings.blink => Reply::redraw(),
            Event::Tick => self.bar_tick().and(self.tip_tick()).and(self.fg_tick()),
            Event::CloseRequest => self.close_window(ctx),
            Event::StartFailed { title, text } => self.tell(title, text, ctx),
            Event::Resized => {
                if !ctx.maximized && !ctx.at_pick {
                    self.window = Some(ctx.size);
                }
                self.fit(ctx);
                Reply::redraw()
            }
            _ => Reply::none(),
        }
    }

    /// The box over the Options sheet, when `win` is its window.
    fn options_told(&self, win: WinId) -> Option<&NoticeBox> {
        self.options
            .as_ref()
            .map(|o| &o.told)
            .filter(|told| told.owns(win))
    }

    fn options_event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(o) = &mut self.options else {
            return Reply::none();
        };
        let edit = match win {
            PROFILE => o.editing.as_ref().map(|p| &p.form),
            FONT => o.font_box.as_ref().map(|b| &b.form),
            _ => Some(o.sheet.open()),
        };
        let clip = form_clipboard(edit.and_then(|f| f.focused_edit()), &ev);
        let reply = if win == PROFILE {
            match &ev {
                Event::CloseRequest => {
                    o.profile_event(form::Event::Cancel);
                    Reply::redraw_all()
                }
                _ => match o
                    .editing
                    .as_mut()
                    .and_then(|p| form_input(&mut p.form, &ev, ctx))
                {
                    Some(fev) => {
                        o.profile_event(fev);
                        Reply::redraw_all()
                    }
                    None => Reply::none(),
                },
            }
        } else if win == FONT {
            let fev = match &ev {
                Event::CloseRequest => Some(form::Event::Cancel),
                _ => (o.font_box.as_mut()).and_then(|b| form_input(&mut b.form, &ev, ctx)),
            };
            match fev.is_some_and(|fev| o.font_event(fev)) {
                true => Reply::redraw_all(),
                false => Reply::none(),
            }
        } else if matches!(ev, Event::CloseRequest) {
            self.options = None;
            Reply::redraw_all()
        } else {
            let input = sheet_input(&mut o.sheet, &ev, ctx);
            if matches!(input, Some(propsheet::Event::Ok | propsheet::Event::Apply))
                && self.refuses_shell(ctx)
            {
                return Reply::redraw_all();
            }
            let o = self.options.as_mut().expect("the sheet is open");
            match input.map(|e| o.event(e)) {
                None | Some(Outcome::None) => Reply::none(),
                Some(Outcome::Redraw) => Reply::redraw_all(),
                Some(Outcome::Apply(change)) => {
                    self.apply(change);
                    Reply::redraw_all()
                }
                Some(Outcome::ApplyAndClose(change)) => {
                    self.apply(change);
                    self.options = None;
                    Reply::redraw_all()
                }
                Some(Outcome::Close) => {
                    self.options = None;
                    Reply::redraw_all()
                }
            }
        };
        Reply {
            copy: clip.copy,
            paste: clip.paste,
            ..reply
        }
    }

    fn access_options(&self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let Some(o) = &self.options else {
            return;
        };
        let px = ctx.forms().fonts.size_px;
        match win {
            OPTIONS => {
                oneshot::access_sheet(&o.sheet, tree, &ctx.text, px);
            }
            FONT => {
                if let Some(b) = &o.font_box {
                    b.form.drawn_with(&ctx.forms().paint());
                    if let Some(focus) = fontdlg::access(&b.form, tree, ROOT, &ctx.text, px) {
                        tree.set_focus(focus);
                    }
                }
            }
            _ => {
                if let Some(p) = &o.editing {
                    oneshot::access_form(&p.form, tree, &ctx.text, px);
                }
            }
        }
    }

    fn draw_options(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let Some(o) = &self.options else {
            return;
        };
        let forms = ctx.forms();
        let paint = Paint {
            s: 1,
            ..forms.paint()
        };
        let px = forms.fonts.size_px;
        c.fill_rect(c.bounds(), forms.colors.button_face);
        match win {
            OPTIONS => propsheet::draw(c, &ctx.text, &paint, &o.sheet, true, px),
            FONT => {
                if let Some(b) = &o.font_box {
                    let size = fontdlg::size(&b.form).unwrap_or(self.settings.size);
                    let sample = fontdlg::Sample {
                        text: b.sample.text(),
                        bold: false,
                        px: text_px(fontdlg::px(size), ctx.text_size),
                    };
                    fontdlg::draw(c, &ctx.text, &paint, &b.form, px, &sample);
                }
            }
            _ => {
                if let Some(p) = &o.editing {
                    form::draw(c, &ctx.text, &paint, &p.form, true, px);
                }
            }
        }
    }
}

/// Each window's pane: the one at hand and the parked ones.
fn panes_mut<'a>(
    w: &'a mut Pane,
    parked: &'a mut [(WinId, Pane)],
) -> impl Iterator<Item = &'a mut Pane> {
    std::iter::once(w).chain(parked.iter_mut().map(|(_, p)| p))
}

/// A window's title: its open tab's.
fn pane_title(p: Option<&Pane>) -> String {
    p.and_then(|p| p.tabs.current())
        .map_or_else(|| tr!("title"), |t| t.title().to_owned())
}

/// Runs the program; `args` are the command line after the program's name.
pub fn main(args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let dir = working_directory(&args);
    let cmd = command(args.into_iter());
    let running = tr!("logout-running");
    reprisebus::inhibit::on_query_end(move || tab::any_busy().then(|| running.clone()));
    repriseapp::run(Box::new(Terminal::new(cmd, dir))).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
