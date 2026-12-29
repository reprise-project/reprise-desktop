//! The screen reader side of a window: one AccessKit adapter per surface, on the session's
//! accessibility bus.
//!
//! `accesskit_unix` calls the handlers from its own D-Bus thread, so they only post a [`Msg`] to
//! the event loop. Nothing is built until an assistive tool asks for the tree, or the magnifier for
//! the focused control (`focusreport`).

use reprisekit::access::{
    Act, Gesture, Published, Request, Reveal, Route, Target, Tree, accesskit,
};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

use crate::{BTN_LEFT, BTN_RIGHT, DropForm, Event, Host, Mods, PointerInput, WinId};
use reprisekit::controls::{
    form,
    propsheet::{self, PropSheet},
};
use reprisekit::raster::Rect;
use reprisekit::text::TextRenderer;
use reprisekit::textedit::EditKey;

pub(crate) type Msg = reprisekit::access::Msg<WinId>;

/// How many scrolls one reader request may take to bring its node in.
const REVEALS: usize = 4;

pub(crate) struct SlotAccess {
    /// None until the accessibility bus answers (`reprisebus::a11y::when_bus_ready`).
    adapter: Option<accesskit_unix::Adapter>,
    pub state: AccessState,
}

impl SlotAccess {
    pub fn new(win: WinId, tx: Option<&Sender<Msg>>) -> SlotAccess {
        let state = AccessState::new();
        SlotAccess { adapter: tx.map(|tx| adapter(win, tx, &state.published)), state }
    }

    /// Makes the adapter of a window that opened before the accessibility bus answered.
    pub fn connect(&mut self, win: WinId, tx: &Sender<Msg>) {
        if self.adapter.is_none() {
            self.adapter = Some(adapter(win, tx, &self.state.published));
        }
    }

    /// A reader that took the tree may have been sent it by a draw since: only one that left, or an
    /// adapter that starts over ([`Published::handler`]), makes the next update a full one.
    fn held(&mut self, by_reader: bool) {
        self.state.active = by_reader;
        if !by_reader {
            self.state.published.reset();
            self.window_focus(false);
        }
    }

    /// `build` runs only when a reader asked for the tree. `waits` as in
    /// [`Published::update_waiting`].
    fn publish(&mut self, focused: bool, waits: bool, build: impl FnOnce() -> Tree) {
        let Some(adapter) = self.adapter.as_mut() else {
            return;
        };
        let state = &mut self.state;
        let mut then = None;
        adapter.update_if_active(|| {
            let tree = build();
            state.secret =
                tree.get(tree.focus()).is_some_and(|n| n.role() == accesskit::Role::PasswordInput);
            let (now, next) = state.published.update_waiting(tree, waits);
            then = next;
            now
        });
        if let Some(tree) = then {
            adapter.update_if_active(|| state.published.update(tree));
        }
        self.window_focus(focused);
    }

    pub fn window_focus(&mut self, on: bool) {
        if let Some(adapter) = self.adapter.as_mut()
            && let Some(on) = self.state.published.window_focus(on)
        {
            adapter.update_window_focus_state(on);
        }
    }
}

fn adapter(win: WinId, tx: &Sender<Msg>, published: &Published) -> accesskit_unix::Adapter {
    let handler = || {
        let tx = tx.clone();
        published.handler(win, move |m| {
            let _ = tx.send(m);
        })
    };
    accesskit_unix::Adapter::new(handler(), handler(), handler())
}

pub(crate) struct AccessState {
    pub published: Published,
    /// The next draw sends an update.
    pub dirty: bool,
    /// A screen reader holds this window's tree.
    pub active: bool,
    /// The focus was in a password field at the last update.
    pub secret: bool,
    /// The focused control last told the compositor (`focusreport`); None when nothing was told
    /// since it asked.
    pub reported: Option<Option<Rect>>,
}

impl AccessState {
    pub fn new() -> AccessState {
        AccessState {
            published: Published::default(),
            dirty: true,
            active: false,
            secret: false,
            reported: None,
        }
    }

    /// A form learns its look's control sizes on the first draw, so until the window maps every
    /// draw rebuilds the tree.
    pub fn after_draw(&mut self, mapped: bool) {
        if !mapped {
            self.dirty = true;
        }
    }

    /// A tree rebuilt while the window `owes_draw` stays dirty: that draw may move the layout it
    /// read (a form's text fit), and hit-testing follows it.
    pub fn take_rebuild(&mut self, owes_draw: bool) -> bool {
        let due = self.dirty;
        self.dirty = due && owes_draw;
        due
    }
}

/// Apart from the host so [`reader_target`] can be tested without a display.
trait Reading {
    /// Rebuild the tree when the model changed since it was published.
    fn publish(&mut self);
    /// On the tree last published.
    fn route(&mut self, req: Request) -> Route;
    fn reveal(&mut self, r: Reveal);
    /// Whether the focus is in a password field, by the tree last published; None while no screen
    /// reader holds the tree.
    fn secret(&self) -> Option<bool>;
}

/// [`Reading::secret`] of the model: the last picture may be from before Tab or a click.
fn secret_typed(w: &mut impl Reading) -> Option<bool> {
    w.secret()?;
    w.publish();
    w.secret()
}

/// Routes on a tree rebuilt from the model: the click is hit-tested on that, not on the frame on
/// screen.
fn reader_target(w: &mut impl Reading, req: Request) -> Option<Target> {
    w.publish();
    let mut route = w.route(req);
    // A row in a list in a scrolled view can take a scroll of each, and a list out of the view the
    // view's first.
    for _ in 0..REVEALS {
        let Route::Reveal { reveal, .. } = route else {
            break;
        };
        w.reveal(reveal);
        w.publish();
        route = w.route(req);
    }
    match route {
        Route::Act(target) => Some(target),
        _ => None,
    }
}

struct Window<'a>(&'a mut Host, WinId);

impl Reading for Window<'_> {
    fn publish(&mut self) {
        self.0.publish(self.1);
    }

    fn route(&mut self, req: Request) -> Route {
        self.0.reader_route(self.1, req)
    }

    fn reveal(&mut self, r: Reveal) {
        self.0.reader_reveal(self.1, r);
    }

    fn secret(&self) -> Option<bool> {
        let state = &self.0.slot(self.1)?.access.state;
        state.active.then_some(state.secret)
    }
}

/// A screen reader's action that takes no click, at a window point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    /// Scroll row `row` of the list at `at` into view, picking nothing; the row is counted as
    /// `reprisekit::access::Reveal` counts it. `node` is the row's rect, which a window that
    /// scrolls a view around the list scrolls to; with `view` the list is that view.
    Reveal { at: (i32, i32), row: usize, node: Rect, view: bool },
    /// As Tab would, pressing nothing.
    Focus((i32, i32)),
    /// The caret at byte `caret` of the value of the field at `at`, with a selection from byte
    /// `anchor`. The field takes the keyboard.
    Select { at: (i32, i32), anchor: usize, caret: usize },
}

/// What a screen reader's Focus, ScrollIntoView and caret reach without a click.
pub enum ReaderForm<'a> {
    Form(DropForm<'a>),
    Sheet(&'a mut PropSheet),
}

impl ReaderForm<'_> {
    /// `base` is the theme's font size. True when the form changed.
    pub fn act(self, act: Reader, text: &TextRenderer, base: u32) -> bool {
        match (self, act) {
            (ReaderForm::Form(_), Reader::Reveal { view: true, .. }) => false,
            (ReaderForm::Form(d), Reader::Reveal { at: (x, y), row, .. }) => {
                let px = d.px.unwrap_or_else(|| d.form.units().px(base));
                d.form.reveal(x, y, row, text, px) != form::Event::None
            }
            (ReaderForm::Form(d), Reader::Focus((x, y))) => {
                let px = d.px.unwrap_or_else(|| d.form.units().px(base));
                d.form.focus_at(x, y, text, px) != form::Event::None
            }
            (ReaderForm::Form(d), Reader::Select { at, anchor, caret }) => {
                let px = d.px.unwrap_or_else(|| d.form.units().px(base));
                d.form.select_at(at, (anchor, caret), text, px) != form::Event::None
            }
            (ReaderForm::Sheet(s), Reader::Reveal { at: (x, y), row, node, view }) => {
                let px = s.open().units().px(base);
                (!view && s.reveal(x, y, row, text, px) != propsheet::Event::None) || s.show(node)
            }
            (ReaderForm::Sheet(s), Reader::Focus((x, y))) => {
                let px = s.open().units().px(base);
                s.focus_at(x, y, text, px) != propsheet::Event::None
            }
            (ReaderForm::Sheet(s), Reader::Select { at, anchor, caret }) => {
                let px = s.open().units().px(base);
                s.select_at(at, (anchor, caret), text, px) != propsheet::Event::None
            }
        }
    }
}

/// What a user's click or hover would send; a node's middle is rounded down to whole logical px.
pub(crate) fn reader_input(g: Gesture, time: u32) -> Vec<PointerInput> {
    let click = |(x, y): (f64, f64), button| {
        let (x, y) = (x as i32, y as i32);
        let mods = Mods::default();
        vec![
            PointerInput::Press { x, y, button, time, mods },
            PointerInput::Release { x, y, button, mods },
        ]
    };
    match g {
        Gesture::Click(at) => click(at, BTN_LEFT),
        Gesture::RightClick(at) => click(at, BTN_RIGHT),
        Gesture::Hover((x, y)) => vec![PointerInput::Motion { x: x as i32, y: y as i32 }],
        Gesture::Focus(_) => Vec::new(),
    }
}

impl Host {
    pub(crate) fn publish(&mut self, id: WinId) {
        let Some(i) = self.slots.iter().position(|s| s.id == id) else {
            return;
        };
        let s = &mut self.slots[i];
        if !s.access.state.take_rebuild(s.owes_frame()) {
            return;
        }
        let title = if s.title.is_empty() { self.app.title() } else { s.title.clone() };
        let (size, modal) = (s.fit.size, s.modal);
        self.ctx.aim(s);
        let box_owner = crate::filebox::owner(&self.file_box, id);
        let (app, ctx) = (&mut self.app, &self.ctx);
        let menu = self.edit_menu.menu(id);
        let mut build = || {
            let mut tree = Tree::window(&title, size);
            if modal && let Some(root) = tree.get_mut(reprisekit::access::ROOT) {
                root.set_role(accesskit::Role::Dialog);
                root.set_modal();
            }
            match box_owner {
                Some(owner) => Host::access_file_box(&mut **app, owner, &mut tree, ctx),
                None => crate::access_window(&mut **app, id, &mut tree, ctx),
            }
            if let Some(menu) = menu {
                let node = menu.access(&mut tree, reprisekit::access::ROOT);
                tree.set_focus(node);
            }
            tree
        };
        let mut built = self.focus_follow.then(&mut build);
        let focus = built.as_ref().map(crate::focusreport::focus_rect);
        let focused = self.focus == Some(id);
        let s = &mut self.slots[i];
        let waits = s.mapped && s.activation.waits(s.suspended.is_some());
        s.access.publish(focused, waits, || built.take().unwrap_or_else(build));
        if let Some(rect) = focus {
            self.report_focus(i, rect);
        }
    }

    pub(crate) fn access_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Activate(win) => {
                if let Some(s) = self.slot_mut(win) {
                    s.access.held(true);
                    s.mark_dirty();
                }
                self.key_echo.get_or_insert_with(reprisebus::a11y::KeyEcho::spawn);
                self.publish(win);
            }
            Msg::Deactivate(win) => {
                if let Some(s) = self.slot_mut(win) {
                    s.access.held(false);
                    s.dirty = true;
                }
            }
            Msg::Act(win, req) => {
                if let Some(req) = self.paste_wait.hold_reader(win, req) {
                    self.reader_request(win, req, true);
                }
            }
        }
    }

    /// A `live` click goes through [`Host::pointer`], one replayed after a paste straight to the
    /// window.
    pub(crate) fn reader_request(&mut self, win: WinId, req: Request, live: bool) {
        // On the tree the reader chose in: the one that `reader_target` builds may hold other runs.
        let picked = match req.act {
            Act::Select(sel) => {
                let picked = self.slot_mut(win).and_then(|s| {
                    let published = &s.access.state.published;
                    Some((published.selected(req.node, sel)?, published.has_focus(req.node)))
                });
                let Some(picked) = picked else {
                    log::debug!("no text in {:?} for a caret; dropped", req.node);
                    return;
                };
                Some(picked)
            }
            _ => None,
        };
        let Some(target) = reader_target(&mut Window(self, win), req) else {
            return;
        };
        if let Some(((anchor, caret), focused)) = picked {
            self.caret_blink.stir();
            let at = (target.at.0 as i32, target.at.1 as i32);
            // A field outside a form takes it as a key, which goes to the focused one alone.
            if !self.reader_act(win, Reader::Select { at, anchor, caret }) && focused {
                self.typed(win, EditKey::Select { anchor, caret });
            }
            return;
        }
        let Some(g) = reprisekit::access::gesture(req.act, target) else {
            return;
        };
        if let Gesture::Focus(at) = g {
            self.reader_focus(win, at);
            return;
        }
        let apart = self.ctx.theme.metrics.double_click_ms.max(0) as u32 + 1000;
        self.press_time = self.press_time.wrapping_add(apart);
        for input in reader_input(g, self.press_time) {
            match live {
                true => self.pointer(win, input),
                false => self.send(win, Event::Pointer(input)),
            }
        }
    }

    /// Whether a key typed into `win` now goes to a password field; None while no screen reader
    /// holds its tree.
    pub(crate) fn secret_typed(&mut self, win: WinId) -> Option<bool> {
        secret_typed(&mut Window(self, win))
    }

    fn reader_route(&mut self, win: WinId, req: Request) -> Route {
        (self.slot_mut(win))
            .filter(|s| s.access.state.active)
            .map_or(Route::None, |s| s.access.state.published.route(req))
    }

    fn reader_reveal(&mut self, win: WinId, r: Reveal) {
        let at = (r.at.0 as i32, r.at.1 as i32);
        let n = r.node;
        let (x, y) = (n.x0.floor() as i32, n.y0.floor() as i32);
        let node = Rect::new(x, y, n.x1.ceil() as i32 - x, n.y1.ceil() as i32 - y);
        let row = r.row;
        let view = r.view;
        self.reader_act(win, Reader::Reveal { at, row, node, view });
    }

    fn reader_focus(&mut self, win: WinId, at: (f64, f64)) {
        self.caret_blink.stir();
        self.reader_act(win, Reader::Focus((at.0 as i32, at.1 as i32)));
    }

    /// True when `act` changed something.
    fn reader_act(&mut self, win: WinId, act: Reader) -> bool {
        let Some(s) = self.slots.iter().find(|s| s.id == win) else {
            return false;
        };
        self.ctx.aim(s);
        let login = crate::filebox::login(&mut *self.app, &self.file_box, win);
        let changed = match login.and_then(|host| host.login_form()) {
            Some(form) => crate::formscroll::reader(None, form, act, &self.ctx),
            None => self.app.reader(win, act, &self.ctx),
        };
        if changed {
            self.mark_dirty(win);
        } else if let Reader::Focus((x, y)) = act {
            self.send(win, Event::ReaderFocus(x, y));
        } else {
            log::debug!("{act:?} changed nothing");
        }
        changed
    }
}

#[cfg(test)]
mod bus_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_readers_click_is_a_press_and_release_at_the_nodes_middle() {
        let mods = Mods::default();
        assert_eq!(
            reader_input(Gesture::Click((40.5, 12.0)), 7),
            [
                PointerInput::Press { x: 40, y: 12, button: BTN_LEFT, time: 7, mods },
                PointerInput::Release { x: 40, y: 12, button: BTN_LEFT, mods },
            ]
        );
        assert!(matches!(
            reader_input(Gesture::RightClick((1.0, 2.0)), 0)[0],
            PointerInput::Press { button: BTN_RIGHT, .. }
        ));
        assert_eq!(
            reader_input(Gesture::Hover((3.0, 4.0)), 0),
            [PointerInput::Motion { x: 3, y: 4 }]
        );
    }

    #[test]
    fn a_draw_before_the_window_is_mapped_rebuilds_the_tree() {
        let mut a = AccessState::new();
        a.dirty = false;
        a.after_draw(false);
        assert!(a.dirty, "an unmapped window's draw marks its tree dirty");
    }

    #[test]
    fn a_draw_of_a_mapped_window_leaves_the_tree_alone() {
        let mut a = AccessState::new();
        a.dirty = false;
        a.after_draw(true);
        assert!(!a.dirty, "a mapped window's draw leaves a clean tree clean");
        a.dirty = true;
        a.after_draw(true);
        assert!(a.dirty);
    }

    #[test]
    fn a_tree_rebuilt_while_a_draw_is_owed_is_rebuilt_after_that_draw() {
        let mut a = AccessState::new();
        assert!(a.take_rebuild(true), "a dirty tree is rebuilt before the draw");
        a.after_draw(true);
        assert!(a.take_rebuild(false));
        assert!(!a.take_rebuild(false));
    }

    /// Controls sit at `model`, the published tree still says `tree`; a reveal scrolls the model by
    /// 10. The focus goes to a password field at 2.
    #[derive(Default)]
    struct Moved {
        model: f64,
        tree: f64,
        hidden: bool,
        unread: bool,
    }

    impl Reading for Moved {
        fn publish(&mut self) {
            self.tree = self.model;
        }

        fn route(&mut self, _: Request) -> Route {
            let at = (self.tree, 0.0);
            match self.hidden {
                true => Route::Reveal {
                    reveal: Reveal { at, row: 0, node: accesskit::Rect::default(), view: false },
                    then: true,
                },
                false => Route::Act(Target { role: accesskit::Role::Button, at }),
            }
        }

        fn reveal(&mut self, _: Reveal) {
            self.model += 10.0;
            self.hidden = false;
        }

        fn secret(&self) -> Option<bool> {
            (!self.unread).then_some(self.tree == 2.0)
        }
    }

    fn click() -> Request {
        Request { node: accesskit::NodeId(1), act: reprisekit::access::Act::Click }
    }

    #[test]
    fn a_readers_click_routes_on_the_tree_of_the_moved_model() {
        let mut w = Moved { model: 2.0, tree: 1.0, ..Moved::default() };
        let at = reader_target(&mut w, click()).map(|t| t.at);
        assert_eq!(at, Some((2.0, 0.0)), "the click lands where the control is now");
    }

    #[test]
    fn a_readers_click_after_a_reveal_routes_on_the_scrolled_model() {
        let mut w = Moved { model: 1.0, tree: 1.0, hidden: true, ..Moved::default() };
        let at = reader_target(&mut w, click()).map(|t| t.at);
        assert_eq!(at, Some((11.0, 0.0)));
    }

    #[test]
    fn a_key_before_the_next_picture_goes_by_the_field_that_has_the_focus_now() {
        for (model, tree, unread, secret) in
            [(2.0, 1.0, false, Some(true)), (1.0, 2.0, false, Some(false)), (2.0, 2.0, true, None)]
        {
            let mut w = Moved { model, tree, unread, ..Moved::default() };
            assert_eq!(secret_typed(&mut w), secret, "model {model}, tree {tree}");
        }
    }
}
