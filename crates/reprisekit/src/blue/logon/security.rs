//! Blue's security page: the welcome screen's bands with the Reprise mark left of the middle rule
//! and the items right of it, each a tile with its mark and words, wearing the tiles' band while
//! focused or under the pointer. Turn off computer sits where the lock has it, ringed while
//! focused; Cancel, the look's push button that `interfaces::security` draws, at the bottom
//! band's right end.

use super::{
    POWER, POWER_GAP, POWER_X, Pen, SIDE_GAP, TILE_GAP, TILE_PAD, TILE_W, cached_backdrop,
    cached_band, design_px, draw_logo, draw_tile_button, draw_tile_focus, frame, lines, words_w,
};
use crate::blue::Tone;
use crate::blue::powerpanel::{self, Hue, Mark, TileState};
use crate::blue::scheme::Scheme;
use crate::logon::text as logon;
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::security::{Item, Part, Security, SecurityLayout};
use crate::text::{TextRenderer, split_mnemonic};
use crate::theme::{Color, Theme};

/// Design px: a row is a power tile with the tiles' padding round it.
const ROW_H: i32 = POWER + 2 * TILE_PAD;
/// Cancel's least size, and the room either side of a label too wide for it.
const CANCEL: (i32, i32) = (75, 23);
const CANCEL_PAD: i32 = 8;

/// Each item's tile.
fn tile_of(i: Item) -> (Hue, Mark) {
    match i {
        Item::Lock => (Hue::Amber, Mark::Padlock),
        Item::SwitchUser => (Hue::Green, Mark::Arrows),
        Item::Disconnect => (Hue::Green, Mark::Unplug),
        Item::LogOff => (Hue::Orange, Mark::Key),
        Item::Password => (Hue::Green, Mark::Key),
        Item::TaskManager => (Hue::Orange, Mark::Burst),
    }
}

pub fn layout(m: &Security, theme: &Theme, text: &TextRenderer, output: Rect) -> SecurityLayout {
    let f = frame(output);
    let u = theme.text;
    let x = f.split + SIDE_GAP;
    let w = TILE_W.min(output.right() - SIDE_GAP - x);
    let items = m.items();
    let n = items.len() as i32;
    let h = n * ROW_H + (n - 1) * TILE_GAP;
    let top = f.middle.y + (f.middle.height - h) / 2;
    let mut parts: Vec<(Part, Rect)> = (items.iter().enumerate())
        .map(|(i, &it)| {
            let y = top + i as i32 * (ROW_H + TILE_GAP);
            (Part::Item(it), Rect::new(x, y, w, ROW_H))
        })
        .collect();
    let power = Rect::new(
        output.x + POWER_X,
        f.bottom.y + (f.bottom.height - POWER) / 2,
        POWER + POWER_GAP + words_w(text, theme, &logon::turn_off()),
        POWER,
    );
    let px = theme.fonts.size_px / theme.scale.max(1) as u32;
    let ink = text.measure(
        &split_mnemonic(&crate::security::text::cancel()).0,
        false,
        px,
    );
    let cw = u.len(CANCEL.0).max(ink + u.len(2 * CANCEL_PAD));
    let ch = u.len(CANCEL.1);
    let cancel = Rect::new(
        output.right() - POWER_X - cw,
        f.bottom.y + (f.bottom.height - ch) / 2,
        cw,
        ch,
    );
    parts.extend([(Part::Power, power), (Part::Cancel, cancel)]);
    SecurityLayout {
        output,
        dialog: None,
        parts,
    }
}

fn state_of(m: &Security, part: Part) -> TileState {
    if !m.live(part) {
        return TileState::Disabled;
    }
    match m.lit {
        Some((p, Interaction::Pressed)) if p == part => TileState::Pressed,
        Some((p, Interaction::Hot)) if p == part => TileState::Hot,
        _ if m.focus == part => TileState::Focus,
        _ => TileState::Normal,
    }
}

/// The words of an item the machine cannot do: halfway from the text to the field.
fn greyed(sc: &Scheme) -> Color {
    let (a, b) = (sc.welcome_text, sc.welcome_field);
    let mid = |x: u8, y: u8| ((u16::from(x) + u16::from(y)) / 2) as u8;
    Color::rgb(mid(a.r, b.r), mid(a.g, b.g), mid(a.b, b.b))
}

/// Everything but Cancel.
pub fn draw(
    c: &mut Canvas,
    m: &Security,
    l: &SecurityLayout,
    theme: &Theme,
    text: &TextRenderer,
    s: i32,
) {
    let sc = Tone::of(&theme.look).scheme();
    let o = l.output;
    let title = powerpanel::title_renderer();
    let px = design_px(theme) * s as u32;
    let mut pen = Pen {
        s,
        u: theme.text,
        o,
        text,
        title: &title,
        px,
        name_px: px,
        ink: sc.welcome_text,
    };
    c.blit_canvas(0, 0, &cached_backdrop(sc, o.width, o.height, s, true));
    draw_logo(c, &frame(o), lines(theme.text), &pen);
    for &(part, r) in &l.parts {
        let (hue, mark, words) = match part {
            Part::Item(i) => {
                let (hue, mark) = tile_of(i);
                (hue, mark, i.label())
            }
            Part::Power => (Hue::Red, Mark::Off, logon::turn_off()),
            Part::Cancel | Part::PowerMenu => continue,
        };
        let state = state_of(m, part);
        let row = match part {
            Part::Item(_) => {
                let at = pen.at(r);
                let banded = matches!(
                    state,
                    TileState::Focus | TileState::Hot | TileState::Pressed
                );
                if banded && c.reaches(at) {
                    c.blit_over(at.x, at.y, &cached_band(sc, r.width, r.height, s));
                }
                r.inset(TILE_PAD)
            }
            _ => r,
        };
        pen.ink = match state {
            TileState::Disabled => greyed(sc),
            _ => sc.welcome_text,
        };
        draw_tile_button(c, (hue, mark, state), &words, Some(m.underlined), row, &pen);
        if part == Part::Power && state == TileState::Focus {
            draw_tile_focus(c, &split_mnemonic(&words).0, row, &pen);
        }
    }
}
