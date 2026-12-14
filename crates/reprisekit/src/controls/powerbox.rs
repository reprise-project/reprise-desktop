//! The Turn Off Computer and Log Off panels as a Classic box: the picture at the top left, a drop
//! list of what the panel offers under its question with the picked choice's description below,
//! the Install updates check box while an update is prepared, and Restart Into..., OK, Cancel and
//! Help along the foot. [`Fields`] is the model, read off a [`Panel`]; [`form`] lays it out over
//! [`client`]'s size as a [`Form`]; [`answer`] reads a form event as the answer.

use crate::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use crate::controls::combo::COMBO_H;
use crate::controls::form::{self, Event, Form, Item};
use crate::look::Paint;
use crate::powerpanel::{Choice, Panel, Part, restart_into_label, updates_label};
use crate::raster::{Canvas, Rect};
use crate::text::{TextRenderer, split_mnemonic};
use crate::theme::TextUnits;

pub const ICON: &str = "icon";
pub const PROMPT: &str = "prompt";
pub const CHOICE: &str = "choice";
pub const TIP: &str = "tip";
pub const UPDATES: &str = "updates";
pub const RESTART_INTO: &str = "restart-into";
pub const OK: &str = "ok";
pub const CANCEL: &str = "cancel";
pub const HELP: &str = "help";

/// The box's model.
#[derive(Clone, Debug, PartialEq)]
pub struct Fields {
    /// Asks what to do with the session rather than the computer.
    pub log_off: bool,
    /// The drop list's rows, in the panel's order.
    pub choices: Vec<Choice>,
    pub selected: usize,
    /// The Install updates check box and whether it is checked; None while it does not show.
    pub updates: Option<bool>,
    /// Restart Into... and whether it is live; None while it does not show.
    pub restart_into: Option<bool>,
    /// The 32 px picture at the top left; `None` leaves the slot to the host.
    pub icon: Option<Canvas>,
}

impl Fields {
    /// What `p` offers: each live big button, with Hibernate after Stand By when Shift turns one
    /// into the other, the focused one picked (the middle one while the focus is elsewhere).
    pub fn of(p: &Panel) -> Fields {
        let mut choices = Vec::new();
        for b in &p.bigs {
            if b.enabled {
                choices.push(b.choice);
            }
            choices.extend(b.shifted);
        }
        let focused = match p.focus {
            Part::Big(i) => p.bigs.get(i).map(|b| b.choice),
            _ => None,
        };
        let middle = p.bigs.get(1).map(|b| b.choice);
        let selected = [focused, middle]
            .into_iter()
            .flatten()
            .find_map(|c| choices.iter().position(|&x| x == c))
            .unwrap_or(0);
        Fields {
            log_off: p.bigs.iter().any(|b| b.choice == Choice::LogOff),
            choices,
            selected,
            updates: p.updates.map(|b| b.checked),
            restart_into: p.restart_into.then(|| p.live(Part::RestartInto)),
            icon: None,
        }
    }

    pub fn title(&self) -> String {
        match self.log_off {
            true => tr!("powerpanel-title-log-off"),
            false => tr!("powerbox-title-turn-off"),
        }
    }

    fn prompt(&self) -> String {
        match self.log_off {
            true => tr!("powerbox-prompt-log-off"),
            false => tr!("powerbox-prompt-turn-off"),
        }
    }
}

/// What the user answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// OK, or Enter on anything but a button: the picked choice.
    Go(Choice),
    Cancel,
    RestartInto,
}

/// The answer a form event stands for, the drop list's rows being `choices`. Help answers
/// nothing.
pub fn answer(form: &Form, choices: &[Choice], ev: &Event) -> Option<Answer> {
    let picked = || {
        let i = form.combo_selected(CHOICE)?;
        choices.get(i).copied().map(Answer::Go)
    };
    match ev {
        Event::Pressed(OK) | Event::Default => picked(),
        Event::Pressed(CANCEL) | Event::Cancel => Some(Answer::Cancel),
        Event::Pressed(RESTART_INTO) => Some(Answer::RestartInto),
        _ => None,
    }
}

/// The description under the drop list follows the picked row of `choices`, and Restart Into...
/// greys while Install updates is checked. True when either changed.
pub fn sync(form: &mut Form, choices: &[Choice]) -> bool {
    let picked = form.combo_selected(CHOICE).and_then(|i| choices.get(i));
    let tip = picked.map(|c| c.tip()).unwrap_or_default();
    let mut changed = false;
    if let Some(form::Control::Lines(lines)) = form.item(TIP).map(|i| &i.control)
        && lines.as_slice() != [tip.as_str()]
    {
        form.set_lines(TIP, &[tip]);
        changed = true;
    }
    let live = !form.checked(UPDATES).unwrap_or(false);
    if let Some(form::Control::Button { enabled, .. }) = form.item(RESTART_INTO).map(|i| &i.control)
        && *enabled != live
    {
        form.set_enabled(RESTART_INTO, live);
        changed = true;
    }
    changed
}

const W: i32 = 360;
const ICON_PX: i32 = 32;
const ICON_XY: (i32, i32) = (14, 14);
const TEXT_X: i32 = 62;
const PROMPT_Y: i32 = 16;
const COMBO_Y: i32 = PROMPT_Y + LINE_H + 4;
const TIP_Y: i32 = COMBO_Y + COMBO_H + 8;
const MARGIN: i32 = 11;
const GAP: i32 = 8;
const BUTTON_GAP_Y: i32 = 14;
const RESTART_INTO_W: i32 = 90;

struct Plan {
    tip_rows: i32,
    check_y: i32,
    button_y: i32,
}

/// The box at 100% for text set at `px`, which grows by `u`: the description keeps room for the
/// longest of its choices', wrapped at the width its column grows to as an output at `scale`
/// draws it.
fn plan(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits, scale: i32) -> Plan {
    let s = scale.max(1);
    let col = u.len(W - TEXT_X - MARGIN) * s;
    let tip_rows = (f.choices.iter())
        .map(|c| crate::text::wrap(text, &c.tip(), col, px * s as u32).len() as i32)
        .max()
        .unwrap_or(0)
        .max(1);
    let check_y = TIP_Y + tip_rows * LINE_H + GAP;
    let below = match f.updates {
        Some(_) => check_y + LINE_H,
        None => check_y - GAP,
    };
    let button_y = below.max(ICON_XY.1 + ICON_PX) + BUTTON_GAP_Y;
    Plan {
        tip_rows,
        check_y,
        button_y,
    }
}

/// The client size the box needs on an output at `scale`.
pub fn client(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits, scale: i32) -> (i32, i32) {
    (W, plan(f, text, px, u, scale).button_y + BUTTON_H + MARGIN)
}

/// Lay the box out over [`client`]'s size: the drop list has the focus and OK is the default.
pub fn form(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits, scale: i32) -> Form {
    let p = plan(f, text, px, u, scale);
    let col = W - TEXT_X - MARGIN;
    let rows: Vec<String> = (f.choices.iter())
        .map(|c| split_mnemonic(&c.label()).0)
        .collect();
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    let icon = Rect::new(ICON_XY.0, ICON_XY.1, ICON_PX, ICON_PX);
    let prompt = f.prompt();
    let mut items = vec![
        Item::picture(ICON, icon, f.icon.clone()),
        Item::label_at(PROMPT, TEXT_X, PROMPT_Y, col, &prompt),
        Item::combo(CHOICE, TEXT_X, COMBO_Y, col, &rows, rows.len().max(1))
            .named(split_mnemonic(&prompt).0),
        Item::lines(TIP, Rect::new(TEXT_X, TIP_Y, col, p.tip_rows * LINE_H), &[]),
    ];
    if let Some(checked) = f.updates {
        items.push(Item::check(UPDATES, TEXT_X, p.check_y, &updates_label()).checked(checked));
    }
    if let Some(live) = f.restart_into {
        let r = Rect::new(MARGIN, p.button_y, RESTART_INTO_W, BUTTON_H);
        items.push(Item::button(
            RESTART_INTO,
            r,
            &restart_into_label(),
            live,
            false,
        ));
    }
    let buttons = [
        (OK, tr!("ok"), true),
        (CANCEL, tr!("cancel"), false),
        (HELP, tr!("powerbox-help"), false),
    ];
    let left = W - MARGIN - 3 * BUTTON_W - 2 * BUTTON_GAP;
    for (i, (id, label, default)) in buttons.into_iter().enumerate() {
        let x = left + i as i32 * (BUTTON_W + BUTTON_GAP);
        let r = Rect::new(x, p.button_y, BUTTON_W, BUTTON_H);
        items.push(Item::button(id, r, &label, true, default));
    }
    let mut form = Form::new(items);
    form.set_combo(CHOICE, f.selected.min(f.choices.len().saturating_sub(1)));
    sync(&mut form, &f.choices);
    form.focus_id(CHOICE);
    form
}

pub fn draw(c: &mut Canvas, text: &TextRenderer, p: &Paint, form: &Form, px: u32) {
    c.fill_rect(c.bounds(), p.cs.button_face);
    form::draw(c, text, p, form, true, px);
}

#[cfg(test)]
mod tests;
