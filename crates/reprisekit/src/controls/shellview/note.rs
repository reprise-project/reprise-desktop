//! The note a view shows in place of its items, such as a compressed folder that wants its
//! password: a line of text centred at the top of the cells' area, a push button under it when
//! the note has one.

use super::{Layout, ShellView, cells_area};
use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{BUTTON_H, BUTTON_W, LINE_H};
use crate::look::{Paint, widgets};
use crate::pointer::Pointer;
use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer, split_mnemonic};
use accesskit::NodeId;

/// From the top of the cells' area to the note's text, 100% px.
const TOP: i32 = 12;
/// From the text to the button.
const GAP: i32 = 8;
/// The clear width either side of a label too wide for [`BUTTON_W`].
const BUTTON_PAD: i32 = 8;

/// What a view says in place of its items, and the label of the button under it (`&` marks
/// its access key; empty for no button). The host tracks `button`'s pointer and acts on its
/// release.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub label: String,
    pub button: Pointer<()>,
}

/// The note's text and button rects in `lay`, in logical px, the font `px` at scale 1; None
/// without a note. A note without a button has an empty button rect under its text.
pub fn note_rects(sv: &ShellView, lay: &Layout, text: &TextRenderer, px: u32) -> Option<[Rect; 2]> {
    let note = sv.note.as_ref()?;
    let area = cells_area(sv, lay);
    let u = lay.controls.text;
    let centred = |w: i32, y: i32, h: i32| Rect::new(area.x + (area.width - w) / 2, y, w, h);
    let tw = text.measure(&note.text, false, px).min(area.width);
    let line = centred(tw, area.y + u.len(TOP), u.len(LINE_H));
    let line = text.ink_box(line, &note.text, false, px, 1);
    let ink = text.measure(&split_mnemonic(&note.label).0, false, px);
    let bw = u.len(BUTTON_W).max(ink + 2 * u.len(BUTTON_PAD));
    let button = match note.label.is_empty() {
        true => Rect::new(line.x, line.bottom(), 0, 0),
        false => centred(bw, line.bottom() + u.len(GAP), u.len(BUTTON_H)),
    };
    Some([line, button])
}

/// Whether `(x, y)` is on the note's button.
pub fn on_note_button(
    sv: &ShellView,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    x: i32,
    y: i32,
) -> bool {
    note_rects(sv, lay, text, px).is_some_and(|[_, b]| b.contains(x, y))
}

/// Draws the note over the view's cells, clipped to them; `px` is the font's size at `p.s`.
pub(super) fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    sv: &ShellView,
    lay: &Layout,
    px: u32,
) {
    let s = p.s.max(1);
    let one = px / s as u32;
    let (Some(note), Some([line, button])) = (&sv.note, note_rects(sv, lay, text, one)) else {
        return;
    };
    let shown = text.ellipsize(&note.text, line.width, false, one);
    let focus = sv.focus_ring && sv.entries.is_empty();
    c.with_clip(cells_area(sv, lay).scaled(s), |c| {
        let ink = p.cs.window_text;
        widgets::draw_label(c, text, p, line.scaled(s), &shown, ink, Align::Center, px);
        if note.label.is_empty() {
            return;
        }
        let (r, ptr) = (button.scaled(s), note.button.of(()));
        widgets::draw_button(c, text, p, r, &note.label, false, ptr, true, focus, px);
    });
}

/// The note's text and button under the view's list node `list`.
pub(super) fn access(
    sv: &ShellView,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    tree: &mut Tree,
    list: NodeId,
) {
    let (Some(note), Some([line, button])) = (&sv.note, note_rects(sv, lay, text, px)) else {
        return;
    };
    tree.push(list, "note", access::static_text(line, &note.text, true));
    if note.label.is_empty() {
        return;
    }
    tree.push(
        list,
        "note-button",
        access::button(button, &note.label, true, false),
    );
}
