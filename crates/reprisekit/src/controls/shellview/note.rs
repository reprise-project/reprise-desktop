//! The note a view shows in place of its items, such as a compressed folder that wants its
//! password: a line of text centred at the top of the cells' area, and a centred row of push
//! buttons under it when the note has any, stacked when the row is wider than the cells. A
//! Details list ([`ListView::note`](crate::controls::listview::ListView::note)) draws the same
//! line over its body.

use super::{Layout, ShellView, cells_area};
use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{BUTTON_H, BUTTON_W, LINE_H};
use crate::look::{Paint, widgets};
use crate::pointer::Pointer;
use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer, split_mnemonic};
use crate::theme::TextUnits;
use accesskit::NodeId;

/// From the top of the cells' area to the note's text, 100% px.
const TOP: i32 = 12;
/// From the text to the buttons.
const GAP: i32 = 8;
/// Between two buttons, side by side or stacked.
const BETWEEN: i32 = 6;
/// The clear width either side of a label too wide for [`BUTTON_W`].
const BUTTON_PAD: i32 = 8;

/// What a view says in place of its items, and the labels of the buttons under it, left to
/// right (`&` marks each one's access key; none for no button). The host tracks `button`'s
/// pointer by button index and acts on its release. A lone button wears the focus, as Enter's;
/// a row of several has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub labels: Vec<String>,
    pub button: Pointer<usize>,
}

/// What a view whose search found nothing says in place of its items.
pub fn no_match() -> String {
    tr!("shellview-no-match")
}

/// The band across `area` (a view's cells) the note's line sits in.
pub(crate) fn band(area: Rect, u: TextUnits) -> Rect {
    Rect::new(area.x, area.y + u.len(TOP), area.width, u.len(LINE_H))
}

/// The note's line `msg` in `area`, centred in its [`band`]; the font `px` at scale 1.
pub(crate) fn line_in(area: Rect, msg: &str, text: &TextRenderer, px: u32, u: TextUnits) -> Rect {
    let band = band(area, u);
    let tw = text.measure(msg, false, px).min(band.width);
    let line = Rect::new(band.x + (band.width - tw) / 2, band.y, tw, band.height);
    text.ink_box(line, msg, false, px, 1)
}

/// Draws `msg` on `line` (logical px) in the window's text; `px` is the font's size at `p.s`.
pub(crate) fn draw_line(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    line: Rect,
    msg: &str,
    px: u32,
) {
    let s = p.s.max(1);
    let shown = text.ellipsize(msg, line.width, false, px / s as u32);
    let ink = p.cs.window_text;
    let text = text.pinned(shown.lang);
    widgets::draw_label(
        c,
        text,
        p,
        line.scaled(s),
        &shown.text,
        ink,
        Align::Center,
        px,
    );
}

/// The note's text rect and its buttons' rects in `lay`, in logical px, the font `px` at scale
/// 1; None without a note.
pub fn note_rects(
    sv: &ShellView,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
) -> Option<(Rect, Vec<Rect>)> {
    let note = sv.note.as_ref()?;
    let area = cells_area(sv, lay);
    let u = lay.controls.text;
    let line = line_in(area, &note.text, text, px, u);
    let widths: Vec<i32> = (note.labels.iter())
        .map(|l| {
            let ink = text.measure(&split_mnemonic(l).0, false, px);
            u.len(BUTTON_W).max(ink + 2 * u.len(BUTTON_PAD))
        })
        .collect();
    let (between, h) = (u.len(BETWEEN), u.len(BUTTON_H));
    let row: i32 = widths.iter().sum::<i32>() + between * (widths.len() as i32 - 1).max(0);
    let stacked = row > area.width && widths.len() > 1;
    let (mut x, mut y) = (area.x + (area.width - row) / 2, line.bottom() + u.len(GAP));
    let buttons = (widths.into_iter())
        .map(|w| match stacked {
            true => {
                let r = Rect::new(area.x + (area.width - w) / 2, y, w, h);
                y += h + between;
                r
            }
            false => {
                let r = Rect::new(x, y, w, h);
                x += w + between;
                r
            }
        })
        .collect();
    Some((line, buttons))
}

/// The note's button at `(x, y)`, by index; only the part inside the cells' area, as drawn.
pub fn on_note_button(
    sv: &ShellView,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    x: i32,
    y: i32,
) -> Option<usize> {
    let (_, buttons) = note_rects(sv, lay, text, px)?;
    let inside = cells_area(sv, lay).contains(x, y);
    buttons.iter().position(|b| inside && b.contains(x, y))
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
    let (Some(note), Some((line, buttons))) = (&sv.note, note_rects(sv, lay, text, one)) else {
        return;
    };
    let focus = sv.focus_ring && sv.entries.is_empty();
    c.with_clip(cells_area(sv, lay).scaled(s), |c| {
        draw_line(c, text, p, line, &note.text, px);
        for (i, (label, b)) in note.labels.iter().zip(buttons).enumerate() {
            let (r, ptr) = (b.scaled(s), note.button.of(i));
            let lone = note.labels.len() == 1;
            widgets::draw_button(c, text, p, r, label, false, ptr, true, focus && lone, px);
        }
    });
}

/// The note's text and buttons under the view's list node `list`.
pub(super) fn access(
    sv: &ShellView,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    tree: &mut Tree,
    list: NodeId,
) {
    let (Some(note), Some((line, buttons))) = (&sv.note, note_rects(sv, lay, text, px)) else {
        return;
    };
    tree.push(list, "note", access::static_text(line, &note.text, true));
    for (i, (label, b)) in note.labels.iter().zip(buttons).enumerate() {
        tree.push(
            list,
            ("note-button", i),
            access::button(b, label, true, false),
        );
    }
}
