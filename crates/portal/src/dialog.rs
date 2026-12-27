//! The portal's dialogs. Each runs as our own child (`reprise-portal --pick`, `--permit`,
//! `--access`, `--file`, `--appchoose`), so its Wayland connection closes with it and a toolkit
//! failure cannot take the daemon down. `run_toml` is the parent's end for most: the child reads
//! one TOML document on stdin (`read_input`), including the asking window's handle, and opens owned
//! by and modal to that window. `--appchoose` keeps stdin open through `run_live`: the request and
//! each refill are NUL-separated TOML documents, read with `docs`. `Prompt` is the child's window:
//! a 32 px icon at (12, 12), two text lines from x 54 on lines 12 and 38, and accept and cancel
//! buttons at the bottom right.

use crate::inputlink::Asks;
use repriseapp::formscroll;
use repriseapp::keys::form_input;
use repriseapp::{App, Ctx, Event, Reader, Reply, Waker, WinId};
use reprisebus::asker::Asker;
use reprisebus::mutex::lock;
use reprisefs::filechild::END;
use reprisekit::access::Tree;
use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::icontheme::IconCache;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{access_key, escape_mnemonic, split_mnemonic};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::cell::{Cell, RefCell};
use std::io::{BufRead, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Where [`run_toml`] tells of its prompts; the portal sets it as it starts.
static LINK: OnceLock<crate::inputlink::Link> = OnceLock::new();

/// Tell the compositor behind `link` of the prompts from here on.
pub fn tell(link: crate::inputlink::Link) {
    let _ = LINK.set(link);
}

/// [`run_toml`] for a box only the person answers, keeping stdin open: `input` and each document
/// arriving on `updates` are written with a trailing NUL until the child exits or the sender drops.
pub fn run_live<I: Serialize, O: DeserializeOwned>(
    args: &[&str],
    input: &I,
    updates: Receiver<String>,
    cancel: &AtomicBool,
) -> Option<O> {
    run_typed(own_exe(), args, input, Some(updates), None, cancel)
}

thread_local! {
    static ASKER: RefCell<Option<Asker>> = const { RefCell::new(None) };
    static UNNAMED: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Where a dialog finds the program it is for, as in its window's tag.
const ASKED_BY: &str = "REPRISE_ASKED_BY";

/// Runs `dialog`, telling each dialog it starts on this thread that `asker` asked for it, and
/// [`unnamed`] the pid in `unnamed`.
pub fn asked_for<T>(asker: Asker, unnamed: Option<u32>, dialog: impl FnOnce() -> T) -> T {
    ASKER.set(Some(asker));
    UNNAMED.set(unnamed);
    let out = dialog();
    ASKER.set(None);
    UNNAMED.set(None);
    out
}

/// The host program without an app id that the dialog under way on this thread is for.
pub fn unnamed() -> Option<u32> {
    UNNAMED.get()
}

/// In a dialog: the program it is for ([`repriseapp::Extended::asked_by`]).
pub fn asked_by() -> Option<Asker> {
    Asker::split(&std::env::var(ASKED_BY).ok()?).1
}

/// Our running image through /proc/self/exe, which still execs after an
/// upgrade replaced the file, where the path would be " (deleted)".
fn own_exe() -> Command {
    let mut cmd = Command::new("/proc/self/exe");
    cmd.arg0("reprise-portal");
    reprisebus::instance::Handoff::default().apply(&mut cmd);
    if let Some(asker) = ASKER.with_borrow(Clone::clone) {
        cmd.env(ASKED_BY, asker.onto(""));
    }
    cmd
}

/// [`run_toml`] and [`run_live`] for any command.
fn run_typed<I: Serialize, O: DeserializeOwned>(
    cmd: Command,
    args: &[&str],
    input: &I,
    updates: Option<Receiver<String>>,
    asks: Option<Asks>,
    cancel: &AtomicBool,
) -> Option<O> {
    let text = toml::to_string(input).map_err(|e| log::warn!("dialog {args:?} input: {e}")).ok()?;
    let out = run_cmd(cmd, args, &text, updates, asks, cancel).filter(|out| !out.is_empty())?;
    toml::from_str(&out).map_err(|e| log::warn!("dialog {args:?} answer: {e}")).ok()
}

/// How often a wait for the person looks whether its request was closed.
pub(crate) const CHECK: Duration = Duration::from_millis(250);

/// What the child says up to its [`END`]; None when it ends without one or `cancel` ends it. With
/// `updates`, stdin stays open as in `run_live`.
fn run_cmd(
    mut cmd: Command,
    args: &[&str],
    input: &str,
    updates: Option<Receiver<String>>,
    asks: Option<Asks>,
    cancel: &AtomicBool,
) -> Option<String> {
    cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = spawn_tied(cmd).map_err(|e| log::warn!("dialog {args:?}: {e}")).ok()?;
    let _told = (LINK.get().zip(asks)).and_then(|(l, asks)| l.describe_prompt(child.id(), asks));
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
    let mut out = Vec::new();
    while !out.ends_with(&[END]) {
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
            // Not SIGKILL, after which a thread blocked on a dead mount would keep the window up.
            // SAFETY: the child is not waited for yet, so its pid is still its own.
            unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
            break;
        }
        if let Ok(0) = reprisebus::ready(&stdout, libc::POLLIN, Some(CHECK)) {
            continue;
        }
        let mut part = [0; 8192];
        match stdout.read(&mut part) {
            Ok(n) if n > 0 => out.extend_from_slice(&part[..n]),
            _ => break,
        }
    }
    reprisefs::subprocess::reap(child);
    (out.pop() == Some(END)).then(|| String::from_utf8(out).ok())?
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
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// A title in which a program may have more to say than its name: it is too short for the sentence
/// with the app id.
pub fn short_title(title: &str) -> String {
    reprisekit::elide::shorten(reprisefs::names::shown_line(title, usize::MAX), 50)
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
    parent_window.strip_prefix("wayland:").filter(|h| !h.is_empty()).map(str::to_string)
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
const EXPORT_WAIT: Duration = Duration::from_secs(2);

impl Parent {
    /// An `x11:` window counts only when its X client is the process that made the request at
    /// `handle`; otherwise the dialog opens ownerless.
    pub async fn resolve(
        frontend: &crate::Frontend,
        link: &crate::inputlink::Link,
        handle: &str,
        parent_window: &str,
    ) -> Parent {
        let ownerless = || Parent { handle: None, _export: None };
        let Some(xid) = x11_window(parent_window) else {
            return Parent { handle: parent_handle(parent_window), _export: None };
        };
        let Some(pid) = frontend.requester_pid(handle).await else {
            return ownerless();
        };
        let export = link.export_x11(xid, pid);
        match reprisebus::or_late(EXPORT_WAIT, export.answer()).await.flatten() {
            Some(h) => Parent { handle: Some(h), _export: Some(export) },
            None => ownerless(),
        }
    }
}

/// What our own binary, run with `args` and `input`, gives [`answer`]; None when it fails, says
/// nothing that parses or `cancel` kills it. `asks` is None for a box only the person answers.
pub fn run_toml<I: Serialize, O: DeserializeOwned>(
    args: &[&str],
    input: &I,
    asks: Option<Asks>,
    cancel: &AtomicBool,
) -> Option<O> {
    run_typed(own_exe(), args, input, None, asks, cancel)
}

/// The child's answer to the portal, on stdout.
pub fn answer(out: &impl Serialize) {
    match toml::to_string(out) {
        Ok(s) => {
            print!("{s}{}", char::from(END));
            let _ = std::io::stdout().flush();
        }
        Err(e) => log::warn!("dialog answer: {e}"),
    }
}

pub fn read_input<T: DeserializeOwned>() -> Option<T> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).ok()?;
    toml::from_str(&text).map_err(|e| log::warn!("dialog input: {e}")).ok()
}

/// With SIGTERM as the parent-death signal, so a dialog left by a killed portal closes. It follows
/// the spawning thread, which stays until the child answered.
fn spawn_tied(mut cmd: Command) -> std::io::Result<Child> {
    reprisefs::subprocess::die_with_thread_by(&mut cmd, libc::SIGTERM);
    cmd.spawn()
}

pub const TEXT_X: i32 = 54;
pub const ICON_PX: i32 = 32;
pub const ICON_AT: (i32, i32) = (12, 12);
/// The header's two lines' tops.
pub const PROMPT_Y: i32 = 12;
pub const NOTE_Y: i32 = 38;

/// The icon theme repriseapp loads. A prompt resolves its icons before its
/// window opens, since the first frame is drawn before any event.
pub fn icons() -> IconCache {
    IconCache::new(repriseapp::start_icon_theme())
}

/// Whether [`icons`] would find a name; the theme is read at the first one asked for. Blocking.
pub fn has_icon() -> impl FnMut(&str) -> bool {
    let mut theme = None;
    move |name| {
        (theme.get_or_insert_with(repriseapp::start_icon_theme)).lookup(name, ICON_PX, 1).is_some()
    }
}

/// The two lines beside the header icon in a client `w` wide: `prompt` on
/// line 12, `note` on line 38, both ending 11 px from the right. Both are
/// plain text: an `&` (in an app's name) draws as itself.
pub fn header(w: i32, prompt: String, note: String) -> [Item; 2] {
    let line = |id, y, text: String| {
        Item::label(
            id,
            Rect::new(TEXT_X, y, w - TEXT_X - 11, LINE_H),
            &reprisekit::text::escape_mnemonic(&text),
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
        Item::button(id, Rect::new(x, y, BUTTON_W, BUTTON_H), label, true, default)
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
        Job { run: Some(Box::new(run)), landed: Arc::default() }
    }
}

/// A prompt's window: `icon` over `form`, fixed at `size` (100% text), owned by `parent` and, when
/// `modal`, blocking it. `accept` runs `on_accept`, which returns whether the prompt is answered;
/// any other close runs `on_cancel` and quits. The first answer or close stands: input queued
/// behind it in the same dispatch runs neither callback.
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
        Reply { handoffs: waits.into(), quit: !waits, ..Default::default() }
    }

    fn cancelled(&mut self, how: Refusal) -> Reply {
        if std::mem::replace(&mut self.answered, true) {
            return Reply::none();
        }
        (self.on_cancel)(&self.form, how);
        Reply::quit()
    }
}

impl App for Prompt {
    fn title(&self) -> String {
        self.title.clone()
    }

    fn app_id(&self) -> String {
        crate::APP_ID.into()
    }

    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        ctx.form_units().size(self.size)
    }

    fn start(&mut self, waker: Waker) -> repriseapp::Start {
        if let Some(job) = &mut self.job
            && let Some(run) = job.run.take()
        {
            let landed = job.landed.clone();
            reprisebus::thread::start("prompt-job", move || {
                let done = run();
                *lock(&landed) = Some(done);
                waker.wake();
            });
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
                Reply::quit()
            }
            Event::Wake => {
                let landed = (self.job.as_ref()).and_then(|j| lock(&j.landed).take());
                match landed {
                    Some(apply) => {
                        apply(&mut self.form);
                        Reply::redraw()
                    }
                    None => Reply::none(),
                }
            }
            Event::Resized => {
                if let Some(fit) = &mut self.fit {
                    formscroll::refit(fit, &mut self.form, ctx);
                }
                Reply::redraw()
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
        form::draw(c, &ctx.text, &forms.paint(), &self.form, true, px);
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
            fit.draw(c, &forms.paint(), &self.form);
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
        asked_by()
    }

    fn modal(&self) -> bool {
        self.modal
    }

    /// The dialog caption even when the request names no window to own it.
    fn caption(&self, _win: WinId) -> repriseapp::Caption {
        repriseapp::Caption::Fixed
    }

    fn access(&mut self, _win: WinId, tree: &mut Tree, ctx: &Ctx) {
        if let Some(window) = tree.get_mut(reprisekit::access::ROOT) {
            window.set_label(short_title(&self.title));
        }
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
    mut build: impl FnMut(&reprisekit::theme::Theme, &reprisekit::text::TextRenderer) -> Form,
) -> Vec<String> {
    reprisekit::interfaces::form_overflows(|_, theme, text| {
        vec![("dialog".into(), build(theme, text))]
    })
}

/// A program context at `text_size` for the dialogs' tests.
#[cfg(test)]
pub fn test_ctx(text_size: u32) -> Ctx {
    Ctx::new(
        reprisekit::theme::Theme::default(),
        reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
        IconCache::new(reprisekit::icontheme::IconTheme::load("hicolor", &[])),
        repriseapp::waker(),
    )
    .with_size((300, 300))
    .with_text_size(text_size)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use reprisekit::text::TextRenderer;
    use reprisekit::theme::Theme;
    use std::os::unix::process::ExitStatusExt;
    use std::time::Instant;

    /// `form` as its dialog of `size` draws it.
    pub(crate) fn drawn(
        form: &Form,
        size: (i32, i32),
        text: &TextRenderer,
        theme: &Theme,
    ) -> Canvas {
        let mut c = Canvas::new(size.0 as u32, size.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(&mut c, text, &theme.paint(), form, true, theme.fonts.size_px);
        c
    }

    /// All that a reader says as a window of `form` opens, after its title.
    pub(crate) fn heard(form: &Form) -> String {
        use reprisekit::access::{ROOT, accesskit::Role};
        let mut tree = Tree::window("T", (300, 300));
        let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
        repriseapp::oneshot::access_form(form, &mut tree, &text, 11);
        let window = tree.get(ROOT).unwrap();
        assert_eq!(window.role(), Role::AlertDialog);
        window.description().unwrap_or_default().into()
    }

    #[test]
    fn a_dialog_is_told_who_asked_for_it() {
        let told = || {
            let cmd = own_exe();
            let (_, value) = cmd.get_envs().find(|(name, _)| *name == ASKED_BY)?;
            Asker::split(value?.to_str()?).1
        };
        let asker = Asker { app_id: Some("org.example.App".into()), ..Asker::process(41) };
        assert_eq!(
            asked_for(asker.clone(), Some(41), || (told(), unnamed())),
            (Some(asker), Some(41))
        );
        assert_eq!((told(), unnamed()), (None, None));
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
                assert_ne!(std::thread::current().id(), ui);
                Box::new(|f: &mut Form| f.set_text("note", "done"))
            })),
            fit: None,
            on_token: None,
            answered: false,
        };
        let large = test_ctx(175);
        assert_eq!(p.initial_size(&large), large.forms().text.size(p.size), "the buttons fit");
        let mut ctx = test_ctx(100);
        assert!(!p.event(repriseapp::MAIN, Event::Wake, &mut ctx).redraw);
        p.start(repriseapp::waker());
        reprisebus::testbus::until("the job lands", || {
            p.job.as_ref().unwrap().landed.lock().unwrap().is_some()
        });
        assert!(p.event(repriseapp::MAIN, Event::Wake, &mut ctx).redraw);
        assert_eq!(p.form.label("note"), Some("done"));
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
            (["Grant Access", "Deny Access"], ["&Grant Access", "&Deny Access"]),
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
        assert_eq!(parent_handle("x11:1f"), None, "an X11 window needs an export");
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
        assert_eq!(prompt.rect, Rect::new(54, 12, 326, 13));
        assert_eq!(note.rect, Rect::new(54, 38, 326, 13));
        let [ok, cancel] = buttons(380, 97, ("ok", "OK"), ("cancel", "Cancel"));
        assert_eq!(ok.rect, Rect::new(224, 97, 75, 23));
        assert_eq!(cancel.rect, Rect::new(305, 97, 75, 23));
        assert!(matches!(ok.control, Control::Button { default: false, .. }));
        assert!(matches!(cancel.control, Control::Button { default: true, .. }));
    }

    /// What `script` says to a caller that never closes it.
    fn said(script: &str, updates: Option<Receiver<String>>) -> Option<String> {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", script]);
        run_cmd(cmd, &[], "first", updates, None, &AtomicBool::new(false))
    }

    #[test]
    fn the_answer_is_what_stands_before_its_end_mark_whatever_the_child_does_after() {
        let large = "head -c 300000 /dev/zero | tr '\\0' a; printf '\\0'";
        assert_eq!(said(large, None).map(|s| s.len()), Some(300_000), "past a pipe's room");
        let start = Instant::now();
        assert_eq!(said("printf 'x\\0'; exec sleep 60", None), Some("x".into()));
        assert!(start.elapsed() < Duration::from_secs(60), "waits for no exit");
        assert_eq!(said("printf x", None), None, "cut short");
    }

    #[test]
    fn a_closed_request_has_its_child_take_its_window_down() {
        use reprisebus::testbus::until;
        let dir = tempfile::tempdir().unwrap();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "trap '>gone; exit' TERM; >up; while :; do sleep 0.05; done"]);
        cmd.current_dir(dir.path());
        let there = |name| dir.path().join(name).exists();
        let cancel = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                until("the child is up", || there("up"));
                cancel.store(true, Ordering::SeqCst);
            });
            assert_eq!(run_cmd(cmd, &[], "", None, None, &cancel), None);
            until("the child ends by its own handler", || there("gone"));
        });
    }

    #[test]
    fn no_output_and_output_that_does_not_parse_are_a_dismissal() {
        use crate::permit::{Answer, Input, RemoteAnswer};
        let answered = |says: &str| {
            let mut cmd = Command::new("printf");
            cmd.args(["%s\\0", says]);
            let cancel = AtomicBool::new(false);
            let out = run_typed(cmd, &[], &Input::default(), None, None, &cancel);
            let given: RemoteAnswer = out.unwrap_or_default();
            given
        };
        let allow = Answer::Allow { remember: true };
        let given = RemoteAnswer { answer: allow, clipboard: true, prompts: false };
        let said = toml::to_string(&given).unwrap();
        assert_eq!(answered(&said), given);
        let cut_short = &said[..said.len() - 3];
        for says in ["", "yes", "answer = \"Deny\"", "answer = \"Allow\"", cut_short] {
            assert_eq!(answered(says).answer, Answer::Dismissed, "{says:?}");
        }
    }

    #[test]
    fn docs_split_on_nul_and_skip_empty_and_non_utf8_ones() {
        let raw: &[u8] = b"a = 1\n\0\0bad = \xff\xfe\n\0b = 2\n\0tail";
        assert_eq!(docs(raw).collect::<Vec<_>>(), ["a = 1\n", "b = 2\n", "tail"]);
    }

    #[test]
    fn a_live_child_gets_the_input_then_each_update() {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send("second".to_string()).unwrap();
        drop(tx);
        let out = said("tr '\\0' ,; printf '\\0'", Some(rx));
        assert_eq!(out.as_deref(), Some("first,second,"));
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
        assert_eq!(status.signal(), Some(libc::SIGTERM));
    }
}
