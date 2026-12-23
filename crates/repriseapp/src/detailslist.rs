//! A Details list as a program's window uses it: the `ListView` and what the pointer and keys do to
//! it (selection, scrollbars, their lit parts, the wheel, a column title, a divider drag, a title
//! dragged to move its column), so each window keeps only what its rows mean.

use crate::keys::{self, BoxPaste};
use crate::{BTN_LEFT, Ctx, KeyInput, PointerInput, Reply};
use reprisekit::classic::widgets::{Axis, ScrollHit};
use reprisekit::controls::listview::{self, Column, ListView, Row, Rows};
use reprisekit::look::Paint;
use reprisekit::look::widgets::item;
use reprisekit::pointer::Click;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::selection::{Mods, TypeAhead};
use reprisekit::textedit::{TextEdit, keysym};

pub struct List<R: Rows = Vec<Row>> {
    pub view: ListView<R>,
    box_paste: BoxPaste,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Row(usize),
    /// A left double click on the row (Enter's twin).
    Activate(usize),
    Background,
    /// A left press on column `n`'s title, which holds it; the release on it is the click.
    Column(usize),
    Redraw,
    None,
}

/// What a left release did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Released {
    pub redraw: bool,
    /// The column whose title the press and the release were both on: a click that sorts by it.
    pub column: Option<usize>,
    /// A title dragged to another place ([`ListView::reorder`]): the column's old and new index.
    /// The window moves its columns, as it owns what each one shows.
    pub moved: Option<(usize, usize)>,
}

/// The character `k` adds to the name `typed` on a list, None for a key with Ctrl or Alt or any
/// other.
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
            view: ListView {
                columns,
                frame: false,
                ..Default::default()
            },
            box_paste: BoxPaste::default(),
        }
    }

    /// Opens the name box on row `i` holding `name`, all selected.
    pub fn begin_rename(&mut self, i: usize, name: &str) {
        self.view.edit = Some((i, TextEdit::new(name, true)));
        self.box_paste.opened();
    }

    /// The clipboard half of a key while the name box is open: Ctrl+C and Ctrl+X copy its
    /// selection, Ctrl+V asks for the clipboard's text ([`List::rename_paste`] puts it in).
    /// `None` with no box open.
    pub fn rename_clipboard(&mut self, k: &KeyInput) -> Option<Reply> {
        let (_, ed) = self.view.edit.as_ref()?;
        Some(self.box_paste.key(ed, k))
    }

    /// A middle press at (`x`, `y`) in list rect `r` while the name box is open: when it is on the
    /// box, the caret moves there and the primary selection's text is asked for
    /// ([`List::rename_paste`] puts it in). True when the box took the press.
    pub fn rename_middle_press(&mut self, x: i32, y: i32, r: Rect, ctx: &Ctx) -> bool {
        let lay = self.layout(r, ctx);
        let px = ctx.theme.fonts.size_px;
        let at = self
            .view
            .edit
            .as_ref()
            .and_then(|(i, _)| self.view.edit_index_at(&lay, *i, (x, y), &ctx.text, px));
        match (at, self.view.edit.as_mut()) {
            (Some(at), Some((_, ed))) => self.box_paste.middle_press(ed, at),
            _ => false,
        }
    }

    /// The answer to [`List::rename_clipboard`] or [`List::rename_middle_press`]: `None` when no
    /// open box asked for it, else whether the box changed.
    pub fn rename_paste(&mut self, text: &str, banned: &[char]) -> Option<bool> {
        let ed = self.view.edit.as_mut().map(|(_, ed)| ed);
        self.box_paste.put(ed, text, banned)
    }

    /// A button let go: the left one offers the name box's pick as the primary selection.
    pub fn rename_release(&mut self, button: u32) {
        if button == BTN_LEFT {
            self.offer_rename_pick();
        }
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

    /// A reader asked to see row `row`: it scrolls in and nothing is picked. True when it moved.
    pub fn reveal(&mut self, row: usize, r: Rect, ctx: &Ctx) -> bool {
        let lay = self.layout(r, ctx);
        self.view.reveal(row, &lay)
    }

    pub fn selected(&self) -> Option<usize> {
        self.view.selection.single()
    }

    /// Where Shift+F10 or the Menu key opens a menu in `lay`: 20 px into the body, under the
    /// selected row as drawn, or under the first row shown when none is selected.
    pub fn menu_anchor(&self, lay: &listview::Layout) -> (i32, i32) {
        let row = self.selected().unwrap_or_else(|| self.view.top_in(lay));
        (lay.body.x + 20, self.view.row_rect(lay, row).bottom())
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
        if !ctx.styled() || !r.contains(x, y) {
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

    /// A press `at` inside `r`: any button selects the row under it; the left one also works the scrollbars.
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
        // Only a left press pairs, so a right click between two left ones does not break the pair.
        let activated = button == BTN_LEFT && self.view.activated(hit, at).is_some();
        match hit {
            listview::Hit::Row(i) => {
                self.view.select(Some(i), &lay);
                if activated {
                    Press::Activate(i)
                } else {
                    Press::Row(i)
                }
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
                moved((self.view.top_in(&lay), self.view.left_in(&lay)) != at)
            }
        }
    }

    /// Pointer motion: a held thumb drags, and the part under the pointer lights, a row too under
    /// a look that boxes its items. True when something moved or lit. The column arrow shows over
    /// a divider and through its drag.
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

    /// The left release: everything held lets go where it is, and a title dragged away drops.
    pub fn release(&mut self, ctx: &Ctx) -> Released {
        let held = self.view.header.holding() || self.view.moving.is_some_and(|m| m.live);
        let column = self.view.header.release();
        let moved = self.view.drop_header();
        let bars = self.let_go();
        Released {
            redraw: held || (bars && ctx.styled()),
            column,
            moved,
        }
    }

    /// The release without its pointer, for a window that will not see it: the thumb, a divider
    /// drag, the held column title and bar part let go where they are, and a moving title goes
    /// back. True when a lit part did.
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

    /// The pointer left the window: lit parts and the row go cold and a moving title goes back.
    pub fn leave(&mut self, ctx: &Ctx) -> bool {
        let moving = self.view.cancel_move();
        let row = self.view.unhover();
        self.view.tip = None;
        ((self.view.bars.leave() | self.view.header.leave()) && ctx.styled()) || moving || row
    }

    /// A motion, left release or leave that the window's form sees too: the list follows it
    /// wherever the pointer is. A left release reports the column title it clicked.
    pub fn follow_pointer(&mut self, ev: &PointerInput, r: Rect, ctx: &Ctx) -> Released {
        let redraw = match *ev {
            PointerInput::Motion { x, y } => self.motion(x, y, r, ctx),
            PointerInput::Release {
                button: BTN_LEFT, ..
            } => return self.release(ctx),
            PointerInput::Leave => self.leave(ctx),
            _ => false,
        };
        Released {
            redraw,
            column: None,
            moved: None,
        }
    }

    pub fn wheel(&mut self, rows: i32, r: Rect, ctx: &Ctx) -> bool {
        let lay = self.layout(r, ctx);
        self.view.scroll(rows as i64, &lay)
    }

    pub fn wheel_across(&mut self, cols: i32, r: Rect, ctx: &Ctx) -> bool {
        let lay = self.layout(r, ctx);
        let by = cols.saturating_mul(reprisekit::pointer::COLUMN_PX);
        self.view.hscroll(by, &lay)
    }

    /// Esc drops a title held to move where it was and puts a dragged divider's column back. The
    /// arrows, Home, End and the page keys move the selection, and a character typed without Ctrl
    /// or Alt jumps ([`ListView::jump`]); `None` for any other key.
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

    /// The column whose title or right divider is at `(x, y)` inside `r`: where a right click
    /// opens the header menu.
    pub fn header_at(&self, x: i32, y: i32, r: Rect, ctx: &Ctx) -> Option<usize> {
        if !r.contains(x, y) {
            return None;
        }
        match self.view.hit(&self.layout(r, ctx), x, y) {
            listview::Hit::Header(i) | listview::Hit::Divider(i) => Some(i),
            _ => None,
        }
    }

    /// Size Column to Fit on column `i`. True when its width changed.
    pub fn fit_column(&mut self, i: usize, ctx: &Ctx) -> bool {
        let (p, px) = (ctx.theme.paint(), ctx.theme.fonts.size_px);
        (self.view).fit_column(i, &ctx.text, &p, px, ctx.theme.controls().text)
    }

    /// Give the last column what the body has left, so the columns fill it.
    pub fn fit_last(&mut self, r: Rect, ctx: &Ctx) {
        if let Some(last) = self.view.columns.len().checked_sub(1) {
            self.fill(last, r, ctx);
        }
    }

    /// Give column `i` what the others leave of the body, so the columns fill it.
    pub fn fill(&mut self, i: usize, r: Rect, ctx: &Ctx) {
        let lay = self.layout(r, ctx);
        self.view.fill_column(i, lay.body.width, lay.text);
    }

    pub fn follow(&mut self, r: Rect, ctx: &Ctx) {
        let lay = self.layout(r, ctx);
        self.view.follow(&lay);
    }

    pub fn draw(&self, c: &mut Canvas, r: Rect, ctx: &Ctx) {
        let lay = self.layout(r, ctx);
        listview::draw(
            c,
            &ctx.text,
            &Paint {
                s: 1,
                ..ctx.theme.paint()
            },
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
            crate::Waker::noop(),
        )
        .with_size((300, 200))
    }

    #[test]
    fn the_keyboard_menu_of_a_scrolled_list_that_grew_opens_under_the_selected_row() {
        let ctx = ctx();
        let mut l: List = List::new(vec![Column::new("Name", 120)]);
        l.view.rows = (0..40)
            .map(|i| Row {
                icon: None,
                cells: vec![format!("row {i}")],
            })
            .collect();
        l.view.selection.set_only(Some(39));
        let small = l.layout(Rect::new(0, 0, 200, 100), &ctx);
        l.view.follow(&small);
        assert!(l.view.top > 0, "scrolled to the last row");

        let tall = l.layout(Rect::new(0, 0, 200, 1000), &ctx);
        assert_eq!(tall.scrollbar, None, "every row fits");
        assert_eq!(
            l.menu_anchor(&tall),
            (tall.body.x + 20, tall.body.y + 40 * tall.row_h()),
            "under the last row, drawn from the first"
        );
    }

    #[test]
    fn the_thumb_drags_the_rows_until_the_release_and_the_track_pages() {
        let ctx = ctx();
        let r = Rect::new(0, 0, 200, 100);
        let mut l: List = List::new(vec![Column::new("Name", 120)]);
        l.view.rows = (0..40)
            .map(|i| Row {
                icon: None,
                cells: vec![format!("row {i}")],
            })
            .collect();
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
        assert!(
            l.motion(x + 40, sb.bottom(), r, &ctx),
            "off the bar's side it still steers"
        );
        let end = l.view.top;
        assert_eq!(end, 40 - lay.rows);
        let right = PointerInput::Release {
            x,
            y,
            button: BTN_RIGHT,
            mods: Default::default(),
        };
        l.follow_pointer(&right, r, &ctx);
        assert!(l.view.thumb.holding(), "a right release holds on");
        let left = PointerInput::Release {
            x,
            y,
            button: BTN_LEFT,
            mods: Default::default(),
        };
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

    /// Name, Size and Type 60, 40 and 50 wide, moves on, laid out with their edges at 60, 100 and
    /// 150 px.
    fn movable() -> List {
        let mut l: List = List::new(vec![
            Column::new("Name", 60),
            Column::new("Size", 40),
            Column::new("Type", 50),
        ]);
        l.view.reorder = true;
        l
    }

    /// Press Size's title, move to `to` and let go.
    fn drag(l: &mut List, to: i32, r: Rect, ctx: &Ctx) -> Released {
        let y = 5;
        let at = ctx.theme.metrics.click(80, y, 0);
        assert_eq!(l.press(at, BTN_LEFT, r, ctx), Press::Column(1));
        l.motion(to, y, r, ctx);
        let up = PointerInput::Release {
            x: to,
            y,
            button: BTN_LEFT,
            mods: Default::default(),
        };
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
        KeyInput {
            sym: keysym::ESCAPE,
            utf8: None,
            mods: Default::default(),
            edit: None,
        }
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
