//! The screen reader side of a window: one AccessKit adapter per surface, speaking AT-SPI on the
//! session's accessibility bus.
//!
//! `accesskit_unix` calls the handlers from its own D-Bus thread; the shared
//! `reprisekit::access::Handler` only posts a [`Msg`] to the event loop, where the program's state
//! lives. Nothing is built until an assistive tool asks for the tree, or the magnifier for the
//! focused control (`focusreport`).

use reprisekit::access::{Gesture, Published, Request, Reveal, Route, Target, Tree, accesskit};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

use crate::{BTN_LEFT, BTN_RIGHT, DropForm, Event, Host, Mods, PointerInput, WinId};
use reprisekit::controls::{
    form,
    propsheet::{self, PropSheet},
};
use reprisekit::raster::Rect;
use reprisekit::text::TextRenderer;

pub(crate) type Msg = reprisekit::access::Msg<WinId>;

/// How many scrolls one reader request may take to bring its node in.
const REVEALS: usize = 4;

pub(crate) struct SlotAccess {
    /// None until the accessibility bus answers (`reprisebus::a11y::when_bus_ready`).
    adapter: Option<accesskit_unix::Adapter>,
    pub state: AccessState,
}

impl SlotAccess {
    /// `tx` is None while the accessibility bus has not answered.
    pub fn new(win: WinId, tx: Option<&Sender<Msg>>) -> SlotAccess {
        let state = AccessState::new();
        SlotAccess {
            adapter: tx.map(|tx| adapter(win, tx, &state.published)),
            state,
        }
    }

    /// Makes the adapter of a window that opened before the accessibility bus answered.
    pub fn connect(&mut self, win: WinId, tx: &Sender<Msg>) {
        if self.adapter.is_none() {
            self.adapter = Some(adapter(win, tx, &self.state.published));
        }
    }

    /// A reader took the window's tree, or let it go; either way the next update is a full one.
    fn held(&mut self, by_reader: bool) {
        self.state.published.reset();
        self.state.active = by_reader;
        if !by_reader {
            self.window_focus(false);
        }
    }

    /// Sends the adapter the tree `build` makes, if a reader asked for one, then whether the
    /// window has the keyboard (`focused`).
    fn publish(&mut self, focused: bool, build: impl FnOnce() -> Tree) {
        let Some(adapter) = self.adapter.as_mut() else {
            return;
        };
        let state = &mut self.state;
        adapter.update_if_active(|| {
            let tree = build();
            state.secret = tree
                .get(tree.focus())
                .is_some_and(|n| n.role() == accesskit::Role::PasswordInput);
            state.published.update(tree)
        });
        self.window_focus(focused);
    }

    /// The window got the keyboard, or lost it.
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
    /// Something may have changed since the last update; the next draw sends one.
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

    /// Called after each draw of a window that is `mapped` or not yet. A form learns its look's
    /// control sizes on the first draw, so until the window maps every draw rebuilds the tree.
    pub fn after_draw(&mut self, mapped: bool) {
        if !mapped {
            self.dirty = true;
        }
    }

    /// Whether to rebuild the tree now. One rebuilt while the window `owes_draw` stays dirty:
    /// that draw may move the layout the tree read (a form's text fit), and hit-testing follows it.
    pub fn take_rebuild(&mut self, owes_draw: bool) -> bool {
        let due = self.dirty;
        self.dirty = due && owes_draw;
        due
    }
}

/// A window's side of a reader's request, apart from the host so [`reader_target`] can be
/// tested without a display.
trait Reading {
    /// Rebuild the tree when the model changed since it was published.
    fn publish(&mut self);
    /// Route `req` on the tree last published.
    fn route(&mut self, req: Request) -> Route;
    fn reveal(&mut self, r: Reveal);
}

/// The node reader `req` acts on, routed on a tree rebuilt from the model a resize or a reveal
/// changed before its draw: the click is hit-tested on that model, not on the frame on screen.
fn reader_target(w: &mut impl Reading, req: Request) -> Option<Target> {
    w.publish();
    let mut route = w.route(req);
    // A row in a list in a scrolled view can take a scroll of each, and a list out of the
    // view the view's first. ScrollIntoView takes the same scrolls and never acts.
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
}

/// A screen reader's action that takes no click ([`crate::Extended::reader`]), at a window point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    /// Scroll row `row` of the list at `at` into view, picking nothing; the row is counted as
    /// `reprisekit::access::Reveal` counts it. `node` is the row's rect, which a window that
    /// scrolls a view around the list scrolls to; with `view` the list is that view.
    Reveal {
        at: (i32, i32),
        row: usize,
        node: Rect,
        view: bool,
    },
    /// Give the keyboard to the control at the point, as Tab would, pressing nothing.
    Focus((i32, i32)),
}

/// What a screen reader's Focus and ScrollIntoView reach in a window without a click
/// ([`crate::Extended::reader_form`]): a form, or a property sheet and its open page.
pub enum ReaderForm<'a> {
    Form(DropForm<'a>),
    Sheet(&'a mut PropSheet),
}

impl ReaderForm<'_> {
    /// Carry out `act` at the font size the form is drawn at, from the theme's `base`; true
    /// when the form changed.
    pub fn act(self, act: Reader, text: &TextRenderer, base: u32) -> bool {
        match (self, act) {
            (ReaderForm::Form(_), Reader::Reveal { view: true, .. }) => false,
            (
                ReaderForm::Form(d),
                Reader::Reveal {
                    at: (x, y), row, ..
                },
            ) => {
                let px = d.px.unwrap_or_else(|| d.form.units().px(base));
                d.form.reveal(x, y, row, text, px) != form::Event::None
            }
            (ReaderForm::Form(d), Reader::Focus((x, y))) => {
                let px = d.px.unwrap_or_else(|| d.form.units().px(base));
                d.form.focus_at(x, y, text, px) != form::Event::None
            }
            (
                ReaderForm::Sheet(s),
                Reader::Reveal {
                    at: (x, y),
                    row,
                    node,
                    view,
                },
            ) => {
                let px = s.open().units().px(base);
                (!view && s.reveal(x, y, row, text, px) != propsheet::Event::None) || s.show(node)
            }
            (ReaderForm::Sheet(s), Reader::Focus((x, y))) => {
                let px = s.open().units().px(base);
                s.focus_at(x, y, text, px) != propsheet::Event::None
            }
        }
    }
}

/// The pointer input a user's click or hover would send for gesture `g`; a node's middle is
/// rounded down to whole logical px.
pub(crate) fn reader_input(g: Gesture, time: u32) -> Vec<PointerInput> {
    let click = |(x, y): (f64, f64), button| {
        let (x, y) = (x as i32, y as i32);
        let mods = Mods::default();
        vec![
            PointerInput::Press {
                x,
                y,
                button,
                time,
                mods,
            },
            PointerInput::Release { x, y, button, mods },
        ]
    };
    match g {
        Gesture::Click(at) => click(at, BTN_LEFT),
        Gesture::RightClick(at) => click(at, BTN_RIGHT),
        Gesture::Hover((x, y)) => vec![PointerInput::Motion {
            x: x as i32,
            y: y as i32,
        }],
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
        let title = if s.title.is_empty() {
            self.app.title()
        } else {
            s.title.clone()
        };
        let (size, modal) = (s.size, s.modal);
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
                None => app.access(id, &mut tree, ctx),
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
        (self.slots[i].access).publish(focused, || built.take().unwrap_or_else(build));
        if let Some(rect) = focus {
            self.report_focus(i, rect);
        }
    }

    pub(crate) fn access_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Activate(win) => {
                if let Some(s) = self.slot_mut(win) {
                    s.access.held(true);
                    s.access.state.dirty = true;
                    s.dirty = true;
                }
                self.key_echo
                    .get_or_insert_with(reprisebus::a11y::KeyEcho::spawn);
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

    /// Carry out a reader's `req` in window `win`; its click goes `live` through
    /// [`Host::pointer`], or, replayed after a paste, straight to the window.
    pub(crate) fn reader_request(&mut self, win: WinId, req: Request, live: bool) {
        let Some(target) = reader_target(&mut Window(self, win), req) else {
            return;
        };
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

    /// How a reader's `req` in window `win` is carried out, on the tree last published there.
    fn reader_route(&mut self, win: WinId, req: Request) -> Route {
        (self.slot_mut(win))
            .filter(|s| s.access.state.active)
            .map_or(Route::None, |s| s.access.state.published.route(req))
    }

    /// Scroll the list in window `win` so the row `r` names shows.
    fn reader_reveal(&mut self, win: WinId, r: Reveal) {
        let at = (r.at.0 as i32, r.at.1 as i32);
        let n = r.node;
        let (x, y) = (n.x0.floor() as i32, n.y0.floor() as i32);
        let node = Rect::new(x, y, n.x1.ceil() as i32 - x, n.y1.ceil() as i32 - y);
        let row = r.row;
        let view = r.view;
        self.reader_act(
            win,
            Reader::Reveal {
                at,
                row,
                node,
                view,
            },
        );
    }

    /// Give the keyboard to the control at `at` in window `win`, pressing nothing.
    fn reader_focus(&mut self, win: WinId, at: (f64, f64)) {
        self.reader_act(win, Reader::Focus((at.0 as i32, at.1 as i32)));
    }

    /// Hand `act` to the program ([`Extended::reader`](crate::Extended::reader)); when it reports a change
    /// the window and its tree are drawn again.
    fn reader_act(&mut self, win: WinId, act: Reader) {
        let Some(s) = self.slots.iter().find(|s| s.id == win) else {
            return;
        };
        self.ctx.aim(s);
        if self.app.reader(win, act, &self.ctx)
            && let Some(s) = self.slot_mut(win)
        {
            s.dirty = true;
            s.access.state.dirty = true;
        }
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
                PointerInput::Press {
                    x: 40,
                    y: 12,
                    button: BTN_LEFT,
                    time: 7,
                    mods
                },
                PointerInput::Release {
                    x: 40,
                    y: 12,
                    button: BTN_LEFT,
                    mods
                },
            ]
        );
        assert!(matches!(
            reader_input(Gesture::RightClick((1.0, 2.0)), 0)[0],
            PointerInput::Press {
                button: BTN_RIGHT,
                ..
            }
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
        assert!(a.dirty, "and a dirty one dirty");
    }

    #[test]
    fn a_tree_rebuilt_while_a_draw_is_owed_is_rebuilt_after_that_draw() {
        let mut a = AccessState::new();
        assert!(
            a.take_rebuild(true),
            "a dirty tree is rebuilt before the draw"
        );
        a.after_draw(true);
        assert!(a.take_rebuild(false), "and again after it");
        assert!(!a.take_rebuild(false), "then it is clean");
    }

    /// A window whose controls sit at `model` while the published tree still says `tree`; a
    /// reveal scrolls the model by 10 and brings the node in.
    struct Moved {
        model: f64,
        tree: f64,
        hidden: bool,
    }

    impl Reading for Moved {
        fn publish(&mut self) {
            self.tree = self.model;
        }

        fn route(&mut self, _: Request) -> Route {
            let at = (self.tree, 0.0);
            match self.hidden {
                true => Route::Reveal {
                    reveal: Reveal {
                        at,
                        row: 0,
                        node: accesskit::Rect::default(),
                        view: false,
                    },
                    then: true,
                },
                false => Route::Act(Target {
                    role: accesskit::Role::Button,
                    at,
                }),
            }
        }

        fn reveal(&mut self, _: Reveal) {
            self.model += 10.0;
            self.hidden = false;
        }
    }

    fn click() -> Request {
        Request {
            node: accesskit::NodeId(1),
            act: reprisekit::access::Act::Click,
        }
    }

    #[test]
    fn a_readers_click_routes_on_the_tree_of_the_moved_model() {
        let mut w = Moved {
            model: 2.0,
            tree: 1.0,
            hidden: false,
        };
        let at = reader_target(&mut w, click()).map(|t| t.at);
        assert_eq!(
            at,
            Some((2.0, 0.0)),
            "the click lands where the control is now"
        );
    }

    #[test]
    fn a_readers_click_after_a_reveal_routes_on_the_scrolled_model() {
        let mut w = Moved {
            model: 1.0,
            tree: 1.0,
            hidden: true,
        };
        let at = reader_target(&mut w, click()).map(|t| t.at);
        assert_eq!(
            at,
            Some((11.0, 0.0)),
            "the click lands where the reveal scrolled it"
        );
    }
}
