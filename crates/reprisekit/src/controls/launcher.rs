//! The application launcher: a panel with a 32 px icon, a one-line field and a list of matches.
//! The field completes the top match inline, keeping the typed casing, with the completed tail
//! selected so the next key replaces it.
//!
//! [`Launcher::lines`] orders the list: the calculator's answer, the programs, then the windows,
//! settings and found sections under headings, which the arrows step over. The host can put the
//! windows or settings before the programs, or the programs last. In a work area smaller than the
//! panel it narrows and scrolls ([`Launcher::fit`], [`settle`]). Under a look with glass the parts
//! are those of the Start menu's search ([`crate::startpanel::search`]).
//!
//! The host works out the rows and hands them back through [`Launcher::set_matches`] and
//! [`Launcher::set_found`].

use crate::access::accesskit;
use crate::classic::widgets::{BarHit, ROW_H as FIELD_H};
use crate::completion::Inline;
use crate::controls::listbox::{self, ListBox, RULE_GAP};
use crate::controls::scrollbar::{RowBar, RowScroll};
use crate::controls::searchfield::{self, SearchField};
use crate::keys::Key;
use crate::look::panel;
use crate::look::widgets::draw_scrollbar;
use crate::raster::{Canvas, Rect};
use crate::startpanel::layout::{GROUP_GAP, HEADER_H, RESULT_H};
use crate::startpanel::no_results;
use crate::startpanel::search;
use crate::style::{Part, State, Style};
use crate::text::TextRenderer;
use crate::textedit::{Caret, FieldPress, Preedit, TextEdit};
use crate::theme::{TextUnits, Theme};

pub const MAX_ROWS: usize = 8;
pub const MAX_SETTINGS: usize = 4;
pub const MAX_FILES: usize = 8;
pub const MAX_WINDOWS: usize = 5;
pub fn windows_heading() -> String {
    tr!("launcher-windows-heading")
}
pub fn programs_heading() -> String {
    tr!("launcher-programs-heading")
}
pub fn settings_heading() -> String {
    tr!("launcher-settings-heading")
}
pub fn search() -> String {
    tr!("searchfield-cue")
}

/// `detail` is empty or tells an app from another of its name, what a setting matched, a file's
/// folder or what a program's result describes. `icon` is [`row_icon_px`] wide.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub name: String,
    pub detail: String,
    pub icon: Option<Canvas>,
    /// A message in place of hits, which its heading does not count.
    pub note: bool,
}

/// At most [`MAX_FILES`] rows.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub heading: String,
    pub rows: Vec<Row>,
}

/// What the host finds for the query without waiting, each list best first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Matches {
    pub calc: Option<Row>,
    pub windows: Vec<Row>,
    /// The windows go above the app rows, take the highlight and keep the field from being
    /// completed.
    pub windows_first: bool,
    pub apps: Vec<Row>,
    /// Every app row holds the query's letters only scattered over its name, from no word's start
    /// on: such rows go below all others.
    pub loose: bool,
    pub settings: Vec<Row>,
    /// As `windows_first`.
    pub settings_first: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Calc,
    Window(usize),
    App(usize),
    Setting(usize),
    /// Row `.1` of found section `.0`.
    Found(usize, usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Line {
    Row(Pick),
    /// The title and how many hits are under it.
    Heading(String, usize),
    /// [`no_results`], when nothing matches.
    NoMatch,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Launcher {
    /// Private because `inline`'s tail indexes into its text: every write goes through `key`
    /// or `paste`.
    field: SearchField,
    /// The rows of [`Launcher::lines`]; the selection is never on a heading.
    pub list: ListBox,
    pub icons: Vec<Option<Canvas>>,
    matches: Matches,
    found: Vec<Section>,
    /// The top match's tail shown in `edit`.
    inline: Inline,
    /// Logical (width, height), see [`Launcher::fit`].
    room: Option<(i32, i32)>,
    /// The highlight moved since [`settle`] last scrolled it into view.
    reveal: bool,
    bar: RowBar,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    /// `query()` changed: call `set_matches` (and `set_found` when found rows come in).
    QueryChanged,
    Launch(Pick),
    /// Ctrl+Enter on found row `.1` of section `.0`: a file's folder, a result's program.
    OpenContainer(usize, usize),
    Context(Pick),
    Close,
}

impl Launcher {
    pub fn new() -> Self {
        let mut field = SearchField::default();
        field.edit.set_cue("");
        Launcher {
            field,
            list: ListBox::new(Vec::new(), None),
            icons: Vec::new(),
            matches: Matches::default(),
            found: Vec::new(),
            inline: Inline::default(),
            room: None,
            reveal: false,
            bar: RowBar::default(),
        }
    }

    /// The work area, logical. Narrower than the panel, the field and list narrow; shorter, the
    /// list scrolls.
    pub fn fit(&mut self, room: (i32, i32)) {
        self.room = Some(room);
    }

    pub fn query(&self) -> &str {
        self.inline.query(&self.field.edit)
    }

    pub fn edit(&self) -> &TextEdit {
        &self.field.edit
    }

    /// `act` gets the field and the byte at device `x` on the panel drawn at `theme`'s scale.
    pub fn in_field(
        &mut self,
        theme: &Theme,
        text: &TextRenderer,
        x: i32,
        act: impl FnOnce(&mut TextEdit, &mut FieldPress, usize),
    ) -> Event {
        let before = self.query().to_string();
        let field = layout(self, theme).field;
        match theme.look.style().filter(|_| panel::glass(theme).is_some()) {
            Some(style) => {
                let g = search::Grow { s: theme.scale, u: theme.text };
                let (r, face) = (field.scaled(g.s), crate::look::caption_text(style));
                let at = self.field.caret_at(search::typed(r, g), x, &face, g.px(search::TEXT_PX));
                act(&mut self.field.edit, &mut self.field.press, at);
            }
            None => self.field.act_at(field, theme, text, x, act),
        }
        self.inline.settle(&mut self.field.edit);
        if self.query() == before { Event::None } else { Event::QueryChanged }
    }

    /// See [`TextEdit::settle_pick`].
    pub fn settle_pick(&mut self) -> Option<String> {
        self.field.edit.settle_pick()
    }

    fn lines(&self) -> Vec<Line> {
        fn put(v: &mut Vec<Line>, title: Option<String>, n: usize, pick: impl Fn(usize) -> Pick) {
            if n > 0 {
                v.extend(title.map(|t| Line::Heading(t, n)));
                v.extend((0..n).map(|i| Line::Row(pick(i))));
            }
        }
        let m = &self.matches;
        let apps = |v: &mut Vec<Line>| {
            let headed = v.iter().any(|l| matches!(l, Line::Heading(..)));
            put(v, headed.then(programs_heading), m.apps.len(), Pick::App);
        };
        let mut v = Vec::new();
        put(&mut v, None, m.calc.iter().len(), |_| Pick::Calc);
        for first in [true, false] {
            if m.windows_first == first {
                put(&mut v, Some(windows_heading()), m.windows.len(), Pick::Window);
            }
            if m.settings_first == first {
                put(&mut v, Some(settings_heading()), m.settings.len(), Pick::Setting);
            }
            if first && !m.loose {
                apps(&mut v);
            }
        }
        for (s, section) in self.found.iter().enumerate() {
            if !section.rows.is_empty() {
                let hits = section.rows.iter().filter(|r| !r.note).count();
                v.push(Line::Heading(section.heading.clone(), hits));
            }
            put(&mut v, None, section.rows.len(), |i| Pick::Found(s, i));
        }
        if m.loose {
            apps(&mut v);
        }
        if v.is_empty() && !self.query().is_empty() {
            v.push(Line::NoMatch);
        }
        v
    }

    fn row(&mut self, p: Pick) -> Option<&mut Row> {
        match p {
            Pick::Calc => self.matches.calc.as_mut(),
            Pick::Window(i) => self.matches.windows.get_mut(i),
            Pick::App(i) => self.matches.apps.get_mut(i),
            Pick::Setting(i) => self.matches.settings.get_mut(i),
            Pick::Found(s, i) => self.found.get_mut(s)?.rows.get_mut(i),
        }
    }

    fn line_of(&self, p: Pick) -> Option<usize> {
        self.lines().iter().position(|l| *l == Line::Row(p))
    }

    /// Line `i`'s title and how many hits are under it, if it is a heading.
    fn heading(&self, i: usize) -> Option<(String, usize)> {
        match self.lines().into_iter().nth(i)? {
            Line::Heading(title, rows) => Some((title, rows)),
            _ => None,
        }
    }

    pub fn pick(&self, i: usize) -> Option<Pick> {
        match self.lines().get(i) {
            Some(Line::Row(p)) => Some(*p),
            _ => None,
        }
    }

    pub fn picked(&self) -> Option<Pick> {
        self.list.selected.and_then(|i| self.pick(i))
    }

    /// Steps over a heading.
    fn step(&mut self, delta: i64) {
        let n = self.list.items.len();
        let before = self.list.selected;
        self.list.step(delta, n);
        let on_heading = |l: &Self| l.list.selected.is_some_and(|i| l.pick(i).is_none());
        if on_heading(self) {
            self.list.step(delta, n);
            if on_heading(self) {
                self.list.selected = before;
            }
        }
        self.reveal = true;
    }

    /// Highlights row `keep` if it is still a row, else the first.
    fn rebuild(&mut self, keep: Option<usize>) {
        let lines = self.lines();
        let (mut items, mut icons, mut detail) = (vec![], vec![], vec![]);
        for line in &lines {
            let row = match line {
                Line::Heading(title, _) => Row { name: title.clone(), ..Row::default() },
                Line::NoMatch => Row { name: no_results(), ..Row::default() },
                Line::Row(p) => self.row(*p).cloned().unwrap_or_default(),
            };
            items.push(row.name);
            icons.push(row.icon);
            detail.push(row.detail);
        }
        let first = lines.iter().position(|l| matches!(l, Line::Row(_)));
        let selected = keep.filter(|&i| self.pick(i).is_some()).or(first);
        self.list = ListBox::new(items, selected);
        self.list.greyed = lines.iter().map(|l| matches!(l, Line::NoMatch)).collect();
        self.list.notes = lines.iter().map(|l| matches!(l, Line::Heading(..))).collect();
        self.list.detail = detail;
        self.icons = icons;
        self.reveal = true;
    }

    /// The answer to `QueryChanged`; found rows stay until `set_found`. Completes the field from
    /// the first app row when it tops the list and starts with the query ignoring case.
    pub fn set_matches(&mut self, mut m: Matches) {
        m.windows.truncate(MAX_WINDOWS);
        m.apps.truncate(MAX_ROWS);
        m.settings.truncate(MAX_SETTINGS);
        self.matches = m;
        self.rebuild(None);
        let query = self.query().to_string();
        let top = match self.pick(0) {
            Some(Pick::App(0)) => self.list.items[0].clone(),
            _ => String::new(),
        };
        let completes = self.inline.completing()
            && !query.is_empty()
            && top.len() > query.len()
            && top.to_lowercase().starts_with(&query.to_lowercase());
        if completes {
            // The prefix matched ignoring case, so its byte length may be no char boundary in
            // `top`: count chars instead.
            let n = query.chars().count();
            let split = top.char_indices().nth(n).map_or(top.len(), |(i, _)| i);
            self.inline.offer(&mut self.field.edit, &query, &top[split..]);
        } else {
            self.inline.drop_tail(&mut self.field.edit);
        }
    }

    /// The list and the highlight stay. True when an icon changed.
    pub fn refill_icons(&mut self, mut icon: impl FnMut(Pick) -> Option<Canvas>) -> bool {
        let mut changed = false;
        for (k, line) in self.lines().into_iter().enumerate() {
            let Line::Row(p) = line else {
                continue;
            };
            let icon = icon(p);
            if let Some(row) = self.row(p).filter(|r| r.icon != icon) {
                row.icon.clone_from(&icon);
                self.icons[k] = icon;
                changed = true;
            }
        }
        changed
    }

    /// Each section best first; an empty one shows no heading. The highlight stays on its row
    /// unless that row changed or is the first of the loose app rows, which go below the found.
    pub fn set_found(&mut self, mut found: Vec<Section>) {
        for s in &mut found {
            s.rows.truncate(MAX_FILES);
        }
        let picked = self.picked().filter(|p| !self.matches.loose || *p != Pick::App(0));
        let said = |l: &mut Self| {
            picked.and_then(|p| l.row(p)).map(|r| (r.name.clone(), r.detail.clone()))
        };
        let was = said(self);
        self.found = found;
        let same = said(self) == was;
        self.rebuild(picked.filter(|_| same).and_then(|p| self.line_of(p)));
    }

    pub fn key(&mut self, k: Key) -> Event {
        match k {
            Key::Edit(ek) => {
                let before = self.query().to_string();
                let tail = self.inline.tail();
                self.inline.key(&mut self.field.edit, ek);
                if self.query() != before || tail.is_some() {
                    Event::QueryChanged
                } else {
                    Event::None
                }
            }
            Key::Up => {
                self.step(-1);
                Event::None
            }
            Key::Down => {
                self.step(1);
                Event::None
            }
            Key::Enter => self.picked().map_or(Event::Close, Event::Launch),
            Key::NewLine => match self.picked() {
                Some(Pick::Found(s, i)) => Event::OpenContainer(s, i),
                Some(p) => Event::Launch(p),
                None => Event::Close,
            },
            Key::Escape => Event::Close,
            Key::Menu => self.picked().map_or(Event::None, Self::context_of),
            _ => Event::None,
        }
    }

    /// Highlights the row; a program or file row opens its context menu.
    pub fn right_press(&mut self, p: Pick) -> Event {
        if !self.highlight(p) {
            return Event::None;
        }
        Self::context_of(p)
    }

    /// As a reader's focus moves it: nothing starts. False when no such row is shown.
    pub fn highlight(&mut self, p: Pick) -> bool {
        let Some(i) = self.line_of(p) else {
            return false;
        };
        self.list.selected = Some(i);
        self.reveal = true;
        true
    }

    fn context_of(p: Pick) -> Event {
        match p {
            Pick::App(_) | Pick::Found(..) => Event::Context(p),
            Pick::Calc | Pick::Window(_) | Pick::Setting(_) => Event::None,
        }
    }

    /// A host's paste: replaces a shown completion as a typed insert would.
    pub fn paste(&mut self, text: &str) -> Event {
        let before = self.query().to_string();
        self.inline.paste(&mut self.field.edit, text);
        if self.query() != before { Event::QueryChanged } else { Event::None }
    }

    pub fn clear(&mut self) -> Event {
        self.field.clear();
        self.inline.reset();
        Event::QueryChanged
    }

    /// The text's first line becomes the query.
    pub fn drop_query(&mut self, text: &str) -> Event {
        let mut edit = TextEdit::new("", false);
        if !edit.paste(text, &[]) {
            return Event::None;
        }
        let before = self.query().to_string();
        self.field.edit = edit;
        self.inline.reset();
        match self.query() == before {
            true => Event::None,
            false => Event::QueryChanged,
        }
    }
}

pub const W: i32 = 420;
pub const HEAD_H: i32 = 48;
pub const ICON: i32 = 32;

/// Logical px; a host loads the rows' icons at it.
pub fn row_icon_px(theme: &Theme) -> i32 {
    listbox::icon_px(&controls(theme))
}
const PAD: i32 = 8;
/// Under glass: from the pane's edge to the rows' boxes, and from a row's box to a group header.
const PANE_PAD: i32 = 4;
const HEADER_IN: i32 = search::at::RESULT_ICON.0;

/// Logical px in the panel, grown by [`Theme::text`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub icon: Rect,
    pub field: Rect,
    /// Under glass, the x in the field, once it holds text.
    pub clear: Option<Rect>,
    /// The list box, or the light pane under glass; None with no rows.
    pub list: Option<Rect>,
    /// Under glass each line's rect, empty for one scrolled out. No rects otherwise: the list box
    /// lays its rows out.
    pub rows: Vec<Rect>,
    /// Under glass, while the list is cut to the room.
    pub bar: Option<Rect>,
    pub width: i32,
    pub height: i32,
}

pub fn layout(l: &Launcher, theme: &Theme) -> Layout {
    let u = theme.text;
    let cut = l.room.map_or(0, |(w, _)| (u.len(W) - w).max(0));
    if panel::glass(theme).is_some() {
        return glass_layout(l, theme, cut);
    }
    let field_x = PAD + ICON + PAD;
    let field = Rect::new(field_x, (HEAD_H - FIELD_H) / 2, W - field_x - PAD, FIELD_H);
    // The list box's bevel keeps its 2 px, so the box holds every row it shows whole.
    let list = (!l.list.items.is_empty()).then(|| {
        let row_h = controls(theme).list_row;
        let (x, right) = (u.len(PAD), u.len(W - PAD) - cut);
        let h = box_rows(l, theme) as i32 * row_h + 4;
        Rect::new(x, u.len(HEAD_H), right - x, h)
    });
    Layout {
        icon: icon_rect(u),
        field: narrowed(u.rect(field), cut),
        clear: None,
        list,
        rows: Vec::new(),
        bar: None,
        width: u.len(W) - cut,
        height: list.map_or(u.len(HEAD_H), |r| r.bottom() + u.len(PAD)),
    }
}

fn narrowed(r: Rect, cut: i32) -> Rect {
    Rect::new(r.x, r.y, r.width - cut, r.height)
}

fn controls(theme: &Theme) -> crate::controls::metrics::ControlMetrics {
    theme.look.controls_at_100().grown(theme.text)
}

/// The list box's rows the room holds whole, at least one; every row with no room given.
fn box_rows(l: &Launcher, theme: &Theme) -> usize {
    let n = l.list.items.len();
    let Some((_, h)) = l.room else {
        return n;
    };
    let u = theme.text;
    let fit = (h - u.len(HEAD_H) - u.len(PAD) - 4) / controls(theme).list_row;
    (fit.max(1) as usize).min(n)
}

fn headings(l: &Launcher) -> Vec<bool> {
    l.lines().iter().map(|line| matches!(line, Line::Heading(..))).collect()
}

/// Under glass, the lines from `top` the room holds, at least one: a group gap goes over each
/// header but the first shown.
fn glass_shown(heads: &[bool], u: TextUnits, room: Option<(i32, i32)>, top: usize) -> usize {
    let Some((_, room)) = room else {
        return heads.len().saturating_sub(top);
    };
    let mut y = HEAD_H + PANE_PAD;
    let mut k = 0;
    for (i, &head) in heads.iter().enumerate().skip(top) {
        if head && i > top {
            y += GROUP_GAP;
        }
        y += if head { HEADER_H } else { RESULT_H };
        if k > 0 && u.len(y + 1 + PANE_PAD + PAD) > room {
            break;
        }
        k += 1;
    }
    k
}

fn shown(l: &Launcher, theme: &Theme, heads: &[bool], top: usize) -> usize {
    if panel::glass(theme).is_some() {
        glass_shown(heads, theme.text, l.room, top)
    } else {
        box_rows(l, theme).min(heads.len().saturating_sub(top))
    }
}

/// The first top that shows the last line.
fn last_top(l: &Launcher, theme: &Theme, heads: &[bool]) -> usize {
    let n = heads.len();
    (0..n).find(|&t| t + shown(l, theme, heads, t) >= n).unwrap_or(0)
}

/// Call before laying the panel out: scrolls to a highlight that moved (a group's first row with
/// its heading) and leaves no room under the last line.
pub fn settle(l: &mut Launcher, theme: &Theme) {
    let heads = headings(l);
    let mut top = l.list.top.min(last_top(l, theme, &heads));
    if std::mem::take(&mut l.reveal)
        && let Some(s) = l.list.selected
    {
        if s > 0 && heads[s - 1] && s <= top {
            top = s - 1;
        } else if s < top {
            top = s;
        }
        while s >= top + shown(l, theme, &heads, top) {
            top += 1;
        }
    }
    l.list.top = top;
}

/// The highlight stays. True when the list moved.
pub fn wheel(l: &mut Launcher, theme: &Theme, rows: i32) -> bool {
    let heads = headings(l);
    let last = last_top(l, theme, &heads) as i32;
    let top = (l.list.top as i32 + rows).clamp(0, last) as usize;
    let moved = top != l.list.top;
    l.list.top = top;
    moved
}

/// Counts lines.
fn glass_scroll(l: &Launcher, theme: &Theme) -> RowScroll {
    let heads = headings(l);
    RowScroll { top: l.list.top, visible: shown(l, theme, &heads, l.list.top), total: heads.len() }
}

/// A held arrow repeats through [`bar_tick`], a held thumb follows [`bar_drag`]. True when the
/// list moved.
pub fn bar_press(l: &mut Launcher, theme: &Theme, b: BarHit) -> bool {
    let page = shown(l, theme, &headings(l), l.list.top) as i64;
    let rows = l.bar.press(b).by(1, page) as i32;
    rows != 0 && wheel(l, theme, rows)
}

/// A held thumb follows the pointer anywhere, a held arrow repeats only with the pointer on it.
/// True when the list moved.
pub fn bar_drag(l: &mut Launcher, theme: &Theme, x: i32, y: i32) -> bool {
    let lay = layout(l, theme);
    let cm = controls(theme);
    let grab = l.bar.grab();
    let (hit, top) = match (lay.bar, lay.list) {
        (Some(sb), _) => {
            let rows = glass_scroll(l, theme);
            let hit = sb.contains(x, y).then(|| rows.hit(sb, cm.thumb_min, x, y));
            (hit.flatten(), grab.map(|g| rows.top_at(sb, cm.thumb_min, y, g)))
        }
        (None, Some(frame)) => {
            let ll = listbox::layout(&l.list, frame, &cm);
            let hit = listbox::hit(&l.list, &ll, x, y).and_then(listbox::Hit::bar);
            (hit, grab.map(|g| listbox::top_at(&l.list, &ll, y, g)))
        }
        (None, None) => (None, None),
    };
    l.bar.hover(hit);
    let Some(top) = top else {
        return false;
    };
    let top = top.min(last_top(l, theme, &headings(l)));
    let moved = top != l.list.top;
    l.list.top = top;
    moved
}

/// True when the list moved.
pub fn bar_tick(l: &mut Launcher, theme: &Theme, now: std::time::Instant) -> bool {
    let rows = l.bar.tick(now) as i32;
    rows != 0 && wheel(l, theme, rows)
}

impl Launcher {
    /// While true the host sends motion, ticks and the release.
    pub fn bar_held(&self) -> bool {
        self.bar.holding()
    }

    /// True when the scrollbar was held.
    pub fn bar_release(&mut self) -> bool {
        self.bar.release()
    }
}

fn icon_rect(u: TextUnits) -> Rect {
    Rect::new(u.len(PAD + ICON / 2) - ICON / 2, u.len(HEAD_H / 2) - ICON / 2, ICON, ICON)
}

/// The 100% panel grown by the text size, then `cut` narrower; the icon keeps its size. Lines
/// scrolled out get empty rects.
fn glass_layout(l: &Launcher, theme: &Theme, cut: i32) -> Layout {
    let u = theme.text;
    let field_x = PAD + ICON + PAD;
    let field_h = search::FIELD.1;
    let field = Rect::new(field_x, (HEAD_H - field_h) / 2, W - field_x - PAD, field_h);
    let heads = headings(l);
    let n = heads.len();
    let top = l.list.top.min(n);
    let end = top + glass_shown(&heads, u, l.room, top);
    let (x, w) = (PAD + PANE_PAD, W - 2 * (PAD + PANE_PAD));
    let mut y = HEAD_H + PANE_PAD;
    let mut rows = vec![Rect::default(); n];
    for (i, row) in rows.iter_mut().enumerate().take(end).skip(top) {
        if heads[i] {
            if i > top {
                y += GROUP_GAP;
            }
            *row = Rect::new(x + HEADER_IN, y, w - 2 * HEADER_IN, HEADER_H);
            y += HEADER_H;
        } else {
            *row = Rect::new(x, y, w, RESULT_H);
            y += RESULT_H;
        }
    }
    // The last lit box runs a row past its 21 px.
    let bottom = y + 1 + PANE_PAD;
    let list = (n > 0).then(|| Rect::new(PAD, HEAD_H, W - 2 * PAD, bottom - HEAD_H));
    let grown = |r: Rect| narrowed(u.rect(r), cut);
    let pane = list.map(grown);
    let bar = pane.filter(|_| end - top < n).map(|pane| {
        let (w, pad) = (controls(theme).scroll, u.len(PANE_PAD));
        Rect::new(pane.right() - pad - w, pane.y + pad, w, pane.height - 2 * pad)
    });
    let beside = bar.map_or(0, |b| b.width);
    let row = |r: Rect| match r.width {
        0 => r,
        _ => narrowed(grown(r), beside),
    };
    let field = grown(field);
    Layout {
        icon: icon_rect(u),
        field,
        clear: (!l.edit().text().is_empty()).then(|| search::clear_rect(field, u)),
        list: pane,
        rows: rows.into_iter().map(row).collect(),
        bar,
        width: u.len(W) - cut,
        height: u.len(list.map_or(HEAD_H, |r| r.bottom() + PAD)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Row(Pick),
    /// See [`bar_press`].
    Bar(BarHit),
    /// See [`Layout::clear`].
    Clear,
    Field,
    Panel,
}

impl Hit {
    /// Whether a right press there opens a menu, the field's edit menu too.
    pub fn has_menu(self) -> bool {
        match self {
            Hit::Row(p) => Launcher::context_of(p) != Event::None,
            Hit::Field => true,
            Hit::Bar(_) | Hit::Clear | Hit::Panel => false,
        }
    }
}

pub fn hit(l: &Launcher, x: i32, y: i32, theme: &Theme) -> Hit {
    let lay = layout(l, theme);
    if lay.clear.is_some_and(|r| r.contains(x, y)) {
        return Hit::Clear;
    }
    if lay.field.contains(x, y) {
        return Hit::Field;
    }
    if let Some(sb) = lay.bar.filter(|sb| sb.contains(x, y)) {
        return glass_scroll(l, theme)
            .hit(sb, controls(theme).thumb_min, x, y)
            .map_or(Hit::Panel, Hit::Bar);
    }
    if !lay.rows.is_empty() {
        let i = lay.rows.iter().position(|r| r.contains(x, y));
        return match i.and_then(|i| l.pick(i)) {
            Some(p) => Hit::Row(p),
            None => Hit::Panel,
        };
    }
    if let Some(frame) = lay.list {
        let ll = listbox::layout(&l.list, frame, &controls(theme));
        match listbox::hit(&l.list, &ll, x, y) {
            Some(listbox::Hit::Row(i)) => return l.pick(i).map_or(Hit::Panel, Hit::Row),
            Some(listbox::Hit::Bar(b)) => return Hit::Bar(b),
            _ => {}
        }
    }
    Hit::Panel
}

/// Where a menu opened from the keys hangs, in panel px.
pub fn row_rect(l: &Launcher, i: usize, theme: &Theme) -> Option<Rect> {
    let lay = layout(l, theme);
    if !lay.rows.is_empty() {
        return lay.rows.get(i).copied().filter(|r| r.width > 0);
    }
    let ll = listbox::layout(&l.list, lay.list?, &controls(theme));
    let shown = i.checked_sub(l.list.top)?;
    (i < l.list.items.len() && shown < ll.visible).then(|| {
        Rect::new(ll.inner.x, ll.inner.y + shown as i32 * ll.row_h, ll.inner.width, ll.row_h)
    })
}

/// `icon` is the highlighted row's 32 px icon or the host's search icon, `caret` the blink's
/// shown half. Under glass the canvas reaches [`panel::margin`] past the panel for its shadow.
pub fn draw(
    theme: &Theme,
    text: &TextRenderer,
    l: &Launcher,
    icon: Option<&Canvas>,
    caret: bool,
    preedit: Option<&Preedit>,
) -> Canvas {
    let lay = layout(l, theme);
    panel::canvas(theme, (lay.width, lay.height), false, |c, glass| {
        c.set_preedit(preedit.cloned());
        let Some(style) = theme.look.style().filter(|_| glass) else {
            return body(c, theme, text, l, &lay, icon, caret);
        };
        let p = &theme.paint();
        glass_body(c, style, l, &lay, icon, caret, search::Grow { s: p.s, u: theme.text });
        if let Some(sb) = lay.bar {
            let rows = glass_scroll(l, theme);
            draw_scrollbar(c, p, sb.scaled(p.s), rows.top, rows.visible, rows.total, None);
        }
    })
}

/// Drawn as the Start menu's search mode; `g` grows the parts.
fn glass_body(
    c: &mut Canvas,
    style: &Style,
    l: &Launcher,
    lay: &Layout,
    icon: Option<&Canvas>,
    caret: bool,
    g: search::Grow,
) {
    let s = g.s;
    if let Some(ic) = icon {
        c.blit_over(lay.icon.x * s, lay.icon.y * s, ic);
    }
    let face = crate::look::caption_text(style);
    let cue = search::italic(&style.caption_text.font());
    let field = lay.field.scaled(s);
    search::field(c, style, &face, &cue, field, &l.field.edit, &l.field.first, true, caret, g);
    let Some(pane) = lay.list else {
        return;
    };
    let pane = pane.scaled(s);
    draw_pane(c, style, pane, s);
    for (i, r) in lay.rows.iter().enumerate().filter(|(_, r)| r.width > 0) {
        let r = r.scaled(s);
        if let Some((title, hits)) = l.heading(i) {
            let title = match hits {
                0 => title,
                _ => format!("{title} ({hits})"),
            };
            search::header(c, style, &face, r, pane, &title, g);
            continue;
        }
        if l.pick(i).is_none() {
            let size = g.px(search::TEXT_PX);
            let x = r.x + (r.width - face.measure(&no_results(), false, size)) / 2;
            let y = r.y + g.len(search::at::RESULT_BASE);
            search::line(c, &face, x, y, r, &no_results(), style.pane_inks.greyed, size);
            continue;
        }
        let (name, lit) = (&l.list.items[i], l.list.selected == Some(i));
        let icon = l.icons.get(i).and_then(Option::as_ref);
        let detail = l.list.detail.get(i).map_or("", String::as_str);
        search::result(c, style, &face, r, icon, name, detail, lit, g);
    }
}

/// The light pane `r` (device pixels): [`Part::StartPane`] without the band the
/// Start menu's search field stands on. The bottom half is the top half turned
/// upside down, the pane's rings being the same along both.
fn draw_pane(c: &mut Canvas, style: &Style, r: Rect, s: i32) {
    let band = style.part(Part::StartPane).map_or(0, |img| img.sizing.bottom * s / img.scale);
    let top = Rect::new(r.x, r.y, r.width, r.height - r.height / 2);
    let bottom = Rect::new(r.x, top.bottom(), r.width, r.height / 2);
    for half in [top, bottom] {
        let tall = Rect::new(r.x, half.y, r.width, r.height + band);
        let pane = |c: &mut Canvas| {
            c.with_clip(half, |c| style.draw(c, tall, Part::StartPane, State::Normal, s))
        };
        if half == top {
            pane(c);
        } else {
            c.with_rows_flipped(half, pane);
        }
    }
}

fn body(
    c: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    l: &Launcher,
    lay: &Layout,
    icon: Option<&Canvas>,
    caret: bool,
) {
    let p = &theme.paint();
    let (cs, s) = (p.cs, p.s);
    let px = theme.fonts.size_px;
    if let Some(ic) = icon {
        let at = (lay.icon.x * s, lay.icon.y * s);
        let ic = crate::icon::on_canvas_once(ic, c, at, cs.button_text, s);
        c.blit_over(at.0, at.1, &ic);
    }
    // The field always holds the focus.
    searchfield::draw(c, text, p, &l.field, lay.field, true, Caret::new(true, caret), px);
    if let Some(frame) = lay.list {
        let ll = listbox::layout(&l.list, frame, &controls(theme));
        listbox::draw(c, text, p, &l.list, &ll, &l.icons, None, px);
        let shown = l.list.top..(l.list.top + ll.visible).min(l.list.items.len());
        for (h, (label, _)) in shown.filter_map(|i| Some((i, l.heading(i)?))) {
            let label_w = text.measure(&label, false, px) / s;
            let x0 = ll.inner.x + listbox::text_x(&l.list, &ll, &l.icons) + label_w + RULE_GAP;
            let y = ll.inner.y + (h - l.list.top) as i32 * ll.row_h + ll.row_h / 2 - 1;
            c.etched_hline_t(x0 * s, (ll.inner.right() - RULE_GAP) * s, y * s, cs, s);
        }
    }
}

/// Field and rows ([`listbox::access_filtered`]), each heading a group around its rows. Returns
/// the focused node: the highlighted row, else the field.
pub fn access(
    l: &Launcher,
    text: &TextRenderer,
    px: u32,
    tree: &mut crate::access::Tree,
    parent: accesskit::NodeId,
    theme: &Theme,
) -> accesskit::NodeId {
    let lay = layout(l, theme);
    let cm = controls(theme);
    let ll = lay.list.map(|frame| listbox::layout(&l.list, frame, &cm));
    let focus = listbox::access_filtered(
        &l.field,
        (&search(), &tr!("launcher-results")),
        lay.field,
        &l.list,
        ll.as_ref(),
        text,
        px,
        tree,
        parent,
    );
    if let Some(r) = lay.clear {
        let x = crate::access::button(r, &crate::startpanel::clear(), true, false);
        tree.push(parent, "clear", x);
    }
    let list = crate::access::Tree::id_of(parent, "rows");
    let rows: Vec<_> = tree.get(list).map(|n| n.children().to_vec()).unwrap_or_default();
    for (&id, &r) in rows.iter().zip(&lay.rows) {
        if let Some(n) = tree.get_mut(id) {
            n.set_bounds(crate::access::bounds(r));
        }
    }
    let mut top = Vec::with_capacity(rows.len());
    let mut group: Option<(accesskit::NodeId, Vec<accesskit::NodeId>)> = None;
    for (i, &id) in rows.iter().enumerate() {
        let Some(n) = tree.get_mut(id) else {
            continue;
        };
        // ScrollIntoView scrolls to this index, which counts the headings.
        n.set_row_index(i);
        if l.pick(i).is_some() {
            match &mut group {
                Some((_, under)) => under.push(id),
                None => top.push(id),
            }
            continue;
        }
        n.remove_action(accesskit::Action::Focus);
        n.remove_action(accesskit::Action::Click);
        n.clear_selected();
        if let Some((g, under)) = group.take() {
            close_group(tree, g, under);
        }
        top.push(id);
        match l.heading(i) {
            Some(_) => group = Some((id, Vec::new())),
            None => {
                if let Some(n) = tree.get_mut(id) {
                    n.set_disabled();
                }
            }
        }
    }
    if let Some((g, under)) = group {
        close_group(tree, g, under);
    }
    if let Some(n) = tree.get_mut(list) {
        n.set_children(top);
    }
    focus
}

/// Turns heading `g` into a group named by it around the rows `under` it, spanning them.
fn close_group(
    tree: &mut crate::access::Tree,
    g: accesskit::NodeId,
    under: Vec<accesskit::NodeId>,
) {
    if let Some(n) = tree.get_mut(g) {
        n.set_role(accesskit::Role::Group);
        n.clear_row_index();
    }
    listbox::span_group(tree, g, under);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::textedit::EditKey;

    fn part_px(style: &Style, part: Part, w: i32, h: i32, x: i32, y: i32) -> u32 {
        let mut c = Canvas::new(w as u32, h as u32);
        let all = c.bounds();
        style.draw(&mut c, all, part, State::Normal, 1);
        c.get(x, y)
    }

    #[test]
    fn under_glass_the_field_rows_and_heading_are_the_start_menus_search_parts() {
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Glass);
        let style = theme.look.style().unwrap();
        let text = TextRenderer::load(&crate::theme::FontConfig::default());
        let mut l = Launcher::new();
        typed(&mut l, "no");
        show(&mut l, &["Notepad", "Notion"]);
        set_files(&mut l, files(&[("notes.txt", "~/Documents")]));
        l.key(Key::Down);
        let lay = layout(&l, &theme);
        let c = draw(&theme, &text, &l, None, false, None);
        let m = panel::margin(&theme);
        assert_eq!(
            (c.width as i32, c.height as i32),
            (W + m.left + m.right, lay.height + m.top + m.bottom),
            "the panel and its shadow"
        );
        let at = |x: i32, y: i32| c.get(m.left + x, m.top + y);
        let white = 0xFFFF_FFFF;

        let f = lay.field;
        assert_eq!(f, Rect::new(48, 13, 364, 22));
        let x = lay.clear.expect("an x once typed");
        assert_eq!(hit(&l, x.x + 10, x.y + 10, &theme), Hit::Clear);
        assert_eq!(hit(&l, x.x - 1, x.y + 10, &theme), Hit::Field);
        let field = |x, y| part_px(style, Part::StartSearchField, f.width + 2, 24, x + 1, y + 1);
        assert_eq!(at(f.x, f.y + 11), field(0, 11), "the box's left side");
        assert_eq!(at(f.x + 100, f.y), field(100, 0), "its top");
        assert_eq!(at(f.x + 100, f.y + 11), white, "white inside");

        let pane = lay.list.expect("rows");
        assert_eq!(pane, Rect::new(8, 48, 404, 4 + 2 * 21 + 11 + 21 + 21 + 1 + 4));
        assert_eq!(lay.height, pane.bottom() + 8);
        let a = at(4, pane.y + pane.height / 2) >> 24;
        assert!(a > 0 && a < 0xFF, "glass beside the pane: alpha {a:#x}");
        assert_eq!(at(W / 2, pane.bottom() - 4), white, "the pane's foot is white");

        assert_eq!(lay.rows[0], Rect::new(12, 52, 396, 21));
        let lit = lay.rows[1];
        assert_eq!(lit, Rect::new(12, 73, 396, 21));
        let lit_px = |x, y| part_px(style, Part::StartLitResult, lit.width, 22, x, y);
        assert_eq!(at(lit.x, lit.y + 11), lit_px(0, 11), "the box's left side");
        assert_eq!(at(lit.right() - 1, lit.y + 11), lit_px(lit.width - 1, 11));
        assert_eq!(at(lit.x + 300, lit.y), lit_px(300, 0), "its top");
        assert_eq!(at(lit.x, lit.y - 10), white, "Notepad is not lit");

        let head = lay.rows[2];
        assert_eq!(head, Rect::new(16, 94 + 11, 388, 21));
        let rule_y = head.y + search::at::HEAD_RULE_Y;
        let label = text_w("Files (1)", search::HEADER_PX);
        let x0 = head.x + label + search::at::HEAD_RULE_GAP;
        let rule = part_px(style, Part::StartSearchRule, 1, 1, 0, 0);
        assert_eq!(at(x0, rule_y), rule, "the rule starts 8 px past the label");
        assert_eq!(at(x0 - 1, rule_y), white);
        assert_eq!(at(head.right(), rule_y), rule, "and runs a pixel past the header");
        assert_eq!(at(head.right() + 1, rule_y), white);
        assert_eq!(at(x0, rule_y + 1), white, "1 px tall");

        let mid = |r: Rect| (r.x + 30, r.y + 10);
        let (x, y) = mid(lay.rows[1]);
        assert_eq!(hit(&l, x, y, &theme), Hit::Row(Pick::App(1)));
        let (x, y) = mid(head);
        assert_eq!(hit(&l, x, y, &theme), Hit::Panel);
        let (x, y) = mid(lay.rows[3]);
        assert_eq!(hit(&l, x, y, &theme), Hit::Row(Pick::Found(0, 0)));

        let mut t = crate::access::Tree::window("", (W, 300));
        let focus = access(&l, &text, 11, &mut t, crate::access::ROOT, &theme);
        assert_eq!(t.get(focus).unwrap().label(), Some("Notion"));
        assert_eq!(t.get(focus).unwrap().bounds(), Some(crate::access::bounds(lit)));
    }

    #[test]
    fn under_classic_and_blue_the_panel_grows_with_the_text_size() {
        use crate::interface::Interface;
        let text = TextRenderer::load(&FontConfig::default());
        let mut l = Launcher::new();
        typed(&mut l, "no");
        show(&mut l, &["Notepad", "Notion"]);
        set_files(&mut l, files(&[("notes.txt", "~/Documents")]));
        let n = l.list.items.len() as i32;
        let heading = (0..l.list.items.len()).find(|&i| l.heading(i).is_some()).unwrap();
        let plain = (0..2).find(|&i| l.list.selected != Some(i)).unwrap();
        for iface in [Interface::Classic, Interface::Blue] {
            let base = crate::interfaces::theme_for(iface);
            let big = base.with_text_size(200);
            let small = layout(&l, &base);
            let lay = layout(&l, &big);
            let twice = |r: Rect| Rect::new(2 * r.x, 2 * r.y, 2 * r.width, 2 * r.height);
            assert_eq!(lay.width, 2 * W, "{iface:?}");
            assert_eq!(lay.field, twice(small.field), "{iface:?}");
            assert_eq!(lay.icon, Rect::new(32, 32, ICON, ICON), "{iface:?}");
            let row_h = 2 * listbox::ROW_H;
            let list = lay.list.unwrap();
            assert_eq!(list, Rect::new(16, 2 * HEAD_H, 2 * W - 32, n * row_h + 4));
            assert_eq!(lay.height, list.bottom() + 16, "{iface:?}");
            for i in 0..n as usize {
                let r = row_rect(&l, i, &big).unwrap();
                let want =
                    Rect::new(list.x + 2, list.y + 2 + i as i32 * row_h, list.width - 4, row_h);
                assert_eq!(r, want, "{iface:?} row {i}");
                let at = hit(&l, r.x + 40, r.y + row_h / 2, &big);
                assert_eq!(at, l.pick(i).map_or(Hit::Panel, Hit::Row), "{iface:?} row {i}");
            }

            let c = draw(&big, &text, &l, None, false, None);
            assert_eq!((c.width as i32, c.height as i32), (lay.width, lay.height));
            let rule = row_rect(&l, heading, &big).unwrap();
            let (x, y) = (rule.right() - 20, rule.y + row_h / 2 - 1);
            assert_ne!(c.get(x, y), c.get(x, y - 4), "{iface:?}: the rule on the row's middle");

            let ink_rows = |c: &Canvas, r: Rect| {
                (r.y..r.bottom())
                    .filter(|&y| {
                        (r.x..r.right()).any(|x| {
                            let px = c.get(x, y);
                            [16, 8, 0].iter().all(|&sh| (px >> sh) & 0xFF < 0x60)
                        })
                    })
                    .count() as i32
            };
            let c100 = draw(&base, &text, &l, None, false, None);
            let at_100 = ink_rows(&c100, row_rect(&l, plain, &base).unwrap());
            let at_200 = ink_rows(&c, row_rect(&l, plain, &big).unwrap());
            assert!(
                at_100 > 0 && at_200 >= 2 * at_100 - 2,
                "{iface:?}: {at_200} ink rows at 200%, {at_100} at 100%"
            );
        }
    }

    #[test]
    fn under_glass_the_panel_grows_with_the_text_size() {
        let glass = crate::interfaces::theme_for(crate::interface::Interface::Glass);
        let big = glass.with_text_size(200);
        let text = TextRenderer::load(&FontConfig::default());
        let mut l = Launcher::new();
        typed(&mut l, "no");
        show(&mut l, &["Notepad", "Notion"]);
        set_files(&mut l, files(&[("notes.txt", "~/Documents")]));
        l.key(Key::Down);
        let small = layout(&l, &glass);
        let lay = layout(&l, &big);
        let twice = |r: Rect| Rect::new(2 * r.x, 2 * r.y, 2 * r.width, 2 * r.height);
        assert_eq!((lay.width, lay.height), (2 * W, 2 * small.height));
        assert_eq!(lay.field, twice(small.field));
        assert_eq!(lay.list, small.list.map(twice));
        let doubled: Vec<_> = small.rows.iter().map(|&r| twice(r)).collect();
        assert_eq!(lay.rows, doubled);
        assert_eq!(lay.icon, Rect::new(32, 32, ICON, ICON));

        let c = draw(&big, &text, &l, None, false, None);
        let m = panel::margin(&big);
        assert_eq!(
            (c.width as i32, c.height as i32),
            (lay.width + m.left + m.right, lay.height + m.top + m.bottom)
        );
        let at = |x: i32, y: i32| c.get(m.left + x, m.top + y);
        let white = 0xFFFF_FFFF;
        let lit = lay.rows[1];
        assert_ne!(at(lit.x + 1, lit.bottom() - 4), white, "the box runs down the row");
        assert_eq!(at(lit.x + 1, lay.rows[0].bottom() - 4), white, "Notepad is not lit");

        let ink_rows = |c: &Canvas, m: crate::raster::Insets, r: Rect| {
            (r.y..r.bottom())
                .filter(|&y| {
                    (r.x..r.right()).any(|x| {
                        let px = c.get(m.left + x, m.top + y);
                        [16, 8, 0].iter().all(|&sh| (px >> sh) & 0xFF < 0x60)
                    })
                })
                .count() as i32
        };
        let c100 = draw(&glass, &text, &l, None, false, None);
        let at_100 = ink_rows(&c100, panel::margin(&glass), small.rows[0]);
        let at_200 = ink_rows(&c, m, lay.rows[0]);
        assert!(
            at_100 > 0 && at_200 >= 2 * at_100 - 2,
            "{at_200} ink rows at 200%, {at_100} at 100%"
        );
    }

    fn text_w(s: &str, px: u32) -> i32 {
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Glass);
        crate::look::caption_text(theme.look.style().unwrap()).measure(s, false, px)
    }

    #[test]
    fn the_highlighted_row_has_the_focus_and_a_heading_groups_its_rows() {
        let text = TextRenderer::load(&crate::theme::FontConfig::default());
        let mut l = Launcher::new();
        let mut t = crate::access::Tree::window("", (W, 100));
        let focus = access(&l, &text, 11, &mut t, crate::access::ROOT, &Theme::default());
        assert_eq!(
            t.get(focus).unwrap().role(),
            accesskit::Role::TextInput,
            "with no rows the field has the focus"
        );
        assert_eq!(t.get(focus).unwrap().label(), Some(search().as_str()));
        typed(&mut l, "n");
        show(&mut l, &["Notepad", "Notion"]);
        set_files(&mut l, files(&[("notes.txt", "~")]));
        let mut t = crate::access::Tree::window("", (W, 300));
        let focus = access(&l, &text, 11, &mut t, crate::access::ROOT, &Theme::default());
        assert_eq!(t.get(focus).unwrap().label(), Some("Notepad"));
        assert!(t.find(accesskit::Role::ListBoxOption, FILES).is_none());
        let heading = t.find(accesskit::Role::Group, FILES).unwrap();
        let h = t.get(heading).unwrap();
        assert!(!h.is_disabled(), "the heading is no greyed row");
        assert!(
            !h.supports_action(accesskit::Action::Click)
                && !h.supports_action(accesskit::Action::Focus),
            "the heading offers no click or focus"
        );
        let under: Vec<_> = (h.children().iter()).map(|&id| t.get(id).unwrap().label()).collect();
        assert_eq!(under, [Some("notes.txt")]);
        let file = t.get(h.children()[0]).unwrap();
        assert_eq!(file.row_index(), Some(3), "its row in the list, the heading counted");
        assert_eq!(t.unnamed(), Vec::<String>::new());
    }

    #[test]
    fn a_window_and_a_program_of_one_name_sit_in_their_own_groups() {
        let text = TextRenderer::load(&crate::theme::FontConfig::default());
        let mut l = Launcher::new();
        typed(&mut l, "calc");
        let (windows, apps) = (rows(&["Calculator"]), rows(&["Calculator"]));
        l.set_matches(Matches { windows, windows_first: true, apps, ..Matches::default() });
        let mut t = crate::access::Tree::window("", (W, 300));
        access(&l, &text, 11, &mut t, crate::access::ROOT, &Theme::default());
        let list = crate::access::Tree::id_of(crate::access::ROOT, "rows");
        let shape: Vec<_> = (t.get(list).unwrap().children().iter())
            .map(|&id| {
                let n = t.get(id).unwrap();
                let under: Vec<_> = (n.children().iter())
                    .map(|&c| t.get(c).unwrap().label().unwrap().to_string())
                    .collect();
                (n.role(), n.label().unwrap().to_string(), under)
            })
            .collect();
        let group = |h: String| (accesskit::Role::Group, h, vec!["Calculator".to_string()]);
        assert_eq!(shape, [group(windows_heading()), group(programs_heading())]);
        assert_eq!(t.unnamed(), Vec::<String>::new());
    }
    use crate::raster::Rect;
    use crate::text::TextRenderer;
    use crate::theme::{FontConfig, Theme};

    fn rows(names: &[&str]) -> Vec<Row> {
        names.iter().map(|n| Row { name: n.to_string(), ..Row::default() }).collect()
    }

    fn show(l: &mut Launcher, apps: &[&str]) {
        l.set_matches(Matches { apps: rows(apps), ..Matches::default() });
    }

    fn typed(l: &mut Launcher, s: &str) -> Event {
        l.key(Key::Edit(EditKey::Insert(s.into())))
    }

    #[test]
    fn refilled_icons_land_on_their_rows_and_keep_the_highlight() {
        let mut l = Launcher::new();
        typed(&mut l, "x");
        l.set_matches(Matches {
            calc: rows(&["= 1"]).pop(),
            settings: rows(&["Display"]),
            apps: rows(&["Xa", "Xb"]),
            ..Matches::default()
        });
        l.key(Key::Down);
        let selected = l.list.selected;
        set_files(&mut l, files(&[("x.txt", "~")]));
        let icon = |p: Pick| match p {
            Pick::Calc => Some(Canvas::new(2, 2)),
            Pick::App(1) => Some(Canvas::new(16, 16)),
            Pick::Setting(0) => Some(Canvas::new(8, 8)),
            Pick::Found(0, 0) => Some(Canvas::new(4, 4)),
            _ => None,
        };
        assert!(l.refill_icons(icon));
        let widths: Vec<Option<u32>> =
            l.icons.iter().map(|c| c.as_ref().map(|c| c.width)).collect();
        let at = |name: &str| l.list.items.iter().position(|n| n == name).unwrap();
        assert_eq!(widths[at("Xa")], None);
        assert_eq!(widths[at("Xb")], Some(16));
        assert_eq!(widths[at("Display")], Some(8));
        assert_eq!(widths[at("x.txt")], Some(4));
        assert_eq!(widths[at("= 1")], Some(2));
        assert_eq!(l.list.selected, selected);
        assert!(!l.refill_icons(icon), "the same icons change nothing");
    }

    #[test]
    fn typing_completes_the_top_prefix_match_with_the_tail_selected() {
        let mut l = Launcher::new();
        assert_eq!(typed(&mut l, "n"), Event::QueryChanged);
        assert_eq!(l.query(), "n");
        show(&mut l, &["Notepad", "Notion"]);
        assert_eq!(l.edit().text(), "notepad");
        assert_eq!(l.edit().selection(), 1..7);
        assert_eq!(l.query(), "n");
        assert_eq!(typed(&mut l, "o"), Event::QueryChanged);
        assert_eq!(l.query(), "no");
        assert_eq!(l.edit().text(), "no");
        show(&mut l, &["Notepad", "Notion"]);
        assert_eq!(l.edit().text(), "notepad");
        assert_eq!(l.edit().selection(), 2..7);
        assert_eq!(l.list.selected, Some(0));
    }

    #[test]
    fn loose_programs_go_below_the_found_files_and_the_highlight_to_the_first() {
        let mut l = Launcher::new();
        typed(&mut l, "todo");
        let apps = rows(&["Import from Another Desktop"]);
        l.set_matches(Matches { apps, loose: true, ..Matches::default() });
        assert_eq!(l.list.items, ["Import from Another Desktop"]);
        let files = || Section { heading: "Files".into(), rows: rows(&["todo.txt"]) };
        l.set_found(vec![files()]);
        let lines = ["Files", "todo.txt", "Programs", "Import from Another Desktop"];
        assert_eq!(l.list.items, lines);
        assert_eq!(l.picked(), Some(Pick::Found(0, 0)));
        l.key(Key::Down);
        assert_eq!(l.picked(), Some(Pick::App(0)));

        show(&mut l, &["Todoist"]);
        l.set_found(vec![files()]);
        assert_eq!(l.list.items, ["Todoist", "Files", "todo.txt"]);
        assert_eq!(l.picked(), Some(Pick::App(0)));
    }

    #[test]
    fn a_fuzzy_only_top_row_is_listed_but_not_inlined() {
        let mut l = Launcher::new();
        typed(&mut l, "np");
        show(&mut l, &["Notepad"]);
        assert_eq!(l.edit().text(), "np");
        assert!(!l.edit().has_selection());
        assert_eq!(l.list.items, vec!["Notepad".to_string()]);
    }

    #[test]
    fn backspace_eats_the_tail_and_holds_completion_off_until_the_next_char() {
        let mut l = Launcher::new();
        typed(&mut l, "no");
        show(&mut l, &["Notepad"]);
        assert_eq!(l.key(Key::Edit(EditKey::Backspace { word: false })), Event::QueryChanged);
        assert_eq!(l.edit().text(), "no");
        assert_eq!(l.query(), "no");
        show(&mut l, &["Notepad"]);
        assert_eq!(l.edit().text(), "no");
        typed(&mut l, "t");
        show(&mut l, &["Notepad"]);
        assert_eq!(l.edit().text(), "notepad");
        assert_eq!(l.edit().selection(), 3..7);
    }

    #[test]
    fn down_and_up_move_the_highlight_without_touching_the_field() {
        let mut l = Launcher::new();
        typed(&mut l, "no");
        show(&mut l, &["Notepad", "Notion"]);
        assert_eq!(l.key(Key::Down), Event::None);
        assert_eq!(l.list.selected, Some(1));
        assert_eq!(l.edit().text(), "notepad");
        assert_eq!(l.key(Key::Down), Event::None);
        assert_eq!(l.list.selected, Some(1));
        assert_eq!(l.key(Key::Up), Event::None);
        assert_eq!(l.list.selected, Some(0));
        assert_eq!(l.key(Key::Enter), Event::Launch(Pick::App(0)));
    }

    #[test]
    fn enter_launches_the_highlight_and_closes_on_no_rows() {
        let mut l = Launcher::new();
        assert_eq!(l.key(Key::Enter), Event::Close);
        assert_eq!(l.key(Key::Escape), Event::Close);
        typed(&mut l, "no");
        show(&mut l, &["Notepad", "Notion"]);
        l.key(Key::Down);
        assert_eq!(l.key(Key::Enter), Event::Launch(Pick::App(1)));
    }

    fn nothing_found(l: &mut Launcher) {
        l.set_matches(Matches::default());
        l.set_found(Vec::new());
    }

    #[test]
    fn a_query_with_no_match_shows_a_greyed_line_that_takes_no_highlight() {
        let mut l = Launcher::new();
        nothing_found(&mut l);
        assert!(l.list.items.is_empty(), "an empty field shows no list");
        typed(&mut l, "zzqx");
        nothing_found(&mut l);
        assert_eq!(l.list.items, [no_results()]);
        assert_eq!(l.list.greyed, [true]);
        assert_eq!(l.list.selected, None);
        l.key(Key::Down);
        assert_eq!(l.list.selected, None, "the arrows skip it");
        assert_eq!(l.pick(0), None);
        assert_eq!(l.key(Key::Menu), Event::None);
        assert_eq!(l.key(Key::Enter), Event::Close);
        l.set_found(vec![Section { heading: "Files".into(), rows: files(&[("zzqx.txt", "~")]) }]);
        assert_eq!(l.list.items, ["Files", "zzqx.txt"], "found rows replace it");
    }

    #[test]
    fn new_rows_reset_the_highlight_and_cap_at_max_rows() {
        let mut l = Launcher::new();
        typed(&mut l, "a");
        let many: Vec<String> = (0..12).map(|i| format!("App {i}")).collect();
        let refs: Vec<&str> = many.iter().map(String::as_str).collect();
        show(&mut l, &refs);
        assert_eq!(l.list.items.len(), MAX_ROWS);
        l.key(Key::Down);
        l.key(Key::Down);
        assert_eq!(l.list.selected, Some(2));
        show(&mut l, &["App 1"]);
        assert_eq!(l.list.selected, Some(0));
        assert_eq!(l.list.items.len(), 1);
    }

    #[test]
    fn an_arrow_off_a_tail_lands_on_its_edge_instead_of_moving_further() {
        let mut l = Launcher::new();
        typed(&mut l, "n");
        show(&mut l, &["Notepad"]);
        l.key(Key::Edit(EditKey::Left { select: false, word: false }));
        assert_eq!(typed(&mut l, "x"), Event::QueryChanged);
        assert_eq!(l.edit().text(), "nxotepad");
        assert_eq!(l.query(), "nxotepad");
    }

    #[test]
    fn backspace_then_home_holds_completion_off_for_the_next_rows() {
        let mut l = Launcher::new();
        typed(&mut l, "no");
        show(&mut l, &["Notepad"]);
        l.key(Key::Edit(EditKey::Backspace { word: false }));
        l.key(Key::Edit(EditKey::Home { select: false }));
        show(&mut l, &["Notepad"]);
        assert_eq!(l.edit().text(), "no");
        assert!(!l.edit().has_selection());
    }

    #[test]
    fn backspace_over_a_plain_selection_is_not_mistaken_for_a_completion_tail() {
        let mut l = Launcher::new();
        typed(&mut l, "note");
        l.key(Key::Edit(EditKey::Left { select: false, word: false }));
        l.key(Key::Edit(EditKey::Left { select: false, word: false }));
        assert_eq!(l.edit().caret(), 2);
        l.key(Key::Edit(EditKey::End { select: true }));
        assert_eq!(l.edit().selection(), 2..4);
        assert_eq!(l.key(Key::Edit(EditKey::Backspace { word: false })), Event::QueryChanged);
        assert_eq!(l.edit().text(), "no");
    }

    #[test]
    fn paste_replaces_the_selection_and_updates_the_query() {
        let mut l = Launcher::new();
        typed(&mut l, "n");
        assert_eq!(l.paste("ot"), Event::QueryChanged);
        assert_eq!(l.query(), "not");
    }

    #[test]
    fn a_drop_replaces_the_query_and_a_shown_completion() {
        let mut l = Launcher::new();
        typed(&mut l, "n");
        l.inline.offer(&mut l.field.edit, "n", "");
        assert_eq!(l.drop_query("foot\nbar"), Event::QueryChanged);
        assert_eq!((l.query(), l.edit().text(), l.inline.tail()), ("foot", "foot", None));
        assert_eq!(l.drop_query("foot"), Event::None, "the same query");
        assert_eq!(l.drop_query(""), Event::None, "nothing to drop");
        assert_eq!(l.query(), "foot");
        l.inline.offer(&mut l.field.edit, "foot", "er");
        assert_eq!((l.clear(), l.edit().text()), (Event::QueryChanged, ""));
    }

    #[test]
    fn undo_over_a_shown_completion_drops_just_the_tail() {
        let mut l = Launcher::new();
        // 'É' straddles the byte offset the tail is dropped at: a cut by the wrong string panics.
        typed(&mut l, "hxxxxÉyo");
        l.key(Key::Edit(EditKey::Home { select: false }));
        for _ in 0..4 {
            l.key(Key::Edit(EditKey::Right { select: true, word: false }));
        }
        // An undo checkpoint, then "i" over the 4-byte selection.
        typed(&mut l, "i");
        assert_eq!(l.edit().text(), "ixÉyo");
        show(&mut l, &["ixÉyoZZZ"]);
        assert_eq!(l.edit().text(), "ixÉyoZZZ");
        assert_eq!(l.key(Key::Edit(EditKey::Undo)), Event::QueryChanged);
        assert_eq!(l.edit().text(), "ixÉyo");
        assert!(!l.edit().has_selection());
        // Undo dropping the tail holds completion off too, as Backspace does.
        show(&mut l, &["ixÉyoZZZ"]);
        assert_eq!(l.edit().text(), "ixÉyo");
        assert!(!l.edit().has_selection());
    }

    #[test]
    fn undo_after_typing_over_completions_walks_back_the_typing_alone() {
        let mut l = Launcher::new();
        typed(&mut l, "f");
        show(&mut l, &["Firefox"]);
        typed(&mut l, "i");
        show(&mut l, &["Firefox"]);
        assert_eq!(l.edit().text(), "firefox");
        l.key(Key::Edit(EditKey::Undo));
        assert_eq!(l.edit().text(), "fi", "the first undo drops the completion");
        l.key(Key::Edit(EditKey::Undo));
        assert_eq!(l.edit().text(), "", "the typing run is one step");
        l.key(Key::Edit(EditKey::Redo));
        assert_eq!(l.edit().text(), "fi");
    }

    #[test]
    fn a_navigation_key_or_a_press_off_a_tail_holds_completion_off_until_the_next_char() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        type Off<'a> = &'a dyn Fn(&mut Launcher) -> Event;
        let key: Off = &|l| l.key(Key::Edit(EditKey::SelectAll));
        let press: Off = &|l| l.in_field(&theme, &text, 0, |e, _, at| _ = e.place(at, false));
        for (off, selection, then) in [(key, 0..7, "x"), (press, 0..0, "xnotepad")] {
            let mut l = Launcher::new();
            typed(&mut l, "no");
            show(&mut l, &["Notepad"]);
            assert_eq!(l.edit().text(), "notepad");
            assert_eq!(off(&mut l), Event::QueryChanged);
            assert_eq!(l.edit().text(), "notepad", "the tail stays as typed text");
            assert_eq!(l.edit().selection(), selection);
            show(&mut l, &["Notepad Plus"]);
            assert_eq!(l.edit().text(), "notepad", "nothing completes on its own");
            assert_eq!(typed(&mut l, "x"), Event::QueryChanged);
            assert_eq!(l.edit().text(), then);
        }
    }

    #[test]
    fn the_panel_is_a_raised_face_box_that_grows_a_list_with_the_rows() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = TextRenderer::load(&FontConfig::default());
        let mut l = Launcher::new();
        let c = draw(&theme, &text, &l, None, true, None);
        assert_eq!((c.width, c.height), (W as u32, HEAD_H as u32));
        assert_eq!(c.get(0, 0), cs.button_face.argb());
        assert_eq!(c.get(1, 1), cs.button_hilight.argb());
        assert_eq!(c.get(W - 1, HEAD_H - 1), cs.button_dk_shadow.argb());
        let lay = layout(&l, &theme);
        assert_eq!(lay.icon, Rect::new(8, 8, 32, 32));
        assert_eq!(c.get(lay.field.x, lay.field.y), cs.button_shadow.argb());
        assert_eq!(c.get(lay.field.x + 10, lay.field.y + 10), cs.window.argb());
        assert_eq!(lay.list, None);
        assert_eq!(hit(&l, 100, 20, &Theme::default()), Hit::Field);
        assert_eq!(hit(&l, 4, 4, &Theme::default()), Hit::Panel);

        typed(&mut l, "no");
        show(&mut l, &["Notepad", "Notion"]);
        let lay = layout(&l, &theme);
        let list = lay.list.unwrap();
        assert_eq!(list, Rect::new(8, HEAD_H, W - 16, 2 * crate::controls::listbox::ROW_H + 4));
        assert_eq!(lay.height, HEAD_H + list.height + 8);
        let c = draw(&theme, &text, &l, None, false, None);
        assert_eq!(c.height, lay.height as u32);
        let row0 = Rect::new(list.x + 2 + 22, list.y + 2, 10, crate::controls::listbox::ROW_H);
        assert_eq!(c.get(row0.x, row0.y + 2), cs.hilight.argb());
        assert_eq!(c.get(row0.x, row0.y + crate::controls::listbox::ROW_H + 2), cs.window.argb());
        assert_eq!(hit(&l, list.x + 30, list.y + 3, &Theme::default()), Hit::Row(Pick::App(0)));
        assert_eq!(
            hit(&l, list.x + 30, list.y + 3 + crate::controls::listbox::ROW_H, &Theme::default()),
            Hit::Row(Pick::App(1))
        );
        let c = draw(&theme, &text, &l, None, true, None);
        let tail_x = lay.field.x + 3 + text.measure("no", false, theme.fonts.size_px) + 2;
        assert_eq!(c.get(tail_x, lay.field.y + 10), cs.hilight.argb());
        assert_eq!(c.get(W - 1, lay.height - 1), cs.button_dk_shadow.argb());
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_launcher_preview() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let mut l = Launcher::new();
        typed(&mut l, "no");
        show(&mut l, &["Notepad", "Notion", "Gnome Terminal"]);
        set_files(&mut l, files(&[("notes.txt", "~/Documents"), ("nothing.md", "~")]));
        crate::raster::write_preview(
            &draw(&theme, &text, &l, None, true, None),
            "launcher-preview.png",
        );
    }

    const FILES: &str = "Files";

    fn set_files(l: &mut Launcher, rows: Vec<Row>) {
        l.set_found(vec![Section { heading: FILES.into(), rows }]);
    }

    fn files(rows: &[(&str, &str)]) -> Vec<Row> {
        rows.iter()
            .map(|(n, f)| Row { name: n.to_string(), detail: f.to_string(), ..Row::default() })
            .collect()
    }

    #[test]
    fn files_hang_under_a_heading_the_arrows_step_over() {
        let mut l = Launcher::new();
        typed(&mut l, "no");
        show(&mut l, &["Notepad"]);
        set_files(&mut l, files(&[("notes.txt", "~/Documents"), ("nothing.md", "~")]));
        assert_eq!(l.list.items, ["Notepad", FILES, "notes.txt", "nothing.md"]);
        assert_eq!(l.list.notes, [false, true, false, false]);
        assert_eq!(l.list.detail[2], "~/Documents");
        assert_eq!(l.picked(), Some(Pick::App(0)), "files keep the app highlight");
        l.key(Key::Down);
        assert_eq!(l.picked(), Some(Pick::Found(0, 0)), "Down steps over the heading");
        assert_eq!(l.key(Key::Enter), Event::Launch(Pick::Found(0, 0)));
        assert_eq!(l.key(Key::NewLine), Event::OpenContainer(0, 0));
        l.key(Key::Up);
        assert_eq!(l.picked(), Some(Pick::App(0)), "Up steps back over it");
        assert_eq!(l.key(Key::NewLine), Event::Launch(Pick::App(0)));
        assert_eq!(l.pick(1), None, "the heading is no row");
    }

    const CONTENTS: &str = "Contents";

    fn with_two_sections() -> Launcher {
        let mut l = Launcher::new();
        typed(&mut l, "no");
        show(&mut l, &["Notepad"]);
        l.set_found(vec![
            Section { heading: FILES.into(), rows: files(&[("notes.txt", "~/Documents")]) },
            Section {
                heading: CONTENTS.into(),
                rows: files(&[("minutes.pdf", "~/Documents"), ("plan.odt", "~")]),
            },
        ]);
        l
    }

    #[test]
    fn each_found_section_hangs_under_its_heading_and_its_rows_pick_by_section() {
        let mut l = with_two_sections();
        assert_eq!(
            l.list.items,
            ["Notepad", FILES, "notes.txt", CONTENTS, "minutes.pdf", "plan.odt"]
        );
        assert_eq!(l.list.notes, [false, true, false, true, false, false]);
        assert_eq!(l.list.detail[4], "~/Documents");
        l.key(Key::Down);
        l.key(Key::Down);
        assert_eq!(l.picked(), Some(Pick::Found(1, 0)), "over both headings");
        assert_eq!(l.key(Key::Enter), Event::Launch(Pick::Found(1, 0)));
        assert_eq!(l.key(Key::NewLine), Event::OpenContainer(1, 0));
        assert_eq!(l.key(Key::Menu), Event::Context(Pick::Found(1, 0)));
        let empty_names = |l: &mut Launcher| {
            l.set_found(vec![
                Section { heading: FILES.into(), rows: Vec::new() },
                Section {
                    heading: CONTENTS.into(),
                    rows: files(&[("minutes.pdf", "~/Documents")]),
                },
            ])
        };
        empty_names(&mut l);
        assert_eq!(
            l.list.items,
            ["Notepad", CONTENTS, "minutes.pdf"],
            "an empty section shows no heading"
        );
        assert_eq!(l.pick(2), Some(Pick::Found(1, 0)), "the next keeps its number");
    }

    #[test]
    fn a_section_landing_keeps_the_highlight_unless_its_own_row_changed() {
        let mut l = with_two_sections();
        l.key(Key::Down);
        assert_eq!(l.picked(), Some(Pick::Found(0, 0)));
        let mut contents = with_two_sections().found;
        contents[1].rows.truncate(1);
        l.set_found(contents.clone());
        assert_eq!(
            l.picked(),
            Some(Pick::Found(0, 0)),
            "the contents changed, the file row stays lit"
        );
        contents[0].rows = files(&[("nothing.md", "~")]);
        l.set_found(contents);
        assert_eq!(l.picked(), Some(Pick::App(0)), "its row changed: back to the top");
    }

    #[test]
    fn what_is_found_pins_in_each_interface_at_scale_1_and_2() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let mut sections = with_two_sections();
        sections.key(Key::Down);
        sections.key(Key::Down);
        let mut no_match = Launcher::new();
        typed(&mut no_match, "zzqx");
        nothing_found(&mut no_match);
        let mut details = Launcher::new();
        typed(&mut details, "calc");
        let row = |detail: &str| Row {
            name: "Calculator".into(),
            detail: detail.into(),
            icon: Some(Canvas::new(16, 16)),
            ..Row::default()
        };
        let apps = vec![row("Scientific calculator"), row("org.kde.kcalc")];
        details.set_matches(Matches { apps, ..Matches::default() });
        let mut note = Launcher::new();
        typed(&mut note, "milk");
        set_files(&mut note, vec![Row { note: true, ..row("") }]);
        for (pin, l) in [
            ("controls/launcher_sections", sections),
            ("controls/launcher_no_match", no_match),
            ("controls/launcher_app_details", details),
            ("controls/launcher_note", note),
        ] {
            let mut got = Vec::new();
            for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
                for scale in [1, 2] {
                    let theme = Theme { scale, ..crate::interfaces::theme_for(i) };
                    let c = draw(&theme, &text, &l, None, false, None);
                    let lay = layout(&l, &theme);
                    let m = panel::margin(&theme);
                    assert_eq!(
                        (c.width as i32, c.height as i32),
                        (
                            (lay.width + m.left + m.right) * scale,
                            (lay.height + m.top + m.bottom) * scale
                        ),
                        "{pin}, {i:?} @{scale}"
                    );
                    got.push((format!("{i:?} {scale}"), fnv(&c)));
                }
            }
            crate::pins::check(pin, &got);
        }
    }

    #[test]
    fn under_dark_glass_the_pane_and_its_rows_go_dark() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let g = crate::glass::Settings {
            mode: crate::glass::Mode::Dark,
            ..crate::glass::Settings::default()
        };
        let text = TextRenderer::load(&FontConfig::default());
        let mut l = with_two_sections();
        l.key(Key::Down);
        let mut got = Vec::new();
        for scale in [1, 2] {
            let theme = Theme {
                scale,
                ..crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g)
            };
            let c = draw(&theme, &text, &l, None, false, None);
            got.push((format!("{scale}"), fnv(&c)));
        }
        crate::pins::check("controls/launcher_dark", &got);
    }

    /// 22 lines.
    fn with_every_section() -> Launcher {
        let mut l = Launcher::new();
        typed(&mut l, "no");
        let names: Vec<String> = (1..=8).map(|i| format!("Notes {i}")).collect();
        let settings = rows(&["Notifications", "Network", "Mouse", "Sounds"]);
        let apps = rows(&names.iter().map(String::as_str).collect::<Vec<_>>());
        l.set_matches(Matches { settings, apps, ..Matches::default() });
        let names: Vec<String> = (1..=8).map(|i| format!("note{i}.txt")).collect();
        let found: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "~")).collect();
        set_files(&mut l, files(&found));
        assert_eq!(l.list.items.len(), 22);
        l
    }

    /// At 200% in the work areas of 720x450 and 960x540 screens.
    #[test]
    fn in_a_short_work_area_the_panel_narrows_and_its_list_scrolls() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let big = crate::interfaces::theme_for(i).with_text_size(200);
            for room in [(720, 420), (960, 510)] {
                let at = format!("{i:?} {room:?}");
                let mut l = with_every_section();
                l.fit(room);
                settle(&mut l, &big);
                let lay = layout(&l, &big);
                assert_eq!(lay.width, (2 * W).min(room.0), "{at}");
                assert!(lay.height <= room.1, "{at}: {} tall", lay.height);
                let shown: Vec<usize> =
                    (0..22).filter(|&k| row_rect(&l, k, &big).is_some()).collect();
                let n = shown.len();
                assert!((6..22).contains(&n), "{at}: {n} lines show");
                assert_eq!(shown.first(), Some(&0), "{at}: from the top");
                let in_panel = |l: &Launcher, k: usize| {
                    let lay = layout(l, &big);
                    row_rect(l, k, &big).is_some_and(|r| r.y >= 0 && r.bottom() <= lay.height)
                };
                for _ in 0..19 {
                    l.key(Key::Down);
                }
                settle(&mut l, &big);
                assert_eq!(l.picked(), Some(Pick::Found(0, 7)), "{at}");
                assert!(in_panel(&l, 21), "{at}: the last row scrolled in");
                assert!(!in_panel(&l, 0), "{at}: the first scrolled out");
                if room == (720, 420) {
                    for scale in [1, 2] {
                        let theme = Theme { scale, ..big.clone() };
                        let c = draw(&theme, &text, &l, None, false, None);
                        let m = panel::margin(&theme);
                        let size = (lay.width + m.left + m.right, lay.height + m.top + m.bottom);
                        let want = (size.0 * scale, size.1 * scale);
                        assert_eq!((c.width as i32, c.height as i32), want, "{at} @{scale}");
                        got.push((format!("{i:?} {scale}"), fnv(&c)));
                    }
                }
                let top = l.list.top;
                assert!(wheel(&mut l, &big, -1), "{at}");
                assert_eq!(l.list.top, top - 1, "{at}: a line up");
                assert!(wheel(&mut l, &big, 1), "{at}");
                assert_eq!(l.list.top, top, "{at}");
                assert!(!wheel(&mut l, &big, 1), "{at}: no further than the last line");
                assert!(wheel(&mut l, &big, -100), "{at}");
                assert_eq!(l.list.top, 0, "{at}");
                settle(&mut l, &big);
                assert_eq!((l.list.top, l.picked()), (0, Some(Pick::Found(0, 7))), "{at}: kept");
                l.key(Key::Down);
                settle(&mut l, &big);
                assert!(in_panel(&l, 21), "{at}: a key brings the highlight back");
                for _ in 0..7 {
                    l.key(Key::Up);
                }
                settle(&mut l, &big);
                assert_eq!(l.picked(), Some(Pick::Found(0, 0)), "{at}");
                assert!(in_panel(&l, 13), "{at}: the Files heading over its first row");
                if i != Interface::Glass {
                    let list = layout(&l, &big).list.unwrap();
                    let (x, y) = (list.right() - 4, list.y + 6);
                    assert_eq!(hit(&l, x, y, &big), Hit::Bar(BarHit::Back), "{at}");
                    let top = l.list.top;
                    assert!(bar_press(&mut l, &big, BarHit::Back), "{at}");
                    assert_eq!(l.list.top, top - 1, "{at}");
                }
            }
        }
        crate::pins::check("controls/launcher_short_room", &got);
    }

    #[test]
    fn a_thumb_dragged_down_its_bar_scrolls_the_list_and_the_release_lets_go() {
        use crate::interface::Interface;
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let big = crate::interfaces::theme_for(i).with_text_size(200);
            for room in [(720, 420), (960, 510)] {
                let at = format!("{i:?} {room:?}");
                let mut l = with_every_section();
                l.fit(room);
                settle(&mut l, &big);
                let lay = layout(&l, &big);
                let sb = match lay.bar {
                    Some(sb) => sb,
                    None => {
                        let ll = listbox::layout(&l.list, lay.list.unwrap(), &controls(&big));
                        ll.scrollbar.expect("the list box's scrollbar")
                    }
                };
                let (x, y) = (sb.x + sb.width / 2, sb.y + sb.width + 2);
                let press = hit(&l, x, y, &big);
                assert!(matches!(press, Hit::Bar(BarHit::Thumb(_))), "{at}: {press:?}");
                let Hit::Bar(b) = press else { unreachable!() };
                assert!(!bar_press(&mut l, &big, b), "{at}: the grab moves nothing");
                assert!(l.bar_held(), "{at}");
                assert!(
                    bar_drag(&mut l, &big, x - 300, sb.bottom() + 40),
                    "{at}: off the bar it still steers"
                );
                let last = last_top(&l, &big, &headings(&l));
                assert_eq!(l.list.top, last, "{at}: the last line shows");
                assert!(bar_drag(&mut l, &big, x, y), "{at}: back up");
                assert_eq!(l.list.top, 0, "{at}");
                assert!(l.bar_release(), "{at}");
                assert!(!bar_drag(&mut l, &big, x, sb.bottom()), "{at}: released");
                assert_eq!(l.list.top, 0, "{at}");
            }
        }
    }

    #[test]
    fn a_held_arrow_steps_on_the_hosts_ticks_while_the_pointer_is_on_it() {
        use crate::controls::scrollbar::{REPEAT_AFTER, REPEAT_EVERY};
        let big =
            crate::interfaces::theme_for(crate::interface::Interface::Classic).with_text_size(200);
        let mut l = with_every_section();
        l.fit((720, 420));
        settle(&mut l, &big);
        let list = layout(&l, &big).list.unwrap();
        let (x, y) = (list.right() - 4, list.bottom() - 6);
        assert_eq!(hit(&l, x, y, &big), Hit::Bar(BarHit::Forward));
        assert!(bar_press(&mut l, &big, BarHit::Forward));
        assert_eq!(l.list.top, 1);
        let t0 = std::time::Instant::now();
        assert!(!bar_tick(&mut l, &big, t0));
        bar_drag(&mut l, &big, 1, 1);
        assert!(!bar_tick(&mut l, &big, t0 + REPEAT_AFTER), "off the arrow");
        bar_drag(&mut l, &big, x, y);
        assert!(bar_tick(&mut l, &big, t0 + REPEAT_AFTER + REPEAT_EVERY));
        assert_eq!(l.list.top, 2);
        assert!(l.bar_release());
        assert!(!bar_tick(&mut l, &big, t0 + REPEAT_AFTER + 3 * REPEAT_EVERY));
    }

    use crate::pins::fnv;

    #[test]
    fn with_no_app_matching_the_first_file_is_highlighted_and_up_stays_on_it() {
        let mut l = Launcher::new();
        typed(&mut l, "zq");
        set_files(&mut l, files(&[("zq.txt", "~")]));
        assert_eq!(l.picked(), Some(Pick::Found(0, 0)));
        l.key(Key::Up);
        assert_eq!(l.picked(), Some(Pick::Found(0, 0)), "nothing above but the heading");
        set_files(&mut l, Vec::new());
        assert_eq!(l.list.items, [no_results()], "no files, no heading");
        assert_eq!(l.key(Key::Enter), Event::Close);
    }

    fn with_every_kind() -> Launcher {
        let mut l = Launcher::new();
        typed(&mut l, "2+3*4");
        l.set_matches(Matches {
            calc: rows(&["= 14"]).pop(),
            settings: rows(&["Mouse"]),
            apps: rows(&["2048"]),
            ..Matches::default()
        });
        set_files(&mut l, files(&[("2+3*4.txt", "~")]));
        l
    }

    #[test]
    fn the_answer_tops_the_list_and_settings_hang_over_the_files() {
        let mut l = with_every_kind();
        assert_eq!(
            l.list.items,
            ["= 14", "2048", &settings_heading(), "Mouse", FILES, "2+3*4.txt"]
        );
        assert_eq!(l.list.notes, [false, false, true, false, true, false]);
        assert_eq!(l.picked(), Some(Pick::Calc), "the answer is highlighted");
        assert_eq!(l.key(Key::Enter), Event::Launch(Pick::Calc));
        assert_eq!(l.edit().text(), "2+3*4", "no completion under the answer");
        l.key(Key::Down);
        assert_eq!(l.picked(), Some(Pick::App(0)));
        l.key(Key::Down);
        assert_eq!(l.picked(), Some(Pick::Setting(0)), "over the heading");
        assert_eq!(l.key(Key::Enter), Event::Launch(Pick::Setting(0)));
        set_files(&mut l, files(&[("2+3*4.md", "~")]));
        assert_eq!(l.picked(), Some(Pick::Setting(0)), "new files keep it");
        l.key(Key::Down);
        assert_eq!(l.picked(), Some(Pick::Found(0, 0)));
        l.key(Key::Up);
        l.key(Key::Up);
        l.key(Key::Up);
        assert_eq!(l.picked(), Some(Pick::Calc));
    }

    #[test]
    fn windows_ranked_first_lead_under_their_heading_and_programs_get_one() {
        let mut l = Launcher::new();
        typed(&mut l, "fire");
        let (windows, apps) = (rows(&["Mozilla Firefox"]), rows(&["Firefox"]));
        l.set_matches(Matches { windows, windows_first: true, apps, ..Matches::default() });
        assert_eq!(
            l.list.items,
            [&windows_heading(), "Mozilla Firefox", &programs_heading(), "Firefox"]
        );
        assert_eq!(l.list.notes, [true, false, true, false]);
        assert_eq!(l.picked(), Some(Pick::Window(0)));
        assert_eq!(l.edit().text(), "fire", "no completion while a window leads");
        assert_eq!(l.key(Key::Enter), Event::Launch(Pick::Window(0)));
        assert_eq!(l.key(Key::Menu), Event::None, "a window row has no menu");
        l.key(Key::Down);
        assert_eq!(l.picked(), Some(Pick::App(0)), "over the Programs heading");
        l.key(Key::Up);
        l.key(Key::Up);
        assert_eq!(l.picked(), Some(Pick::Window(0)), "the heading above stays");
    }

    #[test]
    fn settings_ranked_first_lead_under_their_heading_and_programs_get_one() {
        let mut l = Launcher::new();
        typed(&mut l, "dis");
        let (settings, apps) = (rows(&["Display"]), rows(&["Display Tool"]));
        l.set_matches(Matches { settings, settings_first: true, apps, ..Matches::default() });
        assert_eq!(
            l.list.items,
            [&settings_heading(), "Display", &programs_heading(), "Display Tool"]
        );
        assert_eq!(l.picked(), Some(Pick::Setting(0)));
        assert_eq!(l.edit().text(), "dis", "no completion while a setting leads");
        assert_eq!(l.key(Key::Enter), Event::Launch(Pick::Setting(0)));
    }

    #[test]
    fn windows_ranked_after_the_programs_hang_under_them_and_the_field_completes() {
        let mut l = Launcher::new();
        typed(&mut l, "te");
        let mut m = Matches {
            windows: rows(&["notes.txt - Editor"]),
            settings: rows(&["Keyboard"]),
            apps: rows(&["Terminal"]),
            ..Matches::default()
        };
        l.set_matches(m.clone());
        assert_eq!(
            l.list.items,
            ["Terminal", &windows_heading(), "notes.txt - Editor", &settings_heading(), "Keyboard"]
        );
        assert_eq!(l.picked(), Some(Pick::App(0)));
        assert_eq!(l.edit().text(), "terminal", "completed in the typed casing");
        l.key(Key::Down);
        assert_eq!(l.picked(), Some(Pick::Window(0)));
        (m.windows, m.windows_first) = (Vec::new(), true);
        l.set_matches(m);
        assert!(
            !l.list.items.iter().any(|i| i == &windows_heading() || i == &programs_heading()),
            "no window rows, no headings for them"
        );
    }

    #[test]
    fn a_highlighted_row_is_picked_without_starting() {
        let mut l = with_every_kind();
        assert!(l.highlight(Pick::Setting(0)));
        assert_eq!(l.picked(), Some(Pick::Setting(0)));
        assert!(!l.highlight(Pick::Found(0, 3)), "no such row");
        assert_eq!(l.picked(), Some(Pick::Setting(0)));
    }

    #[test]
    fn program_and_file_rows_open_a_context_menu_from_the_keys_or_a_right_press() {
        let mut l = with_every_kind();
        assert_eq!(l.key(Key::Menu), Event::None, "the answer has no menu");
        l.key(Key::Down);
        assert_eq!(l.key(Key::Menu), Event::Context(Pick::App(0)));
        assert_eq!(l.right_press(Pick::Found(0, 0)), Event::Context(Pick::Found(0, 0)));
        assert_eq!(l.picked(), Some(Pick::Found(0, 0)), "the pressed row is lit");
        assert_eq!(l.right_press(Pick::Setting(0)), Event::None);
        assert_eq!(l.picked(), Some(Pick::Setting(0)));
        assert_eq!(l.right_press(Pick::Found(0, 3)), Event::None, "no such row");
        assert_eq!(l.picked(), Some(Pick::Setting(0)));
        assert_eq!(Launcher::new().key(Key::Menu), Event::None, "no rows");
    }

    #[test]
    fn a_rows_rect_is_where_it_hits() {
        for theme in
            [Theme::default(), crate::interfaces::theme_for(crate::interface::Interface::Glass)]
        {
            let l = with_every_kind();
            for i in [0, 1, 3, 5] {
                let r = row_rect(&l, i, &theme).expect("a shown row");
                let hit = hit(&l, r.x + 30, r.y + r.height / 2, &theme);
                assert_eq!(hit, Hit::Row(l.pick(i).unwrap()), "line {i}");
            }
            assert_eq!(row_rect(&l, 6, &theme), None, "past the last line");
        }
    }

    #[test]
    fn settings_alone_highlight_their_first_row() {
        let mut l = Launcher::new();
        typed(&mut l, "wifi");
        let settings = rows(&["Network Connections"]);
        l.set_matches(Matches { settings, ..Matches::default() });
        assert_eq!(l.list.items, [&settings_heading(), "Network Connections"]);
        assert_eq!(l.picked(), Some(Pick::Setting(0)));
        l.key(Key::Up);
        assert_eq!(l.picked(), Some(Pick::Setting(0)), "only the heading above");
        assert_eq!(l.key(Key::NewLine), Event::Launch(Pick::Setting(0)));
    }

    #[test]
    fn a_settings_row_dims_what_it_was_found_by_after_its_name() {
        let mut l = Launcher::new();
        typed(&mut l, "disk");
        let mut settings = rows(&["Advanced", "Keyboard"]);
        settings[0].detail = "low disk space".into();
        l.set_matches(Matches { settings, ..Matches::default() });
        assert_eq!(l.list.items, [&settings_heading(), "Advanced", "Keyboard"]);
        assert_eq!(l.list.detail, ["", "low disk space", ""]);
    }

    #[test]
    fn classic_and_blue_draw_the_answer_and_the_settings_heading_as_list_rows() {
        let text = TextRenderer::load(&FontConfig::default());
        let l = with_every_kind();
        for theme in
            [&Theme::default(), &crate::interfaces::theme_for(crate::interface::Interface::Blue)]
        {
            let p = theme.paint();
            let cs = p.cs;
            let lay = layout(&l, theme);
            let list = lay.list.unwrap();
            let row_h = crate::controls::listbox::ROW_H;
            assert_eq!(list.height, 6 * row_h + 4);
            let c = draw(theme, &text, &l, None, false, None);
            let inner = (list.x + 2, list.y + 2);
            let text_x = inner.0 + crate::controls::listbox::TEXT_X;
            assert_eq!(c.get(text_x, inner.1 + 2), cs.hilight.argb(), "the answer is highlighted");
            assert_eq!(c.get(text_x, inner.1 + row_h + 2), cs.window.argb());
            let rule_y = inner.1 + 2 * row_h + 7;
            let label_w = text.measure(&settings_heading(), false, theme.fonts.size_px);
            let x0 = text_x + label_w + 6;
            assert_eq!(c.get(x0, rule_y), cs.button_shadow.argb(), "the rule");
            assert_eq!(c.get(x0, rule_y + 1), cs.button_hilight.argb());
            assert_eq!(c.get(x0 - 1, rule_y), cs.window.argb(), "6 px past the label");
            let heading = Rect::new(text_x, inner.1 + 2 * row_h, label_w, row_h);
            let ink = crate::look::widgets::item::note_ink(&p, cs.window, cs.window_text).argb();
            let inks = (heading.y..heading.bottom())
                .any(|y| (heading.x..heading.right()).any(|x| c.get(x, y) == ink));
            assert!(inks, "the heading inks as a note");
            let hit_row = |k: i32| hit(&l, list.x + 30, inner.1 + k * row_h + 3, theme);
            assert_eq!(hit_row(0), Hit::Row(Pick::Calc));
            assert_eq!(hit_row(2), Hit::Panel, "the heading");
            assert_eq!(hit_row(3), Hit::Row(Pick::Setting(0)));
            assert_eq!(hit_row(5), Hit::Row(Pick::Found(0, 0)));
        }
    }

    #[test]
    fn under_glass_the_answer_is_a_result_and_settings_get_a_header() {
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Glass);
        let style = theme.look.style().unwrap();
        let text = TextRenderer::load(&FontConfig::default());
        let l = with_every_kind();
        let lay = layout(&l, &theme);
        let c = draw(&theme, &text, &l, None, false, None);
        let m = panel::margin(&theme);
        let at = |x: i32, y: i32| c.get(m.left + x, m.top + y);
        let white = 0xFFFF_FFFF;

        assert_eq!(lay.rows[0], Rect::new(12, 52, 396, 21));
        assert_eq!(lay.rows[1], Rect::new(12, 73, 396, 21));
        let lit = lay.rows[0];
        let lit_px = |x, y| part_px(style, Part::StartLitResult, lit.width, 22, x, y);
        assert_eq!(at(lit.x, lit.y + 11), lit_px(0, 11), "the answer is lit");
        assert_eq!(at(lit.x + 300, lit.y), lit_px(300, 0));
        assert_eq!(at(lit.x, lay.rows[1].y + 11), white, "the app is not");

        let head = lay.rows[2];
        assert_eq!(head, Rect::new(16, 94 + 11, 388, 21));
        let rule_y = head.y + search::at::HEAD_RULE_Y;
        let x0 = head.x + text_w("Settings (1)", search::HEADER_PX) + search::at::HEAD_RULE_GAP;
        let rule = part_px(style, Part::StartSearchRule, 1, 1, 0, 0);
        assert_eq!(at(x0, rule_y), rule, "the rule starts 8 px past the label");
        assert_eq!(at(x0 - 1, rule_y), white);
        assert_eq!(lay.rows[3], Rect::new(12, head.bottom(), 396, 21));

        let files_head = lay.rows[4];
        assert_eq!(files_head.y, lay.rows[3].bottom() + 11);
        let x0 = files_head.x + text_w("Files (1)", search::HEADER_PX) + search::at::HEAD_RULE_GAP;
        assert_eq!(at(x0, files_head.y + search::at::HEAD_RULE_Y), rule);

        let mid = |r: Rect| (r.x + 30, r.y + 10);
        let (x, y) = mid(lay.rows[3]);
        assert_eq!(hit(&l, x, y, &theme), Hit::Row(Pick::Setting(0)));
        let (x, y) = mid(head);
        assert_eq!(hit(&l, x, y, &theme), Hit::Panel);

        let mut t = crate::access::Tree::window("", (W, 300));
        let focus = access(&l, &text, 11, &mut t, crate::access::ROOT, &theme);
        assert_eq!(t.get(focus).unwrap().label(), Some("= 14"));
        for h in [&settings_heading(), FILES] {
            let n = t.find(accesskit::Role::Group, h).unwrap();
            assert_eq!(t.get(n).unwrap().children().len(), 1, "{h} holds its row");
        }
    }

    /// Glass's panel is see-through, so its icon draws as it comes.
    #[test]
    fn a_dark_symbolic_icon_takes_the_button_text_on_a_dark_panel() {
        use crate::icon::testing::{dark_glyph_hash, dark_themes};
        crate::pins::fonts();
        let mut l = Launcher::new();
        typed(&mut l, "no");
        show(&mut l, &["Notepad"]);
        let mut got = Vec::new();
        for (name, base) in dark_themes() {
            if panel::glass(&base).is_some() {
                continue;
            }
            for s in [1, 2] {
                let theme = base.scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let drawn = |icon: Canvas| draw(&theme, &text, &l, Some(&icon), false, None);
                let hash = dark_glyph_hash(&format!("{name} @{s}"), 32 * s, 1, drawn);
                got.push((format!("{name} {s}"), hash));
            }
        }
        crate::pins::check("controls/launcher_dark_icon", &got);
    }
}
