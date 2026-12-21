//! The folder window's task pane: collapsible sections, each a title band over link rows or plain text lines. The look paints the pieces through [`crate::look::widgets::taskpane`].

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::scrollbar_parts;
use crate::controls::metrics::{ControlMetrics, TaskMetrics};
use crate::look::Paint;
use crate::look::widgets::taskpane as look;
use crate::look::widgets::{Interaction, draw_scrollbar};
use crate::raster::{Canvas, Rect};
use crate::text::{Align, Cut, TextRenderer, wrap, wrap_bold};
use crate::theme::TextUnits;
use accesskit::{NodeId, Role};

pub const ROW_H: i32 = 20;
/// Background between one section's bottom border and the next header.
pub const GAP: i32 = 15;

const GROUP_GAP: i32 = 5;

/// A Details line's pitch: `lh` for text, a gap for an empty line.
fn line_h(line: &str, lh: i32) -> i32 {
    if line.is_empty() { GROUP_GAP } else { lh }
}
/// A row is its content plus this much room below it; the icon and first line both start at the row's top.
const ROW_PAD: i32 = 4;
const ICON: i32 = 16;
const ICON_GAP: i32 = 6;
/// Where the header's title, a `Lines` line and a link's icon all start, from the section's left border.
const TEXT_INSET: i32 = 13;
const BODY_TOP_PAD: i32 = 10;
const LINKS_BOTTOM_PAD: i32 = 6;
const LINES_BOTTOM_PAD: i32 = 10;
const TITLE_RIGHT: i32 = 18;
const SCROLL_STEP: i32 = ROW_H;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Row {
    pub icon: Option<Canvas>,
    pub text: String,
    pub enabled: bool,
    /// The task asks for an administrator: the shield takes the icon's place.
    pub shield: bool,
}

impl Row {
    pub fn new(text: impl Into<String>, icon: Option<Canvas>) -> Self {
        Self {
            icon,
            text: text.into(),
            enabled: true,
            shield: false,
        }
    }

    /// The row wearing the administrator shield in its icon's place.
    pub fn shielded(self) -> Self {
        Self {
            shield: true,
            ..self
        }
    }
}

/// What a section holds: links, or the Details pane's plain lines (bold when flagged); an empty line is the 5 px gap between groups.
#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Links(Vec<Row>),
    Lines(Vec<(String, bool)>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub title: String,
    pub open: bool,
    pub body: Body,
}

impl Section {
    pub fn links(title: impl Into<String>, rows: Vec<Row>) -> Self {
        Self {
            title: title.into(),
            open: true,
            body: Body::Links(rows),
        }
    }

    pub fn lines(title: impl Into<String>, lines: Vec<(String, bool)>) -> Self {
        Self {
            title: title.into(),
            open: true,
            body: Body::Lines(lines),
        }
    }

    /// A links section with no links is hidden: no header or body, but the gap under it stays.
    pub fn hidden(&self) -> bool {
        matches!(&self.body, Body::Links(rows) if rows.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TaskPane {
    pub sections: Vec<Section>,
    /// How far the sections are scrolled up, in px; [`layout`] holds it inside the content.
    pub top: i32,
    pub hot: Option<(usize, usize)>,
    pub hot_header: Option<usize>,
    /// The stop holding the keyboard, drawn in a focus rectangle; `None` while the pane hasn't it.
    pub focus: Option<Stop>,
}

/// Where the keyboard rests in the pane: a section's header, or one of its enabled links.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Header(usize),
    Row(usize, usize),
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Layout {
    pub frame: Rect,
    pub back: Rect,
    /// What the look's background covers: the frame after the metrics' `lead` columns and above its `foot` rows.
    pub text_dx: i32,
    /// A line of text's pitch ([`TaskMetrics::line`]).
    pub line_h: i32,
    /// A link's icon edge: [`icon_px`] when a link wears an icon, else the 100% column.
    pub icon: i32,
    pub headers: Vec<Rect>,
    pub rows: Vec<Vec<Rect>>,
    /// What a click on each row takes: its icon and its text's widest line, not the blank row after them.
    pub targets: Vec<Vec<Rect>>,
    pub link_lines: Vec<Vec<Vec<Cut<'static>>>>,
    pub lines: Vec<Vec<(Cut<'static>, bool)>>,
    pub bodies: Vec<Rect>,
    pub content_h: i32,
    /// The scroll offset the rects were laid out at: [`TaskPane::top`] held inside `0..=max_top()`.
    pub top: i32,
    pub scrollbar: Option<Rect>,
    pub thumb_min: i32,
}

impl Layout {
    /// The furthest `top` scrolls: the last section's gap meets the frame's bottom.
    fn max_top(&self) -> i32 {
        (self.content_h - self.frame.height).max(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Header(usize),
    Row(usize, usize),
    ScrollUp,
    ScrollDown,
    Scrollbar,
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    Toggle(usize),
    Row(usize, usize),
}

const TITLE_DY: i32 = 2;

/// Where a section's text stops: [`TEXT_INSET`] in from its right border, matching the inset titles, icons and lines start at.
fn text_right(sect_x: i32, sect_w: i32) -> i32 {
    sect_x + sect_w - 1 - TEXT_INSET
}

/// A `Lines` body's text box inside a section `sect_w` wide: the symmetric inset [`text_right`] gives a link, with no icon to step past.
fn lines_width(sect_w: i32) -> i32 {
    (sect_w - 1 - 2 * TEXT_INSET).max(1)
}

/// A `Lines` body's text wrapped to `w` px, each output line keeping its bold flag; an empty line stays one empty line.
fn lines_of(
    text: &TextRenderer,
    lines: &[(String, bool)],
    w: i32,
    px: u32,
) -> Vec<(Cut<'static>, bool)> {
    let mut out = Vec::new();
    for (line, bold) in lines {
        if line.is_empty() {
            out.push((Cut::default(), *bold));
            continue;
        }
        for part in wrap_bold(text, line, w.max(1), px, *bold) {
            out.push((part, *bold));
        }
    }
    out
}

/// A link's icon edge at text `u` (logical px): 16 at 100%, grown with the text. Hosts load the
/// rows' icons at it.
pub fn icon_px(u: TextUnits) -> i32 {
    u.icon(ICON)
}

/// Every section's header, body and rows inside `r`, offset by `tp.top` held inside the content. When the sections need more room than `r` has, a scrollbar takes the pane's right edge and the layout is redone in what is left.
pub fn layout(tp: &TaskPane, text: &TextRenderer, px: u32, r: Rect, cm: &ControlMetrics) -> Layout {
    let links = tp.sections.iter().filter_map(|s| match &s.body {
        Body::Links(rows) => Some(rows),
        Body::Lines(_) => None,
    });
    let icon = if links.flatten().any(|r| r.icon.is_some()) {
        icon_px(cm.text)
    } else {
        ICON
    };
    let lay_at = |top, sb| lay_in(tp, text, px, r, sb, top, &cm.task, icon);
    let mut lay = lay_at(tp.top, None);
    if lay.content_h > r.height {
        let sb = Rect::new(r.right() - cm.scroll, r.y, cm.scroll, r.height);
        lay = lay_at(tp.top, Some(sb));
    }
    let top = tp.top.clamp(0, lay.max_top());
    if top != tp.top {
        lay = lay_at(top, lay.scrollbar);
    }
    lay.thumb_min = cm.thumb_min;
    lay
}

#[allow(clippy::too_many_arguments)]
fn lay_in(
    tp: &TaskPane,
    text: &TextRenderer,
    px: u32,
    r: Rect,
    sb: Option<Rect>,
    top: i32,
    tm: &TaskMetrics,
    icon: i32,
) -> Layout {
    let pane_w = r.width - sb.map_or(0, |s| s.width);
    let sect_w = (pane_w - tm.section_inset).max(1);
    let sect_x = r.x + tm.section_x;
    let text_x = sect_x + TEXT_INSET + icon + ICON_GAP + tm.text_dx;
    let text_w = (text_right(sect_x, sect_w) - text_x).max(1);
    let lead = tm.lead.min(r.width);
    let foot = tm.foot.min(r.height);
    let mut lay = Layout {
        frame: r,
        back: Rect::new(r.x + lead, r.y, r.width - lead, r.height - foot),
        text_dx: tm.text_dx,
        line_h: tm.line,
        icon,
        top,
        scrollbar: sb,
        ..Default::default()
    };
    let mut y = r.y + tm.top - top;
    for s in &tp.sections {
        if s.hidden() {
            lay.headers.push(Rect::new(sect_x, y, sect_w, 0));
            lay.bodies.push(Rect::new(sect_x, y, sect_w, 0));
            lay.rows.push(Vec::new());
            lay.targets.push(Vec::new());
            lay.link_lines.push(Vec::new());
            lay.lines.push(Vec::new());
            y += GAP;
            continue;
        }
        lay.headers.push(Rect::new(sect_x, y, sect_w, tm.header));
        y += tm.header;
        if !s.open {
            lay.bodies.push(Rect::new(sect_x, y, sect_w, 0));
            lay.rows.push(Vec::new());
            lay.targets.push(Vec::new());
            lay.link_lines.push(Vec::new());
            lay.lines.push(Vec::new());
            y += GAP;
            continue;
        }
        let mut rows = Vec::new();
        let mut targets = Vec::new();
        let mut row_lines = Vec::new();
        let mut body_lines = Vec::new();
        let body_h = match &s.body {
            Body::Links(links) => {
                let mut ry = y + BODY_TOP_PAD;
                for row in links {
                    let wrapped = wrap(text, &row.text, text_w, px);
                    let h = (wrapped.len().max(1) as i32 * tm.line).max(icon) + ROW_PAD;
                    let row_r = Rect::new(sect_x + TEXT_INSET, ry, sect_w - TEXT_INSET, h);
                    let ink = (wrapped.iter())
                        .map(|l| text.pinned(l.lang).measure(&l.text, false, px))
                        .max();
                    let reach = text_x - row_r.x + ink.unwrap_or(0);
                    targets.push(Rect::new(row_r.x, ry, reach.min(row_r.width), h));
                    rows.push(row_r);
                    row_lines.push(wrapped);
                    ry += h;
                }
                ry - y + LINKS_BOTTOM_PAD + 1
            }
            Body::Lines(lines) => {
                body_lines = lines_of(text, lines, lines_width(sect_w), px);
                let text_h: i32 = body_lines
                    .iter()
                    .map(|(l, _)| line_h(&l.text, tm.line))
                    .sum();
                BODY_TOP_PAD + text_h + LINES_BOTTOM_PAD + 1
            }
        };
        lay.bodies.push(Rect::new(sect_x, y, sect_w, body_h));
        lay.rows.push(rows);
        lay.targets.push(targets);
        lay.link_lines.push(row_lines);
        lay.lines.push(body_lines);
        y += body_h + GAP;
    }
    lay.content_h = y + top - r.y;
    lay
}

pub fn hit(tp: &TaskPane, lay: &Layout, x: i32, y: i32) -> Hit {
    if let Some(sb) = lay.scrollbar
        && sb.contains(x, y)
    {
        let view = lay.frame.height.max(1) as usize;
        let parts = scrollbar_parts(
            sb,
            1,
            lay.top as usize,
            view,
            lay.content_h.max(0) as usize,
            false,
            lay.thumb_min,
        );
        return if parts.back.contains(x, y) {
            Hit::ScrollUp
        } else if parts.forward.contains(x, y) {
            Hit::ScrollDown
        } else {
            Hit::Scrollbar
        };
    }
    for (i, h) in lay.headers.iter().enumerate() {
        if h.contains(x, y) {
            return Hit::Header(i);
        }
    }
    for (i, targets) in lay.targets.iter().enumerate() {
        if !tp.sections.get(i).is_some_and(|s| s.open) {
            continue;
        }
        for (j, target) in targets.iter().enumerate() {
            if target.contains(x, y) {
                return Hit::Row(i, j);
            }
        }
    }
    Hit::Nothing
}

impl TaskPane {
    /// Every stop in Tab order: each shown section's header, then its enabled links while it is open.
    pub fn stops(&self) -> Vec<Stop> {
        let mut out = Vec::new();
        for (i, s) in self.sections.iter().enumerate() {
            if s.hidden() {
                continue;
            }
            out.push(Stop::Header(i));
            if let (true, Body::Links(rows)) = (s.open, &s.body) {
                let live = rows.iter().enumerate().filter(|(_, r)| r.enabled);
                out.extend(live.map(|(j, _)| Stop::Row(i, j)));
            }
        }
        out
    }

    /// Moves the keyboard one stop on, or back; from no stop it takes the first, or the last.
    /// Past either end it lets go of the keyboard and gives false.
    pub fn step(&mut self, back: bool) -> bool {
        let stops = self.stops();
        let at = self.focus.and_then(|f| stops.iter().position(|s| *s == f));
        let next = match (at, back) {
            (None, false) => Some(0),
            (None, true) => stops.len().checked_sub(1),
            (Some(i), false) => Some(i + 1),
            (Some(i), true) => i.checked_sub(1),
        };
        self.focus = next.and_then(|i| stops.get(i)).copied();
        self.focus.is_some()
    }

    /// Call after the sections change: a held link that went or greyed passes the keyboard to its
    /// section's header, and a stop in a hidden section lets go.
    pub fn settle_focus(&mut self) {
        let stops = self.stops();
        self.focus = self.focus.and_then(|f| match f {
            _ if stops.contains(&f) => Some(f),
            Stop::Row(i, _) => Some(Stop::Header(i)).filter(|h| stops.contains(h)),
            Stop::Header(_) => None,
        });
    }

    /// Enter or Space on the stop held: a header opens or closes its section, a link reports
    /// itself, as a click on them does.
    pub fn activate(&mut self) -> Event {
        match self.focus {
            Some(Stop::Header(i)) => self.press(Hit::Header(i)),
            Some(Stop::Row(i, j)) => self.press(Hit::Row(i, j)),
            None => Event::None,
        }
    }

    /// Tab, Shift+Tab (`shift`, or ISO Left Tab) and F6 in a window whose pane trades the keyboard
    /// with one other part: Tab walks the stops and lets go past either end, F6 takes the first
    /// stop or lets go. False for any other key.
    pub fn tab_key(&mut self, sym: u32, shift: bool) -> bool {
        use crate::textedit::keysym;
        match sym {
            keysym::TAB | keysym::ISO_LEFT_TAB => {
                self.step(shift || sym == keysym::ISO_LEFT_TAB);
            }
            keysym::F6 => {
                if self.focus.take().is_none() {
                    self.step(false);
                }
            }
            _ => return false,
        }
        true
    }

    /// A key while the pane holds the keyboard: Up and Down walk its stops, held at the ends, and
    /// Enter and Space act on the stop held. `None` for any other key.
    pub fn key(&mut self, sym: u32) -> Option<Event> {
        use crate::textedit::keysym;
        match sym {
            keysym::RETURN | keysym::KP_ENTER | keysym::SPACE => Some(self.activate()),
            keysym::UP | keysym::KP_UP | keysym::DOWN | keysym::KP_DOWN => {
                let back = matches!(sym, keysym::UP | keysym::KP_UP);
                if !self.step(back) {
                    self.step(!back);
                }
                Some(Event::Redraw)
            }
            _ => None,
        }
    }

    /// Scrolls `top` so the stop held sits inside `lay`'s frame; the host lays out again after.
    pub fn reveal(&mut self, lay: &Layout) {
        let Some(r) = self.focus.and_then(|f| stop_rect(lay, f)) else {
            return;
        };
        if r.y < lay.frame.y {
            self.scroll(r.y - lay.frame.y, lay);
        } else if r.bottom() > lay.frame.bottom() {
            self.scroll(
                (r.bottom() - lay.frame.bottom()).min(r.y - lay.frame.y),
                lay,
            );
        }
    }

    /// Scrolls `dy` px down (up when negative) from where `lay` shows the pane, held inside its
    /// content; gives whether the pane moved. The host lays out again after.
    pub fn scroll(&mut self, dy: i32, lay: &Layout) -> bool {
        let top = lay.top.saturating_add(dy).clamp(0, lay.max_top());
        let moved = top != lay.top;
        self.top = top;
        moved
    }

    /// Act on a click on `lay`: a header collapses or expands its section, an enabled link reports itself, an arrow scrolls.
    pub fn click(&mut self, hit: Hit, lay: &Layout) -> Event {
        let dy = match hit {
            Hit::ScrollUp => -SCROLL_STEP,
            Hit::ScrollDown => SCROLL_STEP,
            _ => return self.press(hit),
        };
        if self.scroll(dy, lay) {
            Event::Redraw
        } else {
            Event::None
        }
    }

    /// A header or link pressed, by click or key.
    fn press(&mut self, hit: Hit) -> Event {
        match hit {
            Hit::Header(i) => {
                if let Some(s) = self.sections.get_mut(i) {
                    s.open = !s.open;
                    self.settle_focus();
                    return Event::Toggle(i);
                }
                Event::None
            }
            Hit::Row(i, j) => match &self.sections.get(i).map(|s| &s.body) {
                Some(Body::Links(rows)) if rows.get(j).is_some_and(|r| r.enabled) => {
                    Event::Row(i, j)
                }
                _ => Event::None,
            },
            _ => Event::None,
        }
    }
}

/// The rect a stop's focus rectangle and node take: the header band, or the link's row.
fn stop_rect(lay: &Layout, stop: Stop) -> Option<Rect> {
    match stop {
        Stop::Header(i) => lay.headers.get(i).copied(),
        Stop::Row(i, j) => lay.rows.get(i).and_then(|r| r.get(j)).copied(),
    }
}

/// The pane: background, each section's title band and body, links and lines, and the scrollbar when it overflows.
pub fn draw(c: &mut Canvas, text: &TextRenderer, p: &Paint, tp: &TaskPane, lay: &Layout, px: u32) {
    let Paint { cs, s, .. } = *p;
    c.fill_rect(lay.frame.scaled(s), cs.window);
    look::draw_back(c, p, lay.back.scaled(s));
    for (i, sect) in tp.sections.iter().enumerate() {
        let (Some(&head), Some(&body)) = (lay.headers.get(i), lay.bodies.get(i)) else {
            continue;
        };
        if sect.hidden() {
            continue;
        }
        let hr = head.scaled(s);
        let title = Rect::new(
            hr.x + TEXT_INSET * s,
            hr.y + TITLE_DY * s,
            (head.width - TEXT_INSET - TITLE_RIGHT).max(0) * s,
            hr.height,
        );
        let ptr = if tp.hot_header == Some(i) {
            Interaction::Hot
        } else {
            Interaction::Idle
        };
        look::draw_header(c, text, p, hr, title, &sect.title, sect.open, ptr, px);
        if !sect.open || body.height == 0 {
            continue;
        }
        look::draw_body(c, p, body.scaled(s));
        match &sect.body {
            Body::Links(links) => {
                for (j, row) in links.iter().enumerate() {
                    let (Some(&rr), Some(wrapped)) = (
                        lay.rows.get(i).and_then(|r| r.get(j)),
                        lay.link_lines.get(i).and_then(|l| l.get(j)),
                    ) else {
                        continue;
                    };
                    if row.shield {
                        use crate::art::shield;
                        let slot = lay.icon * s;
                        let (w, h) = (shield::W * s, shield::H * s);
                        let at = (rr.x * s + (slot - w) / 2, rr.y * s + (slot - h) / 2);
                        c.blit_over(at.0, at.1, &shield::draw(row.enabled, s));
                    } else if let Some(icon) = &row.icon {
                        let slot = lay.icon * s;
                        let (w, h) = (icon.width as i32, icon.height as i32);
                        let at = (rr.x * s + (slot - w) / 2, rr.y * s + (slot - h) / 2);
                        let ink = look::link_ink(p, row.enabled, false);
                        let icon = crate::icon::on_canvas(icon, c, at, ink, s);
                        c.blit_over(at.0, at.1, &icon);
                    }
                    let tx = rr.x + lay.icon + ICON_GAP + lay.text_dx;
                    let tw = (text_right(body.x, body.width) - tx).max(1);
                    let hot = row.enabled && tp.hot == Some((i, j));
                    let ink = look::link_ink(p, row.enabled, hot);
                    let mut ly = rr.y;
                    for line in wrapped {
                        let lr = Rect::new(tx * s, ly * s, tw * s, lay.line_h * s);
                        let ink_r = text.line_box(lr, false, px);
                        text.pinned(line.lang).draw_tall(
                            c,
                            ink_r,
                            body.scaled(s),
                            &line.text,
                            false,
                            ink,
                            Align::Left,
                            px,
                        );
                        if hot {
                            let w = text.pinned(line.lang).measure(&line.text, false, px);
                            c.fill_rect(Rect::new(lr.x, lr.bottom() - s, w, s), ink);
                        }
                        ly += lay.line_h;
                    }
                }
            }
            Body::Lines(_) => {
                let tx = body.x + TEXT_INSET + lay.text_dx;
                let tw = (text_right(body.x, body.width) - tx).max(1);
                let mut ly = body.y + BODY_TOP_PAD;
                for (line, bold) in lay.lines.get(i).into_iter().flatten() {
                    let lr = Rect::new(tx * s, ly * s, tw * s, lay.line_h * s);
                    let lr = text.line_box(lr, *bold, px);
                    text.pinned(line.lang).draw_tall(
                        c,
                        lr,
                        body.scaled(s),
                        &line.text,
                        *bold,
                        cs.window_text,
                        Align::Left,
                        px,
                    );
                    ly += line_h(&line.text, lay.line_h);
                }
            }
        }
    }
    if let Some(r) = tp.focus.and_then(|f| stop_rect(lay, f)) {
        let ring = r.intersect(&lay.back);
        if !ring.is_empty() {
            crate::look::widgets::draw_focus_ring(c, p, ring.scaled(s), cs.window_text);
        }
    }
    if let Some(sb) = lay.scrollbar {
        let view = lay.frame.height.max(1) as usize;
        draw_scrollbar(
            c,
            p,
            sb.scaled(s),
            lay.top as usize,
            view,
            lay.content_h.max(0) as usize,
            None,
        );
    }
}

/// The strip `gap` between the pane and the host's view, in pane coordinates: the window colour, with the look's pane background carried through over the pane's rows so a gradient runs on unbroken.
pub fn draw_gap(c: &mut Canvas, p: &Paint, lay: &Layout, gap: Rect) {
    let s = p.s;
    c.fill_rect(gap.scaled(s), p.cs.window);
    let back = Rect::new(gap.x, lay.back.y, gap.width, lay.back.height);
    look::draw_back(c, p, back.intersect(&gap).scaled(s));
}

/// The task pane's `access` part: each section a group named by its title, holding its links or lines while open.
/// The pane's nodes under `parent`; gives the node of the stop holding the keyboard, if one does.
pub fn access(tp: &TaskPane, lay: &Layout, tree: &mut Tree, parent: NodeId) -> Option<NodeId> {
    let pane = tree.push(parent, "tasks", access::node(Role::Pane, lay.frame));
    let mut focus = None;
    for (k, s) in tp.sections.iter().enumerate() {
        if s.hidden() {
            continue;
        }
        let head = lay.headers.get(k).copied().unwrap_or_default();
        let body = lay.bodies.get(k).copied().unwrap_or_default();
        let mut g = access::named(Role::Group, head.union(&body), &s.title);
        g.set_expanded(s.open);
        let g = tree.push(pane, k, g);
        if tp.focus == Some(Stop::Header(k)) {
            focus = Some(g);
        }
        if !s.open {
            continue;
        }
        match &s.body {
            Body::Links(rows) => {
                for (i, row) in rows.iter().enumerate() {
                    let r = lay
                        .targets
                        .get(k)
                        .and_then(|rs| rs.get(i))
                        .copied()
                        .unwrap_or_default();
                    let mut n = access::titled(Role::Link, r, &row.text);
                    access::focusable(&mut n, row.enabled);
                    if row.shield {
                        n.set_description(tr!("shield-button-description"));
                    }
                    let id = tree.push(g, i, n);
                    if tp.focus == Some(Stop::Row(k, i)) {
                        focus = Some(id);
                    }
                }
            }
            Body::Lines(_) => {
                let lines = lay.lines.get(k).map(Vec::as_slice).unwrap_or_default();
                let text: Vec<&str> = lines.iter().map(|(l, _)| &*l.text).collect();
                tree.push(g, "lines", access::static_text(body, &text.join(" "), true));
            }
        }
    }
    focus
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::classic_paint;
    use crate::theme::{Color, FontConfig, Theme};

    const CHEVRON_RIGHT: i32 = 18;
    const CHEVRON_Y_OPEN: i32 = 7;
    const CHEVRON_Y_SHUT: i32 = 8;

    const PANE: Rect = Rect::new(0, 82, 200, 500);
    const HEADER0_Y: i32 = 95;
    const BODY0_Y: i32 = 118;
    const BODY0_BORDER: i32 = 204;
    const HEADER1_Y: i32 = 220;
    const ROW_TOPS: [i32; 3] = [128, 148, 178];
    const SECTION_L: i32 = 12;
    const SECTION_R: i32 = 197;
    const ICON_X: i32 = 25;
    const LINK_INK_X: i32 = 48;
    const DETAILS_H: i32 = 47;

    fn icon(colour: Color) -> Canvas {
        let mut i = Canvas::new(16, 16);
        i.fill_rect(i.bounds(), colour);
        i
    }

    fn pane() -> TaskPane {
        TaskPane {
            sections: vec![
                Section::links(
                    "File and Folder Tasks",
                    vec![
                        Row::new("Make a new folder", Some(icon(Color::rgb(255, 255, 153)))),
                        Row::new(
                            "Publish this folder to the Web",
                            Some(icon(Color::rgb(0, 128, 0))),
                        ),
                        Row::new("Share this folder", Some(icon(Color::rgb(255, 204, 0)))),
                    ],
                ),
                Section::links(
                    "Other Places",
                    vec![
                        Row::new("Desktop", Some(icon(Color::rgb(0, 96, 192)))),
                        Row::new("Public", Some(icon(Color::rgb(255, 255, 153)))),
                        Row::new("My Computer", Some(icon(Color::rgb(128, 160, 192)))),
                        Row::new("My Network Places", Some(icon(Color::rgb(0, 128, 128)))),
                    ],
                ),
                Section::lines(
                    "Details",
                    vec![
                        ("My Documents".into(), true),
                        ("System Folder".into(), false),
                    ],
                ),
            ],
            ..Default::default()
        }
    }

    fn renderer() -> (Theme, TextRenderer) {
        (Theme::default(), TextRenderer::load(&FontConfig::default()))
    }

    #[test]
    fn sections_stack_with_their_gaps() {
        let (theme, text) = renderer();
        let tp = pane();
        let lay = layout(
            &tp,
            &text,
            theme.fonts.size_px,
            PANE,
            &ControlMetrics::CLASSIC,
        );
        assert_eq!(lay.headers[0], Rect::new(SECTION_L, HEADER0_Y, 186, 23));
        assert_eq!(lay.headers[0].right() - 1, SECTION_R);
        assert_eq!(lay.headers[0].y, PANE.y + TaskMetrics::CLASSIC.top);
        assert_eq!(lay.bodies[0].y, BODY0_Y);
        assert_eq!(lay.bodies[0].bottom() - 1, BODY0_BORDER);
        assert_eq!(lay.headers[1].y, HEADER1_Y);
        assert_eq!(lay.bodies[2].height, DETAILS_H);
        assert!(lay.scrollbar.is_none());
    }

    /// At 150% and 200% a title band grows with the text. Classic's chevrons and Blue's fold
    /// button move down half the growth, staying centred; Blue's band keeps its top rows.
    #[test]
    fn a_grown_title_band_keeps_its_chevrons_and_button_centred() {
        let (_, text) = renderer();
        for (pct, px) in [(150, 17), (200, 22)] {
            let u = crate::theme::TextUnits::new(px, 11);
            let theme = Theme::default();
            let cm = ControlMetrics::CLASSIC.grown(u);
            let lay = layout(&pane(), &text, px, PANE, &cm);
            let band = u.len(TaskMetrics::CLASSIC.header);
            assert_eq!(lay.headers[0].height, band, "{pct}%");
            assert_eq!(lay.bodies[0].y, HEADER0_Y + band, "{pct}%");
            let mut c = Canvas::new(200, 600);
            draw(
                &mut c,
                &text,
                &classic_paint(&theme.colors, 1),
                &pane(),
                &lay,
                px,
            );
            let h = lay.headers[0];
            let ink = theme.colors.button_text.argb();
            let x = h.right() - CHEVRON_RIGHT + 3;
            let rows: Vec<i32> = (h.y..h.bottom()).filter(|&y| c.get(x, y) == ink).collect();
            let top = h.y + CHEVRON_Y_OPEN + (band - TaskMetrics::CLASSIC.header) / 2;
            assert_eq!(rows.first(), Some(&top), "{pct}%: the open chevron's tip");

            let blue = crate::interfaces::blue_theme(crate::blue::Variant::Blue);
            let native = blue.look.controls_at_100().task.header;
            let grown = blue.look.controls_at_100().grown(u);
            let band = grown.task.header;
            assert_eq!(band, u.len(native), "{pct}%");
            let r = Rect::new(0, 0, 186, native);
            let mut one = Canvas::new(186, native as u32);
            draw_band(&mut one, &text, &blue, r, px);
            let mut big = Canvas::new(186, band as u32);
            draw_band(&mut big, &text, &blue, Rect::new(0, 0, 186, band), px);
            let mark = crate::blue::Variant::Blue
                .scheme()
                .task_collapse
                .normal
                .mark
                .unwrap()
                .argb();
            let marks = |c: &Canvas, h: i32| -> Vec<(i32, i32)> {
                (0..h)
                    .flat_map(|y| (186 - 24..186).map(move |x| (x, y)))
                    .filter(|&(x, y)| c.get(x, y) == mark)
                    .collect()
            };
            let down = (band - native) / 2;
            let moved: Vec<(i32, i32)> = marks(&one, native)
                .into_iter()
                .map(|(x, y)| (x, y + down))
                .collect();
            assert!(!moved.is_empty(), "{pct}%: the chevrons show");
            assert_eq!(
                marks(&big, band),
                moved,
                "{pct}%: the chevrons move down half the growth"
            );
            for y in 0..native - 2 {
                assert_eq!(big.get(100, y), one.get(100, y), "{pct}%: the band at {y}");
            }
            let fill = big.get(100, native - 2);
            assert_eq!(
                big.get(100, band - 2),
                fill,
                "{pct}%: the stretched fill row"
            );
            assert_eq!(
                big.get(100, band - 1),
                one.get(100, native - 1),
                "{pct}%: the last row"
            );
        }
    }

    fn draw_band(c: &mut Canvas, text: &TextRenderer, theme: &Theme, r: Rect, px: u32) {
        let title = Rect::new(r.x + 13, r.y + 2, 0, r.height);
        look::draw_header(
            c,
            text,
            &theme.paint(),
            r,
            title,
            "",
            true,
            Interaction::Idle,
            px,
        );
    }

    #[test]
    fn blues_background_stops_a_row_short_of_the_bottom() {
        let (_, text) = renderer();
        let theme = crate::interfaces::blue_theme(crate::blue::Variant::Blue);
        let px = theme.fonts.size_px;
        let r = Rect::new(0, 86, 200, 457);
        let lay = layout(&pane(), &text, px, r, &theme.look.controls_at_100());
        assert_eq!(lay.back, Rect::new(1, 86, 199, 456));
        let mut c = Canvas::new(200, 543);
        draw(&mut c, &text, &theme.paint(), &pane(), &lay, px);
        let window = theme.colors.window.argb();
        assert_eq!(c.get(100, 542), window, "the last row");
        assert_ne!(c.get(100, 541), window, "the background above it");
    }

    #[test]
    fn a_long_details_line_wraps_and_grows_its_body() {
        crate::pins::fonts();
        let (theme, text) = renderer();
        let px = theme.fonts.size_px;
        let mut tp = pane();
        tp.sections[2] = Section::lines(
            "Details",
            vec![
                ("My Documents".into(), true),
                ("System Folder".into(), false),
                (String::new(), false),
                (
                    "Date Modified: Yesterday, September 13, 2026, 8:25 PM".into(),
                    false,
                ),
            ],
        );
        let lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        let sect_w = lay.bodies[2].width;
        let wrapped = &lay.lines[2];
        assert_eq!(wrapped.len(), 5);
        assert_eq!((&*wrapped[0].0.text, wrapped[0].1), ("My Documents", true));
        assert_eq!(
            (&*wrapped[2].0.text, wrapped[2].1),
            ("", false),
            "the gap stays one line"
        );
        assert!(wrapped[3].0.text.starts_with("Date Modified: "));
        assert!(!wrapped[4].0.text.is_empty());
        // A bold line wraps against the bold width: laid out regular it would fit on one line and then overrun the box when drawn.
        let long = "a very long file name that must wrap in the pane.txt";
        let bold = lines_of(&text, &[(long.into(), true)], lines_width(sect_w), px);
        assert!(bold.len() > 1, "{bold:?}");
        for (line, _) in &bold {
            assert!(
                text.pinned(line.lang).measure(&line.text, true, px) <= lines_width(sect_w),
                "{line:?} overruns the pane"
            );
        }
        assert_eq!(
            bold.iter()
                .map(|(l, _)| &*l.text)
                .collect::<Vec<_>>()
                .join(" "),
            long,
            "no word is lost"
        );
        assert_eq!(
            lay.bodies[2].height,
            BODY_TOP_PAD + 4 * TaskMetrics::CLASSIC.line + GROUP_GAP + LINES_BOTTOM_PAD + 1
        );
    }

    #[test]
    fn a_wrapped_link_row_is_thirty_tall_and_pushes_the_next_one_down() {
        crate::pins::fonts();
        let (theme, text) = renderer();
        let tp = pane();
        let lay = layout(
            &tp,
            &text,
            theme.fonts.size_px,
            PANE,
            &ControlMetrics::CLASSIC,
        );
        let rows = &lay.rows[0];
        assert_eq!(rows.iter().map(|r| r.y).collect::<Vec<_>>(), ROW_TOPS);
        assert_eq!(rows[0].height, ROW_H);
        assert_eq!(rows[1].height, 30);
        assert_eq!(rows[2].height, ROW_H);
        assert_eq!(rows[0].x, ICON_X);
        let two = &lay.rows[1];
        assert_eq!(two.len(), 4);
        assert!(two.windows(2).all(|w| w[1].y - w[0].y == ROW_H));
        let text_w =
            text_right(lay.bodies[0].x, lay.bodies[0].width) - (rows[1].x + ICON + ICON_GAP);
        assert_eq!(text_w, 137);
        assert_eq!(
            lay.link_lines[0][1],
            vec!["Publish this folder to the", "Web"]
        );
    }

    #[test]
    fn collapsing_a_section_drops_its_body_and_lifts_the_rest() {
        let (theme, text) = renderer();
        let mut tp = pane();
        let px = theme.fonts.size_px;
        let open = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        tp.sections[0].open = false;
        let shut = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        assert_eq!(shut.bodies[0].height, 0);
        assert!(shut.rows[0].is_empty());
        assert_eq!(shut.headers[0], open.headers[0]);
        assert_eq!(shut.headers[1].y, open.headers[0].bottom() + GAP);
        assert_eq!(shut.content_h, open.content_h - open.bodies[0].height);
    }

    #[test]
    fn an_empty_details_line_is_a_five_pixel_gap() {
        crate::pins::fonts();
        let (theme, text) = renderer();
        let px = theme.fonts.size_px;
        let mut tp = pane();
        let gap = (String::new(), false);
        tp.sections[2] = Section::lines(
            "Details",
            vec![
                gap.clone(),
                ("New Rich Text Document".into(), true),
                ("Rich Text Document".into(), false),
                gap.clone(),
                (
                    "Date Modified: Monday, September 14, 2026, 3:43 PM".into(),
                    false,
                ),
                gap,
                ("Size: 4.00 KB".into(), false),
            ],
        );
        let lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        assert_eq!(lay.lines[2].len(), 8, "the date wraps once");
        assert_eq!(lay.bodies[2].height, 101);
        crate::pins::fonts();
        let cs = &theme.colors;
        let mut c = Canvas::new(200, 700);
        draw(&mut c, &text, &classic_paint(cs, 1), &tp, &lay, px);
        let body = lay.bodies[2];
        let white = cs.window.argb();
        let ink = |y: i32| (body.x + 2..body.right() - 2).any(|x| c.get(x, y) != white);
        let size_top = body.y + 77;
        assert!(ink(size_top + 10), "the size's baseline row");
        assert!(!ink(size_top + 11), "nothing hangs below it");
        assert!(!ink(size_top - 1), "the gap above it is white");
    }

    #[test]
    fn a_links_section_without_links_leaves_only_its_gap() {
        let (theme, text) = renderer();
        let px = theme.fonts.size_px;
        let mut tp = pane();
        tp.sections[0] = Section::links("File and Folder Tasks", Vec::new());
        let lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        assert_eq!(lay.headers[1].y, PANE.y + 28);
        assert_eq!(lay.headers[0].height, 0);
        assert_eq!(lay.bodies[0].height, 0);
        assert_eq!(hit(&tp, &lay, 100, HEADER0_Y + 5), Hit::Nothing);

        let cs = &theme.colors;
        let mut c = Canvas::new(200, 600);
        draw(&mut c, &text, &classic_paint(cs, 1), &tp, &lay, px);
        let white = cs.window.argb();
        for y in PANE.y..PANE.y + 28 {
            assert_eq!(c.get(SECTION_L, y), white, "white at y {y}");
        }
        assert_eq!(c.get(SECTION_L, PANE.y + 28), cs.button_face.argb());

        let mut tree = Tree::window("Recycle Bin", (200, 600));
        access(&tp, &lay, &mut tree, crate::access::ROOT);
        let groups: Vec<&str> = tree
            .nodes()
            .filter(|(_, n)| n.role() == Role::Group)
            .filter_map(|(_, n)| n.label())
            .collect();
        assert_eq!(groups, ["Other Places", "Details"]);
    }

    #[test]
    fn a_link_node_is_its_hit_box() {
        let (theme, text) = renderer();
        let px = theme.fonts.size_px;
        let mut tp = pane();
        tp.sections[0].open = true;
        let lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        let mut tree = Tree::window("Folder", (200, 600));
        access(&tp, &lay, &mut tree, crate::access::ROOT);
        let links: Vec<_> = tree
            .nodes()
            .filter(|(_, n)| n.role() == Role::Link)
            .filter_map(|(_, n)| n.bounds())
            .collect();
        assert!(!links.is_empty());
        let targets = lay.targets.iter().flatten();
        for (b, t) in links.iter().zip(targets) {
            assert_eq!(
                *b,
                crate::access::bounds(*t),
                "the node is the link's hit box"
            );
            let (x, y) = (((b.x0 + b.x1) / 2.0) as i32, ((b.y0 + b.y1) / 2.0) as i32);
            assert!(
                matches!(hit(&tp, &lay, x, y), Hit::Row(..)),
                "the node's centre ({x}, {y}) runs the link"
            );
        }
    }

    #[test]
    fn tab_and_f6_trade_the_keyboard_and_the_arrows_stay_inside() {
        use crate::textedit::keysym;
        let mut tp = pane();
        let last = tp.stops().last().copied();
        assert!(tp.tab_key(keysym::ISO_LEFT_TAB, false));
        assert_eq!(tp.focus, last, "Shift+Tab from outside takes the last stop");
        assert!(tp.tab_key(keysym::TAB, false));
        assert_eq!(tp.focus, None, "Tab past the last stop lets go");
        assert!(tp.tab_key(keysym::F6, false));
        assert_eq!(tp.focus, Some(Stop::Header(0)));
        assert_eq!(tp.key(keysym::UP), Some(Event::Redraw));
        assert_eq!(
            tp.focus,
            Some(Stop::Header(0)),
            "Up holds at the first stop"
        );
        assert_eq!(tp.key(keysym::DOWN), Some(Event::Redraw));
        assert_eq!(tp.focus, Some(Stop::Row(0, 0)));
        assert_eq!(tp.key(keysym::RETURN), Some(Event::Row(0, 0)));
        assert_eq!(tp.key(keysym::F2), None);
        assert!(tp.tab_key(keysym::F6, false));
        assert_eq!(tp.focus, None, "F6 lets go from any stop");
        assert!(!tp.tab_key(keysym::DOWN, false));
    }

    #[test]
    fn a_held_link_that_greys_passes_the_keyboard_to_its_header() {
        let mut tp = pane();
        tp.focus = Some(Stop::Row(0, 1));
        tp.settle_focus();
        assert_eq!(tp.focus, Some(Stop::Row(0, 1)), "a live link stays held");
        if let Body::Links(rows) = &mut tp.sections[0].body {
            rows[1].enabled = false;
        }
        tp.settle_focus();
        assert_eq!(tp.focus, Some(Stop::Header(0)));
        tp.sections[0].body = Body::Links(Vec::new());
        tp.settle_focus();
        assert_eq!(tp.focus, None, "a hidden section lets go");
    }

    #[test]
    fn a_section_folded_by_click_passes_its_held_link_to_its_header() {
        let (theme, text) = renderer();
        let mut tp = pane();
        tp.focus = Some(Stop::Row(0, 0));
        let lay = layout(
            &tp,
            &text,
            theme.fonts.size_px,
            PANE,
            &ControlMetrics::CLASSIC,
        );
        assert_eq!(tp.click(Hit::Header(0), &lay), Event::Toggle(0));
        assert_eq!(tp.focus, Some(Stop::Header(0)));
        assert_eq!(
            tp.activate(),
            Event::Toggle(0),
            "Enter opens the section, it runs no hidden link"
        );
    }

    #[test]
    fn tab_walks_headers_and_live_links_and_lets_go_past_the_ends() {
        let (theme, text) = renderer();
        let mut tp = pane();
        if let Body::Links(rows) = &mut tp.sections[0].body {
            rows[1].enabled = false;
        }
        let stops = tp.stops();
        assert_eq!(
            stops[..3],
            [Stop::Header(0), Stop::Row(0, 0), Stop::Row(0, 2)]
        );
        assert!(tp.step(false));
        assert_eq!(tp.focus, Some(Stop::Header(0)));
        assert_eq!(tp.activate(), Event::Toggle(0));
        assert!(tp.step(false));
        assert_eq!(
            tp.focus,
            Some(Stop::Header(1)),
            "a closed section's links are skipped"
        );
        assert!(tp.step(true));
        assert!(!tp.step(true), "Shift+Tab past the first stop lets go");
        assert_eq!(tp.focus, None);
        assert!(tp.step(true));
        assert_eq!(tp.focus, stops.last().copied());

        tp.sections[0].open = true;
        tp.focus = Some(Stop::Row(0, 2));
        assert_eq!(tp.activate(), Event::Row(0, 2));
        let px = theme.fonts.size_px;
        let lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        let mut tree = Tree::window("Folder", (200, 600));
        let id = access(&tp, &lay, &mut tree, crate::access::ROOT).expect("the focused link");
        assert_eq!(
            tree.get(id).and_then(|n| n.label()),
            Some(link_text(&tp, 0, 2))
        );
    }

    /// The focused stop wears the dotted focus rectangle on its row's edge, in every interface;
    /// Tab scrolls a stop below the pane into view.
    #[test]
    fn the_focused_link_wears_a_focus_rectangle_and_is_scrolled_to() {
        use crate::interface::Interface;
        use crate::interfaces::theme_for;
        crate::pins::fonts();
        let (_, text) = renderer();
        let mut tp = pane();
        let mut pins = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = theme_for(i);
            let px = theme.fonts.size_px;
            let lay = layout(&tp, &text, px, PANE, &theme.look.controls_at_100());
            let draw_at = |tp: &TaskPane| {
                let mut c = Canvas::new(200, 600);
                draw(&mut c, &text, &theme.paint(), tp, &lay, px);
                c
            };
            tp.focus = None;
            let plain = draw_at(&tp);
            tp.focus = Some(Stop::Row(0, 0));
            let ringed = draw_at(&tp);
            let r = lay.rows[0][0];
            assert_ne!(
                ringed.get(r.x, r.y),
                plain.get(r.x, r.y),
                "{i:?}: the ring's corner"
            );
            assert_eq!(
                ringed.get(r.x + 3, r.y + 3),
                plain.get(r.x + 3, r.y + 3),
                "{i:?}: inside the ring"
            );
            pins.push((format!("{i:?}").to_lowercase(), crate::pins::fnv(&ringed)));
        }
        crate::pins::check("taskpane_focus", &pins);

        let px = renderer().0.fonts.size_px;
        let short = Rect::new(PANE.x, PANE.y, PANE.width, 120);
        let lay = layout(&tp, &text, px, short, &ControlMetrics::CLASSIC);
        tp.focus = tp.stops().last().copied();
        tp.reveal(&lay);
        let lay = layout(&tp, &text, px, short, &ControlMetrics::CLASSIC);
        let last = stop_rect(&lay, tp.focus.unwrap()).unwrap();
        assert!(
            last.bottom() <= short.bottom() && last.y >= short.y,
            "{last:?}"
        );
    }

    /// Draws a pane of links with icons in each look at 100-200% text, scale 1 and 2: the icon
    /// column grows with the text, each icon stands whole in its row, the label keeps its gap past
    /// it, and no line's ink is cut. Hashes each pane at 200%.
    #[test]
    fn link_icons_grow_with_the_text_and_labels_clear_them() {
        use crate::interface::Interface;
        crate::pins::fonts();
        const INK: u32 = 0xFF12_3456;
        let labels = [
            "Make a new folder",
            "Publish this folder to the Web",
            "Desktop",
        ];
        let (mut sizes, mut cut, mut hashes) = (Vec::new(), Vec::new(), Vec::new());
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 125, 150, 175, 200] {
                let base = crate::interfaces::theme_for(i).with_text_size(pct);
                let text = TextRenderer::load(&base.fonts);
                let (px, cm) = (base.fonts.size_px, base.controls());
                let icon = icon_px(base.text);
                sizes.push((pct, icon));
                for s in [1, 2] {
                    let mut ic = Canvas::new((icon * s) as u32, (icon * s) as u32);
                    ic.pixels.fill(INK);
                    let tp = TaskPane {
                        sections: vec![Section::links(
                            "File and Folder Tasks",
                            (labels.iter())
                                .map(|&l| Row::new(l, Some(ic.clone())))
                                .collect(),
                        )],
                        ..Default::default()
                    };
                    let r = Rect::new(0, 0, base.text.len(200), base.text.len(240));
                    let lay = layout(&tp, &text, px, r, &cm);
                    let unlabelled = Layout {
                        link_lines: vec![vec![Vec::new(); labels.len()]],
                        ..lay.clone()
                    };
                    assert_eq!(lay.icon, icon, "{i:?} at {pct}%");
                    let theme = base.scaled(s);
                    let drawn = |lay: &Layout| {
                        let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                        let ((), cuts) = crate::pins::clipped_ink(|| {
                            let text = text.for_output(s);
                            draw(&mut c, text, &theme.paint(), &tp, lay, px * s as u32);
                        });
                        (c, cuts)
                    };
                    let mut bare_links = tp.clone();
                    bare_links.sections[0].body =
                        Body::Links(labels.iter().map(|&l| Row::new(l, None)).collect());
                    assert_eq!(
                        layout(&bare_links, &text, px, r, &cm).icon,
                        ICON,
                        "{i:?} at {pct}%: links without icons keep the 100% column"
                    );
                    let (c, cuts) = drawn(&lay);
                    let (bare, _) = drawn(&unlabelled);
                    cut.extend(
                        (cuts.into_iter())
                            .filter(|c| c.rows > 0 || c.cols > 0)
                            .map(|c| (i, pct, s, c.text)),
                    );
                    let at = format!("{i:?} at {pct}% scale {s}");
                    for rr in &lay.rows[0] {
                        let row = rr.scaled(s);
                        assert!(
                            (icon + ROW_PAD) * s <= row.height,
                            "{at}: the icon stands in its row"
                        );
                        let inked = (c.copy_rect(row).pixels.iter())
                            .filter(|&&p| p == INK)
                            .count();
                        assert_eq!(
                            inked,
                            (icon * s * icon * s) as usize,
                            "{at}: the icon is whole and no label ink lies on it"
                        );
                        let gap = Rect::new(row.x + icon * s, row.y, ICON_GAP * s, row.height);
                        assert_eq!(
                            c.copy_rect(gap).pixels,
                            bare.copy_rect(gap).pixels,
                            "{at}: the gap past the icon holds no icon or label ink"
                        );
                        let label =
                            Rect::new(gap.right(), row.y, row.right() - gap.right(), row.height);
                        assert_ne!(
                            c.copy_rect(label).pixels,
                            bare.copy_rect(label).pixels,
                            "{at}: the label draws past the gap"
                        );
                    }
                    if pct == 200 {
                        hashes.push((format!("{i:?} {s}"), crate::pins::fnv(&c)));
                    }
                }
            }
        }
        assert_eq!(cut, Vec::new(), "(look, text size, scale, line)");
        let at = |pct| {
            (sizes.iter())
                .filter(move |&&(p, _)| p == pct)
                .map(|&(_, icon)| icon)
        };
        assert!(
            at(100).all(|icon| icon == ICON),
            "16 px at 100% in every look"
        );
        assert!(at(200).all(|icon| icon == 32), "32 px at 200%");
        crate::pins::check("controls/taskpane_icons_200", &hashes);
    }

    /// A one-grey theme picture beside a link on a dark pane (dark Blue, dark Glass, High
    /// Contrast Black) takes the link's ink, at scale 1 and 2.
    #[test]
    fn a_dark_symbolic_icon_takes_the_link_ink_on_a_dark_pane() {
        use crate::icon::testing::{dark_glyph, drawn_contrast};
        use crate::interface::Interface;
        crate::pins::fonts();
        let dark = crate::glass::Settings {
            mode: crate::glass::Mode::Dark,
            ..Default::default()
        };
        let looks = [
            (
                "blue dark",
                crate::interfaces::blue_theme_in(crate::blue::Variant::Blue, true),
            ),
            (
                "glass dark",
                crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &dark),
            ),
            (
                "hc black",
                Theme {
                    colors: crate::schemes::scheme("High Contrast Black").unwrap(),
                    ..Theme::default()
                },
            ),
        ];
        let mut got = Vec::new();
        for (name, base) in looks {
            let text = TextRenderer::load(&base.fonts);
            let (px, cm) = (base.fonts.size_px, base.controls());
            let r = Rect::new(0, 0, 200, 120);
            for s in [1, 2] {
                let theme = base.scaled(s);
                let drawn = |icon: Canvas| {
                    let tp = TaskPane {
                        sections: vec![Section::links(
                            "File and Folder Tasks",
                            vec![Row::new("Rename this folder", Some(icon))],
                        )],
                        ..Default::default()
                    };
                    let lay = layout(&tp, &text, px, r, &cm);
                    let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                    draw(
                        &mut c,
                        &text,
                        &theme.paint(),
                        &tp,
                        &lay,
                        theme.fonts.size_px,
                    );
                    c
                };
                let side = (icon_px(base.text) * s) as u32;
                let before = drawn(Canvas::new(side, side));
                let after = drawn(dark_glyph(side as i32, 1));
                let k = drawn_contrast(&before, &after);
                assert!(k >= 3.0, "{name} @{s}: reads at {k:.2}:1");
                got.push((format!("{name} {s}"), crate::pins::fnv(&after)));
            }
        }
        crate::pins::check("controls/taskpane_dark_icon", &got);
    }

    #[test]
    fn a_shielded_row_draws_the_shield_in_its_icon_slot_in_every_look() {
        crate::pins::fonts();
        let mut got = Vec::new();
        for (name, base) in crate::interfaces::every_look() {
            let text = TextRenderer::load(&base.fonts);
            let (px, cm) = (base.fonts.size_px, base.controls());
            let r = Rect::new(0, 0, 200, 120);
            let pane = |shield: bool| {
                let row = |label: &str, enabled: bool| Row {
                    enabled,
                    shield,
                    ..Row::new(label, None)
                };
                TaskPane {
                    sections: vec![Section::links(
                        "Printer Tasks",
                        vec![row("Add a printer", true), row("Pause printing", false)],
                    )],
                    ..Default::default()
                }
            };
            for s in [1, 2] {
                let theme = base.scaled(s);
                let lay = layout(&pane(true), &text, px, r, &cm);
                let drawn = |tp: &TaskPane| {
                    let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                    draw(&mut c, &text, &theme.paint(), tp, &lay, theme.fonts.size_px);
                    c
                };
                let (plain, shielded) = (drawn(&pane(false)), drawn(&pane(true)));
                let slots: Vec<Rect> = (lay.rows[0].iter())
                    .map(|rr| Rect::new(rr.x, rr.y, lay.icon, lay.icon).scaled(s))
                    .collect();
                for slot in &slots {
                    let inked = (slot.x..slot.right())
                        .flat_map(|x| (slot.y..slot.bottom()).map(move |y| (x, y)))
                        .any(|(x, y)| shielded.get(x, y) != plain.get(x, y));
                    assert!(inked, "{name} {s}: the shield fills its row's slot");
                }
                for y in 0..r.height * s {
                    for x in 0..r.width * s {
                        if !slots.iter().any(|sl| sl.contains(x, y)) {
                            assert_eq!(
                                shielded.get(x, y),
                                plain.get(x, y),
                                "{name} {s}: ({x}, {y}) is outside the slots"
                            );
                        }
                    }
                }
                got.push((format!("{name} {s}"), crate::pins::fnv(&shielded)));
            }
        }
        crate::pins::check("controls/taskpane_shield", &got);
    }

    fn link_text(tp: &TaskPane, i: usize, j: usize) -> &str {
        match &tp.sections[i].body {
            Body::Links(rows) => &rows[j].text,
            Body::Lines(_) => "",
        }
    }

    #[test]
    fn clicks_toggle_headers_and_report_enabled_links() {
        let (theme, text) = renderer();
        let mut tp = pane();
        let px = theme.fonts.size_px;
        let lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        let h = hit(&tp, &lay, 100, HEADER0_Y + 5);
        assert_eq!(h, Hit::Header(0));
        assert_eq!(tp.click(h, &lay), Event::Toggle(0));
        assert!(!tp.sections[0].open);
        assert_eq!(tp.click(h, &lay), Event::Toggle(0));
        assert!(tp.sections[0].open);
        let h = hit(&tp, &lay, LINK_INK_X, ROW_TOPS[1] + 4);
        assert_eq!(h, Hit::Row(0, 1));
        assert_eq!(tp.click(h, &lay), Event::Row(0, 1));
        if let Body::Links(rows) = &mut tp.sections[0].body {
            rows[1].enabled = false;
        }
        assert_eq!(tp.click(h, &lay), Event::None);
        assert_eq!(hit(&tp, &lay, 100, BODY0_BORDER + 6), Hit::Nothing);
        assert_eq!(hit(&tp, &lay, 100, PANE.y + 2), Hit::Nothing);
    }

    #[test]
    fn a_link_takes_clicks_on_its_icon_and_text_but_not_the_blank_row_after() {
        let (theme, text) = renderer();
        let tp = pane();
        let px = theme.fonts.size_px;
        let lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        let y = ROW_TOPS[0] + 4;
        let ink_end = LINK_INK_X + text.measure("Make a new folder", false, px);
        assert_eq!(hit(&tp, &lay, ICON_X + 2, y), Hit::Row(0, 0));
        assert_eq!(hit(&tp, &lay, ink_end - 3, y), Hit::Row(0, 0));
        assert_eq!(hit(&tp, &lay, ink_end + 2, y), Hit::Nothing);
        assert_eq!(hit(&tp, &lay, SECTION_R - 20, y), Hit::Nothing);
        let second_line = ROW_TOPS[1] + lay.line_h + 4;
        assert_eq!(hit(&tp, &lay, LINK_INK_X + 2, second_line), Hit::Row(0, 1));
    }

    #[test]
    fn an_overflowing_pane_takes_a_scrollbar_and_narrows_its_sections() {
        let (theme, text) = renderer();
        let tp = pane();
        let px = theme.fonts.size_px;
        let short = Rect::new(0, 82, 200, 200);
        let lay = layout(&tp, &text, px, short, &ControlMetrics::CLASSIC);
        let sb = lay.scrollbar.expect("the sections do not fit");
        assert_eq!(
            sb,
            Rect::new(
                short.right() - ControlMetrics::CLASSIC.scroll,
                short.y,
                ControlMetrics::CLASSIC.scroll,
                200
            )
        );
        assert_eq!(lay.headers[0].width, 186 - ControlMetrics::CLASSIC.scroll);
        assert!(lay.content_h > short.height);
        assert_eq!(hit(&tp, &lay, sb.x + 2, sb.y + 2), Hit::ScrollUp);
        assert_eq!(hit(&tp, &lay, sb.x + 2, sb.bottom() - 2), Hit::ScrollDown);
        assert_eq!(hit(&tp, &lay, sb.x + 2, sb.y + 60), Hit::Scrollbar);
        let mut tp2 = tp.clone();
        assert_eq!(tp2.click(Hit::ScrollDown, &lay), Event::Redraw);
        assert_eq!(tp2.top, ROW_H);
        let down = layout(&tp2, &text, px, short, &ControlMetrics::CLASSIC);
        assert_eq!(tp2.click(Hit::ScrollUp, &down), Event::Redraw);
        assert_eq!(tp2.top, 0);
        assert_eq!(tp2.click(Hit::ScrollUp, &lay), Event::None);
        assert_eq!(tp2.top, 0, "never above the first section");
        tp2.top = 40;
        let scrolled = layout(&tp2, &text, px, short, &ControlMetrics::CLASSIC);
        assert_eq!(scrolled.headers[0].y, lay.headers[0].y - 40);
        assert_eq!(scrolled.content_h, lay.content_h);
    }

    #[test]
    fn a_fitting_task_pane_does_not_scroll() {
        let (theme, text) = renderer();
        let mut tp = pane();
        let px = theme.fonts.size_px;
        let lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        assert_eq!(lay.scrollbar, None);
        assert!(!tp.scroll(60, &lay), "a pane that fits stays put");
        assert_eq!(tp.click(Hit::ScrollDown, &lay), Event::None);
        let after = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        assert_eq!(after.headers[0].y, lay.headers[0].y);
        tp.top = 60;
        let stale = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        assert_eq!(
            stale.headers[0].y, lay.headers[0].y,
            "a top past the content lays out from the top"
        );
    }

    #[test]
    fn an_overflowing_task_pane_stops_at_its_end() {
        let (theme, text) = renderer();
        let mut tp = pane();
        let px = theme.fonts.size_px;
        let short = Rect::new(0, 82, 200, 200);
        for _ in 0..100 {
            let lay = layout(&tp, &text, px, short, &ControlMetrics::CLASSIC);
            tp.click(Hit::ScrollDown, &lay);
        }
        let lay = layout(&tp, &text, px, short, &ControlMetrics::CLASSIC);
        let last = lay.bodies.last().expect("the pane has sections");
        assert_eq!(
            last.bottom(),
            short.bottom() - GAP,
            "the last body ends GAP above the frame's bottom"
        );
        assert_eq!(tp.click(Hit::ScrollDown, &lay), Event::None);
        assert_eq!(tp.click(Hit::ScrollUp, &lay), Event::Redraw);
        let back = layout(&tp, &text, px, short, &ControlMetrics::CLASSIC);
        assert_eq!(
            back.headers[0].y,
            lay.headers[0].y + SCROLL_STEP,
            "one step up moves the sections at once"
        );
    }

    #[test]
    fn draw_paints_borders_chevrons_and_link_ink() {
        let (theme, text) = renderer();
        let mut tp = pane();
        let cs = &theme.colors;
        let px = theme.fonts.size_px;
        let lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(200, 582);
        draw(&mut c, &text, &classic_paint(cs, 1), &tp, &lay, px);
        let face = cs.button_face.argb();
        let white = cs.window.argb();
        let ink = cs.button_text.argb();
        assert_eq!(c.get(5, 200), white);
        assert_eq!(c.get(100, HEADER0_Y), face);
        assert_eq!(c.get(100, HEADER0_Y + 22), face);
        assert_eq!(c.get(SECTION_L, 120), face);
        assert_eq!(c.get(SECTION_L + 1, 120), white);
        assert_eq!(c.get(SECTION_R, 120), face);
        assert_eq!(c.get(100, BODY0_BORDER), face);
        assert_eq!(c.get(100, BODY0_BORDER + 1), white);
        let cx = lay.headers[0].right() - CHEVRON_RIGHT;
        let cy = HEADER0_Y + CHEVRON_Y_OPEN;
        assert_eq!(c.get(cx + 3, cy), ink);
        assert_eq!(c.get(cx, cy + 3), ink);
        assert_eq!(c.get(cx + 6, cy + 3), ink, "the arrow's right foot");
        assert_eq!(c.get(cx + 3, cy + 4), ink, "the second arrow");
        assert_eq!(c.get(cx + 3, cy - 1), face);
        assert!(
            (HEADER0_Y..HEADER0_Y + 23).any(|y| c.get(SECTION_L + TEXT_INSET, y) == ink
                || c.get(SECTION_L + TEXT_INSET + 1, y) == ink)
        );
        assert_eq!(c.get(ICON_X, ROW_TOPS[0]), Color::rgb(255, 255, 153).argb());
        assert!(
            (ROW_TOPS[0]..ROW_TOPS[0] + 16).any(|y| c.get(LINK_INK_X, y) == cs.window_text.argb())
        );
        let under = lay.rows[0][0].y + lay.line_h - 1;
        assert_eq!(c.get(LINK_INK_X, under), white);
        tp.hot = Some((0, 0));
        draw(&mut c, &text, &classic_paint(cs, 1), &tp, &lay, px);
        assert_eq!(c.get(LINK_INK_X, under), cs.window_text.argb());
        tp.hot = None;
        tp.sections[0].open = false;
        let shut = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(200, 582);
        draw(&mut c, &text, &classic_paint(cs, 1), &tp, &shut, px);
        let cy = HEADER0_Y + CHEVRON_Y_SHUT;
        assert_eq!(c.get(cx + 3, cy + 3), ink, "the apex is at the bottom now");
        assert_eq!(c.get(cx, cy), ink);
        assert_eq!(c.get(100, BODY0_Y), white, "no body under it");
    }

    #[test]
    fn a_layout_missing_a_sections_rows_draws_its_header_without_links() {
        let (theme, text) = renderer();
        let tp = pane();
        let px = theme.fonts.size_px;
        let mut lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        let desktop = lay.rows[1][0];
        lay.rows.truncate(1);
        let mut c = Canvas::new(200, 582);
        draw(
            &mut c,
            &text,
            &classic_paint(&theme.colors, 1),
            &tp,
            &lay,
            px,
        );
        assert_eq!(c.get(100, HEADER1_Y), theme.colors.button_face.argb());
        assert_eq!(c.get(desktop.x, desktop.y), theme.colors.window.argb());
    }

    fn blue_pane(
        v: crate::blue::Variant,
        lit: Option<usize>,
        hot: Option<(usize, usize)>,
        details_open: bool,
    ) -> Canvas {
        let theme = crate::interfaces::blue_theme(v);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let links = |rows: &[&str]| {
            rows.iter()
                .map(|r| Row::new(*r, Some(Canvas::new(16, 16))))
                .collect()
        };
        let mut details_section = Section::lines(
            "Details",
            vec![("p3".into(), true), ("File Folder".into(), false)],
        );
        details_section.open = details_open;
        let tp = TaskPane {
            sections: vec![
                Section::links(
                    "File and Folder Tasks",
                    links(&[
                        "Make a new folder",
                        "Publish this folder to the Web",
                        "Share this folder",
                    ]),
                ),
                Section::links(
                    "Other Places",
                    links(&[
                        "Local Disk (C:)",
                        "My Documents",
                        "Shared Documents",
                        "My Computer",
                        "My Network Places",
                    ]),
                ),
                details_section,
            ],
            hot,
            hot_header: lit,
            ..Default::default()
        };
        let r = Rect::new(0, 0, 200, 456);
        let lay = layout(&tp, &text, px, r, &theme.look.controls_at_100());
        let mut c = Canvas::new(210, 456);
        let p = theme.paint();
        draw(&mut c, &text, &p, &tp, &lay, px);
        draw_gap(&mut c, &p, &lay, Rect::new(200, 0, 10, 456));
        c
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_taskpane_blue() {
        for v in crate::blue::Variant::ALL {
            crate::raster::write_preview(
                &blue_pane(v, None, None, false),
                &format!("taskpane-blue-{}-preview.png", v.as_str()),
            );
            crate::raster::write_preview(
                &blue_pane(v, Some(0), Some((0, 0)), false),
                &format!("taskpane-blue-{}-lit-preview.png", v.as_str()),
            );
            crate::raster::write_preview(
                &blue_pane(v, None, None, true),
                &format!("taskpane-blue-{}-details-preview.png", v.as_str()),
            );
        }
    }

    /// A Details line and a link whose capitals carry accents keep the accents' ink, which stands
    /// above the line box ("Ő" at 125%), in every look at 100-200% text, scale 1 and 2. Hashes each
    /// pane at 100%.
    #[test]
    fn accents_over_capitals_keep_their_ink_in_lines_and_links() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let tp = TaskPane {
            sections: vec![
                Section::links("Other Places", vec![Row::new("Ünnepek", None)]),
                Section::lines(
                    "Details",
                    vec![
                        ("Ünnepi dal.m4a".into(), true),
                        ("Artist: Kovács Éva".into(), false),
                        ("Title: Őszi Ária".into(), false),
                    ],
                ),
            ],
            ..Default::default()
        };
        let (mut cut, mut hashes) = (Vec::new(), Vec::new());
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 125, 150, 175, 200] {
                let base = crate::interfaces::theme_for(i).with_text_size(pct);
                let (px, cm) = (base.fonts.size_px, base.controls());
                let text = TextRenderer::load(&base.fonts);
                let r = Rect::new(0, 0, base.text.len(200), base.text.len(200));
                let lay = layout(&tp, &text, px, r, &cm);
                for s in [1, 2] {
                    let theme = base.scaled(s);
                    let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                    let ((), cuts) = crate::pins::clipped_ink(|| {
                        let text = text.for_output(s);
                        draw(&mut c, text, &theme.paint(), &tp, &lay, px * s as u32);
                    });
                    cut.extend(
                        (cuts.into_iter())
                            .filter(|c| c.rows > 0 || c.cols > 0)
                            .map(|c| (i, pct, s, c.text)),
                    );
                    if pct == 100 {
                        hashes.push((format!("{i:?} {s}"), crate::pins::fnv(&c)));
                    }
                }
            }
        }
        assert_eq!(cut, Vec::new(), "(look, text size, scale, line)");
        crate::pins::check("controls/taskpane_accents", &hashes);
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_taskpane() {
        let (theme, text) = renderer();
        let mut tp = pane();
        tp.sections.push(Section::links(
            "Collapsed Tasks",
            vec![Row::new("Nothing to see", None)],
        ));
        tp.sections[3].open = false;
        let r = Rect::new(0, 0, 200, 420);
        let lay = layout(&tp, &text, theme.fonts.size_px, r, &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(200, 420);
        draw(
            &mut c,
            &text,
            &classic_paint(&theme.colors, 1),
            &tp,
            &lay,
            theme.fonts.size_px,
        );
        crate::raster::write_preview(&c, "taskpane-preview.png");
    }
}
