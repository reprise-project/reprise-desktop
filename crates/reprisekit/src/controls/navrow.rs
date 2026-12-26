//! The nav row across a shell window's top, over the frame's glass: Back and Forward, the
//! breadcrumb address and the search field.
//!
//! A host that edits the address in its own field passes it ([`AddressBar`]) to [`hit`], [`draw`],
//! [`access`] and [`shape`] and takes the presses on it ([`Hit::Field`]). One that keeps the search
//! field's width uses [`split_layout`]: the gap before the field is then a splitter to drag
//! ([`NavRow::press_splitter`], [`NavRow::splitter_drag`]).

use crate::access::{self, Tree, accesskit::NodeId, accesskit::Role};
use crate::controls::addressbar::{self, AddressBar};
use crate::controls::breadcrumb::{self, Breadcrumb};
use crate::controls::metrics::ControlMetrics;
use crate::controls::navbuttons::{self, NavButtons};
use crate::controls::rebar;
use crate::controls::searchfield::{self, SearchField};
use crate::look::Paint;
use crate::pointer::{Click, DoubleClick, Shape};
use crate::raster::{Canvas, Rect};
use crate::style::{Part, State};
use crate::text::TextRenderer;
use crate::textedit::Caret;

/// The row's spacing at 100% text.
const NAV_X: i32 = 2;
const NAV_ADDRESS_GAP: i32 = 2;
const NAV_SEARCH_GAP: i32 = 6;
const NAV_RIGHT: i32 = 2;
/// Above and below the fields, together.
const NAV_FIELD_ROOM: i32 = 12;
/// At 100% text: the place's icon, one crumb, the history drop and Refresh.
pub const ADDRESS_MIN: i32 = 120;
/// The narrowest a dragged splitter leaves the search field at 100% text.
pub const SEARCH_MIN: i32 = 70;

#[derive(Clone, Debug, Default)]
pub struct NavRow {
    pub buttons: NavButtons,
    pub crumbs: Breadcrumb,
    pub search: SearchField,
    /// While the splitter is held: the press's x less the splitter's left edge.
    pub splitting: Option<i32>,
    splitter_clicks: DoubleClick<()>,
}

/// Until the button comes up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    Buttons,
    Crumbs,
    Clear,
    Splitter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Address,
    Search,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub row: Rect,
    pub buttons: navbuttons::Layout,
    pub address: Rect,
    pub search: Rect,
    /// The gap between the address and the search field, under [`split_layout`] only.
    pub splitter: Option<Rect>,
}

pub fn height(cm: &ControlMetrics) -> i32 {
    (breadcrumb::height(cm.text) + NAV_FIELD_ROOM).max(navbuttons::height(cm.text) + 5)
}

/// Keeps the parts whole.
pub fn min_width(cm: &ControlMetrics) -> i32 {
    let u = cm.text;
    NAV_X
        + navbuttons::width(u)
        + NAV_ADDRESS_GAP
        + u.len(ADDRESS_MIN)
        + NAV_SEARCH_GAP
        + u.len(searchfield::NAV_WIDTH)
        + NAV_RIGHT
}

/// `row` is [`height`] tall; the address takes the width between the buttons and the search field.
pub fn layout(row: Rect, cm: &ControlMetrics) -> Layout {
    let field_h = breadcrumb::height(cm.text);
    let buttons = navbuttons::layout(
        Rect::new(row.x + NAV_X, row.y, navbuttons::width(cm.text), row.height),
        cm.text,
    );
    let inner = Rect::new(row.x, row.y, row.width - NAV_RIGHT, row.height);
    let search = searchfield::nav_layout(inner, field_h, cm.text);
    let ax = buttons.frame().right() + NAV_ADDRESS_GAP;
    let address = Rect::new(ax, search.y, (search.x - NAV_SEARCH_GAP - ax).max(0), field_h);
    Layout { row, buttons, address, search, splitter: None }
}

/// [`layout`] with the search field `search_w` wide at 100% text, narrowed so the address keeps
/// [`ADDRESS_MIN`] but never under [`SEARCH_MIN`], and the gap before it a splitter.
pub fn split_layout(row: Rect, search_w: i32, cm: &ControlMetrics) -> Layout {
    let mut lay = layout(row, cm);
    let u = cm.text;
    let right = lay.search.right();
    let widest = right - lay.address.x - u.len(ADDRESS_MIN) - NAV_SEARCH_GAP;
    let w = (u.len(search_w).min(widest)).max(u.len(SEARCH_MIN)).min(right - row.x).max(0);
    lay.search.x = right - w;
    lay.search.width = w;
    lay.address.width = (lay.search.x - NAV_SEARCH_GAP - lay.address.x).max(0);
    let gap_x = lay.address.right();
    let gap_w = (lay.search.x - gap_x).max(0);
    lay.splitter = Some(Rect::new(gap_x, row.y, gap_w, row.height));
    lay
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Buttons(navbuttons::Hit),
    Crumbs(breadcrumb::Hit),
    /// The host's own field, while it edits the address.
    Field(addressbar::Hit),
    Search(searchfield::Hit),
    /// Under [`split_layout`] only.
    Splitter,
    /// The row between its parts.
    Row,
}

/// What the row asks of the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    Back,
    Forward,
    /// The recent places drop went down: their menu opens under this box.
    Recent(Rect),
    Crumb(breadcrumb::Event),
    /// The place's icon or the field past the crumbs was pressed: the address edits.
    EditAddress,
    /// The search field took a press, its caret placed: it takes the keyboard.
    SearchFocus,
    SearchCleared,
    /// The host keeps the width it dragged to.
    SplitterReleased,
    /// By a double click: back to [`searchfield::NAV_WIDTH`].
    SplitterReset,
}

impl NavRow {
    pub fn held(&self) -> Option<Held> {
        if self.splitting.is_some() {
            Some(Held::Splitter)
        } else if self.buttons.pressed.is_some() {
            Some(Held::Buttons)
        } else if self.search.clearing {
            Some(Held::Clear)
        } else {
            self.crumbs.pressed.map(|_| Held::Crumbs)
        }
    }

    pub fn crumbs_layout(
        &self,
        lay: &Layout,
        text: &TextRenderer,
        px: u32,
        cm: &ControlMetrics,
    ) -> breadcrumb::Layout {
        breadcrumb::layout(&self.crumbs, lay.address, text, px, cm)
    }

    /// A press on what [`hit`] returned; a press on [`Hit::Field`] is the host's and
    /// one on [`Hit::Splitter`] goes to [`NavRow::press_splitter`], both giving [`Event::None`].
    /// `extend` (Shift held) extends the search field's selection to the press.
    #[expect(clippy::too_many_arguments)]
    pub fn press(
        &mut self,
        hit: Hit,
        at: Click,
        extend: bool,
        lay: &Layout,
        text: &TextRenderer,
        px: u32,
        cm: &ControlMetrics,
    ) -> Event {
        match hit {
            Hit::Buttons(h) => match self.buttons.press(Some(h)) {
                navbuttons::Event::OpenRecent => Event::Recent(lay.buttons.recent),
                _ => Event::Redraw,
            },
            Hit::Search(searchfield::Hit::Clear) => {
                self.search.press_clear();
                Event::Redraw
            }
            Hit::Search(searchfield::Hit::Field) => {
                let inner = searchfield::nav_text(lay.search, cm.text);
                self.search.click(inner, at, extend, text, px);
                Event::SearchFocus
            }
            Hit::Crumbs(breadcrumb::Hit::Icon | breadcrumb::Hit::Empty) => Event::EditAddress,
            Hit::Crumbs(h) => {
                let bl = self.crumbs_layout(lay, text, px, cm);
                Event::Crumb(self.crumbs.press(h, at, extend, &bl, text, px))
            }
            Hit::Field(_) | Hit::Splitter | Hit::Row => Event::None,
        }
    }

    /// The second press of a double click gives [`Event::SplitterReset`], any other holds the
    /// splitter.
    pub fn press_splitter(&mut self, lay: &Layout, at: Click) -> Event {
        let Some(s) = lay.splitter else {
            return Event::None;
        };
        if self.splitter_clicks.press((), at) {
            return Event::SplitterReset;
        }
        self.splitting = Some(at.x - s.x);
        Event::Redraw
    }

    /// A left press off the splitter: the next press on it starts a new double click.
    pub fn press_elsewhere(&mut self) {
        self.splitter_clicks.reset();
    }

    /// The search field's width at 100% text that puts the held splitter under `x`, the
    /// address keeping [`ADDRESS_MIN`] and the field [`SEARCH_MIN`]; `None` while it is not held.
    pub fn splitter_drag(&self, lay: &Layout, x: i32, cm: &ControlMetrics) -> Option<i32> {
        let grab = self.splitting?;
        let u = cm.text;
        let right = lay.search.right();
        let widest = right - lay.address.x - u.len(ADDRESS_MIN) - NAV_SEARCH_GAP;
        let w = (right - (x - grab) - NAV_SEARCH_GAP).min(widest).max(u.len(SEARCH_MIN));
        Some(u.within(w))
    }

    /// A part fires when the button comes up over it. `None` when the row held nothing.
    #[allow(clippy::too_many_arguments)]
    pub fn release(
        &mut self,
        lay: &Layout,
        text: &TextRenderer,
        px: u32,
        cm: &ControlMetrics,
        x: i32,
        y: i32,
    ) -> Option<Event> {
        self.end_sweep();
        match self.held()? {
            Held::Splitter => {
                self.splitting = None;
                Some(Event::SplitterReleased)
            }
            Held::Buttons => {
                let h = navbuttons::hit(&lay.buttons, x, y);
                Some(match self.buttons.release(h) {
                    navbuttons::Event::Back => Event::Back,
                    navbuttons::Event::Forward => Event::Forward,
                    _ => Event::Redraw,
                })
            }
            Held::Clear => {
                let h = searchfield::nav_hit(&self.search, lay.search, cm.text, x, y);
                Some(match self.search.release(h) {
                    true => Event::SearchCleared,
                    false => Event::Redraw,
                })
            }
            Held::Crumbs => {
                let bl = self.crumbs_layout(lay, text, px, cm);
                let h = breadcrumb::hit(&self.crumbs, &bl, x, y);
                Some(Event::Crumb(self.crumbs.release(h)))
            }
        }
    }

    /// The crumbs light only while the address is not `editing`. True when a part changed.
    #[allow(clippy::too_many_arguments)]
    pub fn hover(
        &mut self,
        lay: &Layout,
        editing: bool,
        text: &TextRenderer,
        px: u32,
        cm: &ControlMetrics,
        x: i32,
        y: i32,
    ) -> bool {
        let mut lit = self.buttons.hover(navbuttons::hit(&lay.buttons, x, y));
        lit |= (self.search).hover(searchfield::nav_hit(&self.search, lay.search, cm.text, x, y));
        if lay.address.contains(x, y) && !editing {
            let bl = self.crumbs_layout(lay, text, px, cm);
            lit |= self.crumbs.hover(breadcrumb::hit(&self.crumbs, &bl, x, y));
        } else {
            lit |= self.crumbs.leave();
        }
        lit
    }

    /// The button came up, or its release will not be seen: the row's own fields end their sweep.
    pub fn end_sweep(&mut self) {
        self.crumbs.edit.press.release();
        self.search.press.release();
    }

    /// True when a part went out.
    pub fn leave(&mut self) -> bool {
        self.end_sweep();
        let mut lit = self.buttons.leave();
        lit |= self.search.hover(None);
        lit | self.crumbs.leave()
    }

    /// The host closed the menu the recent places drop, a chevron or « opened.
    pub fn menu_closed(&mut self) {
        self.buttons.menu_closed();
        self.crumbs.menu_closed();
    }
}

/// The part at `(x, y)`; `None` off the row. `field` is the host's edit while it has one.
#[allow(clippy::too_many_arguments)]
pub fn hit(
    nr: &NavRow,
    lay: &Layout,
    field: Option<&AddressBar>,
    text: &TextRenderer,
    px: u32,
    cm: &ControlMetrics,
    x: i32,
    y: i32,
) -> Option<Hit> {
    if !lay.row.contains(x, y) {
        return None;
    }
    if let Some(h) = navbuttons::hit(&lay.buttons, x, y) {
        return Some(Hit::Buttons(h));
    }
    if let Some(h) = searchfield::nav_hit(&nr.search, lay.search, cm.text, x, y) {
        return Some(Hit::Search(h));
    }
    if lay.splitter.is_some_and(|s| s.contains(x, y)) {
        return Some(Hit::Splitter);
    }
    if !lay.address.contains(x, y) {
        return Some(Hit::Row);
    }
    Some(match field {
        Some(ab) => {
            let al = addressbar::field_layout(ab, lay.address, cm);
            Hit::Field(addressbar::hit(ab, &al, x, y))
        }
        None => {
            let bl = nr.crumbs_layout(lay, text, px, cm);
            Hit::Crumbs(breadcrumb::hit(&nr.crumbs, &bl, x, y))
        }
    })
}

/// Moves the caret of the address `field` or the search field to `x` for the primary selection's
/// text ([`TextEdit::press_middle`](crate::textedit::TextEdit::press_middle)). Returns the part
/// that took it, which the host focuses and pastes into.
#[allow(clippy::too_many_arguments)]
pub fn press_middle(
    search: &mut SearchField,
    field: &mut AddressBar,
    hit: Hit,
    x: i32,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    cm: &ControlMetrics,
) -> Option<Focus> {
    match hit {
        Hit::Field(h) => {
            let al = addressbar::field_layout(field, lay.address, cm);
            (field.press_middle(h, x, &al, text, px)).then_some(Focus::Address)
        }
        Hit::Search(searchfield::Hit::Field) => {
            let at = search.caret_at(searchfield::nav_text(lay.search, cm.text), x, text, px);
            search.edit.press_middle(at).then_some(Focus::Search)
        }
        _ => None,
    }
}

/// The pointer at `x` while a press on the address `field` or the search field is held, whether the
/// selection moved with it. `None` when none is.
#[allow(clippy::too_many_arguments)]
pub fn sweep(
    search: &mut SearchField,
    field: &mut AddressBar,
    x: i32,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    cm: &ControlMetrics,
) -> Option<bool> {
    let al = addressbar::field_layout(field, lay.address, cm);
    (field.sweep(x, &al, text, px))
        .or_else(|| search.sweep(searchfield::nav_text(lay.search, cm.text), x, text, px))
}

/// `None` off the row.
#[allow(clippy::too_many_arguments)]
pub fn shape(
    nr: &NavRow,
    lay: &Layout,
    field: Option<&AddressBar>,
    text: &TextRenderer,
    px: u32,
    cm: &ControlMetrics,
    x: i32,
    y: i32,
) -> Option<Shape> {
    Some(match hit(nr, lay, field, text, px, cm, x, y)? {
        Hit::Search(searchfield::Hit::Field) => Shape::Text,
        Hit::Field(h) => h.shape(field?),
        Hit::Crumbs(h) => h.shape(&nr.crumbs),
        Hit::Splitter => Shape::ColResize,
        _ => Shape::Default,
    })
}

/// Clears the row to the glass and reports it down to its foot. A look with a
/// [`Part::ClientTopEdge`] draws that edge under it, any other a closing line. `field` stands in
/// for the crumbs, and the host draws its open lists last ([`addressbar::draw_list`]). `px` is the
/// font's size at scale 1.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    nr: &NavRow,
    lay: &Layout,
    field: Option<&AddressBar>,
    focus: Option<Focus>,
    caret: Caret,
    px: u32,
    cm: &ControlMetrics,
) {
    let row = lay.row;
    c.clear_rect(row.scaled(p.s));
    c.report_glass_top(row.bottom());
    if focus.is_some() || c.reaches_rows(row.scaled(p.s), cm.rebar.closing * p.s) {
        draw_parts(c, text, p, nr, lay, field, focus, caret, px, cm);
    }
    let edge = p.look.style().filter(|st| st.part(Part::ClientTopEdge).is_some());
    match edge {
        Some(st) => {
            let foot = Rect::new(row.x, row.bottom(), row.width, cm.rebar.closing);
            let state = match p.active {
                true => State::Normal,
                false => State::Inactive,
            };
            c.clear_rect(foot.scaled(p.s));
            c.report_glass_top(foot.bottom());
            st.draw(c, foot.scaled(p.s), Part::ClientTopEdge, state, p.s);
        }
        None => rebar::draw_closing_line(c, p, row.x, row.right(), row.bottom()),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_parts(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    nr: &NavRow,
    lay: &Layout,
    field: Option<&AddressBar>,
    focus: Option<Focus>,
    caret: Caret,
    px: u32,
    cm: &ControlMetrics,
) {
    let dpx = px * p.s as u32;
    navbuttons::draw(c, p, &nr.buttons, &lay.buttons);
    let caret_in = |f: Focus| Caret::new(focus == Some(f) && caret.focused(), caret.shown());
    let address = caret_in(Focus::Address);
    match field {
        Some(ab) => {
            let al = addressbar::field_layout(ab, lay.address, cm);
            let focused = focus == Some(Focus::Address);
            addressbar::draw_field(c, text, p, ab, &al, focused, address, dpx);
        }
        None => {
            let bl = nr.crumbs_layout(lay, text, px, cm);
            breadcrumb::draw(c, text, p, &nr.crumbs, &bl, false, address, dpx);
        }
    }
    let searching = focus == Some(Focus::Search);
    let sc = caret_in(Focus::Search);
    searchfield::draw_nav(c, text, p, &nr.search, lay.search, searching, sc, dpx);
}

/// The nodes [`access`] made that take the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nodes {
    pub address: NodeId,
    pub search: NodeId,
}

/// The parts under `parent`, with `field` in place of the crumbs while the host edits it.
#[allow(clippy::too_many_arguments)]
pub fn access(
    nr: &NavRow,
    lay: &Layout,
    field: Option<&AddressBar>,
    text: &TextRenderer,
    px: u32,
    cm: &ControlMetrics,
    tree: &mut Tree,
    parent: NodeId,
) -> Nodes {
    navbuttons::access(&nr.buttons, &lay.buttons, tree, parent);
    let address = match field {
        Some(ab) => {
            let al = addressbar::field_layout(ab, lay.address, cm);
            addressbar::access(ab, &al, text, px, tree, parent)
        }
        None => {
            let bl = nr.crumbs_layout(lay, text, px, cm);
            breadcrumb::access(&nr.crumbs, &bl, text, px, tree, parent)
        }
    };
    if let Some(s) = lay.splitter {
        let node = access::titled(Role::Splitter, s, &tr!("navrow-splitter"));
        tree.push(parent, "search splitter", node);
    }
    let search = searchfield::access_nav(&nr.search, lay.search, cm.text, text, px, tree, parent);
    Nodes { address, search }
}

#[cfg(test)]
#[path = "navrow/tests.rs"]
mod tests;
