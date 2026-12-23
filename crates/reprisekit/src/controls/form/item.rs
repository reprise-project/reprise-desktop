use std::cell::Cell;

use crate::classic::widgets::LINE_H;
use crate::controls::combo::{self, Combo};
use crate::controls::metrics::ControlMetrics;
use crate::fontfallback::Lang;
use crate::look::widgets::CalcKey;
use crate::raster::{Canvas, Rect};
use crate::text::Align;
use crate::textedit::TextEdit;
use crate::theme::Color;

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
    /// Where the host laid the item out; [`Item::placed`] is where it
    /// draws and takes the pointer.
    pub rect: Rect,
    pub control: Control,
    pub indent: Indent,
    /// What a reader calls a control no drawn label names, or a check box or radio whose drawn
    /// label needs more context ([`Item::named`]).
    pub name: Option<String>,
    /// A framed picture or an icon list that grows with the text ([`Item::grows`]).
    pub grows: bool,
    /// Drawn on the window colour, not the face ([`Item::on_window`]).
    pub on_window: bool,
    /// A label a reader speaks each time its text changes ([`Item::live`]).
    pub live: bool,
    /// A push button drawn as a calculator key ([`Item::calc_key`]).
    pub calc_key: Option<CalcKey>,
    /// A push button drawn as the look's round Back button, its label only its name: Alt+Left and
    /// Backspace outside an edit field press it, and a scrolling form leaves it where it was laid.
    pub nav_back: bool,
    /// A push button or link with the administrator shield before its label, for an action that
    /// asks for an administrator ([`Item::shielded`]).
    pub shield: bool,
    /// The label whose text a reader hears as this control's value ([`Item::valued_by`]).
    pub value: Option<&'static str>,
    /// The whole text of a label its host cut short, or a check box's tip ([`Item::tip`]).
    pub tip: Option<String>,
    /// The bytes at a label's end that stay whole when it is cut ([`Item::keeps`]).
    pub keep: usize,
    /// A note's line tops at 100% from its rect's top ([`Item::tops`]).
    pub tops: Option<Vec<i32>>,
    /// The language a label's or note's CJK chars draw in ([`Item::lang`]).
    pub lang: Option<Lang>,
    /// A note's shorter wording ([`Item::short`]).
    pub short: Option<String>,
    /// A note that gives back the rows of its rect it does not draw ([`Item::shrinks`]).
    pub shrinks: bool,
    /// The height at 100% the item takes at least in a scrolled form ([`Item::least_height`]).
    pub least_h: i32,
    /// The list an edit's Up, Down, Page Up and Page Down step ([`Item::steers`]).
    pub steers: Option<&'static str>,
}

/// How an item's rect is anchored. `UnderCheck`: under a check box's label, starting
/// `check_label` right of the box. `Px(n)`: `n` px right of its rect's left edge at any text
/// size, its right edge kept, as text beside a picture that keeps its size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Indent {
    #[default]
    None,
    UnderCheck,
    Px(i32),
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
            calc_key: None,
            nav_back: false,
            shield: false,
            value: None,
            tip: None,
            keep: 0,
            tops: None,
            lang: None,
            short: None,
            shrinks: false,
            least_h: 0,
            steers: None,
        }
    }

    /// An edit whose Up, Down, Page Up and Page Down step list `list` while the edit keeps the
    /// keyboard; the form gives `Changed(list)` as the list's own keys do.
    pub fn steers(self, list: &'static str) -> Item {
        Item {
            steers: Some(list),
            ..self
        }
    }

    /// A label or note drawn from a cut of a longer text, its CJK chars in `lang`, the whole
    /// text's language ([`crate::text::Cut::lang`]); `None` takes the language its own text shows.
    pub fn lang(self, lang: Option<Lang>) -> Item {
        Item { lang, ..self }
    }

    /// A note that draws `short` in place of its own text when its text wraps to more rows than
    /// its rect holds. A reader hears its own text.
    pub fn short(self, short: Option<String>) -> Item {
        Item { short, ..self }
    }

    /// A note sized for its longest text: in a form with a [`View`](super::View) it takes only
    /// the rows it draws, none while empty ([`Form::flowed`](super::Form::flowed)).
    pub fn shrinks(self) -> Item {
        Item {
            shrinks: true,
            ..self
        }
    }

    /// An item at least `h` px tall at 100%: in a form with a [`View`](super::View) one built
    /// shorter takes `h`, moving the items under it down as a note that grows does
    /// ([`Form::flowed`](super::Form::flowed)). A host-drawn list keeps its rows so on a short page.
    pub fn least_height(self, h: i32) -> Item {
        Item { least_h: h, ..self }
    }

    /// A label whose host cut `whole` short to fit: it tips `whole` as an ellipsized label tips
    /// its text, and a reader hears `whole`. A check box tips it as why it is greyed, which a
    /// reader hears after its label. Other controls ignore it.
    pub fn tip(self, whole: impl Into<String>) -> Item {
        Item {
            tip: Some(whole.into()),
            ..self
        }
    }

    /// A label without an access key whose last `n` bytes stay whole when it is cut to fit: its
    /// "..." goes before them.
    pub fn keeps(self, n: usize) -> Item {
        Item { keep: n, ..self }
    }

    pub fn named(self, name: impl Into<String>) -> Item {
        Item {
            name: Some(name.into()),
            ..self
        }
    }

    /// A picture whose size grows with the text, its frame kept, or an icon list whose cells
    /// grow: its host hands it canvases at the grown size. Other pictures and icon lists keep
    /// their size.
    pub fn grows(self) -> Item {
        Item {
            grows: true,
            ..self
        }
    }

    /// A framed picture filled with the window colour under its bitmap, or a label in the window
    /// text colour standing on one.
    pub fn on_window(self) -> Item {
        Item {
            on_window: true,
            ..self
        }
    }

    /// A push button or link with the administrator shield before its label.
    pub fn shielded(self) -> Item {
        Item {
            shield: true,
            ..self
        }
    }

    /// A push button drawn as a calculator key of `key`'s tint.
    pub fn calc_key(self, key: CalcKey) -> Item {
        Item {
            calc_key: Some(key),
            ..self
        }
    }

    /// A slider or field whose value a reader hears as label `label` shows it ("55%").
    pub fn valued_by(self, label: &'static str) -> Item {
        Item {
            value: Some(label),
            ..self
        }
    }

    /// A label or lines carrying a status or error line, published as a polite live region.
    pub fn live(self) -> Item {
        Item { live: true, ..self }
    }

    pub fn under_check(self) -> Item {
        Item {
            indent: Indent::UnderCheck,
            ..self
        }
    }

    pub fn indent_px(self, n: i32) -> Item {
        Item {
            indent: Indent::Px(n),
            ..self
        }
    }

    /// Where the item draws and takes the pointer at the control sizes
    /// `cm`: its rect, moved by its [`Indent`].
    pub fn placed(&self, cm: &ControlMetrics) -> Rect {
        let (dx, dy, dw) = match self.indent {
            Indent::None => (0, 0, 0),
            Indent::UnderCheck => (cm.check_label, 0, 0),
            Indent::Px(n) => (n, 0, -n),
        };
        Rect {
            x: self.rect.x + dx,
            y: self.rect.y + dy,
            width: self.rect.width + dw,
            ..self.rect
        }
    }

    pub fn label(id: &'static str, rect: Rect, text: &str) -> Item {
        Item::aligned(id, rect, text, Align::Left)
    }

    pub fn label_at(id: &'static str, x: i32, y: i32, w: i32, text: &str) -> Item {
        Item::label(id, Rect::new(x, y, w, LINE_H), text)
    }

    /// A one-line link at `(x, y)`, `w` wide; its label shows as written.
    pub fn link_at(id: &'static str, x: i32, y: i32, w: i32, label: &str) -> Item {
        let link = Control::Link {
            label: label.into(),
            enabled: true,
            task: false,
        };
        Item::new(id, Rect::new(x, y, w, LINE_H), link)
    }

    /// A link to a task, for a page's side pane ([`crate::look::widgets::page::draw_pane`]).
    pub fn task_at(id: &'static str, x: i32, y: i32, w: i32, label: &str) -> Item {
        let link = Control::Link {
            label: label.into(),
            enabled: true,
            task: true,
        };
        Item::new(id, Rect::new(x, y, w, LINE_H), link)
    }

    pub fn value_at(id: &'static str, x: i32, y: i32, w: i32, text: &str) -> Item {
        Item::aligned(id, Rect::new(x, y, w, LINE_H), text, Align::Right)
    }

    pub fn aligned(id: &'static str, rect: Rect, text: &str, align: Align) -> Item {
        Item::new(
            id,
            rect,
            Control::Label {
                text: text.into(),
                enabled: true,
                align,
            },
        )
    }

    pub fn lines(id: &'static str, rect: Rect, text: &[&str]) -> Item {
        Item::new(
            id,
            rect,
            Control::Lines(text.iter().map(|s| s.to_string()).collect()),
        )
    }

    /// A note whose line `k` sits `tops[k]` px under its rect's top at 100%, each line's rect
    /// growing from the client's corner as any rect does. Its lines are not rewrapped.
    pub fn tops(self, tops: Vec<i32>) -> Item {
        Item {
            tops: Some(tops),
            ..self
        }
    }

    pub fn lines_at(id: &'static str, x: i32, y: i32, w: i32, text: &[&str]) -> Item {
        Item::lines(id, Rect::new(x, y, w, LINE_H * text.len() as i32), text)
    }

    pub fn group(id: &'static str, rect: Rect, title: &str) -> Item {
        Item::new(
            id,
            rect,
            Control::Group {
                title: title.into(),
                enabled: true,
            },
        )
    }

    pub fn group_title(id: &'static str, x: i32, y: i32, w: i32, title: &str) -> Item {
        Item::new(
            id,
            Rect::new(x, y, w, LINE_H),
            Control::GroupTitle(title.into()),
        )
    }

    pub fn progress(id: &'static str, rect: Rect, done: u32, of: u32) -> Item {
        Item::new(
            id,
            rect,
            Control::Progress {
                done,
                of,
                running: false,
            },
        )
    }

    /// A progress bar whose work is under way; other controls are returned unchanged.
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
        let control = Control::Picture {
            canvas,
            frame: 0,
            sharp: None,
        };
        Item::new(id, rect, control)
    }

    /// [`Item::picture`] with its drawing at twice the size for scale 2 ([`Control::Picture`]).
    pub fn sharp_picture(id: &'static str, rect: Rect, canvas: Canvas, sharp: Canvas) -> Item {
        let control = Control::Picture {
            canvas: Some(canvas),
            frame: 0,
            sharp: Some(sharp),
        };
        Item::new(id, rect, control)
    }

    /// A capacity pie at `(x, y)` with `used` (0 to 1) of it taken.
    pub fn pie(id: &'static str, x: i32, y: i32, used: f64) -> Item {
        let rect = Rect::new(x, y, crate::pieart::PIE_W, crate::pieart::PIE_H);
        Item::new(id, rect, Control::Pie { used })
    }

    /// The key square for `slice` of a capacity pie at `(x, y)`.
    pub fn pie_key(id: &'static str, x: i32, y: i32, slice: crate::pieart::Slice) -> Item {
        let rect = Rect::new(x, y, crate::pieart::KEY, crate::pieart::KEY);
        Item::new(id, rect, Control::PieKey(slice))
    }

    pub fn button(id: &'static str, rect: Rect, text: &str, enabled: bool, default: bool) -> Item {
        Item::new(
            id,
            rect,
            Control::Button {
                label: text.into(),
                enabled,
                default,
            },
        )
    }

    /// A push button at `(x, y)`, `w` wide and `BUTTON_H` tall, never the
    /// default one: the dialog around it owns that.
    pub fn button_at(id: &'static str, x: i32, y: i32, w: i32, text: &str, enabled: bool) -> Item {
        let rect = Rect::new(x, y, w, crate::classic::widgets::BUTTON_H);
        Item::button(id, rect, text, enabled, false)
    }

    /// A check box at `(x, y)`; a `\n` in `text` breaks its label onto the next line.
    pub fn check(id: &'static str, x: i32, y: i32, text: &str) -> Item {
        Item::new(
            id,
            Rect::new(x, y, CHECK, CHECK),
            Control::Check {
                label: text.into(),
                checked: false,
                enabled: true,
                mixed: None,
            },
        )
    }

    pub fn radio(id: &'static str, x: i32, y: i32, text: &str, group: &'static str) -> Item {
        Item::new(
            id,
            Rect::new(x, y, RADIO_ROW, RADIO_ROW),
            Control::Radio {
                label: text.into(),
                group,
                checked: false,
                enabled: true,
            },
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
            Control::Edit {
                edit: TextEdit::new(text, false),
                first: Cell::new(0),
                enabled,
            },
        )
    }

    /// An edit field or memo that refuses edits ([`TextEdit::set_read_only`],
    /// [`MultiEdit::set_read_only`](crate::controls::multiedit::MultiEdit::set_read_only)); other
    /// controls are returned unchanged.
    pub fn read_only(mut self) -> Item {
        match &mut self.control {
            Control::Edit { edit, .. } => edit.set_read_only(true),
            Control::Memo(m) => m.edit.set_read_only(true),
            _ => {}
        }
        self
    }

    /// A memo whose Enter breaks the line ([`Memo::enter_breaks`]); other controls are
    /// returned unchanged.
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

    /// The item live or greyed; a control with no greyed state of its own
    /// here is returned unchanged.
    pub fn enabled(mut self, on: bool) -> Item {
        match &mut self.control {
            Control::Label { enabled, .. }
            | Control::Check { enabled, .. }
            | Control::Radio { enabled, .. }
            | Control::Edit { enabled, .. }
            | Control::Button { enabled, .. }
            | Control::Link { enabled, .. }
            | Control::Group { enabled, .. } => *enabled = on,
            Control::HotKey(h) => h.enabled = on,
            Control::Memo(m) => m.enabled = on,
            Control::Arrange(a) => a.enabled = on,
            Control::ListBox { list, .. } => list.enabled = on,
            Control::Lines(l) | Control::GreyedLines(l) => {
                let l = std::mem::take(l);
                self.control = if on {
                    Control::Lines(l)
                } else {
                    Control::GreyedLines(l)
                };
            }
            _ => {}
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

    /// The access key this control holds, greyed or not.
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
