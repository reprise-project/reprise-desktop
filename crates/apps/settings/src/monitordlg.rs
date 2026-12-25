//! No is the default and has the focus, so Enter and Escape both go back.

use reprisekit::controls::form::{self, Form, Item};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::tr;

pub const CLIENT: (i32, i32) = (345, 110);
pub const ICON: &str = "icon";
pub const COUNTDOWN: &str = "countdown";
pub const YES: &str = "yes";
pub const NO: &str = "no";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Keep,
    Revert,
}

pub struct MonitorDialog {
    pub form: Form,
    pub left: u32,
}

pub fn countdown_text(left: u32) -> String {
    tr!("monitordlg-reverting", left = left)
}

impl MonitorDialog {
    pub fn new(seconds: u32, icon: Option<Canvas>) -> MonitorDialog {
        let items = vec![
            Item::picture(ICON, Rect::new(7, 12, 32, 32), icon),
            Item::lines(
                "text",
                Rect::new(50, 12, 288, 26),
                &[
                    &tr!("monitordlg-your-desktop-has-been-reconfigured-do"),
                    &tr!("monitordlg-these-settings"),
                ],
            ),
            Item::label_at(COUNTDOWN, 11, 76, 160, &countdown_text(seconds)),
            Item::push_button(YES, 182, 64, &reprisekit::kit_tr!("yes")),
            Item::push_button(NO, 263, 64, &reprisekit::kit_tr!("no")).default(),
        ];
        let mut form = Form::new(items);
        form.focus_id(NO);
        MonitorDialog { form, left: seconds }
    }

    pub fn set_left(&mut self, left: u32) -> bool {
        if left == self.left {
            return false;
        }
        self.left = left;
        self.form.set_text(COUNTDOWN, &countdown_text(left));
        true
    }

    pub fn event(&self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Pressed(YES) => Outcome::Keep,
            form::Event::Pressed(NO) | form::Event::Default | form::Event::Cancel => {
                Outcome::Revert
            }
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yes_keeps_and_everything_else_goes_back() {
        let d = MonitorDialog::new(15, None);
        let key = |k| {
            let mut f = d.form.clone();
            d.event(f.key(k))
        };
        assert_eq!(key(form::Key::Access('y')), Outcome::Keep);
        assert_eq!(key(form::Key::Access('n')), Outcome::Revert);
        assert_eq!(key(form::Key::Enter), Outcome::Revert, "No is the default");
        assert_eq!(key(form::Key::Escape), Outcome::Revert);
    }

    #[test]
    fn the_countdown_says_how_long_is_left() {
        let mut d = MonitorDialog::new(15, None);
        assert!(!d.set_left(15), "unchanged");
        assert!(d.set_left(14));
        match &d.form.item(COUNTDOWN).unwrap().control {
            form::Control::Label { text, .. } => assert_eq!(text, "Reverting in 14 seconds"),
            other => panic!("{other:?}"),
        }
        assert_eq!(countdown_text(1), "Reverting in 1 second");
        assert_eq!(countdown_text(0), "Reverting in 0 seconds");
    }
}
