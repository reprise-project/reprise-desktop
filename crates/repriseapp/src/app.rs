//! What a program implements: the [`App`] trait and the windows it names.

use crate::{Ctx, DropForm, Event, FileDrop, Reader, ReaderForm, Reply, Waker};
use crate::{keys, oneshot};
use reprisebus::asker::Asker;
use reprisekit::access::Tree;
use reprisekit::controls::filedlg::{self, Fit, Popped};
use reprisekit::controls::hosted::Hosted;
use reprisekit::frame::Grip;
use reprisekit::raster::{Canvas, Rect};

/// What every program implements: its main window's names and size, its child windows, and
/// how each window answers events and draws. [`Extended`] carries the optional hooks.
pub trait App: Extended {
    fn title(&self) -> String;
    fn app_id(&self) -> String;
    fn initial_size(&self, ctx: &Ctx) -> (i32, i32);
    fn children(&self, _ctx: &Ctx) -> Vec<Child> {
        Vec::new()
    }
    /// Called once before the first dispatch, with the handle the
    /// program clones into the threads it spawns.
    fn start(&mut self, _waker: Waker) -> Start {
        Start::Continue
    }
    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply;
    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx);
}

/// The hooks a program overrides only for what it uses (popups, readers, drops, flyouts, output
/// management...); every one has a default, so `impl Extended for MyApp {}` takes them all.
pub trait Extended {
    /// Whether the main window refuses to resize: its size is `initial_size`, asked again after
    /// every event, or a later `Reply::size`.
    fn fixed(&self) -> bool {
        false
    }
    /// The window child `win` sits over. `None` makes it a toplevel of its own, unparented like
    /// the main window, for a program that shows several (its `modal` is then ignored).
    fn parent(&self, _win: WinId) -> Option<WinId> {
        Some(MAIN)
    }
    /// The window of this program whose caption tab group unparented child `win` joins as it
    /// maps, right after it. Read when its window is made; needs [`tab_groups`](crate::tab_groups).
    fn tab_with(&self, _win: WinId) -> Option<WinId> {
        None
    }
    /// Whether the main window stays above the other windows, for a program that keeps that
    /// choice itself; `None` leaves it to the window menu. The host asks the compositor on each
    /// change, and a change made elsewhere arrives as [`Event::OnTop`](crate::Event::OnTop).
    fn on_top(&self) -> Option<bool> {
        None
    }
    /// The one command-line argument that opens toplevel `win` again as it is now (a file, a
    /// folder, `--page=...`), which session restore starts the program's desktop entry with at
    /// the next login; `None` starts it as the entry does. Read when its window is made and after
    /// every event.
    fn reopen(&self, _win: WinId) -> Option<String> {
        None
    }
    /// Whether toplevel `win`'s caption leaves out the window icon and the title under `theme`,
    /// for a window that names its place in its own client area; the title still names it on the
    /// taskbar and in the switcher. Read when its window is made, after every event and when the
    /// look changes.
    fn bare_caption(&self, _win: WinId, _theme: &reprisekit::theme::Theme) -> bool {
        false
    }
    /// The smallest client size resizable window `win` can be dragged to, read when its window is
    /// made; `None` keeps a child's wanted size, or `MIN_SIZE` for the main window, as the floor.
    fn min_size(&self, _win: WinId, _ctx: &Ctx) -> Option<(i32, i32)> {
        None
    }
    /// The flyout the program has open right now, if any. The host
    /// reconciles it after every event, like `children`.
    fn flyout(&self) -> Option<Flyout> {
        None
    }
    /// Whether the main window has no surface at all (a program that lives in the tray). The
    /// program answers a `CloseRequest` on `MAIN` with `Reply::redraw()` and returns `true` again,
    /// rather than quitting. While hidden, dialogs are ordinary windows, not children of a parent.
    fn hidden(&self) -> bool {
        false
    }
    /// Another program's window this one's main window belongs to, as the handle it exported
    /// through xdg-foreign (a portal's `parent_window` without its `wayland:`). The compositor then
    /// centres the main window on that one and keeps it off the taskbar. A handle the compositor
    /// does not know leaves the window ownerless.
    fn foreign_parent(&self) -> Option<String> {
        None
    }
    /// Whether the main window, owned through `foreign_parent`, blocks
    /// its owner until it closes (xdg-dialog-v1 `set_modal`).
    fn modal(&self) -> bool {
        false
    }
    /// The caption `win` wears: a window's by default, a prompt's for a message box, a help
    /// dialog's for a sheet or chooser, a fixed dialog's for a program that is one dialog, or none.
    /// Read after every event; the host sends it through xdg-toplevel-tag and asks for the frame or
    /// none through xdg-decoration. A child prompt that is not modal, such as a job's progress box,
    /// takes input beside a box over another window of the program; only a box over it gates it.
    fn caption(&self, _win: WinId) -> Caption {
        Caption::Window
    }
    /// What a left press at `at` grabs in [`Caption::None`] window `win`, `size` logical px. The
    /// host shows its pointer and starts the move or resize; that press never reaches `event`.
    fn grip(&self, _win: WinId, _at: (i32, i32), _size: (i32, i32)) -> Option<Grip> {
        None
    }
    /// A name for window `win`, plain-captioned or frameless, that the compositor keeps its place and size
    /// under instead of the app's: a sticky note's own. Sent as its xdg-toplevel-tag when the
    /// window is made.
    fn place_tag(&self, _win: WinId) -> Option<String> {
        None
    }
    /// Whether this program asks Reprise to make the starts it makes for the user (opening a
    /// file or a program), so they follow Reprise's own launch rule for the keyboard
    /// ([`start_by_reprise`](crate::start_by_reprise)). Read once at start.
    fn starts_by_reprise(&self) -> bool {
        false
    }
    /// Whether child `win` has a password field to type in: false once the password is on its way.
    /// While true the compositor takes it for a prompt ([`reprisebus::tagmark::PASSWORD`]).
    fn takes_password(&self, _win: WinId) -> bool {
        false
    }
    /// Whether `win` comes up by itself, as a job's progress does: it opens without the keyboard
    /// while a field is typed into ([`reprisebus::tagmark::UNASKED`]).
    fn unasked(&self, _win: WinId) -> bool {
        false
    }
    /// The program prompt `win` is for, sent in its xdg-toplevel-tag when the window is made. The
    /// compositor hears it from reprise-polkit and reprise-portal alone.
    fn asked_by(&self, _win: WinId) -> Option<Asker> {
        None
    }
    /// The icon theme name window `win` shows in its caption and on its task button in place of
    /// the program's, sent through xdg-toplevel-icon when the window is made. The main window's
    /// is read again after every event and sent when it changes.
    fn window_icon(&self, _win: WinId) -> Option<&'static str> {
        None
    }
    /// The window that takes the compositor's shortcuts while it has the keyboard (Super, Alt+Tab
    /// and every bind reach it as keys), such as a dialog whose hot-key field has the focus. Read
    /// after every event; the host holds a keyboard-shortcuts-inhibit on it.
    fn shortcuts_inhibited(&self) -> Option<WinId> {
        None
    }
    /// Whether the main window is watched without input, as a slideshow is: while it shows, no
    /// screen saver, lock, screen off or standby comes by itself. Read after every event; the
    /// host holds an idle inhibitor on it.
    fn keeps_awake(&self) -> bool {
        false
    }
    /// The process is about to end without the program's say: the compositor connection is gone,
    /// an event or draw panicked and left the state half-updated, or SIGTERM, SIGINT or SIGHUP
    /// arrived (then it has 10 s). Save what the user would lose.
    fn emergency(&mut self) {}
    /// The windows have not drawn for a few seconds: no shared memory for their frames (out of
    /// memory or file descriptors). The host keeps trying; the program may say
    /// so, in a message box. Called once per run of failures.
    fn draw_failed(&mut self, _error: &str) -> Reply {
        Reply::none()
    }
    /// Whether the program sets the outputs: the host then binds
    /// wlr-output-management and `reprise_output_trial_v1`, sends `Event::Heads` and carries out
    /// [`Ctx::configure_head`] and the trials of
    /// [`HeadRequests::configure_on_trial`](crate::heads::HeadRequests::configure_on_trial). Read
    /// once, at start.
    fn output_management(&self) -> bool {
        false
    }
    /// Whether [`Ctx::theme`] is at the text size, so the lists, trees, menus and bars the
    /// program lays out with [`Theme::controls`](reprisekit::theme::Theme::controls) grow with
    /// the text. A program that lays its window out at 100% and grows it by its forms' own units
    /// returns false. Read at start and on every look change.
    fn text_sized(&self) -> bool {
        true
    }
    /// Called before each draw of `win`, at `scale` device px per logical px, with
    /// [`Ctx::icons`] at that scale: a program fetches again what it holds at another one.
    fn follow_scale(&mut self, _win: WinId, _scale: i32, _ctx: &mut Ctx) {}
    /// Called once a font read under home landed past its wait, after [`Ctx::text`] was loaded
    /// again: a program loads again the renderers it loads itself. Every window is drawn after.
    fn fonts_landed(&mut self, _ctx: &mut Ctx) {}
    /// Called before each pointer event with a position on window `win`: the pointer's position
    /// to the fraction of a logical px, which the event's `x` and `y` truncate, or the event's
    /// own where the host has no finer one. Keep it in a [`FinePoint`](crate::FinePoint).
    fn pointer_at(&mut self, _win: WinId, _at: (f64, f64)) {}
    /// Called before each draw of `win`: `Some(scale)` when the output's scale is fractional and
    /// the host can show a [`layer`](Extended::layer) at it, else None. The canvas `draw` gets
    /// stays at a whole scale and the compositor resamples it, so a picture shown pixel for
    /// pixel lays out at this scale and draws in the layer.
    fn follow_fraction(&mut self, _win: WinId, _scale: Option<f64>) {}
    /// The part of window `win`, logical px, that the host shows at the output's own pixels under
    /// the canvas, which `draw` leaves clear there; [`draw_layer`](Extended::draw_layer) draws it.
    /// Asked after each `draw` while a [`follow_fraction`](Extended::follow_fraction) scale holds.
    fn layer(&self, _win: WinId) -> Option<Rect> {
        None
    }
    /// Draw the layer: `c` is its rect's [`Rect::scaled_by`] at the fractional scale, one canvas
    /// px per device px. For a caret's blink `c` keeps the last draw but in the part it is
    /// clipped to ([`Canvas::area`]).
    fn draw_layer(&mut self, _win: WinId, _c: &mut Canvas, _ctx: &Ctx) {}
    /// A key of everything [`draw_layer`](Extended::draw_layer) would draw from now, the look
    /// aside: while it, the layer's rect and the scale hold, the host keeps the layer it shows
    /// and draws nothing. None draws the layer with every draw of the window.
    fn layer_key(&self, _win: WinId, _ctx: &Ctx) -> Option<u64> {
        None
    }
    /// The image of the drag window `win` started ([`Reply::start_drag`]), drawn again at
    /// `scale` for an output of another scale, with [`Ctx::icons`] at that scale. None keeps the
    /// image it has.
    fn drag_image(&mut self, _win: WinId, _scale: i32, _ctx: &mut Ctx) -> Option<Canvas> {
        None
    }
    /// Whether `draw` gets `win`'s last frame back and reports what it redrew with
    /// [`Canvas::report_damage`]. [`Canvas::take_blank`] tells when there is none.
    fn keeps_canvas(&self, _win: WinId) -> bool {
        false
    }
    /// Window `win`'s accessibility tree, from the state `draw` last drew: hang the controls'
    /// `access` parts under `reprisekit::access::ROOT` and set the focus. Called only while a
    /// screen reader listens. Without it the window is an empty, titled one.
    fn access(&mut self, _win: WinId, _tree: &mut Tree, _ctx: &Ctx) {}
    /// The form in window `win` whose single-line edit fields take a drag of text or files
    /// ([`fielddrop`](crate::fielddrop)); its drags then never reach `event`. None (the default)
    /// hands them to `event`.
    fn drop_form(&mut self, _win: WinId) -> Option<DropForm<'_>> {
        None
    }
    /// The menu or drop list window `win` has open, which the host shows on popups of their own
    /// ([`reprisekit::controls::hosted`]): the program keeps it and gets its input as the
    /// window's, laid out where the compositor put each level. Asked before each draw. Defaults
    /// to [`reader_popup`].
    fn popup(&mut self, win: WinId, ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        reader_popup(self, win, ctx)
    }
    /// The form in window `win` that a screen reader's Focus and ScrollIntoView reach without a
    /// click: a row scrolls into view, a button takes the focus unpressed. Defaults to
    /// [`Extended::drop_form`].
    fn reader_form(&mut self, win: WinId) -> Option<ReaderForm<'_>> {
        self.drop_form(win).map(ReaderForm::Form)
    }
    /// Whether a screen reader's `act` changed window `win`, which is then drawn again. A window
    /// drawn from other controls than a form's answers it here.
    fn reader(&mut self, win: WinId, act: Reader, ctx: &Ctx) -> bool {
        reader_forms(self, win, act, ctx)
    }
    /// The file dialog in window `win`, whose File name field takes a drag of text or files as
    /// a form's field does; files go in by name, or by path from another folder. None (the
    /// default) hands the drags to `event`. The host also decodes its pictures for Thumbnails
    /// and Tiles and redraws the window as they arrive.
    fn drop_file_dialog(&mut self, _win: WinId) -> Option<FileDrop<'_>> {
        None
    }
    /// Whether window `win`'s prompt holds `ev` back, from the host's edit menu, clipboard keys and
    /// drops too. Defaults to what [`Extended::reader_form`]'s form does ([`keys::armed`]).
    fn holds_back(&mut self, win: WinId, ev: &Event) -> bool {
        match self.reader_form(win) {
            Some(ReaderForm::Form(d)) => keys::form_holds_back(d.form, ev),
            _ => false,
        }
    }
    /// Whether a right press at `at` in window `win` opens a menu, and the left press that just
    /// landed there moves, repeats or runs nothing while it is held: a finger held there opens it.
    fn hold_opens_menu(&mut self, _win: WinId, _at: (i32, i32), _ctx: &Ctx) -> bool {
        false
    }
    /// A modal child mapped over window `win`, which will not see the release: whatever it holds
    /// lets go. Its popups closed just before ([`cover`]), and a Leave follows.
    fn cancel_pointer(&mut self, win: WinId) {
        reader_cancel_pointer(self, win);
    }
}

/// [`Extended::reader_form`]'s form or sheet lets go of the pointer, else
/// [`Extended::drop_file_dialog`]'s dialog; what [`Extended::cancel_pointer`] does unless a
/// program answers it.
pub fn reader_cancel_pointer<A: Extended + ?Sized>(app: &mut A, win: WinId) {
    if let Some(f) = app.reader_form(win) {
        match f {
            ReaderForm::Form(d) => d.form.cancel_pointer(),
            ReaderForm::Sheet(s) => s.cancel_pointer(),
        }
        return;
    }
    if let Some(FileDrop { dlg, .. }) = app.drop_file_dialog(win) {
        dlg.cancel_pointer();
    }
}

/// What the host does to window `win` as a modal child maps over it: its open popup closes, then
/// [`Extended::cancel_pointer`].
pub fn cover<A: Extended + ?Sized>(app: &mut A, win: WinId, ctx: &Ctx) {
    if let Some(mut h) = app.popup(win, ctx) {
        h.dismiss();
    }
    app.cancel_pointer(win);
}

/// Window `win` as the host shows it: [`Extended::drop_file_dialog`]'s dialog never reaches
/// [`App::draw`].
#[doc(hidden)]
pub fn draw_window<A: App + ?Sized>(app: &mut A, win: WinId, c: &mut Canvas, ctx: &Ctx) {
    crate::formscroll::fit_window(app, win, ctx);
    match app.drop_file_dialog(win) {
        Some(f) => f.draw(c, ctx),
        None => app.draw(win, c, ctx),
    }
}

/// [`draw_window`] for [`Extended::access`].
#[doc(hidden)]
pub fn access_window<A: App + ?Sized>(app: &mut A, win: WinId, tree: &mut Tree, ctx: &Ctx) {
    crate::formscroll::fit_window(app, win, ctx);
    match app.drop_file_dialog(win) {
        Some(f) => f.access(tree, ctx),
        None => app.access(win, tree, ctx),
    }
}

/// [`Extended::reader_form`]'s form or sheet as all of window `win`, for an arm of [`App::draw`].
pub fn draw_form_of<A: Extended + ?Sized>(app: &mut A, win: WinId, c: &mut Canvas, ctx: &Ctx) {
    match app.reader_form(win) {
        Some(ReaderForm::Form(d)) => oneshot::draw_form(c, d.form, ctx),
        Some(ReaderForm::Sheet(s)) => oneshot::draw_sheet(c, s, ctx),
        None => {}
    }
}

/// [`draw_form_of`] for an arm of [`Extended::access`].
pub fn access_form_of<A: Extended + ?Sized>(app: &mut A, win: WinId, tree: &mut Tree, ctx: &Ctx) {
    let px = ctx.form_units().px(ctx.base_px());
    match app.reader_form(win) {
        Some(ReaderForm::Form(d)) => oneshot::access_form(d.form, tree, &ctx.text, px),
        Some(ReaderForm::Sheet(s)) => {
            oneshot::access_sheet(s, tree, &ctx.text, px);
        }
        None => {}
    }
}

/// The open popup of [`Extended::reader_form`]'s form or sheet, else the open list or menu of
/// [`Extended::drop_file_dialog`].
pub fn reader_popup<'a, A: Extended + ?Sized>(
    app: &'a mut A,
    win: WinId,
    ctx: &Ctx,
) -> Option<Box<dyn Hosted + 'a>> {
    if app.reader_form(win).is_some() {
        return match app.reader_form(win)? {
            ReaderForm::Form(d) => Some(Box::new(d.form)),
            ReaderForm::Sheet(s) => Some(Box::new(s)),
        };
    }
    let FileDrop { dlg, .. } = app.drop_file_dialog(win)?;
    dlg.fit_popups(Fit {
        text: ctx.text.clone(),
        px: ctx.form_units().px(ctx.base_px()),
        menu_hover_ms: ctx.theme.metrics.menu_hover_ms,
        within: ctx.menu_within(),
    });
    Some(Box::new(Popped { dlg }))
}

/// A screen reader's `act` carried out on window `win`'s [`Extended::reader_form`], else its
/// [`Extended::drop_file_dialog`]; what [`Extended::reader`] does unless a program answers it.
pub fn reader_forms<A: Extended + ?Sized>(app: &mut A, win: WinId, act: Reader, ctx: &Ctx) -> bool {
    if let Some(changed) = crate::formscroll::reader_fitted(app, win, act, ctx) {
        return changed;
    }
    let base = ctx.base_px();
    if let Some(f) = app.reader_form(win) {
        return f.act(act, &ctx.text, base);
    }
    let px = ctx.form_units().px(base);
    let Some(FileDrop { dlg, .. }) = app.drop_file_dialog(win) else {
        return false;
    };
    let (w, h) = dlg.client();
    let r = Rect::new(0, 0, w, h);
    let ev = match act {
        Reader::Reveal { at, row, .. } => dlg.reveal(&ctx.text, px, r, at, row),
        Reader::Focus(at) => dlg.focus_at(&ctx.text, px, r, at),
        Reader::Select { .. } => filedlg::Event::None,
    };
    !matches!(ev, filedlg::Event::None)
}

/// What the run loop does once [`App::start`] returns: run, or hang up and end the process with a code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    Continue,
    Exit(i32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Caption {
    #[default]
    Window,
    Prompt,
    Help,
    Fixed,
    /// A prompt another device asked for (a pairing request, a file offer), under a fixed dialog's
    /// caption. The compositor focuses it as it maps when it trusts this program with the tag.
    Device,
    /// A floating tool window, such as a toolbar for a canvas: the compositor opens it beside its
    /// owner rather than over the middle of what the owner shows.
    Tool,
    /// [`Caption::Tool`] of an owner with a ribbon in the looks that draw one.
    RibbonTool,
    /// No frame at all: the window draws its own edges and names what moves and resizes it
    /// through [`Extended::grip`].
    None,
}

/// A window of the program: a named one ([`WinId::named`]), fixed for the program's life, or one
/// it numbers as it opens windows ([`window_id`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WinId(u32);

/// The bit [`window_id`] sets and [`WinId::named`] clears, so the two never meet.
const NUMBERED: u32 = 1 << 31;

impl WinId {
    /// The window named `name`: an FNV-1a hash, so a program's distinct names are distinct ids.
    pub const fn named(name: &str) -> WinId {
        WinId(fnv(0x811c_9dc5, name.as_bytes()) & !NUMBERED)
    }

    /// The window named `name` that belongs to window `self`, such as the box over one of a
    /// program's numbered windows: the hash of `self`'s id followed by `name`.
    pub const fn named_in(self, name: &str) -> WinId {
        let h = fnv(0x811c_9dc5, &self.0.to_le_bytes());
        WinId(fnv(h, name.as_bytes()) & !NUMBERED)
    }
}

/// FNV-1a over `b`, from hash `h`.
const fn fnv(mut h: u32, b: &[u8]) -> u32 {
    let mut i = 0;
    while i < b.len() {
        h ^= b[i] as u32;
        h = h.wrapping_mul(0x0100_0193);
        i += 1;
    }
    h
}

pub const MAIN: WinId = WinId::named("main");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Child {
    pub id: WinId,
    pub title: String,
    pub size: (i32, i32),
    /// Fixed size: min and max are pinned to `size`, so the compositor gives it no resize band.
    pub fixed: bool,
    pub modal: bool,
}

impl Child {
    /// A box of a fixed size that blocks its parent.
    pub fn modal(id: WinId, title: String, size: (i32, i32)) -> Child {
        Child { id, title, size, fixed: true, modal: true }
    }
    /// A window of a fixed size beside its parent.
    pub fn sheet(id: WinId, title: String, size: (i32, i32)) -> Child {
        Child { id, title, size, fixed: true, modal: false }
    }
    /// A box that can be resized and blocks its parent: a file dialog.
    pub fn resizable(id: WinId, title: String, size: (i32, i32)) -> Child {
        Child { id, title, size, fixed: false, modal: true }
    }
}

/// A panel popped up over everything at a point on screen: the tray's flyout. `at` is in global
/// layout coordinates (what an SNI `Activate` carries). The host gives it an overlay layer surface
/// covering the whole output that holds `at`, taskbar included, with the keyboard; the program
/// draws its panel into that canvas from `Ctx::anchor`, `at` in the canvas's coordinates, and
/// leaves the rest transparent, so a press there is a click outside. An `at` on no output, such as
/// [`Flyout::UNDER_POINTER`], leaves the output to the compositor, which takes the one under the
/// pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flyout {
    pub id: WinId,
    pub at: (i32, i32),
    /// What a screen reader calls the flyout's window.
    pub title: String,
    /// The panel, in the flyout's coordinates, once the program laid it out. Drawn over
    /// [`Ctx::flyout_backdrop`] `Blurred`, its border gets the compositor's glass under it.
    pub panel: Option<Rect>,
    /// A key opened it (the tray icon's `Activate` was by key): its keyboard cues show at once.
    pub by_key: bool,
}

impl Flyout {
    pub const UNDER_POINTER: (i32, i32) = (i32::MIN, i32::MIN);
}

/// The `n`th window a program opens as it runs ([`Extended::parent`]); never a named one.
pub fn window_id(n: usize) -> WinId {
    WinId(NUMBERED | (n as u32 & !NUMBERED))
}
