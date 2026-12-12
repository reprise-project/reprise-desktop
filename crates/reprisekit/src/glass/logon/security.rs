//! Glass's security page over the host's wallpaper: the items in a centred column, each lit like
//! the login screen's tiles while focused or under the pointer, Cancel under them, the power
//! button and the mark where the lock has them.

use super::{
    BUTTON_H, BUTTON_MIN_W, BUTTON_PAD, BUTTON_R, EDGE, Face, INK, LIFT, MARK, MARK_PX, MENU_W,
    POWER_H, POWER_W, SWITCH_GAP, glass_box, label, lit_cell, plain, power_button, ui_px, wordmark,
};
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::security::{Item, Part, Security, SecurityLayout};
use crate::text::TextRenderer;
use crate::theme::{Color, Theme};

/// Design px: the items' text, their rows, the gap between rows, the least row width and the
/// room either side of the widest item's words.
const ITEM_PX: u32 = 16;
const ITEM_H: i32 = 34;
const ITEM_GAP: i32 = 4;
const ITEM_W: i32 = 240;
const ITEM_PAD: i32 = 24;

/// An item the machine cannot do.
const GREYED_INK: Color = Color::rgb(0xA8, 0xB4, 0xC4);

pub fn layout(theme: &Theme, text: &TextRenderer, output: Rect) -> SecurityLayout {
    let u = theme.text;
    let cx = output.x + output.width / 2;
    let centred = |w: i32, y: i32, h: i32| Rect::new(cx - w / 2, y, w, h);
    let item_px = u.px(ITEM_PX);
    let widest = (Item::ALL.iter())
        .map(|i| text.measure(&plain(&i.label()), false, item_px))
        .max()
        .unwrap_or(0);
    let item_w = (widest + 2 * u.len(ITEM_PAD)).max(u.len(ITEM_W));
    let cancel = plain(&crate::security::text::cancel());
    let button_w =
        (text.measure(&cancel, false, ui_px(theme)) + 2 * BUTTON_PAD).max(u.len(BUTTON_MIN_W));
    let (item_h, gap, button_h) = (u.len(ITEM_H), u.len(ITEM_GAP), u.len(BUTTON_H));
    let n = Item::ALL.len() as i32;
    let h = n * item_h + (n - 1) * gap + u.len(SWITCH_GAP) + button_h;
    let top = output.y + (output.height - h) / 2 - LIFT;
    let mut parts: Vec<(Part, Rect)> = (Item::ALL.iter().enumerate())
        .map(|(i, &it)| {
            let y = top + i as i32 * (item_h + gap);
            (Part::Item(it), centred(item_w, y, item_h))
        })
        .collect();
    let cancel_y = top + n * item_h + (n - 1) * gap + u.len(SWITCH_GAP);
    parts.push((Part::Cancel, centred(button_w, cancel_y, button_h)));
    let power = Rect::new(
        output.right() - EDGE - POWER_W - MENU_W,
        output.bottom() - EDGE - POWER_H,
        POWER_W + MENU_W,
        POWER_H,
    );
    parts.push((Part::Power, power));
    SecurityLayout {
        output,
        dialog: None,
        parts,
    }
}

fn face(m: &Security, part: Part) -> Face {
    match m.lit {
        Some((p, Interaction::Pressed)) if p == part => Face::Pressed,
        Some((p, Interaction::Hot)) if p == part => Face::Hot,
        _ if m.focus == part => Face::Focused,
        _ => Face::Rest,
    }
}

/// `c` covers `l.output` at scale `s` and starts clear: the host lays it over the wallpaper.
pub fn draw(
    c: &mut Canvas,
    m: &Security,
    l: &SecurityLayout,
    theme: &Theme,
    text: &TextRenderer,
    s: i32,
) {
    let o = l.output;
    let at = |r: Rect| Rect::new(r.x - o.x, r.y - o.y, r.width, r.height).scaled(s);
    let ui = ui_px(theme) * s as u32;
    let item_px = theme.text.px(ITEM_PX) * s as u32;
    for &(part, r) in &l.parts {
        let f = face(m, part);
        match part {
            Part::Item(i) => {
                if f != Face::Rest {
                    lit_cell(c, at(r), f, s);
                }
                let ink = if m.live(part) { INK } else { GREYED_INK };
                label(c, text, at(r), &plain(&i.label()), item_px, ink, s);
            }
            Part::Cancel => {
                glass_box(c, at(r), BUTTON_R, f, s);
                label(c, text, at(r), &plain(&m.name_of(part)), ui, INK, s);
            }
            Part::Power => power_button(c, at(r), f, f, s),
        }
    }
    let u = theme.text;
    let mark_h = u.len(MARK);
    let mark = Rect::new(o.x, o.bottom() - EDGE - mark_h, o.width, mark_h);
    wordmark(c, text, at(mark), u.px(MARK_PX) * s as u32, s);
}
