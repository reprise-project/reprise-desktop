//! The Volume Control window's body: one column per line of the mixer,
//! side by side. The host picks the lines: the output device and each
//! program playing sound, or each recording device.
//!
//! The body is 225 px tall under an etched line. The output device's column
//! (with Mute all) is 135 px wide, every other 105. Each column stacks the
//! title, Balance trackbar between two speakers, vertical Volume trackbar and
//! a check box; the metrics are the consts below. A program's line with two
//! outputs or more to pick from ends in an output combo ("Default", then each
//! output) whose list opens above it, and the body grows by its row. With
//! Advanced Controls on, the first column gets an Advanced button under that
//! row and the body grows again. Columns that do not fit scroll a column at a
//! time on a scrollbar along the bottom.
//!
//! A line with no left and right to balance (a mono node) has its
//! Balance slider greyed at the centre; a line with no device behind it
//! greys whole.
//!
//! Glass lays the same parts out its own way: the output device's column in
//! a Device group box, the programs' in an Applications one (recording
//! devices in a Devices one), every column 96 px wide. A column stacks the
//! line's 32 px icon, its title wrapped on two rows (cut with "..." past
//! them), the Balance trackbar between its speakers, the vertical Volume
//! trackbar with a peak meter beside it, and a speaker button that mutes
//! (Select stays a check box, with no meter). The labels go; the metrics
//! are the `G_` consts.
//!
//! The host owns the devices and the writes: it hands the mixer its
//! [`Line`]s with [`Mixer::sync`] and acts on the [`Event`]s at once.

use std::collections::BTreeMap;

use super::columns::{self, Bar, Hover, Remap, Strip, StripEvent};
use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{ScrollHit, ScrollParts, scrollbar_hit, scrollbar_parts};
use crate::controls::combo::{self, Combo, ComboLit};
use crate::controls::form;
use crate::controls::peakmeter::{self, PeakMeter};
use crate::look::Paint;
use crate::look::widgets::{
    draw_button, draw_checkbox, draw_checkbox_disabled, draw_disabled_label,
    draw_disabled_label_tall, draw_focus_ring, draw_glyph_button, draw_group_box, draw_hscrollbar,
    draw_label, draw_trackbar, draw_vertical_trackbar,
};
use crate::pointer::Pointer;
use crate::raster::{Canvas, Rect};
use crate::shape::Glyph;
use crate::style::Part as StylePart;
use crate::text::{Align, Cut, DialogFont, TextRenderer, wrap, wrap_capped};
use crate::textedit::Caret;
use crate::theme::{TextUnits, Theme};
use crate::trackbar::{self, TrackBar};
use accesskit::{NodeId, Role};

/// Volume positions: 0 to 60, a tick every tenth.
pub const STEPS: usize = 61;
/// A [`Line::boost`] line's volume positions: on to 90, 150 %, shaded past 60.
pub const BOOST_STEPS: usize = 91;
/// Balance positions: 0 (left only) to 20 (right only), centred at 10.
pub const BALANCE_STEPS: usize = 21;
pub const BALANCE_CENTRE: usize = 10;
/// The output device's column.
pub const DEVICE_W: i32 = 135;
/// Any other column: its slot and its controls.
pub const COL_W: i32 = SLOT + 100;
/// Before a column other than the device's: 2 px clear, the 2 px etched
/// line, 1 px clear.
const SLOT: i32 = 5;
const SEP_X: i32 = 2;
/// Where the separators start: the device column's, and the others'.
const DEVICE_SEP_Y: i32 = 2;
const SEP_Y: i32 = 41;
/// The least width a window over the body keeps.
pub const MIN_W: i32 = 106;
/// The text starts this far into a column's controls.
const PAD: i32 = 6;
/// The sliders' channels centre on the line half a pixel right of this
/// many px into the controls: the device column's, and the others'.
const DEVICE_MID: i32 = 67;
const MID: i32 = 50;
const ROW_H: i32 = 13;
/// A 13 px text row puts its baseline 10 px down: each row's top.
const TITLE_Y: i32 = 11;
const UNDERLINE_Y: i32 = 31;
/// The device column's title line.
const UNDERLINE_W: i32 = 121;
const BALANCE_LABEL_Y: i32 = 41;
const BALANCE_Y: i32 = 59;
const BALANCE_W: i32 = 44;
/// The speakers at the balance trackbar's ends, their gap to its channel
/// and their drop below its top.
const SPEAKER: i32 = 16;
const SPEAKER_GAP: i32 = 8;
const SPEAKER_Y: i32 = 1;
const VOLUME_LABEL_Y: i32 = 94;
const TRACK_Y: i32 = 117;
/// The volume channel's height in a body that shows the whole column, and its least.
const TRACK_H: i32 = 75;
const MIN_TRACK_H: i32 = 40;
const CHANNEL_W: i32 = 4;
/// From the channel's bottom to the check box, and from the check row to
/// the body's bottom.
const CHECK_GAP: i32 = 11;
const BOTTOM: i32 = 9;
/// Between the check row and the Advanced button, the button, and what
/// the button's row adds to the body.
const ADVANCED_GAP: i32 = 8;
const ADVANCED_W: i32 = 83;
const ADVANCED_H: i32 = 23;
const ADVANCED_ROW: i32 = 27;
/// An output combo: its field's height and inset from the column's sides, the rows its open
/// list shows, and what its row adds to the body (it sits `ADVANCED_GAP` under the check row).
const OUTPUT_H: i32 = 21;
const OUTPUT_INSET: i32 = 4;
const OUTPUT_ROWS: usize = 8;
const OUTPUT_ROW: i32 = ADVANCED_GAP + OUTPUT_H + 5 - BOTTOM;
/// A focus ring sits this far outside the label it marks, and takes
/// this many rows more under it.
const RING_PAD: i32 = 1;
const RING_BELOW: i32 = 1;

/// Glass: the body's margin left and right, a column, and the room after the device's column
/// for its group's edge and the next group's.
const G_INSET: i32 = 8;
const G_COL_W: i32 = 96;
const G_GROUP_GAP: i32 = 16;
/// A group box's frame from the body's top, its label above that, and the frame's reach out from
/// the columns it holds.
const G_GROUP_Y: i32 = 8;
const G_LABEL_Y: i32 = 2;
const G_LABEL_X: i32 = 9;
const G_GROUP_PAD: i32 = 6;
/// A column's top from the body's top, then from that top: the icon, the title's two rows, the
/// balance trackbar and the volume trackbar.
const G_TOP: i32 = 20;
const G_ICON: i32 = 32;
const G_NAME_Y: i32 = 38;
const G_NAME_PAD: i32 = 4;
const G_BALANCE_Y: i32 = 70;
const G_TRACK_Y: i32 = 98;
const G_TRACK_H: i32 = 100;
/// The peak meter's gap right of the volume trackbar.
const G_METER_GAP: i32 = 2;
/// The mute button under the volume trackbar, its glyph, and the body under it.
const G_MUTE_GAP: i32 = 8;
const G_MUTE_W: i32 = 30;
const G_MUTE_H: i32 = 26;
const G_SPEAKER: i32 = 16;
const G_BOTTOM: i32 = 18;

pub fn balance() -> String {
    tr!("mixer-balance")
}
pub fn volume() -> String {
    tr!("mixer-volume")
}
pub fn advanced() -> String {
    tr!("mixer-advanced")
}
/// An output combo's first row: the program follows the default output.
pub fn default() -> String {
    tr!("mixer-default")
}
/// Glass's group boxes: the output device's, the programs', the recording devices'.
pub fn group(check: Check) -> String {
    match check {
        Check::MuteAll => tr!("mixer-group-device"),
        Check::Mute => tr!("mixer-group-applications"),
        Check::Select => tr!("mixer-group-devices"),
    }
}

/// What a column's check box stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// The output device's mute, which silences every program.
    MuteAll,
    /// A program's own mute.
    Mute,
    /// The recording device's pick: the one programs record from.
    Select,
}

impl Check {
    pub fn label(self) -> String {
        match self {
            Check::MuteAll => tr!("mixer-mute-all"),
            Check::Mute => tr!("mixer-mute"),
            Check::Select => tr!("mixer-select"),
        }
    }
}

/// One line as the host hands it over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// What the host knows the line by; [`Event`]s carry it.
    pub key: String,
    pub title: String,
    /// The volume position, 0 to `STEPS - 1`, or to `BOOST_STEPS - 1` with `boost`.
    pub volume: usize,
    /// The balance position, 0 to `BALANCE_STEPS - 1`; `None` for a line
    /// with nothing to balance.
    pub balance: Option<usize>,
    pub check: Check,
    pub checked: bool,
    /// False with no device behind it: the column greys.
    pub live: bool,
    /// The volume may go past 100 %.
    pub boost: bool,
    /// A program's output pick; a combo shows with two outputs or more.
    pub output: Option<Route>,
}

/// The outputs a program's line picks from, and the one it plays to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Route {
    pub outputs: Vec<String>,
    /// An index into `outputs`; `None` follows the default output.
    pub picked: Option<usize>,
}

impl Route {
    /// The combo's rows, [`DEFAULT`] first, and its pick among them.
    fn rows(&self) -> (Vec<String>, Option<usize>) {
        let rows = std::iter::once(default().to_string())
            .chain(self.outputs.iter().cloned())
            .collect();
        (rows, Some(self.picked.map_or(0, |i| i + 1)))
    }

    fn combo(&self) -> Option<Combo> {
        let (rows, picked) = self.rows();
        (self.outputs.len() > 1).then(|| Combo::names(&rows, picked, OUTPUT_ROWS))
    }
}

/// One column's state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub key: String,
    pub title: String,
    pub balance: TrackBar,
    pub volume: TrackBar,
    pub check: Check,
    pub checked: bool,
    pub live: bool,
    pub route: Option<Route>,
    /// The output combo `route` shows.
    pub output: Option<Combo>,
}

impl Column {
    fn new(l: &Line) -> Column {
        let count = if l.boost { BOOST_STEPS } else { STEPS };
        let mut volume = TrackBar::new(l.volume, count)
            .paged(12, 10)
            .boosted(l.boost.then_some(STEPS - 1));
        volume.enabled = l.live;
        let mut balance =
            TrackBar::new(l.balance.unwrap_or(BALANCE_CENTRE), BALANCE_STEPS).paged(5, 10);
        balance.enabled = l.live && l.balance.is_some();
        Column {
            key: l.key.clone(),
            title: l.title.clone(),
            balance,
            volume,
            check: l.check,
            checked: l.checked,
            live: l.live,
            route: l.output.clone(),
            output: l.output.as_ref().and_then(Route::combo),
        }
    }
}

/// What the keyboard is on. Column parts carry the column's index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Balance(usize),
    Volume(usize),
    Check(usize),
    Output(usize),
    Advanced,
}

/// The parts the pointer can light or hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Balance(usize),
    Volume(usize),
    Check(usize),
    Output(usize),
    Advanced,
    Bar(ScrollHit),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    /// Line `.0`'s volume trackbar moved to this position.
    Volume(String, usize),
    /// Line `.0`'s balance trackbar moved to this position.
    Balance(String, usize),
    /// Line `.0`'s check box flipped to this.
    Check(String, bool),
    /// The Advanced button was pressed.
    Advanced,
    /// Line `.0` moves to this output, an index into its [`Route::outputs`]; `None` follows the
    /// default.
    Output(String, Option<usize>),
}

pub struct Mixer {
    pub columns: Vec<Column>,
    /// The host's speaker icon ([`speaker_px`], facing right) for the balance
    /// trackbar's ends; `None` leaves them empty.
    pub speaker: Option<Canvas>,
    /// Glass: each line's 32 px icon, by [`Line::key`].
    pub icons: BTreeMap<String, Canvas>,
    /// Glass: each metered line's peak level (0 to 1), by [`Line::key`]; a line without one
    /// shows no meter.
    pub levels: BTreeMap<String, f64>,
    /// Advanced Controls is on: the first column has its button.
    pub advanced: bool,
    /// The first column shown.
    pub first: usize,
    pub focus: Focus,
    /// Whether a key has been pressed: only then is the focus ring drawn.
    pub cues: bool,
    pub ptr: Pointer<Part>,
    hover: Hover,
}

/// Where one column's parts go.
#[derive(Clone, Debug)]
pub struct ColumnLayout {
    /// The column's controls, less its slot, down to the scrollbar.
    pub rect: Rect,
    /// Glass: the line's icon.
    pub icon: Option<Rect>,
    /// One text row; two under Glass, which wraps the title.
    pub title: Rect,
    /// The etched line under the output device's title.
    pub underline: Option<Rect>,
    pub balance_label: Rect,
    pub balance: trackbar::Layout,
    /// The speakers left and right of the balance trackbar.
    pub speakers: [Rect; 2],
    pub volume_label: Rect,
    pub volume: trackbar::Layout,
    /// The check box, or under Glass a Mute or Mute all line's speaker button; `check_label`
    /// is then the button too.
    pub check: Rect,
    pub check_label: Rect,
    /// Whether the check is a speaker button.
    pub button: bool,
    /// Glass: the peak meter right of the volume trackbar.
    pub meter: Option<Rect>,
    /// The output combo, its list above it.
    pub output: Option<combo::Layout>,
    /// The etched line in its slot; `None` on the first column shown.
    pub separator: Option<Rect>,
}

/// A Glass group box round the shown columns of one kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub frame: Rect,
    pub label: Rect,
    pub title: String,
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub body: Rect,
    /// One per column; `None` for a column scrolled out of view.
    pub columns: Vec<Option<ColumnLayout>>,
    /// Where each column scrolled out of view would lie, left or right of the body; `None` for
    /// a shown column. Only `access` reads them.
    pub beyond: Vec<Option<ColumnLayout>>,
    /// Where the shown columns lie: the body above the scrollbar, as wide as they are.
    pub view: Rect,
    /// The etched line the titles of the columns but the device's share.
    pub title_line: Option<Rect>,
    /// The first column's Advanced button, when it shows.
    pub advanced: Option<Rect>,
    /// How many columns fit side by side.
    pub shown: usize,
    /// Glass's group boxes, left to right.
    pub groups: Vec<Group>,
    pub bar: Option<Rect>,
    /// The look's shortest scrollbar thumb.
    pub bar_thumb_min: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Balance(usize, trackbar::Hit),
    Volume(usize, trackbar::Hit),
    /// A column's check box or its label.
    Check(usize),
    Output(usize, combo::Hit),
    Advanced,
    /// A column, on nothing that acts.
    Column(usize),
    Bar(ScrollHit),
    Body,
    Outside,
}

/// The layout's lengths at the text size: the columns, their text rows, the channels, the
/// Advanced button and Glass's mute button with its speaker grow with the text, and the thumbs
/// and the balance speakers by their whole multiple; the slots, the etched lines and the
/// channel's width keep their size. The check box and the scrollbar come from
/// [`Theme::controls`].
#[derive(Clone, Copy, Debug)]
struct Dims {
    u: TextUnits,
    glass: bool,
    /// The body's margin left and right of the columns.
    inset: i32,
    /// Glass: where the columns start under the body's top.
    top: i32,
    device_w: i32,
    col_w: i32,
    min_w: i32,
    pad: i32,
    device_mid: i32,
    mid: i32,
    row_h: i32,
    title_y: i32,
    underline_y: i32,
    underline_w: i32,
    sep_y: i32,
    balance_label_y: i32,
    balance_y: i32,
    balance_w: i32,
    volume_label_y: i32,
    track_y: i32,
    track_h: i32,
    min_track_h: i32,
    check_gap: i32,
    /// The check row's height: a text row, or Glass's mute button.
    check_h: i32,
    body_h: i32,
    advanced_gap: i32,
    advanced_w: i32,
    advanced_h: i32,
    advanced_row: i32,
    output_h: i32,
    output_inset: i32,
    output_row: i32,
    /// [`TextUnits::small`]: how many times their 100% size the trackbars draw.
    small: i32,
}

impl Dims {
    fn new(theme: &Theme) -> Dims {
        let u = theme.text;
        let l = |v| u.len(v);
        let (track_y, track_h, check_gap, row_h) = (l(TRACK_Y), l(TRACK_H), l(CHECK_GAP), l(ROW_H));
        let classic = Dims {
            u,
            glass: false,
            inset: 0,
            top: 0,
            check_h: row_h,
            small: u.small(),
            device_w: l(DEVICE_W),
            col_w: SLOT + l(COL_W - SLOT),
            min_w: l(MIN_W),
            pad: l(PAD),
            device_mid: l(DEVICE_MID),
            mid: l(MID),
            row_h,
            title_y: l(TITLE_Y),
            underline_y: l(UNDERLINE_Y),
            underline_w: l(UNDERLINE_W),
            sep_y: l(SEP_Y),
            balance_label_y: l(BALANCE_LABEL_Y),
            balance_y: l(BALANCE_Y),
            balance_w: l(BALANCE_W),
            volume_label_y: l(VOLUME_LABEL_Y),
            track_y,
            track_h,
            min_track_h: l(MIN_TRACK_H),
            check_gap,
            body_h: track_y + track_h + check_gap + row_h + l(BOTTOM),
            advanced_gap: l(ADVANCED_GAP),
            advanced_w: l(ADVANCED_W),
            advanced_h: l(ADVANCED_H),
            advanced_row: l(ADVANCED_ROW),
            output_h: l(OUTPUT_H),
            output_inset: l(OUTPUT_INSET),
            output_row: l(OUTPUT_ROW),
        };
        if theme.glass().is_none() {
            return classic;
        }
        let (top, track_y, track_h) = (l(G_TOP), l(G_TRACK_Y), l(G_TRACK_H));
        let (check_gap, check_h) = (l(G_MUTE_GAP), l(G_MUTE_H));
        let col_w = l(G_COL_W);
        Dims {
            glass: true,
            inset: l(G_INSET),
            top,
            device_w: col_w + l(G_GROUP_GAP),
            col_w,
            min_w: col_w + 2 * l(G_INSET),
            pad: l(G_NAME_PAD),
            mid: col_w / 2,
            device_mid: col_w / 2,
            balance_y: l(G_BALANCE_Y),
            track_y,
            track_h,
            check_gap,
            check_h,
            body_h: top + track_y + track_h + check_gap + check_h + l(G_BOTTOM),
            output_row: classic.advanced_gap + classic.output_h,
            advanced_row: classic.advanced_gap + classic.advanced_h,
            ..classic
        }
    }

    /// Under the check rows: the output combos' row when a column has one, then the Advanced
    /// button's when it shows.
    fn below(&self, advanced: bool, outputs: bool) -> i32 {
        i32::from(outputs) * self.output_row + i32::from(advanced) * self.advanced_row
    }

    /// A column's width, with its slot.
    fn extent(&self, c: &Column) -> i32 {
        if is_device(c) {
            self.device_w
        } else {
            self.col_w
        }
    }
}

/// Whether a column is the output device's, which has its own width.
fn is_device(c: &Column) -> bool {
    c.check == Check::MuteAll
}

/// The body width under `theme` that shows the output device's column (with `device`) and
/// `others` more side by side, and at least [`min_width`].
fn width(device: bool, others: usize, d: &Dims) -> i32 {
    (2 * d.inset + i32::from(device) * d.device_w + others as i32 * d.col_w).max(d.min_w)
}

/// The least width a window over the body keeps under `theme`.
pub fn min_width(theme: &Theme) -> i32 {
    Dims::new(theme).min_w
}

/// Whether a column shows an output combo, which adds its row to the body.
fn has_outputs(m: &Mixer) -> bool {
    m.columns.iter().any(|c| c.output.is_some())
}

/// Column `col`'s parts, its controls from `x` in a body from `y`, the
/// volume channel `track_h` tall and the column `h` tall. An output list
/// opens above its combo inside `body`.
#[expect(clippy::too_many_arguments)]
fn column_layout(
    col: &Column,
    text: &TextRenderer,
    px: u32,
    cm: &crate::metrics::ControlMetrics,
    d: &Dims,
    x: i32,
    y: i32,
    track_h: i32,
    h: i32,
    body: Rect,
) -> ColumnLayout {
    if d.glass {
        return glass_column_layout(col, text, px, cm, d, (x, y), track_h, h, body);
    }
    let device = is_device(col);
    let (w, mid) = if device {
        (d.device_w, d.device_mid)
    } else {
        (d.col_w - SLOT, d.mid)
    };
    let label_w = w - 2 * d.pad;
    let check_y = y + d.track_y + track_h + d.check_gap;
    let check_w = text.measure(&col.check.label(), false, px);
    let k = d.small;
    // The channels run from a pixel left of the centre line, `k` grown.
    let channel_x = x + mid - k;
    let balance_x = channel_x + k * CHANNEL_W / 2 - d.balance_w / 2;
    let thumb = cm.vtrack_thumb;
    let row = |top: i32, w: i32| Rect::new(x + d.pad, y + top, w, d.row_h);
    let output = col.output.as_ref().map(|c| {
        let field = Rect::new(
            x + d.output_inset,
            check_y + d.row_h + d.advanced_gap,
            w - 2 * d.output_inset,
            d.output_h,
        );
        let mut cl = combo::layout_rows(c, field, cm, cm.list_row);
        combo::list_above(c, &mut cl, body, text, px);
        cl
    });
    ColumnLayout {
        rect: Rect::new(x, y, w, h),
        title: row(d.title_y, label_w),
        underline: device.then(|| Rect::new(x + d.pad, y + d.underline_y, d.underline_w, 2)),
        balance_label: row(d.balance_label_y, label_w),
        balance: trackbar::layout_grown(&col.balance, balance_x, y + d.balance_y, d.balance_w, k),
        speakers: speakers(balance_x, y + d.balance_y, d.balance_w, k),
        volume_label: row(d.volume_label_y, label_w),
        volume: trackbar::layout_vertical_with(
            &col.volume,
            channel_x - k * ((trackbar::vertical_width(thumb) - CHANNEL_W) / 2),
            y + d.track_y,
            track_h,
            thumb,
            k,
        ),
        check: Rect::new(
            x + d.pad,
            check_y + (d.row_h - ROW_H) / 2 - cm.glyph_growth(cm.check) / 2,
            cm.check,
            cm.check,
        ),
        check_label: Rect::new(x + d.pad + cm.check_label, check_y, check_w, d.row_h),
        button: false,
        meter: None,
        icon: None,
        output,
        separator: None,
    }
}

/// The meter `col` shows at `level`: greyed while its line is muted or has no device.
fn column_meter(col: &Column, cl: &ColumnLayout, level: f64) -> PeakMeter {
    PeakMeter {
        level,
        hold: None,
        enabled: col.live && !(cl.button && col.checked),
    }
}

/// A Glass column icon's edge at the text size `u`, which the host loads the icons at.
pub fn icon_px(u: TextUnits) -> i32 {
    u.icon(G_ICON)
}

/// The balance speakers' edge at the text size `u`, which the host loads the speaker at: they
/// grow by the thumbs' whole multiple.
pub fn speaker_px(u: TextUnits) -> i32 {
    u.small() * SPEAKER
}

/// The speakers left and right of a balance trackbar at `x`, `w` wide, whose top is `y`.
fn speakers(x: i32, y: i32, w: i32, k: i32) -> [Rect; 2] {
    let (edge, gap) = (k * SPEAKER, k * SPEAKER_GAP);
    let y = y + k * SPEAKER_Y;
    [
        Rect::new(x - gap - edge, y, edge, edge),
        Rect::new(x + w + gap, y, edge, edge),
    ]
}

/// [`column_layout`] under Glass: icon, two title rows, balance, volume with the meter beside it,
/// then the mute button (or Select's check box), centred in the column.
#[expect(clippy::too_many_arguments)]
fn glass_column_layout(
    col: &Column,
    text: &TextRenderer,
    px: u32,
    cm: &crate::metrics::ControlMetrics,
    d: &Dims,
    (x, y): (i32, i32),
    track_h: i32,
    h: i32,
    body: Rect,
) -> ColumnLayout {
    let l = |v| d.u.len(v);
    let w = d.col_w;
    let top = y + d.top;
    let cx = x + w / 2;
    let icon = icon_px(d.u);
    let k = d.small;
    let channel_x = x + d.mid - k;
    let balance_x = channel_x + k * CHANNEL_W / 2 - d.balance_w / 2;
    let thumb = cm.vtrack_thumb;
    // A recording device's line is not metered: its trackbar takes the middle alone.
    let button = col.check != Check::Select;
    let (meter_w, gap) = match button {
        true => (k * peakmeter::WIDTH, k * G_METER_GAP),
        false => (0, 0),
    };
    let track_w = k * trackbar::vertical_width(thumb);
    let track_x = cx - (track_w + gap + meter_w) / 2;
    let volume =
        trackbar::layout_vertical_with(&col.volume, track_x, top + d.track_y, track_h, thumb, k);
    let meter = button.then(|| {
        let x = track_x + track_w + gap;
        Rect::new(x, volume.channel.y, meter_w, volume.channel.height)
    });
    let check_y = top + d.track_y + track_h + d.check_gap;
    let (check, check_label) = if button {
        let (bw, bh) = (l(G_MUTE_W), d.check_h);
        let r = Rect::new(cx - bw / 2, check_y, bw, bh);
        (r, r)
    } else {
        let row_y = check_y + (d.check_h - d.row_h) / 2;
        let check_w = text.measure(&col.check.label(), false, px);
        let box_y = row_y + (d.row_h - ROW_H) / 2 - cm.glyph_growth(cm.check) / 2;
        (
            Rect::new(x + d.pad, box_y, cm.check, cm.check),
            Rect::new(x + d.pad + cm.check_label, row_y, check_w, d.row_h),
        )
    };
    let output = col.output.as_ref().map(|c| {
        let field = Rect::new(
            x + d.output_inset,
            check_y + d.check_h + d.advanced_gap,
            w - 2 * d.output_inset,
            d.output_h,
        );
        let mut cl = combo::layout_rows(c, field, cm, cm.list_row);
        combo::list_above(c, &mut cl, body, text, px);
        cl
    });
    ColumnLayout {
        rect: Rect::new(x, y, w, h),
        icon: Some(Rect::new(cx - icon / 2, top, icon, icon)),
        title: Rect::new(x + d.pad, top + l(G_NAME_Y), w - 2 * d.pad, 2 * d.row_h),
        underline: None,
        balance_label: Rect::new(x, top, 0, 0),
        balance: trackbar::layout_grown(&col.balance, balance_x, top + d.balance_y, d.balance_w, k),
        speakers: speakers(balance_x, top + d.balance_y, d.balance_w, k),
        volume_label: Rect::new(x, top, 0, 0),
        volume,
        check,
        check_label,
        button,
        meter,
        output,
        separator: None,
    }
}

/// How many columns from `first` fit side by side in `w`: at least one.
fn fitting(m: &Mixer, d: &Dims, first: usize, w: i32) -> usize {
    let mut used = 0;
    let mut n = 0;
    for c in m.columns.iter().skip(first) {
        used += d.extent(c);
        if used > w && n > 0 {
            break;
        }
        n += 1;
    }
    n.max(1)
}

/// The first column shown when the last one is: as far right as the
/// columns scroll.
fn last_first_at(m: &Mixer, d: &Dims, w: i32) -> usize {
    let mut used = 0;
    let mut first = m.columns.len();
    for c in m.columns.iter().rev() {
        used += d.extent(c);
        if used > w && first < m.columns.len() {
            break;
        }
        first -= 1;
    }
    first
}

/// Lay the mixer out in `body`, grown by the theme's text units.
pub fn layout(m: &Mixer, theme: &Theme, text: &TextRenderer, body: Rect) -> Layout {
    let text = text.dialog(DialogFont::ShellDlg);
    let px = theme.fonts.size_px;
    let cm = theme.controls();
    let d = Dims::new(theme);
    let room = body.width - 2 * d.inset;
    let scrolls = m.columns.len() > fitting(m, &d, 0, room);
    let first = m.first.min(last_first_at(m, &d, room));
    let shown = fitting(m, &d, first, room).min(m.columns.len().saturating_sub(first));
    let bar_h = if scrolls { cm.scroll } else { 0 };
    let h = body.height - bar_h;
    let outputs = has_outputs(m);
    let track_h = (h - (d.body_h - d.track_h) - d.below(m.advanced, outputs)).max(d.min_track_h);
    let mut x = body.x + d.inset - m.columns[..first].iter().map(|c| d.extent(c)).sum::<i32>();
    let mut prev_device = None;
    let mut columns = Vec::with_capacity(m.columns.len());
    let mut beyond = Vec::with_capacity(m.columns.len());
    let mut right = body.x;
    for (i, c) in m.columns.iter().enumerate() {
        let left = x;
        x += d.extent(c);
        let device = is_device(c);
        let controls = if device || d.glass { left } else { left + SLOT };
        let mut cl = column_layout(c, text, px, &cm, &d, controls, body.y, track_h, h, body);
        if i < first || i >= first + shown {
            columns.push(None);
            beyond.push(Some(cl));
            continue;
        }
        if !device
            && !d.glass
            && let Some(after_device) = prev_device
        {
            let top = if after_device { DEVICE_SEP_Y } else { d.sep_y };
            cl.separator = Some(Rect::new(left + SEP_X, body.y + top, 2, h - top));
        }
        prev_device = Some(device);
        right = x;
        columns.push(Some(cl));
        beyond.push(None);
    }
    let title_line = (columns.iter().flatten())
        .find(|cl| cl.underline.is_none())
        .filter(|_| !d.glass)
        .map(|cl| {
            Rect::new(
                cl.title.x,
                body.y + d.underline_y,
                body.right() - cl.title.x,
                2,
            )
        });
    let advanced = match columns.first() {
        Some(Some(cl)) if m.advanced => Some(Rect::new(
            match d.glass {
                true => cl.rect.x + (cl.rect.width - d.advanced_w) / 2,
                false => cl.check.x,
            },
            cl.check_label.bottom() + d.advanced_gap + i32::from(outputs) * d.output_row,
            d.advanced_w,
            d.advanced_h,
        )),
        _ => None,
    };
    let groups = match d.glass {
        true => groups(m, &columns, &d, text, px, body.y, h),
        false => Vec::new(),
    };
    Layout {
        body,
        columns,
        beyond,
        view: Rect::new(
            body.x,
            body.y,
            (right + d.inset - body.x).min(body.width),
            h,
        ),
        title_line,
        advanced,
        shown,
        groups,
        bar: scrolls.then(|| Rect::new(body.x, body.bottom() - cm.scroll, body.width, cm.scroll)),
        bar_thumb_min: cm.thumb_min,
    }
}

/// Glass's group boxes: one round each run of shown columns of a kind, from `y`, `h` tall.
fn groups(
    m: &Mixer,
    columns: &[Option<ColumnLayout>],
    d: &Dims,
    text: &TextRenderer,
    px: u32,
    y: i32,
    h: i32,
) -> Vec<Group> {
    let l = |v| d.u.len(v);
    let mut out: Vec<(Check, i32, i32)> = Vec::new();
    for (col, cl) in m.columns.iter().zip(columns) {
        let Some(cl) = cl else { continue };
        match out.last_mut() {
            Some((kind, _, right)) if *kind == col.check => *right = cl.rect.right(),
            _ => out.push((col.check, cl.rect.x, cl.rect.right())),
        }
    }
    let pad = l(G_GROUP_PAD);
    let top = y + l(G_GROUP_Y);
    let bottom = y + h - (l(G_BOTTOM) - pad);
    out.into_iter()
        .map(|(kind, left, right)| {
            let frame = Rect::new(left - pad, top, right - left + 2 * pad, bottom - top);
            let title = group(kind);
            let label = Rect::new(
                frame.x + l(G_LABEL_X),
                y + l(G_LABEL_Y),
                text.measure(&title, false, px),
                d.row_h,
            );
            Group {
                frame,
                label,
                title,
            }
        })
        .collect()
}

fn bar_parts(m: &Mixer, lay: &Layout, bar: Rect) -> ScrollParts {
    scrollbar_parts(
        bar,
        1,
        m.first,
        lay.shown,
        m.columns.len(),
        true,
        lay.bar_thumb_min,
    )
}

pub fn hit(m: &Mixer, lay: &Layout, x: i32, y: i32) -> Hit {
    // An open list lies over the columns.
    if let Some(i) = m.open_list()
        && let (Some(c), Some(cl)) = (m.output(i), lay.output(i))
        && let Some(h) = combo::hit(c, cl, x, y)
    {
        return Hit::Output(i, h);
    }
    if !lay.body.contains(x, y) {
        return Hit::Outside;
    }
    if let Some(bar) = lay.bar
        && bar.contains(x, y)
        && let Some(h) = scrollbar_hit(&bar_parts(m, lay, bar), x, y, true)
    {
        return Hit::Bar(h);
    }
    if lay.advanced.is_some_and(|r| r.contains(x, y)) {
        return Hit::Advanced;
    }
    for (i, cl) in lay.columns.iter().enumerate() {
        let Some(cl) = cl else { continue };
        if let Some(h) = trackbar::hit(&cl.balance, x, y) {
            return Hit::Balance(i, h);
        }
        if let Some(h) = trackbar::hit(&cl.volume, x, y) {
            return Hit::Volume(i, h);
        }
        let row = Rect::new(
            cl.check.x,
            cl.check_label.y,
            cl.check_label.right() - cl.check.x,
            cl.check_label.height,
        );
        if row.contains(x, y) {
            return Hit::Check(i);
        }
        if let (Some(c), Some(ol)) = (m.output(i), &cl.output)
            && let Some(h) = combo::hit(c, ol, x, y)
        {
            return Hit::Output(i, h);
        }
        if Rect::new(cl.rect.x, lay.body.y, cl.rect.width, lay.body.height).contains(x, y) {
            return Hit::Column(i);
        }
    }
    Hit::Body
}

/// The body: the face, the line along its top, each shown column with
/// its separator, the title lines, the Advanced button and the
/// scrollbar, then an open output list over them. The focus ring shows
/// once a key was pressed.
pub fn draw(c: &mut Canvas, theme: &Theme, text: &TextRenderer, m: &Mixer, lay: &Layout) {
    m.hover.styled.set(theme.look.lights_pointer());
    let text = text.dialog(DialogFont::ShellDlg);
    let p = &Paint {
        s: 1,
        ..theme.paint()
    };
    let cs = p.cs;
    let px = theme.fonts.size_px;
    let b = lay.body;
    c.fill_rect(b, cs.button_face);
    if theme.glass().is_none() {
        c.etched_hline_t(b.x, b.right(), b.y, cs, 1);
    }
    for g in &lay.groups {
        let label = text.line_box(g.label, false, px);
        draw_group_box(c, text, p, g.frame, label, &g.title, true, px);
    }
    // Titles are told apart across every column, scrolled out or not, so one keeps its cut as
    // its twin scrolls in and out of view.
    let placed = |i: usize| lay.columns[i].as_ref().or(lay.beyond[i].as_ref());
    let rows: Vec<(&str, i32)> = (m.columns.iter().enumerate())
        .filter_map(|(i, col)| Some((col, placed(i)?)))
        .filter(|(_, cl)| cl.icon.is_none())
        .map(|(col, cl)| (col.title.as_str(), cl.title.width))
        .collect();
    let mut rows = text.ellipsize_apart(&rows, false, px).into_iter();
    for (i, col) in m.columns.iter().enumerate() {
        let Some(cl) = placed(i) else { continue };
        let row = cl.icon.is_none().then(|| rows.next()).flatten();
        if let Some(cl) = &lay.columns[i] {
            draw_column(c, text, p, m, i, col, cl, row, px);
        }
    }
    if let Some(r) = lay.title_line {
        c.etched_hline_t(r.x, r.right(), r.y, cs, 1);
    }
    if let Some(r) = lay.advanced {
        let live = m.first_live();
        let focus = m.cues && m.focus == Focus::Advanced;
        draw_button(
            c,
            text,
            p,
            r,
            &advanced(),
            false,
            m.ptr.of(Part::Advanced),
            live,
            focus,
            px,
        );
    }
    if let Some(bar) = lay.bar {
        let lit = match m.ptr.lit() {
            Some((Part::Bar(h), how)) => Some((h, how)),
            _ => None,
        };
        draw_hscrollbar(c, p, bar, m.first, lay.shown, m.columns.len(), lit);
    }
    if let Some(i) = m.open_list()
        && let (Some(combo), Some(cl)) = (m.output(i), lay.output(i))
    {
        combo::draw_list_rows(
            c,
            text,
            p,
            &combo.items,
            combo.open,
            combo.top,
            combo.rows,
            cl.list,
            cl.scrollbar,
            None,
            px,
            cl.row_h,
        );
    }
}

impl Layout {
    /// Column `i`'s output combo, when it is shown and has one.
    fn output(&self, i: usize) -> Option<&combo::Layout> {
        self.columns.get(i)?.as_ref()?.output.as_ref()
    }
}

/// The focus ring round a balance trackbar: 8 px out from its channel's
/// ends, from 2 px over the thumb to the ticks' last row.
fn balance_ring(t: &trackbar::Layout) -> Rect {
    Rect::new(
        t.channel.x - 8,
        t.bounds.y - 2,
        t.channel.width + 16,
        t.bounds.height + 2,
    )
}

/// The focus ring round a volume trackbar: 8 px over and under its
/// channel, from 5 px left of the ticks to 9 px right of them.
fn volume_ring(t: &trackbar::Layout) -> Rect {
    Rect::new(
        t.bounds.x - 5,
        t.channel.y - 8,
        t.bounds.width + 14,
        t.channel.height + 16,
    )
}

/// The focus ring round a check box's label.
fn check_ring(label: Rect) -> Rect {
    let r = label.inset(-RING_PAD);
    Rect::new(r.x, r.y, r.width, r.height + RING_BELOW)
}

/// Glass's title rows for `title` `w` px wide: wrapped on two, each cut with "..." to fit, and
/// whether anything of the title is left out.
fn title_lines(text: &TextRenderer, title: &str, w: i32, px: u32) -> (Vec<Cut<'static>>, bool) {
    let text = text.lang_of(title);
    let whole = wrap(text, title, w, px);
    let mut lines = wrap_capped(text, title, w, px, false, 2);
    let mut cut = whole.len() > 2;
    for line in &mut lines {
        if text.cuts(&line.text, w, false, px) {
            *line = text.ellipsize(&line.text, w, false, px).into_owned();
            cut = true;
        }
    }
    (lines, cut)
}

/// The whole title of the column whose title rows hold (`x`, `y`), when it is cut to fit: the
/// host shows it in a tip once the pointer rests there. `None` elsewhere and while an output list
/// is open.
pub fn cut_title(
    m: &Mixer,
    theme: &Theme,
    text: &TextRenderer,
    lay: &Layout,
    x: i32,
    y: i32,
) -> Option<(usize, String)> {
    if m.open_list().is_some() {
        return None;
    }
    let text = text.dialog(DialogFont::ShellDlg);
    let px = theme.fonts.size_px;
    let (i, cl) = (lay.columns.iter().enumerate())
        .find_map(|(i, cl)| Some((i, cl.as_ref()?)).filter(|(_, cl)| cl.title.contains(x, y)))?;
    let col = &m.columns[i];
    let cut = match cl.icon {
        Some(_) => title_lines(text, &col.title, cl.title.width, px).1,
        None => text.cuts(&col.title, cl.title.width, false, px),
    };
    cut.then(|| (i, col.title.clone()))
}

/// A label in its column, greyed with `live` off.
#[expect(clippy::too_many_arguments)]
fn column_label(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    label: &str,
    live: bool,
    part: Option<StylePart>,
    px: u32,
) {
    if live {
        draw_label(c, text, p, r, label, p.cs.button_text, Align::Left, px);
    } else {
        draw_disabled_label(c, text, p, r, label, Align::Left, px, part);
    }
}

/// Column `i`: its separator, its title cut to the column (and the
/// device's line under it), the two labelled trackbars, the check row,
/// and the focus ring on whichever part has the focus. `row` is the title cut to one row, for
/// a column without an icon.
#[expect(clippy::too_many_arguments)]
fn draw_column(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    m: &Mixer,
    i: usize,
    col: &Column,
    cl: &ColumnLayout,
    row: Option<Cut>,
    px: u32,
) {
    let cs = p.cs;
    let live = col.live;
    if let Some(s) = cl.separator {
        c.etched_vline_t(s.x, s.y, s.bottom(), cs, 1);
    }
    if let Some(u) = cl.underline {
        c.etched_divider_t(u.x, u.right() - 1, u.y, cs, 1);
    }
    if let (Some(r), Some(icon)) = (cl.icon, m.icons.get(&col.key)) {
        let (x, y) = (r.x + (r.width - icon.width as i32) / 2, r.y);
        match live {
            true => c.blit_over(x, y, icon),
            false => c.blit_over_faded(x, y, icon, 1, 2),
        }
    }
    // A line's title is plain text: an `&` in a program's name is no
    // access key.
    let (lines, align) = match cl.icon {
        Some(_) => (
            title_lines(text, &col.title, cl.title.width, px).0,
            Align::Center,
        ),
        None => (
            vec![row.unwrap_or_else(|| text.ellipsize(&col.title, cl.title.width, false, px))],
            Align::Left,
        ),
    };
    let row_h = cl.title.height / if cl.icon.is_some() { 2 } else { 1 };
    let top = cl.icon.map_or(cl.rect.y, |r| r.bottom());
    for (n, line) in lines.iter().enumerate() {
        let row = Rect::new(
            cl.title.x,
            cl.title.y + n as i32 * row_h,
            cl.title.width,
            row_h,
        );
        let title_r = text.line_box(row, false, px);
        let room = Rect::new(title_r.x, top, title_r.width, title_r.bottom() - top);
        let text = text.pinned(line.lang);
        if live {
            let ink = cs.button_text;
            text.draw_tall(c, title_r, room, &line.text, false, ink, align, px);
        } else {
            let plain = crate::text::escape_mnemonic(&line.text);
            draw_disabled_label_tall(c, text, p, title_r, room, &plain, align, px, None);
        }
    }
    let balanced = col.balance.enabled;
    if cl.balance_label.width > 0 {
        column_label(c, text, p, cl.balance_label, &balance(), balanced, None, px);
    }
    if let Some(right) = &m.speaker {
        for (r, icon) in cl.speakers.into_iter().zip([&right.mirrored(), right]) {
            let x = r.x + (r.width - icon.width as i32) / 2;
            let y = r.y + (r.height - icon.height as i32) / 2;
            if balanced {
                c.blit_over(x, y, icon);
            } else {
                c.blit_over_faded(x, y, icon, 1, 2);
            }
        }
    }
    let focused = |f: Focus| m.cues && m.focus == f;
    draw_trackbar(
        c,
        p,
        &cl.balance,
        balanced,
        focused(Focus::Balance(i)),
        m.ptr.of(Part::Balance(i)),
    );
    if cl.volume_label.width > 0 {
        column_label(c, text, p, cl.volume_label, &volume(), live, None, px);
    }
    draw_vertical_trackbar(
        c,
        p,
        &cl.volume,
        live,
        focused(Focus::Volume(i)),
        m.ptr.of(Part::Volume(i)),
    );
    if let (Some(r), Some(&level)) = (cl.meter, m.levels.get(&col.key)) {
        let meter = column_meter(col, cl, level);
        peakmeter::draw(c, p, &meter, &peakmeter::layout(r));
    }
    if cl.button {
        let glyph = match col.checked {
            true => Glyph::SpeakerMuted,
            false => Glyph::Speaker,
        };
        let ptr = m.ptr.of(Part::Check(i));
        let focus = focused(Focus::Check(i)) && live;
        draw_glyph_button(
            c,
            text,
            p,
            cl.check,
            (glyph, p.text.icon(G_SPEAKER)),
            live,
            ptr,
            focus,
            px,
        );
    } else {
        if live {
            draw_checkbox(c, p, cl.check, col.checked, m.ptr.of(Part::Check(i)));
        } else {
            draw_checkbox_disabled(c, p, cl.check, col.checked);
        }
        column_label(
            c,
            text,
            p,
            cl.check_label,
            &col.check.label(),
            live,
            Some(StylePart::CheckBox),
            px,
        );
    }
    if let (Some(combo), Some(ol)) = (&col.output, &cl.output) {
        let lit = m.ptr.of(Part::Output(i));
        combo::draw(
            c,
            text,
            p,
            combo,
            ol,
            m.focus == Focus::Output(i),
            m.cues,
            Caret::default(),
            ComboLit {
                frame: lit,
                drop: lit,
            },
            px,
        );
    }
    if m.cues && live {
        let ring = match m.focus {
            Focus::Balance(f) if f == i => Some(balance_ring(&cl.balance)),
            Focus::Volume(f) if f == i => Some(volume_ring(&cl.volume)),
            Focus::Check(f) if f == i && !cl.button => Some(check_ring(cl.check_label)),
            _ => None,
        };
        if let Some(ring) = ring {
            draw_focus_ring(c, p, ring, cs.button_text);
        }
    }
}

impl Mixer {
    pub fn new(lines: &[Line], advanced: bool) -> Mixer {
        Mixer {
            columns: lines.iter().map(Column::new).collect(),
            speaker: None,
            icons: BTreeMap::new(),
            levels: BTreeMap::new(),
            advanced,
            first: 0,
            focus: Focus::Volume(0),
            cues: false,
            ptr: Pointer::new(),
            hover: Hover::default(),
        }
    }

    /// The body size under `theme` that shows every column side by side.
    pub fn size(&self, theme: &Theme) -> (i32, i32) {
        let d = Dims::new(theme);
        let device = self.columns.first().is_some_and(is_device);
        let others = self.columns.len() - usize::from(device);
        (
            width(device, others, &d),
            d.body_h + d.below(self.advanced, has_outputs(self)),
        )
    }

    /// [`Mixer::size`]'s height with the volume trackbars at their shortest: a body shorter
    /// than this scrolls down.
    pub fn min_height(&self, theme: &Theme) -> i32 {
        let d = Dims::new(theme);
        self.size(theme).1 - (d.track_h - d.min_track_h)
    }

    /// The focused control's rect in `lay`, None for one scrolled out of view or not shown.
    pub fn focus_rect(&self, lay: &Layout) -> Option<Rect> {
        let lay = self.current(lay);
        let col = |i: usize| lay.columns.get(i).and_then(Option::as_ref);
        match self.focus {
            Focus::Balance(i) => Some(balance_ring(&col(i)?.balance)),
            Focus::Volume(i) => Some(volume_ring(&col(i)?.volume)),
            Focus::Check(i) => Some(check_ring(col(i)?.check_label)),
            Focus::Output(i) => Some(col(i)?.output.as_ref()?.field),
            Focus::Advanced => lay.advanced,
        }
    }

    /// Column `i`'s output combo, when it has one.
    fn output(&self, i: usize) -> Option<&Combo> {
        self.columns.get(i)?.output.as_ref()
    }

    /// Take the lines from the host. Columns are matched by key: one that
    /// stays keeps its focus, light and drag wherever it moved to; one
    /// that left takes the focus to the first column and ends its drag.
    /// A held thumb keeps its own position: the device lags the writes
    /// the drag makes. A part that moves to or from under a resting
    /// pointer turns hot or cold; `Redraw` when that shows.
    pub fn sync(&mut self, lay: &Layout, lines: &[Line]) -> Event {
        let mut columns: Vec<Column> = lines.iter().map(Column::new).collect();
        let held: Option<(usize, Bar<Column>)> = match self.ptr.held() {
            Some(Part::Volume(i)) => Some((i, |c| &mut c.volume)),
            Some(Part::Balance(i)) => Some((i, |c| &mut c.balance)),
            _ => None,
        };
        let rows = |_, c: &Column| c.route.as_ref().map(Route::rows);
        let remap = Remap::sync(&mut self.columns, &mut columns, held, rows, OUTPUT_ROWS);
        self.focus = match self.focus {
            Focus::Balance(i) => remap.get(i).map_or(Focus::Volume(0), Focus::Balance),
            Focus::Volume(i) => remap.get(i).map_or(Focus::Volume(0), Focus::Volume),
            Focus::Check(i) => remap.get(i).map_or(Focus::Volume(0), Focus::Check),
            Focus::Output(i) => match remap.get(i) {
                Some(j) if remap.has_combo(j) => Focus::Output(j),
                Some(j) => Focus::Volume(j),
                None => Focus::Volume(0),
            },
            Focus::Advanced if !columns.first().is_some_and(|c| c.live) => Focus::Volume(0),
            Focus::Advanced => Focus::Advanced,
        };
        self.hover.follow(&remap);
        self.ptr = std::mem::take(&mut self.ptr).carry(|p| match p {
            Part::Balance(i) => remap.get(i).map(Part::Balance),
            Part::Volume(i) => remap.get(i).map(Part::Volume),
            Part::Check(i) => remap.get(i).map(Part::Check),
            Part::Output(i) => remap.combo_kept(i).map(Part::Output),
            p => Some(p),
        });
        self.columns = columns;
        self.synced(lay)
    }

    /// Show or hide the Advanced button.
    pub fn set_advanced(&mut self, on: bool) {
        self.advanced = on;
        if !on && self.focus == Focus::Advanced {
            self.focus = Focus::Volume(0);
        }
        self.ptr = std::mem::take(&mut self.ptr).carry(|p| match p {
            Part::Advanced if !on => None,
            p => Some(p),
        });
    }

    /// Whether the Advanced button shows and takes presses: Advanced
    /// Controls is on and the first column is live.
    fn advanced_live(&self) -> bool {
        self.advanced && self.first_live()
    }

    /// Whether the first column is live, which the Advanced button follows.
    fn first_live(&self) -> bool {
        self.columns.first().is_some_and(|c| c.live)
    }

    /// Whether a thumb is held.
    pub fn dragging(&self) -> bool {
        matches!(self.ptr.held(), Some(Part::Volume(_) | Part::Balance(_)))
    }

    fn slide_volume(&mut self, i: usize, f: impl FnOnce(&mut TrackBar) -> bool) -> Event {
        let Some(c) = self.columns.get_mut(i) else {
            return Event::None;
        };
        if c.live && f(&mut c.volume) {
            Event::Volume(c.key.clone(), c.volume.pos)
        } else {
            Event::None
        }
    }

    fn slide_balance(&mut self, i: usize, f: impl FnOnce(&mut TrackBar) -> bool) -> Event {
        let Some(c) = self.columns.get_mut(i) else {
            return Event::None;
        };
        if c.balance.enabled && f(&mut c.balance) {
            Event::Balance(c.key.clone(), c.balance.pos)
        } else {
            Event::None
        }
    }

    /// Flip column `i`'s check box. A picked Select stays picked: another
    /// line's Select is what moves the pick.
    fn flip(&mut self, i: usize) -> Event {
        let Some(c) = self.columns.get_mut(i) else {
            return Event::None;
        };
        if !c.live || (c.check == Check::Select && c.checked) {
            return Event::None;
        }
        c.checked = !c.checked;
        let (key, on) = (c.key.clone(), c.checked);
        if c.check == Check::Select {
            for (j, o) in self.columns.iter_mut().enumerate() {
                if j != i && o.check == Check::Select {
                    o.checked = false;
                }
            }
        }
        Event::Check(key, on)
    }

    /// A reader's Focus on the control at (`x`, `y`): it takes the keyboard as Tab gives it,
    /// with its focus ring shown, without sliding, flipping or pressing it.
    pub fn focus_at(&mut self, lay: &Layout, x: i32, y: i32) -> Event {
        let lay = &self.current(lay);
        let f = match hit(self, lay, x, y) {
            Hit::Balance(i, _) => Focus::Balance(i),
            Hit::Volume(i, _) => Focus::Volume(i),
            Hit::Check(i) => Focus::Check(i),
            Hit::Output(i, combo::Hit::Field | combo::Hit::Drop) => Focus::Output(i),
            Hit::Advanced => Focus::Advanced,
            _ => return Event::None,
        };
        self.focus_to(f)
    }

    /// A reader's ScrollIntoView on column `i`: the columns scroll until it shows, the focus
    /// staying where it is.
    pub fn reveal(&mut self, lay: &Layout, i: usize) -> Event {
        if i >= self.columns.len() {
            return Event::None;
        }
        let before = self.first;
        self.show_column(lay, i);
        if self.first == before {
            return Event::None;
        }
        self.rehit(lay);
        Event::Redraw
    }

    /// The left button went down at (`x`, `y`). A thumb is held, and the
    /// channel either side of it steps it one position that way; the
    /// focus moves to the part pressed. A check box or the Advanced
    /// button acts at the release; an output combo opens its list. With a
    /// list open, a press on it acts there and any other press closes it.
    pub fn press(&mut self, lay: &Layout, x: i32, y: i32) -> Event {
        let lay = &self.current(lay);
        self.hover.point = Some((x, y));
        if let Some(ev) = self.press_open_list(lay, x, y) {
            return ev;
        }
        let part = self.part_at(lay, x, y);
        let sticky = matches!(
            part,
            Some(Part::Volume(_) | Part::Balance(_) | Part::Bar(ScrollHit::Thumb))
        );
        let changed = self.ptr.press(part, sticky);
        match hit(self, lay, x, y) {
            Hit::Balance(i, h) if self.columns[i].balance.enabled => {
                self.focus = Focus::Balance(i);
                match h {
                    trackbar::Hit::Thumb => Event::Redraw,
                    trackbar::Hit::Left => self.slide_balance(i, |t| t.step(-1)),
                    trackbar::Hit::Right => self.slide_balance(i, |t| t.step(1)),
                }
            }
            Hit::Volume(i, h) if self.columns[i].live => {
                self.focus = Focus::Volume(i);
                match h {
                    trackbar::Hit::Thumb => Event::Redraw,
                    trackbar::Hit::Left => self.slide_volume(i, |t| t.step(-1)),
                    trackbar::Hit::Right => self.slide_volume(i, |t| t.step(1)),
                }
            }
            Hit::Check(i) if self.columns[i].live => {
                self.focus = Focus::Check(i);
                Event::Redraw
            }
            Hit::Advanced if part.is_some() => {
                self.focus = Focus::Advanced;
                Event::Redraw
            }
            Hit::Output(i, combo::Hit::Field | combo::Hit::Drop) if part.is_some() => {
                self.focus = Focus::Output(i);
                if let Some(c) = self.pick_mut(i) {
                    c.toggle();
                }
                Event::Redraw
            }
            Hit::Bar(h) => self.press_bar(lay, h, x),
            _ => self.lit(changed),
        }
    }

    /// The pointer moved: a held thumb follows it, and the held scrollbar
    /// thumb scrolls the columns.
    pub fn motion(&mut self, lay: &Layout, x: i32, y: i32) -> Event {
        self.hover.point = Some((x, y));
        let shown = |i: usize| lay.columns.get(i).and_then(Option::as_ref);
        let moved = match self.ptr.held() {
            Some(Part::Volume(i)) => match shown(i) {
                Some(cl) => {
                    let pos = trackbar::position_at(&cl.volume, y);
                    self.slide_volume(i, |t| t.set(pos))
                }
                None => Event::None,
            },
            Some(Part::Balance(i)) => match shown(i) {
                Some(cl) => {
                    let pos = trackbar::position_at(&cl.balance, x);
                    self.slide_balance(i, |t| t.set(pos))
                }
                None => Event::None,
            },
            Some(Part::Bar(ScrollHit::Thumb)) => self.drag_bar(lay, x),
            _ => Event::None,
        };
        let changed = self.ptr.motion(self.part_at(&self.current(lay), x, y));
        match moved {
            Event::None => self.lit(changed),
            ev => ev,
        }
    }

    /// The button came up: on the check box it held, the box flips; on
    /// the Advanced button, it is pressed.
    pub fn release(&mut self) -> Event {
        let before = self.ptr.lit();
        match self.ptr.release() {
            Some(Part::Check(i)) => self.flip(i),
            Some(Part::Advanced) => Event::Advanced,
            _ => self.lit_from(before),
        }
    }

    pub fn leave(&mut self) -> Event {
        self.hover.point = None;
        let changed = self.ptr.leave();
        self.lit(changed)
    }

    /// The wheel turned `rows` rows at (`x`, `y`): over an open list it
    /// scrolls it, over the scrollbar a column per notch; over a column it
    /// steps that column's volume a position per notch (down is quieter).
    pub fn scroll(&mut self, lay: &Layout, x: i32, y: i32, rows: i32) -> Event {
        if let Some(ev) = self.scroll_list(lay, x, y, rows) {
            return ev;
        }
        let on = match hit(self, lay, x, y) {
            Hit::Balance(i, _)
            | Hit::Volume(i, _)
            | Hit::Check(i)
            | Hit::Output(i, _)
            | Hit::Column(i) => Some(i),
            Hit::Bar(_) => None,
            _ => return Event::None,
        };
        let notches = self.hover.wheel.notches(on, rows);
        if notches == 0 {
            return Event::None;
        }
        let Some(i) = on else {
            return self.scroll_bar(lay, notches);
        };
        let ev = self.slide_volume(i, |t| t.step(-notches));
        let lit = self.rehit(lay);
        match ev {
            Event::None => lit,
            ev => ev,
        }
    }

    /// Tab and Shift+Tab walk the focus order. On a volume trackbar Up /
    /// Right, Page Up and Home make it louder, Down / Left, Page Down and
    /// End quieter; on a balance trackbar Left / Up, Page Up and Home move
    /// it left, the others right. Space flips the focused check box and
    /// presses the focused Advanced button, as Enter does on it. On an
    /// output combo the arrows pick and F4 or Alt+Down opens the list; with a
    /// list open every key goes to it. A key on a column scrolled out of view
    /// scrolls it back first.
    pub fn key(&mut self, lay: &Layout, key: form::Key) -> Event {
        use form::Key as K;
        let reveal = !matches!(key, K::Tab { .. });
        self.key_with(lay, key, reveal, |m, key| match (key, m.focus) {
            (K::Tab { back }, _) => {
                m.walk(lay, back);
                Event::Redraw
            }
            (K::Space, Focus::Check(i)) => m.flip(i),
            (K::Space | K::Enter, Focus::Advanced) if m.advanced_live() => Event::Advanced,
            (k, Focus::Output(i)) => m.on_combo(i, |c| c.key(k)),
            (k, Focus::Volume(i)) => match k {
                K::Up | K::Right => m.slide_volume(i, |t| t.step(1)),
                K::Down | K::Left => m.slide_volume(i, |t| t.step(-1)),
                K::PageUp => m.slide_volume(i, |t| t.step(t.page as i32)),
                K::PageDown => m.slide_volume(i, |t| t.step(-(t.page as i32))),
                K::Home => m.slide_volume(i, |t| t.set(t.count - 1)),
                K::End => m.slide_volume(i, |t| t.set(0)),
                _ => Event::None,
            },
            (k, Focus::Balance(i)) => match k {
                K::Left | K::Up => m.slide_balance(i, |t| t.step(-1)),
                K::Right | K::Down => m.slide_balance(i, |t| t.step(1)),
                K::PageUp => m.slide_balance(i, |t| t.step(-(t.page as i32))),
                K::PageDown => m.slide_balance(i, |t| t.step(t.page as i32)),
                K::Home => m.slide_balance(i, |t| t.set(0)),
                K::End => m.slide_balance(i, |t| t.set(BALANCE_STEPS - 1)),
                _ => Event::None,
            },
            _ => Event::None,
        })
    }

    /// The mixer's `access` part: a scroll view over the columns holding a group per column
    /// named by its title (one scrolled out lies beyond the view), each with the Balance and
    /// Volume sliders, their labels, the check box and the output combo; then the Advanced
    /// button. Returns the focused node, or `parent` when there are no columns.
    pub fn access(
        &self,
        lay: &Layout,
        text: &TextRenderer,
        px: u32,
        tree: &mut Tree,
        parent: NodeId,
    ) -> NodeId {
        let text = text.dialog(DialogFont::ShellDlg);
        let mut focus = parent;
        let placed = lay.columns.iter().zip(&lay.beyond);
        let view = (!self.columns.is_empty())
            .then(|| tree.push(parent, "columns", access::node(Role::ScrollView, lay.view)));
        for (i, (col, (shown, beyond))) in self.columns.iter().zip(placed).enumerate() {
            let (Some(view), Some(cl)) = (view, shown.as_ref().or(beyond.as_ref())) else {
                continue;
            };
            let mut g = access::node(Role::Group, cl.rect);
            g.set_label(col.title.as_str());
            let g = tree.push(view, ("column", col.key.as_str()), g);
            let bal = trackbar::access(&col.balance, &cl.balance, tree, g, "balance");
            let vol = trackbar::access(&col.volume, &cl.volume, tree, g, "volume");
            let sliders = [
                (
                    bal,
                    "balance-label",
                    cl.balance_label,
                    balance(),
                    col.balance.enabled,
                ),
                (vol, "volume-label", cl.volume_label, volume(), col.live),
            ];
            for (slider, key, r, name, live) in sliders {
                // Glass draws no labels: the slider carries its name itself.
                if r.width == 0 {
                    if let Some(n) = tree.get_mut(slider) {
                        n.set_label(name);
                    }
                    continue;
                }
                let label = tree.push(g, key, access::label(r, &name, live));
                if let Some(n) = tree.get_mut(slider) {
                    n.push_labelled_by(label);
                }
            }
            if let (Some(r), Some(&level)) = (cl.meter, self.levels.get(&col.key)) {
                let m = column_meter(col, cl, level);
                peakmeter::access(&m, &peakmeter::layout(r), tree, g);
            }
            let role = if cl.button {
                Role::Button
            } else {
                Role::CheckBox
            };
            let check = tree.push(
                g,
                "check",
                access::toggle(
                    role,
                    cl.check.union(&cl.check_label),
                    &col.check.label(),
                    col.checked.into(),
                    col.live,
                ),
            );
            if let (Some(c), Some(ol)) = (&col.output, &cl.output) {
                let f = combo::access(c, ol, text, px, tree, g, "output", &tr!("mixer-output"));
                if self.focus == Focus::Output(i) {
                    focus = f;
                }
            }
            match self.focus {
                Focus::Balance(f) if f == i => focus = bal,
                Focus::Volume(f) if f == i => focus = vol,
                Focus::Check(f) if f == i => focus = check,
                _ => {}
            }
        }
        if let Some(r) = lay.advanced {
            let live = self.first_live();
            let b = tree.push(
                parent,
                "advanced",
                access::button(r, &advanced(), live, false),
            );
            if self.focus == Focus::Advanced {
                focus = b;
            }
        }
        focus
    }
}

impl StripEvent for Event {
    const NONE: Event = Event::None;
    const REDRAW: Event = Event::Redraw;
}

impl columns::Column for Column {
    type Key = String;
    fn key(&self) -> &String {
        &self.key
    }
    fn output(&mut self) -> &mut Option<Combo> {
        &mut self.output
    }
}

impl Strip for Mixer {
    type Part = Part;
    type Focus = Focus;
    /// A column's output combo, by the column's index.
    type Pick = usize;
    type Layout = Layout;
    type Event = Event;

    const PINNED: usize = 0;

    fn count(&self) -> usize {
        self.columns.len()
    }
    fn hover_mut(&mut self) -> &mut Hover {
        &mut self.hover
    }
    fn ptr_mut(&mut self) -> &mut Pointer<Part> {
        &mut self.ptr
    }
    fn focus_mut(&mut self) -> &mut Focus {
        &mut self.focus
    }
    fn cues_mut(&mut self) -> &mut bool {
        &mut self.cues
    }
    fn first_mut(&mut self) -> &mut usize {
        &mut self.first
    }
    fn shown(&self, lay: &Layout) -> usize {
        lay.shown
    }

    fn current(&self, lay: &Layout) -> Layout {
        let columns = lay
            .columns
            .iter()
            .zip(&self.columns)
            .map(|(cl, c)| {
                cl.as_ref().map(|cl| ColumnLayout {
                    balance: trackbar::at_position(&cl.balance, c.balance.pos),
                    volume: trackbar::at_position(&cl.volume, c.volume.pos),
                    ..cl.clone()
                })
            })
            .collect();
        Layout {
            columns,
            ..lay.clone()
        }
    }

    fn part_at(&self, lay: &Layout, x: i32, y: i32) -> Option<Part> {
        let col = |i: usize| self.columns.get(i);
        match hit(self, lay, x, y) {
            Hit::Balance(i, trackbar::Hit::Thumb) if col(i)?.balance.enabled => {
                Some(Part::Balance(i))
            }
            Hit::Volume(i, trackbar::Hit::Thumb) if col(i)?.live => Some(Part::Volume(i)),
            Hit::Check(i) if col(i)?.live => Some(Part::Check(i)),
            Hit::Output(i, _) if self.output(i)?.enabled => Some(Part::Output(i)),
            Hit::Advanced if col(0)?.live => Some(Part::Advanced),
            Hit::Bar(h) => Some(Part::Bar(h)),
            _ => None,
        }
    }

    fn pressed(p: Part) -> bool {
        matches!(p, Part::Bar(_) | Part::Advanced)
    }

    fn picks(&self) -> impl Iterator<Item = usize> {
        0..self.columns.len()
    }
    fn pick(&self, i: usize) -> Option<&Combo> {
        self.output(i)
    }
    fn pick_mut(&mut self, i: usize) -> Option<&mut Combo> {
        self.columns.get_mut(i)?.output.as_mut()
    }
    fn combo_hit(&self, lay: &Layout, x: i32, y: i32) -> Option<(usize, combo::Hit)> {
        match hit(self, lay, x, y) {
            Hit::Output(i, h) => Some((i, h)),
            _ => None,
        }
    }
    fn combo_layout(lay: &Layout, i: usize) -> Option<&combo::Layout> {
        lay.output(i)
    }
    fn pick_column(i: usize) -> Option<usize> {
        Some(i)
    }
    fn picked(&self, i: usize, row: usize) -> Event {
        Event::Output(self.columns[i].key.clone(), row.checked_sub(1))
    }

    /// Each live column's balance (when it has one), volume, check box and output combo (when
    /// it has one), the Advanced button after the first column's.
    fn focus_order(&self) -> Vec<Focus> {
        let mut v = Vec::new();
        for (i, c) in self.columns.iter().enumerate() {
            if c.live {
                if c.balance.enabled {
                    v.push(Focus::Balance(i));
                }
                v.extend([Focus::Volume(i), Focus::Check(i)]);
                if c.output.as_ref().is_some_and(|o| o.enabled) {
                    v.push(Focus::Output(i));
                }
                if i == 0 && self.advanced {
                    v.push(Focus::Advanced);
                }
            }
        }
        v
    }

    fn focus_column(f: Focus) -> Option<usize> {
        Some(match f {
            Focus::Balance(i) | Focus::Volume(i) | Focus::Check(i) | Focus::Output(i) => i,
            Focus::Advanced => 0,
        })
    }

    fn bar(&self, lay: &Layout) -> Option<ScrollParts> {
        lay.bar.map(|bar| bar_parts(self, lay, bar))
    }
}

/// The balance position a balance of -1 to 1 sits at.
pub fn balance_pos(b: f64) -> usize {
    let half = BALANCE_CENTRE as f64;
    (half + b * half)
        .round()
        .clamp(0.0, (BALANCE_STEPS - 1) as f64) as usize
}

/// The balance, -1 to 1, of a balance position.
pub fn balance_of(pos: usize) -> f64 {
    let half = BALANCE_CENTRE as f64;
    ((pos as f64 - half) / half).clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests;
