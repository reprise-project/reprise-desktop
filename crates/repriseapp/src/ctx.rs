//! The handle a program gets with each event and draw, and the waker for its threads.

use crate::{Slot, WinId, heads};
use reprisekit::icontheme::IconCache;
use reprisekit::raster::Rect;
use reprisekit::text::TextRenderer;
use reprisekit::theme::{TextUnits, Theme};
use smithay_client_toolkit::reexports::calloop::ping::{Ping, make_ping};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

pub struct Ctx {
    /// The look's theme at the text size, the program laying its lists, menus and bars out with
    /// [`Theme::controls`]; at 100% for a program that opts out of
    /// [`Extended::text_sized`](crate::Extended::text_sized). Forms draw with [`Ctx::forms`].
    pub theme: Theme,
    /// `[accessibility] text_size`, in percent: what a program grows its
    /// forms ([`Ctx::forms`]) and its document's text (the edit control) by.
    pub text_size: u32,
    /// The look's UI font at 100%, shared: a program holding a clone for its dialogs takes it
    /// again from here, as a `[fonts]` change replaces it.
    pub text: Rc<TextRenderer>,
    pub icons: IconCache,
    pub caret_on: bool,
    /// The window's client size, logical px.
    pub size: (i32, i32),
    pub maximized: bool,
    /// The window is at the size its program picked, held inside the compositor's bounds:
    /// neither the user nor the compositor sized it since. A program keeps only other sizes.
    pub at_pick: bool,
    /// A flyout's click point ([`Flyout::at`](crate::Flyout::at)); none for other windows.
    pub flyout: Option<crate::FlyoutPoint>,
    /// An assistive technology reads the window's tree: a program may then read text it shows
    /// only as pictures, for [`App::access`](crate::App::access) to hand on.
    pub reader: bool,
    /// Wakes the event loop with `Event::Wake` on `MAIN` from any thread.
    pub wake: Waker,
    pub heads: heads::HeadRequests,
    /// Set while handling an event by a control that steps on its own while held (a sheet's
    /// scrollbar arrow, [`keys::sheet_input`](crate::keys::sheet_input)): the host sends the window
    /// an `Event::Tick`.
    pub(crate) want_tick: std::cell::Cell<bool>,
    /// The main window's xdg-foreign handle once [`Ctx::export_main`] asked for it and the
    /// compositor answered: a child process's window passed it opens owned by the main window.
    pub main_handle: Option<String>,
    pub(crate) want_export: std::cell::Cell<bool>,
    /// The largest output's logical size; `None` until the compositor names one.
    pub output_size: Option<(i32, i32)>,
    /// Every output's connector name ("DP-1"), as `[[outputs]] name` matches it.
    pub screens: Vec<String>,
    /// The connector name of the output the main window entered first of those it is on.
    pub screen: Option<String>,
    /// Each tool window's frame the compositor reported ([`Ctx::child_over`]).
    pub tool_frames: Vec<(WinId, Rect)>,
    /// Super is held, as the last wl_keyboard.modifiers said: a hot-key field reads it, since
    /// [`Mods`](crate::Mods) carries no Super and the key may have gone down before the focus.
    pub logo_held: bool,
    /// The compositor offers blur under a surface (ext-background-effect-v1).
    pub blur_offered: bool,
}

impl Ctx {
    /// A flyout's click point in its canvas at [`Ctx::size`]; (0, 0) for other windows.
    pub fn anchor(&self) -> (i32, i32) {
        self.flyout.map_or((0, 0), |p| p.anchor(self.size))
    }

    /// A handle at 100% text in a 0x0 window; set the rest with the `with_*` builders or fields.
    pub fn new(theme: Theme, text: Rc<TextRenderer>, icons: IconCache, wake: Waker) -> Ctx {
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
            screens: Vec::new(),
            screen: None,
            tool_frames: Vec::new(),
            logo_held: false,
            blur_offered: false,
        }
    }

    /// What a flyout's panel draws its border over: the compositor's glass where it offers blur
    /// and the look frames flyouts as small windows.
    pub fn flyout_backdrop(&self) -> reprisekit::flyout::Backdrop {
        match self.blur_offered && reprisekit::flyout::look(&self.theme).is_some() {
            true => reprisekit::flyout::Backdrop::Blurred,
            false => reprisekit::flyout::Backdrop::None,
        }
    }

    /// Asks the host to export the main window, once, for [`Ctx::main_handle`].
    pub fn export_main(&self) {
        self.want_export.set(true);
    }

    /// The window's client size, logical px.
    pub fn with_size(mut self, size: (i32, i32)) -> Ctx {
        self.size = size;
        self
    }

    /// `[accessibility] text_size`, in percent.
    pub fn with_text_size(mut self, text_size: u32) -> Ctx {
        self.text_size = text_size;
        self
    }

    /// The theme a program's forms, property sheets, wizards and message boxes draw with: `theme`
    /// at the text size. Their 100% layouts grow by its `text`; a window holding one is
    /// `forms().text.size` of its 100% size.
    pub fn forms(&self) -> Theme {
        if self.theme.text.is_one() {
            self.theme.with_form_text(self.text_size)
        } else {
            self.theme.clone()
        }
    }

    /// [`Ctx::forms`] at the largest text size, from 100% up to [`Ctx::text_size`], at which a
    /// 100% layout of `size` fits `room`: for a fixed window the compositor holds smaller than
    /// its program asked. At 100% when even that overflows.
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

    /// What a menu shown on popups fits its width to and stays inside: the largest output, or the
    /// window before an output is known. A menu drawn in the window fits the window instead.
    pub fn menu_within(&self) -> Rect {
        let (w, h) = self.output_size.unwrap_or(self.size);
        Rect::new(0, 0, w, h)
    }

    /// Where tool window `win` ([`Extended::tool_window`](crate::Extended::tool_window)) sits,
    /// logical px relative to its owner's client area; `None` until the compositor tells, or
    /// from a compositor that does not.
    pub fn child_over(&self, win: WinId) -> Option<Rect> {
        (self.tool_frames.iter()).find_map(|&(w, r)| (w == win).then_some(r))
    }

    /// Note tool window `win`'s frame from the compositor; whether it differs from the one noted.
    pub(crate) fn tool_frame_moved(&mut self, win: WinId, frame: Rect) -> bool {
        if self.tool_frames.contains(&(win, frame)) {
            return false;
        }
        self.tool_frames.retain(|&(w, _)| w != win);
        self.tool_frames.push((win, frame));
        true
    }

    /// Point the window fields at slot `s`'s window, for an event, draw or tree of it.
    pub(crate) fn aim(&mut self, s: &Slot) {
        self.size = s.size;
        self.maximized = s.maximized;
        self.at_pick = s.fit().at_pick();
        self.flyout = s.flyout;
        self.reader = s.access.state.active;
    }

    /// The UI font's px at 100% text, what a form's `units().px(..)` grows.
    pub fn base_px(&self) -> u32 {
        self.theme.text.base_px(self.theme.fonts.size_px)
    }

    /// Ask the compositor to set `cfg` on output `name`; returns the number
    /// `Event::HeadsApplied` answers with. Fails without
    /// [`Extended::output_management`](crate::Extended::output_management) or the protocol.
    pub fn configure_head(&mut self, name: &str, cfg: heads::HeadConfig) -> u32 {
        self.heads.configure(name, cfg)
    }

    /// Run `draw` with the look's style built for `scale` device px per
    /// logical px, so parts land crisp on a canvas at `scale`. The theme's
    /// metrics stay at 1: a program lays out in logical px.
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

    /// A message box's 32 px picture: the first of `names` the icon theme carries, else
    /// Reprise's own picture for them.
    pub fn box_icon(&mut self, names: &[&str]) -> reprisekit::raster::Canvas {
        (names.iter().find_map(|n| self.icons.get(n, BOX_ICON_PX))).unwrap_or_else(|| {
            reprisekit::art::standin::draw(names, BOX_ICON_PX, self.icons.scale())
        })
    }

    /// Whether the icon scale moved off `*seen`, which then holds it. A program keeping
    /// pictures between events fetches them again when it did; 0 has never seen one.
    pub fn icon_scale_moved(&self, seen: &mut i32) -> bool {
        let now = self.icons.scale();
        std::mem::replace(seen, now) != now
    }
}

const BOX_ICON_PX: i32 = 32;

/// [`Ctx::box_icon`]'s names for a failure's box.
pub const ERROR_ICON: &[&str] = &["dialog-error", "dialog-warning"];
/// [`Ctx::box_icon`]'s names for a warning or a risky question.
pub const WARNING_ICON: &[&str] = &["dialog-warning", "dialog-error"];
/// [`Ctx::box_icon`]'s names for a plain question.
pub const QUESTION_ICON: &[&str] = &["dialog-question", "dialog-warning"];
/// [`Ctx::box_icon`]'s names for a notice.
pub const INFO_ICON: &[&str] = &["dialog-information"];

/// A cheap, cloneable handle that wakes the event loop: `Waker::wake`
/// (callable from any thread, e.g. a `spawn`ed helper's watcher) queues
/// `Event::Wake` on `MAIN`.
#[derive(Clone)]
pub struct Waker(pub(crate) Arc<Ping>);

impl Waker {
    pub fn wake(&self) {
        self.0.ping();
    }

    /// Wakes the loop once `after` has passed, from a thread of its own.
    pub fn wake_after(&self, after: std::time::Duration) {
        let waker = self.clone();
        let slept = std::thread::Builder::new()
            .name("wake-after".into())
            .spawn(move || {
                std::thread::sleep(after);
                waker.wake();
            });
        if let Err(e) = slept {
            log::warn!("no thread to wake the loop later: {e}");
        }
    }

    pub fn noop() -> Waker {
        let (ping, _source) = make_ping().expect("ping");
        Waker(Arc::new(ping))
    }
}

/// A worker thread's end of a channel to the program: each message sent wakes the event loop,
/// which drains the [`Receiver`] on `Event::Wake`.
pub struct Poster<M> {
    tx: Sender<M>,
    waker: Waker,
}

impl<M> Clone for Poster<M> {
    fn clone(&self) -> Self {
        Poster {
            tx: self.tx.clone(),
            waker: self.waker.clone(),
        }
    }
}

impl<M> Poster<M> {
    pub fn channel(waker: Waker) -> (Poster<M>, Receiver<M>) {
        let (tx, rx) = channel();
        (Poster { tx, waker }, rx)
    }

    /// Sends `m` and wakes the loop; a program that has dropped its receiver gets neither.
    pub fn post(&self, m: M) {
        if self.tx.send(m).is_ok() {
            self.waker.wake();
        }
    }
}
