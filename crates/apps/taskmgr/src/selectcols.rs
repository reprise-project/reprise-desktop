//! View > Select Columns...: the Processes columns in a check list, the shown ones first in their
//! order and the rest after them, with Move Up, Move Down, OK and Cancel. Image Name stays ticked
//! and first, and the list opens on it.

use reprisekit::access::Tree;
use reprisekit::access::accesskit::Role;
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::controls::listbox::{self, ListBox};
use reprisekit::raster::Rect;
use reprisekit::text::TextRenderer;
use reprisekit::tr;

use crate::columns::{Column, SPECS};

pub const LIST: &str = "columns";
pub const UP: &str = "up";
pub const DOWN: &str = "down";
pub const OK: &str = "ok";
pub const CANCEL: &str = "cancel";

const EDGE: i32 = 10;
const LIST_Y: i32 = 30;
const LIST_W: i32 = 180;
/// Ten rows show; the rest scroll.
const LIST_H: i32 = 10 * listbox::ROW_H + 4;
const BUTTONS_X: i32 = EDGE + LIST_W + 8;
pub const CLIENT: (i32, i32) = (
    BUTTONS_X + BUTTON_W + EDGE,
    LIST_Y + LIST_H + 12 + BUTTON_H + 8,
);

/// The dialog and the column on each of its list's rows.
pub struct Pick {
    pub form: Form,
    rows: Vec<Column>,
}

impl Pick {
    /// `shown` ticked in its order, then the hidden columns in table order.
    pub fn new(shown: &[Column]) -> Pick {
        let rows: Vec<Column> = (shown.iter().copied())
            .chain(SPECS.iter().map(|s| s.col).filter(|c| !shown.contains(c)))
            .collect();
        let mut list = ListBox::new(
            rows.iter()
                .map(|&c| (crate::columns::spec(c).label)())
                .collect(),
            Some(0),
        );
        list.checks = rows.iter().map(|c| shown.contains(c)).collect();
        list.greyed = rows.iter().map(|&c| c == Column::Name).collect();
        let mut p = Pick {
            form: form(list),
            rows,
        };
        p.follow();
        p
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

    /// The list changed: Image Name stays ticked, and Move Up and Move Down follow the picked
    /// row, neither moving Image Name or past it.
    pub fn follow(&mut self) {
        let n = self.rows.len();
        let list = self.list_mut();
        list.checks[0] = true;
        let pick = list.selected;
        self.form.set_enabled(UP, pick.is_some_and(|i| i > 1));
        self.form
            .set_enabled(DOWN, pick.is_some_and(|i| i > 0 && i + 1 < n));
    }

    /// Move Up (`up`) or Move Down on the picked row; true when it moved. The list takes the
    /// focus when the pressed button greys.
    pub fn move_picked(&mut self, up: bool) -> bool {
        let Some(i) = self.list().selected.filter(|&i| i > 0) else {
            return false;
        };
        let j = if up { i - 1 } else { i + 1 };
        if j == 0 || j >= self.rows.len() {
            return false;
        }
        self.rows.swap(i, j);
        let list = self.list_mut();
        list.items.swap(i, j);
        list.checks.swap(i, j);
        list.greyed.swap(i, j);
        list.selected = Some(j);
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

    /// The dialog's access tree, with the Image Name row disabled: it stays ticked.
    pub fn access(&self, tree: &mut Tree, text: &TextRenderer, px: u32) {
        repriseapp::oneshot::access_form(&self.form, tree, text, px);
        let name = (crate::columns::spec(Column::Name).label)();
        if let Some(row) = tree.find(Role::ListBoxOption, &name)
            && let Some(n) = tree.get_mut(row)
        {
            n.set_disabled();
        }
    }

    /// The ticked columns in the list's order.
    pub fn picked(&self) -> Vec<Column> {
        (self.rows.iter().zip(&self.list().checks))
            .filter(|(_, on)| **on)
            .map(|(&c, _)| c)
            .collect()
    }
}

#[cfg(test)]
impl Pick {
    /// The columns in the list's order, each with its tick.
    pub fn rows(&self) -> Vec<(Column, bool)> {
        (self.rows.iter().copied())
            .zip(self.list().checks.iter().copied())
            .collect()
    }

    /// Picks `col`'s row, as a click on its name does.
    pub fn select(&mut self, col: Column) {
        let at = self.rows.iter().position(|&c| c == col);
        self.list_mut().selected = at;
        self.follow();
    }

    /// Ticks or unticks `col`, as a click on its check box does.
    pub fn tick(&mut self, col: Column, on: bool) {
        if let Some(at) = self.rows.iter().position(|&c| c == col) {
            self.list_mut().checks[at] = on;
        }
        self.follow();
    }
}

fn form(list: ListBox) -> Form {
    let (w, h) = CLIENT;
    let intro = tr!("intro");
    let mut f = Form::new(vec![
        Item::label_at("intro", EDGE, EDGE, w - 2 * EDGE, &intro),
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
            &tr!("move-up"),
            false,
            false,
        ),
        Item::button(
            DOWN,
            Rect::new(BUTTONS_X, LIST_Y + BUTTON_H + 6, BUTTON_W, BUTTON_H),
            &tr!("move-down"),
            false,
            false,
        ),
        Item::button(
            OK,
            Rect::new(w - 2 * BUTTON_W - 14, h - BUTTON_H - 8, BUTTON_W, BUTTON_H),
            &reprisekit::kit_tr!("ok"),
            true,
            true,
        ),
        Item::button(
            CANCEL,
            Rect::new(w - BUTTON_W - 8, h - BUTTON_H - 8, BUTTON_W, BUTTON_H),
            &reprisekit::kit_tr!("cancel"),
            true,
            false,
        ),
    ]);
    f.focus_id(LIST);
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_and_its_buttons_sit_above_ok_and_inside_the_dialog() {
        let p = Pick::new(&crate::columns::defaults());
        let ok = p.form.rect(OK).unwrap();
        for id in [LIST, UP, DOWN] {
            let r = p.form.rect(id).unwrap();
            assert!(r.bottom() < ok.y, "{id}: {r:?} above {ok:?}");
            assert!(r.right() <= CLIENT.0 - EDGE, "{id}: {r:?} inside");
        }
    }

    #[test]
    fn the_shown_columns_come_first_in_their_order_then_the_rest_in_table_order() {
        let p = Pick::new(&[Column::Name, Column::Memory, Column::Pid]);
        let rows = p.rows();
        assert_eq!(
            rows[..4],
            [
                (Column::Name, true),
                (Column::Memory, true),
                (Column::Pid, true),
                (Column::User, false)
            ]
        );
        assert_eq!(rows.len(), SPECS.len());
        assert_eq!(p.picked(), [Column::Name, Column::Memory, Column::Pid]);
    }

    #[test]
    fn move_up_and_down_reorder_the_picked_row_and_never_pass_image_name() {
        let lit = |p: &Pick, id| {
            matches!(
                p.form.item(id).map(|i| &i.control),
                Some(Control::Button { enabled: true, .. })
            )
        };
        let mut p = Pick::new(&[Column::Name, Column::Pid, Column::Cpu]);
        assert_eq!(p.list().selected, Some(0), "the list opens on Image Name");
        assert!(!lit(&p, UP) && !lit(&p, DOWN), "Image Name stays first");
        assert!(!p.move_picked(false));
        p.select(Column::Pid);
        assert!(!lit(&p, UP) && lit(&p, DOWN), "row 1 can't pass Image Name");
        assert!(p.move_picked(false));
        assert_eq!(p.picked(), [Column::Name, Column::Cpu, Column::Pid]);
        assert!(lit(&p, UP));
        assert!(p.move_picked(true));
        assert_eq!(p.picked(), [Column::Name, Column::Pid, Column::Cpu]);
        assert!(!p.move_picked(true), "not above Image Name");
        let last = SPECS.last().unwrap().col;
        p.select(last);
        assert!(lit(&p, UP) && !lit(&p, DOWN), "the last row can't go down");
    }

    #[test]
    fn image_name_stays_ticked_and_a_newly_ticked_column_lands_after_the_shown_ones() {
        let mut p = Pick::new(&[Column::Name, Column::Cpu]);
        p.tick(Column::Name, false);
        p.tick(Column::Pid, true);
        assert_eq!(p.picked(), [Column::Name, Column::Cpu, Column::Pid]);
    }
}
