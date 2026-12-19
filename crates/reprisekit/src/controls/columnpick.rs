//! A view's columns in a check list, in their order, with Move Up and Move Down beside it, OK and
//! Cancel, and with widths the picked column's width under the list. The first row is the view's
//! own column: it stays ticked, greyed and first, and the list opens on it.

use crate::access::Tree;
use crate::access::accesskit::Role;
use crate::classic::widgets::{BUTTON_H, BUTTON_W, LINE_H};
use crate::controls::form::{self, Control, Form, Item};
use crate::controls::listbox::{self, ListBox};
use crate::controls::listview::MIN_COL_W;
use crate::controls::updown::{self, UpDown};
use crate::raster::Rect;
use crate::text::TextRenderer;
use crate::theme::TextUnits;

pub const LIST: &str = "columns";
pub const UP: &str = "up";
pub const DOWN: &str = "down";
pub const WIDTH: &str = "width";
pub const OK: &str = "ok";
pub const CANCEL: &str = "cancel";

/// The widest column the width field takes, in 100% px.
pub const MAX_W: i32 = 2000;

const EDGE: i32 = 10;
const LIST_Y: i32 = 30;
const LIST_W: i32 = 180;
/// Ten rows show; the rest scroll.
const LIST_H: i32 = 10 * listbox::ROW_H + 4;
const BUTTONS_X: i32 = EDGE + LIST_W + 8;
const WIDTH_Y: i32 = LIST_Y + LIST_H + 8;
const WIDTH_LABEL_W: i32 = 205;
const CLIENT_W: i32 = BUTTONS_X + BUTTON_W + EDGE;

/// The dialog's client size before [`ColumnPick::fit_text`], taller by the width row when it
/// has one.
pub const fn client(widths: bool) -> (i32, i32) {
    let below = LIST_Y + LIST_H + 12 + BUTTON_H + 8;
    match widths {
        true => (CLIENT_W, below + updown::HEIGHT + 8),
        false => (CLIENT_W, below),
    }
}

/// One column on the list.
pub struct Row<T> {
    pub id: T,
    pub label: String,
    pub shown: bool,
    /// Its width in 100% px, for a dialog with the width field.
    pub width: Option<i32>,
}

/// The dialog and the column on each of its list's rows.
pub struct ColumnPick<T> {
    pub form: Form,
    rows: Vec<T>,
    widths: Option<Vec<i32>>,
    /// The row the width field shows.
    sizing: usize,
    /// The client size at 100%.
    size: (i32, i32),
}

impl<T: Copy + PartialEq> ColumnPick<T> {
    /// `rows` in their order, the first the view's own column; `intro` is the line above the
    /// list. The width field shows when every row has a width.
    pub fn new(intro: &str, rows: Vec<Row<T>>) -> ColumnPick<T> {
        let widths: Option<Vec<i32>> = rows.iter().map(|r| r.width).collect();
        let first = (!rows.is_empty()).then_some(0);
        let mut list = ListBox::new(rows.iter().map(|r| r.label.clone()).collect(), first);
        list.checks = rows.iter().map(|r| r.shown).collect();
        list.greyed = (0..rows.len()).map(|i| i == 0).collect();
        let width = widths.as_ref().and_then(|w| w.first().copied());
        let mut p = ColumnPick {
            form: form(intro, list, width),
            rows: rows.into_iter().map(|r| r.id).collect(),
            size: client(width.is_some()),
            widths,
            sizing: 0,
        };
        p.follow();
        p
    }

    /// The client size at 100%, the host's window for the dialog.
    pub fn size(&self) -> (i32, i32) {
        self.size
    }

    /// Grows the dialog for its text as `text` sets it at `px`, `u` its growth over 100%: Move Up
    /// and Move Down widen to their labels, the client with them, and the intro wraps to as
    /// many lines as it takes, moving everything under it down.
    pub fn fit_text(&mut self, text: &TextRenderer, px: u32, u: TextUnits) {
        let text = text.dialog(self.form.font);
        let base = client(self.widths.is_some());
        let need = |id| match self.form.item(id).map(|it| &it.control) {
            Some(Control::Button { label, .. }) => form::button_need(text, label, px, u),
            _ => 0,
        };
        let button_w = BUTTON_W.max(need(UP)).max(need(DOWN));
        let w = base.0 + button_w - BUTTON_W;
        let intro = match self.form.item("intro").map(|it| &it.control) {
            Some(Control::Label { text: t, .. }) => t.clone(),
            Some(Control::Lines(lines)) => lines.join(" "),
            _ => String::new(),
        };
        let lines = crate::text::wrap(text, &intro, u.len(w - 2 * EDGE), px)
            .len()
            .max(1) as i32;
        let (dx, dy) = (w - self.size.0, base.1 + (lines - 1) * LINE_H - self.size.1);
        self.size = (self.size.0 + dx, self.size.1 + dy);
        for it in &mut self.form.items {
            match it.id {
                "intro" => {
                    it.rect.width += dx;
                    it.rect.height = lines * LINE_H;
                    if lines > 1 {
                        it.control = Control::Lines(vec![intro.clone()]);
                    }
                }
                UP | DOWN => {
                    it.rect.width = button_w;
                    it.rect.y += dy;
                }
                OK | CANCEL => {
                    it.rect.x += dx;
                    it.rect.y += dy;
                }
                _ => it.rect.y += dy,
            }
        }
    }

    fn list(&self) -> &ListBox {
        match self.form.item(LIST).map(|i| &i.control) {
            Some(Control::ListBox { list, .. }) => list,
            _ => unreachable!("the dialog holds its list"),
        }
    }

    fn list_mut(&mut self) -> &mut ListBox {
        match self.form.item_mut(LIST).map(|i| &mut i.control) {
            Some(Control::ListBox { list, .. }) => list,
            _ => unreachable!("the dialog holds its list"),
        }
    }

    fn width_field(&mut self) -> Option<&mut UpDown> {
        match self.form.item_mut(WIDTH).map(|i| &mut i.control) {
            Some(Control::UpDown(u)) => Some(u),
            _ => None,
        }
    }

    /// The list or the width field changed: the first row stays ticked, Move Up and Move Down
    /// follow the picked row, neither moving the first row or past it, and the width field
    /// keeps what was typed for the row it showed and then shows the picked row's.
    pub fn follow(&mut self) {
        let n = self.rows.len();
        let list = self.list_mut();
        if let Some(first) = list.checks.first_mut() {
            *first = true;
        }
        let pick = list.selected;
        self.form.set_enabled(UP, pick.is_some_and(|i| i > 1));
        self.form
            .set_enabled(DOWN, pick.is_some_and(|i| i > 0 && i + 1 < n));
        let Some(typed) = self.width_field().map(|u| u.value()) else {
            return;
        };
        let sizing = self.sizing;
        if let Some(w) = self.widths.as_mut().and_then(|w| w.get_mut(sizing)) {
            *w = typed;
        }
        if let Some(i) = pick {
            self.sizing = i;
            let w = self.widths.as_ref().and_then(|w| w.get(i).copied());
            if let (Some(w), Some(u)) = (w, self.width_field()) {
                u.set(w);
            }
        }
    }

    /// Move Up (`up`) or Move Down on the picked row; true when it moved. The list takes the
    /// focus when the pressed button greys.
    pub fn move_picked(&mut self, up: bool) -> bool {
        self.follow();
        let Some(i) = self.list().selected.filter(|&i| i > 0) else {
            return false;
        };
        let j = if up { i - 1 } else { i + 1 };
        if j == 0 || j >= self.rows.len() {
            return false;
        }
        self.rows.swap(i, j);
        if let Some(w) = &mut self.widths {
            w.swap(i, j);
        }
        let list = self.list_mut();
        list.items.swap(i, j);
        list.checks.swap(i, j);
        list.greyed.swap(i, j);
        list.selected = Some(j);
        self.sizing = j;
        self.follow();
        let lit = matches!(
            self.form
                .item(if up { UP } else { DOWN })
                .map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        );
        if !lit {
            self.form.focus_id(LIST);
        }
        true
    }

    /// Marks the first row disabled in `tree`, which the host built from [`ColumnPick::form`]:
    /// it stays ticked.
    pub fn access(&self, tree: &mut Tree) {
        if let Some(first) = self.list().items.first()
            && let Some(row) = tree.find(Role::ListBoxOption, first)
            && let Some(n) = tree.get_mut(row)
        {
            n.set_disabled();
        }
    }

    /// The ticked columns in the list's order.
    pub fn picked(&self) -> Vec<T> {
        (self.rows.iter().zip(&self.list().checks))
            .filter(|(_, on)| **on)
            .map(|(&c, _)| c)
            .collect()
    }

    /// Every column in the list's order with its tick and, with the width field, its width:
    /// what OK applies.
    pub fn rows(&mut self) -> Vec<(T, bool, Option<i32>)> {
        self.follow();
        let checks = &self.list().checks;
        (self.rows.iter().enumerate())
            .map(|(i, &c)| (c, checks[i], self.widths.as_ref().map(|w| w[i])))
            .collect()
    }

    /// Picks `id`'s row, as a click on its name does.
    pub fn select(&mut self, id: T) {
        let at = self.rows.iter().position(|&c| c == id);
        self.list_mut().selected = at;
        self.follow();
    }

    /// Ticks or unticks `id`, as a click on its check box does.
    pub fn tick(&mut self, id: T, on: bool) {
        if let Some(at) = self.rows.iter().position(|&c| c == id) {
            self.list_mut().checks[at] = on;
        }
        self.follow();
    }
}

fn form(intro: &str, list: ListBox, width: Option<i32>) -> Form {
    let (w, h) = client(width.is_some());
    let mut items = vec![
        Item::label_at("intro", EDGE, EDGE, w - 2 * EDGE, intro),
        Item::new(
            LIST,
            Rect::new(EDGE, LIST_Y, LIST_W, LIST_H),
            Control::ListBox {
                list,
                icons: Vec::new(),
            },
        )
        .named(intro),
        Item::button(
            UP,
            Rect::new(BUTTONS_X, LIST_Y, BUTTON_W, BUTTON_H),
            &tr!("columnpick-move-up"),
            false,
            false,
        ),
        Item::button(
            DOWN,
            Rect::new(BUTTONS_X, LIST_Y + BUTTON_H + 6, BUTTON_W, BUTTON_H),
            &tr!("columnpick-move-down"),
            false,
            false,
        ),
    ];
    if let Some(width) = width {
        let label = tr!("columnpick-width");
        items.push(Item::label_at(
            "width_l",
            EDGE,
            WIDTH_Y + 3,
            WIDTH_LABEL_W,
            &label,
        ));
        items.push(
            Item::new(
                WIDTH,
                Rect::new(
                    EDGE + WIDTH_LABEL_W + 5,
                    WIDTH_Y,
                    updown::WIDTH,
                    updown::HEIGHT,
                ),
                Control::UpDown(UpDown::new(width, MIN_COL_W, MAX_W)),
            )
            .named(crate::text::split_mnemonic(&label).0),
        );
    }
    items.push(Item::button(
        OK,
        Rect::new(w - 2 * BUTTON_W - 14, h - BUTTON_H - 8, BUTTON_W, BUTTON_H),
        &tr!("ok"),
        true,
        true,
    ));
    items.push(Item::button(
        CANCEL,
        Rect::new(w - BUTTON_W - 8, h - BUTTON_H - 8, BUTTON_W, BUTTON_H),
        &tr!("cancel"),
        true,
        false,
    ));
    let mut f = Form::new(items);
    f.focus_id(LIST);
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::form;
    use crate::interface::Interface;
    use crate::interfaces;
    use crate::pins::fnv;
    use crate::raster::Canvas;
    use crate::text::TextRenderer;
    use crate::theme::{TextUnits, Theme};

    fn rows(widths: bool) -> Vec<Row<usize>> {
        ["Name", "Size", "Type", "Date Modified"]
            .iter()
            .enumerate()
            .map(|(i, label)| Row {
                id: i,
                label: label.to_string(),
                shown: i != 2,
                width: widths.then_some(100 + i as i32 * 10),
            })
            .collect()
    }

    fn lit(p: &ColumnPick<usize>, id: &str) -> bool {
        matches!(
            p.form.item(id).map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        )
    }

    #[test]
    fn everything_sits_inside_the_client_and_above_ok() {
        for widths in [false, true] {
            let p = ColumnPick::new("Pick the columns.", rows(widths));
            let (w, h) = client(widths);
            let ok = p.form.rect(OK).unwrap();
            for i in &p.form.items {
                let r = i.rect;
                assert!(
                    r.x >= 0 && r.y >= 0 && r.right() <= w && r.bottom() <= h,
                    "{}",
                    i.id
                );
                if ![OK, CANCEL].contains(&i.id) {
                    assert!(r.bottom() < ok.y, "{}: {r:?} above {ok:?}", i.id);
                }
            }
            assert_eq!(p.form.item(WIDTH).is_some(), widths);
        }
    }

    #[test]
    fn an_empty_list_picks_nothing_and_applies_nothing() {
        let mut p = ColumnPick::<usize>::new("Pick the columns.", Vec::new());
        p.follow();
        assert!(!lit(&p, UP) && !lit(&p, DOWN));
        assert!(p.rows().is_empty());
    }

    #[test]
    fn move_up_and_down_reorder_the_picked_row_and_never_pass_the_first() {
        let mut p = ColumnPick::new("x", rows(false));
        assert_eq!(
            p.list().selected,
            Some(0),
            "the list opens on the first row"
        );
        assert!(!lit(&p, UP) && !lit(&p, DOWN), "the first row stays first");
        assert!(!p.move_picked(false));
        p.select(1);
        assert!(!lit(&p, UP) && lit(&p, DOWN), "row 1 can't pass the first");
        let ids = |p: &mut ColumnPick<usize>| p.rows().iter().map(|r| r.0).collect::<Vec<_>>();
        assert!(p.move_picked(false));
        assert_eq!(ids(&mut p), [0, 2, 1, 3]);
        assert!(lit(&p, UP));
        assert!(p.move_picked(true));
        assert_eq!(ids(&mut p), [0, 1, 2, 3]);
        assert!(!p.move_picked(true), "not above the first row");
        p.select(3);
        assert!(lit(&p, UP) && !lit(&p, DOWN), "the last row can't go down");
    }

    #[test]
    fn the_first_row_stays_ticked_and_a_tick_shows_a_column_where_it_stands() {
        let mut p = ColumnPick::new("x", rows(false));
        p.tick(0, false);
        p.tick(2, true);
        p.tick(1, false);
        assert_eq!(p.picked(), [0, 2, 3]);
        assert_eq!(
            p.rows(),
            [
                (0, true, None),
                (1, false, None),
                (2, true, None),
                (3, true, None)
            ]
        );
    }

    #[test]
    fn the_width_field_shows_the_picked_rows_width_and_keeps_what_was_typed() {
        let mut p = ColumnPick::new("x", rows(true));
        let shown = |p: &ColumnPick<usize>| match p.form.item(WIDTH).map(|i| &i.control) {
            Some(Control::UpDown(u)) => u.value(),
            _ => panic!("a width field"),
        };
        assert_eq!(shown(&p), 100);
        p.select(1);
        assert_eq!(shown(&p), 110);
        p.form.focus_id(WIDTH);
        assert_eq!(p.form.key(form::Key::Up), form::Event::Changed(WIDTH));
        p.follow();
        p.form.focus_id(LIST);
        assert!(p.move_picked(false), "the typed width moves with its row");
        p.select(3);
        assert_eq!(shown(&p), 130);
        let rows = p.rows();
        assert_eq!(
            rows,
            [
                (0, true, Some(100)),
                (2, false, Some(120)),
                (1, true, Some(111)),
                (3, true, Some(130))
            ]
        );
    }

    #[test]
    fn the_first_row_is_disabled_for_a_screen_reader() {
        let p = ColumnPick::new("x", rows(false));
        let mut tree = Tree::window("Pick", client(false));
        let text = TextRenderer::load(&Theme::default().fonts);
        p.form.access(&mut tree, crate::access::ROOT, &text, 11);
        p.access(&mut tree);
        let row = |label| {
            tree.get(tree.find(Role::ListBoxOption, label).unwrap())
                .unwrap()
        };
        assert!(row("Name").is_disabled());
        assert!(!row("Size").is_disabled());
        let p = ColumnPick::new("x", rows(true));
        let mut tree = Tree::window("Pick", client(true));
        p.form.access(&mut tree, crate::access::ROOT, &text, 11);
        let spin = tree.find(Role::SpinButton, "Width of selected column (in pixels):");
        assert!(
            spin.is_some(),
            "the width field is named without its access key mark"
        );
    }

    #[test]
    fn the_dialog_fits_its_text_under_every_interface() {
        let over = interfaces::form_overflows(|_, _, _| {
            vec![(
                "Choose Details".to_string(),
                ColumnPick::new("Pick the details this folder shows.", rows(true)).form,
            )]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// An intro and Move Down label three times as long stand in for a longer translation.
    #[test]
    fn a_longer_intro_and_button_label_grow_the_dialog_in_every_interface() {
        crate::pins::fonts();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = interfaces::theme_for(i);
            let (text, px) = (TextRenderer::load(&theme.fonts), theme.fonts.size_px);
            for widths in [false, true] {
                let intro = "Pick the details this folder shows.";
                let mut english = ColumnPick::new(intro, rows(widths));
                let before: Vec<Rect> = english.form.items.iter().map(|it| it.rect).collect();
                english.fit_text(&text, px, TextUnits::ONE);
                let after: Vec<Rect> = english.form.items.iter().map(|it| it.rect).collect();
                assert_eq!(
                    (english.size(), after),
                    (client(widths), before),
                    "{i:?}: English keeps its layout"
                );
                let mut p = ColumnPick::new(&[intro; 3].join(" "), rows(widths));
                if let Some(Control::Button { label, .. }) =
                    p.form.item_mut(DOWN).map(|it| &mut it.control)
                {
                    *label = [label.as_str(); 3].join(" ");
                }
                p.fit_text(&text, px, TextUnits::ONE);
                p.form.drawn_with(&theme.paint());
                let over = p.form.overflows(&text, px);
                assert!(over.is_empty(), "{i:?}: every text fits: {over:?}");
                let (w, h) = p.size();
                let base = client(widths);
                assert!(w > base.0 && h > base.1, "{i:?}: {:?} grows", p.size());
                let (up, down) = (p.form.rect(UP).unwrap(), p.form.rect(DOWN).unwrap());
                assert_eq!(up.width, down.width, "{i:?}: Move Up and Move Down match");
                let ok = p.form.rect(OK).unwrap();
                let list = p.form.rect(LIST).unwrap();
                let intro = p.form.rect("intro").unwrap();
                assert!(intro.bottom() <= list.y, "{i:?}: {intro:?} above {list:?}");
                for it in &p.form.items {
                    let r = it.rect;
                    assert!(
                        r.x >= 0 && r.y >= 0 && r.right() <= w && r.bottom() <= h,
                        "{i:?}: {} at {r:?} inside {:?}",
                        it.id,
                        p.size()
                    );
                    if ![OK, CANCEL].contains(&it.id) {
                        assert!(r.bottom() < ok.y, "{i:?}: {}: {r:?} above {ok:?}", it.id);
                    }
                }
            }
        }
    }

    #[test]
    fn the_dialog_pins_at_scale_1_and_2() {
        crate::pins::fonts();
        let mut sized = ColumnPick::new("Pick the details this folder shows.", rows(true));
        sized.select(3);
        let states = [
            (
                "plain",
                ColumnPick::new("Pick the columns.", rows(false)),
                false,
            ),
            ("with widths, the last row picked", sized, true),
        ];
        let mut looks = vec![("Classic", Theme::default())];
        looks.push(("Blue", interfaces::theme_for(Interface::Blue)));
        looks.push(("Glass", interfaces::theme_for(Interface::Glass)));
        let mut got = Vec::new();
        for (name, theme) in &looks {
            for (state, p, widths) in &states {
                for s in [1, 2] {
                    let theme = theme.scaled(s);
                    let text = TextRenderer::load(&theme.fonts);
                    let paint = theme.paint();
                    let (w, h) = client(*widths);
                    let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
                    c.fill_rect(c.bounds(), paint.cs.button_face);
                    form::draw(&mut c, &text, &paint, &p.form, true, theme.fonts.size_px);
                    got.push((format!("{name} {state} {s}"), fnv(&c)));
                }
            }
        }
        crate::pins::check("columnpick", &got);
    }
}
