//! A dialog page as data: controls at fixed rects with one focus, Tab order, access keys,
//! and the pointer and key handling every dialog shares. The host feeds it keys and hits and
//! reads back `Event`s.

use std::cell::{Cell, Ref, RefCell};
use std::rc::Rc;

use crate::art::clockface;
use crate::classic::widgets::{self, Arrow, LINE_H, ScrollHit};
use crate::controls::arrange;
use crate::controls::calendar::{self, Calendar};
use crate::controls::colorbutton::ColorButton;
use crate::controls::combo::{self, Combo};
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

pub use consent::{ARM as CONSENT_ARM, Arm};
pub(crate) use draw::greyed_field_scheme;
pub use draw::{draw, draw_only, draw_popups, draw_tip};
use field::FieldDrop;
pub(crate) use field::visible_from;
pub use field::{FieldLanding, FocusedEdit};
pub use item::{Indent, Item, Screen};
pub use keys::{Key, ctrl_key, flat_key, shove_dir, special_key};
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

/// A check box item's rect from [`Item::check`], 13 px square.
pub const CHECK: i32 = 13;
/// A radio item's rect from [`Item::radio`], 12 px square.
pub const RADIO_ROW: i32 = 12;
/// How far a dialog's button band ([`Form::band`]) starts above the top of its buttons.
pub const BAND_ABOVE: i32 = 10;

/// The 100% px a push button needs to show `label` whole as `text` sets it at `px`, `u` its
/// growth over 100%: the wider of its ink and its advance, and a styled button's content
/// margin each side.
pub fn button_need(text: &crate::text::TextRenderer, label: &str, px: u32, u: TextUnits) -> i32 {
    let (shown, _) = crate::text::split_mnemonic(label);
    let w = text
        .ink_width(&shown, false, px)
        .max(text.measure(&shown, false, px));
    u.design(w) + 2 * crate::controls::fit::BUTTON_PAD
}

/// `label` cut to end in "..." so a push button `w` 100% px wide holds it ([`button_need`] at
/// most `w`), its access key kept while the cut leaves it.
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
        let cut = draw::keyed(&text.ellipsize(&plain, room, false, px).text, key);
        if room <= 0 || button_need(text, &cut, px, u) <= w {
            return cut;
        }
        room -= 1;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// One line of static text with its access key underlined; greyed
    /// when not enabled (its access key then does nothing).
    Label {
        text: String,
        enabled: bool,
        align: Align,
    },
    /// A note: its lines, rewrapped to its width when one is wider ([`Form::flowed`]).
    Lines(Vec<String>),
    /// A note drawn greyed, as [`Item::enabled`] leaves a [`Control::Lines`] it greys.
    GreyedLines(Vec<String>),
    /// A group box with `title` on its top line, greyed when not enabled.
    Group {
        title: String,
        enabled: bool,
    },
    /// A group box title set on its own, for a title the group's 10 px inset does not place;
    /// drawn over a [`Control::Blank`] break in the group's top line.
    GroupTitle(String),
    Separator,
    /// A solid `button_shadow` rule, for where no etched divider fits (2 px wide, 16 tall).
    Rule,
    /// The rect filled with what sits behind it: the gap a control on a group box's top line
    /// punches in it. Listed after the group and before that control.
    Blank,
    /// A check box. `mixed` is `None` for a two-state box; a box with a
    /// third, indeterminate state holds `Some(true)` while it is in it
    /// (`checked` then reads false), and a click walks it indeterminate,
    /// off, on, indeterminate ([`CheckState::cycled`](crate::classic::widgets::CheckState::cycled)).
    Check {
        label: String,
        checked: bool,
        enabled: bool,
        mixed: Option<bool>,
    },
    /// A radio button. Radios sharing a `group` are exclusive; arrow keys walk within the
    /// group and stop at its ends.
    Radio {
        label: String,
        group: &'static str,
        checked: bool,
        enabled: bool,
    },
    /// A single-line edit. `first` is the draw-time scroll offset (byte index), kept by `draw`;
    /// a [`TextEdit::secret`] draws, measures and hit-tests bullets instead of the value.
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
    /// A push button. Enter and Space press it; arrows move focus among push buttons, stopping at the ends.
    Button {
        label: String,
        enabled: bool,
        default: bool,
    },
    /// A link: its label in the look's link ink, underlined (under a look with page inks, only
    /// under the pointer). Enter, Space and a click report `Pressed`.
    Link {
        label: String,
        enabled: bool,
        /// A task in a page's side pane, in the pane's link ink ([`Item::task_at`]).
        task: bool,
    },
    /// A bitmap blitted at the rect's top-left inside a sunken frame
    /// `frame` px thick (0 for none).
    Picture {
        canvas: Option<Canvas>,
        frame: i32,
        /// `canvas` drawn at twice its size, in device px, which the item draws in its place at
        /// two device px per logical px and up.
        sharp: Option<Canvas>,
    },
    /// The monitor bitmap with `screen` in its screen: a colour, a
    /// bitmap (scaled to fit) or nothing (black).
    Monitor(Screen),
    /// The Color quality hue bar, [`assets::spectrum`], in a thin sunken frame, drawn at the form's scale.
    ///
    /// [`assets::spectrum`]: crate::classic::assets::spectrum
    Spectrum,
    /// A drive's capacity pie with `used` (0 to 1) of it taken ([`crate::pieart`]), fixed art.
    Pie {
        used: f64,
    },
    /// The square that keys a share of the capacity pie, fixed art.
    PieKey(crate::pieart::Slice),
    /// The Appearance preview or Themes sample in `theme`, with the Recycle Bin `icon` on the
    /// Themes sample. The item grows with the text; the preview fills it inside the 2 px edge,
    /// cut to it where `theme`'s text needs more than 346x184 grown by its text size. The
    /// Appearance preview lies on `desktop`, a resolved built-in wallpaper, else on `theme`'s
    /// desktop colour.
    Sample {
        themes: bool,
        theme: Theme,
        icon: Option<Canvas>,
        desktop: Option<crate::wallpapers::Builtin>,
    },
    /// A colour button: a swatch picked reports `Changed`, Other... in its popup `Pressed`.
    Color(ColorButton),
    /// The month grid, [`calendar::Calendar`]; the arrows move the day.
    Calendar(Calendar),
    Clock(clockface::Face),
    Time(TimeField),
    /// The hot-key field, [`hotkey::HotKey`](HotKey). The host hands it raw keys
    /// through [`Form::hotkey_key`] before any dialog reading of them.
    HotKey(HotKey),
    Memo(Box<Memo>),
    /// A Change Icon box's list of icons, [`iconlist::IconList`]; the
    /// arrows and a click move the pick, which reports `Changed`.
    IconList(Box<iconlist::IconList>),
    /// The monitor arrangement well, [`arrange::Arrange`]: a press picks
    /// a tile and a drag moves it, as Ctrl+arrows do ([`Form::shove`]); the
    /// drop and the arrows report `Changed`.
    Arrange(Box<arrange::Arrange>),
    /// A progress bar `done` of `of` full, empty while `of` is 0; it takes no focus or pointer.
    /// A `running` bar's work is under way
    /// ([`draw_running_progress`](crate::look::widgets::draw_running_progress)).
    Progress {
        done: u32,
        of: u32,
        running: bool,
    },
}

/// A form's multi-line edit ([`multiedit::MultiEdit`]) with an always-present vertical
/// scrollbar, or a block sized to its text with none ([`Memo::block`]). A form has no text
/// renderer at key time, so Up and Down keep the caret's character column rather than its x.
#[derive(Clone, Debug, PartialEq)]
pub struct Memo {
    pub edit: multiedit::MultiEdit,
    pub view: Cell<multiedit::View>,
    pub enabled: bool,
    /// Reserve the vertical scrollbar even while the text fits.
    pub vbar: bool,
    /// Enter breaks the line and Ctrl+Enter is the dialog's Enter; off, the other way round.
    pub enter_breaks: bool,
    /// Where the caret was when `draw` last scrolled to it; the view follows only once it moves.
    followed: Cell<Option<multiedit::Pos>>,
    /// The last draw's layout, which the wheel scrolls against: a form
    /// has no text renderer at wheel time to lay it out.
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

    /// A read-only block of `text` with no scrollbar reserved, for text laid out to fit its box.
    pub fn block(text: &str) -> Memo {
        let mut m = Memo::new(text, true);
        m.edit.set_read_only(true);
        m.vbar = false;
        m
    }

    /// Show `text` from its start, unselected, keeping the memo's read-only state and soft breaks.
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

    /// How a memo lays its text out at font size `px`: the dialog line
    /// pitch grown by `u`, the vertical scrollbar as [`Memo::vbar`] asks, the look's bar sizes `cm`.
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
    /// The focused item. Every move goes through [`Form::set_focus`] (or
    /// `click`), since a spinner edits only while it has the focus.
    focus: Option<usize>,
    /// The control greying took the focus from, while no other took it since: it gets the focus
    /// back when it lights again ([`Form::set_enabled`]).
    parked: Option<&'static str>,
    /// The stop the form opens on when it is not the first in Tab order ([`Form::opening_on`]).
    start: Option<&'static str>,
    pub drag: Option<Drag>,
    /// The part the pointer rests on or holds. A held push button draws
    /// pushed only while the pointer is on it, and acts only if the
    /// release lands on it.
    pointer: Pointer<(usize, Light)>,
    /// Where the pointer last moved on the form; `None` once it left.
    point: Option<(i32, i32)>,
    /// The caret blink's shown half. reprisekit has no timer; the host flips
    /// this and redraws.
    pub caret: bool,
    /// Whether typing reaches the form. False (a host's switcher or menu holds the keys) draws
    /// its focused field unlit while the form keeps the focus.
    pub keyed: bool,
    pub font: DialogFont,
    /// Whether the form's left-aligned labels and lines are laid out at
    /// the column their first glyph inks in, rather than at their pen:
    /// in a font with a [`TextRenderer::lead`](crate::text::TextRenderer::lead) each starts that many
    /// columns left of its rect.
    pub labels_at_ink: bool,
    /// A drag of text resting on an edit field, from [`Form::drag_over`].
    field_drop: Option<FieldDrop>,
    /// The field that names one file ([`Form::names_a_file`]).
    file_field: Option<&'static str>,
    /// Where the form's (0, 0) sits on the surface it is drawn on. The items' rects are laid out
    /// for 100% text from here; this offset does not grow with the text.
    pub origin: (i32, i32),
    /// The part of the surface a form that can scroll shows through: a sheet's page.
    pub view: Option<View>,
    /// A dialog's button band, laid out as an item's is. Under a look with a band
    /// ([`crate::look::widgets::draw_dialog_band`]) the content from the form's top down to it,
    /// as wide as the band, draws in the window colour, and the rule along the band's top takes
    /// the place of a separator in the band.
    pub band: Option<Rect>,
    /// A settings page's form: under a look with page inks
    /// ([`crate::look::widgets::page`]) a group box draws as a section, its label over a rule.
    pub sections: bool,
    tip: LabelTip,
    rendered: Rendered,
    /// A host shows the open combo list or colour popup on a popup ([`Hosted`](crate::controls::hosted::Hosted)): `draw` leaves
    /// it out.
    hosted: bool,
    /// Set on a consent prompt's form ([`Form::set_consent`]).
    consent: bool,
    /// Set on an armed form ([`Form::set_armed`]), a consent one included.
    arm: Option<Arm>,
    /// The edit the last paste key was pressed in, by index and id ([`Form::ask_paste`]).
    paste_to: Option<(usize, &'static str)>,
    /// The last left press on a field, by item, pairing the next into a double click
    /// ([`Form::press`]).
    clicks: DoubleClick<usize>,
    /// The wheel's rows short of a notch, over an item that steps by notches.
    wheel: PartCarry<usize>,
}

/// A scrolled form's window onto the surface: every item but those in `keep` draws and takes
/// the pointer only inside `rect`, laid out as an item's is (for 100% text, from the origin).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub rect: Rect,
    pub keep: &'static [&'static str],
}

/// What the last `draw` left for the next: canvases rendered from a control's inputs, reused
/// when the inputs repeat (a caret blink), and the look's control sizes that `hit`, `access`
/// and the keys lay out with. Not form state: compares equal and debug-prints as nothing.
#[derive(Clone, Default)]
struct Rendered {
    entries: RefCell<Vec<Rendering>>,
    controls: Cell<ControlMetrics>,
    /// The last draw's text size ([`Paint::text`]), which the items' rects grow by.
    text: Cell<TextUnits>,
    /// Per item, how far the last draw moved its left edge and widened it for text wider
    /// than its rect ([`fit::fit`](crate::controls::fit::fit)); empty while every text fits.
    fit: RefCell<Vec<(i32, i32)>>,
    /// The last draw's scale, 0 before the first: a memo keeps its
    /// horizontal scroll in device px, which `hit` and `access` read at 1x.
    scale: Cell<i32>,
    /// The last draw's text px.
    px: Cell<u32>,
    /// Per item, the width a combo's open list takes for its longest row at the last draw's
    /// text ([`combo::rows_need`]), with a hash of what it was measured from; `None` for other
    /// items.
    list_need: RefCell<Vec<Option<(u64, i32)>>>,
    /// The last draw's canvas in logical px, which an open list widens inside.
    bounds: Cell<Rect>,
    /// The room a host gave a hosted list ([`Form::drop_within`]), which it widens inside
    /// in place of `bounds`.
    room: Cell<Option<Rect>>,
    /// Whether the last draw's look lights parts under the pointer
    /// ([`crate::look::Look::lights_pointer`]); any other lights only a
    /// held push button.
    styled: Cell<bool>,
    /// Whether the last draw's look has the round Back button ([`navbuttons::draws_back_orb`]).
    orbs: Cell<bool>,
    /// The notes the last draw found taller than their rects, by item, and by how much at
    /// 100%: their rewrapped lines run below, so [`Form::flowed`] moves what lies under them.
    flow: RefCell<Vec<(usize, i32)>>,
    /// The items the last draw found drawing below their grown rects, by item, and by how many
    /// logical px ([`Form::ink_below`]).
    ink: RefCell<Vec<(usize, i32)>>,
    /// The labels the last draw ended in an ellipsis, by item, and by row in a list box.
    ellipsized: RefCell<Vec<(usize, Option<usize>)>>,
    /// What each check box and radio the last draw drew covers with its box and label
    /// ([`layout::check_parts`]), by item, from its rect's origin: the label tip's hit shape.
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
    /// What `make` renders for item `item` from `from` at scale `s` and
    /// logical `size`, rendered again only when that control, scale or
    /// size differs from the last draw's.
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
                let e = Rendering {
                    item,
                    scale: s,
                    size,
                    from: from.clone(),
                    canvases: make(),
                };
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

    /// The item at `from` moved to `to`, the others shifting as `moved` maps them: the last
    /// draw's per-item caches follow their items.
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
        for (k, _) in self.ink.borrow_mut().iter_mut() {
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

/// A thumb held by the pointer: the pointer drives it until release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    TrackBar(usize),
    /// The scrollbar thumb of a list box, a tree view, an icon list or an
    /// open combo's drop list, by item index.
    Bar {
        item: usize,
        thumb: ThumbDrag,
    },
    /// An edit field, by item index: the pointer is sweeping a selection
    /// through its value.
    Edit(usize),
    /// A memo's scrollbar thumb, by item index, with the bar it runs
    /// along as the press laid it out: `motion` has no `TextRenderer`.
    Memo {
        item: usize,
        thumb: ThumbDrag,
        span: multiedit::BarSpan,
    },
    Arrange(usize),
}

impl Drag {
    /// The index of the item the pointer drives.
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
            Drag::Memo { thumb, span, .. } => Drag::Memo {
                item: j,
                thumb,
                span,
            },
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

/// The part of a control the pointer lights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Light {
    Body,
    /// A combo's drop button, lit from a drop-down list's field too.
    Drop,
    Field,
    Spin(Arrow),
    Thumb,
    Bar(ScrollHit),
}

impl Light {
    /// A thumb stays pressed until the release, wherever the pointer goes.
    fn sticky(self) -> bool {
        matches!(self, Light::Thumb | Light::Bar(ScrollHit::Thumb))
    }

    /// Whether `control` still has a part this lights: what a carried-over
    /// hot or held part is checked against before it lands on a rebuilt
    /// item, so it never lands on a control of the wrong kind.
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
            ) | (
                Control::Combo(_),
                Light::Drop | Light::Field | Light::Bar(_)
            ) | (
                Control::ListBox { .. } | Control::Tree(_) | Control::IconList(_),
                Light::Bar(_)
            ) | (Control::UpDown(_) | Control::Time(_), Light::Spin(_))
                | (Control::TrackBar(_), Light::Thumb)
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Body,
    /// An edit field, with the byte index of the boundary under the pointer, resolved by `hit`
    /// while the scroll offset is to hand.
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
    /// A press on part `hit` of a memo's scrollbar: the view an arrow or
    /// the track scrolls to (in the device px the draw scrolls in), and
    /// the bar a grabbed thumb is then dragged along.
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
    /// An editable combo's path completion list ([`Form::set_completion`]): a row, or `None` on
    /// its frame or scrollbar.
    Completion(Option<usize>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub item: usize,
    pub part: Part,
    pub x: i32,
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
            band: None,
            sections: false,
            tip: LabelTip::default(),
            rendered: Rendered::default(),
            hosted: false,
            consent: false,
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

    /// Keep `p`'s look's control sizes and text size as the ones `hit`, `access` and
    /// the keys lay the controls out with. `draw` does this itself; a
    /// host that draws a copy of the form (shifted, refocused), or hits or reads
    /// [`Form::rect`] on a form not drawn yet, calls it first.
    pub fn drawn_with(&self, p: &Paint) {
        self.rendered
            .controls
            .set(p.look.controls_at_100().grown(p.text));
        self.rendered.text.set(p.text);
        self.rendered.scale.set(p.s);
        self.rendered.styled.set(p.look.lights_pointer());
        self.rendered.orbs.set(navbuttons::draws_back_orb(p.look));
    }

    /// Whether the look the form was last drawn with has the round Back button.
    pub fn back_orbs(&self) -> bool {
        self.rendered.orbs.get()
    }

    /// A memo's view as `hit` and `access` read it, at 1x: its horizontal
    /// scroll is in the device px of the last draw.
    fn memo_view_1x(&self, memo: &Memo) -> multiedit::View {
        let v = memo.view.get();
        multiedit::View {
            left: v.left / self.rendered.scale.get().max(1),
            ..v
        }
    }

    /// `to`, a view worked out at 1x from [`Form::memo_view_1x`], back in
    /// the device px the draw scrolls in. A horizontal scroll it left
    /// alone keeps its device px, which 1x would round off.
    fn memo_view_device(&self, memo: &Memo, to: multiedit::View) -> multiedit::View {
        let v = memo.view.get();
        let left = if to.left == self.memo_view_1x(memo).left {
            v.left
        } else {
            to.left * self.rendered.scale.get().max(1)
        };
        multiedit::View { left, ..to }
    }

    /// The look's control sizes at the text size of the last draw.
    pub(crate) fn controls(&self) -> ControlMetrics {
        self.rendered.controls.get()
    }

    /// Trackbar `t`'s layout in its rect `r`, grown with the text of the last draw.
    pub(crate) fn track_layout(&self, t: &TrackBar, r: Rect) -> trackbar::Layout {
        trackbar::layout_grown(t, r.x, r.y, r.width, self.units().small())
    }

    /// The text size the form was last drawn at ([`Paint::text`]). A host feeding it input
    /// measures at `units().px` of its 100% font size, as the draw did.
    pub fn units(&self) -> TextUnits {
        self.rendered.text.get()
    }

    /// Scroll each tree to its picked row as it lays out at the last draw's text size: a tree
    /// built before its look and text size were known may show fewer rows than it was built for.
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

    /// The band's rect on the surface at the last draw's text size.
    fn band_at(&self) -> Option<Rect> {
        let r = self.units().rect(self.band?);
        Some(Rect::new(
            r.x + self.origin.0,
            r.y + self.origin.1,
            r.width,
            r.height,
        ))
    }

    /// The band's client, from the form's top to the band's foot, and the band's top row, in
    /// device px at scale `s`.
    fn band_client(&self, s: i32) -> Option<(Rect, i32)> {
        let band = self.band_at()?;
        let top = self.origin.1;
        let client = Rect::new(band.x, top, band.width, band.bottom() - top);
        Some((client.scaled(s), band.y * s))
    }

    /// The paint `draw` hands the items: `p`, or with the content over the band drawn on `c`
    /// first and as the backdrop ([`Form::band`]).
    fn draw_band<'a>(&self, c: &mut Canvas, p: &Paint<'a>) -> Paint<'a> {
        match self.band_client(p.s) {
            Some((client, y)) => crate::look::widgets::draw_dialog_band(c, p, client, y),
            None => *p,
        }
    }

    /// `p` for a control a host draws over the form's content (a list beside its items): its
    /// backdrop is the content under a look with a band, as [`draw`] gives the items.
    pub fn on_content<'a>(&self, p: &Paint<'a>) -> Paint<'a> {
        match self.band_client(p.s) {
            Some((client, y)) => crate::look::widgets::on_dialog_content(p, client, y),
            None => *p,
        }
    }

    /// Whether separator item `placed` lies in the band, where the band's rule replaces it.
    fn under_rule(&self, p: &Paint, placed: Rect) -> bool {
        crate::look::widgets::dialog_banded(p)
            && self
                .band_at()
                .is_some_and(|b| (b.y..b.bottom()).contains(&placed.y))
    }
}

#[cfg(test)]
mod tests;
