//! A Details list as a program's window uses it: the `ListView` and what the pointer and keys do to
//! it, so each window keeps only what its rows mean.

use crate::keys::{self, BoxPaste};
use crate::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Ctx, Event, KeyInput, PointerInput, Reply};
use reprisekit::classic::widgets::{Axis, ScrollHit};
use reprisekit::controls::listview::{self, Column, ListView, NUDGE, Row, Rows};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::look::widgets::item;
use reprisekit::pointer::Click;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::selection::{Mods, TypeAhead};
use reprisekit::textedit::{FieldPress, TextEdit, keysym};
use std::time::Instant;

pub struct List<R: Rows = Vec<Row>> {
    pub view: ListView<R>,
    box_paste: BoxPaste,
    rename_press: FieldPress,
    /// [`List::reselect`] moved the selected row, which no [`List::settle`] has shown yet.
    moved: bool,
    /// The list's and a row's height at the last [`List::settle`].
    settled: (i32, i32),
}

/// None for what no list takes: another button, a finger, the pointer leaving.
pub fn list_input(ev: &Event) -> Option<listview::Input> {
    let Event::Pointer(p) = ev else {
        return (*ev == Event::Tick).then(|| listview::Input::Tick(Instant::now()));
    };
    Some(match *p {
        PointerInput::Press { x, y, button: BTN_LEFT, .. } => listview::Input::Press(x, y),
        PointerInput::Motion { x, y } => listview::Input::Motion(x, y),
        PointerInput::Release { x, y, button: BTN_LEFT, .. } => listview::Input::Release(x, y),
        PointerInput::Scroll { x, y, rows } => listview::Input::Scroll(x, y, rows),
        PointerInput::ScrollAcross { x, y, cols } => listview::Input::ScrollAcross(x, y, cols),
        _ => return None,
    })
}

/// The wheel turned over `view` in `r`, with nothing drawn over the list.
pub fn wheel<R: Rows>(view: &mut ListView<R>, rows: i32, r: Rect, cm: &ControlMetrics) -> Reply {
    let lay = listview::layout(view, r, cm);
    let (y, lights) = (view.row_rect(&lay, 0).y, view.lights());
    match view.scroll(rows.into(), &lay) {
        true => Reply::scrolled(view.scrolled(&listview::layout(view, r, cm), y, lights)),
        false => Reply::none(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Row(usize),
    /// A left double click.
    Activate(usize),
    Background,
    /// A left press on column `n`'s title, which holds it; the release on it is the click.
    Column(usize),
    Redraw,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Released {
    pub redraw: bool,
    /// The column whose title the press and the release were both on: a click that sorts by it.
    pub column: Option<usize>,
    /// A title dragged to another place ([`ListView::reorder`]): the column's old and new index.
    /// The window moves its columns, as it owns what each one shows.
    pub moved: Option<(usize, usize)>,
}

/// The character `k` adds to `typed`, None for a key with Ctrl or Alt or any other.
pub fn typed_char(k: &KeyInput, typed: &TypeAhead) -> Option<char> {
    let mut chars = k.utf8.as_deref()?.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if typed.takes(c) && !k.mods.ctrl && !k.mods.alt => Some(c),
        _ => None,
    }
}

impl<R: Rows + Default> List<R> {
    pub fn new(columns: Vec<Column>) -> List<R> {
        List {
            view: ListView { columns, frame: false, ..Default::default() },
            box_paste: BoxPaste::default(),
            rename_press: FieldPress::default(),
            moved: false,
            settled: (0, 0),
        }
    }

    pub fn begin_rename(&mut self, i: usize, name: &str) {
        self.view.edit = Some((i, TextEdit::new(name, true)));
        self.box_paste.opened();
        self.rename_press = FieldPress::default();
    }

    /// The clipboard half of a key; `None` with no name box open. [`List::rename_paste`] puts the
    /// text of a Ctrl+V in.
    pub fn rename_clipboard(&mut self, k: &KeyInput) -> Option<Reply> {
        let (_, ed) = self.view.edit.as_ref()?;
        Some(self.box_paste.key(ed, k))
    }

    /// What the pointer does in the open name box; [`List::rename_paste`] puts in the text that a
    /// middle press asks for. `None` for a press off the box and all else it leaves.
    pub fn rename_pointer(&mut self, p: &PointerInput, r: Rect, ctx: &Ctx) -> Option<bool> {
        let (mut x, mut y) = match *p {
            PointerInput::Press { x, y, .. } => (x, y),
            PointerInput::Motion { x, y } if self.rename_press.holding() => (x, y),
            PointerInput::Release { button: BTN_LEFT, .. } => {
                self.rename_press.release();
                self.offer_rename_pick();
                return None;
            }
            _ => return None,
        };
        let lay = self.layout(r, ctx);
        let px = ctx.theme.fonts.size_px;
        let row = self.view.edit.as_ref()?.0;
        if self.rename_press.holding() {
            let b = self.view.edit_box(&lay, row, &ctx.text, px);
            (x, y) = (x.clamp(b.x, b.right() - 1), b.y);
        }
        let at = self.view.edit_index_at(&lay, row, (x, y), &ctx.text, px)?;
        let (_, ed) = self.view.edit.as_mut()?;
        Some(match *p {
            PointerInput::Press { button: BTN_LEFT, time, mods, .. } => {
                let click = ctx.theme.metrics.click(x, y, time);
                self.rename_press.press(ed, at, click, mods.shift);
                true
            }
            PointerInput::Press { button: BTN_MIDDLE, .. } => self.box_paste.middle_press(ed, at),
            PointerInput::Press { button: BTN_RIGHT, .. } => {
                ed.press_for_menu(at);
                true
            }
            PointerInput::Motion { .. } => self.rename_press.motion(ed, at),
            _ => false,
        })
    }

    /// `None` when no open box asked for the text, else whether the box changed.
    pub fn rename_paste(&mut self, text: &str, banned: &[char]) -> Option<bool> {
        let ed = self.view.edit.as_mut().map(|(_, ed)| ed);
        self.box_paste.put(ed, text, banned)
    }

    /// Shift let go: the name box's pick is offered as the primary selection.
    pub fn rename_key_up(&mut self, k: &KeyInput) {
        if keysym::is_shift(k.sym) {
            self.offer_rename_pick();
        }
    }

    fn offer_rename_pick(&mut self) {
        keys::note_box_pick(self.view.edit.as_mut().map(|(_, ed)| ed));
    }

    pub fn layout(&self, r: Rect, ctx: &Ctx) -> listview::Layout {
        listview::layout(&self.view, r, &ctx.theme.controls())
    }

    /// For a reader: nothing is picked. True when it scrolled.
    pub fn reveal(&mut self, row: usize, r: Rect, ctx: &Ctx) -> bool {
        let lay = self.layout(r, ctx);
        self.view.reveal(row, &lay)
    }

    pub fn selected(&self) -> Option<usize> {
        self.view.selection.single()
    }

    pub fn menu_anchor(&self, lay: &listview::Layout) -> (i32, i32) {
        self.view.menu_anchor(lay)
    }

    /// Called after each event: holding the keyboard, the list sits on a row (the first, unselected,
    /// if none) and rings it once cues show; else no ring. Returns whether either changed.
    pub fn hold_keys(&mut self, holds: bool) -> bool {
        let v = &mut self.view;
        let before = (v.selection.focus, v.focus_ring);
        if holds {
            v.selection.enter(v.rows.len());
            v.focus_ring |= crate::focus_cues();
        } else {
            v.focus_ring = false;
        }
        before != (v.selection.focus, v.focus_ring)
    }

    pub fn select(&mut self, i: Option<usize>, r: Rect, ctx: &Ctx) {
        let lay = self.layout(r, ctx);
        self.view.select(i, &lay);
    }

    fn bar_at(&self, x: i32, y: i32, r: Rect, ctx: &Ctx) -> Option<(Axis, ScrollHit)> {
        if !r.contains(x, y) {
            return None;
        }
        let lay = self.layout(r, ctx);
        let on = |b: Option<Rect>| b.is_some_and(|b| b.contains(x, y));
        if !on(lay.scrollbar) && !on(lay.hscroll) {
            return None;
        }
        self.view.hit(&lay, x, y).bar()
    }

    fn column_at(&self, x: i32, y: i32, r: Rect, ctx: &Ctx) -> Option<usize> {
        if !r.contains(x, y) {
            return None;
        }
        self.view.hit(&self.layout(r, ctx), x, y).column()
    }

    /// Any button selects the row under it; the left one also works the scrollbars.
    pub fn press(&mut self, at: Click, button: u32, r: Rect, ctx: &Ctx) -> Press {
        let (x, y) = (at.x, at.y);
        // Every look draws a held title; only a styled one draws a lit bar part.
        let lit = button == BTN_LEFT && {
            let over = self.bar_at(x, y, r, ctx);
            let column = self.column_at(x, y, r, ctx);
            (self.view.bars.press_bar(over) && ctx.styled()) | self.view.header.press(column, false)
        };
        let lay = self.layout(r, ctx);
        let moved = |b: bool| if b || lit { Press::Redraw } else { Press::None };
        let hit = self.view.hit(&lay, x, y);
        // A right click between two left ones does not break the pair.
        let activated = button == BTN_LEFT && self.view.activated(hit, at).is_some();
        match hit {
            listview::Hit::Row(i) => {
                self.view.select(Some(i), &lay);
                if activated { Press::Activate(i) } else { Press::Row(i) }
            }
            listview::Hit::Background => {
                self.view.select(None, &lay);
                Press::Background
            }
            _ if button != BTN_LEFT => moved(false),
            listview::Hit::Header(n) => {
                self.view.press_header(n, x);
                Press::Column(n)
            }
            _ => {
                let at = (self.view.top_in(&lay), self.view.left_in(&lay));
                let press = listview::Input::Press(x, y);
                self.view.pointer(press, &lay, r, false);
                ctx.tick_while(self.view.thumb.ticking());
                moved((self.view.top_in(&lay), self.view.left_in(&lay)) != at)
            }
        }
    }

    /// True when a held arrow scrolled.
    pub fn tick(&mut self, r: Rect, ctx: &Ctx) -> bool {
        ctx.tick_while(self.view.thumb.ticking());
        let (lay, tick) = (self.layout(r, ctx), listview::Input::Tick(Instant::now()));
        self.view.pointer(tick, &lay, r, false) == Some(listview::Took::Moved)
    }

    /// True when something moved or lit.
    pub fn motion(&mut self, x: i32, y: i32, r: Rect, ctx: &Ctx) -> bool {
        if r.contains(x, y) || self.view.resizing.is_some() {
            keys::note_pointer(self.view.shape(&self.layout(r, ctx), x, y));
        }
        if self.view.resizing.is_some() {
            let lay = self.layout(r, ctx);
            let drag = listview::Input::Motion(x, y);
            return self.view.pointer(drag, &lay, r, false) == Some(listview::Took::Moved);
        }
        if self.view.moving.is_some() {
            let lay = self.layout(r, ctx);
            let drawn = self.view.drag_header(&lay, x);
            if self.view.moving.is_some_and(|m| m.live) {
                return drawn;
            }
        }
        let over = self.bar_at(x, y, r, ctx);
        let column = self.column_at(x, y, r, ctx);
        let held = self.view.header.holding();
        let lit = (self.view.bars.motion(over) && ctx.styled())
            | (self.view.header.motion(column) && (held || ctx.styled()));
        if !self.view.thumb.holding() {
            let lay = self.layout(r, ctx);
            let row = !held && item::boxed(&ctx.theme.paint()) && self.view.hover(&lay, x, y);
            let tip = (self.view).rest_at(&lay, x, y, &ctx.text, ctx.theme.fonts.size_px);
            return lit | row | tip;
        }
        let lay = self.layout(r, ctx);
        let drag = listview::Input::Motion(x, y);
        self.view.pointer(drag, &lay, r, false) == Some(listview::Took::Moved) || lit
    }

    pub fn release(&mut self, ctx: &Ctx) -> Released {
        let held = self.view.header.holding() || self.view.moving.is_some_and(|m| m.live);
        let column = self.view.header.release();
        let moved = self.view.drop_header();
        let bars = self.let_go();
        Released { redraw: held || (bars && ctx.styled()), column, moved }
    }

    /// For a window that will not see the release. True when a lit part let go.
    pub fn let_go(&mut self) -> bool {
        self.view.thumb.release();
        self.view.resizing = None;
        let moving = self.view.cancel_move();
        let column = self.view.header.holding();
        self.view.header.release();
        self.view.bars.release_bar() || column || moving
    }

    /// Esc during a divider drag: the column takes back the width it had. True when one was held.
    pub fn cancel_resize(&mut self) -> bool {
        self.view.cancel_resize()
    }

    pub fn leave(&mut self, ctx: &Ctx) -> bool {
        let moving = self.view.cancel_move();
        let row = self.view.unhover();
        self.view.tip = None;
        ((self.view.bars.leave() | self.view.header.leave()) && ctx.styled()) || moving || row
    }

    /// A motion, left release or leave that the window's form sees too, wherever the pointer is.
    pub fn follow_pointer(&mut self, ev: &PointerInput, r: Rect, ctx: &Ctx) -> Released {
        let redraw = match *ev {
            PointerInput::Motion { x, y } => self.motion(x, y, r, ctx),
            PointerInput::Release { button: BTN_LEFT, .. } => return self.release(ctx),
            PointerInput::Leave => self.leave(ctx),
            _ => false,
        };
        Released { redraw, column: None, moved: None }
    }

    pub fn wheel(&mut self, rows: i32, r: Rect, ctx: &Ctx) -> Reply {
        wheel(&mut self.view, rows, r, &ctx.theme.controls())
    }

    pub fn wheel_across(&mut self, cols: i32, r: Rect, ctx: &Ctx) -> bool {
        let lay = self.layout(r, ctx);
        let by = cols.saturating_mul(reprisekit::pointer::COLUMN_PX);
        self.view.hscroll(by, &lay)
    }

    /// `None` for a key the list does not take.
    pub fn key(&mut self, k: &KeyInput, r: Rect, ctx: &Ctx) -> Option<bool> {
        if k.sym == keysym::ESCAPE && (self.view.cancel_move() || self.view.cancel_resize()) {
            return Some(true);
        }
        let lay = self.layout(r, ctx);
        if let Some(c) = typed_char(k, &self.view.typed) {
            return Some(self.view.jump(c, &lay));
        }
        let page = lay.rows.max(1) as i64;
        let step = match k.sym {
            keysym::LEFT | keysym::KP_LEFT if lay.hscroll.is_some() => {
                return Some(self.view.hscroll(-NUDGE, &lay));
            }
            keysym::RIGHT | keysym::KP_RIGHT if lay.hscroll.is_some() => {
                return Some(self.view.hscroll(NUDGE, &lay));
            }
            keysym::UP | keysym::KP_UP => -1,
            keysym::DOWN | keysym::KP_DOWN => 1,
            keysym::HOME | keysym::KP_HOME => i64::MIN / 2,
            keysym::END | keysym::KP_END => i64::MAX / 2,
            keysym::PAGE_UP | keysym::KP_PAGE_UP => -page,
            keysym::PAGE_DOWN | keysym::KP_PAGE_DOWN => page,
            _ => return None,
        };
        self.view.focus_ring = true;
        Some(self.view.step(step, &lay, Mods::default()))
    }

    /// The column whose title or right divider is there: a right click on it opens the header menu.
    pub fn header_at(&self, x: i32, y: i32, r: Rect, ctx: &Ctx) -> Option<usize> {
        if !r.contains(x, y) {
            return None;
        }
        match self.view.hit(&self.layout(r, ctx), x, y) {
            listview::Hit::Header(i) | listview::Hit::Divider(i) => Some(i),
            _ => None,
        }
    }

    /// True when the width changed.
    pub fn fit_column(&mut self, i: usize, ctx: &Ctx) -> bool {
        let (p, px) = (ctx.theme.paint(), ctx.theme.fonts.size_px);
        (self.view).fit_column(i, &ctx.text, &p, px, ctx.theme.controls().text)
    }

    /// The last column takes what the others leave of the body in `r`, however little.
    pub fn fit_last(&mut self, r: Rect, ctx: &Ctx) {
        let room = self.layout(r, ctx).body.width;
        if let Some(last) = self.view.columns.last_mut() {
            last.least = listview::MIN_COL_W;
            self.fit(self.view.columns.len() - 1, room, ctx);
        }
    }

    /// [`ListView::fit`].
    pub fn fit(&mut self, fills: usize, room: i32, ctx: &Ctx) {
        let (p, px) = (ctx.theme.paint(), ctx.theme.fonts.size_px);
        self.view.fit(fills, room, &ctx.text, &p, px);
    }

    pub fn follow(&mut self, r: Rect, ctx: &Ctx) {
        let lay = self.layout(r, ctx);
        self.view.follow(&lay);
    }

    /// The rows were read again and the selected one is at `i` now.
    pub fn reselect(&mut self, i: Option<usize>) {
        self.moved |= self.selected() != i;
        self.view.selection.set_only(i);
    }

    /// Before a draw: shows the selected row if it moved or the list's height or text size changed,
    /// else leaves the list where it was scrolled.
    pub fn settle(&mut self, r: Rect, ctx: &Ctx) {
        let lay = self.layout(r, ctx);
        let sizes = (r.height, lay.row_h());
        if std::mem::take(&mut self.moved) | (self.settled != sizes) {
            self.settled = sizes;
            self.view.follow(&lay);
        }
    }

    pub fn draw(&self, c: &mut Canvas, r: Rect, ctx: &Ctx) {
        let lay = self.layout(r, ctx);
        listview::draw(
            c,
            &ctx.text,
            &ctx.theme.paint(),
            &self.view,
            &lay,
            self.view.bars.lit(),
            ctx.theme.fonts.size_px,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BTN_RIGHT;
    use reprisekit::classic::widgets::scrollbar_parts;
    use reprisekit::pointer::Shape;
    use reprisekit::theme::Theme;

    fn ctx() -> Ctx {
        Ctx::new(
            Theme::default(),
            std::rc::Rc::new(reprisekit::text::TextRenderer::load(
                &reprisekit::theme::FontConfig::default(),
            )),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            crate::waker(),
        )
        .with_size((300, 200))
    }

    struct Window(List);

    const AT: Rect = Rect::new(20, 10, 300, 480);

    impl crate::App for Window {
        fn title(&self) -> String {
            String::new()
        }
        fn app_id(&self) -> String {
            String::new()
        }
        fn initial_size(&self, _: &Ctx) -> (i32, i32) {
            (340, 500)
        }
        fn event(&mut self, _: crate::WinId, ev: Event, ctx: &mut Ctx) -> Reply {
            let List { view, .. } = &mut self.0;
            let lit = view.lights();
            match ev {
                Event::Key(k) => Reply::redraw_if(self.0.key(&k, AT, ctx) == Some(true)),
                Event::Pointer(PointerInput::Press { x, y, button, time, .. }) => {
                    self.0.press(ctx.theme.metrics.click(x, y, time), button, AT, ctx);
                    Reply::redraw()
                }
                Event::Pointer(PointerInput::Release { .. }) => {
                    self.0.release(ctx);
                    Reply::redraw()
                }
                Event::Pointer(PointerInput::Motion { x, y }) => {
                    self.0.motion(x, y, AT, ctx);
                    Reply::changed(self.0.view.relit(&self.0.layout(AT, ctx), lit))
                }
                Event::Pointer(PointerInput::Scroll { rows, .. }) => self.0.wheel(rows, AT, ctx),
                _ => Reply::none(),
            }
        }
        fn draw(&mut self, _: crate::WinId, c: &mut Canvas, ctx: &Ctx) {
            c.fill_rect(c.bounds(), ctx.theme.colors.button_face);
            self.0.draw(c, AT, ctx);
        }
    }

    impl crate::Extended for Window {}

    #[test]
    fn the_wheel_moves_the_rows_and_draws_the_rest_as_a_whole_frame_does() {
        use reprisekit::controls::listview::Group;
        use reprisekit::glass::{Settings, Style};
        use reprisekit::interface::Interface;
        for (look, style, pct) in [
            (Interface::Classic, Style::Glass, 100),
            (Interface::Classic, Style::Glass, 150),
            (Interface::Blue, Style::Glass, 100),
            (Interface::Glass, Style::Glass, 150),
            (Interface::Glass, Style::Onyx, 100),
        ] {
            let glass = Settings { style, ..Default::default() };
            let dark = style == Style::Onyx;
            let theme = reprisekit::interfaces::theme_with(look, Default::default(), dark, &glass);
            let mut ctx = ctx().with_size((340, 500));
            ctx.theme = theme.with_text_size(pct);
            ctx.text = reprisekit::text::TextRenderer::load(&ctx.theme.fonts).into();
            for grouped in [false, true] {
                let mut l: List =
                    List::new(vec![Column::new("Name", 150), Column::new("Size", 70)]);
                l.view.frame = grouped;
                l.view.sort = Some((1, true));
                l.view.sort_tint = true;
                l.view.checks = grouped.then(|| vec![true; 90]);
                let row = |i| Row::new(None, vec![format!("Row {i} gj"), format!("{} KB", i * 7)]);
                l.view.rows = (0..90).map(row).collect();
                if grouped {
                    let titled = |first| Group { title: format!("From {first} gj"), first };
                    l.view.groups = (0..90).step_by(5).map(titled).collect();
                }
                let mut app = Window(l);
                let moved =
                    crate::check_wheel_for_tests(&mut app, crate::MAIN, (90, 150), &mut ctx);
                assert!(moved >= 12, "{look:?} {style:?} {pct}%, groups {grouped}: {moved}");
            }
        }
    }

    #[test]
    fn a_list_wider_than_its_box_tells_the_host_its_bar() {
        let (ctx, r) = (ctx(), Rect::new(0, 0, 200, 100));
        let l: List = List::new(vec![Column::new("Name", 300)]);
        let mut c = Canvas::new(300, 200);
        l.draw(&mut c, r, &ctx);
        assert_eq!(c.take_across(), [l.layout(r, &ctx).hscroll.expect("a bar")]);
    }

    #[test]
    fn left_and_right_scroll_columns_wider_than_the_list() {
        let ctx = ctx();
        let mut l: List = List::new(vec![Column::new("Name", 300)]);
        let mut key = |sym, width| {
            let k = KeyInput::pressed(sym, None, crate::Mods::default());
            (l.key(&k, Rect::new(0, 0, width, 100), &ctx), l.view.left)
        };
        assert_eq!(key(keysym::RIGHT, 400), (None, 0), "every column shows");
        assert_eq!(key(keysym::KP_RIGHT, 200), (Some(true), NUDGE));
        assert_eq!(key(keysym::LEFT, 200), (Some(true), 0));
        assert_eq!(key(keysym::LEFT, 200), (Some(false), 0));
    }

    #[test]
    fn the_keyboard_menu_of_a_scrolled_list_that_grew_opens_under_the_selected_row() {
        let ctx = ctx();
        let mut l: List = List::new(vec![Column::new("Name", 120)]);
        l.view.rows = (0..40).map(|i| Row::new(None, vec![format!("row {i}")])).collect();
        l.view.selection.set_only(Some(39));
        let small = l.layout(Rect::new(0, 0, 200, 100), &ctx);
        l.view.follow(&small);
        assert!(l.view.top > 0, "scrolled to the last row");
        l.view.top = 0;
        assert_eq!(l.menu_anchor(&small), (small.body.x + 20, small.body.bottom()), "below it");

        let tall = l.layout(Rect::new(0, 0, 200, 1000), &ctx);
        assert_eq!(tall.scrollbar, None, "every row fits");
        assert_eq!(
            l.menu_anchor(&tall),
            (tall.body.x + 20, tall.body.y + 40 * tall.row_h()),
            "under the last row, drawn from the first"
        );
    }

    #[test]
    fn a_list_scrolled_away_stays_until_its_selected_row_moves_or_the_list_is_resized() {
        let ctx = ctx();
        let (r, low) = (Rect::new(0, 0, 200, 100), Rect::new(0, 0, 200, 60));
        for (to, at, stays) in
            [(Some(0), r, true), (None, r, true), (Some(1), r, false), (Some(0), low, false)]
        {
            let mut l: List = List::new(vec![Column::new("Name", 120)]);
            l.view.rows = (0..40).map(|i| Row::new(None, vec![format!("row {i}")])).collect();
            l.view.selection.set_only(Some(0));
            l.settle(r, &ctx);
            l.wheel(30, r, &ctx);
            let away = l.view.top;
            l.reselect(to);
            l.settle(at, &ctx);
            assert_eq!(l.view.top == away, stays, "row 0 is {to:?} in {at:?}");
        }
    }

    #[test]
    fn the_pointer_edits_the_open_name_and_a_press_off_it_is_not_the_boxes() {
        let ctx = ctx();
        let r = Rect::new(0, 0, 200, 100);
        let mut l: List = List::new(vec![Column::new("Name", 120)]);
        l.view.rows = vec![Row::new(None, vec!["Front Desk".into()])];
        l.begin_rename(0, "Front Desk");
        let (lay, px) = (l.layout(r, &ctx), ctx.theme.fonts.size_px);
        let b = l.view.edit_box(&lay, 0, &ctx.text, px);
        let x_of = |at: usize| {
            (b.x..b.right())
                .find(|&x| l.view.edit_index_at(&lay, 0, (x, b.y), &ctx.text, px) == Some(at))
                .unwrap()
        };
        let (three, eight) = (x_of(3), x_of(8));
        let mut time = 0;
        let mut press = |button, x, shift| {
            time += 100;
            let mods = crate::Mods { shift, ..Default::default() };
            PointerInput::Press { x, y: b.y + 2, button, time, mods }
        };
        let up = PointerInput::Release { x: 0, y: 0, button: BTN_LEFT, mods: Default::default() };
        let picked = |l: &List| l.view.edit.as_ref().unwrap().1.selection();
        assert_eq!(l.rename_pointer(&press(BTN_LEFT, three, false), r, &ctx), Some(true));
        assert_eq!(picked(&l), 3..3);
        let to = PointerInput::Motion { x: r.right() + 50, y: r.bottom() + 50 };
        assert_eq!(l.rename_pointer(&to, r, &ctx), Some(true), "off the box it still sweeps");
        assert_eq!(picked(&l), 3..10);
        assert_eq!(l.rename_pointer(&press(BTN_RIGHT, eight, false), r, &ctx), Some(true));
        assert_eq!(picked(&l), 3..10, "the edit menu gets the pick");
        l.rename_pointer(&up, r, &ctx);
        assert_eq!(keys::take_clipboard_for_tests().copy_primary.as_deref(), Some("nt Desk"));
        assert_eq!(l.rename_pointer(&to, r, &ctx), None, "let go");
        l.rename_pointer(&press(BTN_LEFT, eight, true), r, &ctx);
        assert_eq!(picked(&l), 3..8);
        l.rename_pointer(&up, r, &ctx);
        l.rename_pointer(&press(BTN_LEFT, eight, false), r, &ctx);
        assert_eq!(picked(&l), 6..10, "a double click takes the word");
        assert_eq!(l.rename_pointer(&press(BTN_MIDDLE, three, false), r, &ctx), Some(true));
        assert!(keys::take_clipboard_for_tests().paste_primary);
        assert_eq!(l.rename_pointer(&press(BTN_LEFT, b.right() + 5, false), r, &ctx), None);
    }

    #[test]
    fn the_thumb_drags_the_rows_until_the_release_and_the_track_pages() {
        let ctx = ctx();
        let r = Rect::new(0, 0, 200, 100);
        let mut l: List = List::new(vec![Column::new("Name", 120)]);
        l.view.rows = (0..40).map(|i| Row::new(None, vec![format!("row {i}")])).collect();
        let lay = l.layout(r, &ctx);
        let sb = lay.scrollbar.expect("a vertical bar");
        let p = scrollbar_parts(sb, 1, 0, lay.rows, l.view.slots(), false, lay.thumb_min);
        let thumb = p.thumb.expect("a thumb");
        let (x, y) = (thumb.x + 2, thumb.y + 3);
        let at = |x, y, time| ctx.theme.metrics.click(x, y, time);

        assert_eq!(
            l.press(at(p.back.x + 2, p.back.y + 2, 0), BTN_LEFT, r, &ctx),
            Press::None,
            "the up arrow at the top scrolls nothing"
        );
        assert_eq!(
            l.press(at(x, y, 500), BTN_LEFT, r, &ctx),
            Press::None,
            "grabbing the thumb scrolls nothing"
        );
        assert!(l.motion(x + 40, sb.bottom(), r, &ctx), "off the bar's side it still steers");
        let end = l.view.top;
        assert_eq!(end, 40 - lay.rows);
        let right = PointerInput::Release { x, y, button: BTN_RIGHT, mods: Default::default() };
        l.follow_pointer(&right, r, &ctx);
        assert!(l.view.thumb.holding(), "a right release holds on");
        let left = PointerInput::Release { x, y, button: BTN_LEFT, mods: Default::default() };
        l.follow_pointer(&left, r, &ctx);
        assert!(!l.motion(x, sb.y, r, &ctx), "the release lets go");
        assert_eq!(l.view.top, end);

        let back = sb.y + ctx.theme.controls().scroll + 2;
        l.press(at(x, back, 1000), BTN_LEFT, r, &ctx);
        assert_eq!(l.view.top, end - lay.rows, "the track pages back");
        assert_eq!(
            l.press(at(x, back, 2000), BTN_RIGHT, r, &ctx),
            Press::None,
            "only the left button works the bar"
        );
        assert_eq!(l.view.top, end - lay.rows);
    }

    /// Three columns with their edges at 60, 100 and 150 px.
    fn movable() -> List {
        let mut l: List = List::new(vec![
            Column::new("Name", 60),
            Column::new("Size", 40),
            Column::new("Type", 50),
        ]);
        l.view.reorder = true;
        l
    }

    fn drag(l: &mut List, to: i32, r: Rect, ctx: &Ctx) -> Released {
        let y = 5;
        let at = ctx.theme.metrics.click(80, y, 0);
        assert_eq!(l.press(at, BTN_LEFT, r, ctx), Press::Column(1));
        l.motion(to, y, r, ctx);
        let up = PointerInput::Release { x: to, y, button: BTN_LEFT, mods: Default::default() };
        l.follow_pointer(&up, r, ctx)
    }

    #[test]
    fn a_title_dragged_reports_its_move_and_a_short_one_its_click() {
        let ctx = ctx();
        let r = Rect::new(0, 0, 200, 100);
        let mut l = movable();
        let moved = drag(&mut l, 145, r, &ctx);
        assert_eq!((moved.column, moved.moved), (None, Some((1, 2))));
        assert!(moved.redraw);
        let titles: Vec<&str> = l.view.columns.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Name", "Size", "Type"], "the window moves them");
        let short = drag(&mut l, 82, r, &ctx);
        assert_eq!((short.column, short.moved), (Some(1), None));
    }

    #[test]
    fn the_column_arrow_shows_over_a_divider_and_through_its_drag() {
        let ctx = ctx();
        let r = Rect::new(0, 0, 200, 100);
        let mut l = movable();
        keys::take_pointer();
        l.motion(60, 5, r, &ctx);
        assert_eq!(keys::take_pointer(), Shape::ColResize, "over Name's edge");
        l.press(ctx.theme.metrics.click(60, 5, 0), BTN_LEFT, r, &ctx);
        l.motion(30, 50, r, &ctx);
        assert_eq!(keys::take_pointer(), Shape::ColResize, "on a row mid-drag");
        l.release(&ctx);
        l.motion(30, 50, r, &ctx);
        assert_eq!(keys::take_pointer(), Shape::Default, "let go");
    }

    #[test]
    fn esc_mid_divider_drag_puts_the_column_back_and_ends_the_drag() {
        let ctx = ctx();
        let r = Rect::new(0, 0, 200, 100);
        let mut l = movable();
        l.press(ctx.theme.metrics.click(60, 5, 0), BTN_LEFT, r, &ctx);
        l.motion(90, 5, r, &ctx);
        assert_eq!(l.view.columns[0].width, 90);
        assert_eq!(l.key(&esc(), r, &ctx), Some(true));
        assert_eq!(l.view.columns[0].width, 60, "the width from the press");
        l.motion(120, 5, r, &ctx);
        assert_eq!(l.view.columns[0].width, 60, "the drag is over");
    }

    fn esc() -> KeyInput {
        KeyInput { sym: keysym::ESCAPE, utf8: None, mods: Default::default(), edit: None }
    }

    #[test]
    fn esc_drops_a_dragged_title_where_it_was() {
        let ctx = ctx();
        let r = Rect::new(0, 0, 200, 100);
        let mut l = movable();
        l.press(ctx.theme.metrics.click(80, 5, 0), BTN_LEFT, r, &ctx);
        assert!(l.motion(145, 5, r, &ctx), "the title follows");
        assert_eq!(l.key(&esc(), r, &ctx), Some(true));
        assert_eq!(l.release(&ctx).moved, None);
    }
}
