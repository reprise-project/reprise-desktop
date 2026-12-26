use std::cell::Cell;

use crate::access::accesskit;
use crate::art::clockface;
use crate::classic::widgets::{Arrow, Axis, CheckState, LINE_H};
use crate::controls::calendar::{self, Calendar};
use crate::controls::colorbutton::ColorButton;
use crate::controls::combo::{self, Combo};
use crate::controls::iconlist;
use crate::controls::listbox::{self, ListBox};
use crate::controls::metrics::ControlMetrics;
use crate::controls::multiedit;
use crate::controls::timefield::TimeField;
use crate::controls::treeview::{self, TreeView};
use crate::controls::updown::{self, UpDown};
use crate::look::classic_paint;
use crate::look::{Look, Paint};
use crate::pins::text as tr;
use crate::pointer::{Interaction, Shape, WHEEL_ROWS};
use crate::raster::{Canvas, Rect};
use crate::text::{Align, DialogFont, TextRenderer};
use crate::textedit::{EditKey, TextEdit};
use crate::theme::{Color, FontConfig, TextUnits, Theme};
use crate::trackbar::{self, TrackBar};
use accesskit::Role;

use super::draw::{ellipsized, left_out};
use super::layout::{icon_list_layout, note_lines};
use super::tip::TIP_TICKS;
use super::*;

mod clip;
mod complete;
mod consent;
mod controls;
mod fields;
mod focus;
mod growth;
mod layout;
mod looks;
mod memo;
mod pointer;
mod popups;
mod shown;
mod tips;

fn radio_form() -> Form {
    Form::new(vec![
        Item::radio("up", 10, 10, "&Up", "dir"),
        Item::radio("down", 10, 32, "&Down", "dir").checked(true),
        Item::radio("all", 10, 60, "&All", "range").checked(true),
        Item::button("ok", Rect::new(10, 90, 75, 23), "OK", true, true),
    ])
}

const PX: u32 = 11;

fn edit_form() -> Form {
    Form::new(vec![
        Item::label("lbl", Rect::new(10, 10, 60, 13), "Fi&nd what:"),
        Item::edit("find", Rect::new(80, 10, 100, 20), "", true),
        Item::button("ok", Rect::new(10, 40, 75, 23), "OK", true, true),
    ])
}

fn form() -> Form {
    Form::new(vec![
        Item::label("lbl", Rect::new(10, 10, 60, 13), "&Theme:"),
        Item::new(
            "combo",
            Rect::new(10, 30, 150, 21),
            Control::Combo(Combo::new(&["Alpha", "Beta", "Gamma"], 0, 8)),
        ),
        Item::check("check", 10, 60, "&Password protect"),
        Item::new("spin", Rect::new(10, 80, 50, 20), Control::UpDown(UpDown::new(10, 1, 99))),
        Item::button("ok", Rect::new(10, 110, 75, 23), "OK", true, true),
        Item::button("cancel", Rect::new(90, 110, 75, 23), "Cancel", true, false),
    ])
}

fn spin(f: &Form) -> &UpDown {
    f.spin("spin").unwrap()
}

/// `w` by `h` logical px, in the default font at `p`'s scale and text size.
fn shot(f: &Form, p: &Paint, (w, h): (i32, i32), cues: bool) -> Canvas {
    let mut c = Canvas::new((w * p.s) as u32, (h * p.s) as u32).filled(p.cs.button_face);
    draw(&mut c, &tr(), p, f, cues, (p.text.len(PX as i32) * p.s) as u32);
    c
}

/// The draw also tells the form whether that look lights parts under the pointer.
fn drawn(f: &Form, theme: &Theme) -> Canvas {
    shot(f, &theme.paint(), (200, 200), false)
}

fn at(f: &Form, x: i32, y: i32) -> Option<Hit> {
    f.hit(x, y, &tr(), PX)
}

fn blue() -> Theme {
    crate::interfaces::theme_for(crate::interface::Interface::Blue)
}

/// As a host swapping a control does, leaving the focus.
fn grey_in_place(f: &mut Form, id: &str) {
    if let Some(Control::Button { enabled, .. }) = f.control_mut(id) {
        *enabled = false;
    }
}
