//! The folder window's task pane: collapsible sections of link rows or plain text lines. The look
//! paints the pieces through [`crate::look::widgets::taskpane`].

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::BarHit;
use crate::controls::metrics::{ControlMetrics, TaskMetrics};
use crate::controls::scrollbar::{PageScroll, RowBar, RowScroll};
use crate::look::Paint;
use crate::look::widgets::taskpane as look;
use crate::look::widgets::{Interaction, draw_scrollbar};
use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer, wrap, wrap_bold};
use crate::theme::TextUnits;
use accesskit::{NodeId, Role};
use std::time::Instant;

pub const ROW_H: i32 = 20;
/// Background between one section's bottom border and the next header.
pub const GAP: i32 = 15;

const GROUP_GAP: i32 = 5;

fn line_h(line: &str, lh: i32) -> i32 {
    if line.is_empty() { GROUP_GAP } else { lh }
}
/// Room below a row's content; the icon and the first line both start at the row's top.
const ROW_PAD: i32 = 4;
const ICON: i32 = 16;
const ICON_GAP: i32 = 6;
/// From the section's left border to the title, a `Lines` line or a link's icon.
const TEXT_INSET: i32 = 13;
const BODY_TOP_PAD: i32 = 10;
const LINKS_BOTTOM_PAD: i32 = 6;
const LINES_BOTTOM_PAD: i32 = 10;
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
        Self { icon, text: text.into(), enabled: true, shield: false }
    }
}

/// `Lines` are the Details pane's, bold when flagged; an empty line is the gap between groups.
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
        Self { title: title.into(), open: true, body: Body::Links(rows) }
    }

    pub fn lines(title: impl Into<String>, lines: Vec<(String, bool)>) -> Self {
        Self { title: title.into(), open: true, body: Body::Lines(lines) }
    }

    /// A hidden section draws no header or body, but the gap under it stays.
    pub fn hidden(&self) -> bool {
        matches!(&self.body, Body::Links(rows) if rows.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TaskPane {
    pub sections: Vec<Section>,
    /// In px; [`layout`] holds it inside the content.
    pub top: i32,
    pub hot: Option<(usize, usize)>,
    pub hot_header: Option<usize>,
    /// `None` while the pane does not hold the keyboard.
    pub focus: Option<Stop>,
    /// Its rows are [`SCROLL_STEP`] px each.
    pub bar: RowBar,
}

/// Where the keyboard rests in the pane: a section's header, or one of its enabled links.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Header(usize),
    Row(usize, usize),
}

/// Where one section lies. A hidden one has no height, a folded one an empty body.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Laid {
    pub header: Rect,
    pub body: Rect,
    pub links: Vec<Link>,
    pub lines: Vec<(String, bool)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub row: Rect,
    /// What a click takes: the row's icon and its widest line, not the blank row after them.
    pub target: Rect,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Layout {
    pub frame: Rect,
    pub back: Rect,
    pub text_dx: i32,
    pub line_h: i32,
    /// A link's icon edge: [`icon_px`] when a link wears an icon or a shield, else the 100% column.
    pub icon: i32,
    pub sections: Vec<Laid>,
    pub content_h: i32,
    /// [`TaskPane::top`] held inside `0..=max_top()`.
    pub top: i32,
    pub scrollbar: Option<Rect>,
    pub thumb_min: i32,
}

impl Layout {
    fn max_top(&self) -> i32 {
        (self.content_h - self.frame.height).max(0)
    }

    /// In px, not rows.
    fn scroll(&self) -> RowScroll {
        let (visible, total) = (self.frame.height.max(1), self.content_h.max(0));
        RowScroll { top: self.top as usize, visible: visible as usize, total: total as usize }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Header(usize),
    Row(usize, usize),
    Bar(BarHit),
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

fn text_right(sect_x: i32, sect_w: i32) -> i32 {
    sect_x + sect_w - 1 - TEXT_INSET
}

fn lines_width(sect_w: i32) -> i32 {
    (sect_w - 1 - 2 * TEXT_INSET).max(1)
}

fn lines_of(text: &TextRenderer, lines: &[(String, bool)], w: i32, px: u32) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for (line, bold) in lines {
        if line.is_empty() {
            out.push((String::new(), *bold));
            continue;
        }
        for part in wrap_bold(text, line, w.max(1), px, *bold) {
            out.push((part, *bold));
        }
    }
    out
}

/// Logical px. Hosts load the rows' icons at it.
pub fn icon_px(u: TextUnits) -> i32 {
    u.icon(ICON)
}

/// `tp.top` is held inside the content. When the sections need more room than `r` has, a scrollbar
/// takes the pane's right edge.
pub fn layout(tp: &TaskPane, text: &TextRenderer, px: u32, r: Rect, cm: &ControlMetrics) -> Layout {
    let links = tp.sections.iter().filter_map(|s| match &s.body {
        Body::Links(rows) => Some(rows),
        Body::Lines(_) => None,
    });
    let wears = |r: &Row| r.icon.is_some() || r.shield;
    let icon = if links.flatten().any(wears) { icon_px(cm.text) } else { ICON };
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
    // Beside a scroll bar half the left margin goes to the groups, whose titles run up to an arrow.
    let given = sb.map_or(0, |_| tm.section_x / 2);
    let sect_w = (pane_w - tm.section_inset + given).max(1);
    let sect_x = r.x + tm.section_x - given;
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
        let header = Rect::new(sect_x, y, sect_w, if s.hidden() { 0 } else { tm.header });
        y += header.height;
        let mut laid = Laid { header, ..Default::default() };
        let body_h = match &s.body {
            _ if s.hidden() || !s.open => 0,
            Body::Links(links) => {
                let mut ry = y + BODY_TOP_PAD;
                for row in links {
                    let lines = wrap(text, &row.text, text_w, px);
                    let h = (lines.len().max(1) as i32 * tm.line).max(icon) + ROW_PAD;
                    let row = Rect::new(sect_x + TEXT_INSET, ry, sect_w - TEXT_INSET, h);
                    let ink = (lines.iter()).map(|l| text.measure(l, false, px)).max();
                    let reach = text_x - row.x + ink.unwrap_or(0);
                    let target = Rect::new(row.x, ry, reach.min(row.width), h);
                    laid.links.push(Link { row, target, lines });
                    ry += h;
                }
                ry - y + LINKS_BOTTOM_PAD + 1
            }
            Body::Lines(lines) => {
                laid.lines = lines_of(text, lines, lines_width(sect_w), px);
                let text_h: i32 = laid.lines.iter().map(|(l, _)| line_h(l, tm.line)).sum();
                BODY_TOP_PAD + text_h + LINES_BOTTOM_PAD + 1
            }
        };
        laid.body = Rect::new(sect_x, y, sect_w, body_h);
        lay.sections.push(laid);
        y += body_h + GAP;
    }
    lay.content_h = y + top - r.y;
    lay
}

pub fn hit(lay: &Layout, x: i32, y: i32) -> Hit {
    if let Some(sb) = lay.scrollbar
        && sb.contains(x, y)
    {
        return lay.scroll().hit(sb, lay.thumb_min, x, y).map_or(Hit::Nothing, Hit::Bar);
    }
    for (i, laid) in lay.sections.iter().enumerate() {
        if laid.header.contains(x, y) {
            return Hit::Header(i);
        }
        if let Some(j) = laid.links.iter().position(|l| l.target.contains(x, y)) {
            return Hit::Row(i, j);
        }
    }
    Hit::Nothing
}

impl TaskPane {
    /// In Tab order.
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

    /// From no stop it takes the first, or the last with `back`. Past either end it lets go of the
    /// keyboard and gives false.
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

    /// Enter or Space on the stop held, acting as a click on it does.
    pub fn activate(&mut self) -> Event {
        match self.focus {
            Some(Stop::Header(i)) => self.press(Hit::Header(i)),
            Some(Stop::Row(i, j)) => self.press(Hit::Row(i, j)),
            None => Event::None,
        }
    }

    /// For a window whose pane trades the keyboard with one other part: Tab walks the stops and
    /// lets go past either end, F6 takes the first stop or lets go. False for any other key.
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

    /// Up and Down stop at the ends. `None` for a key the pane does not take.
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

    /// Scrolls the stop held into view; the host lays out again after.
    pub fn reveal(&mut self, lay: &Layout) {
        if let Some(r) = self.focus.and_then(|f| stop_rect(lay, f)) {
            self.show(r, lay);
        }
    }

    /// Scrolls `r`, as laid out, into view. True when the pane moved.
    pub fn show(&mut self, r: Rect, lay: &Layout) -> bool {
        let view = (lay.frame.y, lay.frame.bottom());
        self.scroll(PageScroll::reveal(view, (r.y, r.bottom())), lay)
    }

    /// `dy` px down, or up when negative, held inside the content. True when the pane moved; the
    /// host lays out again after.
    pub fn scroll(&mut self, dy: i32, lay: &Layout) -> bool {
        let top = lay.top.saturating_add(dy).clamp(0, lay.max_top());
        let moved = top != lay.top;
        self.top = top;
        moved
    }

    /// A part of the bar is held until [`TaskPane::release`].
    pub fn click(&mut self, hit: Hit, lay: &Layout) -> Event {
        let Hit::Bar(part) = hit else {
            return self.press(hit);
        };
        let page = lay.frame.height / SCROLL_STEP * SCROLL_STEP;
        let by = self.bar.press(part).by(SCROLL_STEP.into(), page.into());
        self.scroll(by as i32, lay);
        Event::Redraw
    }

    /// The pointer moved in the window, whose pane lies at `r`. True when the pane changed. Off the
    /// pane, whose layout wraps every line, it is laid out only while its bar is held.
    pub fn motion(
        &mut self,
        r: Rect,
        (x, y): (i32, i32),
        text: &TextRenderer,
        px: u32,
        cm: &ControlMetrics,
    ) -> bool {
        if !self.bar.holding() && !r.contains(x, y) {
            return self.leave();
        }
        let lay = &layout(self, text, px, r, cm);
        let at = lay.scroll();
        let top = lay.scrollbar.and_then(|sb| {
            self.bar.drag(&at.parts(sb, lay.thumb_min), (x, y), at.visible, at.total)
        });
        let lit = self.hover(r.contains(x, y).then(|| hit(lay, x, y)));
        top.is_some_and(|top| self.scroll(top as i32 - lay.top, lay)) || lit
    }

    /// The pointer is off the pane. True when a lit part went dark.
    pub fn leave(&mut self) -> bool {
        self.hover(None)
    }

    /// `None` off the pane. True when another part lights.
    fn hover(&mut self, hit: Option<Hit>) -> bool {
        let (header, link, part) = match hit {
            Some(Hit::Bar(h)) => (None, None, Some(h)),
            Some(Hit::Header(i)) if !self.bar.holding() => (Some(i), None, None),
            Some(Hit::Row(i, j)) if !self.bar.holding() => (None, Some((i, j)), None),
            _ => (None, None, None),
        };
        let changed = (self.hot_header, self.hot) != (header, link);
        (self.hot_header, self.hot) = (header, link);
        self.bar.hover(part) || changed
    }

    /// While an arrow is held ([`RowBar::ticking`]). True when the pane scrolled.
    pub fn tick(&mut self, now: Instant, lay: &Layout) -> bool {
        let by = self.bar.tick(now) as i32;
        self.scroll(by * SCROLL_STEP, lay)
    }

    /// The button came up. True when a part of the bar was held.
    pub fn release(&mut self) -> bool {
        self.bar.release()
    }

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

fn stop_rect(lay: &Layout, stop: Stop) -> Option<Rect> {
    match stop {
        Stop::Header(i) => lay.sections.get(i).map(|l| l.header),
        Stop::Row(i, j) => lay.sections.get(i)?.links.get(j).map(|l| l.row),
    }
}

pub fn draw(c: &mut Canvas, text: &TextRenderer, p: &Paint, tp: &TaskPane, lay: &Layout, px: u32) {
    c.with_clip(lay.frame.scaled(p.s), |c| draw_in(c, text, p, tp, lay, px));
}

fn draw_in(c: &mut Canvas, text: &TextRenderer, p: &Paint, tp: &TaskPane, lay: &Layout, px: u32) {
    let Paint { cs, s, .. } = *p;
    c.fill_rect(lay.frame.scaled(s), cs.window);
    look::draw_back(c, p, lay.back.scaled(s));
    for (i, (sect, laid)) in tp.sections.iter().zip(&lay.sections).enumerate() {
        if sect.hidden() {
            continue;
        }
        let (head, body) = (laid.header, laid.body);
        let hr = head.scaled(s);
        let title = Rect::new(
            hr.x + TEXT_INSET * s,
            hr.y + TITLE_DY * s,
            (head.width - TEXT_INSET).max(0) * s,
            hr.height,
        );
        let ptr = if tp.hot_header == Some(i) { Interaction::Hot } else { Interaction::Idle };
        look::draw_header(c, text, p, hr, title, &sect.title, sect.open, ptr, px);
        if !sect.open || body.height == 0 {
            continue;
        }
        look::draw_body(c, p, body.scaled(s));
        match &sect.body {
            Body::Links(links) => {
                for (j, (row, link)) in links.iter().zip(&laid.links).enumerate() {
                    let rr = link.row;
                    if row.shield {
                        let slot = Rect::new(rr.x, rr.y, lay.icon, lay.icon).scaled(s);
                        crate::art::shield::draw_in(c, slot, row.enabled, s * p.text.small());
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
                    for line in &link.lines {
                        let lr = Rect::new(tx * s, ly * s, tw * s, lay.line_h * s);
                        let ink_r = text.line_box(lr, false, px);
                        text.draw_tall(c, ink_r, body.scaled(s), line, false, ink, Align::Left, px);
                        if hot {
                            let w = text.measure(line, false, px);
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
                for (line, bold) in &laid.lines {
                    let lr = Rect::new(tx * s, ly * s, tw * s, lay.line_h * s);
                    let lr = text.line_box(lr, *bold, px);
                    text.draw_tall(
                        c,
                        lr,
                        body.scaled(s),
                        line,
                        *bold,
                        cs.window_text,
                        Align::Left,
                        px,
                    );
                    ly += line_h(line, lay.line_h);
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
        let RowScroll { top, visible, total } = lay.scroll();
        draw_scrollbar(c, p, sb.scaled(s), top, visible, total, tp.bar.lit());
    }
}

/// `gap` is the strip between the pane and the host's view, in pane coordinates. The look's pane
/// background runs on through it, so a gradient is unbroken.
pub fn draw_gap(c: &mut Canvas, p: &Paint, lay: &Layout, gap: Rect) {
    let s = p.s;
    c.fill_rect(gap.scaled(s), p.cs.window);
    let back = Rect::new(gap.x, lay.back.y, gap.width, lay.back.height);
    look::draw_back(c, p, back.intersect(&gap).scaled(s));
}

/// Gives the node of the stop holding the keyboard, if one does.
pub fn access(tp: &TaskPane, lay: &Layout, tree: &mut Tree, parent: NodeId) -> Option<NodeId> {
    // A reader's press on a link out of view brings it in first only in a scroll view.
    let role = if lay.scrollbar.is_some() { Role::ScrollView } else { Role::Pane };
    let pane = tree.push(parent, "tasks", access::node(role, lay.frame));
    let mut focus = None;
    for (k, (s, laid)) in tp.sections.iter().zip(&lay.sections).enumerate() {
        if s.hidden() {
            continue;
        }
        let (head, body) = (laid.header, laid.body);
        let g = access::named(Role::Group, head.union(&body), &s.title);
        let g = tree.push(pane, k, g);
        let mut h = access::expander(&s.title, s.open, access::bounds(head));
        access::focusable(&mut h, true);
        let h = tree.push(g, "header", h);
        if tp.focus == Some(Stop::Header(k)) {
            focus = Some(h);
        }
        if !s.open {
            continue;
        }
        match &s.body {
            Body::Links(rows) => {
                for (i, (row, link)) in rows.iter().zip(&laid.links).enumerate() {
                    let mut n = access::titled(Role::Link, link.target, &row.text);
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
                let text: Vec<&str> = laid.lines.iter().map(|(l, _)| l.as_str()).collect();
                tree.push(g, "lines", access::static_text(laid.body, &text.join(" "), true));
            }
        }
    }
    focus
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::look::classic_paint;
    use crate::theme::{Color, FontConfig, Theme};

    const PANE: Rect = Rect::new(0, 82, 200, 500);
    const HEADER0_Y: i32 = 95;
    const BODY0_BORDER: i32 = 204;
    const ROW_TOPS: [i32; 3] = [128, 148, 178];
    const SECTION_L: i32 = 12;
    const SECTION_R: i32 = 197;
    const ICON_X: i32 = 25;
    const LINK_INK_X: i32 = 48;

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
                    vec![("My Documents".into(), true), ("System Folder".into(), false)],
                ),
            ],
            ..Default::default()
        }
    }

    fn renderer() -> (Theme, TextRenderer) {
        (Theme::default(), TextRenderer::load(&FontConfig::default()))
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
                ("Date Modified: Yesterday, September 13, 2026, 8:25 PM".into(), false),
            ],
        );
        let lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        let sect_w = lay.sections[2].body.width;
        let wrapped = &lay.sections[2].lines;
        assert_eq!(wrapped.len(), 5);
        assert_eq!((&*wrapped[0].0, wrapped[0].1), ("My Documents", true));
        assert_eq!((&*wrapped[2].0, wrapped[2].1), ("", false), "the gap stays one line");
        assert!(wrapped[3].0.starts_with("Date Modified: "));
        assert!(!wrapped[4].0.is_empty());
        // Laid out regular, a bold line would fit on one line and overrun the box when drawn.
        let long = "a very long file name that must wrap in the pane.txt";
        let bold = lines_of(&text, &[(long.into(), true)], lines_width(sect_w), px);
        assert!(bold.len() > 1, "{bold:?}");
        for (line, _) in &bold {
            assert!(
                text.measure(line, true, px) <= lines_width(sect_w),
                "{line:?} overruns the pane"
            );
        }
        assert_eq!(bold.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>().join(" "), long);
        assert_eq!(
            lay.sections[2].body.height,
            BODY_TOP_PAD + 4 * TaskMetrics::CLASSIC.line + GROUP_GAP + LINES_BOTTOM_PAD + 1
        );
    }

    #[test]
    fn a_wrapped_link_row_is_thirty_tall_and_pushes_the_next_one_down() {
        crate::pins::fonts();
        let (theme, text) = renderer();
        let tp = pane();
        let lay = layout(&tp, &text, theme.fonts.size_px, PANE, &ControlMetrics::CLASSIC);
        let rows: Vec<Rect> = lay.sections[0].links.iter().map(|l| l.row).collect();
        assert_eq!(rows.iter().map(|r| r.y).collect::<Vec<_>>(), ROW_TOPS);
        assert_eq!(rows[0].height, ROW_H);
        assert_eq!(rows[1].height, 30);
        assert_eq!(rows[2].height, ROW_H);
        assert_eq!(rows[0].x, ICON_X);
        let two = &lay.sections[1].links;
        assert_eq!(two.len(), 4);
        assert!(two.windows(2).all(|w| w[1].row.y - w[0].row.y == ROW_H));
        let text_w = text_right(lay.sections[0].body.x, lay.sections[0].body.width)
            - (rows[1].x + ICON + ICON_GAP);
        assert_eq!(text_w, 137);
        assert_eq!(lay.sections[0].links[1].lines, vec!["Publish this folder to the", "Web"]);
    }

    #[test]
    fn collapsing_a_section_drops_its_body_and_lifts_the_rest() {
        let (theme, text) = renderer();
        let mut tp = pane();
        let px = theme.fonts.size_px;
        let open = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        tp.sections[0].open = false;
        let shut = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        assert_eq!(shut.sections[0].body.height, 0);
        assert!(shut.sections[0].links.is_empty());
        assert_eq!(shut.sections[0].header, open.sections[0].header);
        assert_eq!(shut.sections[1].header.y, open.sections[0].header.bottom() + GAP);
        assert_eq!(shut.content_h, open.content_h - open.sections[0].body.height);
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
                ("Date Modified: Monday, September 14, 2026, 3:43 PM".into(), false),
                gap,
                ("Size: 4.00 KB".into(), false),
            ],
        );
        let lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        assert_eq!(lay.sections[2].lines.len(), 8, "the date wraps once");
        assert_eq!(lay.sections[2].body.height, 101);
        crate::pins::fonts();
        let cs = &theme.colors;
        let mut c = Canvas::new(200, 700);
        draw(&mut c, &text, &classic_paint(cs, 1), &tp, &lay, px);
        let body = lay.sections[2].body;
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
        assert_eq!(lay.sections[1].header.y, PANE.y + 28);
        assert_eq!(lay.sections[0].header.height, 0);
        assert_eq!(lay.sections[0].body.height, 0);
        assert_eq!(hit(&lay, 100, HEADER0_Y + 5), Hit::Nothing);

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
    fn a_nodes_middle_does_what_a_reader_presses_it_for() {
        let (theme, text) = renderer();
        let px = theme.fonts.size_px;
        let mut tp = pane();
        tp.sections[0].open = true;
        tp.sections[1].open = false;
        tp.focus = Some(Stop::Header(1));
        let lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        let mut tree = Tree::window("Folder", (200, 600));
        let focus = access(&tp, &lay, &mut tree, crate::access::ROOT);
        for (name, i) in [("Collapse File and Folder Tasks", 0), ("Expand Other Places", 1)] {
            let head = tree.find(Role::DisclosureTriangle, name).expect(name);
            let n = tree.get(head).expect("the header");
            assert!(n.supports_action(accesskit::Action::Click), "{name}");
            assert_eq!(n.bounds(), Some(crate::access::bounds(lay.sections[i].header)));
            assert_eq!(focus == Some(head), i == 1, "{name}");
        }
        let links: Vec<_> = tree
            .nodes()
            .filter(|(_, n)| n.role() == Role::Link)
            .filter_map(|(_, n)| n.bounds())
            .collect();
        assert!(!links.is_empty());
        let targets = lay.sections.iter().flat_map(|s| &s.links).map(|l| l.target);
        for (b, t) in links.iter().zip(targets) {
            assert_eq!(*b, crate::access::bounds(t), "the node is the link's hit box");
            let (x, y) = (((b.x0 + b.x1) / 2.0) as i32, ((b.y0 + b.y1) / 2.0) as i32);
            assert!(
                matches!(hit(&lay, x, y), Hit::Row(..)),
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
        assert_eq!(tp.focus, Some(Stop::Header(0)), "Up holds at the first stop");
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
        let lay = layout(&tp, &text, theme.fonts.size_px, PANE, &ControlMetrics::CLASSIC);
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
        assert_eq!(stops[..3], [Stop::Header(0), Stop::Row(0, 0), Stop::Row(0, 2)]);
        assert!(tp.step(false));
        assert_eq!(tp.focus, Some(Stop::Header(0)));
        assert_eq!(tp.activate(), Event::Toggle(0));
        assert!(tp.step(false));
        assert_eq!(tp.focus, Some(Stop::Header(1)), "a closed section's links are skipped");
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
        assert_eq!(tree.get(id).and_then(|n| n.label()), Some(link_text(&tp, 0, 2)));
    }

    #[test]
    fn the_focused_link_wears_a_focus_rectangle_and_is_scrolled_to() {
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
            tp.focus = Some(Stop::Row(0, 0));
            let ringed = draw_at(&tp);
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
        assert!(last.bottom() <= short.bottom() && last.y >= short.y, "{last:?}");
    }

    #[test]
    fn beside_a_scroll_bar_a_wide_title_ends_whole_before_its_arrow() {
        crate::pins::fonts();
        let pins: Vec<_> = crate::pins::without_tahoma(|| {
            let mut pins = Vec::new();
            for i in [Interface::Classic, Interface::Blue] {
                for (pct, s) in [(100, 1), (100, 2), (200, 1)] {
                    let base = crate::interfaces::theme_for(i).with_text_size(pct);
                    let text = TextRenderer::load(&base.fonts);
                    let (px, r) = (base.fonts.size_px, Rect::new(0, 0, base.text.len(200), 100));
                    let lay = layout(&pane(), &text, px, r, &base.controls());
                    let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                    let (p, text) = (base.scaled(s), text.for_output(s));
                    let ((), cut) = crate::pins::shortened_text(|| {
                        draw(&mut c, text, &p.paint(), &pane(), &lay, px * s as u32)
                    });
                    assert!(cut.is_empty(), "{i:?} at {pct}% scale {s}: {cut:?}");
                    pins.push((format!("{i:?} {pct}% {s}"), crate::pins::fnv(&c)));
                }
            }
            pins
        });
        crate::pins::check("controls/taskpane_beside_bar", &pins);
    }

    #[test]
    fn link_icons_grow_with_the_text_and_labels_clear_them() {
        crate::pins::fonts();
        const INK: u32 = 0xFF12_3456;
        let labels = ["Make a new folder", "Publish this folder to the Web", "Desktop"];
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
                            (labels.iter()).map(|&l| Row::new(l, Some(ic.clone()))).collect(),
                        )],
                        ..Default::default()
                    };
                    let r = Rect::new(0, 0, base.text.len(200), base.text.len(240));
                    let lay = layout(&tp, &text, px, r, &cm);
                    let mut unlabelled = lay.clone();
                    (unlabelled.sections[0].links.iter_mut()).for_each(|l| l.lines.clear());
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
                    for rr in lay.sections[0].links.iter().map(|l| l.row) {
                        let row = rr.scaled(s);
                        assert!(
                            (icon + ROW_PAD) * s <= row.height,
                            "{at}: the icon stands in its row"
                        );
                        let inked = (c.copy_rect(row).pixels.iter()).filter(|&&p| p == INK).count();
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
                    match pct {
                        // A band taller than its chevron, which grows by whole steps.
                        150 => hashes.push((format!("{i:?} 150% {s}"), crate::pins::fnv(&c))),
                        200 => hashes.push((format!("{i:?} {s}"), crate::pins::fnv(&c))),
                        _ => {}
                    }
                }
            }
        }
        assert_eq!(cut, Vec::new(), "(look, text size, scale, line)");
        let at = |pct| (sizes.iter()).filter(move |&&(p, _)| p == pct).map(|&(_, icon)| icon);
        assert!(at(100).all(|icon| icon == ICON));
        assert!(at(200).all(|icon| icon == 32));
        crate::pins::check("controls/taskpane_icons_200", &hashes);
    }

    #[test]
    fn a_dark_symbolic_icon_takes_the_link_ink_on_a_dark_pane() {
        use crate::icon::testing::{dark_glyph, drawn_contrast};

        crate::pins::fonts();
        let dark = crate::glass::in_mode(crate::glass::Mode::Dark);
        let looks = [
            ("blue dark", crate::interfaces::blue_theme_in(crate::blue::Variant::Blue, true)),
            ("glass dark", crate::interfaces::glass(&dark)),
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
                    draw(&mut c, &text, &theme.paint(), &tp, &lay, theme.fonts.size_px);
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
        for (name, base) in crate::interfaces::every_look_and_large() {
            let text = TextRenderer::load(&base.fonts);
            let (px, cm) = (base.fonts.size_px, base.controls());
            let r = base.text.rect(Rect::new(0, 0, 200, 120));
            let pane = |shield: bool| {
                let row =
                    |label: &str, enabled: bool| Row { enabled, shield, ..Row::new(label, None) };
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
                let slots: Vec<Rect> = (lay.sections[0].links.iter())
                    .map(|l| Rect::new(l.row.x, l.row.y, lay.icon, lay.icon).scaled(s))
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
                // The one pin of each scheme's inks on a pane.
                if s == 1 || crate::blue::Tone::pinned(&base.look) {
                    got.push((format!("{name} {s}"), crate::pins::fnv(&shielded)));
                }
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
        let h = hit(&lay, 100, HEADER0_Y + 5);
        assert_eq!(h, Hit::Header(0));
        assert_eq!(tp.click(h, &lay), Event::Toggle(0));
        assert!(!tp.sections[0].open);
        assert_eq!(tp.click(h, &lay), Event::Toggle(0));
        assert!(tp.sections[0].open);
        let h = hit(&lay, LINK_INK_X, ROW_TOPS[1] + 4);
        assert_eq!(h, Hit::Row(0, 1));
        assert_eq!(tp.click(h, &lay), Event::Row(0, 1));
        if let Body::Links(rows) = &mut tp.sections[0].body {
            rows[1].enabled = false;
        }
        assert_eq!(tp.click(h, &lay), Event::None);
        assert_eq!(hit(&lay, 100, BODY0_BORDER + 6), Hit::Nothing);
        assert_eq!(hit(&lay, 100, PANE.y + 2), Hit::Nothing);
    }

    #[test]
    fn a_link_takes_clicks_on_its_icon_and_text_but_not_the_blank_row_after() {
        let (theme, text) = renderer();
        let tp = pane();
        let px = theme.fonts.size_px;
        let lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        let y = ROW_TOPS[0] + 4;
        let ink_end = LINK_INK_X + text.measure("Make a new folder", false, px);
        assert_eq!(hit(&lay, ICON_X + 2, y), Hit::Row(0, 0));
        assert_eq!(hit(&lay, ink_end - 3, y), Hit::Row(0, 0));
        assert_eq!(hit(&lay, ink_end + 2, y), Hit::Nothing);
        assert_eq!(hit(&lay, SECTION_R - 20, y), Hit::Nothing);
        let second_line = ROW_TOPS[1] + lay.line_h + 4;
        assert_eq!(hit(&lay, LINK_INK_X + 2, second_line), Hit::Row(0, 1));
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
        assert_eq!(lay.sections[0].header, Rect::new(6, 95, 176, 23), "less margin beside the bar");
        assert!(lay.content_h > short.height);
        let mut tp2 = tp.clone();
        let mut click = |x, y| {
            let lay = layout(&tp2, &text, px, short, &ControlMetrics::CLASSIC);
            assert_eq!(tp2.click(hit(&lay, x, y), &lay), Event::Redraw);
            tp2.release();
            tp2.top
        };
        let (x, up, down) = (sb.x + 2, sb.y + 2, sb.bottom() - 2);
        assert_eq!([click(x, down), click(x, up)], [ROW_H, 0]);
        assert_eq!(click(x, up), 0, "never above the first section");
        assert_eq!(click(x, down - 20), lay.max_top(), "the track pages");
        tp2.top = 40;
        let scrolled = layout(&tp2, &text, px, short, &ControlMetrics::CLASSIC);
        assert_eq!(scrolled.sections[0].header.y, lay.sections[0].header.y - 40);
        assert_eq!(scrolled.content_h, lay.content_h);
    }

    #[test]
    fn a_held_thumb_follows_the_pointer_and_nothing_else_lights() {
        let (theme, text) = renderer();
        let mut tp = pane();
        let px = theme.fonts.size_px;
        let short = Rect::new(0, 82, 200, 200);
        let cm = ControlMetrics::CLASSIC;
        let lay = layout(&tp, &text, px, short, &cm);
        let sb = lay.scrollbar.expect("the sections do not fit");
        let link = (LINK_INK_X, ROW_TOPS[0] + 4);
        let thumb = (sb.x + 2, sb.y + ControlMetrics::CLASSIC.scroll + 4);
        assert!(tp.motion(short, link, &text, px, &cm));
        assert_eq!(tp.hot, Some((0, 0)));
        assert!(tp.motion(short, thumb, &text, px, &cm));
        assert_eq!((tp.hot, tp.bar.lit().is_some()), (None, true));

        tp.click(hit(&lay, thumb.0, thumb.1), &lay);
        tp.motion(short, link, &text, px, &cm);
        assert_eq!(tp.hot, None);
        let below = (link.0, short.bottom() + 40);
        assert!(tp.motion(short, below, &text, px, &cm), "off the bar's side it steers");
        assert_eq!((tp.top, tp.hot), (lay.max_top(), None));
        assert!(!tp.motion(short, below, &text, px, &cm));
        assert!(tp.release());
        assert!(!tp.motion(short, (link.0, 0), &text, px, &cm), "let go");
        assert_eq!(tp.top, lay.max_top());

        let mut tree = Tree::window("Folder", (200, 600));
        access(&tp, &layout(&tp, &text, px, short, &cm), &mut tree, crate::access::ROOT);
        let first = tree.find(Role::Link, "Make a new folder").expect("the first link");
        let mut shown = crate::access::Published::default();
        shown.update(tree);
        assert_eq!(shown.target(first), None, "no press lands on a link scrolled out");
        assert!(shown.reveal(first).is_some_and(|r| r.view));
    }

    #[test]
    fn a_fitting_task_pane_does_not_scroll() {
        let (theme, text) = renderer();
        let mut tp = pane();
        let px = theme.fonts.size_px;
        let lay = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        assert_eq!(lay.scrollbar, None);
        assert!(!tp.scroll(60, &lay), "a pane that fits stays put");
        tp.top = 60;
        let stale = layout(&tp, &text, px, PANE, &ControlMetrics::CLASSIC);
        assert_eq!(
            stale.sections[0].header.y, lay.sections[0].header.y,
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
            tp.click(Hit::Bar(BarHit::Forward), &lay);
        }
        let lay = layout(&tp, &text, px, short, &ControlMetrics::CLASSIC);
        let last = lay.sections.last().expect("the pane has sections").body;
        assert_eq!(last.bottom(), short.bottom() - GAP);
        tp.click(Hit::Bar(BarHit::Back), &lay);
        let back = layout(&tp, &text, px, short, &ControlMetrics::CLASSIC);
        assert_eq!(
            back.sections[0].header.y,
            lay.sections[0].header.y + SCROLL_STEP,
            "one step up moves the sections at once"
        );
        let mut c = Canvas::new(200, 400);
        draw(&mut c, &text, &theme.paint(), &tp, &back, px);
        let above = (short.y as u32 * c.width) as usize;
        assert!(c.pixels[..above].iter().all(|&p| p == 0), "nothing above the pane");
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
        let links =
            |rows: &[&str]| rows.iter().map(|r| Row::new(*r, Some(Canvas::new(16, 16)))).collect();
        let mut details_section =
            Section::lines("Details", vec![("p3".into(), true), ("File Folder".into(), false)]);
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

    #[test]
    fn accents_over_capitals_keep_their_ink_in_lines_and_links() {
        // An accent on a capital stands above the line box ("Ő" at 125%).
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
        tp.sections.push(Section::links("Collapsed Tasks", vec![Row::new("Nothing to see", None)]));
        tp.sections[3].open = false;
        let r = Rect::new(0, 0, 200, 420);
        let lay = layout(&tp, &text, theme.fonts.size_px, r, &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(200, 420);
        draw(&mut c, &text, &classic_paint(&theme.colors, 1), &tp, &lay, theme.fonts.size_px);
        crate::raster::write_preview(&c, "taskpane-preview.png");
    }
}
