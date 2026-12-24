//! The portal's dialogs. Each runs as our own child (`reprise-portal --pick`,
//! `--permit <kind>`, `--access`, `--file`, `--appchoose`), so
//! its Wayland connection closes with it and a toolkit failure cannot take
//! the daemon down. `run_toml` is the parent's end for most: the child reads
//! one TOML document on stdin (`read_input`), including the asking window's
//! handle, and opens owned by and modal to that window. `--appchoose` keeps
//! stdin open through `run_live`: the request and each refill are NUL-separated
//! TOML documents, read with `docs`. `Prompt` is the child's window: a 32 px
//! icon at (12, 12), two text lines from x 54 on lines 12 and 38, and accept
//! and cancel buttons at the bottom right.

use crate::inputlink::Asks;
use repriseapp::formscroll;
use repriseapp::keys::form_input;
use repriseapp::{App, Ctx, Event, Reader, Reply, Waker, WinId};
use reprisebus::asker::Asker;
use reprisekit::access::Tree;
use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::icontheme::{IconCache, IconTheme};
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{Align, access_key, escape_mnemonic, split_mnemonic};
use reprisekit::theme::Theme;
use std::io::{BufRead, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};

/// Where [`run_toml`] tells of its prompts; the portal sets it as it starts.
static LINK: OnceLock<crate::inputlink::Link> = OnceLock::new();

/// Tell the compositor behind `link` of the prompts from here on.
pub fn tell(link: crate::inputlink::Link) {
    let _ = LINK.set(link);
}

/// [`run_toml`] for a text `input` and a box only the person answers, keeping stdin open: `input`
/// and each document arriving on `updates` are written with a trailing NUL until the child exits
/// or the sender drops.
pub fn run_live(
    args: &[&str],
    input: &str,
    updates: Receiver<String>,
    cancel: &AtomicBool,
) -> Option<String> {
    run_cmd(own_exe(), args, input, Some(updates), None, cancel)
}

/// Our running image through /proc/self/exe, which still execs after an
/// upgrade replaced the file, where the path would be " (deleted)".
fn own_exe() -> Command {
    let mut cmd = Command::new("/proc/self/exe");
    cmd.arg0("reprise-portal");
    cmd
}

/// [`run_toml`] for any command. Stdout is read on a thread so a large answer never
/// stalls the child; with `updates`, stdin stays open as in `run_live`. The compositor is told
/// what the child `asks` while it runs.
fn run_cmd(
    mut cmd: Command,
    args: &[&str],
    input: &str,
    updates: Option<Receiver<String>>,
    asks: Option<Asks>,
    cancel: &AtomicBool,
) -> Option<String> {
    cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = spawn_tied(cmd)
        .map_err(|e| log::warn!("dialog {args:?}: {e}"))
        .ok()?;
    let told = (LINK.get().zip(asks)).and_then(|(l, asks)| l.describe_prompt(child.id(), asks));
    let mut stdin = child.stdin.take();
    if let Some(s) = stdin.as_mut() {
        let _ = s.write_all(input.as_bytes());
        if updates.is_some() {
            let _ = s.write_all(b"\0");
        }
    }
    if updates.is_none() {
        stdin = None;
    }
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        std::io::Read::read_to_string(&mut stdout, &mut out).map(|_| out)
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {
                if let Some(rx) = &updates {
                    loop {
                        match rx.try_recv() {
                            Ok(doc) => {
                                if let Some(s) = stdin.as_mut() {
                                    let _ = s.write_all(doc.as_bytes());
                                    let _ = s.write_all(b"\0");
                                }
                            }
                            Err(TryRecvError::Empty) => break,
                            Err(TryRecvError::Disconnected) => {
                                stdin = None;
                                break;
                            }
                        }
                    }
                }
                if cancel.load(Ordering::SeqCst) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(_) => return None,
        }
    };
    drop(told);
    let out = reader.join().ok()?.ok()?;
    status.success().then_some(out)
}

/// Stdin's NUL-separated documents in order, empty and non-UTF-8 ones skipped.
pub fn docs(r: impl BufRead) -> impl Iterator<Item = String> {
    r.split(0)
        .map_while(Result::ok)
        .filter_map(|d| String::from_utf8(d).ok())
        .filter(|d| !d.is_empty())
}

/// A caller's text for a one-line place: control characters become spaces.
pub fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// A GTK mnemonic label as a form label: `&` is doubled, `_x` makes x the
/// access key, `__` is a literal `_`.
pub fn mnemonic(label: &str) -> String {
    let label = one_line(label);
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '&' => out.push_str("&&"),
            '_' if chars.peek() == Some(&'_') => {
                chars.next();
                out.push('_');
            }
            '_' => out.push('&'),
            c => out.push(c),
        }
    }
    out
}

/// A consent prompt is granted from the keyboard only with an access key, so each label of a row
/// ends up with one no other has: its own, a letter of it, or a Latin one after it, "許可(&A)".
pub fn key_row(labels: &mut [String]) {
    let mut taken = Vec::new();
    let mut bare = Vec::new();
    for label in labels {
        match access_key(label).filter(|&k| typed(k) && !taken.contains(&k)) {
            Some(k) => taken.push(k),
            None => bare.push(label),
        }
    }
    for label in bare {
        let free =
            |c: char| typed(c) && c.to_lowercase().next().is_some_and(|l| !taken.contains(&l));
        let (plain, _) = split_mnemonic(label);
        *label = match plain.find(free) {
            Some(at) => {
                let (before, from) = plain.split_at(at);
                format!("{}&{}", escape_mnemonic(before), escape_mnemonic(from))
            }
            None => match ('A'..='Z').find(|&c| free(c)) {
                Some(c) => format!("{}(&{c})", escape_mnemonic(&plain)),
                None => escape_mnemonic(&plain),
            },
        };
        taken.extend(access_key(label));
    }
}

/// Whether a key press types `c`: a letter or digit outside the scripts written through an input
/// method (Han, kana, Hangul and their full-width forms).
fn typed(c: char) -> bool {
    let composed = matches!(
        c,
        '\u{1100}'..='\u{11ff}'
            | '\u{2e80}'..='\u{9fff}'
            | '\u{a960}'..='\u{a97f}'
            | '\u{ac00}'..='\u{d7ff}'
            | '\u{f900}'..='\u{faff}'
            | '\u{ff00}'..='\u{ffef}'
            | '\u{20000}'..='\u{3ffff}'
    );
    c.is_alphanumeric() && !composed
}

/// The xdg-foreign handle after `wayland:` in `parent_window`; anything else
/// gives None and the dialog opens ownerless.
fn parent_handle(parent_window: &str) -> Option<String> {
    parent_window
        .strip_prefix("wayland:")
        .filter(|h| !h.is_empty())
        .map(str::to_string)
}

/// The X11 window id in `parent_window`'s `x11:<hex id>`.
pub fn x11_window(parent_window: &str) -> Option<u32> {
    let hex = parent_window.strip_prefix("x11:")?;
    u32::from_str_radix(hex, 16).ok().filter(|&id| id != 0)
}

/// A dialog's parent: the handle it imports, and for an `x11:` parent the compositor's export
/// behind that handle, which lasts as long as this does.
pub struct Parent {
    pub handle: Option<String>,
    _export: Option<crate::inputlink::PickHandle<String>>,
}

/// How long the compositor gets to answer an `x11:` parent's export.
const EXPORT_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

impl Parent {
    /// The parent `parent_window` names for the request at `handle`. An `x11:` window is exported
    /// through `link` only when its X client is the process that made the request; otherwise, and
    /// before a compositor that exports X11 windows, the dialog opens ownerless.
    pub async fn resolve(
        frontend: &crate::Frontend,
        link: &Option<crate::inputlink::Link>,
        handle: &str,
        parent_window: &str,
    ) -> Parent {
        let ownerless = || Parent {
            handle: None,
            _export: None,
        };
        let Some(xid) = x11_window(parent_window) else {
            return Parent {
                handle: parent_handle(parent_window),
                _export: None,
            };
        };
        let Some(pid) = frontend.requester_pid(handle).await else {
            return ownerless();
        };
        let Some(export) = crate::inputlink::live(link).and_then(|l| l.export_x11(xid, pid)) else {
            return ownerless();
        };
        let timeout = async {
            async_io::Timer::after(EXPORT_WAIT).await;
            None
        };
        match futures_lite::future::or(export.answer(), timeout).await {
            Some(h) => Parent {
                handle: Some(h),
                _export: Some(export),
            },
            None => ownerless(),
        }
    }
}

/// Run our own binary with `args`, write `input` to its stdin as TOML and return its stdout once
/// it exits 0. None when it fails to start or exits non-zero, or when `cancel` is set (a frontend
/// Close), which kills it. `asks` is what the prompt asks, None for one only the person answers.
/// Blocks until the child is gone.
pub fn run_toml<T: serde::Serialize>(
    args: &[&str],
    input: &T,
    asks: Option<Asks>,
    cancel: &AtomicBool,
) -> Option<String> {
    let text = toml::to_string(input)
        .map_err(|e| log::warn!("dialog {args:?} input: {e}"))
        .ok()?;
    run_cmd(own_exe(), args, &text, None, asks, cancel)
}

pub fn read_input<T: serde::de::DeserializeOwned>() -> Option<T> {
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).ok()?;
    toml::from_str(&text)
        .map_err(|e| log::warn!("dialog input: {e}"))
        .ok()
}

/// Spawn `cmd` with SIGTERM as its parent-death signal, so a dialog left by a
/// killed portal closes. The signal follows the spawning thread, which polls
/// until the child exits, so it fires only when the portal dies.
fn spawn_tied(mut cmd: Command) -> std::io::Result<Child> {
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: the closure runs in the forked child before exec and calls
    // only prctl, getppid and _exit, which are async-signal-safe.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                libc::_exit(1);
            }
            Ok(())
        });
    }
    cmd.spawn()
}

pub const TEXT_X: i32 = 54;
pub const ICON_PX: i32 = 32;
pub const ICON_AT: (i32, i32) = (12, 12);
/// The header's two lines' tops.
pub const PROMPT_Y: i32 = 12;
pub const NOTE_Y: i32 = 38;

/// The theme a prompt's form draws with, for building it before `repriseapp::run`: what
/// `Ctx::forms` gives once it runs.
pub fn start_forms() -> Theme {
    repriseapp::start_theme().with_form_text(repriseconf::current().accessibility.text_size)
}

/// The icon theme repriseapp loads. A prompt resolves its icons before its
/// window opens, since the first frame is drawn before any event.
pub fn icons() -> IconCache {
    IconCache::new(icon_theme())
}

fn icon_theme() -> IconTheme {
    IconTheme::load(
        &std::env::var(reprisekit::icontheme::ENV).unwrap_or_else(|_| "hicolor".into()),
        &IconTheme::default_roots(),
    )
}

/// Whether [`icons`] would find a name; the theme is read at the first one asked for. Blocking.
pub fn has_icon() -> impl FnMut(&str) -> bool {
    let mut theme = None;
    move |name| {
        (theme.get_or_insert_with(icon_theme))
            .lookup(name, ICON_PX, 1)
            .is_some()
    }
}

/// The two lines beside the header icon in a client `w` wide: `prompt` on
/// line 12, `note` on line 38, both ending 11 px from the right. Both are
/// plain text: an `&` (in an app's name) draws as itself.
pub fn header(w: i32, prompt: String, note: String) -> [Item; 2] {
    let line = |id, y, text: String| {
        Item::new(
            id,
            Rect::new(TEXT_X, y, w - TEXT_X - 11, LINE_H),
            Control::Label {
                text: reprisekit::text::escape_mnemonic(&text),
                enabled: true,
                align: Align::Left,
            },
        )
    };
    [line("prompt", PROMPT_Y, prompt), line("note", NOTE_Y, note)]
}

/// [`header`] as notes that rewrap to their width and grow, for a form under a view that
/// scrolls through what they push down ([`FormScroll`]): a word too long for a line breaks.
pub fn wrapping_header(w: i32, prompt: String, note: String) -> [Item; 2] {
    header(w, String::new(), String::new()).map(|it| {
        let text = if it.id == "prompt" { &prompt } else { &note };
        Item::new(it.id, it.rect, Control::Lines(vec![text.clone()]))
    })
}

/// The two buttons on row `y`: `cancel` is the default (so Enter can't accept
/// by accident) and ends at x `right`, `accept` sits a gap before it.
pub fn buttons(
    right: i32,
    y: i32,
    accept: (&'static str, &str),
    cancel: (&'static str, &str),
) -> [Item; 2] {
    let button = |(id, label): (&'static str, &str), x, default| {
        Item::new(
            id,
            Rect::new(x, y, BUTTON_W, BUTTON_H),
            Control::Button {
                label: label.into(),
                enabled: true,
                default,
            },
        )
    };
    [
        button(accept, right - 2 * BUTTON_W - BUTTON_GAP, false),
        button(cancel, right - BUTTON_W, true),
    ]
}

/// How a prompt closed without accepting: `cancel` pressed (click, touch, access key, a screen
/// reader's press) or dismissed (Esc, window close, or Enter or Space, which may be meant for
/// another window even when they press `cancel`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Button,
    Dismissed,
}

pub type OnCancel = Box<dyn FnMut(&Form, Refusal)>;
pub type OnChange = Box<dyn FnMut(&mut Form)>;
/// Another button that answers a prompt, and what pressing it records.
pub type Other = (&'static str, Box<dyn FnMut()>);
/// Takes the activation token of the accept or of an [`Other`].
pub type OnToken = Box<dyn FnMut(Option<String>)>;

/// What a prompt's form gets once its [`Job`] is done.
pub type Landed = Box<dyn FnOnce(&mut Form) + Send>;

/// Work a prompt runs on a thread of its own once its window opens, so a slow one never holds the
/// window back; what it returns is applied to the form on the UI thread.
pub struct Job {
    run: Option<Box<dyn FnOnce() -> Landed + Send>>,
    landed: Arc<Mutex<Option<Landed>>>,
}

impl Job {
    pub fn new(run: impl FnOnce() -> Landed + Send + 'static) -> Job {
        Job {
            run: Some(Box::new(run)),
            landed: Arc::default(),
        }
    }
}

/// A prompt's window: `icon` over `form`, fixed at `size` (100% text), owned by `parent`
/// and, when `modal`, blocking it. `accept` runs `on_accept`, which returns
/// whether the prompt is answered; any other close runs `on_cancel` and quits.
/// The first answer or close stands: input queued behind it in the same dispatch
/// runs neither callback.
pub struct Prompt {
    pub title: String,
    pub size: (i32, i32),
    pub form: Form,
    pub icon: Option<Canvas>,
    /// The icon theme name the window shows in its caption and on its task button.
    pub window_icon: Option<&'static str>,
    pub accept: &'static str,
    pub cancel: &'static str,
    pub on_accept: Box<dyn FnMut(&Form) -> bool>,
    pub on_cancel: OnCancel,
    pub others: Vec<Other>,
    /// Runs on each input the form took, before [`Prompt::decide`] acts on it, to grey what the
    /// new state rules out.
    pub on_change: Option<OnChange>,
    pub parent: Option<String>,
    pub modal: bool,
    pub job: Option<Job>,
    /// For a prompt whose form can give up room when the work area holds less than `size`:
    /// lays it out for the client it got and scrolls what still does not fit.
    pub fit: Option<FormScroll>,
    /// For a prompt whose accept and `others` open another window: a token is asked for on them,
    /// and the prompt goes once this has it.
    pub on_token: Option<OnToken>,
    /// The program whose file the box is about ([`repriseapp::Extended::asked_by`]).
    pub asked_by: Option<Asker>,
    /// Set by the first answer or close; a builder starts it false.
    pub answered: bool,
}

/// Whether `ev` is a key other than an Alt access key: of those only Enter and Space press a button.
fn bare_key(ev: &Event) -> bool {
    use repriseapp::keys::dialog_key;
    matches!(ev, Event::Key(k) if !matches!(dialog_key(k), Some(form::Key::Access(_))))
}

impl Prompt {
    pub fn decide(&mut self, ev: form::Event) -> Reply {
        if let Some(changed) = &mut self.on_change {
            changed(&mut self.form);
        }
        match ev {
            form::Event::Pressed(id) if id == self.accept => {
                if self.answered {
                    Reply::none()
                } else if (self.on_accept)(&self.form) {
                    self.answered = true;
                    self.leave()
                } else {
                    Reply::none()
                }
            }
            form::Event::Pressed(id) if id == self.cancel => self.cancelled(Refusal::Button),
            form::Event::Pressed(id) if self.others.iter().any(|(other, _)| *other == id) => {
                if std::mem::replace(&mut self.answered, true) {
                    return Reply::none();
                }
                for (_, record) in self.others.iter_mut().filter(|(other, _)| *other == id) {
                    record();
                }
                self.leave()
            }
            form::Event::Default | form::Event::Cancel => self.cancelled(Refusal::Dismissed),
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    /// Ends the prompt after an accept or an [`Other`], once `on_token` has its token.
    fn leave(&self) -> Reply {
        let waits = self.on_token.is_some();
        Reply {
            handoffs: waits.into(),
            quit: !waits,
            ..Default::default()
        }
    }

    fn cancelled(&mut self, how: Refusal) -> Reply {
        if std::mem::replace(&mut self.answered, true) {
            return Reply::none();
        }
        (self.on_cancel)(&self.form, how);
        Reply {
            quit: true,
            ..Default::default()
        }
    }
}

impl App for Prompt {
    fn title(&self) -> String {
        self.title.clone()
    }

    fn app_id(&self) -> String {
        "reprise.portal".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        start_forms().text.size(self.size)
    }

    fn start(&mut self, waker: Waker) -> repriseapp::Start {
        if let Some(job) = &mut self.job
            && let Some(run) = job.run.take()
        {
            let landed = job.landed.clone();
            let spawned = std::thread::Builder::new()
                .name("prompt-job".into())
                .spawn(move || {
                    let done = run();
                    *landed.lock().unwrap_or_else(|e| e.into_inner()) = Some(done);
                    waker.wake();
                });
            if let Err(e) = spawned {
                log::warn!("prompt: no thread for its job: {e}");
            }
        }
        repriseapp::Start::Continue
    }

    fn event(&mut self, _win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        match ev {
            Event::CloseRequest => self.cancelled(Refusal::Dismissed),
            Event::Handoff(handoff) => {
                if let Some(on_token) = &mut self.on_token {
                    on_token(handoff.token);
                }
                Reply {
                    quit: true,
                    ..Default::default()
                }
            }
            Event::Wake => {
                let landed = (self.job.as_ref())
                    .and_then(|j| j.landed.lock().unwrap_or_else(|e| e.into_inner()).take());
                match landed {
                    Some(apply) => {
                        apply(&mut self.form);
                        Reply::redraw()
                    }
                    None => Reply::none(),
                }
            }
            // A text size change: a fixed window takes only the size it is asked for, held to the
            // work area.
            Event::Resized => {
                let forms = ctx.forms();
                if let Some(fit) = &mut self.fit {
                    formscroll::refit(fit, &mut self.form, ctx);
                }
                Reply {
                    size: Some(forms.text.size(self.size)),
                    redraw: true,
                    ..Default::default()
                }
            }
            ev => {
                let bars =
                    (self.fit.as_mut()).and_then(|f| formscroll::bar_input(f, &mut self.form, &ev));
                if let Some(r) = bars {
                    return r;
                }
                let before = formscroll::focus(&self.form);
                let reply = match form_input(&mut self.form, &ev, ctx) {
                    Some(form::Event::Pressed(id)) if id == self.cancel && bare_key(&ev) => {
                        self.cancelled(Refusal::Dismissed)
                    }
                    Some(e) => self.decide(e),
                    None => Reply::none(),
                };
                match &mut self.fit {
                    Some(f) => formscroll::after_input(f, &mut self.form, &ev, before, reply),
                    None => reply,
                }
            }
        }
    }

    fn draw(&mut self, _win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        let px = forms.fonts.size_px;
        c.fill_rect(c.bounds(), forms.colors.button_face);
        form::draw(
            c,
            &ctx.text,
            &Paint {
                s: 1,
                ..forms.paint()
            },
            &self.form,
            true,
            px,
        );
        let (left, top) = self.fit.as_ref().map_or((0, 0), FormScroll::offset);
        if let Some(ic) = self.icon.as_ref() {
            let u = forms.text;
            let clip = match &self.form.view {
                Some(v) => u.rect(v.rect),
                None => c.bounds(),
            };
            let (x, y) = (u.len(ICON_AT.0 - left), u.len(ICON_AT.1 - top));
            c.blit_over_clipped(x, y, ic, clip);
        }
        if let Some(fit) = &self.fit {
            fit.draw(
                c,
                &Paint {
                    s: 1,
                    ..forms.paint()
                },
                &self.form,
            );
        }
    }
}

impl repriseapp::Extended for Prompt {
    fn fixed(&self) -> bool {
        true
    }

    fn window_icon(&self, _win: WinId) -> Option<&'static str> {
        self.window_icon
    }

    fn foreign_parent(&self) -> Option<String> {
        self.parent.clone()
    }

    fn asked_by(&self, _win: WinId) -> Option<Asker> {
        self.asked_by.clone()
    }

    fn modal(&self) -> bool {
        self.modal
    }

    /// The dialog caption even when the request names no window to own it.
    fn caption(&self, _win: WinId) -> repriseapp::Caption {
        repriseapp::Caption::Fixed
    }

    fn access(&mut self, _win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let px = self.form.units().px(ctx.base_px());
        let Some(fit) = &self.fit else {
            repriseapp::oneshot::access_form(&self.form, tree, &ctx.text, px);
            return;
        };
        if let Some(f) = fit.access(&self.form, tree, reprisekit::access::ROOT, &ctx.text, px) {
            tree.set_focus(f);
        }
    }

    fn reader(&mut self, _win: WinId, act: Reader, ctx: &Ctx) -> bool {
        formscroll::reader(self.fit.as_mut(), &mut self.form, act, ctx)
    }
}

/// What of the form `build` makes for each interface's theme at each text size, in each face
/// the interface is drawn for, does not fit its text ([`Form::overflows`]), one line each.
#[cfg(test)]
pub fn overflows(
    mut build: impl FnMut(&Theme, &reprisekit::text::TextRenderer) -> Form,
) -> Vec<String> {
    reprisekit::interfaces::form_overflows(|_, theme, text| {
        vec![("dialog".into(), build(theme, text))]
    })
}

/// A program context at `text_size` for the dialogs' tests.
#[cfg(test)]
pub fn test_ctx(text_size: u32) -> Ctx {
    Ctx::new(
        Theme::default(),
        reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
        IconCache::new(IconTheme::load("hicolor", &[])),
        repriseapp::Waker::noop(),
    )
    .with_size((300, 300))
    .with_text_size(text_size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::time::{Duration, Instant};

    #[test]
    fn a_text_size_change_resizes_a_prompt_to_its_grown_size() {
        let size = (360, 140);
        let mut p = Prompt {
            title: "Allow?".into(),
            size,
            form: Form::new(Vec::new()),
            icon: None,
            window_icon: None,
            accept: "allow",
            cancel: "deny",
            on_accept: Box::new(|_| true),
            on_cancel: Box::new(|_, _| {}),
            parent: None,
            modal: false,
            others: Vec::new(),
            on_change: None,
            job: None,
            fit: None,
            on_token: None,
            asked_by: None,
            answered: false,
        };
        let mut ctx = test_ctx(175);
        let reply = p.event(repriseapp::MAIN, Event::Resized, &mut ctx);
        let want = ctx.forms().text.size(size);
        assert_ne!(want, size);
        assert_eq!(
            reply.size,
            Some(want),
            "the fixed window asks for its 175% size"
        );
        let reply = p.event(repriseapp::MAIN, Event::Resized, &mut test_ctx(100));
        assert_eq!(reply.size, Some(size), "and its own size back at 100%");
    }

    #[test]
    fn a_prompts_job_runs_off_its_ui_thread_and_lands_on_the_next_wake() {
        let ui = std::thread::current().id();
        let mut p = Prompt {
            title: "Allow?".into(),
            size: (360, 140),
            form: Form::new(header(360, "p".into(), "n".into()).into()),
            icon: None,
            window_icon: None,
            accept: "allow",
            cancel: "deny",
            on_accept: Box::new(|_| true),
            on_cancel: Box::new(|_, _| {}),
            parent: None,
            modal: false,
            others: Vec::new(),
            on_change: None,
            job: Some(Job::new(move || {
                assert_ne!(std::thread::current().id(), ui, "not on the UI thread");
                Box::new(|f: &mut Form| f.set_text("note", "done"))
            })),
            fit: None,
            on_token: None,
            asked_by: None,
            answered: false,
        };
        let mut ctx = test_ctx(100);
        assert!(!p.event(repriseapp::MAIN, Event::Wake, &mut ctx).redraw);
        p.start(Waker::noop());
        let start = Instant::now();
        while p.job.as_ref().unwrap().landed.lock().unwrap().is_none() {
            assert!(start.elapsed() < Duration::from_secs(5), "the job lands");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(p.event(repriseapp::MAIN, Event::Wake, &mut ctx).redraw);
        let Some(Control::Label { text, .. }) = p.form.item("note").map(|i| &i.control) else {
            panic!("the note is a label");
        };
        assert_eq!(text, "done");
    }

    #[test]
    fn a_mnemonic_label_becomes_an_access_key() {
        assert_eq!(mnemonic("_Share"), "&Share");
        assert_eq!(mnemonic("A & B"), "A && B");
        assert_eq!(mnemonic("x__y"), "x_y");
        assert_eq!(mnemonic("Allow"), "Allow");
        assert_eq!(mnemonic("_Allow\nonce\tnow"), "&Allow once now");
    }

    #[test]
    fn each_button_of_a_row_gets_an_access_key_of_its_own() {
        for (labels, keyed) in [
            (
                ["Grant Access", "Deny Access"],
                ["&Grant Access", "&Deny Access"],
            ),
            (["Allow", "Don't allow"], ["&Allow", "&Don't allow"]),
            (["Allow", "&Abort"], ["A&llow", "&Abort"]),
            (["&Allow", "&Abort"], ["&Allow", "A&bort"]),
            (["Allow", "R&&A"], ["&Allow", "&R&&A"]),
            (["R&&D", "&Run"], ["R&&&D", "&Run"]),
            (["No", "On"], ["&No", "&On"]),
            (["No", "N"], ["&No", "N(&A)"]),
            (["Разрешить", "Запретить"], ["&Разрешить", "&Запретить"]),
            (["許可", "許可しない"], ["許可(&A)", "許可しない(&B)"]),
            (["아", "&Deny"], ["아(&A)", "&Deny"]),
        ] {
            let mut row = labels.map(String::from);
            key_row(&mut row);
            assert_eq!(row, keyed);
        }
    }

    #[test]
    fn one_line_turns_control_characters_into_spaces() {
        assert_eq!(one_line("Use the\ncamera?\r\tNow"), "Use the camera?  Now");
        assert_eq!(one_line("plain"), "plain");
    }

    #[test]
    fn a_wayland_parent_gives_a_handle_and_an_x11_parent_its_window() {
        assert_eq!(parent_handle("wayland:abc"), Some("abc".to_string()));
        assert_eq!(
            parent_handle("x11:1f"),
            None,
            "an X11 window needs an export"
        );
        assert_eq!(parent_handle("wayland:"), None);
        assert_eq!(parent_handle(""), None);
        assert_eq!(x11_window("x11:1f"), Some(0x1f));
        assert_eq!(x11_window("x11:3a00007"), Some(0x3a0_0007));
        assert_eq!(x11_window("x11:"), None);
        assert_eq!(x11_window("x11:0"), None);
        assert_eq!(x11_window("x11:1g"), None);
        assert_eq!(x11_window("x11:100000000"), None, "X ids are 32-bit");
        assert_eq!(x11_window("wayland:1f"), None);
    }

    #[test]
    fn an_ampersand_in_the_prompt_draws_as_itself() {
        let [prompt, _] = header(391, "R&D Tool wants to see your screen.".into(), "n".into());
        let Control::Label { text, .. } = &prompt.control else {
            panic!("the prompt is a label");
        };
        assert_eq!(
            reprisekit::text::split_mnemonic(text),
            ("R&D Tool wants to see your screen.".to_string(), None)
        );
    }

    #[test]
    fn prompt_lines_and_buttons_sit_on_the_shared_grid() {
        let [prompt, note] = header(391, "p".into(), "n".into());
        assert_eq!(prompt.rect, Rect::new(54, 12, 326, 13), "prompt line");
        assert_eq!(note.rect, Rect::new(54, 38, 326, 13), "note line");
        let [ok, cancel] = buttons(380, 97, ("ok", "OK"), ("cancel", "Cancel"));
        assert_eq!(ok.rect, Rect::new(224, 97, 75, 23), "accept button");
        assert_eq!(cancel.rect, Rect::new(305, 97, 75, 23), "cancel button");
        assert!(matches!(ok.control, Control::Button { default: false, .. }));
        assert!(matches!(
            cancel.control,
            Control::Button { default: true, .. }
        ));
    }

    #[test]
    fn a_large_answer_does_not_block_the_child() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", "head -c 300000 /dev/zero | tr '\\0' a"]);
            let out = run_cmd(cmd, &[], "", None, None, &AtomicBool::new(false));
            let _ = tx.send(out.map(|s| s.len()));
        });
        let got = rx.recv_timeout(std::time::Duration::from_secs(10));
        assert_eq!(got, Ok(Some(300000)), "the whole answer, in time");
    }

    #[test]
    fn docs_split_on_nul_and_skip_empty_ones() {
        let raw: &[u8] = b"a = 1\n\0\0b = 2\n\0tail";
        let got: Vec<String> = docs(raw).collect();
        assert_eq!(
            got,
            vec![
                "a = 1\n".to_string(),
                "b = 2\n".to_string(),
                "tail".to_string()
            ]
        );
    }

    #[test]
    fn docs_drop_a_non_utf8_document_and_keep_the_rest() {
        let raw: &[u8] = b"a = 1\n\0bad = \xff\xfe\n\0b = 2\n";
        let got: Vec<String> = docs(raw).collect();
        assert_eq!(got, vec!["a = 1\n".to_string(), "b = 2\n".to_string()]);
    }

    #[test]
    fn a_live_child_gets_the_input_then_each_update() {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send("second".to_string()).unwrap();
        drop(tx);
        let out = run_cmd(
            Command::new("cat"),
            &[],
            "first",
            Some(rx),
            None,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(out, "first\0second\0");
    }

    #[test]
    fn child_gets_sigterm_when_its_spawning_thread_exits() {
        let mut child = std::thread::spawn(|| {
            let mut cmd = Command::new("sleep");
            cmd.arg("30");
            spawn_tied(cmd).expect("spawn sleep")
        })
        .join()
        .unwrap();
        let start = Instant::now();
        let status = loop {
            if let Some(s) = child.try_wait().unwrap() {
                break s;
            }
            if start.elapsed() > Duration::from_secs(5) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the child should die with SIGTERM once its spawner is gone");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(status.signal(), Some(libc::SIGTERM), "killed by SIGTERM");
    }
}
