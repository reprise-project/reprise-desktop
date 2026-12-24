//! The breadcrumb address: a chevron and a button per segment of the place's path, the history drop
//! and Refresh.
//!
//! The chevron after a segment opens a menu of that folder's subfolders, which the host fills. When
//! the segments outgrow the field, the leading ones fold into the overflow button. A press on the
//! icon or the empty field (or the host's Alt+D, F4, Ctrl+L) swaps the crumbs for the editable path
//! field ([`AddressBar`]); Enter goes, Esc and focus loss return to the crumbs.

use crate::access::{self, Tree, accesskit};
use crate::controls::addressbar::{self, AddressBar};
use crate::controls::combo::{self, ListItem};
use crate::controls::form::Key;
use crate::controls::metrics::ControlMetrics;
use crate::controls::searchfield;
use crate::look::Paint;
use crate::look::widgets::{draw_edit_field, toolbar};
use crate::pointer::{Interaction, Shape};
use crate::raster::{Canvas, Rect};
use crate::shape::{self, Glyph, premul};
use crate::style::{Part as StylePart, State};
use crate::text::{Align, TextRenderer};
use crate::textedit::{Caret, EditKey};
use crate::theme::TextUnits;
use accesskit::{NodeId, Role};

/// At 100% text, Refresh's frame included.
pub const HEIGHT: i32 = 22;

pub fn height(u: TextUnits) -> i32 {
    u.len(HEIGHT)
}

/// One segment: what it reads and the place text the field goes to when it is clicked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    /// Empty for a segment that opens nothing: it never lights or presses, and a reader hears it as
    /// text. Its chevron still opens its menu.
    pub target: String,
}

impl Crumb {
    fn inert(&self) -> bool {
        self.target.is_empty()
    }
}

/// A part the pointer lights or presses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Segment(usize),
    Chevron(usize),
    Overflow,
    History,
    Refresh,
}

#[derive(Clone, Debug)]
pub struct Breadcrumb {
    pub crumbs: Vec<Crumb>,
    /// Its drop list is the typed-path history.
    pub edit: AddressBar,
    editing: bool,
    /// The field takes it back when an edit is cancelled.
    place_text: String,
    pub hot: Option<Part>,
    pub pressed: Option<Part>,
    /// Drawn pressed until [`Breadcrumb::menu_closed`].
    pub open_menu: Option<Part>,
    pub field_hot: bool,
    /// The magnifier stands in for the place's icon.
    pub searching: bool,
    /// No chevron follows the last crumb. [`Breadcrumb::set_place`] clears it.
    pub leaf: bool,
}

impl Default for Breadcrumb {
    fn default() -> Self {
        Self::new()
    }
}

impl Breadcrumb {
    pub fn new() -> Breadcrumb {
        Breadcrumb {
            crumbs: Vec::new(),
            edit: AddressBar::new(Vec::new(), 0, None),
            editing: false,
            place_text: String::new(),
            hot: None,
            pressed: None,
            open_menu: None,
            field_hot: false,
            searching: false,
            leaf: false,
        }
    }

    /// `text` is what edit mode starts from. Leaves edit mode and closes any menu.
    pub fn set_place(&mut self, crumbs: Vec<Crumb>, icon: Option<Canvas>, text: &str) {
        self.crumbs = crumbs;
        (self.searching, self.leaf) = (false, false);
        self.place_text = text.to_string();
        self.edit.set_place(text, icon);
        self.editing = false;
        self.edit.combo.open = None;
        (self.hot, self.pressed, self.open_menu) = (None, None, None);
    }

    pub fn icon(&self) -> Option<&Canvas> {
        self.edit.combo.icon.as_ref()
    }

    pub fn set_icon(&mut self, icon: Option<Canvas>) {
        self.edit.combo.icon = icon;
    }

    /// Newest first.
    pub fn set_history(&mut self, rows: Vec<ListItem>) {
        let n = rows.len().max(1);
        self.edit.combo.items = rows;
        self.edit.combo.rows = n;
        self.edit.combo.open = None;
    }

    /// The place's text is selected.
    pub fn start_edit(&mut self) {
        self.editing = true;
        (self.hot, self.pressed, self.open_menu) = (None, None, None);
        if let Some(edit) = self.edit.combo.edit.as_mut() {
            edit.select_all();
        }
    }

    /// [`Breadcrumb::start_edit`] on `text`, which the host answered with a box; typing again
    /// replaces it.
    pub fn retype(&mut self, text: &str) {
        self.edit.combo.set_text(text);
        self.start_edit();
    }

    /// The field holds the place's text again.
    pub fn cancel_edit(&mut self) {
        self.editing = false;
        self.edit.combo.open = None;
        let icon = self.edit.combo.icon.take();
        let text = self.place_text.clone();
        self.edit.set_place(&text, icon);
    }

    pub fn editing(&self) -> bool {
        self.editing
    }

    pub fn menu_closed(&mut self) {
        self.open_menu = None;
    }

    /// A press on what [`hit`] returned. `x` is the pointer's, for the caret, and `extend` as in
    /// [`AddressBar::click`]; `px` and `s` are the ones the field was drawn with.
    #[expect(clippy::too_many_arguments)]
    pub fn press(
        &mut self,
        hit: Hit,
        x: i32,
        extend: bool,
        lay: &Layout,
        text: &TextRenderer,
        px: u32,
        s: i32,
    ) -> Event {
        match hit {
            Hit::Icon | Hit::Empty => {
                self.start_edit();
                Event::Redraw
            }
            Hit::Segment(i) => {
                self.pressed = Some(Part::Segment(i));
                Event::Redraw
            }
            Hit::Refresh => {
                self.pressed = Some(Part::Refresh);
                Event::Redraw
            }
            Hit::Chevron(i) => {
                self.open_menu = Some(Part::Chevron(i));
                Event::OpenChevron(i)
            }
            Hit::Overflow => {
                self.open_menu = Some(Part::Overflow);
                Event::OpenOverflow
            }
            Hit::History => {
                if !self.editing {
                    self.start_edit();
                }
                self.edit.combo.close_completion();
                if !self.edit.combo.items.is_empty() {
                    self.edit.combo.toggle();
                }
                Event::OpenHistory
            }
            Hit::Edit(h) => self.edit_event(|ab| ab.click(h, x, extend, &lay.edit, text, px, s)),
            Hit::None => Event::None,
        }
    }

    /// A segment or Refresh fires when pressed and released over itself.
    pub fn release(&mut self, hit: Hit) -> Event {
        let Some(pressed) = self.pressed.take() else {
            return Event::None;
        };
        match (pressed, hit) {
            (Part::Segment(i), Hit::Segment(j)) if i == j => self
                .crumbs
                .get(i)
                .map_or(Event::Redraw, |c| Event::Go(c.target.clone())),
            (Part::Refresh, Hit::Refresh) => Event::Refresh,
            _ => Event::Redraw,
        }
    }

    /// Returns whether anything lit or went out.
    pub fn hover(&mut self, hit: Hit) -> bool {
        let hot = match hit {
            Hit::Segment(i) => Some(Part::Segment(i)),
            Hit::Chevron(i) => Some(Part::Chevron(i)),
            Hit::Overflow => Some(Part::Overflow),
            Hit::History => Some(Part::History),
            Hit::Refresh => Some(Part::Refresh),
            _ => None,
        };
        let field_hot = hit != Hit::None;
        let listed = match hit {
            Hit::Edit(h) => self.edit.hover(h),
            _ => false,
        };
        let moved = hot != self.hot || field_hot != self.field_hot;
        (self.hot, self.field_hot) = (hot, field_hot);
        moved || listed
    }

    pub fn leave(&mut self) -> bool {
        let lit = self.hot.is_some() || self.field_hot;
        (self.hot, self.field_hot) = (None, false);
        lit
    }

    pub fn key(&mut self, k: EditKey) -> Event {
        if !self.editing {
            return Event::None;
        }
        self.edit_event(|ab| ab.key(k))
    }

    /// Ahead of the field's own editing: Enter goes, Esc closes an open list or returns to the
    /// crumbs. `None` for a key the field keeps and for any key outside edit mode.
    pub fn list_key(&mut self, key: &Key) -> Option<Event> {
        if !self.editing {
            return None;
        }
        match key {
            Key::Enter => Some(self.enter()),
            Key::Escape if self.edit.combo.open.is_some() => {
                self.edit.combo.open = None;
                Some(Event::Redraw)
            }
            Key::Escape if self.edit.combo.completing() => {
                self.edit.combo.close_completion();
                Some(Event::Redraw)
            }
            Key::Escape => {
                self.cancel_edit();
                Some(Event::Redraw)
            }
            _ => {
                let e = self.edit.list_key(key)?;
                Some(self.edit_event(|_| e))
            }
        }
    }

    /// The history row picked, else the typed text.
    pub fn enter(&mut self) -> Event {
        if !self.editing {
            return Event::None;
        }
        self.edit_event(AddressBar::enter)
    }

    /// Ends edit mode; returns whether it was on.
    pub fn focus_lost(&mut self) -> bool {
        let was = self.editing;
        if was {
            self.edit.combo.close_completion();
            self.cancel_edit();
        }
        was
    }

    /// [`AddressBar::press_outside`] while editing; returns whether the press goes no further.
    pub fn press_outside(&mut self, hit: Hit) -> bool {
        match hit {
            Hit::Edit(h) => self.edit.press_outside(h),
            _ => self.edit.press_outside(addressbar::Hit::Nothing),
        }
    }

    /// Runs `f` on the edit and words its event as the breadcrumb's. Going to typed text
    /// returns to the crumbs, which show the place until the host's [`Breadcrumb::set_place`].
    fn edit_event(&mut self, f: impl FnOnce(&mut AddressBar) -> addressbar::Event) -> Event {
        match f(&mut self.edit) {
            addressbar::Event::None => Event::None,
            addressbar::Event::Redraw => Event::Redraw,
            addressbar::Event::Navigate(t) => {
                self.edit.combo.close_completion();
                self.cancel_edit();
                Event::Go(t)
            }
            addressbar::Event::Pick(i) => Event::Pick(i),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub crumb: usize,
    pub button: Rect,
    /// Zero wide after a [`Breadcrumb::leaf`].
    pub chevron: Rect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    /// Refresh lies outside it.
    pub frame: Rect,
    pub icon: Rect,
    /// « while segments are folded.
    pub overflow: Rect,
    /// Leading crumbs in [`Layout::overflow`].
    pub folded: usize,
    pub segments: Vec<Segment>,
    /// Between the last chevron and the history drop.
    pub empty: Rect,
    pub history: Rect,
    pub refresh: Rect,
    /// Laid over the frame.
    pub edit: addressbar::Layout,
}

/// `field` is the whole control, Refresh included; `px` the font's size at scale 1. The segments
/// that fit show from the last one back; the last always shows, cut short if it must.
pub fn layout(
    b: &Breadcrumb,
    field: Rect,
    text: &TextRenderer,
    px: u32,
    cm: &ControlMetrics,
) -> Layout {
    let u = cm.text;
    let refresh_w = u.len(REFRESH_W);
    let refresh = Rect::new(field.right() - refresh_w, field.y, refresh_w, field.height);
    // The frame and Refresh share the column between them.
    let frame = Rect::new(field.x, field.y, refresh.x + 1 - field.x, field.height);
    let (y, h) = (field.y + 1, (field.height - 2).max(0));
    let history_w = u.len(HISTORY_W);
    let history = Rect::new(refresh.x + 1 - history_w, y, history_w, h);
    let side = combo::field_icon_px(u, field.height);
    let icon = Rect::new(
        field.x + u.len(ICON_X),
        field.y + (field.height - side) / 2,
        side,
        side,
    );
    let chevron_w = u.len(CHEVRON_W);
    let overflow = Rect::new(icon.right() + u.len(ICON_GAP), y, chevron_w, h);
    let pad = u.len(SEG_PAD);
    let last = b.crumbs.len().saturating_sub(1);
    // A chevron starts on its button's last column.
    let chevron_of = |i: usize| match b.leaf && i == last {
        true => 0,
        false => chevron_w,
    };
    let widths: Vec<i32> = (b.crumbs.iter())
        .map(|c| text.measure(&c.label, false, px) + 2 * pad)
        .collect();
    let tail = |i: usize| (chevron_of(i) - 1).max(0);
    let room = history.x - overflow.right();
    let mut used = 0;
    let shown = (widths.iter().enumerate().rev())
        .take_while(|&(i, &w)| {
            let fits = used == 0 || used + w + tail(i) <= room;
            used += w + tail(i);
            fits
        })
        .count();
    let folded = b.crumbs.len() - shown;
    let mut x = overflow.right();
    let segments = (folded..b.crumbs.len())
        .map(|i| {
            let w = if shown == 1 {
                widths[i].min(room - tail(i)).max(2 * pad)
            } else {
                widths[i]
            };
            let button = Rect::new(x, y, w, h);
            let chevron = match chevron_of(i) {
                0 => Rect::new(button.right(), y, 0, h),
                cw => Rect::new(button.right() - 1, y, cw, h),
            };
            x = chevron.right();
            Segment {
                crumb: i,
                button,
                chevron,
            }
        })
        .collect();
    Layout {
        frame,
        icon,
        overflow,
        folded,
        segments,
        empty: Rect::new(x, y, (history.x - x).max(0), h),
        history,
        refresh,
        edit: addressbar::field_layout(&b.edit, frame, cm),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Icon,
    Segment(usize),
    Chevron(usize),
    Overflow,
    Empty,
    History,
    Refresh,
    Edit(addressbar::Hit),
    None,
}

impl Hit {
    pub fn shape(self, b: &Breadcrumb) -> Shape {
        match self {
            Hit::Edit(h) => h.shape(&b.edit),
            _ => Shape::Default,
        }
    }
}

/// The tip and [`access`] name of a part that wears only a picture.
pub fn name(h: Hit) -> Option<String> {
    match h {
        Hit::Overflow => Some(tr!("breadcrumb-overflow")),
        Hit::History => Some(tr!("breadcrumb-history")),
        Hit::Refresh => Some(tr!("breadcrumb-refresh")),
        _ => None,
    }
}

pub fn hit(b: &Breadcrumb, lay: &Layout, x: i32, y: i32) -> Hit {
    if lay.refresh.contains(x, y) && !lay.frame.contains(x, y) {
        return Hit::Refresh;
    }
    if b.editing {
        if lay.edit.combo.drop.contains(x, y) {
            return Hit::History;
        }
        return match addressbar::hit(&b.edit, &lay.edit, x, y) {
            addressbar::Hit::Nothing => Hit::None,
            h => Hit::Edit(h),
        };
    }
    if !lay.frame.contains(x, y) {
        return Hit::None;
    }
    if lay.history.contains(x, y) {
        return Hit::History;
    }
    if x < lay.overflow.x {
        return Hit::Icon;
    }
    // With nothing folded the lead arrow is the field's blank.
    if lay.overflow.contains(x, y) {
        return match lay.folded {
            0 => Hit::Empty,
            _ => Hit::Overflow,
        };
    }
    for seg in &lay.segments {
        // The chevron wins the column it shares with its button.
        if seg.chevron.contains(x, y) {
            return Hit::Chevron(seg.crumb);
        }
        if seg.button.contains(x, y) && !b.crumbs[seg.crumb].inert() {
            return Hit::Segment(seg.crumb);
        }
    }
    Hit::Empty
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    /// A segment's target or the typed path.
    Go(String),
    /// From the drop list.
    Pick(usize),
    /// The host fills crumb `i`'s menu with that folder's subfolders.
    OpenChevron(usize),
    /// The host lists [`Layout::folded`]'s crumbs.
    OpenOverflow,
    /// In edit mode.
    OpenHistory,
    Refresh,
}

/// The caller draws the edit's lists last ([`draw_list`]). `focus` and `caret` are the edit's while
/// editing.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    b: &Breadcrumb,
    lay: &Layout,
    focus: bool,
    caret: Caret,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    let small = p.text.small();
    let ink = cs.window_text;
    let face = if b.editing {
        State::Focused
    } else if b.field_hot {
        State::Hot
    } else {
        State::Normal
    };
    draw_frame(c, p, lay.refresh, face);
    if let Some(state) = lit(b, Part::Refresh) {
        draw_box(c, p, inner(lay.refresh), state);
    }
    let refresh = shape::glyph(
        Glyph::Refresh,
        REFRESH_GLYPH * small,
        s,
        REFRESH_WEIGHT,
        premul(cs.hot_light, 255),
    );
    blit_centred(c, &refresh, lay.refresh.scaled(s));
    if b.editing {
        addressbar::draw_field(c, text, p, &b.edit, &lay.edit, focus, caret, px);
        return;
    }
    draw_frame(c, p, lay.frame, face);
    let look = p.small_look(c);
    let grown = p.small(&look);
    let glass = grown
        .look
        .style()
        .filter(|_| has(p, StylePart::SearchGlass));
    match (b.searching, glass) {
        (true, Some(st)) => {
            let m = small * searchfield::MAGNIFIER;
            let r = Rect::new(
                lay.icon.x + (lay.icon.width - m) / 2,
                lay.icon.y + (lay.icon.height - m) / 2,
                m,
                m,
            );
            st.draw(
                c,
                r.scaled(s),
                StylePart::SearchGlass,
                State::Normal,
                grown.s,
            );
        }
        _ => {
            if let Some(icon) = b.icon() {
                blit_centred(c, icon, lay.icon.scaled(s));
            }
        }
    }
    let arrow = |c: &mut Canvas, g: Glyph, r: Rect| {
        let art = shape::glyph(g, GLYPH * small, s, 1.0, premul(ink, 255));
        blit_centred(c, &art, r.scaled(s));
    };
    if let Some(state) = lit(b, Part::Overflow) {
        draw_box(c, p, lay.overflow, state);
    }
    let lead = match (lay.folded, b.open_menu == Some(Part::Overflow)) {
        (0, false) => Glyph::ArrowRight,
        (0, true) => Glyph::ArrowDown,
        _ => Glyph::ChevronsLeft,
    };
    arrow(c, lead, lay.overflow);
    let pad = p.text.len(SEG_PAD);
    for seg in &lay.segments {
        if let Some(state) = lit(b, Part::Segment(seg.crumb)) {
            draw_box(c, p, seg.button, state);
        }
        if let Some(state) = lit(b, Part::Chevron(seg.crumb)).filter(|_| seg.chevron.width > 0) {
            draw_box(c, p, seg.chevron, state);
        }
        let label = &b.crumbs[seg.crumb].label;
        let room = Rect::new(
            seg.button.x + pad,
            seg.button.y,
            seg.button.width - 2 * pad,
            seg.button.height,
        );
        let shown = text.ellipsize(label, room.width * s, false, px);
        let r = room.scaled(s);
        text.pinned(shown.lang)
            .draw(c, r, &shown.text, false, ink, Align::Left, px);
        if seg.chevron.width == 0 {
            continue;
        }
        let open = b.open_menu == Some(Part::Chevron(seg.crumb));
        let g = if open {
            Glyph::ArrowDown
        } else {
            Glyph::ArrowRight
        };
        arrow(c, g, seg.chevron);
    }
    if let Some(state) = lit(b, Part::History) {
        draw_box(c, p, lay.history, state);
    }
    arrow(c, Glyph::ArrowDown, lay.history);
}

/// A segment and its chevron light together: the one under the pointer blue, its partner grey when
/// the chevron is the one lit.
fn lit(b: &Breadcrumb, part: Part) -> Option<State> {
    if let Part::Segment(i) = part
        && b.crumbs.get(i).is_some_and(Crumb::inert)
    {
        return None;
    }
    let partner = match part {
        Part::Segment(i) => Some(Part::Chevron(i)),
        Part::Chevron(i) => Some(Part::Segment(i)),
        _ => None,
    };
    let held = |p: Option<Part>| p.is_some_and(|p| b.pressed == Some(p) || b.open_menu == Some(p));
    if held(Some(part)) || held(partner) {
        return Some(State::Pressed);
    }
    match (b.hot == Some(part), b.hot.is_some() && b.hot == partner) {
        (true, _) => Some(State::Hot),
        (false, true) if matches!(part, Part::Segment(_)) => Some(State::Checked),
        (false, true) => Some(State::Hot),
        _ => None,
    }
}

fn has(p: &Paint, part: StylePart) -> bool {
    p.look.style().is_some_and(|st| st.part(part).is_some())
}

/// A look without one takes its sunken field.
fn draw_frame(c: &mut Canvas, p: &Paint, r: Rect, state: State) {
    let r = r.scaled(p.s);
    match p.look.style().filter(|_| has(p, StylePart::CrumbField)) {
        Some(st) => st.draw(c, r, StylePart::CrumbField, state, p.s),
        None => {
            let ptr = match state {
                State::Hot => Interaction::Hot,
                _ => Interaction::Idle,
            };
            draw_edit_field(c, p, r, p.cs.window, state == State::Focused, ptr);
        }
    }
}

/// A look without one takes its toolbar button's face.
fn draw_box(c: &mut Canvas, p: &Paint, r: Rect, state: State) {
    let r = r.scaled(p.s);
    match p.look.style().filter(|_| has(p, StylePart::CrumbButton)) {
        Some(st) => st.draw(c, r, StylePart::CrumbButton, state, p.s),
        None => {
            let state = if state == State::Checked {
                State::Hot
            } else {
                state
            };
            toolbar::draw_button(c, p, r, None, state);
        }
    }
}

fn inner(r: Rect) -> Rect {
    Rect::new(r.x, r.y + 1, r.width, (r.height - 2).max(0))
}

/// Device px; an odd px left over goes below.
fn blit_centred(c: &mut Canvas, art: &Canvas, r: Rect) {
    let (w, h) = (art.width as i32, art.height as i32);
    c.blit_over(r.x + (r.width - w) / 2, r.y + (r.height - h + 1) / 2, art);
}

pub fn draw_list(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    b: &Breadcrumb,
    lay: &Layout,
    px: u32,
) {
    addressbar::draw_list(c, text, p, &b.edit, &lay.edit, px);
}

/// While editing, the edit as [`addressbar::access`] gives it. Returns the node that has the focus
/// when the field does.
pub fn access(
    b: &Breadcrumb,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    tree: &mut Tree,
    parent: NodeId,
) -> NodeId {
    let all = lay.frame.union(&lay.refresh);
    let bar = tree.push(
        parent,
        "address",
        access::named(Role::Toolbar, all, &addressbar::address()),
    );
    // A crumb's label is a place name, so an `&` in it is no access key.
    let button = |tree: &mut Tree, key: (&str, usize), r: Rect, title: &str| {
        let mut n = access::titled(Role::Button, r, title);
        access::focusable(&mut n, true);
        tree.push(bar, key, n);
    };
    let focus = if b.editing {
        let focus = combo::access(
            &b.edit.combo,
            &lay.edit.combo,
            text,
            px,
            tree,
            bar,
            "combo",
            &addressbar::address(),
        );
        let combo = Tree::id_of(bar, "combo");
        if let Some(l) = &lay.edit.complete {
            combo::access_completion(&b.edit.combo, l, tree, combo);
        }
        focus
    } else {
        if lay.folded > 0 {
            button(
                tree,
                ("overflow", 0),
                lay.overflow,
                &name(Hit::Overflow).unwrap_or_default(),
            );
        }
        for seg in &lay.segments {
            let crumb = &b.crumbs[seg.crumb];
            let label = &crumb.label;
            match crumb.inert() {
                true => {
                    let n = access::static_text(seg.button, label, true);
                    tree.push(bar, ("segment", seg.crumb), n);
                }
                false => button(tree, ("segment", seg.crumb), seg.button, label),
            }
            if seg.chevron.width > 0 {
                let chevron = tr!("breadcrumb-chevron", name = label.as_str());
                button(tree, ("chevron", seg.crumb), seg.chevron, &chevron);
            }
        }
        button(
            tree,
            ("history", 0),
            lay.history,
            &name(Hit::History).unwrap_or_default(),
        );
        bar
    };
    button(
        tree,
        ("refresh", 0),
        lay.refresh,
        &name(Hit::Refresh).unwrap_or_default(),
    );
    focus
}

/// At 100% text, each grown with it.
const ICON_X: i32 = 3;
const ICON_GAP: i32 = 2;
/// Both edges included.
const CHEVRON_W: i32 = 15;
/// A segment's edge and the room to its label, each side.
const SEG_PAD: i32 = 5;
const HISTORY_W: i32 = 20;
/// Both edges included.
const REFRESH_W: i32 = 25;
/// These grow by whole steps.
const GLYPH: i32 = 9;
const REFRESH_GLYPH: i32 = 13;
const REFRESH_WEIGHT: f64 = 2.0;

#[cfg(test)]
#[path = "breadcrumb/tests.rs"]
mod tests;
