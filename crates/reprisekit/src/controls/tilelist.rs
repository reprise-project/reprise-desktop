//! A list of tall rows, each an icon beside two lines of text, with optional group headers. The
//! host owns the rows; the list owns the first entry on screen, the selection and the scrollbar
//! thumb. [`layout`], [`hit`] and [`draw`] work on the entries, handing each visible row's rect to
//! the host's painter ([`draw_tile`] is the stock one).

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{
    LINE_H, ScrollHit, scrollbar_hit, scrollbar_parts, scrollbar_pos_at,
};
use crate::controls::form;
#[cfg(test)]
use crate::controls::listview;
use crate::controls::listview::{GROUP_H, GroupRule, draw_group_header, list_rule};
use crate::controls::metrics::ControlMetrics;
use crate::look::Paint;
use crate::look::widgets::item::{self, Mark};
use crate::look::widgets::{draw_field_frame, draw_focus_ring, draw_scrollbar};
use crate::pointer::{Click, DoubleClick, Lit, Pointer};
use crate::raster::{Canvas, Rect};
use crate::selection::{TypeAhead, types_ahead};
use crate::text::{Align, TextRenderer};
use crate::theme::{Color, TextUnits};
use accesskit::{NodeId, Role};

pub const TILE_H: i32 = 52;

const ICON_X: i32 = 8;
const ICON_PX: i32 = 32;
const TEXT_X: i32 = 9;
const NAME_Y: i32 = 9;
const CAPTION_Y: i32 = 28;
/// A three-line tile's step from one line's top to the next.
const LINE_STEP: i32 = 15;
const TEXT_RIGHT: i32 = 8;
const TAG_GAP: i32 = 8;
/// An empty list's message: its first line's top below the list's, and its margin to each side.
const BLANK_TOP: i32 = 24;
const BLANK_SIDE: i32 = 8;

/// A group header's title box: its top offset and height, at 100% text.
const HEADER_TITLE: (i32, i32) = (1, 19);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Header(String),
    Row(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileList {
    pub entries: Vec<Entry>,
    pub top: usize,
    pub selected: Option<usize>,
    /// A row's height at 100% text; [`layout`] grows it with the text.
    pub row_h: i32,
    /// Per row, the tile's title, which type-ahead matches.
    pub labels: Vec<String>,
    /// The letters typed on the list in a row, for type-ahead.
    pub typed: TypeAhead,
    /// Whether the selected row wears the dotted focus rectangle; the host sets it while the
    /// list holds the keyboard.
    pub focus_ring: bool,
    thumb_drag: Option<i32>,
    bars: Pointer<ScrollHit>,
    clicks: DoubleClick<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub entry: usize,
    pub rect: Rect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub inner: Rect,
    /// The entries in view from the top: `page` whole ones, then the one the list's bottom cuts.
    pub slots: Vec<Slot>,
    pub scrollbar: Option<Rect>,
    /// How many entries show whole.
    pub page: usize,
    pub thumb_min: i32,
    /// How the rows and headers grew with the text ([`ControlMetrics::text`]).
    pub text: TextUnits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Row(usize),
    Header,
    Scroll(ScrollHit),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    None,
    Redraw,
    /// `activate`: the second press on the row within the double-click time and distance (Enter's twin).
    Row {
        row: usize,
        changed: bool,
        activate: bool,
    },
}

impl TileList {
    pub fn new(row_h: i32) -> TileList {
        TileList {
            entries: Vec::new(),
            top: 0,
            selected: None,
            row_h,
            labels: Vec::new(),
            typed: TypeAhead::default(),
            focus_ring: false,
            thumb_drag: None,
            bars: Pointer::new(),
            clicks: DoubleClick::default(),
        }
    }

    pub fn rows(n: usize, row_h: i32) -> TileList {
        TileList {
            entries: (0..n).map(Entry::Row).collect(),
            ..TileList::new(row_h)
        }
    }

    fn entry_h(&self, e: &Entry, u: TextUnits) -> i32 {
        u.len(match e {
            Entry::Header(_) => GROUP_H,
            Entry::Row(_) => self.row_h,
        })
    }

    pub fn selected_row(&self) -> Option<usize> {
        match self.entries.get(self.selected?) {
            Some(Entry::Row(i)) => Some(*i),
            _ => None,
        }
    }

    pub fn select_row(&mut self, row: Option<usize>) {
        self.selected = row.and_then(|r| self.entries.iter().position(|e| *e == Entry::Row(r)));
    }

    fn max_top(&self, inner_h: i32, u: TextUnits) -> usize {
        let mut used = 0;
        for (i, e) in self.entries.iter().enumerate().rev() {
            used += self.entry_h(e, u);
            if used > inner_h {
                return i + 1;
            }
        }
        0
    }

    /// Drops a selection that is no longer a row and pulls `top` back so `rect`, its rows grown
    /// by `u`, stays full.
    pub fn clamp(&mut self, rect: Rect, u: TextUnits) {
        if self
            .selected
            .is_some_and(|i| !matches!(self.entries.get(i), Some(Entry::Row(_))))
        {
            self.selected = None;
        }
        self.top = self.top.min(self.max_top(rect.inset(2).height, u));
    }

    pub fn step(&mut self, delta: i32, rect: Rect, cm: &ControlMetrics) -> bool {
        let rows: Vec<usize> = (0..self.entries.len())
            .filter(|&i| matches!(self.entries[i], Entry::Row(_)))
            .collect();
        if rows.is_empty() {
            return false;
        }
        let at = self
            .selected
            .and_then(|s| rows.iter().position(|&i| i == s));
        let to = match at {
            Some(p) => (p as i64 + i64::from(delta)).clamp(0, rows.len() as i64 - 1) as usize,
            None => 0,
        };
        if at == Some(to) {
            return false;
        }
        self.selected = Some(rows[to]);
        self.reveal(rows[to], rect, cm);
        true
    }

    fn reveal(&mut self, i: usize, rect: Rect, cm: &ControlMetrics) {
        let want = if i > 0 && matches!(self.entries[i - 1], Entry::Header(_)) {
            i - 1
        } else {
            i
        };
        if want < self.top {
            self.top = want;
            return;
        }
        while self.top < i && !layout(self, rect, cm).whole().iter().any(|s| s.entry == i) {
            self.top += 1;
        }
    }

    /// A key on the focused list: the arrows, Home / End and the Page keys move the selection,
    /// and a typed character jumps ([`TileList::jump`]), a Space only after a first letter. False
    /// leaves the key to the host, whose access key a first letter no row starts with may be.
    pub fn key(&mut self, key: &form::Key, rect: Rect, cm: &ControlMetrics) -> bool {
        let key = match key {
            form::Key::Edit(e) => match form::flat_key(e) {
                Some(k) => k,
                None => return false,
            },
            k => k.clone(),
        };
        let typed = match key {
            form::Key::Char(c) if types_ahead(c) => Some(c),
            form::Key::Space if self.typed.under_way() => Some(' '),
            _ => None,
        };
        if let Some(c) = typed {
            return self.jump(c, rect, cm).is_some();
        }
        let page = layout(self, rect, cm).page.max(1) as i32;
        let delta = match key {
            form::Key::Up => -1,
            form::Key::Down => 1,
            form::Key::Home => i32::MIN / 2,
            form::Key::End => i32::MAX / 2,
            form::Key::PageUp => -page,
            form::Key::PageDown => page,
            _ => return false,
        };
        self.step(delta, rect, cm)
    }

    /// Type-ahead: selects the row whose [`TileList::labels`] entry starts with the letters typed
    /// so far ([`TypeAhead`]) and scrolls it in. Whether the selection changed, or None when `ch`
    /// is a first letter no row starts with.
    pub fn jump(&mut self, ch: char, rect: Rect, cm: &ControlMetrics) -> Option<bool> {
        let later = self.typed.under_way();
        let rows: Vec<(usize, usize)> = (self.entries.iter().enumerate())
            .filter_map(|(e, entry)| match entry {
                Entry::Row(r) => Some((e, *r)),
                Entry::Header(_) => None,
            })
            .collect();
        let names = rows
            .iter()
            .map(|&(_, r)| self.labels.get(r).map_or("", String::as_str));
        let from = self
            .selected
            .and_then(|s| rows.iter().position(|&(e, _)| e == s));
        match self.typed.find(names, from, ch) {
            Some(k) if Some(k) != from => {
                self.selected = Some(rows[k].0);
                self.reveal(rows[k].0, rect, cm);
                Some(true)
            }
            Some(_) => Some(false),
            None => later.then_some(false),
        }
    }

    pub fn press(&mut self, rect: Rect, at: Click, cm: &ControlMetrics) -> Press {
        let (x, y) = (at.x, at.y);
        let lay = layout(self, rect, cm);
        let h = hit(self, &lay, x, y);
        let activate = match h {
            Some(Hit::Row(entry)) => self.clicks.press(entry, at),
            _ => {
                self.clicks.reset();
                false
            }
        };
        let bar = match h {
            Some(Hit::Scroll(sh)) => Some(sh),
            _ => None,
        };
        self.bars.press(bar, bar == Some(ScrollHit::Thumb));
        match h {
            Some(Hit::Scroll(sh)) => {
                let page = lay.page as i32;
                let delta = match sh {
                    ScrollHit::Back => -1,
                    ScrollHit::Forward => 1,
                    ScrollHit::PageBack => -page,
                    ScrollHit::PageForward => page,
                    ScrollHit::Thumb => {
                        let parts = self.parts(&lay);
                        self.thumb_drag = Some(y - parts.map_or(0, |p| p.thumb.map_or(0, |t| t.y)));
                        return Press::None;
                    }
                };
                if self.scroll(delta, rect, cm.text) {
                    Press::Redraw
                } else {
                    Press::None
                }
            }
            Some(Hit::Row(entry)) => {
                let Entry::Row(row) = self.entries[entry] else {
                    return Press::None;
                };
                let changed = self.selected != Some(entry);
                self.selected = Some(entry);
                Press::Row {
                    row,
                    changed,
                    activate,
                }
            }
            Some(Hit::Header) | None => Press::None,
        }
    }

    fn parts(&self, lay: &Layout) -> Option<crate::classic::widgets::ScrollParts> {
        lay.scrollbar.map(|sb| {
            scrollbar_parts(
                sb,
                1,
                self.top,
                lay.page,
                self.entries.len(),
                false,
                lay.thumb_min,
            )
        })
    }

    pub fn drag(&mut self, rect: Rect, y: i32, cm: &ControlMetrics) -> bool {
        let Some(grab) = self.thumb_drag else {
            return false;
        };
        let lay = layout(self, rect, cm);
        let Some(parts) = self.parts(&lay) else {
            return false;
        };
        let top = scrollbar_pos_at(&parts, y - grab, lay.page, self.entries.len(), false);
        self.scroll(top as i32 - self.top as i32, rect, cm.text)
    }

    pub fn bar_lit(&self) -> Lit<ScrollHit> {
        self.bars.lit()
    }

    pub fn release(&mut self) -> bool {
        self.thumb_drag = None;
        let before = self.bars.lit();
        self.bars.release();
        self.bars.lit() != before
    }

    pub fn hover(&mut self, rect: Rect, x: i32, y: i32, cm: &ControlMetrics) -> bool {
        let lay = layout(self, rect, cm);
        let bar = match hit(self, &lay, x, y) {
            Some(Hit::Scroll(sh)) => Some(sh),
            _ => None,
        };
        self.bars.motion(bar)
    }

    pub fn leave(&mut self) -> bool {
        self.bars.leave()
    }

    /// Scrolls by `rows` entries in `rect`, its rows grown by `u`.
    pub fn scroll(&mut self, rows: i32, rect: Rect, u: TextUnits) -> bool {
        let max = self.max_top(rect.inset(2).height, u) as i64;
        let top = (self.top as i64 + i64::from(rows)).clamp(0, max) as usize;
        if top == self.top {
            return false;
        }
        self.top = top;
        true
    }
}

impl Layout {
    /// The slots that show whole.
    pub fn whole(&self) -> &[Slot] {
        &self.slots[..self.page]
    }
}

pub fn layout(list: &TileList, rect: Rect, cm: &ControlMetrics) -> Layout {
    let inner = rect.inset(2);
    let u = cm.text;
    let total: i32 = list.entries.iter().map(|e| list.entry_h(e, u)).sum();
    let scrollbar = (total > inner.height)
        .then(|| Rect::new(inner.right() - cm.scroll, inner.y, cm.scroll, inner.height));
    let row_w = inner.width - scrollbar.map_or(0, |s| s.width);
    let mut slots = Vec::new();
    let mut page = 0;
    let mut y = inner.y;
    for (i, e) in list.entries.iter().enumerate().skip(list.top) {
        if y >= inner.bottom() {
            break;
        }
        let h = list.entry_h(e, u);
        slots.push(Slot {
            entry: i,
            rect: Rect::new(inner.x, y, row_w, h),
        });
        y += h;
        if y > inner.bottom() {
            break;
        }
        page += 1;
    }
    Layout {
        inner,
        slots,
        scrollbar,
        page,
        thumb_min: cm.thumb_min,
        text: u,
    }
}

pub fn hit(list: &TileList, lay: &Layout, x: i32, y: i32) -> Option<Hit> {
    if let Some(sb) = lay.scrollbar
        && sb.contains(x, y)
    {
        let parts = scrollbar_parts(
            sb,
            1,
            list.top,
            lay.page,
            list.entries.len(),
            false,
            lay.thumb_min,
        );
        return scrollbar_hit(&parts, x, y, false).map(Hit::Scroll);
    }
    let slot = lay
        .slots
        .iter()
        .find(|s| s.rect.intersect(&lay.inner).contains(x, y))?;
    Some(match list.entries[slot.entry] {
        Entry::Header(_) => Hit::Header,
        Entry::Row(_) => Hit::Row(slot.entry),
    })
}

pub fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    list: &TileList,
    lay: &Layout,
    px: u32,
    mut row: impl FnMut(&mut Canvas, Rect, usize, bool),
) {
    let Paint { cs, .. } = *p;
    let outer = Rect::new(
        lay.inner.x - 2,
        lay.inner.y - 2,
        lay.inner.width + 4,
        lay.inner.height + 4,
    );
    c.fill_rect(outer, cs.window);
    draw_field_frame(c, &Paint { s: 1, ..*p }, outer, cs.window);
    let title_h = lay.text.len(HEADER_TITLE.1);
    let rule = GroupRule {
        y: title_h - 1,
        ..list_rule(cs)
    };
    // A look with pane faces titles a group in their heading ink, as a list does.
    let heading = (p.look.style().and_then(|st| st.panes)).map_or(cs.window_text, |pn| pn.heading);
    c.with_clip(lay.inner, |c| {
        for slot in &lay.slots {
            match &list.entries[slot.entry] {
                Entry::Header(title) => draw_group_header(
                    c,
                    text,
                    heading,
                    slot.rect,
                    title,
                    (HEADER_TITLE.0, title_h),
                    &rule,
                    px,
                    1,
                ),
                Entry::Row(i) => {
                    let selected = list.selected == Some(slot.entry);
                    row(c, slot.rect, *i, selected);
                    if selected && list.focus_ring {
                        let ink = match item::boxed(p) {
                            true => cs.window_text,
                            false => cs.hilight_text,
                        };
                        let ring = Rect::new(
                            slot.rect.x + 2,
                            slot.rect.y + 1,
                            slot.rect.width - 4,
                            slot.rect.height - 2,
                        );
                        draw_focus_ring(c, p, ring, ink);
                    }
                }
            }
        }
    });
    if let Some(sb) = lay.scrollbar {
        draw_scrollbar(
            c,
            &Paint { s: 1, ..*p },
            sb,
            list.top,
            lay.page,
            list.entries.len(),
            list.bars.lit(),
        );
    }
}

/// An empty list in `rect` showing `message` in grey, centred and wrapped inside the list's
/// margins, its top [`BLANK_TOP`] down. Lines past the list's bottom are cut, the last kept
/// ending in "...".
pub fn draw_blank(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    rect: Rect,
    cm: &ControlMetrics,
    message: &str,
    px: u32,
) {
    let empty = TileList::new(TILE_H);
    let lay = layout(&empty, rect, cm);
    draw(c, text, p, &empty, &lay, px, |_, _, _, _| {});
    let u = lay.text;
    let (side, line_h) = (u.len(BLANK_SIDE), u.len(LINE_H));
    let room = Rect::new(
        lay.inner.x + side,
        rect.y + u.len(BLANK_TOP),
        lay.inner.width - 2 * side,
        lay.inner.bottom() - rect.y - u.len(BLANK_TOP),
    );
    let fit = (room.height / line_h).max(0) as usize;
    let lines = crate::text::wrap_capped(text, message, room.width, px, false, fit);
    for (i, line) in lines.iter().enumerate() {
        let r = Rect::new(room.x, room.y + i as i32 * line_h, room.width, line_h);
        (text.pinned(line.lang)).draw(c, r, &line.text, false, p.cs.gray_text, Align::Center, px);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Tile<'a> {
    pub icon: Option<&'a Canvas>,
    pub title: &'a str,
    pub tag: &'a str,
    /// A line between the title and the caption, when not empty; the row needs room for three.
    pub detail: &'a str,
    pub caption: &'a str,
    pub greyed: bool,
}

/// Row `r`'s ground, and the ink its text takes: the window, or for a selected row the look's
/// item box 1 px in from the sides, else the highlight.
pub fn draw_ground(c: &mut Canvas, p: &Paint, r: Rect, selected: bool, greyed: bool) -> Color {
    let cs = p.cs;
    let boxed = selected && item::boxed(p);
    let lit = selected && !boxed;
    c.fill_rect(r, if lit { cs.hilight } else { cs.window });
    if boxed {
        let mark = Mark {
            selected: true,
            lead: true,
            ..Mark::default()
        };
        item::draw_item(
            c,
            p,
            Rect::new(r.x + p.s, r.y, r.width - 2 * p.s, r.height),
            mark,
        );
    }
    match (lit, greyed) {
        (true, _) => cs.hilight_text,
        (false, true) => cs.gray_text,
        (false, false) => cs.window_text,
    }
}

/// A tile in row `r`: its two lines sit where a 100% row puts them, grown by `u` and moved down by
/// half of any height the row has past [`TILE_H`]; three lines (a `detail`) are centred down the
/// row. The icon draws at its own size, centred down the row, and the text starts past it.
#[expect(clippy::too_many_arguments)]
pub fn draw_tile(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    tile: &Tile,
    selected: bool,
    px: u32,
    u: TextUnits,
) {
    let cs = p.cs;
    let line_h = u.len(LINE_H);
    let (name_y, caption_y) = if tile.detail.is_empty() {
        let extra = ((r.height - u.len(TILE_H)) / 2).max(0);
        (u.len(NAME_Y) + extra, u.len(CAPTION_Y) + extra)
    } else {
        let step = u.len(LINE_STEP);
        let top = (r.height - 2 * step - line_h) / 2;
        (top, top + 2 * step)
    };
    let ink = draw_ground(c, p, r, selected, tile.greyed);
    let mut tx = r.x + TEXT_X;
    if let Some(icon) = tile.icon {
        let icon = &*crate::icon::on_ground(icon, cs.window, cs.window_text, c.scale());
        let (iw, ih) = (
            ICON_PX.max(icon.width as i32),
            ICON_PX.max(icon.height as i32),
        );
        let iy = r.y + (r.height - ih) / 2;
        c.blit_over(r.x + ICON_X, iy, icon);
        tx = r.x + ICON_X + iw + TEXT_X;
    }
    let right = r.right() - TEXT_RIGHT;
    let mut title_right = right;
    if !tile.tag.is_empty() {
        let w = text.measure(tile.tag, false, px);
        let tag_x = right - w;
        let tr = Rect::new(tag_x, r.y + name_y, w, line_h);
        text.draw(
            c,
            text.ink_box(tr, tile.tag, false, px, c.scale()),
            tile.tag,
            false,
            ink,
            Align::Left,
            px,
        );
        title_right = tag_x - TAG_GAP;
    }
    let title = text.ellipsize(tile.title, title_right - tx, true, px);
    let tr = Rect::new(tx, r.y + name_y, title_right - tx, line_h);
    text.pinned(title.lang).draw(
        c,
        text.pinned(title.lang)
            .ink_box(tr, &title.text, true, px, c.scale()),
        &title.text,
        true,
        ink,
        Align::Left,
        px,
    );
    if !tile.detail.is_empty() {
        let detail = text.ellipsize(tile.detail, right - tx, false, px);
        let dr = Rect::new(tx, r.y + (name_y + caption_y) / 2, right - tx, line_h);
        text.pinned(detail.lang).draw(
            c,
            text.pinned(detail.lang)
                .ink_box(dr, &detail.text, false, px, c.scale()),
            &detail.text,
            false,
            ink,
            Align::Left,
            px,
        );
    }
    let caption = text.ellipsize(tile.caption, right - tx, false, px);
    let cr = Rect::new(tx, r.y + caption_y, right - tx, line_h);
    text.pinned(caption.lang).draw(
        c,
        text.pinned(caption.lang)
            .ink_box(cr, &caption.text, false, px, c.scale()),
        &caption.text,
        false,
        ink,
        Align::Left,
        px,
    );
}

/// The tile list's `access` part: a list named `name`, a header or option per entry. Returns the
/// selected option's node, else the list.
pub fn access(
    list: &TileList,
    lay: &Layout,
    tile: impl Fn(usize) -> (String, String),
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
    name: &str,
) -> NodeId {
    let mut n = access::node(Role::ListBox, lay.inner);
    n.set_label(name);
    access::focusable(&mut n, true);
    let id = tree.push(parent, key, n);
    let mut focus = id;
    for slot in &lay.slots {
        let shown = slot.rect.intersect(&lay.inner);
        match list.entries.get(slot.entry) {
            Some(Entry::Header(h)) => {
                tree.push(id, slot.entry, access::static_text(shown, h, true));
            }
            Some(Entry::Row(row)) => {
                let (title, caption) = tile(*row);
                let mut o = access::node(Role::ListBoxOption, shown);
                o.set_label(title);
                if !caption.is_empty() {
                    o.set_description(caption);
                }
                let selected = list.selected == Some(slot.entry);
                o.set_selected(selected);
                let oid = tree.push(id, slot.entry, o);
                if selected {
                    focus = oid;
                }
            }
            None => {}
        }
    }
    focus
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextRenderer;
    use crate::theme::{FontConfig, Theme};

    const BOX: Rect = Rect::new(0, 0, 396, 5 * TILE_H + 4);

    fn grouped() -> TileList {
        TileList {
            entries: vec![
                Entry::Header("Audio".into()),
                Entry::Row(0),
                Entry::Row(1),
                Entry::Header("Input".into()),
                Entry::Row(2),
            ],
            ..TileList::new(TILE_H)
        }
    }

    #[test]
    fn access_names_the_list_and_its_options() {
        use crate::access::{ROOT, Tree};
        let list = grouped();
        let lay = layout(&list, BOX, &ControlMetrics::CLASSIC);
        let mut tree = Tree::window("", (BOX.width, BOX.height));
        access(
            &list,
            &lay,
            |i| (format!("tile {i}"), String::new()),
            &mut tree,
            ROOT,
            "tiles",
            "Devices",
        );
        assert!(
            tree.find(Role::ListBox, "Devices").is_some(),
            "the list's name"
        );
        assert!(tree.find(Role::ListBoxOption, "tile 0").is_some());
    }

    #[test]
    fn a_look_with_pane_faces_titles_a_group_in_their_heading_ink() {
        for mode in crate::glass::Mode::ALL {
            let g = crate::glass::Settings {
                mode,
                ..Default::default()
            };
            let theme = crate::interfaces::theme_with(
                crate::interface::Interface::Glass,
                Default::default(),
                false,
                &g,
            );
            let text = TextRenderer::load(&theme.fonts);
            let p = theme.paint();
            let heading = p
                .look
                .style()
                .and_then(|st| st.panes)
                .expect("panes")
                .heading;
            let list = grouped();
            let lay = layout(&list, BOX, &p.look.controls_at_100());
            let mut c = Canvas::new(BOX.width as u32, BOX.height as u32);
            draw(
                &mut c,
                &text,
                &p,
                &list,
                &lay,
                theme.fonts.size_px,
                |_, _, _, _| {},
            );
            let head = lay.slots[0].rect;
            let inks = |col: Color| {
                (head.y..head.bottom())
                    .any(|y| (head.x..head.right()).any(|x| c.get(x, y) == col.argb()))
            };
            assert!(inks(heading), "{mode:?}: Audio is in the heading ink");
            assert!(
                !inks(theme.colors.window_text),
                "{mode:?}: no stem of Audio is in the text ink"
            );
        }
    }

    #[test]
    fn slots_stack_headers_and_rows_from_the_top() {
        let lay = layout(&grouped(), BOX, &ControlMetrics::CLASSIC);
        let tops: Vec<(usize, i32, i32)> = lay
            .slots
            .iter()
            .map(|s| (s.entry, s.rect.y, s.rect.height))
            .collect();
        assert_eq!(
            tops,
            [
                (0, 2, listview::GROUP_H),
                (1, 2 + 31, TILE_H),
                (2, 2 + 31 + 52, TILE_H),
                (3, 2 + 31 + 104, listview::GROUP_H),
                (4, 2 + 31 + 104 + 31, TILE_H),
            ],
            "a header is 31 px, a row 52, both from the frame's inside"
        );
        assert_eq!(lay.scrollbar, None, "218 px of entries fit in 260");
    }

    #[test]
    fn a_uniform_list_pages_by_whole_rows_and_scrolls_past_them() {
        let list = TileList::rows(7, TILE_H);
        let lay = layout(&list, BOX, &ControlMetrics::CLASSIC);
        assert_eq!(lay.page, 5, "five 52 px rows fit");
        assert_eq!(lay.slots.len(), 5);
        let sb = lay.scrollbar.expect("seven rows outgrow the box");
        assert_eq!(
            sb,
            Rect::new(
                BOX.right() - 2 - ControlMetrics::CLASSIC.scroll,
                2,
                ControlMetrics::CLASSIC.scroll,
                BOX.height - 4
            )
        );
        assert_eq!(
            lay.slots[0].rect.width,
            BOX.width - 4 - ControlMetrics::CLASSIC.scroll,
            "rows stop at the bar"
        );
    }

    #[test]
    fn a_row_the_lists_bottom_cuts_is_drawn_and_named_inside_the_list_but_not_paged() {
        use crate::access::{ROOT, Tree};
        let list = TileList::rows(4, TILE_H);
        let cut = Rect::new(0, 0, 300, 2 * TILE_H + 30 + 4);
        let cm = ControlMetrics::CLASSIC;
        let lay = layout(&list, cut, &cm);
        assert_eq!(lay.page, 2, "two rows show whole");
        assert_eq!(lay.slots.len(), 3, "and the third in part");
        assert_eq!(lay.whole().len(), 2);
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let ink = theme.colors.window_text;
        let mut c = Canvas::new(cut.width as u32, cut.height as u32 + 40);
        draw(
            &mut c,
            &text,
            &theme.paint(),
            &list,
            &lay,
            11,
            |c, r, _, _| c.fill_rect(r, ink),
        );
        let third = lay.slots[2].rect;
        assert_eq!(
            c.get(third.x + 4, third.y + 4),
            ink.argb(),
            "the cut row draws"
        );
        let below = lay.inner.bottom() + 2;
        assert!(
            (0..cut.width).all(|x| c.get(x, below) != ink.argb()),
            "but not past the list"
        );
        assert!(third.contains(third.x + 4, below));
        assert_eq!(
            hit(&list, &lay, third.x + 4, below),
            None,
            "nor hit past the list"
        );
        assert_eq!(
            hit(&list, &lay, third.x + 4, lay.inner.bottom() - 1),
            Some(Hit::Row(2))
        );
        let mut tree = Tree::window("", (cut.width, cut.height));
        access(
            &list,
            &lay,
            |i| (format!("tile {i}"), String::new()),
            &mut tree,
            ROOT,
            "t",
            "L",
        );
        let id = tree
            .find(Role::ListBoxOption, "tile 2")
            .expect("the cut row is named");
        let b = tree.get(id).and_then(|n| n.bounds()).expect("bounds");
        assert_eq!(
            b.y1 as i32,
            lay.inner.bottom(),
            "its bounds end at the list's"
        );
    }

    #[test]
    fn step_skips_headers_and_scrolls_the_row_into_view() {
        let mut list = grouped();
        let short = Rect::new(0, 0, 300, 2 * TILE_H + 4);
        assert!(
            list.step(1, short, &ControlMetrics::CLASSIC),
            "nothing picked: the first row"
        );
        assert_eq!(list.selected_row(), Some(0));
        list.step(1, short, &ControlMetrics::CLASSIC);
        list.step(1, short, &ControlMetrics::CLASSIC);
        assert_eq!(list.selected_row(), Some(2), "the Input header is skipped");
        let lay = layout(&list, short, &ControlMetrics::CLASSIC);
        assert!(
            lay.slots.iter().any(|s| s.entry == 4),
            "the picked row is on screen"
        );
        assert!(
            !list.step(1, short, &ControlMetrics::CLASSIC),
            "the last row stays picked"
        );
    }

    #[test]
    fn letters_typed_together_jump_by_the_titles_prefix_past_the_headers() {
        let mut list = grouped();
        list.labels = ["Headphones", "Headset", "Keyboard"]
            .map(String::from)
            .into();
        let short = Rect::new(0, 0, 300, 2 * TILE_H + 4);
        let cm = &ControlMetrics::CLASSIC;
        let typed = form::Key::Edit(crate::textedit::EditKey::Insert("k".into()));
        assert!(list.key(&typed, short, cm), "a typed letter");
        assert_eq!(list.selected_row(), Some(2), "past the Input header");
        let lay = layout(&list, short, cm);
        assert!(lay.slots.iter().any(|s| s.entry == 4), "scrolled in");
        list.typed = TypeAhead::default();
        for c in "heads".chars() {
            list.key(&form::Key::Char(c), short, cm);
        }
        assert_eq!(list.selected_row(), Some(1), "\"heads\" is Headset");
        for key in [form::Key::Char('z'), form::Key::Space] {
            assert!(list.key(&key, short, cm), "{key:?} in a name");
        }
        list.typed = TypeAhead::default();
        assert!(!list.key(&form::Key::Space, short, cm));
        assert!(
            !list.key(&form::Key::Char('z'), short, cm),
            "no title starts with z"
        );
        assert_eq!(list.selected_row(), Some(1));
    }

    fn click(x: i32, y: i32, time: u32) -> Click {
        Click {
            x,
            y,
            time,
            double_ms: 500,
        }
    }

    fn row(row: usize, changed: bool, activate: bool) -> Press {
        Press::Row {
            row,
            changed,
            activate,
        }
    }

    #[test]
    fn a_press_picks_a_row_and_a_header_picks_nothing() {
        let mut list = grouped();
        let cm = &ControlMetrics::CLASSIC;
        assert_eq!(
            list.press(BOX, click(40, 2 + 5, 0), cm),
            Press::None,
            "the Audio header"
        );
        let y = 2 + 31 + 52 + 10;
        assert_eq!(list.press(BOX, click(40, y, 1000), cm), row(1, true, false));
        assert_eq!(
            list.press(BOX, click(40, y, 2000), cm),
            row(1, false, false)
        );
    }

    #[test]
    fn a_second_press_on_the_row_in_time_and_place_activates_it() {
        let mut list = grouped();
        let cm = &ControlMetrics::CLASSIC;
        let y = 2 + 31 + 52 + 10;
        list.press(BOX, click(40, y, 1000), cm);
        assert_eq!(
            list.press(BOX, click(43, y + 3, 1400), cm),
            row(1, false, true)
        );
        assert_eq!(
            list.press(BOX, click(43, y + 3, 1450), cm),
            row(1, false, false),
            "a third press starts over"
        );

        let next = y + 31 + 52;
        list.press(BOX, click(40, y, 3000), cm);
        assert_eq!(
            list.press(BOX, click(40, next, 3100), cm),
            row(2, true, false),
            "another row"
        );
        list.press(BOX, click(40, y, 5000), cm);
        assert_eq!(
            list.press(BOX, click(40, y, 5500), cm),
            row(1, false, false),
            "too slow"
        );
        list.press(BOX, click(40, y, 7000), cm);
        assert_eq!(
            list.press(BOX, click(45, y, 7100), cm),
            row(1, false, false),
            "too far"
        );
        list.press(BOX, click(40, y, 9000), cm);
        list.press(BOX, click(40, 2 + 5, 9100), cm);
        assert_eq!(
            list.press(BOX, click(40, y, 9200), cm),
            row(1, false, false),
            "a press elsewhere breaks the pair"
        );
    }

    #[test]
    fn clamp_drops_a_selection_that_is_gone_and_pulls_top_back() {
        let mut list = TileList::rows(9, TILE_H);
        list.top = 4;
        list.select_row(Some(8));
        list.entries.truncate(3);
        list.clamp(BOX, TextUnits::ONE);
        assert_eq!(list.top, 0);
        assert_eq!(list.selected, None);
    }

    /// At 150% and 200% rows and headers grow with the text, hits and the page follow them,
    /// the header's rule moves under its taller title and a tile's lines move down its row while
    /// the icon keeps its 32 px, centred.
    #[test]
    fn grown_text_grows_rows_headers_and_tile_lines() {
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &Theme::default().colors;
        for (pct, px) in [(150, 17), (200, 22)] {
            let u = TextUnits::new(px, 11);
            let cm = ControlMetrics::CLASSIC.grown(u);
            let (row_h, head_h) = (u.len(TILE_H), u.len(listview::GROUP_H));
            let tall = Rect::new(0, 0, 396, 2 * head_h + 3 * row_h + 4);
            let mut list = grouped();
            let lay = layout(&list, tall, &cm);
            let tops: Vec<(i32, i32)> = lay
                .slots
                .iter()
                .map(|s| (s.rect.y, s.rect.height))
                .collect();
            assert_eq!(
                tops,
                [
                    (2, head_h),
                    (2 + head_h, row_h),
                    (2 + head_h + row_h, row_h),
                    (2 + head_h + 2 * row_h, head_h),
                    (2 + 2 * head_h + 2 * row_h, row_h),
                ],
                "{pct}%"
            );
            assert_eq!(
                lay.scrollbar, None,
                "{pct}%: the grown entries fill the box"
            );
            let short = Rect::new(0, 0, 396, 2 * row_h + 4);
            assert_eq!(
                layout(&TileList::rows(5, TILE_H), short, &cm).page,
                2,
                "{pct}%"
            );
            let y = 2 + head_h + row_h + row_h / 2;
            assert_eq!(
                list.press(tall, click(40, y, 0), &cm),
                row(1, true, false),
                "{pct}%"
            );

            let mut c = Canvas::new(tall.width as u32, tall.height as u32);
            draw(
                &mut c,
                &text,
                &crate::paint::classic_paint(cs, 1),
                &list,
                &lay,
                px,
                |_, _, _, _| {},
            );
            let rule = 2 + u.len(HEADER_TITLE.1) - 1;
            assert_ne!(c.get(2, rule), cs.window.argb(), "{pct}%: the rule");
            assert_eq!(
                c.get(2, rule - 1),
                cs.window.argb(),
                "{pct}%: above the rule"
            );

            let mut icon = Canvas::new(32, 32);
            icon.fill_rect(icon.bounds(), cs.hilight);
            let r = Rect::new(0, 0, 300, row_h);
            let mut c = Canvas::new(300, row_h as u32);
            let tile = Tile {
                icon: Some(&icon),
                title: "Mouse",
                tag: "",
                detail: "",
                caption: "Connected",
                greyed: false,
            };
            draw_tile(
                &mut c,
                &text,
                &crate::paint::classic_paint(cs, 1),
                r,
                &tile,
                false,
                px,
                u,
            );
            let iy = (row_h - 32) / 2;
            assert_eq!(
                c.get(ICON_X, iy),
                cs.hilight.argb(),
                "{pct}%: the icon's top"
            );
            assert_eq!(c.get(ICON_X + 31, iy + 31), cs.hilight.argb(), "{pct}%");
            assert_ne!(c.get(ICON_X + 32, iy + 31), cs.hilight.argb(), "{pct}%");
            let tx = ICON_X + 32 + TEXT_X;
            let ink_rows: Vec<i32> = (0..row_h)
                .filter(|&y| (tx..300).any(|x| c.get(x, y) == cs.window_text.argb()))
                .collect();
            let (first, last) = (ink_rows[0], *ink_rows.last().unwrap());
            assert!(
                first >= u.len(NAME_Y),
                "{pct}%: the title starts in its grown line"
            );
            assert!(
                last >= u.len(CAPTION_Y) && last < u.len(CAPTION_Y) + u.len(LINE_H),
                "{pct}%: the caption ends in its grown line"
            );
        }
    }

    /// A tile's title, tag and caption keep their ink at every text size and at scale 2: bold
    /// "Memory" and a caption's brackets reach past the grown 13 px line.
    #[test]
    fn tiles_keep_their_ink_at_every_text_size_and_scale() {
        use crate::theme::text_px;
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &Theme::default().colors;
        let tile = Tile {
            icon: None,
            title: "Memory",
            tag: "(jy)|",
            detail: "",
            caption: "2.0 GB/8.0 GB (25%) [Qj]|",
            greyed: false,
        };
        let mut cut = Vec::new();
        for pct in [100, 125, 150, 175, 200] {
            let px = text_px(11, pct);
            let u = TextUnits::new(px, 11);
            let r = Rect::new(0, 0, u.len(400), u.len(TILE_H));
            for s in [1, 2] {
                for selected in [false, true] {
                    let mut c = Canvas::with_scale(r.width as u32, r.height as u32, s);
                    let ((), cuts) = crate::pins::clipped_ink(|| {
                        draw_tile(
                            &mut c,
                            &text,
                            &crate::paint::classic_paint(cs, 1),
                            r,
                            &tile,
                            selected,
                            px,
                            u,
                        );
                    });
                    cut.extend(
                        cuts.into_iter()
                            .filter(|c| c.rows > 0)
                            .map(|c| (pct, s, selected, c.text, c.rows)),
                    );
                }
            }
        }
        assert_eq!(
            cut,
            Vec::new(),
            "(text size, scale, selected, line, ink rows cut)"
        );
    }

    #[test]
    fn a_detail_line_sits_between_the_title_and_the_caption() {
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let cs = &theme.colors;
        let px = theme.fonts.size_px;
        let mut got = Vec::new();
        for s in [1, 2] {
            let r = Rect::new(0, 0, 220, 58);
            let mut c = Canvas::with_scale(220, 58, s);
            let tile = Tile {
                icon: None,
                title: "Disk 0 (nvme0n1)",
                tag: "",
                detail: "Disk Model 2000",
                caption: "7%",
                greyed: false,
            };
            let p = crate::paint::classic_paint(cs, 1);
            draw_tile(&mut c, &text, &p, r, &tile, false, px, TextUnits::ONE);
            got.push((format!("detail @{s}"), crate::pins::hash(&c)));
            if s != 1 {
                continue;
            }
            let inked: Vec<bool> = (0..58)
                .map(|y| (0..220).any(|x| c.get(x, y) != cs.window.argb()))
                .collect();
            let mut bands: Vec<(i32, i32)> = Vec::new();
            for (y, on) in inked.iter().enumerate() {
                let y = y as i32;
                match bands.last_mut() {
                    Some(last) if *on && last.1 == y - 1 => last.1 = y,
                    _ if *on => bands.push((y, y)),
                    _ => {}
                }
            }
            assert_eq!(bands.len(), 3, "three lines of ink, {bands:?}");
            let (top, bottom) = (bands[0].0, 57 - bands[2].1);
            assert!(
                (top - bottom).abs() <= 3,
                "centred down the row, {top} above and {bottom} below"
            );
        }
        crate::pins::check("controls/tilelist_detail", &got);
    }

    #[test]
    fn draw_tile_ellipsizes_a_long_title() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let cs = &theme.colors;
        let px = theme.fonts.size_px;
        let r = Rect::new(0, 0, 160, TILE_H);
        let mut c = Canvas::new(160, TILE_H as u32);
        let tile = Tile {
            icon: None,
            title: "An extremely long device name that cannot fit",
            tag: "",
            detail: "",
            caption: "Connected",
            greyed: false,
        };
        draw_tile(
            &mut c,
            &text,
            &crate::paint::classic_paint(cs, 1),
            r,
            &tile,
            false,
            px,
            TextUnits::ONE,
        );
        let window = cs.window.argb();
        for x in 160 - TEXT_RIGHT..160 {
            for y in NAME_Y..NAME_Y + 13 {
                assert_eq!(c.get(x, y), window, "({x}, {y}) is background");
            }
        }
    }

    /// A 64 px picture in a 200% row is centred down it and the title starts 9 px past it; a
    /// 16 px one keeps the 32 px slot.
    #[test]
    fn a_grown_picture_widens_its_slot() {
        use crate::theme::Color;
        const RED: Color = Color::rgb(255, 0, 0);
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let cs = &theme.colors;
        let u = TextUnits::new(22, 11);
        let h = u.len(TILE_H);
        let first_ink = |side: u32| {
            let mut icon = Canvas::new(side, side);
            icon.fill_rect(icon.bounds(), RED);
            let tile = Tile {
                icon: Some(&icon),
                title: "Jo",
                tag: "",
                detail: "",
                caption: "",
                greyed: false,
            };
            let mut c = Canvas::new(300, h as u32);
            draw_tile(
                &mut c,
                &text,
                &crate::paint::classic_paint(cs, 1),
                Rect::new(0, 0, 300, h),
                &tile,
                false,
                22,
                u,
            );
            let red_top = (0..h).find(|&y| c.get(ICON_X, y) == RED.argb());
            let ink_x = (0..300).find(|&x| (0..h).any(|y| c.get(x, y) == cs.window_text.argb()));
            (red_top, ink_x)
        };
        let (top, ink) = first_ink(64);
        assert_eq!(top, Some((h - 64) / 2), "centred down the row");
        assert!(
            ink.is_some_and(|x| x >= ICON_X + 64 + TEXT_X),
            "title at {ink:?}"
        );
        let (_, ink) = first_ink(16);
        assert!(
            ink.is_some_and(|x| (ICON_X + ICON_PX + TEXT_X..ICON_X + 64).contains(&x)),
            "a small icon's title at {ink:?}"
        );
    }

    #[test]
    fn a_selected_tile_fills_with_hilight_and_inks_hilight_text() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let cs = &theme.colors;
        let r = Rect::new(0, 0, 200, TILE_H);
        let mut c = Canvas::new(200, TILE_H as u32);
        let tile = Tile {
            icon: None,
            title: "Mouse",
            tag: "",
            detail: "",
            caption: "",
            greyed: false,
        };
        draw_tile(
            &mut c,
            &text,
            &crate::paint::classic_paint(cs, 1),
            r,
            &tile,
            true,
            theme.fonts.size_px,
            TextUnits::ONE,
        );
        assert_eq!(
            c.get(199, 1),
            cs.hilight.argb(),
            "the row fills with hilight"
        );
        let inked = (0..200)
            .flat_map(|x| (NAME_Y..NAME_Y + 13).map(move |y| (x, y)))
            .any(|(x, y)| c.get(x, y) == cs.hilight_text.argb());
        assert!(inked, "the title is drawn in hilight_text");
    }

    /// Under Glass, light and dark, a selected tile stands in the list's item box 1 px in from
    /// the row's sides with its text in the window's ink, and nothing takes the highlight.
    #[test]
    fn a_glass_selected_tile_stands_in_the_item_box() {
        use crate::glass::{Mode, Settings};
        use crate::interface::Interface;
        use crate::interfaces::{theme_for, theme_with};
        let dark = Settings {
            mode: Mode::Dark,
            ..Settings::default()
        };
        let tile = Tile {
            icon: None,
            title: "Mouse",
            tag: "",
            detail: "",
            caption: "Connected",
            greyed: false,
        };
        let r = Rect::new(0, 0, 200, TILE_H);
        let mid = TILE_H / 2;
        let mut got = Vec::new();
        for (name, theme) in [
            ("light", theme_for(Interface::Glass)),
            (
                "dark",
                theme_with(Interface::Glass, Default::default(), false, &dark),
            ),
        ] {
            for s in [1, 2] {
                let theme = theme.scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let p = Paint {
                    s: 1,
                    ..theme.paint()
                };
                let cs = &theme.colors;
                for selected in [false, true] {
                    let mut c = Canvas::with_scale(r.width as u32, r.height as u32, s);
                    draw_tile(
                        &mut c,
                        &text,
                        &p,
                        r,
                        &tile,
                        selected,
                        theme.fonts.size_px,
                        TextUnits::ONE,
                    );
                    let state = if selected { "selected" } else { "rest" };
                    got.push((format!("{name} {s} {state}"), crate::pins::hash(&c)));
                    let has = |ink: Color| c.pixels.contains(&ink.argb());
                    assert!(!has(cs.hilight), "{name} {s} {state}: no highlight");
                    assert!(has(cs.window_text), "{name} {s} {state}: the text's ink");
                    assert_eq!(
                        c.get(0, mid),
                        cs.window.argb(),
                        "{name} {s} {state}: the side"
                    );
                    assert_eq!(
                        c.get(1, mid) != cs.window.argb(),
                        selected,
                        "{name} {s} {state}: the box's edge 1 px in"
                    );
                }
            }
        }
        crate::pins::check("controls/tilelist_glass", &got);
    }

    /// The selected row wears the dotted ring only while the host says the list holds the
    /// keyboard: in the highlight's text ink in Classic, in the window's ink in the item box.
    #[test]
    fn the_focus_ring_rings_the_selected_row_only_while_set() {
        use crate::interface::Interface;
        use crate::interfaces::theme_for;
        let mut got = Vec::new();
        for (name, theme, boxed) in [
            ("classic", Theme::default(), false),
            ("blue", theme_for(Interface::Blue), false),
            ("glass", theme_for(Interface::Glass), true),
        ] {
            for s in [1, 2] {
                let theme = theme.scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let p = Paint {
                    s: 1,
                    ..theme.paint()
                };
                let cs = &theme.colors;
                let ink = if boxed {
                    cs.window_text
                } else {
                    cs.hilight_text
                };
                let mut list = TileList {
                    selected: Some(1),
                    ..grouped()
                };
                let lay = layout(&list, BOX, &theme.controls());
                let row = lay.slots[1].rect;
                let mut shots = Vec::new();
                for ring in [false, true] {
                    list.focus_ring = ring;
                    let mut c = Canvas::with_scale(BOX.width as u32, BOX.height as u32, s);
                    draw(
                        &mut c,
                        &text,
                        &p,
                        &list,
                        &lay,
                        theme.fonts.size_px,
                        |c, r, _, sel| {
                            draw_ground(c, &p, r, sel, false);
                        },
                    );
                    let dot = |x: i32, y: i32| c.get(x, y) == ink.argb();
                    let (x0, y0) = (row.x + 2, row.y + 1);
                    assert_eq!(
                        dot(x0, y0),
                        ring,
                        "{name} {s} ring {ring}: the top-left dot"
                    );
                    assert!(
                        !dot(x0 + 1, y0),
                        "{name} {s} ring {ring}: a gap between dots"
                    );
                    got.push((format!("{name} {s} ring {ring}"), crate::pins::hash(&c)));
                    shots.push(c.pixels);
                }
                assert_ne!(shots[0], shots[1], "{name} {s}: the ring shows");
                let dw = (BOX.width * s) as usize;
                let inside = row.scaled(s);
                for (i, (a, b)) in shots[0].iter().zip(&shots[1]).enumerate() {
                    let (x, y) = ((i % dw) as i32, (i / dw) as i32);
                    assert!(
                        a == b || inside.contains(x, y),
                        "{name} {s}: ({x}, {y}) outside the selected row changed"
                    );
                }
            }
        }
        crate::pins::check("controls/tilelist_focus", &got);
    }

    #[test]
    fn a_blue_tile_lists_bar_lights_hot_and_pressed() {
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Blue);
        let cm = theme.look.controls_at_100();
        let text = TextRenderer::load(&crate::theme::FontConfig::default());
        let mut list = TileList::rows(30, 40);
        let r = Rect::new(0, 0, 200, 160);
        let sb = layout(&list, r, &cm)
            .scrollbar
            .expect("30 rows overflow the list");
        let (x, y) = (sb.x + 8, sb.y + 2);
        let drawn = |list: &TileList| {
            let mut c = Canvas::new(200, 160);
            draw(
                &mut c,
                &text,
                &theme.paint(),
                list,
                &layout(list, r, &cm),
                11,
                |_, _, _, _| {},
            );
            c.get(x, y)
        };
        assert!(list.hover(r, x, y, &cm));
        assert_eq!(
            drawn(&list),
            crate::look::styled::fixture::blue_pixel(
                crate::style::Part::ScrollArrowUp,
                crate::style::State::Hot,
                8,
                2
            ),
            "the hot up arrow"
        );
        list.press(r, click(x, y, 0), &cm);
        assert_eq!(
            drawn(&list),
            crate::look::styled::fixture::blue_pixel(
                crate::style::Part::ScrollArrowUp,
                crate::style::State::Pressed,
                8,
                2
            ),
            "the held up arrow"
        );
        assert!(list.release(), "back to hot");
        assert!(list.leave());
        assert_eq!(
            drawn(&list),
            crate::look::styled::fixture::blue_pixel(
                crate::style::Part::ScrollArrowUp,
                crate::style::State::Normal,
                8,
                2
            ),
            "the up arrow at rest"
        );
    }

    #[test]
    fn a_blank_message_wider_than_the_list_wraps_inside_its_margins() {
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let cs = &theme.colors;
        let (w, h) = (200, 120);
        let mut c = Canvas::new(w as u32, h as u32);
        draw_blank(
            &mut c,
            &text,
            &crate::paint::classic_paint(cs, 1),
            Rect::new(0, 0, w, h),
            &theme.controls(),
            "The accounts could not be read. Is AccountsService installed?",
            theme.fonts.size_px,
        );
        let inner = Rect::new(0, 0, w, h).inset(2);
        let inked = |x: i32, y: i32| c.get(x, y) != cs.window.argb();
        let cols: Vec<i32> = (inner.x..inner.right())
            .filter(|&x| (inner.y..inner.bottom()).any(|y| inked(x, y)))
            .collect();
        let (left, right) = (cols[0], *cols.last().unwrap());
        assert!(
            left >= inner.x + BLANK_SIDE && right < inner.right() - BLANK_SIDE,
            "the text stays {BLANK_SIDE} px inside the list, inked from {left} to {right}"
        );
        assert!(
            (left - inner.x - (inner.right() - 1 - right)).abs() <= 3,
            "the text is centred, inked from {left} to {right}"
        );
        let rows: Vec<i32> = (inner.y..inner.bottom())
            .filter(|&y| (inner.x..inner.right()).any(|x| inked(x, y)))
            .collect();
        let (first, last) = (rows[0], *rows.last().unwrap());
        assert!(
            first >= BLANK_TOP,
            "the first line starts at {BLANK_TOP}, inked from {first}"
        );
        assert!(last - first > LINE_H, "the message takes two lines");
        crate::pins::check(
            "controls/tilelist_blank",
            &[("blank".into(), crate::pins::hash(&c))],
        );
    }

    #[test]
    fn a_blank_message_keeps_to_the_lines_that_fit() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let cs = &theme.colors;
        let p = crate::paint::classic_paint(cs, 1);
        let r = Rect::new(0, 0, 80, 64);
        let blank = |line: &str| {
            let mut c = Canvas::new(r.width as u32, r.height as u32);
            draw_blank(
                &mut c,
                &text,
                &p,
                r,
                &theme.controls(),
                line,
                theme.fonts.size_px,
            );
            c
        };
        let (plain, long) = (blank(""), blank(&"word ".repeat(40)));
        let inner = r.inset(2);
        let room = Rect::new(
            inner.x + BLANK_SIDE,
            BLANK_TOP,
            inner.width - 2 * BLANK_SIDE,
            inner.bottom() - BLANK_TOP,
        );
        for y in 0..r.height {
            for x in (0..r.width).filter(|&x| !room.contains(x, y)) {
                assert_eq!(
                    long.get(x, y),
                    plain.get(x, y),
                    "({x}, {y}) is the bare list"
                );
            }
        }
        assert_ne!(
            crate::pins::hash(&long),
            crate::pins::hash(&plain),
            "the message draws"
        );
    }
}
