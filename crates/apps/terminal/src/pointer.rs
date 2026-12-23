//! The pointer over the grid: selection, mouse reports, the wheel, primary paste, URL clicks,
//! the hovered link and its tip; and over the scrollback bar.
//! Report encoding ported from alacritty (Apache-2.0, Copyright The Alacritty Project).

use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::{Column, Line, Point, Side as TermSide};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Hyperlink;
use alacritty_terminal::term::{Term, TermMode};
use repriseapp::tip::Rest;
use repriseapp::{BTN_LEFT, BTN_RIGHT, Ctx, Mods, PointerInput, Reply};
use reprisebus::instance::Handoff;
use reprisekit::controls::termgrid::{self, Hit, Scrollback, Side};
use reprisekit::controls::tooltip;
use reprisekit::pointer::ClickCount;
use reprisekit::raster::Rect;

use crate::Terminal;
use crate::chrome::{self, BTN_MIDDLE};
use crate::tab::Tab;
use crate::{cwd, links, urls};

/// A cell, (col, row) in the viewport.
type CellAt = (usize, usize);

/// The pointer's state over the grid.
#[derive(Default)]
pub struct Mouse {
    /// The pid of the tab the held gesture belongs to; another open tab ends the gesture.
    tab: u32,
    /// A selection whose end follows the pointer.
    selecting: bool,
    /// Presses reported to the program and not yet released: evdev button, report code with
    /// modifiers. Motion reports carry the last.
    reports: Vec<(u32, u8)>,
    clicks: ClickCount,
    /// The cell last reported to the program: motion within one cell reports nothing.
    reported: Option<CellAt>,
    /// The link under the pointer, its cells underlined.
    pub link: Option<Hyperlink>,
    /// The rest that brings up a tip: [`Mouse::link`]'s URI, or a button's name and key.
    pub tip: Option<Tip>,
    /// Counts the links hovered, so a rest tells one link from the next.
    hovers: u32,
}

#[derive(Clone, Copy)]
pub struct Tip {
    pub rest: Rest<TipOn>,
    pub shown: bool,
}

/// What a tip names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TipOn {
    /// The hovered link, by its count in [`Mouse::hovers`].
    Link(u32),
    /// The toolbar button at this index.
    Button(usize),
    /// The tab strip's + button.
    Add,
    /// The new-tab menu's arrow, on the strip or the toolbar.
    Menu,
}

impl Mouse {
    fn held(&self) -> bool {
        self.selecting || !self.reports.is_empty()
    }

    /// Start holding for the tab `pid`, ending a gesture held for another.
    fn hold(&mut self, pid: u32) {
        if self.tab != pid {
            self.end();
            self.tab = pid;
        }
    }

    fn end(&mut self) {
        self.selecting = false;
        self.reports.clear();
    }
}

/// The selection a press of `clicks` starts.
fn kind(clicks: u8) -> SelectionType {
    match clicks {
        2 => SelectionType::Semantic,
        3 => SelectionType::Lines,
        _ => SelectionType::Simple,
    }
}

fn point<T>(term: &Term<T>, (col, row): CellAt) -> Point {
    let offset = term.grid().display_offset() as i32;
    Point::new(Line(row as i32 - offset), Column(col))
}

fn side(s: Side) -> TermSide {
    match s {
        Side::Left => TermSide::Left,
        Side::Right => TermSide::Right,
    }
}

/// Start a selection of `ty` at `cell`, replacing any other.
pub fn select<T>(term: &mut Term<T>, ty: SelectionType, cell: CellAt, s: Side) {
    term.selection = Some(Selection::new(ty, point(term, cell), side(s)));
}

/// Select the whole scrollback and screen.
pub fn select_all<T>(term: &mut Term<T>) {
    use alacritty_terminal::grid::Dimensions;
    let start = Point::new(term.topmost_line(), Column(0));
    let end = Point::new(term.bottommost_line(), term.last_column());
    let mut sel = Selection::new(SelectionType::Simple, start, TermSide::Left);
    sel.update(end, TermSide::Right);
    term.selection = Some(sel);
}

/// Move the selection's end to `cell`.
pub fn extend<T>(term: &mut Term<T>, cell: CellAt, s: Side) {
    let p = point(term, cell);
    if let Some(sel) = &mut term.selection {
        sel.update(p, side(s));
    }
}

/// The report code of an evdev button: 0 left, 1 middle, 2 right.
fn button_code(button: u32) -> Option<u8> {
    match button {
        BTN_LEFT => Some(0),
        BTN_MIDDLE => Some(1),
        BTN_RIGHT => Some(2),
        _ => None,
    }
}

fn mods_code(m: Mods) -> u8 {
    4 * u8::from(m.shift) + 8 * u8::from(m.alt) + 16 * u8::from(m.ctrl)
}

/// Motion reports add this to the button code; 3 is "no button".
const MOTION: u8 = 32;
const WHEEL_UP: u8 = 64;
const WHEEL_DOWN: u8 = 65;

/// The bytes reporting button `code` pressed or released over `cell`: SGR when the program asked
/// for it, else the normal encoding, which cannot reach cells past 223 (2015 in UTF-8 mode).
pub fn report(code: u8, pressed: bool, (col, row): CellAt, mode: TermMode) -> Option<Vec<u8>> {
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if pressed { 'M' } else { 'm' };
        return Some(format!("\x1b[<{code};{};{}{end}", col + 1, row + 1).into_bytes());
    }
    let utf8 = mode.contains(TermMode::UTF8_MOUSE);
    let max = if utf8 { 2015 } else { 223 };
    if col >= max || row >= max {
        return None;
    }
    // A normal release does not say which button: 3, with the modifiers kept.
    let code = if pressed { code } else { 3 + (code & 28) };
    let mut out = vec![0x1b, b'[', b'M', 32 + code];
    for v in [col, row] {
        let v = 33 + v as u32;
        match char::from_u32(v) {
            Some(c) if utf8 && v >= 128 => out.extend(c.encode_utf8(&mut [0; 2]).as_bytes()),
            _ => out.push(v as u8),
        }
    }
    Some(out)
}

/// What a wheel turn does.
#[derive(Debug, PartialEq, Eq)]
pub enum Wheel {
    /// Scroll the view this many lines back (negative: forward).
    Scroll(i32),
    /// Write these bytes to the program.
    Write(Vec<u8>),
}

/// A wheel turn of `rows` (positive is down) over `cell`: reports when the program takes the
/// mouse, arrow keys on the alternate screen, else the scrollback moves.
pub fn wheel(rows: i32, cell: CellAt, mode: TermMode) -> Wheel {
    let n = rows.unsigned_abs() as usize;
    if mode.intersects(TermMode::MOUSE_MODE) {
        let code = if rows < 0 { WHEEL_UP } else { WHEEL_DOWN };
        let one = report(code, true, cell, mode).unwrap_or_default();
        return Wheel::Write(one.repeat(n));
    }
    if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        let lead = if mode.contains(TermMode::APP_CURSOR) {
            b'O'
        } else {
            b'['
        };
        let arrow = if rows < 0 { b'A' } else { b'B' };
        return Wheel::Write([0x1b, lead, arrow].repeat(n));
    }
    Wheel::Scroll(-rows)
}

impl Terminal {
    /// Route a pointer event: a gesture begun on the grid keeps it until the release.
    pub(crate) fn pointer(&mut self, p: PointerInput, ctx: &mut Ctx) -> Reply {
        if matches!(p, PointerInput::Press { .. }) {
            self.drop_tip();
        }
        if self.w.chrome.menu.is_some() {
            return self.chrome_pointer(p, ctx);
        }
        if self.w.tabs.current().map(Tab::pid) != Some(self.w.mouse.tab) {
            self.w.mouse.end();
        }
        let grid = chrome::grid_rect(ctx, self.w.caption);
        let bar = chrome::bar_rect(ctx, self.w.caption);
        match p {
            PointerInput::Press { x, y, button, .. }
                if self.w.chrome.press.is_none() && !self.w.mouse.held() && bar.contains(x, y) =>
            {
                self.bar_press(x, y, button, ctx)
            }
            PointerInput::Press {
                x,
                y,
                button,
                time,
                mods,
            } if self.w.chrome.press.is_none() && grid.contains(x, y) => {
                self.grid_press(x, y, button, time, mods, ctx)
            }
            PointerInput::Motion { x, y } if self.w.bar.holding() => self.bar_drag(x, y, ctx),
            PointerInput::Motion { x, y } if self.w.mouse.held() => self.grid_drag(x, y, ctx),
            PointerInput::Motion { x, y } => {
                let reply = self.chrome_pointer(p, ctx).and(self.bar_hover(x, y, ctx));
                match grid.contains(x, y) {
                    true => reply.and(self.grid_hover(x, y, ctx)),
                    false => {
                        let on = self.tip_at(x, y, ctx);
                        reply.and(self.hover(None, on, (x, y)))
                    }
                }
            }
            PointerInput::Release { button, .. } if self.w.bar.holding() => {
                match button == BTN_LEFT && self.w.bar.release() {
                    true => Reply::redraw(),
                    false => Reply::none(),
                }
            }
            PointerInput::Release { x, y, button, .. } if self.w.mouse.held() => {
                self.grid_release(x, y, button, ctx)
            }
            PointerInput::Scroll { x, y, rows } if bar.contains(x, y) => {
                if let Some(tab) = self.w.tabs.current() {
                    tab.scroll(Scroll::Delta(-rows));
                }
                Reply::redraw()
            }
            PointerInput::Scroll { x, y, rows } if grid.contains(x, y) => {
                self.grid_wheel(x, y, rows, ctx)
            }
            PointerInput::Leave if !self.w.bar.holding() => {
                let lit = self.w.bar.leave() && ctx.styled();
                let reply = self
                    .chrome_pointer(p, ctx)
                    .and(self.hover(None, None, (0, 0)));
                match lit {
                    true => reply.and(Reply::redraw()),
                    false => reply,
                }
            }
            _ => self.chrome_pointer(p, ctx),
        }
    }

    /// The open tab's scrollback, its bar and the look's shortest thumb.
    fn bar_at(&self, ctx: &Ctx) -> Option<(Scrollback, Rect, i32)> {
        let sb = self.w.tabs.current()?.scrollback();
        let bar = chrome::bar_rect(ctx, self.w.caption);
        Some((sb, bar, ctx.theme.controls().thumb_min))
    }

    /// A left press on the scrollback bar: an arrow steps a row and repeats while held, the
    /// track pages a screen, the thumb is grabbed.
    fn bar_press(&mut self, x: i32, y: i32, button: u32, ctx: &Ctx) -> Reply {
        let Some((sb, bar, thumb_min)) = self.bar_at(ctx).filter(|_| button == BTN_LEFT) else {
            return Reply::none();
        };
        let Some(hit) = termgrid::bar_hit(sb, bar, thumb_min, x, y) else {
            return Reply::none();
        };
        let rows = self.w.bar.press(hit, sb.rows as i64);
        if let Some(tab) = self.w.tabs.current() {
            tab.scroll(Scroll::Delta(-rows as i32));
        }
        Reply {
            tick: self.w.bar.ticking(),
            ..Reply::redraw()
        }
    }

    /// The pointer at (`x`, `y`) with the bar held: a grabbed thumb follows it wherever it goes.
    fn bar_drag(&mut self, x: i32, y: i32, ctx: &Ctx) -> Reply {
        let Some((sb, bar, thumb_min)) = self.bar_at(ctx) else {
            return Reply::none();
        };
        let lit = self
            .w
            .bar
            .hover(termgrid::bar_hit(sb, bar, thumb_min, x, y));
        let to = self
            .w
            .bar
            .grab()
            .map(|grab| termgrid::bar_drag(sb, bar, thumb_min, y, grab))
            .filter(|&to| to != sb.offset);
        if let (Some(to), Some(tab)) = (to, self.w.tabs.current()) {
            tab.scroll_to(to);
        }
        match to.is_some() || (lit && ctx.styled()) {
            true => Reply::redraw(),
            false => Reply::none(),
        }
    }

    /// The pointer moved with no button held: the bar part under it lights.
    fn bar_hover(&mut self, x: i32, y: i32, ctx: &Ctx) -> Reply {
        let on = chrome::bar_rect(ctx, self.w.caption).contains(x, y);
        let hit = self
            .bar_at(ctx)
            .filter(|_| on)
            .and_then(|(sb, bar, thumb_min)| termgrid::bar_hit(sb, bar, thumb_min, x, y));
        match self.w.bar.hover(hit) && ctx.styled() {
            true => Reply::redraw(),
            false => Reply::none(),
        }
    }

    /// A host tick: a held arrow steps once it repeats, while the pointer is on it.
    pub(crate) fn bar_tick(&mut self) -> Reply {
        let rows = self.w.bar.tick(std::time::Instant::now());
        if let Some(tab) = self.w.tabs.current().filter(|_| rows != 0) {
            tab.scroll(Scroll::Delta(-rows as i32));
        }
        Reply {
            redraw: rows != 0,
            tick: self.w.bar.ticking(),
            ..Reply::none()
        }
    }

    /// The cell under (`x`, `y`), the point first pulled inside the grid's cells.
    fn cell_at(&mut self, x: i32, y: i32, ctx: &Ctx) -> Option<Hit> {
        let ((cols, rows), _) = self.w.fitted?;
        let m = self.metrics(self.w.scale);
        let s = self.w.scale.max(1);
        let area = chrome::grid_rect(ctx, self.w.caption);
        let x = x.clamp(area.x, area.x + (cols as i32 * m.cell_w - 1) / s);
        let y = y.clamp(area.y, area.y + (rows as i32 * m.cell_h - 1) / s);
        termgrid::hit(&m, area, s, x, y).map(|h| Hit {
            col: h.col.min(cols - 1),
            row: h.row.min(rows - 1),
            ..h
        })
    }

    fn grid_press(
        &mut self,
        x: i32,
        y: i32,
        button: u32,
        time: u32,
        mods: Mods,
        ctx: &Ctx,
    ) -> Reply {
        let Some(hit) = self.cell_at(x, y, ctx) else {
            return Reply::none();
        };
        let cell = (hit.col, hit.row);
        if button == BTN_LEFT
            && mods.ctrl
            && let Some(open) = self.open_url(cell)
        {
            return open;
        }
        let Some(tab) = self.w.tabs.current() else {
            return Reply::none();
        };
        let mode = tab.mode();
        self.w.mouse.hold(tab.pid());
        if mode.intersects(TermMode::MOUSE_MODE) && !mods.shift {
            let Some(code) = button_code(button) else {
                return Reply::none();
            };
            let code = code + mods_code(mods);
            self.w.mouse.reports.retain(|&(b, _)| b != button);
            self.w.mouse.reports.push((button, code));
            self.w.mouse.reported = Some(cell);
            if let Some(bytes) = report(code, true, cell, mode) {
                tab.write(bytes.into());
            }
            return Reply::none();
        }
        match button {
            BTN_LEFT => {
                let clicks = self
                    .w
                    .mouse
                    .clicks
                    .press(ctx.theme.metrics.click(x, y, time));
                tab.with_term(|t| select(t, kind(clicks), cell, hit.side));
                self.w.mouse.selecting = true;
                Reply::redraw()
            }
            BTN_MIDDLE => Reply {
                paste_primary: true,
                ..Default::default()
            },
            BTN_RIGHT => {
                let selected = tab.selection().is_some_and(|s| !s.is_empty());
                self.open_grid_menu(self.address_at(cell), selected, (x, y), ctx, false)
            }
            _ => Reply::none(),
        }
    }

    /// Select everything in the tab, offered as the primary selection.
    pub(crate) fn select_all(&mut self) -> Reply {
        let Some(tab) = self.w.tabs.current() else {
            return Reply::none();
        };
        tab.with_term(select_all);
        Reply {
            copy_primary: tab.selection().filter(|s| !s.is_empty()),
            ..Reply::redraw()
        }
    }

    fn grid_drag(&mut self, x: i32, y: i32, ctx: &Ctx) -> Reply {
        let Some(hit) = self.cell_at(x, y, ctx) else {
            return Reply::none();
        };
        let cell = (hit.col, hit.row);
        let Some(tab) = self.w.tabs.current() else {
            return Reply::none();
        };
        if self.w.mouse.selecting {
            tab.with_term(|t| extend(t, cell, hit.side));
            return Reply::redraw();
        }
        match self.w.mouse.reports.last() {
            Some(&(_, code)) => {
                let mode = tab.mode();
                if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
                    && self.w.mouse.reported != Some(cell)
                {
                    self.w.mouse.reported = Some(cell);
                    if let Some(bytes) = report(code + MOTION, true, cell, mode) {
                        tab.write(bytes.into());
                    }
                }
                Reply::none()
            }
            None => Reply::none(),
        }
    }

    /// Motion with no button held, reported when the program asked for all motion.
    fn grid_hover(&mut self, x: i32, y: i32, ctx: &Ctx) -> Reply {
        let Some(hit) = self.cell_at(x, y, ctx) else {
            return Reply::none();
        };
        let cell = (hit.col, hit.row);
        let Some(tab) = self.w.tabs.current() else {
            return Reply::none();
        };
        let mode = tab.mode();
        if mode.contains(TermMode::MOUSE_MOTION) && self.w.mouse.reported != Some(cell) {
            self.w.mouse.reported = Some(cell);
            if let Some(bytes) = report(3 + MOTION, true, cell, mode) {
                tab.write(bytes.into());
            }
        }
        let link = tab.link_at(cell);
        self.hover(link, None, (x, y))
    }

    /// The pointer at `at` over `link`, or off the grid over `button` with a tip: another link
    /// underlines, and a rest on either brings up its tip, which goes once the pointer moves off.
    fn hover(&mut self, link: Option<Hyperlink>, button: Option<TipOn>, at: (i32, i32)) -> Reply {
        let m = &mut self.w.mouse;
        let changed = m.link != link;
        if changed {
            m.link = link;
            m.hovers = m.hovers.wrapping_add(1);
        }
        let was = m.tip;
        let shown = was.is_some_and(|t| t.shown);
        let on = match m.link {
            Some(_) => Some(TipOn::Link(m.hovers)),
            None => button,
        };
        let rest = Rest::moved(
            was.map(|t| t.rest),
            on,
            at,
            shown,
            std::time::Instant::now(),
        );
        let kept = shown && rest == was.map(|t| t.rest);
        m.tip = rest.map(|rest| Tip { rest, shown: kept });
        let gone = shown && !kept;
        if gone {
            self.w.full = true;
        }
        Reply {
            redraw: changed || gone,
            tick: self.w.mouse.tip.is_some_and(|t| !t.shown),
            ..Reply::none()
        }
    }

    /// A host tick: the tip comes up once the pointer rested [`tooltip::SHOW_MS`].
    pub(crate) fn tip_tick(&mut self) -> Reply {
        let Some(t) = &mut self.w.mouse.tip else {
            return Reply::none();
        };
        if t.shown {
            return Reply::none();
        }
        let delay = std::time::Duration::from_millis(tooltip::SHOW_MS.into());
        if t.rest.due(std::time::Instant::now(), delay) {
            t.shown = true;
            return Reply::redraw();
        }
        Reply {
            tick: true,
            ..Reply::none()
        }
    }

    /// Take down the tip, up or waiting; the next motion over its link or button waits afresh.
    pub(crate) fn drop_tip(&mut self) {
        if self.w.mouse.tip.take().is_some_and(|t| t.shown) {
            self.w.full = true;
        }
    }

    /// The tip's text when it is up (the hovered link's URI, a button's name and key), and
    /// where the pointer rested.
    pub(crate) fn tip(&self) -> Option<(String, (i32, i32))> {
        let tip = self.w.mouse.tip.filter(|t| t.shown)?;
        let text = match tip.rest.on {
            TipOn::Link(_) => self.w.mouse.link.as_ref()?.uri().to_owned(),
            on => self.button_tip(on)?,
        };
        Some((text, tip.rest.at))
    }

    fn grid_release(&mut self, x: i32, y: i32, button: u32, ctx: &Ctx) -> Reply {
        let cell = self.cell_at(x, y, ctx).map(|h| (h.col, h.row));
        self.release_button(button, cell)
    }

    /// A modal child covers the window, which will not see the release: each button reported to
    /// the program is reported released on the last cell, a sweep ends and offers its text as the
    /// primary selection with the next reply, and a chrome press ends.
    pub(crate) fn let_go(&mut self) {
        if self.w.tabs.current().map(Tab::pid) == Some(self.w.mouse.tab) {
            let cell = self.w.mouse.reported;
            let held: Vec<u32> = self.w.mouse.reports.iter().map(|&(b, _)| b).collect();
            for button in held {
                self.release_button(button, cell);
            }
            if self.w.mouse.selecting {
                self.primary = self.release_button(BTN_LEFT, cell).copy_primary;
            }
        }
        self.w.mouse.end();
        self.w.bar.release();
        if self.chrome_let_go().is_some() {
            self.w.chrome.dirty = true;
        }
    }

    /// Button `button` let go over `cell`: a press reported to the program is reported released
    /// there, and the left button's selection sweep ends.
    fn release_button(&mut self, button: u32, cell: Option<CellAt>) -> Reply {
        let Some(tab) = self.w.tabs.current() else {
            self.w.mouse.end();
            return Reply::none();
        };
        if let Some(i) = self.w.mouse.reports.iter().position(|&(b, _)| b == button) {
            let (_, code) = self.w.mouse.reports.remove(i);
            let mode = tab.mode();
            if mode.intersects(TermMode::MOUSE_MODE)
                && let Some(bytes) = cell.and_then(|c| report(code, false, c, mode))
            {
                tab.write(bytes.into());
            }
            return Reply::none();
        }
        if self.w.mouse.selecting && button == BTN_LEFT {
            self.w.mouse.selecting = false;
            return Reply {
                copy_primary: tab.selection().filter(|s| !s.is_empty()),
                ..Default::default()
            };
        }
        Reply::none()
    }

    fn grid_wheel(&mut self, x: i32, y: i32, rows: i32, ctx: &Ctx) -> Reply {
        let Some(hit) = self.cell_at(x, y, ctx) else {
            return Reply::none();
        };
        let Some(tab) = self.w.tabs.current() else {
            return Reply::none();
        };
        match wheel(rows, (hit.col, hit.row), tab.mode()) {
            Wheel::Scroll(n) => {
                tab.scroll(Scroll::Delta(n));
                Reply::redraw()
            }
            Wheel::Write(bytes) => {
                tab.write(bytes.into());
                Reply::none()
            }
        }
    }

    /// Open the link or the URL drawn at `cell`; None when there is neither. A link
    /// [`links::target`] refuses takes the click and opens nothing.
    fn open_url(&mut self, cell: CellAt) -> Option<Reply> {
        let target = self.address_at(cell)?.target;
        Some(target.map_or_else(Reply::none, |t| self.open_target(t)))
    }

    /// The link or the URL drawn at the cell (`col`, `row`).
    pub(crate) fn address_at(&self, (col, row): CellAt) -> Option<links::Found> {
        if row >= self.w.snap.rows {
            return None;
        }
        let host = cwd::hostname();
        if let Some(link) = self.w.tabs.current()?.link_at((col, row)) {
            let target = links::target(link.uri(), &host);
            let uri = link.uri().to_owned();
            return Some(links::Found { uri, target });
        }
        let (text, at) = self.w.tabs.current()?.text_at((col, row))?;
        let uri = urls::at(&text, at).filter(|uri| uri.len() <= links::URI_MAX)?;
        let target = match uri.starts_with("file://") {
            true => links::target(&uri, &host),
            false => Some(links::Target::Uri(uri.clone())),
        };
        Some(links::Found { uri, target })
    }

    /// Open `target`: a URI with xdg-open, a file with the token the reply asks for
    /// ([`Terminal::open_file`]).
    pub(crate) fn open_target(&mut self, target: links::Target) -> Reply {
        match target {
            links::Target::Uri(uri) => Reply {
                spawn: vec![vec!["xdg-open".into(), uri.into()]],
                ..Reply::none()
            },
            links::Target::File(path) => {
                self.files.push_back(path);
                Reply {
                    handoffs: 1,
                    ..Reply::none()
                }
            }
        }
    }

    /// Start the oldest file link waiting, handed `handoff`, on a thread: [`links::opening`]
    /// reads the file, the MIME globs and the application folders.
    pub(crate) fn open_file(&mut self, handoff: Handoff) -> Reply {
        if let Some(path) = self.files.pop_front() {
            let terminal = repriseconf::current().terminal.clone();
            std::thread::spawn(move || {
                let apps = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
                let globs = reprisefs::apps::mime_globs();
                let open = links::opening(&path, &globs, &apps, &terminal);
                repriseapp::spawn_opening(&open, &handoff);
            });
        }
        Reply::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    fn term(text: &str) -> Term<VoidListener> {
        let mut t = Term::new(Config::default(), &TermSize::new(20, 4), VoidListener);
        Processor::<StdSyncHandler>::new().advance(&mut t, text.as_bytes());
        t
    }

    #[test]
    fn drag_selects_simple() {
        let mut t = term("hello world\r\nsecond line");
        select(&mut t, SelectionType::Simple, (2, 0), Side::Left);
        assert_eq!(
            t.selection_to_string(),
            None,
            "a press alone selects nothing"
        );
        extend(&mut t, (3, 1), Side::Right);
        assert_eq!(t.selection_to_string().as_deref(), Some("llo world\nseco"));
    }

    #[test]
    fn double_click_word() {
        let mut t = term("one two-three four");
        select(&mut t, kind(2), (6, 0), Side::Left);
        assert_eq!(t.selection_to_string().as_deref(), Some("two-three"));
    }

    #[test]
    fn triple_click_line() {
        let mut t = term("first\r\nthe whole line\r\nlast");
        select(&mut t, kind(3), (5, 1), Side::Left);
        assert_eq!(t.selection_to_string().as_deref(), Some("the whole line\n"));
    }

    #[test]
    fn copy_wide_and_combining() {
        let mut t = term("x日本e\u{301}y");
        select(&mut t, SelectionType::Simple, (1, 0), Side::Left);
        extend(&mut t, (5, 0), Side::Right);
        assert_eq!(t.selection_to_string().as_deref(), Some("日本e\u{301}"));
    }

    #[test]
    fn mouse_report_sgr() {
        let sgr = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(report(0, true, (4, 2), sgr), Some(b"\x1b[<0;5;3M".to_vec()));
        assert_eq!(
            report(0, false, (4, 2), sgr),
            Some(b"\x1b[<0;5;3m".to_vec())
        );
        let ctrl = Mods {
            ctrl: true,
            ..Mods::default()
        };
        assert_eq!(
            report(2 + mods_code(ctrl), true, (0, 0), sgr),
            Some(b"\x1b[<18;1;1M".to_vec())
        );
        let normal = TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(report(0, true, (4, 2), normal), Some(b"\x1b[M %#".to_vec()));
        assert_eq!(
            report(1, false, (4, 2), normal),
            Some(b"\x1b[M#%#".to_vec())
        );
        assert_eq!(
            report(0, true, (223, 0), normal),
            None,
            "past the normal limit"
        );
        let utf8 = normal | TermMode::UTF8_MOUSE;
        assert_eq!(
            report(0, true, (200, 0), utf8),
            Some("\x1b[M \u{e9}!".as_bytes().to_vec())
        );
    }

    #[test]
    fn wheel_scrolls_or_reports() {
        let plain = TermMode::default();
        assert_eq!(wheel(-3, (0, 0), plain), Wheel::Scroll(3));
        assert_eq!(wheel(3, (0, 0), plain), Wheel::Scroll(-3));
        let alt = plain | TermMode::ALT_SCREEN;
        assert_eq!(
            wheel(-2, (0, 0), alt),
            Wheel::Write(b"\x1b[A\x1b[A".to_vec())
        );
        assert_eq!(
            wheel(1, (0, 0), alt | TermMode::APP_CURSOR),
            Wheel::Write(b"\x1bOB".to_vec())
        );
        let sgr = alt | TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(
            wheel(1, (1, 1), sgr),
            Wheel::Write(b"\x1b[<65;2;2M".to_vec())
        );
    }
}
