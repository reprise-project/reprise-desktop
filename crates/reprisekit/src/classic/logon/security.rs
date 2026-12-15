//! Classic's security page: the login dialog's frame and logo band on the desktop colour, titled
//! "Reprise Security", over three rows of push buttons with Shut Down... among them and Cancel
//! alone at the end.

use super::{BAND_H, BAND_Y, Chrome, PAD, ROW_GAP, RULE, chrome, draw_chrome};
use crate::classic::widgets::{self, BUTTON_GAP, BUTTON_H};
use crate::paint::Paint;
use crate::raster::{Canvas, Rect};
use crate::security::{Item, Part, Security, SecurityLayout, text};
use crate::text::TextRenderer;
use crate::theme::Theme;

/// The buttons in their rows; None leaves a cell empty.
const GRID: [[Option<Part>; 3]; 3] = [
    [
        Some(Part::Item(Item::Lock)),
        Some(Part::Item(Item::SwitchUser)),
        Some(Part::Item(Item::LogOff)),
    ],
    [
        Some(Part::Item(Item::Password)),
        Some(Part::Item(Item::TaskManager)),
        Some(Part::Power),
    ],
    [None, None, Some(Part::Cancel)],
];

/// Design px: the client's width, three buttons wide enough for Change a Password..., and from
/// its top to the first row of buttons.
const CLIENT_W: i32 = 430;
const TOP: i32 = BAND_Y + BAND_H + RULE + PAD;

fn page_chrome(theme: &Theme, output: Rect) -> Chrome {
    let rows = GRID.len() as i32;
    let h = TOP + rows * BUTTON_H + (rows - 1) * ROW_GAP + PAD;
    chrome(theme, output, CLIENT_W, theme.text.len(h))
}

pub fn layout(theme: &Theme, output: Rect) -> SecurityLayout {
    let u = theme.text;
    let ch = page_chrome(theme, output);
    let c = ch.client;
    let (pad, gap) = (u.len(PAD), u.len(BUTTON_GAP));
    let w = (c.width - 2 * pad - 2 * gap) / 3;
    let mut parts = Vec::new();
    for (row, cells) in GRID.iter().enumerate() {
        let y = c.y + u.len(TOP + row as i32 * (BUTTON_H + ROW_GAP));
        for (col, part) in cells.iter().enumerate() {
            if let Some(part) = *part {
                let x = c.x + pad + col as i32 * (w + gap);
                parts.push((part, Rect::new(x, y, w, u.len(BUTTON_H))));
            }
        }
    }
    SecurityLayout {
        output,
        dialog: Some(ch.dialog),
        parts,
    }
}

pub fn draw(
    c: &mut Canvas,
    m: &Security,
    l: &SecurityLayout,
    theme: &Theme,
    text: &TextRenderer,
    s: i32,
) {
    let o = l.output;
    let ch = page_chrome(theme, o);
    draw_chrome(c, &ch, &text::title(), false, theme, text, o, s);
    let at = |r: Rect| Rect::new(r.x - o.x, r.y - o.y, r.width, r.height).scaled(s);
    let px = theme.fonts.size_px * s as u32 / theme.scale.max(1) as u32;
    let p = Paint {
        s,
        access_keys: theme.access_keys || m.underlined,
        ..theme.paint()
    };
    for &(part, r) in &l.parts {
        let focus = m.focus == part;
        widgets::draw_button(
            c,
            text,
            &p,
            at(r),
            &p.label(&m.name_of(part)),
            focus,
            false,
            m.live(part),
            focus,
            px,
        );
    }
}
