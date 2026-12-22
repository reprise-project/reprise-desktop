//! The box behind New Task's Calendar...: a month and a year over the month grid, for a once
//! task's date.

use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::calendar::{self, Calendar, DateNames};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::updown::UpDown;
use reprisekit::raster::Rect;
use reprisekit::tr;

/// (year, month, day).
pub type Date = (i32, u32, u32);

const X: i32 = 12;
const GRID_Y: i32 = X + 21 + 8;
const BUTTON_Y: i32 = GRID_Y + calendar::H + 12;
pub const CLIENT: (i32, i32) = (calendar::W + 2 * X, BUTTON_Y + BUTTON_H + X);
const YEARS: (i32, i32) = (1970, 2099);

const MONTH: &str = "month";
const YEAR: &str = "year";
pub const GRID: &str = "grid";
const OK: &str = "ok";
const CANCEL: &str = "cancel";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Picked(Date),
    Cancel,
}

pub struct DatePick {
    pub form: Form,
}

impl DatePick {
    /// The box on `date`, with `today` marked and weeks starting on `first_weekday` (0 Sunday).
    pub fn new(
        (y, mo, d): Date,
        today: Date,
        names: &'static DateNames,
        first_weekday: u32,
    ) -> DatePick {
        let y = y.clamp(YEARS.0, YEARS.1);
        let months: Vec<&str> = names.months.iter().map(String::as_str).collect();
        let right = CLIENT.0 - X;
        let button = |id, x, label: &str, default| {
            Item::button(
                id,
                Rect::new(x, BUTTON_Y, BUTTON_W, BUTTON_H),
                label,
                true,
                default,
            )
        };
        let mut form = Form::new(vec![
            Item::combo(MONTH, X, X, 92, &months, 12).named(tr!("date-month")),
            Item::new(
                YEAR,
                Rect::new(right - 62, X, 62, 21),
                Control::UpDown(UpDown::new(y, YEARS.0, YEARS.1).with_buddy()),
            )
            .named(tr!("date-year")),
            Item::new(
                GRID,
                Rect::new(X, GRID_Y, calendar::W, calendar::H),
                Control::Calendar(Calendar {
                    names,
                    today: Some(today),
                    ..Calendar::new(y, mo, Some(d), first_weekday)
                }),
            )
            .named(tr!("date-title")),
            button(OK, right - 2 * BUTTON_W - 6, &tr!("date-ok"), true),
            button(CANCEL, right - BUTTON_W, &tr!("new-cancel"), false),
        ]);
        form.set_combo(MONTH, mo as usize - 1);
        form.focus_id(GRID);
        DatePick { form }
    }

    fn grid(&mut self) -> Option<&mut Calendar> {
        match self.form.item_mut(GRID).map(|i| &mut i.control) {
            Some(Control::Calendar(c)) => Some(c),
            _ => None,
        }
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::None => return Outcome::None,
            form::Event::Pressed(CANCEL) | form::Event::Cancel => return Outcome::Cancel,
            form::Event::Pressed(OK) | form::Event::Default => {
                let date = self.grid().and_then(|c| Some((c.year, c.month, c.day?)));
                return date.map_or(Outcome::Cancel, Outcome::Picked);
            }
            form::Event::Changed(MONTH) => {
                let month = self.form.combo_selected(MONTH).unwrap_or(0) as u32 + 1;
                if let Some(c) = self.grid() {
                    c.set_month(month);
                }
            }
            form::Event::Changed(YEAR) => {
                if let Some(Control::UpDown(u)) = self.form.item(YEAR).map(|i| &i.control) {
                    let year = u.value();
                    if let Some(c) = self.grid() {
                        c.set_year(year);
                    }
                }
            }
            _ => {}
        }
        Outcome::Redraw
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(date: Date) -> DatePick {
        DatePick::new(date, (2026, 11, 26), DateNames::english(), 1)
    }

    #[test]
    fn the_box_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            vec![("date".to_string(), at((2026, 9, 27)).form)]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn ok_gives_the_day_shown_after_a_change_of_month_year_and_day() {
        let mut b = at((2027, 1, 31));
        assert_eq!(
            b.event(form::Event::Default),
            Outcome::Picked((2027, 1, 31))
        );
        b.form.set_combo(MONTH, 1);
        assert_eq!(b.event(form::Event::Changed(MONTH)), Outcome::Redraw);
        assert_eq!(
            b.event(form::Event::Pressed(OK)),
            Outcome::Picked((2027, 2, 28)),
            "the month's last day"
        );
        if let Some(Control::UpDown(u)) = b.form.item_mut(YEAR).map(|i| &mut i.control) {
            u.set(2028);
        }
        b.event(form::Event::Changed(YEAR));
        b.grid().unwrap().pick(29);
        assert_eq!(
            b.event(form::Event::Default),
            Outcome::Picked((2028, 2, 29))
        );
        assert_eq!(b.event(form::Event::Cancel), Outcome::Cancel);
    }
}
