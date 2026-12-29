//! The speaker's volume popup: a raised flyout ([`crate::flyout`]) with the Output and Input device
//! combos, master's column, a column per program playing sound, a strip for the media player and a
//! link to the Sound page. Lengths are at 100% text and grow with it; the scrollbar keeps its size.
//!
//! With two outputs or more a program's column ends in a combo picking its output. Past
//! [`MAX_SHOWN`] programs a scrollbar scrolls them a column at a time while master stays.
//!
//! The host owns the devices and the writes: it hands the popup a [`Mix`] with
//! [`VolumePopup::sync`] and acts on the [`Event`]s at once. It reads the shown columns' levels
//! into [`VolumePopup::feed`] before each draw; a meter still moving asks the window for its next
//! frame.

use crate::classic::widgets::ScrollHit;
use crate::controls::columns::{self, Bar, Hover, Remap, Strip};
use crate::controls::combo::Combo;
use crate::controls::peakmeter::Ballistics;
pub use crate::media::{NowPlaying, Transport};
use crate::pointer::Pointer;
use crate::raster::Canvas;
use crate::theme::TextUnits;
use crate::trackbar::TrackBar;
use std::time::{Duration, Instant};

mod access_tree;
mod draw;
mod input;
mod layout;
pub use draw::{cut_name, draw, draw_meters};
pub use layout::{ColumnLayout, Hit, Layout, StripLayout, hit, layout};

/// One trackbar position per 5 % of volume.
pub const STEPS: usize = 21;
/// With [`Mix::boost`] positions run on to 150 %.
pub const BOOST_STEPS: usize = 31;
pub const COL_W: i32 = 96;
const COL_GAP: i32 = 6;
/// Past this many programs side by side a scrollbar runs under them.
pub const MAX_SHOWN: usize = 6;
/// From the panel's outer edge in to its parts, all round.
const MARGIN: i32 = 12;
const COMBO_H: i32 = 21;
const COMBO_GAP: i32 = 6;
const LABEL_GAP: i32 = 8;
/// The Output and Input labels' column, at its narrowest.
const LABEL_W: i32 = 52;
/// A device combo is as wide as its widest name takes, within these.
const FIELD_W: i32 = 360;
const FIELD_MIN_W: i32 = 150;
/// A combo's frame, text insets and the gap before its drop button, beside the text and button.
const FIELD_CHROME: i32 = 12;
/// The panel's narrowest inside while a player's strip shows, so its title has room.
const STRIP_MIN_W: i32 = 300;
const SEP_GAP: i32 = 10;
const SEP_H: i32 = 2;
/// Either side of the etched line between master and the programs.
const DIVIDER_GAP: i32 = 6;
/// A column's parts, from its top.
const ICON: i32 = 32;
const NAME_Y: i32 = ICON + 6;
const ROW_H: i32 = 13;
const LEVEL_Y: i32 = NAME_Y + ROW_H + 1;
const TRACK_Y: i32 = LEVEL_Y + ROW_H + 8;
const TRACK_H: i32 = 140;
/// In a panel the screen holds short.
const TRACK_LEAST: i32 = 70;
/// Past the look's own thumb.
const THUMB_WIDER: i32 = 4;
const THUMB_H: i32 = 15;
const MUTE_Y: i32 = TRACK_Y + TRACK_H + 8;
const MUTE_W: i32 = 30;
const MUTE_H: i32 = 26;
const SPEAKER: i32 = 16;
const COL_H: i32 = MUTE_Y + MUTE_H;
/// Clear on either side of a program's name and level.
const NAME_PAD: i32 = 2;
const BAR_GAP: i32 = 8;
const METER_GAP: i32 = 2;
/// 30 frames a second: each one recomposites the flyout's whole-output surface.
const METER_FRAME: Duration = Duration::from_millis(33);
/// Before an open device list scrolls.
const LIST_ROWS: usize = 8;
/// A program's output combo, in from the column's sides.
const DEVICE_GAP: i32 = 8;
const DEVICE_INSET: i32 = 4;
/// The now-playing strip and its buttons.
const STRIP_H: i32 = 34;
const MEDIA_W: i32 = 32;
const MEDIA_H: i32 = 28;
const MEDIA_GAP: i32 = 4;
const LINK_GAP: i32 = 8;

/// The host loads [`Level::icon`] and [`AppLevel::icon`] at it.
pub fn icon_px(u: TextUnits) -> i32 {
    u.icon(ICON)
}

pub fn volume() -> String {
    tr!("volumepopup-volume")
}
pub fn mute() -> String {
    tr!("mixer-mute")
}
pub fn output() -> String {
    tr!("volumepopup-output")
}
pub fn input() -> String {
    tr!("volumepopup-input")
}
pub fn now_playing() -> String {
    tr!("volumepopup-now-playing")
}
pub fn settings() -> String {
    tr!("volumepopup-settings")
}
/// The program follows the default output.
pub fn default() -> String {
    tr!("mixer-default")
}
/// Greyed in a device combo with no device to pick.
pub fn no_device() -> String {
    tr!("volumepopup-no-device")
}

/// `percent` is the true level; the slider stands at its nearest step.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Level {
    pub percent: u32,
    pub mute: bool,
    /// False with no device.
    pub live: bool,
    /// [`icon_px`] a side.
    pub icon: Option<Canvas>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppLevel {
    /// What ties the program's streams together (`pipewire::App::key`).
    pub key: String,
    pub label: String,
    /// [`icon_px`] a side.
    pub icon: Option<Canvas>,
    pub percent: u32,
    pub mute: bool,
    /// An index into [`Mix::outputs`]; `None` follows the default.
    pub output: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mix {
    /// The default sink.
    pub master: Level,
    pub outputs: Vec<String>,
    /// More outputs, which only Master's list has: they play once they are the default.
    pub offers: Vec<String>,
    /// The default's index into `outputs`.
    pub output: Option<usize>,
    pub inputs: Vec<String>,
    pub input: Option<usize>,
    pub apps: Vec<AppLevel>,
    /// `None` with no player, and no strip.
    pub playing: Option<NowPlaying>,
    /// Volumes may go past 100 %.
    pub boost: bool,
    /// The host reads levels: each column has a peak meter.
    pub metered: bool,
}

/// A program goes by its key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Channel {
    Master,
    App(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Output,
    Input,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    Close,
    Volume(Channel, usize),
    Mute(Channel, bool),
    /// The new default device, an index into `Mix::outputs` and on into `Mix::offers`, or into
    /// `Mix::inputs`.
    Default(Dir, usize),
    /// The program's key, and an index into `Mix::outputs`; `None` follows the default.
    AppOutput(String, Option<usize>),
    Media(Transport),
    /// The host opens the Sound page.
    Settings,
}

/// Master has no `key`.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub key: Option<String>,
    pub label: String,
    pub icon: Option<Canvas>,
    pub volume: TrackBar,
    percent: u32,
    pub mute: bool,
    /// A program's, with two outputs or more to pick from.
    pub output: Option<Combo>,
    /// While the host meters.
    pub meter: Option<Ballistics>,
}

/// A default device's combo, or the output combo of the program in column `.0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Device(Dir),
    App(usize),
}

fn volume_bar(percent: u32, boost: bool) -> TrackBar {
    let count = if boost { BOOST_STEPS } else { STEPS };
    TrackBar::new((percent as usize * (STEPS - 1) + 50) / 100, count)
        .paged(4, 2)
        .untick()
        .boosted(boost.then_some(STEPS - 1))
}

impl Column {
    /// The true level until the person moves the slider off its step.
    fn shown_percent(&self) -> u32 {
        match volume_bar(self.percent, self.volume.full_at.is_some()).pos == self.volume.pos {
            true => self.percent,
            false => (self.volume.pos * 100 / (STEPS - 1)) as u32,
        }
    }

    fn master(level: &Level, boost: bool) -> Column {
        let mut volume = volume_bar(level.percent, boost);
        volume.enabled = level.live;
        Column {
            key: None,
            label: self::volume(),
            icon: level.icon.clone(),
            volume,
            percent: level.percent,
            mute: level.mute,
            output: None,
            meter: None,
        }
    }

    fn app(a: &AppLevel, mix: &Mix) -> Column {
        Column {
            key: Some(a.key.clone()),
            label: a.label.clone(),
            icon: a.icon.clone(),
            volume: volume_bar(a.percent, mix.boost),
            percent: a.percent,
            mute: a.mute,
            output: (mix.outputs.len() > 1)
                .then(|| Combo::names(&app_outputs(mix), Some(app_output(a)), LIST_ROWS)),
            meter: None,
        }
    }
}

fn default_outputs(mix: &Mix) -> Vec<String> {
    mix.outputs.iter().chain(&mix.offers).cloned().collect()
}

fn app_outputs(mix: &Mix) -> Vec<String> {
    std::iter::once(default().to_string()).chain(mix.outputs.iter().cloned()).collect()
}

fn app_output(a: &AppLevel) -> usize {
    a.output.map_or(0, |i| i + 1)
}

fn columns(mix: &Mix) -> Vec<Column> {
    let mut columns = vec![Column::master(&mix.master, mix.boost)];
    columns.extend(mix.apps.iter().map(|a| Column::app(a, mix)));
    if mix.metered {
        for c in &mut columns {
            c.meter = Some(Ballistics::default());
        }
    }
    columns
}

/// Column parts carry the column's index into [`VolumePopup::columns`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Combo(Pick),
    Thumb(usize),
    Mute(usize),
    Media(Transport),
    Settings,
}

/// Column parts carry the column's index into [`VolumePopup::columns`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Thumb(usize),
    Mute(usize),
    Combo(Pick),
    Bar(ScrollHit),
    Media(Transport),
    Settings,
}

pub struct VolumePopup {
    pub columns: Vec<Column>,
    pub output: Combo,
    pub input: Combo,
    /// An index into `columns[1..]`.
    pub first: usize,
    pub focus: Focus,
    /// A key was pressed since the popup opened, so the focus ring shows.
    pub cues: bool,
    pub ptr: Pointer<Part>,
    pub playing: Option<NowPlaying>,
    hover: Hover,
}

fn device_combo(names: &[String], picked: Option<usize>) -> Combo {
    let mut c = Combo::names(&shown_devices(names), picked, LIST_ROWS);
    c.enabled = !names.is_empty();
    c
}

fn shown_devices(names: &[String]) -> Vec<String> {
    match names {
        [] => vec![no_device().to_string()],
        _ => names.to_vec(),
    }
}

fn sync_device(c: &mut Combo, names: &[String], picked: Option<usize>) -> bool {
    let changed = c.sync_names(&shown_devices(names), picked, LIST_ROWS);
    c.enabled = !names.is_empty();
    changed
}

impl VolumePopup {
    pub fn new(mix: &Mix) -> VolumePopup {
        VolumePopup {
            columns: columns(mix),
            output: device_combo(&default_outputs(mix), mix.output),
            input: device_combo(&mix.inputs, mix.input),
            first: 0,
            focus: Focus::Thumb(0),
            cues: false,
            ptr: Pointer::new(),
            playing: mix.playing.clone(),
            hover: Hover::default(),
        }
    }

    pub fn channel(&self, col: usize) -> Channel {
        match &self.columns[col].key {
            None => Channel::Master,
            Some(k) => Channel::App(k.clone()),
        }
    }

    /// Programs are matched by key: one that stays keeps its focus, light and drag; one that left
    /// sends its focus to master and ends its drag. A held thumb keeps its own position since the
    /// device lags the drag's writes. Changed combos close their lists.
    pub fn sync(&mut self, lay: &Layout, mix: &Mix) -> Event {
        let mut columns = columns(mix);
        let held: Option<(usize, Bar<Column>)> = match self.ptr.held() {
            Some(Part::Thumb(i)) => Some((i, |c| &mut c.volume)),
            _ => None,
        };
        let names = app_outputs(mix);
        let rows = |j: usize, _: &Column| {
            let a = mix.apps.get(j.checked_sub(1)?)?;
            Some((names.clone(), Some(app_output(a))))
        };
        for c in columns.iter_mut().filter(|c| c.meter.is_some()) {
            let kept = self.columns.iter().find(|o| o.key == c.key).and_then(|o| o.meter);
            c.meter = kept.or(c.meter);
        }
        let remap = Remap::sync(&mut self.columns, &mut columns, held, rows, LIST_ROWS);
        let can = |t: Transport| mix.playing.as_ref().is_some_and(|np| np.can(t));
        self.focus = match self.focus {
            Focus::Thumb(i) => remap.get(i).map_or(Focus::Thumb(0), Focus::Thumb),
            Focus::Mute(i) => remap.get(i).map_or(Focus::Thumb(0), Focus::Mute),
            Focus::Combo(Pick::App(i)) => match remap.get(i) {
                Some(j) if remap.has_combo(j) => Focus::Combo(Pick::App(j)),
                Some(j) => Focus::Thumb(j),
                None => Focus::Thumb(0),
            },
            Focus::Media(t) if !can(t) => Focus::Thumb(0),
            f => f,
        };
        self.hover.follow(&remap);
        let output = sync_device(&mut self.output, &default_outputs(mix), mix.output);
        let input = sync_device(&mut self.input, &mix.inputs, mix.input);
        let bar = columns.len() - 1 > lay.fits;
        self.ptr = std::mem::take(&mut self.ptr).carry(|p| match p {
            Part::Thumb(i) => remap.get(i).map(Part::Thumb),
            Part::Mute(i) => remap.get(i).map(Part::Mute),
            Part::Combo(Pick::Device(Dir::Output)) if output => None,
            Part::Combo(Pick::Device(Dir::Input)) if input => None,
            Part::Combo(Pick::App(i)) => remap.combo_kept(i).map(|j| Part::Combo(Pick::App(j))),
            Part::Bar(_) if !bar => None,
            Part::Media(t) if !can(t) => None,
            p => Some(p),
        });
        self.columns = columns;
        self.playing = mix.playing.clone();
        self.synced(lay)
    }

    /// Every column a layout of any width can show.
    fn shown_at(&self) -> impl Iterator<Item = usize> + use<> {
        let count = self.columns.len();
        let first = self.first.min((count - 1).saturating_sub(MAX_SHOWN));
        std::iter::once(0).chain(1 + first..(1 + first + MAX_SHOWN).min(count))
    }

    /// Master and the programs in view, [`MAX_SHOWN`] of them however few fit.
    pub fn shown(&self) -> impl Iterator<Item = &Column> {
        self.shown_at().map(|i| &self.columns[i])
    }

    /// `level` gives the level for a column's key (`None` on master); a shown meter without one
    /// falls silent. True when a meter changed.
    pub fn feed(&mut self, now: Instant, level: impl Fn(Option<&str>) -> Option<f64>) -> bool {
        let mut moved = false;
        for i in self.shown_at() {
            let c = &mut self.columns[i];
            if let Some(m) = &mut c.meter {
                moved |= m.feed(level(c.key.as_deref()).unwrap_or(0.0), now);
            }
        }
        moved
    }

    /// A shown meter still moves toward its last level, so the panel wants frames.
    pub fn metering(&self) -> bool {
        self.shown().any(|c| c.meter.is_some_and(|m| !m.resting()))
    }

    /// The host need not read levels until a meter rises.
    pub fn silent(&self) -> bool {
        self.shown().all(|c| c.meter.is_none_or(|m| m.silent()))
    }

    /// A shown meter moved a step a screen reader hears since the last call: the reader tree is out
    /// of date.
    pub fn reread(&mut self) -> bool {
        let mut moved = false;
        for i in self.shown_at() {
            if let Some(m) = &mut self.columns[i].meter {
                moved |= m.reread();
            }
        }
        moved
    }
}

impl columns::Column for Column {
    /// `None` on master.
    type Key = Option<String>;
    fn key(&self) -> &Option<String> {
        &self.key
    }
    fn output(&mut self) -> &mut Option<Combo> {
        &mut self.output
    }
}

#[cfg(test)]
mod tests;
