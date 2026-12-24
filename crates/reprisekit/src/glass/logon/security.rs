//! Glass's security page over the host's wallpaper. Under a High Contrast scheme the page is the
//! desktop colour and `interfaces::security` draws Cancel as the look's push button.

use super::{
    BUTTON_H, BUTTON_MIN_W, BUTTON_PAD, BUTTON_R, EDGE, Face, INK, Ink, LIFT, MARK, MARK_PX,
    MENU_W, POWER_H, POWER_W, SWITCH_GAP, contrast_power_button, glass_box, keyed_label, label,
    lit_cell, plain, power_button, ui_px, wordmark,
};
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::schemes::is_high_contrast;
use crate::security::{Part, Security, SecurityLayout};
use crate::text::{Align, TextRenderer};
use crate::theme::{Color, ColorScheme, Theme};

/// Design px; [`ITEM_W`] is the least row width.
const ITEM_PX: u32 = 16;
const ITEM_H: i32 = 34;
const ITEM_GAP: i32 = 4;
const ITEM_W: i32 = 240;
const ITEM_PAD: i32 = 24;

/// For an item the machine cannot do.
const GREYED_INK: Color = Color::rgb(0xA8, 0xB4, 0xC4);

pub fn layout(m: &Security, theme: &Theme, text: &TextRenderer, output: Rect) -> SecurityLayout {
    let u = theme.text;
    let cx = output.x + output.width / 2;
    let centred = |w: i32, y: i32, h: i32| Rect::new(cx - w / 2, y, w, h);
    let item_px = u.px(ITEM_PX);
    let items = m.items();
    let widest = (items.iter())
        .map(|i| text.measure(&plain(&i.label()), false, item_px))
        .max()
        .unwrap_or(0);
    let item_w = (widest + 2 * u.len(ITEM_PAD)).max(u.len(ITEM_W));
    let cancel = plain(&crate::security::text::cancel());
    let button_w =
        (text.measure(&cancel, false, ui_px(theme)) + 2 * BUTTON_PAD).max(u.len(BUTTON_MIN_W));
    let (item_h, gap, button_h) = (u.len(ITEM_H), u.len(ITEM_GAP), u.len(BUTTON_H));
    let n = items.len() as i32;
    let h = n * item_h + (n - 1) * gap + u.len(SWITCH_GAP) + button_h;
    let top = output.y + (output.height - h) / 2 - LIFT;
    let mut parts: Vec<(Part, Rect)> = (items.iter().enumerate())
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
        POWER_W,
        POWER_H,
    );
    let arrow = Rect::new(power.right(), power.y, MENU_W, POWER_H);
    parts.extend([(Part::Power, power), (Part::PowerMenu, arrow)]);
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

pub fn in_contrast(theme: &Theme) -> bool {
    is_high_contrast(&theme.colors)
}

/// `c` covers `l.output` at scale `s` and starts clear: the host lays it over the wallpaper. Under
/// a High Contrast scheme this fills it and leaves Cancel out.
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
    let contrast = in_contrast(theme).then_some(&theme.colors);
    if let Some(cs) = contrast {
        c.fill_rect(c.bounds(), cs.background);
    }
    for &(part, r) in &l.parts {
        let f = face(m, part);
        match (part, contrast) {
            (Part::Item(i), Some(cs)) => {
                let ink = ink_of(cs, m.live(part), f);
                let label = i.label();
                contrast_item(
                    c,
                    text,
                    at(r),
                    (&label, m.underlined),
                    (item_px, s),
                    ink,
                    cs,
                );
            }
            (Part::Item(i), None) => {
                if f != Face::Rest {
                    lit_cell(c, at(r), f, s);
                }
                let ink = if m.live(part) { INK } else { GREYED_INK };
                let ink = Ink::haloed(ink);
                keyed_label(c, text, at(r), &i.label(), m.underlined, item_px, ink, s);
            }
            (Part::Cancel, Some(_)) | (Part::PowerMenu, _) => {}
            (Part::Cancel, None) => {
                glass_box(c, at(r), BUTTON_R, f, s);
                let ink = Ink::haloed(INK);
                label(c, text, at(r), &plain(&m.name_of(part)), ui, ink, s);
            }
            (Part::Power, _) => {
                let arrow = face(m, Part::PowerMenu);
                let whole = l.rect(Part::PowerMenu).map_or(r, |a| r.union(&a));
                match contrast {
                    Some(cs) => contrast_power_button(c, at(whole), (f, arrow), cs, s),
                    None => power_button(c, at(whole), f, arrow, s),
                }
            }
        }
    }
    let u = theme.text;
    let mark_h = u.len(MARK);
    let mark = Rect::new(o.x, o.bottom() - EDGE - mark_h, o.width, mark_h);
    let flat = contrast.map(|cs| cs.window_text);
    wordmark(c, text, at(mark), u.px(MARK_PX) * s as u32, flat, s);
}

fn ink_of(cs: &ColorScheme, live: bool, f: Face) -> Option<Color> {
    match (live, f) {
        (false, _) => Some(cs.gray_text),
        (true, Face::Rest) => Some(cs.window_text),
        (true, _) => None,
    }
}

/// `ink` None draws the highlight bar.
fn contrast_item(
    c: &mut Canvas,
    text: &TextRenderer,
    r: Rect,
    (label, keys): (&str, bool),
    (px, s): (u32, i32),
    ink: Option<Color>,
    cs: &ColorScheme,
) {
    let ink = ink.unwrap_or_else(|| {
        c.fill_rect(r, cs.hilight);
        cs.hilight_text
    });
    if keys {
        let (with, marked) = crate::logon::fitted_label(text, label, r.width, px);
        with.draw_marked(c, r, &marked, false, ink, Align::Center, px, s);
        return;
    }
    let words = plain(label);
    let shown = text.ellipsize(&words, r.width, false, px);
    text.pinned(shown.lang)
        .draw(c, r, &shown.text, false, ink, Align::Center, px);
}
