//! The up-down (spinner) edit: a 50x20 sunken field with the number
//! right-aligned in its white part and two 15x8 raised arrow buttons at the
//! right. Up / Down and the buttons step the value inside `min..=max`; typed
//! digits edit the number at the caret and the value follows, clamped.
//!
//! The field edits only while it has the focus. The form opens the edit when
//! the focus arrives ([`UpDown::enter`]): by keyboard the whole number is
//! selected so typing replaces it, and a click puts the caret under the pointer
//! ([`UpDown::place`]). [`UpDown::leave`] drops the edit.
//!
//! A `buddy` spinner (the Date and Time sheet's year) left-aligns the number and
//! uses the look's `buddy_spin` column of two buttons: in Classic 16 px, flush
//! against the field's right edge, outside it and one pixel shorter. A look with
//! `buddy_spin_inside` puts it inside the field's frame at the right.

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::Arrow;
use crate::classic::widgets::{FIELD_PAD, LINE_H};
use crate::look::widgets::{draw_disabled_label, draw_spin_buttons, draw_spin_field};
use crate::metrics::ControlMetrics;
use crate::paint::Paint;
use crate::pointer::Lit;
use crate::raster::{Canvas, Rect};
use crate::text::{Align, CaretBar, TextRenderer, highlight_by};
use crate::textedit::{Caret, EditKey, TextEdit, TextSpot};
use crate::theme::TextUnits;
use accesskit::{NodeId, Role};

pub const WIDTH: i32 = 50;
pub const HEIGHT: i32 = 20;
const BUTTON_W: i32 = 15;
const MIN_DIGITS: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpDown {
    value: i32,
    pub min: i32,
    pub max: i32,
    pub enabled: bool,
    /// The digits being edited, open only while the field has the focus.
    edit: Option<TextEdit>,
    pub buddy: bool,
    /// Shows no number and takes no typing: a field with nothing to count yet.
    pub blank: bool,
}

impl UpDown {
    pub fn new(value: i32, min: i32, max: i32) -> UpDown {
        debug_assert!(min <= max, "UpDown range {min}..={max} is empty");
        let mut ud = UpDown {
            value,
            min,
            max,
            enabled: true,
            edit: None,
            buddy: false,
            blank: false,
        };
        ud.value = ud.bound(value);
        ud
    }

    pub fn with_buddy(mut self) -> UpDown {
        self.buddy = true;
        self
    }

    fn digits(&self) -> usize {
        MIN_DIGITS.max(self.max.unsigned_abs().to_string().len())
    }

    pub fn value(&self) -> i32 {
        self.value
    }

    /// `v` inside `min..=max`; an empty range (min > max) pins it to `max` rather
    /// than panicking like `i32::clamp`.
    fn bound(&self, v: i32) -> i32 {
        v.max(self.min).min(self.max)
    }

    /// Put `v` in the field, clamped. An open edit shows a new value all selected;
    /// the same value leaves the edit alone, so a host refreshing the page does not
    /// disturb it. Returns whether the value changed.
    pub fn set(&mut self, v: i32) -> bool {
        let next = self.bound(v);
        let changed = next != self.value;
        self.value = next;
        if changed && self.edit.is_some() {
            self.enter();
        }
        changed
    }

    /// Up / Down or an arrow button: step the value and show it all selected, even
    /// at a bound.
    pub fn step(&mut self, delta: i32) -> bool {
        if self.blank {
            return false;
        }
        let changed = self.set(self.value.saturating_add(delta));
        if self.edit.is_some() {
            self.enter();
        }
        changed
    }

    pub fn enter(&mut self) {
        if self.blank {
            return;
        }
        self.edit = Some(TextEdit::new(self.value.to_string(), true));
    }

    pub fn leave(&mut self) {
        self.edit = None;
    }

    /// The caret at byte `at` of the number; `extend` keeps the selection's other end.
    pub fn place(&mut self, at: usize, extend: bool) {
        if self.blank {
            return;
        }
        self.edit_mut().place(at, extend);
    }

    /// A double click on the number: all of it is selected, its sign too, so typing replaces it.
    pub fn select_number(&mut self) {
        if self.blank {
            return;
        }
        self.edit_mut().select_all();
    }

    pub fn editing(&self) -> bool {
        self.edit.is_some()
    }

    /// The edit, opened on the value first if the focus arrived without `enter`.
    fn edit_mut(&mut self) -> &mut TextEdit {
        let value = self.value;
        self.edit
            .get_or_insert_with(|| TextEdit::new(value.to_string(), true))
    }

    /// An editing key: digits go in at the caret (over the selection), caret keys and
    /// Backspace / Delete work the number, and the value follows, clamped. Typed digits
    /// drop the leading zeros (a lone 0 stays), which a deletion leaves until then. `None`
    /// for a key the field does not take, which the form reads as a dialog key.
    /// `Some(changed)` says whether the value changed.
    pub fn key(&mut self, key: &EditKey) -> Option<bool> {
        if self.blank {
            return match key {
                EditKey::Insert(s) if !all_digits(s) => None,
                EditKey::DeleteSurrounding { .. } => None,
                _ => Some(false),
            };
        }
        let digits = self.digits();
        let edit = self.edit_mut();
        match key {
            EditKey::Insert(s) => {
                if !all_digits(s) {
                    return None;
                }
                let sel = edit.selection();
                let typed = format!(
                    "{}{s}{}",
                    &edit.text()[..sel.start],
                    &edit.text()[sel.end..]
                );
                let zeros = typed.bytes().take_while(|&b| b == b'0').count();
                let zeros = zeros.min(typed.len() - 1);
                if typed.len() - zeros > digits {
                    return Some(false);
                }
                if zeros > 0 {
                    let caret = (sel.start + s.len()).saturating_sub(zeros);
                    let all = edit.text().len();
                    edit.set_selection(0, all);
                    edit.key(EditKey::Insert(typed[zeros..].to_string()));
                    edit.place(caret, false);
                    return Some(self.follow());
                }
            }
            EditKey::Backspace { .. }
            | EditKey::Delete { .. }
            | EditKey::Left { .. }
            | EditKey::Right { .. }
            | EditKey::Home { .. }
            | EditKey::End { .. }
            | EditKey::SelectAll
            | EditKey::Cut
            | EditKey::Undo
            | EditKey::Redo => {}
            // The host copies the selection and pastes through `paste`.
            EditKey::Copy | EditKey::Paste => return Some(false),
            EditKey::DeleteSurrounding { .. } => return None,
        }
        edit.key(key.clone());
        Some(self.follow())
    }

    /// Take the edited digits' value, clamped, or `min` for an empty field. Whether it changed.
    fn follow(&mut self) -> bool {
        let typed = self
            .edit
            .as_ref()
            .and_then(|e| e.text().parse::<i32>().ok());
        let next = self.bound(typed.unwrap_or(self.min));
        let changed = next != self.value;
        self.value = next;
        changed
    }

    /// Clipboard text: a number (blanks around it dropped) goes in at the caret as typed digits
    /// would; anything else is refused. Whether the value changed.
    pub fn paste(&mut self, text: &str) -> bool {
        let t = text.trim();
        !t.is_empty()
            && t.bytes().all(|b| b.is_ascii_digit())
            && self.key(&EditKey::Insert(t.to_string())) == Some(true)
    }

    /// The digits being edited, while the field has the focus.
    pub fn edit(&self) -> Option<&TextEdit> {
        self.edit.as_ref()
    }

    /// A middle press at byte `at`: the caret moves there for the primary selection's text
    /// ([`UpDown::paste`]).
    pub fn press_middle(&mut self, at: usize) -> bool {
        self.edit_mut().press_middle(at)
    }

    /// The digits a pick by the pointer or Shift left, once it settles ([`TextEdit::settle_pick`]).
    pub fn settle_pick(&mut self) -> Option<String> {
        self.edit.as_mut()?.settle_pick()
    }

    /// A right press at byte `at`, ahead of the edit menu: inside the selection it stays,
    /// anywhere else the caret moves there.
    pub fn press_for_menu(&mut self, at: usize) {
        if self.blank {
            return;
        }
        self.edit_mut().press_for_menu(at);
    }

    pub fn digit(&mut self, d: char) -> bool {
        d.is_ascii_digit() && self.key(&EditKey::Insert(d.to_string())) == Some(true)
    }

    pub fn backspace(&mut self) -> bool {
        self.key(&EditKey::Backspace { word: false }) == Some(true)
    }

    pub fn shown(&self) -> String {
        match &self.edit {
            Some(e) => e.text().to_string(),
            None if self.blank => String::new(),
            None => self.value.to_string(),
        }
    }
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub field: Rect,
    pub edit: Rect,
    pub up: Rect,
    pub down: Rect,
}

pub fn layout(x: i32, y: i32) -> Layout {
    layout_in(Rect::new(x, y, WIDTH, HEIGHT), HEIGHT, BUTTON_W)
}

/// A plain spinner at `r`'s top-left, `field_h` tall, its buttons splitting the `button_w` px
/// column inside the frame.
fn layout_in(r: Rect, field_h: i32, button_w: i32) -> Layout {
    let field = Rect::new(r.x, r.y, r.width, field_h);
    let inner = field.inset(2);
    let bx = inner.right() - button_w;
    let (up, down) = split_buttons(Rect::new(bx, inner.y, button_w, inner.height));
    Layout {
        field,
        edit: Rect::new(inner.x, inner.y, bx - inner.x, inner.height),
        up,
        down,
    }
}

/// A buddy spinner filling `r`, its button column `cm.buddy_spin` wide.
/// Beside the field, the field is `r` less the column and the buttons
/// split the column's top `r.height - 1` px. Inside it, the field is all
/// of `r` and the column stands inside its 2 px frame at the right, split
/// by [`split_gapped`].
pub fn buddy_layout(r: Rect, cm: &ControlMetrics) -> Layout {
    if cm.buddy_spin_inside {
        let inner = r.inset(2);
        let col = Rect::new(
            inner.right() - cm.buddy_spin,
            inner.y,
            cm.buddy_spin,
            inner.height,
        );
        let (up, down) = split_gapped(col);
        return Layout {
            field: r,
            edit: Rect::new(inner.x, inner.y, col.x - inner.x, inner.height),
            up,
            down,
        };
    }
    let field = Rect::new(r.x, r.y, r.width - cm.buddy_spin, r.height);
    let col = Rect::new(field.right(), r.y, cm.buddy_spin, r.height - 1);
    let (up, down) = split_buttons(col);
    Layout {
        field,
        edit: field.inset(2),
        up,
        down,
    }
}

/// `ud` filling `r`, a plain one as tall as `u` grows its 20 px field and its button column by
/// [`TextUnits::small`].
pub fn layout_for(ud: &UpDown, r: Rect, cm: &ControlMetrics, u: TextUnits) -> Layout {
    if ud.buddy {
        buddy_layout(r, cm)
    } else {
        layout_in(r, u.len(HEIGHT), u.small() * BUTTON_W)
    }
}

/// A button column cut into its up and down halves; an odd pixel goes to
/// the down button.
pub fn split_buttons(col: Rect) -> (Rect, Rect) {
    let up_h = col.height / 2;
    (
        Rect::new(col.x, col.y, col.width, up_h),
        Rect::new(col.x, col.y + up_h, col.width, col.height - up_h),
    )
}

/// A button column with one gap row held out between its two halves, so
/// a 17 px column is 8, a gap row, then 8, and a 16 px column (no pixel to
/// spare for the gap) is 7, a gap row, then 8: the same rule
/// [`split_buttons`] uses, an odd pixel goes to the down button.
pub fn split_gapped(col: Rect) -> (Rect, Rect) {
    let up_h = (col.height - 1) / 2;
    let down_h = col.height - 1 - up_h;
    (
        Rect::new(col.x, col.y, col.width, up_h),
        Rect::new(col.x, col.bottom() - down_h, col.width, down_h),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Edit(usize),
    Up,
    Down,
}

pub fn hit(ud: &UpDown, lay: &Layout, x: i32, y: i32, text: &TextRenderer, px: u32) -> Option<Hit> {
    if lay.up.contains(x, y) {
        Some(Hit::Up)
    } else if lay.down.contains(x, y) {
        Some(Hit::Down)
    } else if lay.field.contains(x, y) {
        let (tr, align) = text_rect(ud, lay.edit, 1);
        let shown = ud.shown();
        let caret = ud.edit.as_ref().map(TextEdit::caret);
        let x0 = text_x(text, &shown, tr, align, caret, px);
        Some(Hit::Edit(crate::textedit::index_at(
            text,
            &shown,
            x - x0,
            px,
        )))
    } else {
        None
    }
}

fn text_rect(ud: &UpDown, edit: Rect, s: i32) -> (Rect, Align) {
    if ud.buddy {
        // A buddy field's number starts a pixel further in than an edit's.
        let pad = (FIELD_PAD + 1) * s;
        let r = Rect::new(edit.x + pad, edit.y, edit.width - pad, edit.height);
        (r, Align::Left)
    } else {
        let r = Rect::new(edit.x, edit.y, edit.width - 2 * s, edit.height);
        (r, Align::Right)
    }
}

/// The pen of `shown` in `tr`: aligned, then moved so the caret at byte `caret` stays inside `tr`
/// when the number is wider than it.
fn text_x(
    text: &TextRenderer,
    shown: &str,
    tr: Rect,
    align: Align,
    caret: Option<usize>,
    px: u32,
) -> i32 {
    let x0 = match align {
        Align::Left => tr.x,
        _ => tr.right() - text.measure(shown, false, px),
    };
    let Some(at) = caret else { return x0 };
    let before = text.pen_at(shown, at, false, px);
    x0.max(tr.x - before).min(tr.right() - before)
}

/// Draw it; `caret` is whether the field has the focus. Its caret does not blink.
#[expect(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    ud: &UpDown,
    lay: &Layout,
    caret: bool,
    spin: Lit<Arrow>,
    px: u32,
) {
    draw_with(c, text, p, ud, lay, Caret::new(caret, true), spin, px);
}

#[expect(clippy::too_many_arguments)]
fn draw_with(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    ud: &UpDown,
    lay: &Layout,
    caret: Caret,
    spin: Lit<Arrow>,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    let field = lay.field.scaled(s);
    draw_spin_field(
        c,
        p,
        field,
        lay.up.scaled(s),
        lay.down.scaled(s),
        ud.enabled,
    );
    let room = lay.edit.scaled(s);
    let (tr, align) = text_rect(ud, room, s);
    let shown = ud.shown();
    if ud.enabled {
        let edit = ud.edit.as_ref().filter(|_| caret.focused());
        let x0 = text_x(text, &shown, tr, align, edit.map(TextEdit::caret), px);
        let pen = Rect::new(x0, tr.y, tr.width, tr.height);
        let at = |i: usize| x0 + text.pen_at(&shown, i, false, px);
        let sel = edit.map(TextEdit::selection).filter(|sel| !sel.is_empty());
        let boxes = sel.map_or(Vec::new(), |sel| {
            text.selection_boxes(&shown, sel, false, px)
        });
        let hls: Vec<_> = (boxes.into_iter())
            .map(|(sel, a, b)| {
                // One text line tall, centred in the field, like the time
                // field's current part.
                let lh = p.text.len(LINE_H) * s;
                let hl = Rect::new(x0 + a, tr.y + (tr.height - lh) / 2, b - a, lh);
                text.highlight(hl, &shown, sel, x0, tr, false, px, c.scale())
                    .clear_of_ink(room)
            })
            .collect();
        // Filled under the text too, so a neighbour's ink past the highlight keeps its colour.
        for hl in &hls {
            hl.fill(c, room, cs.hilight);
        }
        let ci = ud.edit.as_ref().map_or(shown.len(), TextEdit::caret);
        let bar = Rect::new(at(ci), tr.y + 2 * s, s, tr.height - 4 * s);
        let x = text.caret_x(&shown, ci, x0, false, px, c.scale());
        let shown_bar = caret
            .shown()
            .then(|| CaretBar::ground_at(c, bar, x, highlight_by(&hls, bar), room));
        text.draw_in(c, pen, tr, tr, &shown, false, cs.button_text, px);
        if caret.focused() {
            for hl in &hls {
                c.fill_rect(hl.rect, cs.hilight);
                text.draw_in(c, pen, tr, hl.rect, &shown, false, cs.hilight_text, px);
                text.draw_overhang(c, hl, tr, cs.hilight_text);
            }
            if let Some(bar) = shown_bar {
                bar.draw(c, cs.hilight_text);
            }
            if let Some(e) = &ud.edit {
                let hl = highlight_by(&hls, bar);
                c.report_caret(CaretBar::ground_at(c, bar, x, hl, room).reach());
                c.report_spot(TextSpot {
                    digits: true,
                    ..e.spot(lay.edit.scaled(s), bar)
                });
            }
        }
    } else {
        draw_disabled_label(
            c,
            text,
            p,
            tr,
            &shown,
            align,
            px,
            Some(crate::style::Part::EditBorder),
        );
    }
    draw_spin_buttons(c, p, lay.up, lay.down, ud.enabled, spin);
}

/// The spin button with its numeric range and, as a reader reads an edit, the digits it shows
/// where `draw` puts them.
pub fn access(
    ud: &UpDown,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
) -> NodeId {
    let mut n = access::range(
        Role::SpinButton,
        lay.field,
        ud.value.into(),
        ud.min.into(),
        ud.max.into(),
        ud.enabled,
    );
    if ud.blank {
        n.clear_numeric_value();
    }
    if let Some(e) = &ud.edit
        && e.text() != ud.value.to_string()
    {
        n.set_value(e.text());
    }
    let id = tree.push(parent, key, n);
    let shown = ud.shown();
    let (tr, align) = text_rect(ud, lay.edit, 1);
    let x = text_x(
        text,
        &shown,
        tr,
        align,
        ud.edit.as_ref().map(TextEdit::caret),
        px,
    );
    let sel = ud
        .edit
        .as_ref()
        .map_or(shown.len()..shown.len(), TextEdit::selection);
    let run = Rect::new(x, tr.y, tr.right() - x, tr.height);
    access::value_run(tree, id, run, &shown, sel, text, px);
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::classic_paint;
    use crate::theme::{FontConfig, Theme};

    #[test]
    fn a_reader_reads_the_spin_buttons_digits_as_its_text_where_they_draw() {
        let text = TextRenderer::load(&FontConfig::default());
        let lay = layout(10, 20);
        let mut tree = Tree::window("Print", (200, 100));
        let ud = UpDown::new(12, 1, 999);
        let id = access(&ud, &lay, &text, 11, &mut tree, access::ROOT, "copies");
        assert_eq!(tree.get(id).unwrap().numeric_value(), Some(12.0));
        let runs: Vec<_> = (tree.nodes())
            .filter(|(_, n)| n.role() == Role::TextRun)
            .map(|(_, n)| n)
            .collect();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].value(), Some("12"));
        let r = runs[0].bounds().unwrap();
        let right = f64::from(lay.edit.right() - 2);
        assert_eq!(r.x1, right, "right-aligned as drawn");
    }

    /// The Date and Time sheet's greyed 79x21 year spinner on its page.
    #[test]
    fn a_blue_spin_gap_row_on_a_page_shows_the_page() {
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Blue);
        let text = TextRenderer::load(&FontConfig::default());
        let face = theme.colors.button_face;
        let p = theme.paint();
        let sheet = crate::controls::propsheet::PropSheet::new(
            &["Date & Time"],
            vec![crate::controls::form::Form::new(Vec::new())],
            (398, 317),
        );
        let page = sheet.frame().1;
        let mut ud = UpDown::new(2026, 1970, 2099).with_buddy();
        ud.enabled = false;
        let l = layout_for(
            &ud,
            Rect::new(112, 58, 79, 21),
            &theme.look.controls_at_100(),
            TextUnits::ONE,
        );
        let gap = Rect::new(
            l.up.x - 1,
            l.up.bottom(),
            l.up.width + 2,
            l.down.y - l.up.bottom(),
        );
        assert_eq!(gap, Rect::new(173, 68, 17, 1));
        let mut bare = Canvas::new(398, 317);
        bare.fill_rect(bare.bounds(), face);
        crate::look::widgets::draw_page(&mut bare, &p, page);
        let mut on_page = bare.clone();
        draw(
            &mut on_page,
            &text,
            &p.on_page(page),
            &ud,
            &l,
            false,
            None,
            11,
        );
        let mut on_dialog = Canvas::new(398, 317);
        on_dialog.fill_rect(on_dialog.bounds(), face);
        draw(&mut on_dialog, &text, &p, &ud, &l, false, None, 11);
        for x in gap.x..gap.right() {
            assert_eq!(
                on_page.get(x, 68),
                0xFFFA_FBFA,
                "the page's row 68 at x {x}"
            );
            assert_eq!(
                on_page.get(x, 68),
                bare.get(x, 68),
                "the gap is the page at x {x}"
            );
            assert_eq!(
                on_dialog.get(x, 68),
                face.argb(),
                "the gap is face at x {x}"
            );
        }
    }

    #[test]
    fn layout_and_value_stepping() {
        let text = TextRenderer::load(&FontConfig::default());
        let l = layout(61, 282);
        assert_eq!(l.field, Rect::new(61, 282, 50, 20));
        assert_eq!(l.edit, Rect::new(63, 284, 31, 16));
        assert_eq!(l.up, Rect::new(94, 284, 15, 8));
        assert_eq!(l.down, Rect::new(94, 292, 15, 8));
        let mut ud = UpDown::new(10, 1, 9999);
        assert_eq!(hit(&ud, &l, 100, 286, &text, 11), Some(Hit::Up));
        assert_eq!(hit(&ud, &l, 100, 295, &text, 11), Some(Hit::Down));
        // "10" is right-aligned, so the field's left part is before it.
        assert_eq!(hit(&ud, &l, 70, 290, &text, 11), Some(Hit::Edit(0)));
        assert_eq!(hit(&ud, &l, 91, 290, &text, 11), Some(Hit::Edit(2)));
        assert!(ud.step(-1));
        assert_eq!(ud.value(), 9);
        assert!(!UpDown::new(1, 1, 9).step(-1));
        assert!(ud.digit('3'));
        assert!(ud.digit('0'));
        assert_eq!((ud.value(), ud.shown().as_str()), (30, "30"));
        assert!(ud.backspace());
        assert_eq!(ud.value(), 3);
        assert!(ud.digit('0') && ud.digit('0') && ud.digit('0'));
        assert_eq!(ud.value(), 3000);
        assert!(!ud.digit('0'), "four digits at most");
        let mut small = UpDown::new(1, 1, 500);
        assert!(small.digit('9') && small.digit('9') && small.digit('9'));
        assert_eq!(small.value(), 500, "clamped to max");
    }

    #[test]
    fn leaving_drops_the_digits_and_shows_the_clamped_value() {
        let mut ud = UpDown::new(30, 1, 300);
        ud.enter();
        for d in ['9', '9', '9'] {
            ud.digit(d);
        }
        assert_eq!((ud.value(), ud.shown().as_str()), (300, "999"));
        ud.leave();
        assert!(!ud.editing());
        assert_eq!(ud.shown(), "300", "the field shows the clamped value");
        // Back by the keyboard: the number is selected, so a digit
        // replaces it.
        ud.enter();
        assert!(ud.digit('1'));
        assert_eq!((ud.value(), ud.shown().as_str()), (1, "1"));
    }

    #[test]
    fn a_placed_caret_takes_digits_where_it_is() {
        let mut ud = UpDown::new(30, 1, 999);
        ud.enter();
        ud.place(1, false);
        assert!(ud.digit('5'));
        assert_eq!((ud.value(), ud.shown().as_str()), (350, "350"));
        assert!(ud.key(&EditKey::Home { select: false }) == Some(false));
        assert!(
            ud.digit('1') && ud.value() == 999,
            "1350 is four digits, clamped"
        );
        assert_eq!(
            ud.key(&EditKey::Insert("a".into())),
            None,
            "a letter is not taken"
        );
    }

    #[test]
    fn a_digit_typed_after_a_zero_replaces_it() {
        let mut ud = UpDown::new(0, 0, 99999);
        ud.enter();
        ud.place(1, false);
        assert_eq!(ud.key(&EditKey::Insert("1047".into())), Some(true));
        assert_eq!((ud.value(), ud.shown().as_str()), (1047, "1047"));
        assert!(ud.digit('9'), "the zero took no digit of the five");
        assert_eq!((ud.value(), ud.shown().as_str()), (10479, "10479"));
        assert!(!ud.digit('1'), "five digits at most");

        let mut zero = UpDown::new(0, 0, 99);
        zero.enter();
        zero.place(1, false);
        assert!(!zero.digit('0'));
        assert_eq!(zero.shown(), "0", "a lone zero stays");
        assert!(zero.digit('5'));
        assert_eq!((zero.value(), zero.shown().as_str()), (5, "5"));
        zero.place(0, false);
        assert!(!zero.digit('0'));
        assert_eq!(zero.shown(), "5", "a zero in front is dropped");

        let mut before = UpDown::new(0, 0, 99);
        before.enter();
        before.place(0, false);
        assert!(before.digit('5'));
        assert_eq!((before.value(), before.shown().as_str()), (50, "50"));
    }

    #[test]
    fn a_deleted_leading_digit_leaves_its_zeros_until_the_next_digit() {
        let mut ud = UpDown::new(1047, 0, 9999);
        ud.enter();
        ud.place(1, false);
        assert!(ud.backspace());
        assert_eq!((ud.value(), ud.shown().as_str()), (47, "047"));
        assert!(ud.digit('2'));
        assert_eq!((ud.value(), ud.shown().as_str()), (2047, "2047"));
        assert!(ud.backspace());
        ud.place(1, false);
        assert!(ud.digit('3'));
        assert_eq!((ud.value(), ud.shown().as_str()), (347, "347"));
        assert_eq!(
            ud.edit().map(TextEdit::caret),
            Some(1),
            "the caret follows the 3"
        );
    }

    #[test]
    fn setting_the_same_value_keeps_the_caret() {
        let mut ud = UpDown::new(30, 1, 99);
        ud.enter();
        ud.place(0, false);
        assert!(!ud.set(30));
        assert!(ud.digit('1'));
        assert_eq!(ud.shown(), "130", "the caret stayed in front");
        assert!(ud.set(5));
        assert!(ud.digit('7'));
        assert_eq!(ud.value(), 7, "a new value is selected");
    }

    #[test]
    fn a_step_selects_the_new_value() {
        let mut ud = UpDown::new(30, 1, 99);
        ud.enter();
        ud.place(2, false);
        assert!(ud.step(1));
        assert!(ud.digit('7'));
        assert_eq!(ud.value(), 7, "the stepped value was replaced");
    }

    #[test]
    fn an_empty_range_pins_the_value_to_max() {
        let mut ud = UpDown {
            value: 5,
            min: 9,
            max: 1,
            enabled: true,
            edit: None,
            buddy: false,
            blank: false,
        };
        assert!(ud.step(1));
        assert_eq!(ud.value(), 1);
        assert!(!ud.digit('7'));
        assert!(!ud.backspace());
        assert_eq!(ud.value(), 1);
    }

    #[test]
    fn a_focused_field_highlights_its_selection() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let l = layout(61, 282);
        let mut ud = UpDown::new(10, 1, 9999);
        ud.enter();
        let render_with = |ud: &UpDown, caret| {
            let mut c = Canvas::new(130, 320);
            c.fill_rect(c.bounds(), cs.button_face);
            draw(
                &mut c,
                &text,
                &classic_paint(cs, 1),
                ud,
                &l,
                caret,
                None,
                11,
            );
            c
        };
        let render = |ud: &UpDown| render_with(ud, true);
        // "10" ends 2 px inside the white part's right edge, with the
        // caret at x 92; the highlight runs from the number's left edge,
        // 13 px tall from row 285, a pixel under the white part's top.
        let w = text.measure("10", false, 11);
        let c = render(&ud);
        let x0 = 92 - w;
        assert_eq!(c.get(x0, 285), cs.hilight.argb());
        assert_eq!(c.get(91, 297), cs.hilight.argb());
        assert_eq!(c.get(x0, 284), cs.window.argb(), "white above it");
        assert_eq!(c.get(x0, 298), cs.window.argb(), "white under it");
        assert_eq!(
            c.get(x0 - 1, 290),
            cs.window.argb(),
            "white before the number"
        );
        assert_eq!(c.get(92, 290), cs.button_text.argb(), "caret after it");
        let ink = (x0..92).any(|x| (284..300).any(|y| c.get(x, y) == cs.hilight_text.argb()));
        assert!(ink, "the digits are drawn in the highlight text colour");
        // A click drops the selection and puts the caret between the
        // digits.
        ud.place(1, false);
        let c = render(&ud);
        assert_eq!(c.get(x0, 285), cs.window.argb());
        let cx = x0 + text.measure("1", false, 11);
        let (bar, _) = crate::paint::inverted_bar(&render_with(&ud, false), &c, cs.window.argb());
        assert!(
            (cx - 1..=cx).contains(&bar.x),
            "caret after the 1 at {bar:?}"
        );
        assert_eq!(c.get(92, 290), cs.window.argb(), "no caret at the end");
    }

    #[test]
    fn right_to_left_text_places_the_caret_selection_and_clicks_in_drawn_order() {
        use unicode_segmentation::UnicodeSegmentation;
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let l = layout(61, 282);
        let t = "a سل";
        let mut ud = UpDown::new(1, 1, 9);
        ud.edit = Some(TextEdit::new(t, false));
        let render = |ud: &UpDown| {
            let mut c = Canvas::new(130, 320);
            c.fill_rect(c.bounds(), cs.button_face);
            draw(&mut c, &text, &classic_paint(cs, 1), ud, &l, true, None, 11);
            c
        };
        let (tr, _) = text_rect(&ud, l.edit, 1);
        let x0 = text_x(&text, t, tr, Align::Right, Some(t.len()), 11);
        let ends = t.grapheme_indices(true).map(|(i, g)| i + g.len());
        for at in std::iter::once(0).chain(ends) {
            ud.edit.as_mut().unwrap().set_selection(at, at);
            let mut c = render(&ud);
            let bar = c.take_spot().expect("a focused field reports").caret;
            assert_eq!(bar.x, x0 + text.pen_at(t, at, false, 11), "byte {at}");
            let Some(Hit::Edit(hit)) = hit(&ud, &l, bar.x, bar.y + 2, &text, 11) else {
                panic!("a click in the field at byte {at}'s caret hits the edit");
            };
            assert_eq!(
                text.pen_at(t, hit, false, 11),
                bar.x - x0,
                "a click at byte {at}"
            );
        }
        ud.edit.as_mut().unwrap().set_selection(0, 4);
        let c = render(&ud);
        let boxes = text.selection_boxes(t, 0..4, false, 11);
        assert_eq!(boxes.len(), 2, "a and its space, then س");
        let lit = |x: i32| (284..300).any(|y| c.get(x, y) == cs.hilight.argb());
        for (part, a, b) in &boxes {
            assert!((x0 + a..x0 + b).all(lit), "{part:?} is lit");
        }
        assert!(!lit(x0 + (boxes[0].2 + boxes[1].1) / 2), "ل stays unlit");
    }

    /// The caret before, between or after the digits of "8605" and "1047" flips none of their
    /// ink, at Tahoma's and DejaVu Sans' 11 and 13 px, scale 1 and 2.
    #[test]
    fn the_caret_beside_digits_leaves_their_ink_as_it_was() {
        crate::pins::fonts();
        let cs = &Theme::default().colors;
        let l = layout(2, 2);
        let (w, h) = (WIDTH + 4, HEIGHT + 4);
        let mut faults = Vec::new();
        for family in ["Tahoma", "DejaVu Sans"] {
            let text = TextRenderer::load(&FontConfig {
                family: vec![family.into()],
                antialias: false,
                ..FontConfig::default()
            });
            for px in [11, 13] {
                for s in [1, 2] {
                    for t in ["8605", "1047"] {
                        for at in 0..=t.len() {
                            let mut ud = UpDown::new(0, 0, 9999);
                            let mut e = TextEdit::new(t, true);
                            e.set_selection(at, at);
                            ud.edit = Some(e);
                            let draw = |caret| {
                                let mut c = Canvas::with_scale(w as u32, h as u32, s);
                                c.fill_rect(c.bounds(), cs.button_face);
                                let p = classic_paint(cs, 1);
                                draw_with(&mut c, &text, &p, &ud, &l, caret, None, px);
                                c.pixels
                            };
                            let (tr, align) = text_rect(&ud, l.edit, 1);
                            let pen = text_x(&text, t, tr, align, Some(at), px);
                            let (flipped, _) = crate::paint::caret_marks(
                                &text,
                                px,
                                (w, h),
                                t,
                                (pen, tr),
                                s,
                                (&draw(Caret::Hidden), &draw(Caret::Shown)),
                                cs.hilight_text,
                            );
                            if flipped > 0 {
                                faults.push(format!(
                                    "{family} {px} px @{s} \"{t}\" at {at}: {flipped} ink px flipped"
                                ));
                            }
                        }
                    }
                }
            }
        }
        assert!(faults.is_empty(), "{}", faults.join("\n"));
    }

    #[test]
    fn a_focused_field_reports_its_digits_for_the_edit_menu() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let p = classic_paint(&theme.colors, 1);
        let l = layout(61, 282);
        let mut ud = UpDown::new(10, 1, 9999);
        let render = |ud: &UpDown, focused: bool| {
            let mut c = Canvas::new(130, 320);
            draw(&mut c, &text, &p, ud, &l, focused, None, 11);
            c.take_spot()
        };
        assert_eq!(render(&ud, false), None, "an unfocused field reports none");
        ud.enter();
        let spot = render(&ud, true).expect("a focused field reports its spot");
        assert_eq!(spot.field, l.edit, "the digits' part, not the arrows");
        assert!(spot.selected && !spot.multiline && !spot.secret);
        assert!(spot.digits, "digits only, so no input method turns on");
        assert_eq!(spot.caret.x, 92, "the caret after the number");
    }

    #[test]
    fn a_paste_takes_a_number_that_fits() {
        let mut ud = UpDown::new(10, 1, 9999);
        ud.enter();
        assert!(ud.paste(" 250\n"));
        assert_eq!(ud.value(), 250);
        assert!(!ud.paste("12a"), "not a number");
        assert!(!ud.paste(""));
        ud.key(&EditKey::SelectAll);
        assert!(!ud.paste("12345"), "more digits than the field holds");
        assert_eq!(ud.value(), 250);
    }

    #[test]
    fn draws_its_pixels() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let l = layout(61, 282);
        let ud = UpDown::new(10, 1, 9999);
        let mut c = Canvas::new(130, 320);
        c.fill_rect(c.bounds(), cs.button_face);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &ud,
            &l,
            false,
            None,
            11,
        );
        assert_eq!(c.get(61, 282), cs.button_shadow.argb());
        assert_eq!(c.get(110, 282), cs.button_hilight.argb());
        assert_eq!(c.get(70, 290), cs.window.argb());
        // Up button: face then dark shadow on its top row, the inner
        // hilight under it; the arrow tip 40 px right of the field's left
        // edge and 5 px below its top, the base row under it.
        assert_eq!(c.get(94, 284), cs.button_face.argb());
        assert_eq!(c.get(108, 284), cs.button_dk_shadow.argb());
        assert_eq!(c.get(95, 285), cs.button_hilight.argb());
        assert_eq!(c.get(107, 285), cs.button_shadow.argb());
        assert_eq!(c.get(101, 287), cs.button_text.argb());
        assert_eq!(c.get(100, 288), cs.button_text.argb());
        assert_eq!(c.get(102, 288), cs.button_text.argb());
        assert_eq!(c.get(101, 286), cs.button_face.argb());
        // Down button: base row 13 px below the field's top, tip 14; its
        // dark shadow row 17.
        assert_eq!(c.get(100, 295), cs.button_text.argb());
        assert_eq!(c.get(101, 296), cs.button_text.argb());
        assert_eq!(c.get(100, 299), cs.button_dk_shadow.argb());
        assert_eq!(c.get(109, 290), cs.button_face.argb(), "light column");
    }

    #[test]
    fn a_buddy_spinner_puts_its_buttons_outside_the_field() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let ud = UpDown::new(2026, 1970, 2099).with_buddy();
        let l = layout_for(
            &ud,
            Rect::new(112, 55, 79, 21),
            &ControlMetrics::CLASSIC,
            TextUnits::ONE,
        );
        assert_eq!(l.field, Rect::new(112, 55, 63, 21));
        assert_eq!(l.up, Rect::new(175, 55, 16, 10));
        assert_eq!(l.down, Rect::new(175, 65, 16, 10));
        let mut c = Canvas::new(200, 80);
        c.fill_rect(c.bounds(), cs.button_face);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &ud,
            &l,
            false,
            None,
            11,
        );
        // The field's sunken edge ends at x 174, the buttons start at 175:
        // outer face column, inner hilight, dark outer right edge at 190.
        assert_eq!(c.get(174, 60), cs.button_hilight.argb());
        assert_eq!(c.get(176, 60), cs.button_hilight.argb());
        assert_eq!(c.get(190, 60), cs.button_dk_shadow.argb());
        // Up arrow: tip (182, 59), base 181..=183 on row 60; down arrow:
        // base on row 69, tip (182, 70).
        assert_eq!(c.get(182, 59), cs.button_text.argb());
        assert_eq!(c.get(181, 60), cs.button_text.argb());
        assert_eq!(c.get(183, 60), cs.button_text.argb());
        assert_eq!(c.get(181, 69), cs.button_text.argb());
        assert_eq!(c.get(182, 70), cs.button_text.argb());
        assert_eq!(c.get(181, 70), cs.button_face.argb());
        // The year is left-aligned: its ink starts inside the first 8 px.
        let ink = (114..130).find(|&x| (57..73).any(|y| c.get(x, y) == cs.button_text.argb()));
        assert!(
            ink.is_some_and(|x| x <= 119),
            "the year starts at the left, got {ink:?}"
        );
    }

    /// Blue's greyed Wait spinner on a tab page: the field keeps its
    /// line and shows the page through it, and its buttons sit in
    /// a white well.
    #[test]
    fn a_greyed_blue_spinner_shows_the_page_and_wells_its_buttons() {
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Blue);
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let pane = crate::theme::Color::rgb(0xF5, 0xF4, 0xF0);
        let l = layout(3, 4);
        assert_eq!(l.up, Rect::new(36, 6, 15, 8));
        assert_eq!(l.down, Rect::new(36, 14, 15, 8));
        let mut ud = UpDown::new(10, 1, 9999);
        ud.enabled = false;
        let mut c = Canvas::new(56, 28);
        c.fill_rect(c.bounds(), pane);
        let p = theme.paint();
        draw(&mut c, &text, &p, &ud, &l, false, None, 11);
        let (line, white) = (
            crate::blue::Variant::Blue
                .scheme()
                .edit_border
                .normal
                .rim
                .argb(),
            cs.window.argb(),
        );
        for x in 3..53 {
            assert_eq!(c.get(x, 4), line, "top line at x {x}");
            assert_eq!(c.get(x, 23), line, "bottom line at x {x}");
        }
        for y in 4..24 {
            assert_eq!(c.get(3, y), line, "left line at y {y}");
            assert_eq!(c.get(52, y), line, "right line at y {y}");
        }
        for (x, y) in [(4, 5), (4, 22), (6, 8), (34, 5), (34, 22)] {
            assert_eq!(c.get(x, y), pane.argb(), "the page shows at ({x}, {y})");
        }
        let digits: Vec<u32> = (6..22)
            .flat_map(|y| (4..35).map(move |x| (x, y)))
            .map(|(x, y)| c.get(x, y))
            .collect();
        assert!(
            digits.contains(&cs.gray_text.argb()),
            "the number inks #ACA899"
        );
        assert!(!digits.contains(&white), "with no white copy under it");
        for y in 5..23 {
            assert_eq!(c.get(35, y), white, "the well's left side at y {y}");
            assert_eq!(c.get(51, y), white, "the well's right side at y {y}");
        }
        for x in 35..52 {
            assert_eq!(c.get(x, 5), white, "the well's top at x {x}");
            assert_eq!(c.get(x, 22), white, "the well's bottom at x {x}");
        }
        let mut b = Canvas::new(56, 28);
        b.fill_rect(b.bounds(), pane);
        crate::look::widgets::draw_spin_buttons(&mut b, &p, l.up, l.down, false, None);
        for y in 6..22 {
            for x in 36..51 {
                assert_eq!(c.get(x, y), b.get(x, y), "greyed button at ({x}, {y})");
            }
        }
    }

    /// Blue's year field at the Date and Time sheet's 79x21: the buttons
    /// stand inside the field's line, 15 px wide, 8 px each with a face
    /// row between them, in a white well.
    #[test]
    fn a_blue_buddy_spinner_puts_its_buttons_inside_the_field() {
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Blue);
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let ud = UpDown::new(2026, 1970, 2099).with_buddy();
        let r = Rect::new(112, 58, 79, 21);
        let l = layout_for(&ud, r, &theme.look.controls_at_100(), TextUnits::ONE);
        assert_eq!(l.field, r);
        assert_eq!(l.edit, Rect::new(114, 60, 60, 17));
        assert_eq!(l.up, Rect::new(174, 60, 15, 8));
        assert_eq!(l.down, Rect::new(174, 69, 15, 8));
        assert_eq!(hit(&ud, &l, 180, 64, &text, 11), Some(Hit::Up));
        assert_eq!(hit(&ud, &l, 180, 72, &text, 11), Some(Hit::Down));
        let mut c = Canvas::new(200, 85);
        c.fill_rect(c.bounds(), cs.button_face);
        let p = theme.paint();
        draw(&mut c, &text, &p, &ud, &l, false, None, 11);
        let line = crate::blue::Variant::Blue
            .scheme()
            .edit_border
            .normal
            .rim
            .argb();
        let (white, face) = (cs.window.argb(), cs.button_face.argb());
        for y in 58..79 {
            assert_eq!(c.get(190, y), line, "the field's right line at y {y}");
            assert_eq!(c.get(191, y), face, "nothing right of the line at y {y}");
        }
        for x in 173..190 {
            assert_eq!(c.get(x, 59), white, "the well's top at x {x}");
            assert_eq!(c.get(x, 68), face, "the gap row at x {x}");
            assert_eq!(c.get(x, 77), white, "the well's bottom at x {x}");
        }
        for y in (60..68).chain(69..77) {
            assert_eq!(c.get(173, y), white, "the well's left side at y {y}");
            assert_eq!(c.get(189, y), white, "the well's right side at y {y}");
        }
        let mut b = Canvas::new(200, 85);
        b.fill_rect(b.bounds(), cs.window);
        crate::look::widgets::draw_spin_buttons(&mut b, &p, l.up, l.down, true, None);
        for y in (60..68).chain(69..77) {
            for x in 174..189 {
                assert_eq!(c.get(x, y), b.get(x, y), "button art at ({x}, {y})");
            }
        }
    }

    #[test]
    fn a_disabled_updown_etches_its_arrows() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let l = layout(61, 282);
        let mut ud = UpDown::new(10, 1, 9999);
        ud.enabled = false;
        let mut c = Canvas::new(130, 320);
        c.fill_rect(c.bounds(), cs.button_face);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &ud,
            &l,
            false,
            None,
            11,
        );
        // Up arrow: shadow tip (101, 287) and base 100..=102 on row 288,
        // over a hilight copy one pixel down and right.
        assert_eq!(c.get(101, 287), cs.button_shadow.argb());
        assert_eq!(c.get(100, 288), cs.button_shadow.argb());
        assert_eq!(c.get(102, 288), cs.button_shadow.argb());
        assert_eq!(c.get(102, 287), cs.button_face.argb());
        assert_eq!(c.get(101, 289), cs.button_hilight.argb());
        assert_eq!(c.get(103, 289), cs.button_hilight.argb());
        // Down arrow: shadow base on row 295 and tip (101, 296), the
        // hilight copy under and right of them.
        assert_eq!(c.get(100, 295), cs.button_shadow.argb());
        assert_eq!(c.get(101, 296), cs.button_shadow.argb());
        assert_eq!(c.get(103, 296), cs.button_hilight.argb());
        assert_eq!(c.get(102, 297), cs.button_hilight.argb());
    }

    /// Digits ink inside their advance, so the sweep runs over every pair of printable ASCII chars.
    #[test]
    fn a_selected_char_at_scale_2_lights_whole_and_leaves_its_neighbour() {
        crate::pins::fonts();
        let cs = &Theme::default().colors;
        let l = layout(2, 2);
        let (w, h) = (WIDTH + 4, HEIGHT + 4);
        let mut faults = Vec::new();
        for family in ["Tahoma", "DejaVu Sans"] {
            let text = TextRenderer::load(&FontConfig {
                family: vec![family.into()],
                antialias: false,
                ..FontConfig::default()
            });
            for px in [11, 13] {
                let field = |t: &str, sel: std::ops::Range<usize>| {
                    let mut ud = UpDown::new(0, 0, 99);
                    let mut e = TextEdit::new(t, true);
                    e.set_selection(sel.end, sel.start);
                    ud.edit = Some(e);
                    ud
                };
                // The highlight is one text line tall, centred in the field.
                let geom = |t: &str| {
                    let (tr, align) = text_rect(&field(t, 0..0), l.edit, 1);
                    let top = tr.y + (tr.height - LINE_H) / 2;
                    (text_x(&text, t, tr, align, None, px), tr, top..top + LINE_H)
                };
                let draw = |s: i32, t: &str, sel: std::ops::Range<usize>| {
                    let mut c = Canvas::with_scale(w as u32, h as u32, s);
                    c.fill_rect(c.bounds(), cs.button_face);
                    let paint = classic_paint(cs, 1);
                    let ud = field(t, sel);
                    draw_with(&mut c, &text, &paint, &ud, &l, Caret::Hidden, None, px);
                    c.pixels
                };
                let found = crate::paint::selection_faults(
                    &text,
                    px,
                    (w, h),
                    crate::paint::ascii_pairs(),
                    geom,
                    draw,
                    cs.hilight_text,
                );
                faults.extend(found.into_iter().map(|f| format!("{family} {px} px: {f}")));
            }
        }
        assert!(
            faults.is_empty(),
            "{} faults\n{}",
            faults.len(),
            faults.join("\n")
        );
    }

    /// A selection holds the selected glyphs' ink, descenders included, in its highlight and
    /// changes nothing off it, so a neighbour's tail under a selected char keeps its ink, at
    /// scale 1 and 2.
    #[test]
    fn a_selection_holds_its_descenders_and_leaves_its_neighbours_tail() {
        crate::pins::fonts();
        let cs = &Theme::default().colors;
        let l = layout(2, 2);
        let (w, h) = (WIDTH + 4, HEIGHT + 4);
        let mut faults = Vec::new();
        for family in ["Tahoma", "DejaVu Sans"] {
            let text = TextRenderer::load(&FontConfig {
                family: vec![family.into()],
                antialias: false,
                ..FontConfig::default()
            });
            for px in [11, 13] {
                for s in [1, 2] {
                    let draw = |t: &str, sel: std::ops::Range<usize>| {
                        let mut ud = UpDown::new(0, 0, 99);
                        let mut e = TextEdit::new(t, true);
                        e.set_selection(sel.end, sel.start);
                        ud.edit = Some(e);
                        let mut c = Canvas::with_scale(w as u32, h as u32, s);
                        c.fill_rect(c.bounds(), cs.button_face);
                        let paint = classic_paint(cs, 1);
                        draw_with(&mut c, &text, &paint, &ud, &l, Caret::Hidden, None, px);
                        let (tr, align) = text_rect(&ud, l.edit, 1);
                        let pen = text_x(&text, t, tr, align, Some(sel.start), px);
                        (c.pixels, pen, tr)
                    };
                    for (t, sel) in crate::paint::descender_cases() {
                        let (plain, _, _) = draw(t, sel.start..sel.start);
                        let (selected, pen, tr) = draw(t, sel.clone());
                        let (off, unlit, merged) = crate::paint::off_highlight(
                            &text,
                            px,
                            (w, h),
                            (t, sel.clone()),
                            (pen, tr),
                            s,
                            (&plain, &selected),
                            (cs.hilight, cs.hilight_text),
                        );
                        if off + unlit + merged > 0 {
                            faults.push(format!(
                                "{family} {px} px @{s} \"{t}\" {sel:?}: {off} px changed off the \
                                 highlight, {unlit} selected px not lit, {merged} lit px beside lit \
                                 background"
                            ));
                        }
                    }
                }
            }
        }
        assert!(faults.is_empty(), "{}", faults.join("\n"));
    }

    /// A caret at a selection's start sits beside the selected ink, so a selected 8 keeps its
    /// left stroke lit, at scale 1 and 2.
    #[test]
    fn a_caret_at_a_selections_start_leaves_its_ink_lit() {
        crate::pins::fonts();
        let cs = &Theme::default().colors;
        let l = layout(2, 2);
        let (w, h) = (WIDTH + 4, HEIGHT + 4);
        let mut faults = Vec::new();
        for family in ["Tahoma", "DejaVu Sans"] {
            let text = TextRenderer::load(&FontConfig {
                family: vec![family.into()],
                antialias: false,
                ..FontConfig::default()
            });
            for px in [11, 13] {
                for s in [1, 2] {
                    let draw = |t: &str, sel: std::ops::Range<usize>| {
                        let mut ud = UpDown::new(0, 0, 99999);
                        let mut e = TextEdit::new(t, true);
                        e.set_selection(sel.end, sel.start);
                        ud.edit = Some(e);
                        let mut c = Canvas::with_scale(w as u32, h as u32, s);
                        c.fill_rect(c.bounds(), cs.button_face);
                        draw(
                            &mut c,
                            &text,
                            &classic_paint(cs, 1),
                            &ud,
                            &l,
                            true,
                            None,
                            px,
                        );
                        c.pixels
                    };
                    let (tr, align) = text_rect(&UpDown::new(0, 0, 99999), l.edit, 1);
                    for t in ["8", "6", "86", "1047"] {
                        let sel = 0..1;
                        let pen = text_x(&text, t, tr, align, Some(0), px);
                        let (_, unlit, _) = crate::paint::off_highlight(
                            &text,
                            px,
                            (w, h),
                            (t, sel.clone()),
                            (pen, tr),
                            s,
                            (&draw(t, 0..0), &draw(t, sel)),
                            (cs.hilight, cs.hilight_text),
                        );
                        if unlit > 0 {
                            faults.push(format!("{family} {px} px @{s} \"{t}\": {unlit} px unlit"));
                        }
                    }
                }
            }
        }
        assert!(faults.is_empty(), "{}", faults.join("\n"));
    }

    #[test]
    fn a_blank_field_draws_no_number_and_reads_no_value() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let l = layout(2, 2);
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let theme = crate::interfaces::theme_for(i).scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let render = |ud: &UpDown| {
                    let size = |n: i32| ((n + 4) * s) as u32;
                    let mut c = Canvas::new(size(WIDTH), size(HEIGHT));
                    c.fill_rect(c.bounds(), theme.colors.button_face);
                    let p = theme.paint();
                    draw(&mut c, &text, &p, ud, &l, false, None, theme.fonts.size_px);
                    c
                };
                let mut ud = UpDown::new(1, 1, 1);
                ud.enabled = false;
                let one = render(&ud);
                ud.blank = true;
                let blank = render(&ud);
                assert_eq!(ud.shown(), "");
                let room = l.edit.scaled(s);
                let ground = blank.get(room.x + s, room.y + s);
                let changed: Vec<u32> = (one.pixels.iter().zip(&blank.pixels))
                    .filter(|(a, b)| a != b)
                    .map(|(_, b)| *b)
                    .collect();
                assert!(!changed.is_empty(), "{i:?} @{s}: the 1 is gone");
                assert!(
                    changed.iter().all(|&px| px == ground),
                    "{i:?} @{s}: the field's ground where the 1 was"
                );
                got.push((format!("{i:?} @{s}"), crate::pins::fnv(&blank)));
            }
        }
        crate::pins::check("controls/updown_blank", &got);
        let mut ud = UpDown::new(1, 1, 1);
        ud.blank = true;
        let text = TextRenderer::load(&FontConfig::default());
        let mut tree = Tree::window("Page", (100, 40));
        let id = access(&ud, &l, &text, 11, &mut tree, access::ROOT, "page");
        let n = tree.get(id).unwrap();
        assert_eq!(n.numeric_value(), None, "no value read out");
    }

    #[test]
    fn a_blank_field_takes_no_typing() {
        let mut ud = UpDown::new(1, 1, 99);
        ud.blank = true;
        ud.enter();
        ud.place(0, false);
        ud.select_number();
        ud.press_for_menu(0);
        assert!(!ud.step(1));
        assert!(!ud.editing(), "no edit opens on a blank field");
        assert_eq!(ud.key(&EditKey::Insert("7".into())), Some(false));
        assert_eq!(ud.key(&EditKey::Insert("a".into())), None, "a dialog key");
        assert!(!ud.paste("12"));
        assert_eq!((ud.shown(), ud.value()), (String::new(), 1));
    }

    #[test]
    fn a_selected_descender_pins_at_scale_1_and_2() {
        crate::pins::fonts();
        let cs = &Theme::default().colors;
        let l = layout(2, 2);
        let mut got = Vec::new();
        for family in ["Tahoma", "DejaVu Sans"] {
            let text = TextRenderer::load(&FontConfig {
                family: vec![family.into()],
                antialias: false,
                ..FontConfig::default()
            });
            for s in [1, 2] {
                let mut ud = UpDown::new(0, 0, 99);
                let mut e = TextEdit::new("1jgy", true);
                e.set_selection(3, 1);
                ud.edit = Some(e);
                let mut c = Canvas::with_scale((WIDTH + 4) as u32, (HEIGHT + 4) as u32, s);
                c.fill_rect(c.bounds(), cs.button_face);
                let paint = classic_paint(cs, 1);
                draw(&mut c, &text, &paint, &ud, &l, true, None, 11);
                got.push((format!("{family} @{s}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("controls/updown_selected_descenders", &got);
    }

    /// "21047" in a 0..=99999 field is wider than the field: the caret stays inside it, at the
    /// end the last digit shows whole and Home brings the first back whole, at scale 1 and 2.
    #[test]
    fn an_overflowing_number_follows_its_caret() {
        crate::pins::fonts();
        let cs = &Theme::default().colors;
        let l = layout(2, 2);
        let (w, h) = (WIDTH + 4, HEIGHT + 4);
        let mut got = Vec::new();
        for family in ["Tahoma", "DejaVu Sans"] {
            let text = TextRenderer::load(&FontConfig {
                family: vec![family.into()],
                antialias: false,
                ..FontConfig::default()
            });
            let mut ud = UpDown::new(0, 0, 99999);
            ud.enter();
            assert_eq!(ud.key(&EditKey::Insert("21047".into())), Some(true));
            assert_eq!(ud.shown(), "21047");
            let (tr, _) = text_rect(&ud, l.edit, 1);
            let wide = text.measure("21047", false, 11);
            assert!(
                wide > tr.width,
                "{family}: \"21047\" is {wide} px, the field {} px",
                tr.width
            );
            // Each end: the key, the digit that shows whole there and its pen.
            let seven = tr.right() - text.measure("7", false, 11);
            let ends = [
                ("End", EditKey::End { select: false }, "7", seven),
                ("Home", EditKey::Home { select: false }, "2", tr.x),
            ];
            for (name, key, digit, pen) in ends {
                ud.key(&key);
                for s in [1, 2] {
                    let render = |caret| {
                        let mut c = Canvas::with_scale(w as u32, h as u32, s);
                        c.fill_rect(c.bounds(), cs.button_face);
                        let p = classic_paint(cs, 1);
                        draw_with(&mut c, &text, &p, &ud, &l, caret, None, 11);
                        c
                    };
                    got.push((
                        format!("{family} {name} @{s}"),
                        crate::pins::fnv(&render(Caret::Shown)),
                    ));
                    let c = render(Caret::Hidden);
                    let mut alone = Canvas::with_scale(w as u32, h as u32, s);
                    let at = Rect::new(pen, tr.y, tr.width, tr.height);
                    text.draw_in(&mut alone, at, tr, tr, digit, false, cs.button_text, 11);
                    let ink = cs.button_text.argb();
                    let (dw, dh) = (w * s, h * s);
                    let cut = (0..dh)
                        .flat_map(|y| (0..dw).map(move |x| (x, y)))
                        .filter(|&(x, y)| {
                            let i = (y * dw + x) as usize;
                            alone.pixels[i] == ink && c.pixels[i] != ink
                        })
                        .count();
                    assert_eq!(cut, 0, "{family} {name} @{s}: {digit}'s ink px missing");
                }
            }
        }
        crate::pins::check("controls/updown_overflow", &got);
    }
}
