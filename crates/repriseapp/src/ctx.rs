//! The handle a program gets with each event and draw, and the waker for its threads.

use crate::{Slot, WinId, heads};
use reprisekit::controls::menu::MenuCtx;
use reprisekit::icontheme::{IconCache, IconTheme};
use reprisekit::raster::Rect;
use reprisekit::text::TextRenderer;
use reprisekit::theme::{TextUnits, Theme};
use smithay_client_toolkit::reexports::calloop::ping::{Ping, PingSource, make_ping};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

pub struct Ctx {
    /// The look's theme at the text size, the program laying its lists, menus and bars out with
    /// [`Theme::controls`]; at 100% for a program that opts out of
    /// [`Extended::text_sized`](crate::Extended::text_sized). Forms draw with [`Ctx::forms`].
    pub theme: Theme,
    /// `[accessibility] text_size`, in percent.
    pub text_size: u32,
    /// The look's UI font at 100%. A `[fonts]` change replaces it, so a dialog's clone is taken
    /// again.
    pub text: Rc<TextRenderer>,
    pub icons: IconCache,
    pub caret_on: bool,
    /// Client size, logical px.
    pub size: (i32, i32),
    pub maximized: bool,
    /// The window is at the size its program picked, held inside the compositor's bounds:
    /// neither the user nor the compositor sized it since. A program keeps only other sizes.
    pub at_pick: bool,
    /// [`Flyout::at`](crate::Flyout::at); none for other windows.
    pub flyout: Option<crate::FlyoutPoint>,
    /// An assistive technology reads the tree: a program may then read text it shows only as
    /// pictures.
    pub reader: bool,
    pub wake: Waker,
    pub heads: heads::HeadRequests,
    /// Set by a control that steps on its own while held (a sheet's scrollbar arrow,
    /// [`keys::sheet_input`](crate::keys::sheet_input)): the host sends an `Event::Tick`.
    pub(crate) want_tick: std::cell::Cell<bool>,
    /// The main window's xdg-foreign handle once [`Ctx::export_main`] asked for it and the
    /// compositor answered: a child process's window passed it opens owned by the main window.
    pub main_handle: Option<String>,
    pub(crate) want_export: std::cell::Cell<bool>,
    /// The largest output's logical size; `None` until the compositor names one.
    pub output_size: Option<(i32, i32)>,
    /// The largest client area this window may take, its screen less the taskbar and its frame.
    /// `None` until the compositor names one.
    pub(crate) bounds: Option<(i32, i32)>,
    /// Every output's connector name ("DP-1"), as `[[outputs]] name` matches it.
    pub screens: Vec<String>,
    /// The output the main window entered first of those it is on.
    pub screen: Option<String>,
    /// Each tool window's frame the compositor reported ([`Ctx::child_over`]).
    pub tool_frames: Vec<(WinId, Rect)>,
    /// Super is held, for a hot-key field: [`Mods`](crate::Mods) carries no Super and the key may
    /// have gone down before the focus.
    pub logo_held: bool,
    /// Turns the wheel into zoom.
    pub ctrl_held: bool,
    /// The sign the last key pressed types and the keysym a chord on it reads instead, for a
    /// hot-key field (`Layouts::before_sign`).
    pub(crate) before_sign: Option<(u32, u32)>,
    /// What a chord on the last key pressed goes by while no shortcut is on the sign it types, as 1
    /// on the French `&` (`Layouts::stands_for`).
    pub stands_for: Option<u32>,
    /// Through ext-background-effect-v1.
    pub blur_offered: bool,
    /// A finger made the last left press. Known only under Reprise.
    pub finger: bool,
}

impl Ctx {
    /// A flyout's click point in its canvas at [`Ctx::size`]; (0, 0) for other windows.
    pub fn anchor(&self) -> (i32, i32) {
        self.flyout.map_or((0, 0), |p| p.anchor(self.size))
    }

    /// A test's handle: `theme`'s font and an icon theme that nothing carries, in a 0x0 window.
    #[doc(hidden)]
    pub fn for_tests(theme: Theme) -> Ctx {
        let text = Rc::new(TextRenderer::load(&theme.fonts));
        Ctx::new(theme, text, IconCache::new(IconTheme::load("test", &[])), waker())
    }

    /// A handle at 100% text in a 0x0 window.
    pub(crate) fn new(theme: Theme, text: Rc<TextRenderer>, icons: IconCache, wake: Waker) -> Ctx {
        Ctx {
            theme,
            text_size: 100,
            text,
            icons,
            caret_on: true,
            size: (0, 0),
            maximized: false,
            at_pick: false,
            flyout: None,
            reader: false,
            wake,
            heads: Default::default(),
            want_tick: Default::default(),
            main_handle: None,
            want_export: Default::default(),
            output_size: None,
            bounds: None,
            screens: Vec::new(),
            screen: None,
            tool_frames: Vec::new(),
            logo_held: false,
            ctrl_held: false,
            before_sign: None,
            stands_for: None,
            finger: false,
            blur_offered: false,
        }
    }

    /// The compositor's glass where it offers blur and the look frames flyouts as small windows.
    pub fn flyout_backdrop(&self) -> reprisekit::flyout::Backdrop {
        match self.blur_offered && reprisekit::flyout::look(&self.theme).is_some() {
            true => reprisekit::flyout::Backdrop::Blurred,
            false => reprisekit::flyout::Backdrop::None,
        }
    }

    /// Asks for the next [`Event::Tick`](crate::Event::Tick) while an arrow of a bar is `held`.
    pub fn tick_while(&self, held: bool) {
        self.want_tick.set(self.want_tick.get() || held);
    }

    /// For [`Ctx::main_handle`].
    pub fn export_main(&self) {
        self.want_export.set(true);
    }

    pub fn with_size(mut self, size: (i32, i32)) -> Ctx {
        self.size = size;
        self
    }

    pub fn with_text_size(mut self, text_size: u32) -> Ctx {
        self.text_size = text_size;
        self
    }

    /// The theme at the text size for forms, property sheets, wizards and message boxes, laid out
    /// at 100%: their window is `forms().text.size` of its 100% size.
    pub fn forms(&self) -> Theme {
        if self.theme.text.is_one() {
            self.theme.with_form_text(self.text_size)
        } else {
            self.theme.clone()
        }
    }

    /// [`Ctx::forms`] at the largest text size, up to [`Ctx::text_size`], at which a 100% layout of
    /// `size` fits `room`; at 100% when none does.
    pub fn forms_within(&self, size: (i32, i32), room: (i32, i32)) -> Theme {
        let mut t = self.forms();
        t.text = (t.text.fitting(size.0, room.0)).fitting(size.1, room.1);
        t.fonts.size_px = t.text.px(self.base_px());
        t
    }

    /// How [`Ctx::forms`] grows a 100% layout, without building its theme.
    pub fn form_units(&self) -> TextUnits {
        let base = self.base_px();
        TextUnits::new(reprisekit::theme::text_px(base, self.text_size), base)
    }

    /// For a menu on popups, not one drawn in the window: the largest output, no larger than
    /// [`Ctx::bounds`]. The window before an output is known.
    pub fn menu_within(&self) -> Rect {
        let (w, h) = self.output_size.unwrap_or(self.size);
        let (most_w, most_h) = self.bounds.unwrap_or((w, h));
        Rect::new(0, 0, w.min(most_w), h.min(most_h))
    }

    /// For a menu on popups ([`Ctx::menu_within`]).
    pub fn menu_ctx(&self) -> MenuCtx<'_> {
        MenuCtx { text: &self.text, theme: &self.theme, within: self.menu_within() }
    }

    /// The frame of tool window `win` ([`Caption::Tool`](crate::Caption::Tool)),
    /// logical px relative to its owner's client area; `None` until the compositor tells.
    pub fn child_over(&self, win: WinId) -> Option<Rect> {
        (self.tool_frames.iter()).find_map(|&(w, r)| (w == win).then_some(r))
    }

    /// True when it differs from the one noted.
    pub(crate) fn tool_frame_moved(&mut self, win: WinId, frame: Rect) -> bool {
        if self.tool_frames.contains(&(win, frame)) {
            return false;
        }
        self.tool_frames.retain(|&(w, _)| w != win);
        self.tool_frames.push((win, frame));
        true
    }

    pub(crate) fn aim(&mut self, s: &Slot) {
        self.size = s.fit.size;
        self.bounds = s.fit.bounds;
        self.maximized = s.maximized;
        self.at_pick = s.fit.at_pick();
        self.flyout = s.flyout;
        self.reader = s.access.state.active;
    }

    /// At 100% text; a form's `units().px(..)` grows it.
    pub fn base_px(&self) -> u32 {
        self.theme.text.base_px(self.theme.fonts.size_px)
    }

    /// Run `draw` with the look's style built for a canvas at `scale`. The theme's metrics stay at
    /// 1: a program lays out in logical px.
    pub fn at_scale<T>(&mut self, scale: i32, draw: impl FnOnce(&Ctx) -> T) -> T {
        let look = self.theme.look.at_scale(scale);
        let rest = std::mem::replace(&mut self.theme.look, look);
        let out = draw(self);
        self.theme.look = rest;
        out
    }

    /// Whether the theme's look draws parts under the pointer apart: a
    /// host redraws for a hover change only then.
    pub fn styled(&self) -> bool {
        self.theme.look.lights_pointer()
    }

    /// Whether the icon scale moved off `*seen`, which then holds it. A program keeping
    /// pictures between events fetches them again when it did; 0 has never seen one.
    pub fn icon_scale_moved(&self, seen: &mut i32) -> bool {
        let now = self.icons.scale();
        std::mem::replace(seen, now) != now
    }
}

/// For [`box_icon`](crate::box_icon).
pub const ERROR_ICON: &[&str] = &["dialog-error", "dialog-warning"];
/// Also for a risky question.
pub const WARNING_ICON: &[&str] = &["dialog-warning", "dialog-error"];
pub const QUESTION_ICON: &[&str] = &["dialog-question", "dialog-warning"];
pub const INFO_ICON: &[&str] = &["dialog-information"];

/// Wakes the event loop from any thread: `Event::Wake` on `MAIN`.
#[derive(Clone)]
pub struct Waker(pub(crate) Arc<Ping>);

impl Waker {
    pub fn wake(&self) {
        self.0.ping();
    }

    /// Once: a caller that compares a clock starts the clock first.
    pub fn wake_after(&self, after: std::time::Duration) {
        let waker = self.clone();
        reprisebus::thread::start("wake-after", move || {
            std::thread::sleep(after);
            waker.wake();
        });
    }

    /// [`Waker::wake`] for what takes a closure.
    pub fn waking(&self) -> impl Fn() + Send + Sync + 'static {
        let waker = self.clone();
        move || waker.wake()
    }

    fn pair() -> (Waker, PingSource) {
        let (ping, source) = make_ping().expect("ping");
        (Waker(Arc::new(ping)), source)
    }
}

thread_local! {
    /// The source is gone once the loop has it.
    static LOOP: RefCell<Option<(Waker, Option<PingSource>)>> = const { RefCell::new(None) };
}

/// The waker of the loop this thread runs or will run. A wake sent before the loop starts is
/// delivered at its first turn.
pub fn waker() -> Waker {
    LOOP.with_borrow_mut(|l| {
        let (waker, _) = l.get_or_insert_with(|| {
            let (waker, source) = Waker::pair();
            (waker, Some(source))
        });
        waker.clone()
    })
}

/// [`waker`] and its source, for the loop that starts on this thread.
pub(crate) fn loop_ping() -> (Waker, PingSource) {
    LOOP.with_borrow_mut(|l| {
        let (waker, source) = match l.take() {
            Some((waker, Some(source))) => (waker, source),
            _ => Waker::pair(),
        };
        *l = Some((waker.clone(), None));
        (waker, source)
    })
}

pub(crate) struct WakeOnDrop(pub Waker);

impl Drop for WakeOnDrop {
    fn drop(&mut self) {
        self.0.wake();
    }
}

/// A worker thread's end of a channel to the program, which drains the [`Receiver`] on
/// `Event::Wake`.
pub struct Poster<M> {
    tx: Sender<M>,
    waker: Waker,
}

impl<M> Clone for Poster<M> {
    fn clone(&self) -> Self {
        Poster { tx: self.tx.clone(), waker: self.waker.clone() }
    }
}

impl<M> Poster<M> {
    pub fn channel(waker: Waker) -> (Poster<M>, Receiver<M>) {
        let (tx, rx) = channel();
        (Poster { tx, waker }, rx)
    }

    pub fn post(&self, m: M) {
        self.send(m);
    }

    /// False once the receiver is gone.
    pub fn send(&self, m: M) -> bool {
        let kept = self.tx.send(m).is_ok();
        if kept {
            self.waker.wake();
        }
        kept
    }
}

/// Whether a screen reader's Focus on the button `name` of window `win` gives it the keyboard.
pub fn reader_focus_for_tests(app: &mut dyn crate::App, win: WinId, name: &str, ctx: &Ctx) -> bool {
    use reprisekit::access::{Tree, accesskit::Role};
    let read = |app: &mut dyn crate::App| {
        let mut tree = Tree::window("T", ctx.size);
        crate::access_window(app, win, &mut tree, ctx);
        tree
    };
    let tree = read(app);
    let id = tree.find(Role::Button, name).unwrap_or_else(|| panic!("no button {name}"));
    let b = tree.get(id).and_then(|n| n.bounds()).expect("bounds");
    let at = ((b.x0 + b.x1) as i32 / 2, (b.y0 + b.y1) as i32 / 2);
    app.reader(win, crate::Reader::Focus(at), ctx) && read(app).focus() == id
}

/// Presses the scroll arrow at (`x`, `y`) of window `win` and ticks as the run loop does, until
/// what `pos` reads moves on past the press. Panics when `app` asks for no more ticks before.
pub fn hold_arrow_for_tests<A: crate::App, T: PartialEq>(
    app: &mut A,
    win: WinId,
    (x, y): (i32, i32),
    ctx: &mut Ctx,
    pos: impl Fn(&A) -> T,
) {
    use crate::{BTN_LEFT, Event, Mods, PointerInput};
    let (button, mods) = (BTN_LEFT, Mods::default());
    let press = PointerInput::Press { x, y, button, time: 0, mods };
    let mut reply = app.event(win, Event::Pointer(press), ctx);
    let pressed = pos(app);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while pos(app) == pressed {
        assert!(std::time::Instant::now() < end, "a held arrow goes on");
        assert!(ctx.want_tick.take() || reply.tick, "a held arrow asks for a tick");
        std::thread::sleep(std::time::Duration::from_millis(5));
        reply = app.event(win, Event::Tick, ctx);
    }
    let idle = crate::Reply { tick: reply.tick, ..crate::Reply::none() };
    assert!(reply != idle, "the window draws what scrolled");
    let release = PointerInput::Release { x, y, button, mods };
    app.event(win, Event::Pointer(release), ctx);
    ctx.want_tick.take();
    assert!(!(app.event(win, Event::Tick, ctx).tick | ctx.want_tick.take()), "let go");
}
