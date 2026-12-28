use std::cell::Cell;

use crate::classic::widgets::{BUTTON_H, BUTTON_W, LINE_H};
use crate::controls::combo::{self, Combo};
use crate::controls::metrics::ControlMetrics;
use crate::look::widgets::CalcKey;
use crate::raster::{Canvas, Rect};
use crate::text::Align;
use crate::textedit::TextEdit;
use crate::theme::{Color, small_print};

use super::{CHECK, Control, Memo, RADIO_ROW};

#[derive(Clone, Debug, PartialEq)]
pub enum Screen {
    Black,
    Color(Color),
    Picture(Canvas),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: &'static str,
    /// As the host laid it out; [`Item::placed`] is where it draws.
    pub rect: Rect,
    pub control: Control,
    pub indent: Indent,
    /// A reader's name for a control no drawn label names, or one whose label needs more context.
    pub name: Option<String>,
    /// See [`Item::grows`].
    pub grows: bool,
    /// See [`Item::on_window`].
    pub on_window: bool,
    /// See [`Item::live`].
    pub live: bool,
    /// See [`super::Form::tell_anew`].
    pub told: u32,
    /// See [`Item::calc_key`].
    pub calc_key: Option<CalcKey>,
    /// Drawn as the look's round Back button, its label only its name. Alt+Left and Backspace
    /// outside an edit field press it, and a scrolling form leaves it in place.
    pub nav_back: bool,
    /// See [`Item::shielded`].
    pub shield: bool,
    /// See [`Item::valued_by`].
    pub value: Option<&'static str>,
    /// See [`Item::tip`].
    pub tip: Option<String>,
    /// See [`Item::keeps`].
    pub keep: usize,
    /// See [`Item::tops`].
    pub tops: Option<Vec<i32>>,
    /// See [`Item::short`].
    pub short: Option<String>,
    /// See [`Item::shrinks`].
    pub shrinks: bool,
    /// See [`Item::least_height`].
    pub least_h: i32,
    /// See [`Item::steers`].
    pub steers: Option<&'static str>,
    /// See [`Item::belongs_to`].
    pub of: Option<&'static str>,
    /// See [`Item::small_print`].
    pub small: bool,
}

/// `UnderCheck` starts under a check box's label; `Px(n)` is `n` px right of the rect's left edge
/// at any text size, as text beside a picture that keeps its size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Indent {
    #[default]
    None,
    UnderCheck,
    Px(i32),
}

impl Control {
    /// None for a control with no greyed state, and for a note, which greys as another variant.
    pub(super) fn enabled_mut(&mut self) -> Option<&mut bool> {
        Some(match self {
            Control::Label { enabled, .. }
            | Control::Check { enabled, .. }
            | Control::Radio { enabled, .. }
            | Control::Edit { enabled, .. }
            | Control::Button { enabled, .. }
            | Control::Link { enabled, .. }
            | Control::Group { enabled, .. } => enabled,
            Control::Combo(c) => &mut c.enabled,
            Control::UpDown(u) => &mut u.enabled,
            Control::Color(b) => &mut b.enabled,
            Control::TrackBar(t) => &mut t.enabled,
            Control::Calendar(cal) => &mut cal.enabled,
            Control::Time(tf) => &mut tf.enabled,
            Control::HotKey(h) => &mut h.enabled,
            Control::Memo(m) => &mut m.enabled,
            Control::Arrange(a) => &mut a.enabled,
            Control::ListBox { list, .. } => &mut list.enabled,
            _ => return None,
        })
    }
}

impl Item {
    pub fn new(id: &'static str, rect: Rect, control: Control) -> Item {
        Item {
            id,
            rect,
            control,
            indent: Indent::None,
            name: None,
            grows: false,
            on_window: false,
            live: false,
            told: 0,
            calc_key: None,
            nav_back: false,
            shield: false,
            value: None,
            tip: None,
            keep: 0,
            tops: None,
            short: None,
            shrinks: false,
            least_h: 0,
            steers: None,
            of: None,
            small: false,
        }
    }

    /// This edit's Up, Down, Page Up and Page Down step list `list`, which reports `Changed`, while
    /// the edit keeps the keyboard.
    pub fn steers(self, list: &'static str) -> Item {
        Item { steers: Some(list), ..self }
    }

    /// A label or unit of the field `id`: [`super::Form::set_enabled`] greys it with that field.
    pub fn belongs_to(self, id: &'static str) -> Item {
        Item { of: Some(id), ..self }
    }

    /// Drawn in place of the note's text when that wraps to more rows than its rect holds. A reader
    /// hears the note's own text.
    pub fn short(self, short: Option<String>) -> Item {
        Item { short, ..self }
    }

    /// For a note sized for its longest text: in a form with a [`View`](super::View) it takes only
    /// the rows it draws.
    pub fn shrinks(self) -> Item {
        Item { shrinks: true, ..self }
    }

    /// At least `h` px tall at 100% in a form with a [`View`](super::View), moving the items under
    /// it down. A host-drawn list keeps its rows so on a short page.
    pub fn least_height(self, h: i32) -> Item {
        Item { least_h: h, ..self }
    }

    /// On a label its host cut short, `whole` is tipped and read out. On a check box or a
    /// button it says why that is greyed. Other controls ignore it.
    pub fn tip(self, whole: impl Into<String>) -> Item {
        Item { tip: Some(whole.into()), ..self }
    }

    /// A label without an access key whose last `n` bytes stay whole when it is cut to fit: its
    /// "..." goes before them.
    pub fn keeps(self, n: usize) -> Item {
        Item { keep: n, ..self }
    }

    /// A label set smaller than the form's text, in a row as tall.
    pub(crate) fn small_print(self) -> Item {
        Item { small: true, ..self }
    }

    /// The size its label draws at in a form at `px`.
    pub(super) fn label_px(&self, px: u32) -> u32 {
        if self.small { small_print(px) } else { px }
    }

    pub fn named(self, name: impl Into<String>) -> Item {
        Item { name: Some(name.into()), ..self }
    }

    /// A picture or icon list that grows with the text: its host hands it canvases at the grown
    /// size.
    pub fn grows(self) -> Item {
        Item { grows: true, ..self }
    }

    /// Fills a framed picture with the window colour under its bitmap, or draws a label in the
    /// window text colour.
    pub fn on_window(self) -> Item {
        Item { on_window: true, ..self }
    }

    /// A push button or link with the administrator shield before its label.
    pub fn shielded(self) -> Item {
        Item { shield: true, ..self }
    }

    /// A push button drawn as a calculator key of `key`'s tint.
    pub fn calc_key(self, key: CalcKey) -> Item {
        Item { calc_key: Some(key), ..self }
    }

    /// A reader hears label `label`'s text ("55%") as this control's value.
    pub fn valued_by(self, label: &'static str) -> Item {
        Item { value: Some(label), ..self }
    }

    /// A status or error line, read out each time its text changes.
    pub fn live(self) -> Item {
        Item { live: true, ..self }
    }

    pub fn under_check(self) -> Item {
        Item { indent: Indent::UnderCheck, ..self }
    }

    pub fn indent_px(self, n: i32) -> Item {
        Item { indent: Indent::Px(n), ..self }
    }

    /// Where the item draws and takes the pointer.
    pub fn placed(&self, cm: &ControlMetrics) -> Rect {
        let (dx, dy, dw) = match self.indent {
            Indent::None => (0, 0, 0),
            Indent::UnderCheck => (cm.check_label, 0, 0),
            Indent::Px(n) => (n, 0, -n),
        };
        Rect { x: self.rect.x + dx, y: self.rect.y + dy, width: self.rect.width + dw, ..self.rect }
    }

    pub fn label(id: &'static str, rect: Rect, text: &str) -> Item {
        Item::aligned(id, rect, text, Align::Left)
    }

    pub fn label_at(id: &'static str, x: i32, y: i32, w: i32, text: &str) -> Item {
        Item::label(id, Rect::new(x, y, w, LINE_H), text)
    }

    /// The label shows as written: an `&` in it is no access key.
    pub fn link_at(id: &'static str, x: i32, y: i32, w: i32, label: &str) -> Item {
        let link = Control::Link { label: label.into(), enabled: true, task: false };
        Item::new(id, Rect::new(x, y, w, LINE_H), link)
    }

    /// For a page's side pane ([`crate::look::widgets::page::draw_pane`]).
    pub fn task_at(id: &'static str, x: i32, y: i32, w: i32, label: &str) -> Item {
        let link = Control::Link { label: label.into(), enabled: true, task: true };
        Item::new(id, Rect::new(x, y, w, LINE_H), link)
    }

    pub fn value_at(id: &'static str, x: i32, y: i32, w: i32, text: &str) -> Item {
        Item::aligned(id, Rect::new(x, y, w, LINE_H), text, Align::Right)
    }

    pub fn aligned(id: &'static str, rect: Rect, text: &str, align: Align) -> Item {
        Item::new(id, rect, Control::Label { text: text.into(), enabled: true, align })
    }

    pub fn lines(id: &'static str, rect: Rect, text: &[&str]) -> Item {
        Item::new(id, rect, Control::Lines(text.iter().map(|s| s.to_string()).collect()))
    }

    /// Line `k` sits `tops[k]` px under the rect's top at 100%. The lines are not rewrapped.
    pub fn tops(self, tops: Vec<i32>) -> Item {
        Item { tops: Some(tops), ..self }
    }

    pub fn lines_at(id: &'static str, x: i32, y: i32, w: i32, text: &[&str]) -> Item {
        Item::lines(id, Rect::new(x, y, w, LINE_H * text.len() as i32), text)
    }

    pub fn group(id: &'static str, rect: Rect, title: &str) -> Item {
        Item::new(id, rect, Control::Group { title: title.into(), enabled: true })
    }

    pub fn progress(id: &'static str, rect: Rect, done: u32, of: u32) -> Item {
        Item::new(id, rect, Control::Progress { done, of, running: false })
    }

    /// Marks a progress bar's work as under way.
    pub fn running(mut self) -> Item {
        if let Control::Progress { running, .. } = &mut self.control {
            *running = true;
        }
        self
    }

    pub fn rule(id: &'static str, rect: Rect) -> Item {
        Item::new(id, rect, Control::Rule)
    }

    /// A bitmap with no frame; `None` draws the magenta placeholder.
    pub fn picture(id: &'static str, rect: Rect, canvas: Option<Canvas>) -> Item {
        let control = Control::Picture { canvas, frame: 0, sharp: None };
        Item::new(id, rect, control)
    }

    /// `sharp` is the drawing at twice the size, for scale 2.
    pub fn sharp_picture(id: &'static str, rect: Rect, canvas: Canvas, sharp: Canvas) -> Item {
        let control = Control::Picture { canvas: Some(canvas), frame: 0, sharp: Some(sharp) };
        Item::new(id, rect, control)
    }

    /// `used` is from 0 to 1.
    pub fn pie(id: &'static str, x: i32, y: i32, used: f64) -> Item {
        let rect = Rect::new(x, y, crate::pieart::PIE_W, crate::pieart::PIE_H);
        Item::new(id, rect, Control::Pie { used })
    }

    pub fn pie_key(id: &'static str, x: i32, y: i32, slice: crate::pieart::Slice) -> Item {
        let rect = Rect::new(x, y, crate::pieart::KEY, crate::pieart::KEY);
        Item::new(id, rect, Control::PieKey(slice))
    }

    pub fn button(id: &'static str, rect: Rect, text: &str, enabled: bool, default: bool) -> Item {
        Item::new(id, rect, Control::Button { label: text.into(), enabled, default })
    }

    /// Of the standard size.
    pub fn push_button(id: &'static str, x: i32, y: i32, text: &str) -> Item {
        Item::button_at(id, x, y, BUTTON_W, text, true)
    }

    /// Never the default button: the dialog around it owns that.
    pub fn button_at(id: &'static str, x: i32, y: i32, w: i32, text: &str, enabled: bool) -> Item {
        let rect = Rect::new(x, y, w, BUTTON_H);
        Item::button(id, rect, text, enabled, false)
    }

    /// A `\n` in `text` breaks the label.
    pub fn check(id: &'static str, x: i32, y: i32, text: &str) -> Item {
        Item::new(
            id,
            Rect::new(x, y, CHECK, CHECK),
            Control::Check { label: text.into(), checked: false, enabled: true, mixed: None },
        )
    }

    pub fn radio(id: &'static str, x: i32, y: i32, text: &str, group: &'static str) -> Item {
        Item::new(
            id,
            Rect::new(x, y, RADIO_ROW, RADIO_ROW),
            Control::Radio { label: text.into(), group, checked: false, enabled: true },
        )
    }

    pub fn combo(id: &'static str, x: i32, y: i32, w: i32, items: &[&str], rows: usize) -> Item {
        Item::new(
            id,
            Rect::new(x, y, w, combo::COMBO_H),
            Control::Combo(Combo::new(items, 0, rows)),
        )
    }

    pub fn memo(id: &'static str, rect: Rect, text: &str, enabled: bool) -> Item {
        Item::new(id, rect, Control::Memo(Box::new(Memo::new(text, enabled))))
    }

    pub fn edit(id: &'static str, rect: Rect, text: &str, enabled: bool) -> Item {
        Item::new(
            id,
            rect,
            Control::Edit { edit: TextEdit::new(text, false), first: Cell::new(0), enabled },
        )
    }

    pub fn secret(id: &'static str, rect: Rect) -> Item {
        let edit = TextEdit::secret();
        Item::new(id, rect, Control::Edit { edit, first: Cell::new(0), enabled: true })
    }

    /// For an edit field or memo.
    pub fn read_only(mut self) -> Item {
        match &mut self.control {
            Control::Edit { edit, .. } => edit.set_read_only(true),
            Control::Memo(m) => m.edit.set_read_only(true),
            _ => {}
        }
        self
    }

    /// See [`Memo::enter_breaks`].
    pub fn enter_breaks(mut self) -> Item {
        if let Control::Memo(m) = &mut self.control {
            m.enter_breaks = true;
        }
        self
    }

    pub fn checked(mut self, on: bool) -> Item {
        if let Control::Check { checked, .. } | Control::Radio { checked, .. } = &mut self.control {
            *checked = on;
        }
        self
    }

    /// Row `at` of a combo.
    pub fn picked(mut self, at: usize) -> Item {
        if let Control::Combo(c) = &mut self.control {
            c.selected = at;
        }
        self
    }

    /// Makes a push button the one that Enter presses.
    pub fn default(mut self) -> Item {
        if let Control::Button { default, .. } = &mut self.control {
            *default = true;
        }
        self
    }

    /// A control with no greyed state is returned unchanged.
    pub fn enabled(mut self, on: bool) -> Item {
        if let Control::Lines(l) | Control::GreyedLines(l) = &mut self.control {
            let l = std::mem::take(l);
            self.control = if on { Control::Lines(l) } else { Control::GreyedLines(l) };
        } else if let Some(enabled) = self.control.enabled_mut() {
            *enabled = on;
        }
        self
    }

    pub(super) fn focusable(&self) -> bool {
        match &self.control {
            Control::Check { enabled, .. }
            | Control::Radio { enabled, .. }
            | Control::Button { enabled, .. }
            | Control::Link { enabled, .. }
            | Control::Edit { enabled, .. } => *enabled,
            Control::Combo(c) => c.enabled,
            Control::UpDown(u) => u.enabled,
            Control::Color(b) => b.enabled,
            Control::TrackBar(t) => t.enabled,
            Control::Calendar(cal) => cal.enabled,
            Control::Time(tf) => tf.enabled,
            Control::HotKey(h) => h.enabled,
            Control::Memo(m) => m.enabled,
            Control::IconList(l) => !l.names.is_empty(),
            Control::Arrange(a) => a.enabled && !a.tiles.is_empty(),
            Control::ListBox { list, .. } => list.enabled,
            Control::Tree(_) => true,
            _ => false,
        }
    }

    pub(crate) fn mnemonic(&self) -> Option<char> {
        match &self.control {
            Control::Label { enabled, .. }
            | Control::Check { enabled, .. }
            | Control::Radio { enabled, .. }
            | Control::Button { enabled, .. }
                if *enabled =>
            {
                self.access_letter()
            }
            _ => None,
        }
    }

    /// Greyed or not.
    pub(crate) fn access_letter(&self) -> Option<char> {
        let label = match &self.control {
            Control::Label { text: l, .. }
            | Control::Check { label: l, .. }
            | Control::Radio { label: l, .. }
            | Control::Button { label: l, .. } => l,
            _ => return None,
        };
        crate::text::access_key(label)
    }
}
