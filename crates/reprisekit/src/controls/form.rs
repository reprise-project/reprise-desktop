//! A dialog page as data: controls at fixed rects with one focus, Tab order and access keys. The
//! host feeds it keys and hits and reads back `Event`s.

use std::cell::{Cell, Ref, RefCell};
use std::rc::Rc;

use crate::art::clockface;
use crate::classic::widgets::{self, Arrow, LINE_H, ScrollHit};
use crate::controls::arrange;
use crate::controls::calendar::{self, Calendar};
use crate::controls::colorbutton::ColorButton;
use crate::controls::combo::{self, Combo};
use crate::controls::droplist;
use crate::controls::formscroll::FormScroll;
use crate::controls::hotkey::HotKey;
use crate::controls::iconlist;
use crate::controls::listbox::{self, ListBox};
use crate::controls::metrics::ControlMetrics;
use crate::controls::multiedit;
use crate::controls::navbuttons;
use crate::controls::scrollbar::ThumbDrag;
use crate::controls::timefield::{self, TimeField};
use crate::controls::treeview::{self, TreeView};
use crate::controls::updown::{self, UpDown};
use crate::look::Paint;
use crate::pointer::{DoubleClick, PartCarry, Pointer};
use crate::raster::{Canvas, Rect};
use crate::text::{Align, DialogFont};
use crate::textedit::{Caret, TextEdit};
use crate::theme::{TextUnits, Theme};
use crate::trackbar::{self, TrackBar};

pub use crate::keys::{Key, flat_key, special_key};
pub use consent::{ARM as CONSENT_ARM, Arm};
pub(crate) use draw::greyed_field_scheme;
pub use draw::{draw, draw_on_face, draw_only, draw_popups, draw_tip};
use field::FieldDrop;
pub use field::{FieldLanding, FocusedEdit};
pub(crate) use field::{index_under, scroll_to_caret, visible_from};
pub use item::{Indent, Item, Screen};
pub use keys::{ctrl_key, next_focus, shove_dir};
pub use shown::Shown;
use tip::LabelTip;
pub use tip::OfferedTip;

mod access_tree;
mod complete;
mod consent;
mod draw;
mod field;
mod focus;
mod hosted;
mod item;
mod keys;
mod layout;
mod pointer;
mod shown;
mod state;
mod tip;

pub const OK: &str = "ok";
pub const CANCEL: &str = "cancel";
pub const CLOSE: &str = "close";
/// The side of [`Item::check`]'s rect.
pub const CHECK: i32 = 13;
/// The side of [`Item::radio`]'s rect.
pub const RADIO_ROW: i32 = 12;
/// How far [`Form::band`] starts above the top of its buttons.
pub const BAND_ABOVE: i32 = 10;

/// The 100% px a push button needs to show `label` whole as `text` sets it at `px`, `u` its growth
/// over 100%.
pub fn button_need(text: &crate::text::TextRenderer, label: &str, px: u32, u: TextUnits) -> i32 {
    let (shown, _) = crate::text::split_mnemonic(label);
    let w = text.ink_width(&shown, false, px).max(text.measure(&shown, false, px));
    u.design(w) + 2 * crate::controls::fit::BUTTON_PAD
}

/// `least`, or more for a `label` that needs it with a dialog button's margin on either side.
pub fn button_width(
    text: &crate::text::TextRenderer,
    label: &str,
    least: i32,
    px: u32,
    u: TextUnits,
) -> i32 {
    let margin = crate::classic::widgets::BUTTON_PAD - crate::controls::fit::BUTTON_PAD;
    least.max(button_need(text, label, px, u) + 2 * margin)
}

/// `label` cut to end in "..." so that a push button `w` 100% px wide holds it.
pub fn button_cut(
    text: &crate::text::TextRenderer,
    label: &str,
    w: i32,
    px: u32,
    u: TextUnits,
) -> String {
    if button_need(text, label, px, u) <= w {
        return label.into();
    }
    let (plain, key) = crate::text::split_mnemonic(label);
    let mut room = u.len(w - 2 * crate::controls::fit::BUTTON_PAD);
    loop {
        let cut = draw::keyed(&text.ellipsize(&plain, room, false, px), key);
        if room <= 0 || button_need(text, &cut, px, u) <= w {
            return cut;
        }
        room -= 1;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// One line of static text. Greyed, its access key does nothing.
    Label {
        text: String,
        enabled: bool,
        align: Align,
    },
    /// A note, rewrapped to its width when a line is wider ([`Form::flowed`]).
    Lines(Vec<String>),
    /// What [`Item::enabled`] makes of a [`Control::Lines`] it greys.
    GreyedLines(Vec<String>),
    Group {
        title: String,
        enabled: bool,
    },
    Separator,
    /// A solid `button_shadow` rule, where no etched divider fits.
    Rule,
    /// The rect filled with what sits behind it: the gap a control on a group box's top line
    /// punches in it. Listed after the group and before that control.
    Blank,
    /// `mixed` is `None` for a two-state box, and `Some(true)` while a three-state one is
    /// indeterminate, when `checked` reads false. A click walks it as
    /// [`CheckState::cycled`](crate::classic::widgets::CheckState::cycled).
    Check {
        label: String,
        checked: bool,
        enabled: bool,
        mixed: Option<bool>,
    },
    /// Radios sharing a `group` are exclusive; arrow keys walk within it and stop at its ends.
    Radio {
        label: String,
        group: &'static str,
        checked: bool,
        enabled: bool,
    },
    /// `first` is the first byte shown, kept by `draw`. A [`TextEdit::secret`] draws, measures and
    /// hit-tests bullets.
    Edit {
        edit: TextEdit,
        first: Cell<usize>,
        enabled: bool,
    },
    Combo(Combo),
    ListBox {
        list: ListBox,
        /// Parallel to the items, 16 px.
        icons: Vec<Option<Rc<Canvas>>>,
    },
    Tree(TreeView),
    UpDown(UpDown),
    TrackBar(TrackBar),
    /// Enter and Space press it; arrows move the focus among push buttons, stopping at the ends.
    Button {
        label: String,
        enabled: bool,
        default: bool,
    },
    /// Enter, Space and a click report `Pressed`.
    Link {
        label: String,
        enabled: bool,
        /// A task in a page's side pane ([`Item::task_at`]).
        task: bool,
    },
    /// A bitmap at the rect's top-left inside a sunken frame `frame` px thick.
    Picture {
        canvas: Option<Canvas>,
        frame: i32,
        /// `canvas` at twice its size in device px, drawn in its place from scale 2 up.
        sharp: Option<Canvas>,
    },
    /// The monitor bitmap showing a colour, a bitmap or nothing (black).
    Monitor(Screen),
    /// The Color quality hue bar in a thin sunken frame.
    Spectrum,
    /// A drive's capacity pie, `used` from 0 to 1 ([`crate::pieart`]).
    Pie {
        used: f64,
    },
    /// The square that keys a share of the pie.
    PieKey(crate::pieart::Slice),
    /// The Appearance preview. `desktop` is a resolved wallpaper; None shows the desktop colour.
    Sample {
        theme: Theme,
        desktop: Option<crate::wallpapers::Builtin>,
    },
    /// A swatch picked reports `Changed`, Other... in its popup `Pressed`.
    Color(ColorButton),
    /// The month grid; the arrows move the day.
    Calendar(Calendar),
    Clock(clockface::Face),
    Time(TimeField),
    /// The host hands it raw keys through [`Form::hotkey_key`] before the dialog reads them.
    HotKey(HotKey),
    Memo(Box<Memo>),
    /// Change Icon's list. The arrows and a click move the pick, which reports `Changed`.
    IconList(Box<iconlist::IconList>),
    /// The monitor arrangement well. A drag or Ctrl+arrows ([`Form::shove`]) move a tile; the drop
    /// and the arrows report `Changed`.
    Arrange(Box<arrange::Arrange>),
    /// `done` of `of` full, empty while `of` is 0. `running` draws the work under way.
    Progress {
        done: u32,
        of: u32,
        running: bool,
    },
}

/// A form's multi-line edit. A form has no text renderer at key time, so Up and Down keep the
/// caret's character column rather than its x.
#[derive(Clone, Debug, PartialEq)]
pub struct Memo {
    pub edit: multiedit::MultiEdit,
    pub view: Cell<multiedit::View>,
    pub enabled: bool,
    /// Reserves the scrollbar even while the text fits.
    pub vbar: bool,
    /// Enter breaks the line and Ctrl+Enter is the dialog's Enter; off, the other way round.
    pub enter_breaks: bool,
    /// The caret as `draw` last scrolled to it: the view follows only once it moves.
    followed: Cell<Option<multiedit::Pos>>,
    /// The last draw's layout, for the wheel, which has no text renderer.
    lay: Cell<Option<multiedit::Layout>>,
}

impl Memo {
    pub fn new(text: &str, enabled: bool) -> Memo {
        Memo {
            edit: multiedit::MultiEdit::new(text),
            view: Cell::new(multiedit::View::default()),
            enabled,
            vbar: true,
            enter_breaks: false,
            followed: Cell::new(None),
            lay: Cell::new(None),
        }
    }

    /// A read-only block with no scrollbar, for text laid out to fit its box.
    pub fn block(text: &str) -> Memo {
        let mut m = Memo::new(text, true);
        m.edit.set_read_only(true);
        m.vbar = false;
        m
    }

    /// Shows `text` from its start, keeping the read-only state and soft breaks.
    pub fn show_text(&mut self, text: &str) {
        if self.edit.text() == text {
            return;
        }
        let (read_only, soft) = (self.edit.is_read_only(), self.edit.has_soft_breaks());
        self.edit = multiedit::MultiEdit::new(text);
        self.edit.set_read_only(read_only);
        self.edit.set_soft_breaks(soft);
        self.view.set(multiedit::View::default());
        self.followed.set(None);
    }

    /// The layout in `r`, the view scrolled to the caret once it moved.
    fn lay_out(
        &self,
        text: &crate::text::TextRenderer,
        m: &multiedit::Metrics,
        r: Rect,
        s: i32,
    ) -> multiedit::Layout {
        let lay = multiedit::layout(text, m, &self.edit, r, s);
        self.lay.set(Some(lay));
        let caret = self.edit.caret();
        if self.followed.get() != Some(caret) {
            let mut view = self.view.get();
            view.follow(text, m, &self.edit, &lay, s);
            self.view.set(view);
            self.followed.set(Some(caret));
        }
        lay
    }

    /// The rows the last draw fit in the box.
    pub(crate) fn rows(&self) -> usize {
        self.lay.get().map_or(1, |l| l.rows)
    }

    pub fn metrics(&self, px: u32, cm: &ControlMetrics, u: TextUnits) -> multiedit::Metrics {
        multiedit::Metrics {
            font_px: px,
            line_h: u.len(LINE_H),
            bars_always: false,
            vbar_always: self.vbar,
            bar: cm.scroll,
            thumb_min: cm.thumb_min,
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub items: Vec<Item>,
    /// Moves go through [`Form::set_focus`], since a spinner edits only while it has the focus.
    focus: Option<usize>,
    /// The control greying took the focus from: it gets it back when it lights again, unless
    /// another control took it since.
    parked: Option<&'static str>,
    /// Set by [`Form::opening_on`].
    start: Option<&'static str>,
    pub drag: Option<Drag>,
    /// The part the pointer rests on or holds. A held push button acts only if the release lands on
    /// it.
    pointer: Pointer<(usize, Light)>,
    /// Where the pointer last moved on the form; `None` once it left.
    point: Option<(i32, i32)>,
    /// The caret blink's shown half, which the host flips: reprisekit has no timer.
    pub caret: bool,
    /// False while a host's switcher or menu holds the keys: the focused field draws unlit.
    pub keyed: bool,
    pub font: DialogFont,
    /// Lays left-aligned labels out at the column their first glyph inks in and not at their pen,
    /// for a font with a [`TextRenderer::lead`](crate::text::TextRenderer::lead).
    pub labels_at_ink: bool,
    /// See [`Form::drag_over`].
    field_drop: Option<FieldDrop>,
    /// See [`Form::names_a_file`].
    file_field: Option<&'static str>,
    /// Where the form's (0, 0) sits on its surface. The items' rects grow with the text from here;
    /// this offset does not.
    pub origin: (i32, i32),
    /// Set on a form that can scroll.
    pub view: Option<View>,
    /// Set on a form that is all of a window ([`Form::fits`]): the host fits it to the client.
    pub fit: Option<Box<FormScroll>>,
    /// A dialog's button band, laid out as an item's rect is. Under a look with a band the content
    /// above it draws in the window colour, and the rule along its top replaces a separator in it.
    pub band: Option<Rect>,
    /// Set on a settings page: under a look with page inks its group boxes draw as sections.
    pub sections: bool,
    tip: LabelTip,
    rendered: Rendered,
    /// A host shows the open list or colour popup on a popup of its own, and `draw` leaves it out.
    hosted: bool,
    /// See [`Form::set_consent`].
    consent: bool,
    /// See [`Form::set_question`].
    question: Vec<&'static str>,
    /// Set on an armed form, a consent one included.
    arm: Option<Arm>,
    /// The edit the last paste key was pressed in, by index and id.
    paste_to: Option<(usize, &'static str)>,
    /// The last left press on a field, to pair the next into a double click.
    clicks: DoubleClick<usize>,
    /// The wheel's rows short of a notch, over an item that steps by notches.
    wheel: PartCarry<usize>,
}

/// A scrolled form's window onto the surface: items not in `keep` draw and take the pointer only
/// inside `rect`, which is laid out for 100% text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub rect: Rect,
    pub keep: &'static [&'static str],
}

/// What the last `draw` left for the next, and for `hit`, `access` and the keys, which get no
/// [`Paint`]. Not form state: compares equal and debug-prints as nothing.
#[derive(Clone, Default)]
struct Rendered {
    entries: RefCell<Vec<Rendering>>,
    controls: Cell<ControlMetrics>,
    /// The items' rects grow by it.
    text: Cell<TextUnits>,
    /// Per item, how far [`fit::fit`](crate::controls::fit::fit) moved its left edge and widened
    /// it; empty while every text fits.
    fit: RefCell<Vec<(i32, i32)>>,
    /// 0 before the first draw. A memo keeps its horizontal scroll in device px, which `hit` and
    /// `access` read at 1x.
    scale: Cell<i32>,
    px: Cell<u32>,
    /// Per item, the width a combo's open list needs ([`combo::rows_need`]), with a hash of what it
    /// was measured from.
    list_need: RefCell<Vec<Option<(u64, i32)>>>,
    /// The canvas in logical px, which an open list widens inside.
    bounds: Cell<Rect>,
    /// The room for a hosted list ([`Form::drop_within`]), in place of `bounds`.
    room: Cell<Option<Rect>>,
    /// [`crate::look::Look::lights_pointer`]; another look lights only a held push button.
    styled: Cell<bool>,
    /// [`navbuttons::draws_back_orb`].
    orbs: Cell<bool>,
    /// By item, how many 100% px a rewrapped note runs below its rect: [`Form::flowed`] moves what
    /// lies under it.
    flow: RefCell<Vec<(usize, i32)>>,
    /// The labels ended in an ellipsis, by item, and by row in a list box.
    ellipsized: RefCell<Vec<(usize, Option<usize>)>>,
    /// Each check box's and radio's box and label ([`layout::check_parts`]), from its rect's
    /// origin: the label tip's hit shape.
    choice_labels: RefCell<Vec<(usize, Rect)>>,
    #[cfg(test)]
    renders: Cell<usize>,
}

#[derive(Clone)]
struct Rendering {
    item: usize,
    scale: i32,
    size: (i32, i32),
    from: Control,
    canvases: Vec<Canvas>,
}

impl Rendered {
    /// What `make` renders, made again only when the control, the scale or the size differs from
    /// the last draw's.
    fn get(
        &self,
        item: usize,
        s: i32,
        size: (i32, i32),
        from: &Control,
        make: impl FnOnce() -> Vec<Canvas>,
    ) -> Ref<'_, [Canvas]> {
        let mut entries = self.entries.borrow_mut();
        let k = match entries.iter().position(|e| e.item == item) {
            Some(k)
                if entries[k].scale == s && entries[k].size == size && entries[k].from == *from =>
            {
                k
            }
            found => {
                #[cfg(test)]
                self.renders.set(self.renders.get() + 1);
                let e = Rendering { item, scale: s, size, from: from.clone(), canvases: make() };
                match found {
                    Some(k) => {
                        entries[k] = e;
                        k
                    }
                    None => {
                        entries.push(e);
                        entries.len() - 1
                    }
                }
            }
        };
        drop(entries);
        Ref::map(self.entries.borrow(), |e| e[k].canvases.as_slice())
    }

    /// Moves the per-item caches along when the item at `from` goes to `to`; `moved` maps the
    /// others.
    fn move_item(&self, from: usize, to: usize, moved: impl Fn(usize) -> usize) {
        fn shift<T>(v: &mut Vec<T>, from: usize, to: usize) {
            if from < v.len() && to < v.len() {
                let x = v.remove(from);
                v.insert(to, x);
            } else {
                v.clear();
            }
        }
        shift(&mut self.fit.borrow_mut(), from, to);
        shift(&mut self.list_need.borrow_mut(), from, to);
        for e in self.entries.borrow_mut().iter_mut() {
            e.item = moved(e.item);
        }
        for (k, _) in self.flow.borrow_mut().iter_mut() {
            *k = moved(*k);
        }
        for (k, _) in self.ellipsized.borrow_mut().iter_mut() {
            *k = moved(*k);
        }
    }
}

impl PartialEq for Rendered {
    fn eq(&self, _: &Rendered) -> bool {
        true
    }
}

impl std::fmt::Debug for Rendered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Rendered")
    }
}

/// What a held pointer drives until the release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    TrackBar(usize),
    /// The scrollbar thumb of a list, tree, icon list or open combo, by item index.
    Bar {
        item: usize,
        thumb: ThumbDrag,
    },
    /// A selection swept through a field, by item index.
    Edit(usize),
    /// A memo's scrollbar thumb, by item index, with the bar as the press laid it out: `motion` has
    /// no text renderer.
    Memo {
        item: usize,
        thumb: ThumbDrag,
        span: multiedit::BarSpan,
    },
    Arrange(usize),
}

impl Drag {
    pub(crate) fn item(self) -> usize {
        match self {
            Drag::TrackBar(i)
            | Drag::Bar { item: i, .. }
            | Drag::Edit(i)
            | Drag::Memo { item: i, .. }
            | Drag::Arrange(i) => i,
        }
    }

    fn with_item(self, j: usize) -> Self {
        match self {
            Drag::TrackBar(_) => Drag::TrackBar(j),
            Drag::Bar { thumb, .. } => Drag::Bar { item: j, thumb },
            Drag::Edit(_) => Drag::Edit(j),
            Drag::Memo { thumb, span, .. } => Drag::Memo { item: j, thumb, span },
            Drag::Arrange(_) => Drag::Arrange(j),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    Changed(&'static str),
    Pressed(&'static str),
    /// Enter with no button focused: the default button.
    Default,
    Cancel,
}

impl Event {
    fn changed(id: &'static str, changed: bool) -> Event {
        if changed { Event::Changed(id) } else { Event::Redraw }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Light {
    Body,
    /// A drop-down list's field lights it too.
    Drop,
    Field,
    Spin(Arrow),
    Thumb,
    Bar(ScrollHit),
    /// A memo's bottom bar, which draws no part lit.
    Across(ScrollHit),
}

impl Light {
    /// Stays pressed until the release, wherever the pointer goes.
    fn sticky(self) -> bool {
        matches!(self, Light::Thumb | Light::Bar(ScrollHit::Thumb))
    }

    /// Whether `control` has this part, checked before a hot or held part lands on a rebuilt item.
    fn offered_by(self, control: &Control) -> bool {
        matches!(
            (control, self),
            (
                Control::Button { .. }
                    | Control::Link { .. }
                    | Control::Check { .. }
                    | Control::Radio { .. }
                    | Control::Edit { .. }
                    | Control::HotKey(_)
                    | Control::Memo(_),
                Light::Body
            ) | (Control::Combo(_), Light::Drop | Light::Field | Light::Bar(_))
                | (
                    Control::ListBox { .. }
                        | Control::Tree(_)
                        | Control::IconList(_)
                        | Control::Memo(_),
                    Light::Bar(_)
                )
                | (Control::Memo(_), Light::Across(_))
                | (Control::UpDown(_) | Control::Time(_), Light::Spin(_))
                | (Control::TrackBar(_), Light::Thumb)
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Body,
    /// The byte index of the boundary under the pointer.
    Edit(usize),
    Combo(combo::Hit),
    List(listbox::Hit),
    Tree(treeview::Hit),
    UpDown(updown::Hit),
    TrackBar(trackbar::Hit),
    Swatch(usize),
    /// A colour button's Other...
    Other,
    Calendar(calendar::Hit),
    Time(timefield::Hit),
    Popup,
    Memo(multiedit::Pos),
    /// A memo's scrollbar: the view an arrow or the track scrolls to, in device px, and the bar a
    /// grabbed thumb is dragged along.
    MemoBar {
        to: multiedit::View,
        hit: widgets::BarHit,
        span: multiedit::BarSpan,
    },
    IconList(iconlist::Hit),
    Tile {
        tile: usize,
        at: (i32, i32),
    },
    Completion(droplist::Hit),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub item: usize,
    pub part: Part,
}

impl Hit {
    /// In a field's text, where [`Form::right_press`] readies an edit menu.
    pub fn is_text(self) -> bool {
        matches!(self.part, Part::Edit(_) | Part::Memo(_) | Part::UpDown(updown::Hit::Edit(_)))
    }
}

impl Form {
    pub fn set_in(mut self, font: DialogFont) -> Form {
        self.font = font;
        self
    }

    pub fn labels_at_ink(mut self) -> Form {
        self.labels_at_ink = true;
        self
    }

    pub fn new(items: Vec<Item>) -> Form {
        let mut form = Form {
            items,
            focus: None,
            parked: None,
            drag: None,
            pointer: Pointer::new(),
            point: None,
            caret: true,
            keyed: true,
            font: DialogFont::Ui,
            labels_at_ink: false,
            field_drop: None,
            file_field: None,
            origin: (0, 0),
            view: None,
            fit: None,
            band: None,
            sections: false,
            tip: LabelTip::default(),
            rendered: Rendered::default(),
            hosted: false,
            consent: false,
            question: Vec::new(),
            arm: None,
            paste_to: None,
            clicks: DoubleClick::default(),
            wheel: PartCarry::default(),
            start: None,
        };
        let first = (0..form.items.len()).find(|&i| form.tab_stop(i));
        form.set_focus(first);
        form
    }

    /// Keeps `p`'s look and text size for `hit`, `access` and the keys. `draw` does this itself; a
    /// host that draws a copy of the form, or reads a form not drawn yet, calls it first.
    pub fn drawn_with(&self, p: &Paint) {
        self.rendered.controls.set(p.look.controls_at_100().grown(p.text));
        self.rendered.text.set(p.text);
        self.rendered.scale.set(p.s);
        self.rendered.styled.set(p.look.lights_pointer());
        self.rendered.orbs.set(navbuttons::draws_back_orb(p.look));
    }

    /// Whether the look last drawn with has the round Back button.
    pub fn back_orbs(&self) -> bool {
        self.rendered.orbs.get()
    }

    /// What a memo in `r` is hit with; `text` is the form's own font.
    fn memo_at_1x(
        &self,
        memo: &Memo,
        r: Rect,
        text: &crate::text::TextRenderer,
        px: u32,
    ) -> (multiedit::Metrics, multiedit::Layout, multiedit::View) {
        let m = memo.metrics(px, &self.controls(), self.units());
        let lay = multiedit::layout(text, &m, &memo.edit, r, 1);
        (m, lay, self.memo_view_1x(memo))
    }

    /// A memo keeps its horizontal scroll in the device px of the last draw.
    fn memo_view_1x(&self, memo: &Memo) -> multiedit::View {
        let v = memo.view.get();
        multiedit::View { left: v.left / self.rendered.scale.get().max(1), ..v }
    }

    /// The inverse of [`Form::memo_view_1x`]. A horizontal scroll left alone keeps its device px,
    /// which 1x would round off.
    fn memo_view_device(&self, memo: &Memo, to: multiedit::View) -> multiedit::View {
        let v = memo.view.get();
        let left = if to.left == self.memo_view_1x(memo).left {
            v.left
        } else {
            to.left * self.rendered.scale.get().max(1)
        };
        multiedit::View { left, ..to }
    }

    pub(crate) fn controls(&self) -> ControlMetrics {
        self.rendered.controls.get()
    }

    pub(crate) fn track_layout(&self, t: &TrackBar, r: Rect) -> trackbar::Layout {
        trackbar::layout(t, r.x, r.y, r.width, self.units().small())
    }

    /// The text size of the last draw. A host feeding the form input measures at `units().px` of
    /// its 100% font size, as the draw did.
    pub fn units(&self) -> TextUnits {
        self.rendered.text.get()
    }

    /// Scrolls each tree to its picked row: a tree built before its look and text size were known
    /// may show fewer rows than it was built for.
    pub fn follow_trees(&mut self) {
        let (u, cm) = (self.units(), self.controls());
        let rects: Vec<(usize, Rect)> = (self.items.iter().enumerate())
            .filter(|(_, it)| matches!(it.control, Control::Tree(_)))
            .map(|(k, it)| (k, u.rect(self.flowed(it))))
            .collect();
        for (k, r) in rects {
            if let Control::Tree(tv) = &mut self.items[k].control {
                let lay = treeview::layout_without_text(tv, r, &cm);
                tv.follow(&lay);
            }
        }
    }

    /// On the surface, at the last draw's text size.
    fn band_at(&self) -> Option<Rect> {
        let r = self.units().rect(self.band?);
        Some(Rect::new(r.x + self.origin.0, r.y + self.origin.1, r.width, r.height))
    }

    /// The rect from the form's top to the band's foot, and the band's top row, in device px.
    fn band_client(&self, s: i32) -> Option<(Rect, i32)> {
        let band = self.band_at()?;
        let top = self.origin.1;
        let client = Rect::new(band.x, top, band.width, band.bottom() - top);
        Some((client.scaled(s), band.y * s))
    }

    /// The paint for the items: `p`, or with the content above the band drawn and as the backdrop.
    fn draw_band<'a>(&self, c: &mut Canvas, p: &Paint<'a>) -> Paint<'a> {
        match self.band_client(p.s) {
            Some((client, y)) => crate::look::widgets::draw_dialog_band(c, p, client, y),
            None => *p,
        }
    }

    /// `p` for a control a host draws over the form's content, with the backdrop the items get.
    pub fn on_content<'a>(&self, p: &Paint<'a>) -> Paint<'a> {
        match self.band_client(p.s) {
            Some((client, y)) => crate::look::widgets::on_dialog_content(p, client, y),
            None => *p,
        }
    }

    /// Whether a separator lies in the band, where the band's rule replaces it.
    fn under_rule(&self, p: &Paint, placed: Rect) -> bool {
        crate::look::widgets::dialog_banded(p)
            && self.band_at().is_some_and(|b| (b.y..b.bottom()).contains(&placed.y))
    }
}

#[cfg(test)]
mod tests;
