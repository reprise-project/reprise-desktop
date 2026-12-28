//! What the login screen's Ease of Access button opens: a check box for High Contrast and one for
//! the screen reader.

use crate::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use crate::controls::form::{CANCEL, CHECK, Form, Item, OK};
use crate::keycap::shown_chord;

pub const HIGH_CONTRAST: &str = "high-contrast";
pub const READER: &str = "reader";
const NO_READER: &str = "no-reader";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fields {
    pub high_contrast: bool,
    /// None while no screen reader is installed.
    pub reader: Option<bool>,
}

pub fn title() -> String {
    tr!("logon-ease-of-access")
}

const W: i32 = 300;
const MARGIN: i32 = 11;
const TOP: i32 = 14;
const ROW: i32 = 22;
/// From a check box's edge to its label.
const LABEL_X: i32 = CHECK + 5;
const BUTTON_GAP_Y: i32 = 14;

/// With its client's size at 100%.
pub fn form(f: &Fields) -> (Form, (i32, i32)) {
    let contrast = tr!("easeofaccess-high-contrast", keys = shown_chord("Super+Alt+H"));
    let reader = tr!("easeofaccess-reader", keys = shown_chord("Super+Alt+S"));
    let reader_y = TOP + ROW;
    let mut items = vec![
        Item::check(HIGH_CONTRAST, MARGIN, TOP, &contrast).checked(f.high_contrast),
        Item::check(READER, MARGIN, reader_y, &reader)
            .checked(f.reader == Some(true))
            .enabled(f.reader.is_some()),
    ];
    let mut bottom = reader_y + CHECK;
    if f.reader.is_none() {
        let (x, y) = (MARGIN + LABEL_X, bottom + 4);
        items.push(Item::label_at(NO_READER, x, y, W - MARGIN - x, &tr!("easeofaccess-no-reader")));
        bottom = y + LINE_H;
    }
    let button_y = bottom + BUTTON_GAP_Y;
    let cancel_x = W - MARGIN - BUTTON_W;
    let ok_x = cancel_x - BUTTON_GAP - BUTTON_W;
    items.push(Item::push_button(OK, ok_x, button_y, &tr!("ok")).default());
    items.push(Item::push_button(CANCEL, cancel_x, button_y, &tr!("cancel")));
    let mut form = Form::new(items);
    form.focus_id(HIGH_CONTRAST);
    (form, (W, button_y + BUTTON_H + MARGIN))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_pins_in_every_look_at_scale_1_and_2() {
        let states = [
            ("both off", Fields { high_contrast: false, reader: Some(false) }),
            ("both on", Fields { high_contrast: true, reader: Some(true) }),
            ("no reader", Fields { high_contrast: false, reader: None }),
        ];
        let mut got = Vec::new();
        for (look, theme) in crate::interfaces::four_looks() {
            for (state, fields) in states {
                let (f, client) = form(&fields);
                for s in [1, 2] {
                    let hash =
                        crate::controls::fingerprints::tests::hash_form(&theme, &f, client, s);
                    got.push((format!("{look} {state} {s}"), hash));
                }
            }
        }
        crate::pins::check("controls/easeofaccess", &got);
    }
}
